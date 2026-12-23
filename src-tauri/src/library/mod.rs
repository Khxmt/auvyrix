//! Media library.
//!
//! Two ways in, deliberately:
//!
//! - [`list_folder`] reads one directory straight from disk. No database, no
//!   tags, no artwork. It is what the Folders view browses with, and it keeps
//!   working on a folder that was never scanned — a plugged-in drive should be
//!   playable before it is indexed.
//! - [`db`] + [`scanner`] are the library proper: tags, artwork, search, and
//!   an incremental rescan driven by [`watcher`].
//!
//! Treat everything here as untrusted input. Paths come from the webview,
//! directory contents come from the user's disk, and tags come from files
//! written by other software — so listings are bounded, walks do not follow
//! symlinks, tag strings are capped, and artwork is size-limited before any
//! decoder sees it.

pub mod artwork;
/// Synthetic libraries for the phase 4 frame-rate measurement.
///
/// Present in a debug build, and in a release build only when the `bench`
/// feature is on — which is how the query timings get measured at the
/// optimisation level a user actually runs. The Tauri commands that drive it
/// stay `debug_assertions`-only regardless, so no shipped binary can write
/// invented rows into a real library.
#[cfg(any(debug_assertions, feature = "bench"))]
pub mod bench;
pub mod db;
pub mod lyrics;
pub mod scanner;
pub mod tags;
pub mod watcher;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::Connection;
use serde::Serialize;

/// Handle to the indexed library: the query connection, the one scan allowed
/// at a time, and the watch that triggers rescans.
///
/// Held as `Arc<Library>` in Tauri state. The `Arc` is not decoration — the
/// filesystem watcher needs to ask for a rescan, and a `Weak<Library>` lets it
/// do that without an `AppHandle` and without keeping the library alive past
/// shutdown.
///
/// Two connections exist by design. Queries take the mutex here; a scan opens
/// its own on its own thread. `Connection` is not `Sync`, and WAL mode means
/// the scanner's writes never block a browse — which is the whole reason a
/// scan can run while the user keeps using the app.
pub struct Library {
    db: Mutex<Connection>,
    db_path: PathBuf,
    cache_dir: PathBuf,
    scan: scanner::SharedScanState,
    /// Dropping the watcher unsubscribes, so replacing the roots means
    /// replacing what is in here.
    watcher: Mutex<Option<watcher::LibraryWatcher>>,
    /// The roots the next scan must cover. A scan snapshots its roots when it
    /// starts; a folder added *during* one lands here instead, and the scan
    /// worker loops to cover it rather than the add being refused (or, worse,
    /// persisted but never scanned until the next manual rescan).
    desired_roots: Mutex<Vec<PathBuf>>,
    /// Set when a scan was asked for while the worker was busy; the worker
    /// clears it and runs again with [`Self::desired_roots`].
    scan_pending: Mutex<bool>,
    /// Whether the scan worker thread exists. Claimed with a swap in
    /// `start_scan` rather than read-then-spawn, so two callers cannot both
    /// conclude no scan is running and start two workers on the same rows.
    scan_worker_active: std::sync::atomic::AtomicBool,
}

