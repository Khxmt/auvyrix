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

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use rayon::prelude::*;
use rusqlite::Connection;
use serde::Serialize;
use walkdir::WalkDir;

use super::db::{self, TrackRecord};
use super::{artwork, is_audio, normalise_separators, tags};

/// Extensions that name a video whatever track list they carry. Counted as
/// skipped by the walk rather than silently passed over, so the scan summary
/// can say how many videos were left alone. `.mp4`/`.m4a` are deliberately
/// absent: both spell audio-only files too, and those are told apart by
/// [`tags::mp4_has_video_track`] instead of by extension.
const VIDEO_EXTENSIONS: [&str; 16] = [
    "mkv", "avi", "mov", "wmv", "webm", "mpg", "mpeg", "m4v", "flv", "3gp", "3g2", "ts", "mts",
    "m2ts", "vob", "asf",
];

/// Directory names Windows reserves for itself. A music root set to a drive
/// letter would otherwise be walked into them; they cannot hold the user's
/// music, and listing them costs permission errors.
const SYSTEM_DIR_NAMES: [&str; 3] = ["$recycle.bin", "system volume information", "config.msi"];

/// How many log lines a scan keeps for the UI. Bounded so a pathological tree
/// (ten thousand unreadable folders) cannot grow the snapshot the UI polls
/// every quarter second; the oldest lines fall off, which is the right end to
/// lose — the tail is where the current folder is.
const MAX_LOG_LINES: usize = 240;

/// Walk errors worth an individual log line. Past this the counter still
/// climbs; only the per-entry lines stop, and the walk's closing line reports
/// the total. A tree of ten thousand locked folders gets one summary, not ten
/// thousand near-identical warnings evicting everything useful from the ring.
const MAX_LOGGED_WALK_ERRORS: u64 = 20;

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

/// One line of the scan log the UI shows live. `level` is `"info"`, `"warn"`
/// or `"error"` — a string rather than an enum so an unknown level renders as
/// text instead of failing the whole snapshot.
#[derive(Debug, Clone, Serialize)]
pub struct ScanLogEntry {
    pub seq: u64,
    pub level: String,
    pub message: String,
}

/// The lock-held half of [`ScanState`]: the phase, where the walk currently
/// is, and the log ring. One lock for all three so a snapshot never pairs a
/// phase with another phase's path. Never held across I/O, and never taken on
/// the audio callback (this is scan-thread state, like the rest of the type).
#[derive(Debug, Default)]
struct ScanMeta {
    phase: String,
    current_path: String,
    roots_total: u64,
    roots_done: u64,
    logs: VecDeque<ScanLogEntry>,
    next_seq: u64,
}

/// Live counters for the UI. Written by the scan thread, read by the command
/// handler; the counters are relaxed atomics, because each field stands alone
/// and a progress bar does not need a consistent cross-field snapshot. The
/// phase, current path and log ring sit behind one mutex (which a snapshot
/// takes briefly to clone the tail) because they are read together.
#[derive(Debug, Default)]
pub struct ScanState {
    running: AtomicBool,
    cancel: AtomicBool,
    files_seen: AtomicU64,
    tracks_written: AtomicU64,
    tracks_removed: AtomicU64,
    /// Candidate files the walk found, so the UI can show "n of m".
    files_total: AtomicU64,
    /// Directories entered (roots included), so the walk phase can report
    /// movement before the file total means anything.
    dirs_seen: AtomicU64,
    /// Files the change check cleared without re-reading their tags.
    unchanged: AtomicU64,
    /// Video files left alone: video extensions, plus MP4-family files whose
    /// container declares a `vide` track.
    videos_skipped: AtomicU64,
    /// Audio-looking files skipped as unusable: zero-byte, or a path that is
    /// not valid Unicode and so cannot be a database key.
    files_skipped: AtomicU64,
    /// Directories pruned below a root: hidden+system, or a reserved name.
    dirs_skipped: AtomicU64,
    /// Entries the walk could not read (unreadable folder, vanished root).
    errors: AtomicU64,
    meta: Mutex<ScanMeta>,
}

