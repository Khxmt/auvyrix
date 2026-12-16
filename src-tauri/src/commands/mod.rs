//! Tauri IPC surface. Handlers stay thin: they translate a request into a
//! message for the owning subsystem and return, never blocking the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;

use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, OutputConfig};
use crate::audio::output::{self as output, DeviceInfo};
use crate::library::db::{Album, LibraryStats, NamedGroup, Track};
use crate::library::scanner::ScanProgress;
use crate::library::{self, artwork, db, FolderListing, Library};
use crate::settings::{self, AudioSettings, Settings, UiSettings};

/// Rows one library *track* query may return. The UI pages; nothing needs 50k
/// rows in one IPC payload, and serialising that many would jank the bridge.
const MAX_ROWS: i64 = 2_000;

/// Rows one *aggregate* browse query may return — albums, artists, genres.
///
/// Higher than [`MAX_ROWS`] because paging an aggregate is not free the way
/// paging a track list is: `GROUP BY` cannot resume at an offset, so every page
/// re-groups the whole table. At 50k tracks the album grid paged at 1000 rows
/// cost five scans to assemble 4167 rows; one query returns all of them for
/// about the price of one page. Still capped, because the cap is what stops a
/// pathological library from exhausting memory — a library with more distinct
/// albums than this has more albums than most people have tracks.
const MAX_GROUP_ROWS: i64 = 20_000;

#[derive(Serialize)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub bit_perfect_capable: bool,
}

/// Static build information, used by the About panel and for smoke-testing IPC.
#[tauri::command]
pub fn app_info() -> AppInfo {
    tracing::info!("app_info requested by the webview");
    AppInfo {
        name: "Auvyrix",
        version: env!("CARGO_PKG_VERSION"),
        // Exclusive-mode WASAPI only exists on Windows; other targets are
        // shared-mode only and can never report a bit-perfect chain.
        bit_perfect_capable: cfg!(windows),
    }
}

/// The user's persisted settings, as last loaded or written.
#[tauri::command]
pub fn get_settings(state: tauri::State<'_, Mutex<Settings>>) -> Settings {
    state.lock().clone()
}

/// Replace the appearance settings and write them to disk.
#[tauri::command]
pub fn set_ui_settings(
    ui: UiSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    // Take a copy under the lock and release it before touching the filesystem.
    // Holding a lock across a write would block every other settings read for
    // the duration of the I/O.
    let snapshot = {
        let mut settings = state.lock();
        settings.ui = ui;
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// Replace the audio output settings, persist them, and tell the engine.
///
/// The engine reopens the stream at the heard position when a track is
/// loaded, so the change is audible immediately; the persisted copy is
/// what the next launch (and any backend older than this one) sees.
#[tauri::command]
pub fn set_audio_settings(
    audio: AudioSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
    engine: tauri::State<'_, Engine>,
) -> Result<(), String> {
    let audio = audio.sanitized();
    let snapshot = {
        let mut settings = state.lock();
        settings.audio = audio.clone();
        settings.clone()
    };
    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;

    engine.send(EngineCommand::SetOutput(OutputConfig {
        device_id: audio.device_id,
        exclusive: audio.exclusive,
        buffer_ms: audio.buffer_ms,
    }))
}

/// Remember the folder the Folders view last opened.
#[tauri::command]
pub fn set_last_folder(
    path: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.library.last_folder = Some(path);
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

// --- playback -------------------------------------------------------------
//
// Handlers stay thin: each turns a request into one `EngineCommand` and
// returns. The engine thread does the work, and state comes back through the
// coalesced `player:state` event rather than as a return value.

/// Load a file and, by default, start playing it.
#[tauri::command]
pub fn player_load(
    path: String,
    play: Option<bool>,
    engine: tauri::State<'_, Engine>,
) -> Result<(), String> {
    engine.send(EngineCommand::Load { path: PathBuf::from(path), play: play.unwrap_or(true) })
}

#[tauri::command]
pub fn player_play(engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::Play)
}

#[tauri::command]
pub fn player_pause(engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::Pause)
}

#[tauri::command]
pub fn player_toggle(engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::TogglePlay)
}

#[tauri::command]
pub fn player_stop(engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::Stop)
}

/// Seek to an absolute position in seconds.
#[tauri::command]
pub fn player_seek(seconds: f64, engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::Seek(seconds))
}

/// Set output gain, 0.0 to 1.0. Values outside the range are clamped.
#[tauri::command]
pub fn player_set_volume(volume: f32, engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::SetVolume(volume))
}