impl Library {
    /// Open the database (creating and migrating it if needed) and prepare the
    /// artwork cache directory.
    pub fn open(db_path: &Path, cache_dir: &Path) -> Result<Self, db::DbError> {
        let conn = db::open(db_path)?;
        // Before the connection is shared, which is the only moment a VACUUM
        // can run: it cannot be inside a transaction and wants no other
        // statement live. Deleting rows hands their pages to a freelist rather
        // than back to the filesystem, so a library that once held 50k tracks
        // keeps the 50k-track file until something rewrites it.
        match db::reclaim_if_bloated(&conn) {
            Ok(true) => tracing::info!(path = %db_path.display(), "reclaimed free pages"),
            Ok(false) => {}
            // Not fatal: a library that is merely larger than it needs to be
            // still answers every query correctly.
            Err(e) => tracing::warn!(error = %e, "could not reclaim free pages"),
        }
        Ok(Self {
            db: Mutex::new(conn),
            db_path: db_path.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            scan: Arc::new(scanner::ScanState::default()),
            watcher: Mutex::new(None),
            desired_roots: Mutex::new(Vec::new()),
            scan_pending: Mutex::new(false),
            scan_worker_active: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Open the library, falling back to an in-memory database if the file
    /// cannot be used.
    ///
    /// Never fails, for the same reason [`settings::load_from`] never fails: a
    /// broken file must not stop the app from starting. A *corrupt* database
    /// is moved aside and recreated, because a library is a rescan away and
    /// keeping an unreadable file would mean failing forever. A database from
    /// a **newer build** is left strictly alone — the user downgraded, and
    /// deleting their library over it would be the worse mistake.
    ///
    /// [`settings::load_from`]: crate::settings::load_from
    pub fn open_or_degraded(db_path: &Path, cache_dir: &Path) -> Self {
        match Self::open(db_path, cache_dir) {
            Ok(library) => return library,
            Err(db::DbError::FromTheFuture { found, known }) => {
                tracing::error!(
                    found,
                    known,
                    path = %db_path.display(),
                    "library database is newer than this build; leaving it untouched \
                     and running without a library"
                );
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    path = %db_path.display(),
                    "library database unreadable; moving it aside and starting a fresh one"
                );
                let aside = db_path.with_extension("db.broken");
                let _ = std::fs::remove_file(&aside);
                if std::fs::rename(db_path, &aside).is_ok() {
                    if let Ok(library) = Self::open(db_path, cache_dir) {
                        return library;
                    }
                }
            }
        }

        // Last resort: the app runs, the library is empty, and nothing it
        // scans will survive a restart. Loud in the log, because the user's
        // folders will silently fail to stick otherwise.
        tracing::warn!("library running in memory only; scans will not persist");
        Self {
            db: Mutex::new(db::open_in_memory().expect("an in-memory database always opens")),
            db_path: db_path.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            scan: Arc::new(scanner::ScanState::default()),
            watcher: Mutex::new(None),
            desired_roots: Mutex::new(Vec::new()),
            scan_pending: Mutex::new(false),
            scan_worker_active: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Run a read against the library.
    ///
    /// The closure runs under the mutex, so it must not block: these are
    /// indexed queries measured in milliseconds, and a slow one here stalls
    /// every other command.
    pub fn query<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, db::DbError>,
    ) -> Result<T, db::DbError> {
        let conn = self.db.lock();
        f(&conn)
    }

    /// Run a write against the library: the same mutex as [`Self::query`],
    /// but the closure gets `&mut Connection` because a transaction needs
    /// it (rusqlite's `transaction()` takes `&mut self`). The scan worker
    /// keeps its own connection regardless, so a playlist write never waits
    /// on a scan — WAL plus the busy timeout arbitrate between them.
    ///
    /// [`Self::query`]: Self::query
    pub fn write<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, db::DbError>,
    ) -> Result<T, db::DbError> {
        let mut conn = self.db.lock();
        f(&mut conn)
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Fold the write-ahead log back in and truncate it.
    ///
    /// Called on exit. A scan does this for itself when it finishes; this is
    /// for the log left by anything else that wrote — adding a folder, removing
    /// one — which would otherwise sit on disk until the next scan commits.
    pub fn checkpoint(&self) {
        let conn = self.db.lock();
        if let Err(e) = db::checkpoint_truncate(&conn) {
            tracing::warn!(error = %e, "wal checkpoint on exit failed");
        }
    }

    /// Where the database file lives, for the one caller that needs to open a
    /// second connection and *write*: [`bench::seed`]. [`query`] hands out a
    /// shared reference, and an insert needs `&mut Connection`.
    ///
    /// [`query`]: Self::query
    #[cfg(any(debug_assertions, feature = "bench"))]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn scan_progress(&self) -> scanner::ScanProgress {
        self.scan.snapshot()
    }

    pub fn cancel_scan(&self) {
        self.scan.request_cancel();
    }

    /// Start a scan of `roots` on a worker thread.
    ///
    /// Asking while a scan runs is not an error: the newest roots are
    /// remembered and the worker runs once more when it finishes. That is the
    /// difference between a folder added mid-scan being *scanned* and being
    /// silently persisted-but-unscanned — and it is what lets adding several
    /// folders in one gesture start exactly one extra pass rather than
    /// failing on the second folder. Returns `Err` only when no roots were
    /// given at all.
    pub fn start_scan(self: &Arc<Self>, roots: Vec<PathBuf>) -> Result<(), String> {
        if roots.is_empty() {
            return Err("no music folders are configured".into());
        }
        *self.desired_roots.lock() = roots;

        // Claim the worker slot. Whoever loses the swap coalesces into the
        // pending flag instead of spawning a second scanner on the same rows.
        if self.scan_worker_active.swap(true, std::sync::atomic::Ordering::SeqCst) {
            *self.scan_pending.lock() = true;
            return Ok(());
        }

        let library = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("auvyrix-library-scan".into())
            .spawn(move || library.scan_worker());
        if let Err(e) = spawned {
            self.scan_worker_active.store(false, std::sync::atomic::Ordering::SeqCst);
            return Err(e.to_string());
        }

        Ok(())
    }

    /// Scan the roots the library was last given.
    pub fn rescan(self: &Arc<Self>) {
        let roots = self.desired_roots.lock().clone();
        if let Err(e) = self.start_scan(roots) {
            tracing::debug!(reason = %e, "no rescan");
        }
    }

    /// The scan worker: one connection, then as many passes over
    /// `desired_roots` as were asked for while the previous pass ran.
    fn scan_worker(self: &Arc<Self>) {
        use std::sync::atomic::Ordering;

        // The scan thread owns its own connection: `Connection` is not
        // `Sync`, and holding the query mutex for a whole scan would freeze
        // the UI's reads for minutes.
        let mut conn = match db::open(&self.db_path) {
            Ok(conn) => conn,
            Err(e) => {
                tracing::error!(error = %e, "scan could not open the database");
                self.scan_worker_active.store(false, Ordering::SeqCst);
                return;
            }
        };

        loop {
            *self.scan_pending.lock() = false;
            let roots = self.desired_roots.lock().clone();
            if roots.is_empty() {
                break;
            }
            match scanner::scan(&mut conn, &roots, &self.cache_dir, &self.scan) {
                Ok(summary) => tracing::info!(
                    files = summary.files_seen,
                    written = summary.tracks_written,
                    removed = summary.tracks_removed,
                    truncated = summary.truncated,
                    videos_skipped = summary.videos_skipped,
                    "library scan finished"
                ),
                Err(e) => tracing::warn!(error = %e, "library scan ended early"),
            }
            if !*self.scan_pending.lock() {
                break;
            }
        }

        // Release the slot, then re-check pending: a request that swapped the
        // slot to `true` between the loop's last check and this store sets
        // pending and spawns nothing, so whichever side sees it costs one
        // more pass — and the CAS here is what stops both sides running one.
        self.scan_worker_active.store(false, Ordering::SeqCst);
        if *self.scan_pending.lock()
            && self
                .scan_worker_active
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            self.scan_worker();
        }
    }

    /// Watch `roots` and rescan after each quiet burst of changes. Replaces
    /// any previous watch; an empty list just stops watching.
    pub fn watch_roots(self: &Arc<Self>, roots: Vec<PathBuf>) {
        *self.desired_roots.lock() = roots.clone();
        if roots.is_empty() {
            *self.watcher.lock() = None;
            return;
        }

        let weak = Arc::downgrade(self);
        let scan_roots = roots.clone();
        let watcher = watcher::watch(&roots, move || {
            let Some(library) = weak.upgrade() else { return };
            // A rescan asked for while one is running coalesces into a
            // follow-up pass (see `start_scan`), so a burst of filesystem
            // events during a scan still ends with the changes indexed.
            if let Err(e) = library.start_scan(scan_roots.clone()) {
                tracing::debug!(reason = %e, "watch-triggered rescan skipped");
            }
        });

        match watcher {
            Ok(watcher) => *self.watcher.lock() = Some(watcher),
            Err(e) => tracing::warn!(error = %e, "library watch could not start"),
        }
    }

    /// Drop every track under `root`, for a folder the user removed.
    pub fn forget_root(&self, root: &str) -> Result<usize, db::DbError> {
        let conn = self.db.lock();
        db::delete_under(&conn, root)
    }
}

/// Extensions the current decoder set can actually open.
///
/// Kept in step with the Symphonia features in `Cargo.toml`. DSD, WavPack, APE
/// and Musepack are absent on purpose: there is no decoder for them, and
/// listing a file the player cannot open is worse than not listing it.
const AUDIO_EXTENSIONS: [&str; 10] =
    ["flac", "mp3", "m4a", "mp4", "aac", "wav", "wave", "aiff", "aif", "ogg"];

/// Upper bound on entries returned from one directory.
///
/// A directory with a million files should degrade to a truncated list, not an
/// unbounded allocation driven by whatever is on disk.
const MAX_ENTRIES: usize = 10_000;

/// The same bound for subdirectories, counted separately.
///
/// Sharing one budget would let a directory of ten thousand empty folders hide
/// every track beside them.
const MAX_DIRS: usize = 10_000;

#[derive(Debug, Clone, Serialize)]
pub struct FolderEntry {
    /// Absolute path, used as the load target and as a stable list key.
    pub path: String,
    /// File name without its extension — the stand-in for a title until the
    /// library has a row for this file.
    pub name: String,
    /// Lowercased extension, for the format hint in the list.
    pub extension: String,
    pub size_bytes: u64,
}

/// A subdirectory, for descending into.
#[derive(Debug, Clone, Serialize)]
pub struct FolderDir {
    pub path: String,
    pub name: String,
}

/// A starting point the Folders view offers instead of a typed path.
///
/// Three kinds, in the order they are worth offering: the folders already in
/// the library, the per-user locations music actually lands in, and the drives
/// themselves for everything else.
#[derive(Debug, Clone, Serialize)]
pub struct FolderPlace {
    pub path: String,
    /// What to show on the chip — a folder's own name, or `C:` for a drive.
    pub name: String,
    /// `"library"`, `"known"` or `"drive"`, so the view can mark the folders
    /// that are indexed apart from the ones that merely exist.
    pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderListing {
    pub path: String,
    /// The directory above this one, or null at a drive root — what the view's
    /// breadcrumb walks back up.
    pub parent: Option<String>,
    pub dirs: Vec<FolderDir>,
    pub entries: Vec<FolderEntry>,
    /// True when the directory held more than [`MAX_ENTRIES`] playable files
    /// or more than [`MAX_DIRS`] subdirectories.
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("'{0}' is not a directory")]
    NotADirectory(String),
    #[error("cannot read '{path}': {source}")]
    Read { path: String, source: std::io::Error },
}

/// Whether the current decoder set can open this path, by extension.
///
/// Shared with the scanner and the watcher so that "playable" means one thing
/// across the library: a file the folder listing offers is a file the scanner
/// indexes.
pub(crate) fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
}