/// Snapshot of [`ScanState`], as the UI sees it.
///
/// `phase` is `"walking"`, `"checking"`, `"reading"`, `"removing"`, `"done"`,
/// `"cancelled"` or `"failed"` (`"idle"` before the first scan). While the
/// phase is `walking`, `files_total` is still growing, so the UI must treat
/// the bar as indeterminate rather than dividing by a moving total.
#[derive(Debug, Clone, Serialize, Default)]
pub struct ScanProgress {
    pub running: bool,
    pub phase: String,
    pub files_seen: u64,
    pub files_total: u64,
    pub tracks_written: u64,
    pub tracks_removed: u64,
    pub dirs_seen: u64,
    pub unchanged: u64,
    pub videos_skipped: u64,
    pub files_skipped: u64,
    pub dirs_skipped: u64,
    pub errors: u64,
    pub roots_total: u64,
    pub roots_done: u64,
    /// Folder or file the scan is currently on; empty when it is between steps.
    pub current_path: String,
    /// The tail of the scan log, oldest first. Kept after the scan ends so
    /// the last run's account stays readable until the next one starts.
    pub logs: Vec<ScanLogEntry>,
}

impl ScanState {
    pub fn snapshot(&self) -> ScanProgress {
        let meta = self.meta.lock();
        ScanProgress {
            running: self.running.load(Ordering::Relaxed),
            phase: if meta.phase.is_empty() { "idle".to_string() } else { meta.phase.clone() },
            files_seen: self.files_seen.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            tracks_written: self.tracks_written.load(Ordering::Relaxed),
            tracks_removed: self.tracks_removed.load(Ordering::Relaxed),
            dirs_seen: self.dirs_seen.load(Ordering::Relaxed),
            unchanged: self.unchanged.load(Ordering::Relaxed),
            videos_skipped: self.videos_skipped.load(Ordering::Relaxed),
            files_skipped: self.files_skipped.load(Ordering::Relaxed),
            dirs_skipped: self.dirs_skipped.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            roots_total: meta.roots_total,
            roots_done: meta.roots_done,
            current_path: meta.current_path.clone(),
            logs: meta.logs.iter().cloned().collect(),
        }
    }

    fn set_phase(&self, phase: &str) {
        self.meta.lock().phase = phase.to_string();
    }

    fn set_current(&self, path: &str) {
        self.meta.lock().current_path = path.to_string();
    }

    fn log(&self, level: &str, message: String) {
        let mut meta = self.meta.lock();
        meta.next_seq += 1;
        let seq = meta.next_seq;
        meta.logs.push_back(ScanLogEntry { seq, level: level.to_string(), message });
        while meta.logs.len() > MAX_LOG_LINES {
            meta.logs.pop_front();
        }
    }

    fn log_info(&self, message: String) {
        self.log("info", message);
    }

