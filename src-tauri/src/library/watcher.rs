//! Filesystem watch, for the incremental rescan.
//!
//! The watch itself is `notify`'s; what this module adds is **coalescing**.
//! Copying an album into a watched folder produces one event per file, often
//! several per file, and a rescan per event would mean a hundred scans of the
//! same directory while the copy is still running. Events are therefore
//! collected and the callback fires once the tree has been quiet for
//! [`DEBOUNCE`], which is also long enough that a half-copied file has usually
//! finished arriving.
//!
//! A scan is the only reaction: the watcher does not try to apply a change
//! itself. Working out what a rename of a directory means for 400 rows is
//! exactly what the scanner's size-and-mtime comparison already does, and
//! doing it twice in two places is how the two drift apart.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher as _};

use super::is_audio;

/// Quiet period before a change burst is treated as finished.
const DEBOUNCE: Duration = Duration::from_secs(3);

/// Longest a continuous stream of events may delay the rescan. Without this a
/// directory that is written to constantly — a download folder mid-torrent —
/// would postpone the rescan forever.
const MAX_DELAY: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    #[error("cannot watch the library folders: {0}")]
    Notify(#[from] notify::Error),
}

/// A live watch. Dropping it stops watching and ends the debounce thread.
pub struct LibraryWatcher {
    /// Held for its `Drop`: dropping the watcher is what unsubscribes.
    _watcher: notify::RecommendedWatcher,
    /// Dropping the sender is what tells the debounce thread to exit.
    _events: mpsc::Sender<PathBuf>,
}

/// Watch `roots` and call `on_change` after each quiet burst of changes.
///
/// `on_change` runs on the debounce thread, so it must not block for long —
/// it is expected to hand a scan to a worker, not to scan inline. A root that
/// cannot be watched (unplugged drive, permissions) is skipped with a warning
/// rather than failing the others.
pub fn watch<F>(roots: &[PathBuf], on_change: F) -> Result<LibraryWatcher, WatchError>
where
    F: Fn() + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<PathBuf>();
    let event_tx = tx.clone();

    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else { return };
        if !is_interesting(&event.kind) {
            return;
        }
        for path in event.paths {
            // A directory event carries no extension, so it cannot be
            // filtered by one: a renamed album folder matters as much as a
            // renamed file. Only files that are definitely not audio are
            // dropped here.
            if path.extension().is_some() && !is_audio(&path) && !is_art(&path) {
                continue;
            }
            // A full channel means the UI is not keeping up; losing an event
            // only delays a rescan to the next burst.
            let _ = event_tx.send(path);
        }
    })?;

    let mut watched = 0usize;
    for root in roots {
        match watcher.watch(root, RecursiveMode::Recursive) {
            Ok(()) => watched += 1,
            Err(e) => tracing::warn!(root = %root.display(), error = %e, "cannot watch root"),
        }
    }
    tracing::info!(watched, roots = roots.len(), "library watch started");

    std::thread::Builder::new()
        .name("auvyrix-library-watch".into())
        .spawn(move || debounce_loop(rx, on_change))
        .map_err(notify::Error::io)?;

    Ok(LibraryWatcher { _watcher: watcher, _events: tx })
}

/// Collect events and call `on_change` once each burst has settled.
///
/// Exits when the channel's senders are dropped, which is what makes dropping
/// [`LibraryWatcher`] stop the thread rather than leaking it.
fn debounce_loop<F: Fn()>(rx: mpsc::Receiver<PathBuf>, on_change: F) {
    loop {
        // Block until something happens; a disconnect ends the thread.
        if rx.recv().is_err() {
            return;
        }
        let burst_started = Instant::now();

        // Drain until quiet, or until the burst has gone on too long.
        loop {
            match rx.recv_timeout(DEBOUNCE) {
                Ok(_) => {
                    if burst_started.elapsed() >= MAX_DELAY {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }

        on_change();
    }
}

/// Events worth a rescan. Access events — a player opening a file to read it,
/// including this one — are explicitly not among them: reacting to reads would
/// make playback itself trigger a scan.
fn is_interesting(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_))
}

/// Cover art changes matter too: dropping a `cover.jpg` into an album folder
/// should give the album a thumbnail without the user asking.
fn is_art(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png")
        && matches!(stem.as_str(), "cover" | "folder" | "front" | "album" | "albumart")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn only_content_changing_events_are_interesting() {
        use notify::event::{AccessKind, CreateKind, ModifyKind, RemoveKind};
        assert!(is_interesting(&EventKind::Create(CreateKind::File)));
        assert!(is_interesting(&EventKind::Modify(ModifyKind::Any)));
        assert!(is_interesting(&EventKind::Remove(RemoveKind::File)));
        // Playback reads the files it plays; reacting to that would scan in a
        // loop for as long as music is playing.
        assert!(!is_interesting(&EventKind::Access(AccessKind::Open(
            notify::event::AccessMode::Read
        ))));
        assert!(!is_interesting(&EventKind::Any));
    }

    #[test]
    fn conventional_art_names_count_as_art_and_other_images_do_not() {
        assert!(is_art(Path::new("C:\\M\\Album\\cover.jpg")));
        assert!(is_art(Path::new("C:\\M\\Album\\Folder.PNG")));
        assert!(!is_art(Path::new("C:\\M\\Album\\band-photo.jpg")));
        assert!(!is_art(Path::new("C:\\M\\Album\\cover.bmp")));
    }

    #[test]
    fn a_burst_of_changes_produces_exactly_one_rescan() {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let thread = std::thread::spawn(move || {
            debounce_loop(rx, move || {
                seen.fetch_add(1, Ordering::Relaxed);
            })
        });

        // A hundred files landing at once — one album being copied in.
        for i in 0..100 {
            tx.send(PathBuf::from(format!("C:\\M\\{i}.flac"))).expect("sending");
        }
        // Dropping the sender ends the loop; the pending burst is dropped with
        // it, so assert on the quiet path instead: wait out the debounce.
        std::thread::sleep(DEBOUNCE + Duration::from_millis(500));
        assert_eq!(calls.load(Ordering::Relaxed), 1, "one burst must mean one rescan");

        drop(tx);
        thread.join().expect("debounce thread");
    }

    #[test]
    fn the_debounce_thread_exits_when_the_watcher_is_dropped() {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let thread = std::thread::spawn(move || debounce_loop(rx, || {}));
        drop(tx);
        // Joins promptly rather than hanging on `recv`.
        thread.join().expect("debounce thread must exit on disconnect");
    }
}
