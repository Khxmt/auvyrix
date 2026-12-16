//! Library scanner: walk the configured roots, read tags, write the database.
//!
//! Shape of one scan:
//!
//! ```text
//!   walk (serial, one thread)  ──▶ candidate paths
//!   stat against the database  ──▶ unchanged are dropped here
//!   read tags + art (rayon)    ──▶ records, in batches
//!   upsert batch (one txn)     ──▶ database
//!   paths in db but not on disk ─▶ deleted
//! ```
//!
//! The walk stays serial because it is I/O-bound on directory metadata and
//! parallelising it mostly produces seek contention; the tag reads are
//! CPU-bound per file and go through rayon. Writes are batched because one
//! transaction per file turns a 10k-track scan into 10k fsyncs — the same
//! reason [`db::upsert_batch`](super::db::upsert_batch) takes a slice.
//!
//! A rescan of an unchanged tree reads no tags and decodes no artwork: the
//! size-and-mtime check in [`changed_paths`] answers from the database alone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use rayon::prelude::*;
use rusqlite::Connection;
use serde::Serialize;
use walkdir::WalkDir;

use super::db::{self, TrackRecord};
use super::{artwork, is_audio, tags};

/// Records per transaction. Large enough to amortise the commit, small enough
/// that peak memory is a few hundred records and their artwork, not a library.
const BATCH: usize = 256;

/// Depth limit for the walk. A music tree is Artist/Album/Disc at worst; past
/// this is a symlink loop or a mistake, and the walk should end rather than
/// wander.
const MAX_DEPTH: usize = 16;

/// Upper bound on files considered in one scan, so a root accidentally set to
/// `C:\` degrades to a truncated library rather than an unbounded walk.
const MAX_FILES: usize = 500_000;

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error(transparent)]
    Db(#[from] db::DbError),
    #[error("scan cancelled")]
    Cancelled,
}

/// Live counters for the UI. Written by the scan thread, read by the command
/// handler; all relaxed, because each field stands alone and a progress bar
/// does not need a consistent cross-field snapshot.
#[derive(Debug, Default)]
pub struct ScanState {
    running: AtomicBool,
    cancel: AtomicBool,
    files_seen: AtomicU64,
    tracks_written: AtomicU64,
    tracks_removed: AtomicU64,
    /// Candidate files the walk found, so the UI can show "n of m".
    files_total: AtomicU64,
}

/// Snapshot of [`ScanState`], as the UI sees it.
#[derive(Debug, Clone, Copy, Serialize, Default)]
pub struct ScanProgress {
    pub running: bool,
    pub files_seen: u64,
    pub files_total: u64,
    pub tracks_written: u64,
    pub tracks_removed: u64,
}

impl ScanState {
    pub fn snapshot(&self) -> ScanProgress {
        ScanProgress {
            running: self.running.load(Ordering::Relaxed),
            files_seen: self.files_seen.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            tracks_written: self.tracks_written.load(Ordering::Relaxed),
            tracks_removed: self.tracks_removed.load(Ordering::Relaxed),
        }
    }

    /// True if a scan is already in flight. The caller uses this to refuse a
    /// second one rather than having two scanners fight over the same rows.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Ask the running scan to stop at the next batch boundary. Stopping mid
    /// transaction is not offered: a committed batch is always consistent.
    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn begin(&self) {
        self.cancel.store(false, Ordering::Relaxed);
        self.files_seen.store(0, Ordering::Relaxed);
        self.files_total.store(0, Ordering::Relaxed);
        self.tracks_written.store(0, Ordering::Relaxed);
        self.tracks_removed.store(0, Ordering::Relaxed);
        self.running.store(true, Ordering::Relaxed);
    }