/// Rewrite a path's separators to the platform's own.
///
/// Windows accepts `/` in a path and `Path` keeps whatever spelling it was
/// given, so `C:/Music` and `C:\Music` name one directory in two ways. Every
/// path this module hands out is also a database key and a breadcrumb step, and
/// [`db::folder_tracks`] matches `folder` case-insensitively but not
/// separator-insensitively: a folder reached with forward slashes came back
/// with no library rows at all, so a folder already in the library showed as
/// unindexed and the view offered to add it again. One spelling in, one
/// spelling out.
fn normalise_separators(dir: &Path) -> PathBuf {
    if !cfg!(windows) {
        // `\` is an ordinary filename character everywhere else.
        return dir.to_path_buf();
    }
    match dir.to_str() {
        Some(text) if text.contains('/') => PathBuf::from(text.replace('/', "\\")),
        _ => dir.to_path_buf(),
    }
}

/// Whether this directory entry is one Windows hides from Explorer.
///
/// A drive root is full of them — `$RECYCLE.BIN`, `System Volume Information`,
/// `Config.Msi` — and none can be listed, so offering them is offering a row
/// whose only outcome is a permission error. Hidden *and* system, both: a user
/// may well have hidden their own music folder, and that one should still
/// appear.
#[cfg(windows)]
fn is_hidden_system(entry: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    entry.metadata().is_ok_and(|m| {
        let attrs = m.file_attributes();
        attrs & FILE_ATTRIBUTE_HIDDEN != 0 && attrs & FILE_ATTRIBUTE_SYSTEM != 0
    })
}