    fn log_warn(&self, message: String) {
        self.log("warn", message);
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
        self.dirs_seen.store(0, Ordering::Relaxed);
        self.unchanged.store(0, Ordering::Relaxed);
        self.videos_skipped.store(0, Ordering::Relaxed);
        self.files_skipped.store(0, Ordering::Relaxed);
        self.dirs_skipped.store(0, Ordering::Relaxed);
        self.errors.store(0, Ordering::Relaxed);
        {
            let mut meta = self.meta.lock();
            meta.phase = "walking".to_string();
            meta.current_path.clear();
            meta.roots_total = 0;
            meta.roots_done = 0;
            meta.logs.clear();
            meta.next_seq = 0;
        }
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
    pub dirs_seen: u64,
    pub unchanged: u64,
    pub videos_skipped: u64,
    pub files_skipped: u64,
    pub dirs_skipped: u64,
    pub errors: u64,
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
    // The terminal phase is set here, where the outcome is known, rather than
    // in `finish`: `begin` of the *next* scan is what clears it.
    match &result {
        Ok(_) => state.set_phase("done"),
        Err(ScanError::Cancelled) => {
            state.set_phase("cancelled");
            state.log_warn(
                "Scan cancelled. Batches already written are kept; no tracks were removed."
                    .to_string(),
            );
        }
        Err(e) => {
            state.set_phase("failed");
            state.log("error", format!("Scan failed: {e}"));
        }
    }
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

    // One spelling and no root inside another, before anything walks: a
    // settings file edited by hand can hold both `C:\Music` and
    // `C:\Music\Rock`, and walking both would count Rock twice and report a
    // total the deduplicated list then contradicts.
    let roots = dedup_roots(roots, state);
    {
        let mut meta = state.meta.lock();
        meta.roots_total = roots.len() as u64;
        meta.roots_done = 0;
    }
    state.log_info(format!(
        "Scan started — {} folder{} (subfolders included, videos skipped).",
        roots.len(),
        if roots.len() == 1 { "" } else { "s" }
    ));

    let (found, truncated) = walk_roots(&roots, state);
    summary.truncated = truncated;
    summary.files_seen = found.len() as u64;
    state.files_total.store(found.len() as u64, Ordering::Relaxed);
    if truncated {
        state.log_warn(format!(
            "Stopped after {MAX_FILES} files; the rest of these folders was not scanned."
        ));
    }
    state.log_info(format!(
        "Walk complete — {} audio file{} in {} folder{}; {} video{} skipped, {} unreadable entr{}.",
        found.len(),
        if found.len() == 1 { "" } else { "s" },
        state.dirs_seen.load(Ordering::Relaxed),
        if state.dirs_seen.load(Ordering::Relaxed) == 1 { "" } else { "s" },
        state.videos_skipped.load(Ordering::Relaxed),
        if state.videos_skipped.load(Ordering::Relaxed) == 1 { "" } else { "s" },
        state.errors.load(Ordering::Relaxed),
        if state.errors.load(Ordering::Relaxed) == 1 { "y" } else { "ies" },
    ));

    // Stop here, before the vanished-file sweep below: a cancelled walk returns
    // a partial list, and the sweep would read every file it never reached as
    // deleted from disk and remove it from the library.
    if state.cancelled() {
        return Err(ScanError::Cancelled);
    }

    state.set_phase("checking");
    let changed = changed_paths(conn, &found)?;
    let unchanged = (found.len() - changed.len()) as u64;
    state.unchanged.store(unchanged, Ordering::Relaxed);
    // Files the change check cleared are already done as far as the user is
    // concerned; without this an unchanged rescan ends reading "0 of 10000".
    state.files_seen.store(unchanged, Ordering::Relaxed);
    state.log_info(format!(
        "Checked {} file{} — {unchanged} unchanged, {} to read.",
        found.len(),
        if found.len() == 1 { "" } else { "s" },
        changed.len()
    ));

    state.set_phase("reading");
    // Milestones for the log, independent of the (much finer) progress polls:
    // a line per thousand files read is a readable account of a long scan
    // without evicting the walk's lines from the ring.
    let mut next_milestone = 1000u64;
    for chunk in changed.chunks(BATCH) {
        if state.cancelled() {
            return Err(ScanError::Cancelled);
        }
        if let Some(last) = chunk.last() {
            state.set_current(last);
        }
        // The one parallel step: each file is an independent parse and an
        // independent image decode, and nothing here touches the database.
        let records: Vec<TrackRecord> =
            chunk.par_iter().map(|path| record_for(path, cache_dir)).collect();
        let written = db::upsert_batch(conn, &records)?;
        summary.tracks_written += written as u64;
        state.tracks_written.fetch_add(written as u64, Ordering::Relaxed);
        state.files_seen.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        let read_so_far = state.files_seen.load(Ordering::Relaxed) - unchanged;
        if read_so_far >= next_milestone {
            state.log_info(format!(
                "Read {read_so_far} of {} changed file{}…",
                changed.len(),
                if changed.len() == 1 { "" } else { "s" }
            ));
            next_milestone += 1000;
        }
    }
    if !changed.is_empty() {
        state.log_info(format!(
            "Read {} changed file{}.",
            changed.len(),
            if changed.len() == 1 { "" } else { "s" }
        ));
    }

    state.set_phase("removing");
    // Anything the database holds under a root but the walk did not see is
    // gone from disk. Done after the writes so an interrupted scan loses
    // nothing: worst case a deleted file lingers until the next scan.
    let on_disk: HashSet<&str> = found.iter().map(|p| p.as_str()).collect();
    let mut vanished: Vec<String> = Vec::new();
    for root in &roots {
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
        state.log_info(format!(
            "Removed {removed} track{} whose files are no longer on disk.",
            if removed == 1 { "" } else { "s" }
        ));
    }

    // Housekeeping, after the last write of the scan and before the thread
    // ends: a re-tagged file changes its thumbnail key and a deleted one takes
    // its cover with it, so this is the moment the cache has orphans in it.
    // Neither of these is allowed to fail the scan — the library is correct
    // either way, and the next scan tries again.
    // Copies first: the sweep deletes pictures that only an outdated copy names.
    if let Err(e) = db::refresh_copied_covers(conn) {
        tracing::warn!(error = %e, "covers in playlists were not refreshed");
    }
    match artwork::sweep_orphans(cache_dir, conn) {
        Ok(0) => {}
        Ok(n) => tracing::info!(removed = n, "swept orphaned thumbnails"),
        Err(e) => {
            tracing::warn!(error = %e, "thumbnail sweep failed");
            state.log_warn(format!("Thumbnail sweep failed: {e}"));
        }
    }
    // The write-ahead log only auto-checkpoints on a write commit, so without
    // this the log a scan produced sits there until the *next* scan writes.
    if let Err(e) = db::checkpoint_truncate(conn) {
        tracing::warn!(error = %e, "wal checkpoint failed");
        state.log_warn(format!("Database checkpoint failed: {e}"));
    }

    summary.dirs_seen = state.dirs_seen.load(Ordering::Relaxed);
    summary.unchanged = state.unchanged.load(Ordering::Relaxed);
    summary.videos_skipped = state.videos_skipped.load(Ordering::Relaxed);
    summary.files_skipped = state.files_skipped.load(Ordering::Relaxed);
    summary.dirs_skipped = state.dirs_skipped.load(Ordering::Relaxed);
    summary.errors = state.errors.load(Ordering::Relaxed);
    state.set_current("");
    state.log_info(format!(
        "Scan finished — {} written, {} removed, {} unchanged; {} video{} skipped.",
        summary.tracks_written,
        summary.tracks_removed,
        summary.unchanged,
        summary.videos_skipped,
        if summary.videos_skipped == 1 { "" } else { "s" }
    ));

    Ok(summary)
}

/// Lower-case path components, for root comparisons. Component-wise rather
/// than string-prefix-wise, so `C:\Music2` is not inside `C:\Music`.
fn root_components(path: &Path) -> Vec<String> {
    path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect()
}

/// Drop roots already covered by another root, and normalise separator
/// spelling so every path the walk yields matches the database's keys.
///
/// The settings writer refuses a nested root at add time, but the file can be
/// hand-edited and older builds left copies behind; the scan is where a
/// duplicate walk would actually cost the user time and corrupt the counts.
fn dedup_roots(roots: &[PathBuf], state: &ScanState) -> Vec<PathBuf> {
    let mut indexed: Vec<(Vec<String>, PathBuf)> = roots
        .iter()
        .map(|r| (root_components(r), normalise_separators(r)))
        .filter(|(components, _)| !components.is_empty())
        .collect();
    // Parents first, so a nested root is always judged against a kept one.
    indexed.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));

    let mut kept: Vec<(Vec<String>, PathBuf)> = Vec::new();
    for (components, path) in indexed {
        if let Some((_, covering)) =
            kept.iter().find(|(k, _)| k.len() <= components.len() && components[..k.len()] == k[..])
        {
            state.log_warn(format!(
                "Skipping {} — already covered by {}.",
                path.display(),
                covering.display()
            ));
            continue;
        }
        kept.push((components, path));
    }
    kept.into_iter().map(|(_, path)| path).collect()
}