/// Name the track after the current one, for a gapless transition.
///
/// The engine pre-opens its decoder now so the boundary is seamless; the
/// queue proper is phase 6, this is only the hint.
#[tauri::command]
pub fn player_set_next(
    path: Option<String>,
    engine: tauri::State<'_, Engine>,
) -> Result<(), String> {
    engine.send(EngineCommand::SetNext(path.map(PathBuf::from)))
}

/// Current engine state, for the initial render before the first event lands.
#[tauri::command]
pub fn player_snapshot(engine: tauri::State<'_, Engine>) -> EngineSnapshot {
    engine.snapshot()
}

// --- library --------------------------------------------------------------

/// List the playable files in one directory. Not recursive; see `library`.
#[tauri::command]
pub fn list_folder(path: String) -> Result<FolderListing, String> {
    library::list_folder(Path::new(&path)).map_err(|e| e.to_string())
}

/// Output devices the system reports. Plain data, safe from any thread.
#[tauri::command]
pub fn list_output_devices() -> Result<Vec<DeviceInfo>, String> {
    output::list_devices().map_err(|e| e.to_string())
}

// --- library --------------------------------------------------------------
//
// Reads go straight to SQLite under a mutex; they are indexed and measured in
// milliseconds. The scan is the one long operation, and it runs on its own
// thread — `library_scan` starts it and returns, and the UI follows it with
// `library_scan_progress`.

/// What the library holds, for the settings screen.
#[tauri::command]
pub fn library_stats(library: tauri::State<'_, Arc<Library>>) -> Result<LibraryStats, String> {
    library.query(db::stats).map_err(|e| e.to_string())
}

/// Start a scan of the configured music folders. Returns as soon as the thread
/// is running; progress comes from `library_scan_progress`.
#[tauri::command]
pub fn library_scan(
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let roots = configured_roots(&state);
    library.inner().start_scan(roots)
}

#[tauri::command]
pub fn library_scan_progress(library: tauri::State<'_, Arc<Library>>) -> ScanProgress {
    library.scan_progress()
}

/// Ask a running scan to stop at the next batch boundary.
#[tauri::command]
pub fn library_cancel_scan(library: tauri::State<'_, Arc<Library>>) {
    library.cancel_scan();
}