#[cfg(not(windows))]
fn is_hidden_system(_entry: &std::fs::DirEntry) -> bool {
    false
}

/// Per-user locations worth offering, relative to the profile directory.
///
/// Not read from the shell's known-folder table: that needs COM on the main
/// thread, and a redirected Music folder is rare enough that a missing chip is
/// a smaller cost than a command that cannot be called from a worker. Each is
/// offered only if it exists.
const USER_PLACES: [&str; 3] = ["Music", "Downloads", "Desktop"];

/// Starting points for the Folders view: indexed folders, the usual per-user
/// locations, and the drives.
///
/// `roots` is the configured library folders, which come first and are marked
/// as such — they are the ones whose tags and artwork are already read.
///
/// Drives come from the logical-drive bitmask rather than from probing each
/// letter with `is_dir`. Probing an optical drive with no disc in it can block
/// for seconds and, on a default Windows configuration, pop a "There is no disk
/// in the drive" dialog the app never asked for. The bitmask is one call that
/// touches no media.
pub fn folder_places(roots: &[String]) -> Vec<FolderPlace> {
    let mut places: Vec<FolderPlace> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut push =
        |path: String, name: String, kind: &'static str, places: &mut Vec<FolderPlace>| {
            // Case-insensitively, because these three sources spell the same
            // directory differently: the settings file keeps what the user chose,
            // the profile path comes from the environment, and a drive is a letter.
            if seen.insert(path.to_lowercase()) {
                places.push(FolderPlace { path, name, kind });
            }
        };

    for root in roots {
        let path = Path::new(root);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| root.clone());
        push(root.clone(), name, "library", &mut places);
    }

    let profile =
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    if let Some(profile) = profile {
        for leaf in USER_PLACES {
            let candidate = profile.join(leaf);
            if !candidate.is_dir() {
                continue;
            }
            let Some(text) = candidate.to_str() else { continue };
            push(text.to_string(), leaf.to_string(), "known", &mut places);
        }
    }

    for letter in logical_drives() {
        push(format!("{letter}:\\"), format!("{letter}:"), "drive", &mut places);
    }

    places
}