    fn finish(&self) {
        self.running.store(false, Ordering::Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// What one scan did.
#[derive(Debug, Clone, Copy, Serialize, Default)]
pub struct ScanSummary {
    pub files_seen: u64,
    pub tracks_written: u64,
    pub tracks_removed: u64,
    /// True when the walk hit [`MAX_FILES`] and stopped early.
    pub truncated: bool,
}

/// Scan `roots` into `conn`, caching artwork under `cache_dir`.
///
/// Blocking and long-running: call it on a worker thread, never on a command
/// handler. Progress lands in `state` as it goes.
pub fn scan(
    conn: &mut Connection,
    roots: &[PathBuf],
    cache_dir: &Path,
    state: &ScanState,
) -> Result<ScanSummary, ScanError> {
    state.begin();
    let result = scan_inner(conn, roots, cache_dir, state);
    state.finish();
    result
}

fn scan_inner(
    conn: &mut Connection,
    roots: &[PathBuf],
    cache_dir: &Path,
    state: &ScanState,
) -> Result<ScanSummary, ScanError> {
    let mut summary = ScanSummary::default();

    let (found, truncated) = walk_roots(roots, state);
    summary.truncated = truncated;
    summary.files_seen = found.len() as u64;
    state.files_total.store(found.len() as u64, Ordering::Relaxed);

    // Stop here, before the vanished-file sweep below: a cancelled walk returns
    // a partial list, and the sweep would read every file it never reached as
    // deleted from disk and remove it from the library.
    if state.cancelled() {
        return Err(ScanError::Cancelled);
    }

    let changed = changed_paths(conn, &found)?;
    // Files the change check cleared are already done as far as the user is
    // concerned; without this an unchanged rescan ends reading "0 of 10000".
    state.files_seen.store((found.len() - changed.len()) as u64, Ordering::Relaxed);

    for chunk in changed.chunks(BATCH) {
        if state.cancelled() {
            return Err(ScanError::Cancelled);
        }
        // The one parallel step: each file is an independent parse and an
        // independent image decode, and nothing here touches the database.
        let records: Vec<TrackRecord> =
            chunk.par_iter().map(|path| record_for(path, cache_dir)).collect();
        let written = db::upsert_batch(conn, &records)?;
        summary.tracks_written += written as u64;
        state.tracks_written.fetch_add(written as u64, Ordering::Relaxed);
        state.files_seen.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }

    // Anything the database holds under a root but the walk did not see is
    // gone from disk. Done after the writes so an interrupted scan loses
    // nothing: worst case a deleted file lingers until the next scan.
    let on_disk: HashSet<&str> = found.iter().map(|p| p.as_str()).collect();
    let mut vanished: Vec<String> = Vec::new();
    for root in roots {
        let root = root.display().to_string();
        for known in db::paths_under(conn, &root)? {
            if !on_disk.contains(known.as_str()) {
                vanished.push(known);
            }
        }
    }
    if !vanished.is_empty() {
        let removed = db::delete_paths(conn, &vanished)?;
        summary.tracks_removed = removed as u64;
        state.tracks_removed.store(removed as u64, Ordering::Relaxed);
    }

    // Housekeeping, after the last write of the scan and before the thread
    // ends: a re-tagged file changes its thumbnail key and a deleted one takes
    // its cover with it, so this is the moment the cache has orphans in it.
    // Neither of these is allowed to fail the scan — the library is correct
    // either way, and the next scan tries again.
    match artwork::sweep_orphans(cache_dir, conn) {
        Ok(0) => {}
        Ok(n) => tracing::info!(removed = n, "swept orphaned thumbnails"),
        Err(e) => tracing::warn!(error = %e, "thumbnail sweep failed"),
    }
    // The write-ahead log only auto-checkpoints on a write commit, so without
    // this the log a scan produced sits there until the *next* scan writes.
    if let Err(e) = db::checkpoint_truncate(conn) {
        tracing::warn!(error = %e, "wal checkpoint failed");
    }

    Ok(summary)
}

/// Walk every root and return the playable files, as strings in the same form
/// the database stores.
///
/// Symlinks are not followed: a link into a parent directory is a loop, and
/// following one is how a scanner ends up indexing the same album forever.
/// Unreadable directories are skipped rather than failing the scan.
fn walk_roots(roots: &[PathBuf], state: &ScanState) -> (Vec<String>, bool) {
    let mut found: Vec<String> = Vec::new();
    let mut truncated = false;

    'roots: for root in roots {
        for entry in WalkDir::new(root).max_depth(MAX_DEPTH).follow_links(false).into_iter() {
            if state.cancelled() {
                break 'roots;
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_file() || !is_audio(entry.path()) {
                continue;
            }
            if found.len() >= MAX_FILES {
                truncated = true;
                break 'roots;
            }
            found.push(entry.path().display().to_string());
            state.files_total.store(found.len() as u64, Ordering::Relaxed);
        }
    }

    found.sort_unstable();
    found.dedup();
    (found, truncated)
}

/// Narrow the walk's output to the files whose tags actually need re-reading.
///
/// Size **and** mtime, because either alone is forgeable by ordinary tools: a
/// tag editor rewrites a file keeping its size, and a copy preserves mtime
/// while changing nothing else. Together they catch every edit a listener will
/// make without reading a byte of the file.
///
/// And [`tags::TAG_REV`], because the file is only half the question. The other
/// half is whether *this build* already read it as well as it can: a fixed tag
/// reader has to be allowed to claim a file the filesystem says is untouched,
/// or fixing the reader does nothing for anybody who has already scanned. Rows
/// written before the stamp existed carry 0 and are therefore all re-read once.
fn changed_paths(conn: &Connection, found: &[String]) -> Result<Vec<String>, ScanError> {
    let mut changed = Vec::new();
    for path in found {
        let stat = std::fs::metadata(path).ok();
        let size = stat.as_ref().map(|m| m.len() as i64).unwrap_or(0);
        let mtime = stat.as_ref().and_then(modified_unix).unwrap_or(0);

        match db::stat_of(conn, path)? {
            Some((known_size, known_mtime, known_rev))
                if known_size == size && known_mtime == mtime && known_rev >= tags::TAG_REV => {}
            _ => changed.push(path.clone()),
        }
    }
    Ok(changed)
}

fn modified_unix(meta: &std::fs::Metadata) -> Option<i64> {
    let modified = meta.modified().ok()?;
    let secs = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok()
}

/// Build the database row for one file: tags, filesystem facts, and a cached
/// thumbnail of whatever art it has.
///
/// Embedded art wins over folder art, because a compilation's per-track covers
/// are deliberate and a `cover.jpg` beside it is a fallback.
fn record_for(path: &str, cache_dir: &Path) -> TrackRecord {
    let as_path = Path::new(path);
    let tags = tags::read(as_path);
    let meta = std::fs::metadata(as_path).ok();

    let art = tags.art.or_else(|| artwork::folder_art(as_path));
    let artwork_id = art.and_then(|bytes| artwork::cache_thumbnail(cache_dir, &bytes));

    TrackRecord {
        path: path.to_string(),
        folder: as_path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        title: tags.title.unwrap_or_else(|| tags::title_from_path(as_path)),
        artist: tags.artist.unwrap_or_default(),
        album_artist: tags.album_artist.unwrap_or_default(),
        album: tags.album.unwrap_or_default(),
        genre: tags.genre.unwrap_or_default(),
        year: tags.year,
        track_no: tags.track_no,
        track_total: tags.track_total,
        disc_no: tags.disc_no,
        disc_total: tags.disc_total,
        duration: tags.duration,
        sample_rate: tags.sample_rate,
        bit_depth: tags.bit_depth,
        channels: tags.channels,
        codec: tags.codec,
        size_bytes: meta.as_ref().map(|m| m.len() as i64).unwrap_or(0),
        mtime: meta.as_ref().and_then(modified_unix).unwrap_or(0),
        artwork_id,
        tag_rev: tags::TAG_REV,
    }
}

/// Shared handle to a scan's state, held by the app and by the scan thread.
pub type SharedScanState = Arc<ScanState>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decoder::write_pattern_wav;

    fn tree(root: &Path, files: &[&str]) {
        for file in files {
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("creating the fixture directory");
            }
            write_pattern_wav(&path, 44_100, 2, 16, 1_000);
        }
    }

    fn scan_into(conn: &mut Connection, root: &Path, cache: &Path) -> ScanSummary {
        let state = ScanState::default();
        scan(conn, &[root.to_path_buf()], cache, &state).expect("scan")
    }

    #[test]
    fn a_tree_scans_into_tracks_with_titles_from_file_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["Album/01.wav", "Album/02.wav", "Other/03.wav"]);
        // Not audio, and not a format with a decoder: neither may be indexed.
        std::fs::write(dir.path().join("Album/notes.txt"), b"x").expect("decoy");
        std::fs::write(dir.path().join("Album/track.ape"), b"x").expect("decoy");