/// Add a music folder: persist it, grant the webview read access under it,
/// re-arm the watch, and scan.
///
/// The asset-protocol grant is the security-relevant half. The webview can
/// read files under a configured music folder and nowhere else, so this is
/// where that boundary is set, and it is set from a path the user typed rather
/// than from anything the page chose.
#[tauri::command]
pub fn library_add_folder(
    path: String,
    app: tauri::AppHandle,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<Vec<String>, String> {
    let candidate = PathBuf::from(path.trim());
    if !candidate.is_dir() {
        return Err(format!("'{}' is not a directory", candidate.display()));
    }

    let snapshot = {
        let mut settings = state.lock();
        settings.library.folders.push(candidate.display().to_string());
        settings.library = settings.library.clone().sanitized();
        settings.clone()
    };
    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;

    crate::grant_asset_access(&app, std::slice::from_ref(&candidate));

    let roots = roots_of(&snapshot);
    library.inner().watch_roots(roots.clone());
    // A new folder is the one case where a refused scan is worth reporting:
    // the user asked for it explicitly.
    library.inner().start_scan(roots)?;

    Ok(snapshot.library.folders)
}

/// Remove a music folder and forget its tracks.
///
/// The rows go immediately rather than waiting for a rescan: a folder the user
/// removed should disappear from the library at once. The asset grant already
/// made cannot be revoked without a restart, which is why the grant is
/// directory-scoped and made only from this handler.
#[tauri::command]
pub fn library_remove_folder(
    path: String,
    app: tauri::AppHandle,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<Vec<String>, String> {
    let target = path.trim().to_lowercase();
    let snapshot = {
        let mut settings = state.lock();
        settings.library.folders.retain(|f| f.to_lowercase() != target);
        settings.clone()
    };
    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;

    let removed = library.forget_root(path.trim()).map_err(|e| e.to_string())?;
    tracing::info!(root = %path.trim(), removed, "music folder removed");

    library.inner().watch_roots(roots_of(&snapshot));
    Ok(snapshot.library.folders)
}

#[tauri::command]
pub fn library_albums(
    limit: Option<i64>,
    offset: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Album>, String> {
    let (limit, offset) = group_page(limit, offset);
    library.query(|conn| db::albums(conn, limit, offset)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn library_artists(
    limit: Option<i64>,
    offset: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<NamedGroup>, String> {
    let (limit, offset) = group_page(limit, offset);
    library.query(|conn| db::artists(conn, limit, offset)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn library_genres(
    limit: Option<i64>,
    offset: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<NamedGroup>, String> {
    let (limit, offset) = group_page(limit, offset);
    library.query(|conn| db::genres(conn, limit, offset)).map_err(|e| e.to_string())
}

/// Tracks of one album, in disc and track order.
#[tauri::command]
pub fn library_album_tracks(
    album: String,
    artist: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    library.query(|conn| db::album_tracks(conn, &album, &artist)).map_err(|e| e.to_string())
}

/// Albums credited to one artist, oldest first.
#[tauri::command]
pub fn library_artist_albums(
    artist: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Album>, String> {
    library.query(|conn| db::artist_albums(conn, &artist)).map_err(|e| e.to_string())
}

/// Every track credited to one artist, in discography order.
#[tauri::command]
pub fn library_artist_tracks(
    artist: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::artist_tracks(conn, &artist, limit)).map_err(|e| e.to_string())
}

/// Every track tagged with one genre, grouped by album.
#[tauri::command]
pub fn library_genre_tracks(
    genre: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::genre_tracks(conn, &genre, limit)).map_err(|e| e.to_string())
}

/// The library's row for one path, or null when the file was never scanned.
///
/// This is how the player attaches artwork and tags to whatever the engine
/// reports: the engine knows a path and nothing more. A file played from the
/// Folders view that is outside every configured music folder has no row, and
/// null is the honest answer rather than an error.
#[tauri::command]
pub fn library_track(
    path: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Option<Track>, String> {
    library.query(|conn| db::track_by_path(conn, &path)).map_err(|e| e.to_string())
}

/// Full-text search. An empty or punctuation-only query returns nothing rather
/// than everything.
#[tauri::command]
pub fn library_search(
    query: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::search(conn, &query, limit)).map_err(|e| e.to_string())
}

/// Absolute path of a cached thumbnail, for the webview to load through the
/// asset protocol.
///
/// The key comes from the webview, so it is validated as a bare hex key before
/// it is joined to anything — see [`artwork::thumbnail_path`].
#[tauri::command]
pub fn library_artwork_path(
    key: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Option<String> {
    artwork::thumbnail_path(library.cache_dir(), &key).map(|p| p.display().to_string())
}

// --- bench (debug builds only) --------------------------------------------
//
// Phase 4's "done when" is a frame rate over a 50k-track library. These two
// build one and take it away again, so the claim can be measured on a machine
// that has no such library. They are behind `cfg(debug_assertions)`: a release
// binary must carry no command that writes invented rows into someone's
// library. See [`library::bench`] for the safety properties.

/// Fill the library with `tracks` synthetic rows and one cover per album.
///
/// `async` where every other handler is sync, deliberately: seeding 50k rows
/// encodes a few thousand JPEGs, which is seconds of CPU. A sync command would
/// run that on the main thread and freeze the window — the thing the UI is
/// about to be measured for. `spawn_blocking` keeps it off the main thread
/// while still letting the caller await a result.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn dev_seed_library(
    tracks: usize,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<library::bench::SeedReport, String> {
    // Capacity, not a guess: 200k rows is already four times the phase's
    // target and far past the point where the measurement says anything new.
    let tracks = tracks.clamp(1, 200_000);
    let db_path = library.db_path().to_path_buf();
    let cache_dir = library.cache_dir().to_path_buf();

    tauri::async_runtime::spawn_blocking(move || {
        // Its own connection, like the scanner's: this writes, and `query`
        // lends a shared reference. WAL mode is what makes the second
        // connection safe.
        let mut conn = db::open(&db_path).map_err(|e| e.to_string())?;
        library::bench::seed(&mut conn, &cache_dir, tracks).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("seed thread failed: {e}"))?
}

/// Remove every synthetic row, leaving real tracks untouched.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn dev_clear_seeded_library(library: tauri::State<'_, Arc<Library>>) -> Result<usize, String> {
    library.query(library::bench::clear).map_err(|e| e.to_string())
}

/// Clamp a requested page to something the bridge can carry.
fn page(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (limit.unwrap_or(MAX_ROWS).clamp(1, MAX_ROWS), offset.unwrap_or(0).max(0))
}

/// Clamp a requested page of an aggregate browse list. See [`MAX_GROUP_ROWS`].
fn group_page(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (limit.unwrap_or(MAX_GROUP_ROWS).clamp(1, MAX_GROUP_ROWS), offset.unwrap_or(0).max(0))
}

fn configured_roots(state: &tauri::State<'_, Mutex<Settings>>) -> Vec<PathBuf> {
    roots_of(&state.lock())
}

fn roots_of(settings: &Settings) -> Vec<PathBuf> {
    settings.library.folders.iter().map(PathBuf::from).collect()
}