/// Whether `path`'s extension names a video outright.
fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.as_str()))
}

/// Whether a directory below a root is one the walk should not enter:
/// hidden *and* system (the same pair the folder listing hides), or a name
/// Windows reserves. The root itself is never judged — a user who configured
/// a hidden folder meant it.
#[cfg(windows)]
fn is_pruned_dir(entry: &walkdir::DirEntry) -> bool {
    use walkdir::os::windows::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

    let name = entry.file_name().to_string_lossy().to_lowercase();
    if SYSTEM_DIR_NAMES.contains(&name.as_str()) {
        return true;
    }
    entry.metadata().is_ok_and(|m| {
        let attrs = m.file_attributes();
        attrs & FILE_ATTRIBUTE_HIDDEN != 0 && attrs & FILE_ATTRIBUTE_SYSTEM != 0
    })
}

#[cfg(not(windows))]
fn is_pruned_dir(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy().to_lowercase();
    SYSTEM_DIR_NAMES.contains(&name.as_str())
}

/// Walk every root and return the playable files, as strings in the same form
/// the database stores.
///
/// Symlinks are not followed: a link into a parent directory is a loop, and
/// following one is how a scanner ends up indexing the same album forever.
/// Unreadable directories are counted and logged rather than failing the
/// scan. Videos are skipped (by extension, and for MP4-family files by the
/// container's own track table), as are zero-byte audio files and paths that
/// are not valid Unicode — a lossy spelling would name a file that does not
/// exist, which is the same reasoning the folder listing follows.
fn walk_roots(roots: &[PathBuf], state: &ScanState) -> (Vec<String>, bool) {
    let mut found: Vec<String> = Vec::new();
    let mut truncated = false;

    'roots: for (index, root) in roots.iter().enumerate() {
        state.log_info(format!("Folder {} of {}: {}", index + 1, roots.len(), root.display()));
        state.set_current(&root.display().to_string());
        if !root.is_dir() {
            let n = state.errors.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= MAX_LOGGED_WALK_ERRORS {
                state.log_warn(format!("Skipping {} — not a readable folder.", root.display()));
            }
            continue;
        }

        let walker = WalkDir::new(root)
            .max_depth(MAX_DEPTH)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 || !entry.file_type().is_dir() {
                    entry.depth() != 0 || entry.file_type().is_dir()
                } else if is_pruned_dir(entry) {
                    let n = state.dirs_skipped.fetch_add(1, Ordering::Relaxed) + 1;
                    if n <= MAX_LOGGED_WALK_ERRORS {
                        state.log_warn(format!(
                            "Skipping system folder {}.",
                            entry.path().display()
                        ));
                    }
                    false
                } else {
                    true
                }
            });
        for entry in walker {
            if state.cancelled() {
                break 'roots;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    let n = state.errors.fetch_add(1, Ordering::Relaxed) + 1;
                    if n <= MAX_LOGGED_WALK_ERRORS {
                        let where_ = e
                            .path()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "an entry".to_string());
                        state.log_warn(format!("Skipping unreadable {where_}: {e}"));
                    }
                    continue;
                }
            };

            if entry.file_type().is_dir() {
                state.dirs_seen.fetch_add(1, Ordering::Relaxed);
                state.set_current(&entry.path().display().to_string());
                continue;
            }
            if !entry.file_type().is_file() || entry.depth() == 0 {
                continue;
            }

            let path = entry.path();
            if is_video(path) {
                let n = state.videos_skipped.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= 3 {
                    state.log_info(format!("Skipping video {}.", path.display()));
                }
                continue;
            }
            if !is_audio(path) {
                continue;
            }
            // MP4-family: the extension cannot separate a music video from an
            // audio-only file, so the container's track table does.
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
            if (ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("m4a"))
                && tags::mp4_has_video_track(path)
            {
                let n = state.videos_skipped.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= 3 {
                    state.log_info(format!(
                        "Skipping video {} (its container declares a video track).",
                        path.display()
                    ));
                }
                continue;
            }
            if entry.metadata().map(|m| m.len()).unwrap_or(1) == 0 {
                let n = state.files_skipped.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= MAX_LOGGED_WALK_ERRORS {
                    state.log_warn(format!("Skipping empty file {}.", path.display()));
                }
                continue;
            }
            let Some(text) = path.to_str() else {
                let n = state.files_skipped.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= MAX_LOGGED_WALK_ERRORS {
                    state.log_warn(format!(
                        "Skipping {} — its path is not valid Unicode.",
                        path.display()
                    ));
                }
                continue;
            };
            if found.len() >= MAX_FILES {
                truncated = true;
                break 'roots;
            }
            found.push(text.to_string());
            state.files_total.store(found.len() as u64, Ordering::Relaxed);
        }
        state.meta.lock().roots_done += 1;
    }

    found.sort_unstable();
    found.dedup();
    state.files_total.store(found.len() as u64, Ordering::Relaxed);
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
        composer: tags.composer.unwrap_or_default(),
        comment: tags.comment.unwrap_or_default(),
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
        replay_track_gain: tags.replay_gain.track_gain_db,
        replay_track_peak: tags.replay_gain.track_peak,
        replay_album_gain: tags.replay_gain.album_gain_db,
        replay_album_peak: tags.replay_gain.album_peak,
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

    /// One MP4 box: 4-byte BE size (header included), type, payload.
    fn mp4_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&u32::try_from(payload.len() + 8).expect("size").to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
        out
    }

    /// A minimal MP4 whose single track declares `handler` (`vide`/`soun`) in
    /// its `hdlr` box — the only part `mp4_has_video_track` reads.
    fn mp4_with_handler(handler: &[u8; 4]) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(handler);
        hdlr.extend_from_slice(&[0u8; 12]);
        let mdia = mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr));
        let trak = mp4_box(b"trak", &mdia);
        let mut out = mp4_box(b"ftyp", &[0u8; 8]);
        out.extend(mp4_box(b"moov", &trak));
        out
    }

    #[test]
    fn videos_are_skipped_and_counted_but_audio_mp4s_are_indexed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["song.wav"]);
        // A video by extension, and two MP4s the extension cannot separate:
        // one declares a video track, one declares only audio.
        std::fs::write(dir.path().join("clip.mkv"), b"video").expect("video fixture");
        std::fs::write(dir.path().join("movie.mp4"), mp4_with_handler(b"vide"))
            .expect("video mp4 fixture");
        std::fs::write(dir.path().join("track.m4a"), mp4_with_handler(b"soun"))
            .expect("audio m4a fixture");

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        let summary = scan(&mut conn, &[dir.path().to_path_buf()], &cache, &state).expect("scan");

        assert_eq!(summary.videos_skipped, 2, "the mkv and the video mp4");
        assert_eq!(summary.files_seen, 2, "the wav and the audio m4a");
        assert_eq!(db::stats(&conn).expect("stats").tracks, 2);
    }

    #[test]
    fn a_root_inside_another_root_is_walked_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["Album/01.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        let summary =
            scan(&mut conn, &[dir.path().to_path_buf(), dir.path().join("Album")], &cache, &state)
                .expect("scan");

        assert_eq!(summary.files_seen, 1, "the nested root must not double-count");
        assert_eq!(summary.tracks_written, 1);
        let progress = state.snapshot();
        assert!(progress.logs.iter().any(|l| l.message.contains("already covered")));
    }

    #[test]
    fn a_missing_root_is_logged_and_counted_not_fatal() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["a.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        // A sibling of the real root, not a child of it: a missing child
        // would be dropped as already-covered before the walk ever sees it.
        let elsewhere = tempfile::tempdir().expect("temp dir");
        let missing = elsewhere.path().join("unplugged-drive");
        let summary =
            scan(&mut conn, &[missing, dir.path().to_path_buf()], &cache, &state).expect("scan");

        assert_eq!(summary.errors, 1);
        assert_eq!(summary.tracks_written, 1);
        let progress = state.snapshot();
        assert!(progress.logs.iter().any(|l| l.message.contains("not a readable folder")));
    }

    #[test]
    fn the_snapshot_carries_phase_logs_and_counts_after_the_scan() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");
        tree(dir.path(), &["Artist/Album/01.wav"]);

        let mut conn = db::open_in_memory().expect("database");
        let state = ScanState::default();
        scan(&mut conn, &[dir.path().to_path_buf()], &cache, &state).expect("scan");

        let progress = state.snapshot();
        assert_eq!(progress.phase, "done");
        assert_eq!(progress.roots_total, 1);
        assert_eq!(progress.roots_done, 1);
        assert!(progress.dirs_seen >= 2, "root and its subfolders: {progress:?}");
        assert!(progress.current_path.is_empty(), "nothing is current after a scan");
        assert!(progress.logs.iter().any(|l| l.message.starts_with("Scan started")));
        assert!(progress.logs.iter().any(|l| l.message.starts_with("Walk complete")));
        assert!(progress.logs.iter().any(|l| l.message.starts_with("Scan finished")));
        // Sequence numbers are strictly increasing, so the UI can tell a
        // line it has seen from one it has not.
        let seqs: Vec<u64> = progress.logs.iter().map(|l| l.seq).collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "seqs out of order: {seqs:?}");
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