/// Drive letters the system reports, without touching any media.
#[cfg(windows)]
fn logical_drives() -> Vec<char> {
    // SAFETY: no arguments, no pointers; returns a bitmask by value.
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u32)
        .filter(|bit| mask & (1 << bit) != 0)
        .filter_map(|bit| char::from_u32('A' as u32 + bit))
        .collect()
}

#[cfg(not(windows))]
fn logical_drives() -> Vec<char> {
    Vec::new()
}

/// List the subdirectories and playable files directly inside `dir`.
///
/// Not recursive: one directory, one listing. The subdirectories are what lets
/// the Folders view be walked rather than typed into — descending is one more
/// call to this function.
///
/// Unreadable entries are skipped rather than failing the whole call, because a
/// single permission-denied file should not hide the rest of an album.
///
/// This reads the disk and nothing else. Tags and artwork come from the library
/// ([`db::folder_tracks`]), keyed by the paths returned here.
pub fn list_folder(dir: &Path) -> Result<FolderListing, LibraryError> {
    // One spelling from here down, so the paths this returns match the ones the
    // scanner stored and the ones the breadcrumb rebuilds.
    let dir = normalise_separators(dir);
    let dir = dir.as_path();

    if !dir.is_dir() {
        return Err(LibraryError::NotADirectory(dir.display().to_string()));
    }

    let read = std::fs::read_dir(dir)
        .map_err(|source| LibraryError::Read { path: dir.display().to_string(), source })?;

    let mut entries: Vec<FolderEntry> = Vec::new();
    let mut dirs: Vec<FolderDir> = Vec::new();
    let mut truncated = false;

    for entry in read.flatten() {
        // Both budgets spent: nothing further can be added, so stop walking
        // rather than spinning over the rest of a huge directory.
        if entries.len() >= MAX_ENTRIES && dirs.len() >= MAX_DIRS {
            truncated = true;
            break;
        }

        let path: PathBuf = entry.path();
        // `file_type` avoids following a symlink, in either arm: a link back up
        // the tree would otherwise offer a loop to descend into.
        let Ok(file_type) = entry.file_type() else { continue };

        // A path that is not valid Unicode cannot be handed to the webview:
        // `display()` would substitute replacement characters and the string
        // that came back would name a file that does not exist. Skipping it is
        // the only honest option — the row would be unplayable either way, and
        // a lossy one looks like it should work.
        let Some(path_text) = path.to_str() else { continue };

        if file_type.is_dir() {
            if dirs.len() >= MAX_DIRS {
                truncated = true;
                continue;
            }
            // Not counted as truncation: these are not entries the user is
            // missing, they are entries Explorer does not show either.
            if is_hidden_system(&entry) {
                continue;
            }
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            if name.is_empty() {
                continue;
            }
            dirs.push(FolderDir { path: path_text.to_string(), name });
            continue;
        }

        if !file_type.is_file() || !is_audio(&path) {
            continue;
        }

        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            continue;
        }

        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let extension =
            path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();

        entries.push(FolderEntry {
            path: path_text.to_string(),
            name,
            extension,
            size_bytes: entry.metadata().map(|m| m.len()).unwrap_or(0),
        });
    }

    // Case-insensitive, so "Zebra" and "apple" sort the way a listener expects
    // rather than the way ASCII does. Cached, because `sort_by_key` calls the
    // key function on every comparison — which at ten thousand entries is a
    // lowercased copy of every name some fourteen times over.
    entries.sort_by_cached_key(|e| e.name.to_lowercase());
    dirs.sort_by_cached_key(|d| d.name.to_lowercase());

    Ok(FolderListing {
        path: dir.display().to_string(),
        parent: dir.parent().map(|p| p.display().to_string()),
        dirs,
        entries,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), b"x").expect("writing the fixture");
    }

    /// The regression this exists for: Windows accepts `/` in a path, `Path`
    /// keeps whatever it was given, and `db::folder_tracks` matches `folder`
    /// case-insensitively but not separator-insensitively. A folder reached
    /// with forward slashes therefore came back with no library rows, so an
    /// already-indexed folder showed as unindexed and the view offered to add
    /// it a second time.
    #[test]
    #[cfg(windows)]
    fn a_path_spelled_with_forward_slashes_answers_in_the_platform_spelling() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("album");
        std::fs::create_dir(&nested).expect("creating the subdirectory");
        touch(&nested, "song.flac");

        let slashed = nested.to_str().expect("utf-8 temp path").replace('\\', "/");
        let listing = list_folder(Path::new(&slashed)).expect("listing");

        assert!(!listing.path.contains('/'), "answered {:?}", listing.path);
        assert_eq!(listing.path, nested.to_str().expect("utf-8"));
        assert_eq!(listing.entries.len(), 1);
        assert!(
            !listing.entries[0].path.contains('/'),
            "a child path keeps the parent's spelling: {:?}",
            listing.entries[0].path
        );
        // The same directory, spelled the way the scanner would have stored it.
        assert_eq!(
            listing.parent.as_deref(),
            dir.path().to_str(),
            "the breadcrumb's next step up must match too"
        );
    }

    /// Every path this hands out is also a database key and a load target, so a
    /// child's path has to be the parent's path plus a name — not a second
    /// spelling of the same place.
    #[test]
    fn a_child_path_is_the_listed_path_plus_its_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "song.flac");
        let nested = dir.path().join("album");
        std::fs::create_dir(&nested).expect("creating the subdirectory");

        let listing = list_folder(dir.path()).expect("listing");
        let root = listing.path.trim_end_matches(['\\', '/']).to_string();

        for path in
            listing.entries.iter().map(|e| &e.path).chain(listing.dirs.iter().map(|d| &d.path))
        {
            assert!(path.starts_with(&root), "{path:?} is not inside {root:?}");
        }
    }

    /// A drive root is full of directories Explorer hides and nothing can list:
    /// `$RECYCLE.BIN`, `System Volume Information`. Offering one is offering a
    /// row whose only outcome is a permission error.
    #[test]
    #[cfg(windows)]
    fn hidden_system_directories_are_left_out_but_merely_hidden_ones_are_not() {
        use std::os::windows::fs::MetadataExt;

        let dir = tempfile::tempdir().expect("temp dir");
        for name in ["$RECYCLE.BIN", "Private Music"] {
            std::fs::create_dir(dir.path().join(name)).expect("creating the subdirectory");
        }

        // `attrib` is the only way to set these without another dependency.
        // If it is unavailable the test cannot assert anything, so it says so
        // rather than passing vacuously.
        let hide = |args: &[&str], name: &str| {
            std::process::Command::new("attrib")
                .args(args)
                .arg(dir.path().join(name))
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        assert!(hide(&["+h", "+s"], "$RECYCLE.BIN"), "attrib is required by this test");
        assert!(hide(&["+h"], "Private Music"), "attrib is required by this test");

        // Confirm the attributes actually took, so a silent `attrib` failure
        // cannot turn this into a test of nothing.
        let attrs = |name: &str| {
            std::fs::metadata(dir.path().join(name)).expect("metadata").file_attributes()
        };
        assert_eq!(attrs("$RECYCLE.BIN") & 0x6, 0x6, "hidden and system");
        assert_eq!(attrs("Private Music") & 0x6, 0x2, "hidden only");

        let names: Vec<String> =
            list_folder(dir.path()).expect("listing").dirs.into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            ["Private Music"],
            "hidden *and* system is hidden; a user's own hidden folder is not"
        );
    }

    /// The drives and the per-user locations are what make the screen navigable
    /// without a path typed into it, and a configured library folder has to
    /// come first and be marked — it is the one whose tags are already read.
    #[test]
    fn folder_places_lead_with_the_library_and_never_repeat_a_path() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_str().expect("utf-8 temp path").to_string();

        let places = folder_places(std::slice::from_ref(&root));
        assert_eq!(places.first().map(|p| p.kind), Some("library"));
        assert_eq!(places[0].path, root);
        assert_eq!(
            places[0].name,
            dir.path().file_name().and_then(|s| s.to_str()).expect("a name"),
            "a chip shows the folder's own name, not its whole path"
        );

        let mut seen: Vec<String> = places.iter().map(|p| p.path.to_lowercase()).collect();
        let before = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), before, "a place must not be offered twice: {places:#?}");

        for place in &places {
            assert!(
                ["library", "known", "drive"].contains(&place.kind),
                "unknown kind {:?}",
                place.kind
            );
            assert!(!place.name.is_empty(), "a chip with no label: {place:#?}");
        }

        // The same root, spelled in a different case, must not produce a second
        // chip beside the drive or user place it already matches.
        let shouted = folder_places(&[root.to_uppercase()]);
        assert_eq!(shouted.len(), places.len());
    }

    #[test]
    #[cfg(windows)]
    fn every_drive_the_system_reports_is_offered_as_a_place() {
        let places = folder_places(&[]);
        let drives: Vec<&str> =
            places.iter().filter(|p| p.kind == "drive").map(|p| p.path.as_str()).collect();

        // There is always at least a system drive, and every drive chip must be
        // a root rather than a bare letter: `C:` names the current directory on
        // that drive, `C:\` names its root.
        assert!(!drives.is_empty(), "no drives reported: {places:#?}");
        for drive in drives {
            assert!(drive.ends_with('\\'), "{drive:?} is not a root");
            assert_eq!(drive.len(), 3, "{drive:?} is not a bare drive root");
        }
    }

    #[test]
    fn lists_only_playable_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "song.mp3");
        touch(dir.path(), "track.flac");
        touch(dir.path(), "cover.jpg");
        touch(dir.path(), "notes.txt");

        let listing = list_folder(dir.path()).expect("listing");
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["song", "track"]);
        assert!(!listing.truncated);
    }

    #[test]
    fn unsupported_formats_are_left_out() {
        // No decoder exists for these, so offering them would only produce a
        // failed load. See the "not supported" list in the README.
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "album.dsf");
        touch(dir.path(), "track.wv");
        touch(dir.path(), "song.ape");
        touch(dir.path(), "piece.mpc");

        assert!(list_folder(dir.path()).expect("listing").entries.is_empty());
    }

    #[test]
    fn sorts_case_insensitively() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "zebra.mp3");
        touch(dir.path(), "Apple.mp3");
        touch(dir.path(), "mango.mp3");

        let listing = list_folder(dir.path()).expect("listing");
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Apple", "mango", "zebra"]);
    }

    #[test]
    fn extension_matching_ignores_case() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "LOUD.FLAC");

        let listing = list_folder(dir.path()).expect("listing");
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].extension, "flac", "extension must be normalised");
    }

    #[test]
    fn subdirectories_are_offered_but_not_descended_into() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "top.mp3");
        let nested = dir.path().join("album");
        std::fs::create_dir(&nested).expect("creating the subdirectory");
        touch(&nested, "buried.mp3");

        let listing = list_folder(dir.path()).expect("listing");
        assert_eq!(listing.entries.len(), 1, "listing must not recurse");
        assert_eq!(listing.entries[0].name, "top");

        // The subdirectory is named so the view can descend, which is one more
        // call to this function rather than a deeper walk inside it.
        let dirs: Vec<_> = listing.dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(dirs, ["album"]);
        assert_eq!(listing.dirs[0].path, nested.display().to_string());
    }

    #[test]
    fn a_directory_named_like_a_track_is_a_directory_not_a_track() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(dir.path().join("trap.mp3")).expect("creating the directory");

        let listing = list_folder(dir.path()).expect("listing");
        assert!(listing.entries.is_empty(), "it is not playable");
        assert_eq!(listing.dirs.len(), 1, "but it is somewhere to go");
    }

    #[test]
    fn subdirectories_sort_case_insensitively_like_the_files_do() {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in ["zeta", "Alpha", "mu"] {
            std::fs::create_dir(dir.path().join(name)).expect("creating the subdirectory");
        }

        let listing = list_folder(dir.path()).expect("listing");
        let dirs: Vec<_> = listing.dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(dirs, ["Alpha", "mu", "zeta"]);
    }

    #[test]
    fn the_parent_is_reported_so_the_breadcrumb_can_walk_back_up() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("album");
        std::fs::create_dir(&nested).expect("creating the subdirectory");

        let listing = list_folder(&nested).expect("listing");
        assert_eq!(listing.parent.as_deref(), Some(dir.path().display().to_string()).as_deref());
    }

    #[test]
    fn a_file_path_is_rejected_as_not_a_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "song.mp3");

        let err = list_folder(&dir.path().join("song.mp3")).expect_err("should fail");
        assert!(matches!(err, LibraryError::NotADirectory(_)), "got {err:?}");
    }

    #[test]
    fn a_missing_directory_is_an_error_not_an_empty_list() {
        let err = list_folder(Path::new("no-such-directory-anywhere")).expect_err("should fail");
        assert!(matches!(err, LibraryError::NotADirectory(_)), "got {err:?}");
    }
}