        let mut conn = db::open_in_memory().expect("database");
        let summary = scan_into(&mut conn, dir.path(), &cache);

        assert_eq!(summary.files_seen, 3, "only the playable files");
        assert_eq!(summary.tracks_written, 3);
        assert_eq!(db::stats(&conn).expect("stats").tracks, 3);

        let hits = db::search(&conn, "01", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "01", "an untagged file is titled by its stem");
        assert_eq!(hits[0].artist, "", "artist must not be guessed from the path");
        assert!(hits[0].duration > 0.0, "duration comes from the file");
    }

    #[test]
    fn rescanning_an_unchanged_tree_writes_nothing_and_duplicates_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["a.wav", "b.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        assert_eq!(scan_into(&mut conn, dir.path(), &cache).tracks_written, 2);

        let again = scan_into(&mut conn, dir.path(), &cache);
        assert_eq!(again.tracks_written, 0, "unchanged files must not be re-read");
        assert_eq!(again.files_seen, 2, "but they are still seen");
        assert_eq!(db::stats(&conn).expect("stats").tracks, 2, "dedup on rescan");
    }

    #[test]
    fn an_edited_file_is_picked_up_on_rescan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["a.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        scan_into(&mut conn, dir.path(), &cache);

        // Same path, different length: the size half of the change check.
        write_pattern_wav(&dir.path().join("a.wav"), 44_100, 2, 16, 5_000);
        assert_eq!(scan_into(&mut conn, dir.path(), &cache).tracks_written, 1);
        assert_eq!(db::stats(&conn).expect("stats").tracks, 1);
    }

    #[test]
    fn a_deleted_file_leaves_the_library_on_rescan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["keep.wav", "gone.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        scan_into(&mut conn, dir.path(), &cache);
        std::fs::remove_file(dir.path().join("gone.wav")).expect("removing");

        let summary = scan_into(&mut conn, dir.path(), &cache);
        assert_eq!(summary.tracks_removed, 1);
        assert_eq!(db::stats(&conn).expect("stats").tracks, 1);
        assert!(db::search(&conn, "gone", 10).expect("search").is_empty());
    }

    #[test]
    fn a_subdirectory_is_descended_into_unlike_the_folder_listing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["Artist/Album/Disc 1/01.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        assert_eq!(scan_into(&mut conn, dir.path(), &cache).tracks_written, 1);
    }

    #[test]
    fn a_cancelled_scan_stops_and_reports_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["a.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        state.request_cancel();
        // `begin` clears the flag, so cancel again from another angle: a scan
        // asked to stop before it starts must still stop at the first batch.
        let roots = [dir.path().to_path_buf()];
        state.begin();
        state.request_cancel();
        let err = scan_inner(&mut conn, &roots, &cache, &state).expect_err("should cancel");
        state.finish();
        assert!(matches!(err, ScanError::Cancelled), "got {err:?}");
        assert_eq!(db::stats(&conn).expect("stats").tracks, 0);
    }

    /// The phase's own target: a 10k-file tree scans, dedups on rescan, and
    /// searches instantly.
    ///
    /// Ignored by default — it writes ten thousand files, which is slow on a
    /// laptop disk and rude to a CI runner. Run it deliberately:
    ///
    /// ```sh
    /// cargo test --manifest-path src-tauri/Cargo.toml ten_thousand \
    ///   -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "writes 10k files; run explicitly to check the phase 3 target"]
    fn a_ten_thousand_file_tree_scans_and_rescans() {
        const ALBUMS: usize = 100;
        const PER_ALBUM: usize = 100;

        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        let build = std::time::Instant::now();
        for album in 0..ALBUMS {
            let album_dir = dir.path().join(format!("Artist {:02}/Album {album:02}", album % 20));
            std::fs::create_dir_all(&album_dir).expect("album directory");
            for track in 0..PER_ALBUM {
                write_pattern_wav(&album_dir.join(format!("{track:03}.wav")), 44_100, 2, 16, 64);
            }
        }
        println!("built {} files in {:?}", ALBUMS * PER_ALBUM, build.elapsed());

        let mut conn = db::open_in_memory().expect("database");

        let first = std::time::Instant::now();
        let summary = scan_into(&mut conn, dir.path(), &cache);
        let scan_time = first.elapsed();
        println!("scan: {summary:?} in {scan_time:?}");
        assert_eq!(summary.files_seen, (ALBUMS * PER_ALBUM) as u64);
        assert_eq!(summary.tracks_written, (ALBUMS * PER_ALBUM) as u64);
        assert!(!summary.truncated);

        let second = std::time::Instant::now();
        let again = scan_into(&mut conn, dir.path(), &cache);
        let rescan_time = second.elapsed();
        println!("rescan: {again:?} in {rescan_time:?}");
        assert_eq!(again.tracks_written, 0, "an unchanged rescan must re-read nothing");
        assert_eq!(
            db::stats(&conn).expect("stats").tracks,
            (ALBUMS * PER_ALBUM) as i64,
            "rescan must not duplicate"
        );

        let search = std::time::Instant::now();
        let hits = db::search(&conn, "001", 50).expect("search");
        let search_time = search.elapsed();
        println!("search: {} hits in {search_time:?}", hits.len());
        assert!(!hits.is_empty());
        // "Instantly" means it is not scanning the table: the FTS index should
        // answer in single-digit milliseconds even on a cold cache.
        assert!(search_time < std::time::Duration::from_millis(250), "search took {search_time:?}");
    }

    #[test]
    fn progress_reports_what_the_walk_and_the_writes_did() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["a.wav", "b.wav", "c.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        scan(&mut conn, &[dir.path().to_path_buf()], &cache, &state).expect("scan");

        let progress = state.snapshot();
        assert!(!progress.running, "a finished scan must not report running");
        assert_eq!(progress.files_total, 3);
        assert_eq!(progress.tracks_written, 3);
    }

    /// Scan a real directory of real music and report what came out of it.
    ///
    /// Synthetic fixtures prove the pipeline runs; they cannot prove it reads
    /// the tags that software written over twenty-five years actually wrote —
    /// ID3v2.2 through v2.4, Vorbis comments in mixed case, MP4 atoms, dates
    /// written six different ways, covers as JPEG and PNG. This points the
    /// whole pipeline at a directory and prints the coverage, so a regression
    /// in tag reading shows up as a number rather than as a blank screen.
    ///
    /// Needs a path, so it is ignored by default:
    ///
    /// ```sh
    /// AUVYRIX_SCAN_DIR="C:\Users\you\Music" cargo test     ///   --manifest-path src-tauri/Cargo.toml --lib     ///   a_real_directory_of_music -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "needs AUVYRIX_SCAN_DIR pointing at a real directory of music"]
    fn a_real_directory_of_music_reads_its_tags_and_its_artwork() {
        let Ok(root) = std::env::var("AUVYRIX_SCAN_DIR") else {
            eprintln!("set AUVYRIX_SCAN_DIR to a directory of music");
            return;
        };
        let root = PathBuf::from(root);
        assert!(root.is_dir(), "{} is not a directory", root.display());

        let cache = tempfile::tempdir().expect("temp dir");
        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();

        let started = std::time::Instant::now();
        let summary = scan(&mut conn, std::slice::from_ref(&root), cache.path(), &state)
            .expect("scanning the directory");
        let elapsed = started.elapsed();

        let tracks = db::folder_tracks(&conn, &root.display().to_string(), 10_000)
            .expect("the directory's rows");

        let with = |count: usize| (count as f64) * 100.0 / (tracks.len().max(1) as f64);
        let titled = tracks.iter().filter(|t| !t.title.is_empty()).count();
        let artists = tracks.iter().filter(|t| !t.artist.is_empty()).count();
        let albums = tracks.iter().filter(|t| !t.album.is_empty()).count();
        let album_artists = tracks.iter().filter(|t| !t.album_artist.is_empty()).count();
        let genres = tracks.iter().filter(|t| !t.genre.is_empty()).count();
        let years = tracks.iter().filter(|t| t.year.is_some()).count();
        let totals = tracks.iter().filter(|t| t.track_total.is_some()).count();
        let art = tracks.iter().filter(|t| t.artwork_id.is_some()).count();
        let durations = tracks.iter().filter(|t| t.duration > 0.0).count();

        println!(
            "
{} — {} files in {elapsed:?}",
            root.display(),
            summary.files_seen
        );
        println!("  rows in this directory: {}", tracks.len());
        println!("  title        {titled:>5} ({:.1}%)", with(titled));
        println!("  artist       {artists:>5} ({:.1}%)", with(artists));
        println!("  album        {albums:>5} ({:.1}%)", with(albums));
        println!("  album artist {album_artists:>5} ({:.1}%)", with(album_artists));
        println!("  genre        {genres:>5} ({:.1}%)", with(genres));
        println!("  year         {years:>5} ({:.1}%)", with(years));
        println!("  track total  {totals:>5} ({:.1}%)", with(totals));
        println!("  artwork      {art:>5} ({:.1}%)", with(art));
        println!("  duration     {durations:>5} ({:.1}%)", with(durations));

        let cached = std::fs::read_dir(cache.path()).map(|d| d.count()).unwrap_or(0);
        println!("  distinct covers cached: {cached}");

        for track in tracks.iter().take(8) {
            println!(
                "  {:>5} | {:<34.34} | {:<22.22} | {:<22.22} | {} | {}",
                track.track_no.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
                track.title,
                track.artist,
                track.album,
                track.codec,
                if track.artwork_id.is_some() { "art" } else { "no art" }
            );
        }

        assert!(!tracks.is_empty(), "a directory of music must produce rows");
        assert_eq!(titled, tracks.len(), "every row has a title, even if it is a file name");
    }
}
