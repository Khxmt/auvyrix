//! Tauri IPC surface. Handlers stay thin: they translate a request into a
//! message for the owning subsystem and return, never blocking the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::Manager;

use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, OutputConfig};
use crate::audio::output::{self as output, DeviceInfo};
use crate::library::db::{Album, LibraryStats, NamedGroup, Track};
use crate::library::lyrics::{self, LyricsFetchOutcome, LyricsResult};
use crate::library::scanner::ScanProgress;
use crate::library::{self, artwork, db, FolderListing, Library};
use crate::os::effects::{self, WindowEffectStatus};
use crate::os::{self, picker, tray};
use crate::settings::{
    self, AudioSettings, DspSettings, LyricsSettings, MiniModeId, Settings, StreamingSettings,
    UiSettings, WindowSettings,
};
use crate::PlayerControl;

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

/// Replace the appearance settings, write them to disk, and apply the two axes
/// that are not the webview's to apply.
///
/// Transparency and the native window theme live outside the document: no
/// stylesheet can ask Windows for Mica. Returning the resulting
/// [`WindowEffectStatus`] from the write that caused it means the screen reports
/// what the compositor actually granted, from one round trip. A separate status
/// command would be two calls that can disagree.
#[tauri::command]
pub fn set_ui_settings(
    ui: UiSettings,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Mutex<Settings>>,
    effect: tauri::State<'_, Mutex<WindowEffectStatus>>,
) -> Result<WindowEffectStatus, String> {
    let ui = ui.sanitized();
    let (transparency, theme) = (ui.transparency, ui.theme);

    // Take a copy under the lock and release it before touching the filesystem.
    // Holding a lock across a write would block every other settings read for
    // the duration of the I/O.
    let snapshot = {
        let mut settings = state.lock();
        settings.ui = ui;
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;

    let status = effects::apply(&window, transparency, theme);
    *effect.lock() = status;
    Ok(status)
}

/// What the compositor currently has in effect, as last applied.
///
/// Read-only: the effect is applied by startup and by `set_ui_settings`, and
/// both write into this cell, so the two cannot disagree. A command that
/// re-applied the effect in order to report it would make opening Settings a
/// side effect.
#[tauri::command]
pub fn window_effect_status(
    effect: tauri::State<'_, Mutex<WindowEffectStatus>>,
) -> WindowEffectStatus {
    *effect.lock()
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

/// Replace the DSP settings, persist them, and tell the engine.
///
/// Called on every movement of a slider or a knob, which is why it does as
/// little as it does: the engine applies the change inside the running
/// stream — no reopen, no flush, filters ramping onto their new coefficients
/// over about 20 ms — and the file write is the only part that costs
/// anything. The handler stays thin and synchronous; see `audio::dsp` for
/// what the engine then does with it.
///
/// Sanitised here as well as on load, for the same reason every other
/// setting is: a value arriving from the webview and a value arriving from a
/// hand-edited file are the same problem.
#[tauri::command]
pub fn set_dsp_settings(
    dsp: DspSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
    engine: tauri::State<'_, Engine>,
) -> Result<(), String> {
    let dsp = dsp.sanitized();
    let snapshot = {
        let mut settings = state.lock();
        if settings.dsp == dsp {
            // A knob that reports the value it already has — a click that
            // did not move it, a slider snapping back to where it was — is
            // not a reason to write the file or disturb the chain.
            return Ok(());
        }
        settings.dsp = dsp;
        settings.clone()
    };

    // The engine first: it is what the listener hears, and a settings file
    // that cannot be written is no reason to leave the sound where it was.
    let sent = engine.send(EngineCommand::SetDsp(dsp));
    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;
    sent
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

// --- window modes ---------------------------------------------------------
//
// These are deliberately synchronous, with one deliberate exception. Tauri runs
// a sync handler on the main thread, which is where Win32 window manipulation
// belongs — the same argument `pick_folder` makes below about a COM modal
// dialog. The exception is `window_enter_mini`, which may have to *create* a
// window rather than move one: that blocks until the event loop has built the
// webview, so on the event loop's own thread it hangs. They are also the whole
// of the webview's reach over the windows: nothing in `src/` shows, hides,
// sizes or positions anything, which is what keeps `capabilities/` down to
// dragging and close.

/// Replace the window settings and persist them.
#[tauri::command]
pub fn set_window_settings(
    window: WindowSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        // The webview does not own the mini window's position — Rust records it
        // when the window is hidden — so a write from the screen keeps whatever
        // is already stored rather than carrying a stale copy back.
        let (x, y) = (settings.window.mini_x, settings.window.mini_y);
        settings.window = WindowSettings { mini_x: x, mini_y: y, ..window };
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// Replace the lyrics settings and persist them.
///
/// Behaviour rather than appearance — which sources the scan may read — so it
/// goes through its own setter and never re-applies a window effect, the
/// same separation `set_window_settings` makes.
#[tauri::command]
pub fn set_lyrics_settings(
    lyrics: LyricsSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.lyrics = lyrics;
        settings.clone()
    };
    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// Replace the streaming settings and persist them: which of the (phase 7,
/// still placeholder) streaming pages the sidebar shows. Visibility only —
/// showing a page puts its placeholder in the rail and streams nothing —
/// so, like the lyrics setter, it goes through its own handler and touches
/// no window effect.
#[tauri::command]
pub fn set_streaming_settings(
    streaming: StreamingSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.streaming = streaming;
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// Scan one audio file for lyrics: its embedded tag and/or a `.lrc` sidecar,
/// per the stored lyrics settings.
///
/// `async` deliberately, like `dev_seed_library`: reading and parsing a file
/// is I/O that belongs on a worker, not on the main thread a synchronous
/// handler runs on. The handler still stays thin — it reads the settings and
/// hands the path to [`lyrics::scan`], which owns every format.
#[tauri::command(async)]
pub fn lyrics_scan(path: String, state: tauri::State<'_, Mutex<Settings>>) -> LyricsResult {
    let options = lyrics::LyricsScanOptions::from(&state.lock().lyrics);
    lyrics::scan(Path::new(&path), &options)
}

/// Look a track up on LRCLIB and save what is found into its file.
///
/// The auto-search half of the lyrics viewer: called when the local scan
/// found nothing. `async` like `lyrics_scan`, and for the same reason —
/// this is network I/O plus a possible file rewrite, neither of which
/// belongs on the main thread. The engine snapshot decides whether the
/// write into the file happens now or is queued until the file unloads
/// (`library::lyrics::PendingEmbeds`); the lyrics themselves are returned
/// either way, ready to sync while the track plays.
#[tauri::command(async)]
pub fn lyrics_fetch_and_embed(
    path: String,
    state: tauri::State<'_, Mutex<Settings>>,
    engine: tauri::State<'_, Engine>,
    pending: tauri::State<'_, lyrics::PendingEmbeds>,
) -> LyricsFetchOutcome {
    let settings = state.lock().lyrics;
    if !settings.auto_search {
        return LyricsFetchOutcome {
            status: "disabled".to_string(),
            result: None,
            saved: None,
            retry_after_secs: None,
        };
    }
    let currently_loaded = engine.snapshot().track.as_ref().is_some_and(|track| track.path == path);
    lyrics::fetch_online(Path::new(&path), settings.embed_fetched, currently_loaded, &pending)
}

/// Shrink to the mini player at `mode`, remembering the choice.
///
/// `async` where its neighbours are sync, and that is a fix rather than a
/// style: the first call builds the mini window, `WebviewWindowBuilder` blocks
/// until the event loop has built it, and a synchronous handler *is* on the
/// event loop's thread — so picking a mini size froze the app outright
/// (wry#583). `#[tauri::command(async)]` leaves the body synchronous and runs it
/// on a worker, which is what Tauri's own documentation prescribes for creating
/// a window from a command.
#[tauri::command(async)]
pub fn window_enter_mini(mode: MiniModeId, app: tauri::AppHandle) -> Result<(), String> {
    os::window::choose_mini(&app, mode)
}

/// Back to the full window.
#[tauri::command]
pub fn window_exit_mini(app: tauri::AppHandle) -> Result<(), String> {
    os::window::exit_mini(&app)
}

/// Quit for real, whatever the close button is set to do.
#[tauri::command]
pub fn window_quit(app: tauri::AppHandle) {
    os::window::quit(&app);
}

/// Whether an icon can be put in the notification area.
///
/// Capability *and* outcome: `supported` answers for the platform, the managed
/// [`TrayHandles`] for whether the icon was actually created at startup. The
/// settings screen offers close-to-tray only while this is true, rather than
/// letting the user choose a close button that hides the app somewhere they
/// cannot reach — the same rule as `folder_picker_available`.
#[tauri::command]
pub fn tray_available(app: tauri::AppHandle) -> bool {
    tray::supported() && app.try_state::<tray::TrayHandles>().is_some()
}

/// Ask the main window to move to another track.
///
/// The mini player has its own webview and therefore its own copy of the
/// frontend's playlist, which is empty — the list being listened to lives in
/// the main window. So Previous and Next from the mini player are relayed to
/// that window rather than acted on locally. Play, pause, seek and volume are
/// not: those go straight to the engine, which knows what they mean.
#[tauri::command]
pub fn player_relay(action: PlayerControl, app: tauri::AppHandle) {
    crate::relay_player_control(&app, action);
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

/// Starting points for the Folders view: the configured library folders, the
/// usual per-user music locations, and the drives.
///
/// What makes the screen navigable without a path typed into it. The library
/// folders come from settings so the list stays in step with what is actually
/// indexed; see [`library::folder_places`] for why the drives come from a
/// bitmask rather than from probing each letter.
#[tauri::command]
pub fn list_folder_places(
    settings: tauri::State<'_, Mutex<Settings>>,
) -> Vec<library::FolderPlace> {
    let roots = settings.lock().library.folders.clone();
    library::folder_places(&roots)
}

/// Show the shell's folder picker and return what was chosen.
///
/// `Ok(None)` is a cancelled dialog — an outcome, not a failure, so the view
/// shows nothing rather than an error banner.
///
/// Deliberately **synchronous**: Tauri runs sync handlers on the main thread,
/// which is where a COM modal dialog belongs. Making this `async` would move it
/// to the runtime's pool and hang. See [`crate::os::picker`].
#[tauri::command]
pub fn pick_folder(
    start: Option<String>,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    // Owning the dialog to the app window is what stops it appearing behind
    // one. A window with no HWND is not a case that happens on Windows, and an
    // unowned dialog is still better than no dialog.
    #[cfg(windows)]
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        None
    };
    picker::pick_folder(start.as_deref(), owner)
}

/// Whether this build has a folder picker, so the UI can hide a button that
/// would only ever report a failure.
#[tauri::command]
pub fn folder_picker_available() -> bool {
    picker::available()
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

/// One folder from a batch add that was not added, with the reason — a batch
/// of five where two are already covered should add the other three and say
/// so, not fail whole.
#[derive(Debug, Clone, Serialize)]
pub struct SkippedFolder {
    pub path: String,
    pub reason: String,
}

/// What a batch folder add did: the full configured list, what this call
/// added, and what it skipped (already covered, not a directory, or over the
/// folder cap).
#[derive(Debug, Clone, Serialize)]
pub struct AddFoldersOutcome {
    pub folders: Vec<String>,
    pub added: Vec<String>,
    pub skipped: Vec<SkippedFolder>,
}

/// The folder cap `settings::LibrarySettings::sanitized` enforces, restated
/// so a batch add can report what it dropped instead of claiming folders the
/// settings file will not keep.
const MAX_LIBRARY_FOLDERS: usize = 64;

/// Split `candidates` into those to add and those already covered.
///
/// Covered means: the folder itself or a folder inside it is configured, or
/// an earlier candidate in the same batch covers it (adding `C:\Music` and
/// `C:\Music\Rock` together must not scan Rock twice). Windows paths are
/// case-insensitive, so `C:\Music` and `c:\music` are one folder scanned
/// twice — and because `tracks.path` is `UNIQUE` under binary collation, the
/// second spelling writes a *second row per file*, which then shows as every
/// track duplicated. Pure (no filesystem), so the batch rules are testable
/// without directories that only exist on one machine.
fn plan_additions(
    configured: &[String],
    candidates: &[PathBuf],
) -> (Vec<PathBuf>, Vec<SkippedFolder>) {
    let mut added: Vec<PathBuf> = Vec::new();
    let mut added_names: Vec<String> = Vec::new();
    let mut skipped: Vec<SkippedFolder> = Vec::new();

    for candidate in candidates {
        let shown = candidate.display().to_string();
        if configured.len() + added.len() >= MAX_LIBRARY_FOLDERS {
            skipped.push(SkippedFolder {
                path: shown,
                reason: format!(
                    "the library already holds the maximum of {MAX_LIBRARY_FOLDERS} folders"
                ),
            });
            continue;
        }
        if let Some(existing) = root_covering(configured, candidate) {
            skipped.push(SkippedFolder {
                path: shown,
                reason: format!("'{existing}' is already in your library"),
            });
            continue;
        }
        if let Some(existing) = root_covering(&added_names, candidate) {
            skipped.push(SkippedFolder {
                path: shown,
                reason: format!("already covered by '{existing}' in this batch"),
            });
            continue;
        }
        added_names.push(shown);
        added.push(candidate.clone());
    }
    (added, skipped)
}

/// One spelling of a typed path, in the platform's separators — the same
/// normalisation the scanner applies, so the stored root and the walked paths
/// agree byte for byte.
fn typed_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    #[cfg(windows)]
    {
        PathBuf::from(trimmed.replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(trimmed)
    }
}

/// Persist `added`, grant read access under each, re-arm the watch, and start
/// one scan over every configured root. The asset-protocol grant is the
/// security-relevant half: the webview can read files under a configured
/// music folder and nowhere else, so this is where that boundary is set, and
/// it is set from a path the user typed rather than from anything the page
/// chose. A scan already running is not an error — `Library::start_scan`
/// queues a follow-up pass over the new roots.
fn commit_additions(
    added: &[PathBuf],
    app: &tauri::AppHandle,
    library: &tauri::State<'_, Arc<Library>>,
    state: &tauri::State<'_, Mutex<Settings>>,
) -> Result<Vec<String>, String> {
    let snapshot = {
        let mut settings = state.lock();
        for path in added {
            settings.library.folders.push(path.display().to_string());
        }
        settings.library = settings.library.clone().sanitized();
        settings.clone()
    };
    settings::save(app, &snapshot).map_err(|e| e.to_string())?;

    if !added.is_empty() {
        crate::grant_asset_access(app, added);
    }

    let roots = roots_of(&snapshot);
    library.inner().watch_roots(roots.clone());
    if !added.is_empty() {
        library.inner().start_scan(roots)?;
    }

    Ok(snapshot.library.folders)
}

/// Add a music folder: persist it, grant the webview read access under it,
/// re-arm the watch, and scan. The Folders view's single-folder add; the
/// Settings page uses the batch form below.
#[tauri::command]
pub fn library_add_folder(
    path: String,
    app: tauri::AppHandle,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<Vec<String>, String> {
    let candidate = typed_path(&path);
    if !candidate.is_dir() {
        return Err(format!("'{}' is not a directory", candidate.display()));
    }

    let configured = state.lock().library.folders.clone();
    let (added, skipped) = plan_additions(&configured, std::slice::from_ref(&candidate));
    if let Some(first) = skipped.into_iter().next() {
        return Err(first.reason);
    }

    commit_additions(&added, &app, &library, &state)
}

/// Add several music folders in one gesture: each is validated and judged on
/// its own, the survivors are persisted together, and one scan covers the
/// whole configured list. Adding folders one command at a time would start
/// (and, before scan queueing, fail on) a scan per folder.
#[tauri::command]
pub fn library_add_folders(
    paths: Vec<String>,
    app: tauri::AppHandle,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<AddFoldersOutcome, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut skipped: Vec<SkippedFolder> = Vec::new();
    for raw in &paths {
        if raw.trim().is_empty() {
            continue;
        }
        let candidate = typed_path(raw);
        if !candidate.is_dir() {
            skipped.push(SkippedFolder {
                path: candidate.display().to_string(),
                reason: format!("'{}' is not a directory", candidate.display()),
            });
            continue;
        }
        candidates.push(candidate);
    }

    let configured = state.lock().library.folders.clone();
    let (added, mut covered) = plan_additions(&configured, &candidates);
    skipped.append(&mut covered);

    let added_names: Vec<String> = added.iter().map(|p| p.display().to_string()).collect();
    let folders = commit_additions(&added, &app, &library, &state)?;
    // `sanitized` is the last word on the cap; report only what survived it.
    let added_names: Vec<String> = added_names
        .into_iter()
        .filter(|name| folders.iter().any(|f| f.eq_ignore_ascii_case(name)))
        .collect();

    Ok(AddFoldersOutcome { folders, added: added_names, skipped })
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

/// Every track in the library, one page at a time.
///
/// The Songs screen. This one really does page — it is not an aggregate, so an
/// offset resumes — and `sort` picks between `ORDER BY` clauses written in
/// [`db::TrackSort`]; nothing from here reaches the SQL. An unknown sort is an
/// error rather than a silent fall back to the default, which would show a
/// list that looks almost right.
///
/// `genre` and `quality` narrow the list the same way: `quality` chooses
/// between predicates written in [`db::TrackQuality`], and `genre` is bound as
/// a parameter. An unknown quality band is refused for the same reason an
/// unknown sort is — a filter that silently did nothing would be a screen
/// claiming to be filtered.
#[tauri::command]
pub fn library_tracks(
    sort: String,
    desc: Option<bool>,
    genre: Option<String>,
    quality: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let sort = db::TrackSort::parse(&sort).ok_or_else(|| format!("unknown track sort: {sort}"))?;
    let quality = match quality.as_deref() {
        None => db::TrackQuality::Any,
        Some(name) => {
            db::TrackQuality::parse(name).ok_or_else(|| format!("unknown track quality: {name}"))?
        }
    };
    let filter = db::TrackFilter { genre, quality };
    let (limit, offset) = page(limit, offset);
    library
        .query(|conn| db::tracks(conn, sort, desc.unwrap_or(false), &filter, limit, offset))
        .map_err(|e| e.to_string())
}

/// A random run of tracks from the whole library — what "shuffle category"
/// plays.
///
/// Takes no offset: the order is random, so there is no page two to resume.
/// See [`db::random_tracks`].
#[tauri::command]
pub fn library_random_tracks(
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::random_tracks(conn, limit)).map_err(|e| e.to_string())
}

/// Tracks of one album, in disc and track order.
#[tauri::command]
pub fn library_album_tracks(
    album: String,
    artist: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::album_tracks(conn, &album, &artist, limit)).map_err(|e| e.to_string())
}

/// Albums credited to one artist, oldest first.
#[tauri::command]
pub fn library_artist_albums(
    artist: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Album>, String> {
    let (limit, _) = group_page(limit, None);
    library.query(|conn| db::artist_albums(conn, &artist, limit)).map_err(|e| e.to_string())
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

/// The library's rows for one directory, in disc and track order.
///
/// What the Folders view lists once a folder is indexed: real titles, artists
/// and artwork keys, for exactly the directory on screen. A directory the
/// scanner has never seen returns no rows, and the view falls back to the file
/// names [`list_folder`] reports.
#[tauri::command]
pub fn library_folder_tracks(
    folder: String,
    limit: Option<i64>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    let (limit, _) = page(limit, None);
    library.query(|conn| db::folder_tracks(conn, &folder, limit)).map_err(|e| e.to_string())
}

/// Whether the library holds anything from this directory.
///
/// The Folders view asks before deciding between showing tags and offering to
/// index, so the offer appears only where it would actually change something.
#[tauri::command]
pub fn library_folder_indexed(
    folder: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<bool, String> {
    library.query(|conn| db::folder_is_indexed(conn, &folder)).map_err(|e| e.to_string())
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
/// it is joined to anything — see [`artwork::thumbnail_path`]. `large` asks
/// for the 720px rendition the player shows; it falls back to the 320px
/// thumbnail when no large file exists yet (see
/// [`artwork::thumbnail_path_sized`]).
#[tauri::command]
pub fn library_artwork_path(
    key: String,
    large: Option<bool>,
    library: tauri::State<'_, Arc<Library>>,
) -> Option<String> {
    artwork::thumbnail_path_sized(library.cache_dir(), &key, large.unwrap_or(false))
        .map(|p| p.display().to_string())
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
///
/// The clear is followed by the housekeeping a scan would have done, because
/// 50k deleted rows leave the two biggest messes this app can make: a
/// write-ahead log that will not auto-checkpoint until something writes again,
/// and a freelist holding the whole seeded library's pages. On this machine
/// that was a 49 MB database and a 48 MB log behind 294 real tracks, carried
/// from one bench run into every session after it.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn dev_clear_seeded_library(library: tauri::State<'_, Arc<Library>>) -> Result<usize, String> {
    let removed = library.query(library::bench::clear).map_err(|e| e.to_string())?;

    let cache_dir = library.cache_dir().to_path_buf();
    library
        .query(|conn| {
            match artwork::sweep_orphans(&cache_dir, conn) {
                Ok(n) => tracing::info!(removed = n, "swept seeded thumbnails"),
                Err(e) => tracing::warn!(error = %e, "thumbnail sweep failed"),
            }
            db::reclaim_if_bloated(conn)
        })
        .map_err(|e| e.to_string())?;

    Ok(removed)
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

/// A configured root that is `candidate` itself or an ancestor of it, if any.
///
/// Compared case-insensitively and by path component rather than by string
/// prefix: `C:\Music2` starts with the characters of `C:\Music` but is not
/// inside it, and a `starts_with` on the raw strings would refuse the wrong
/// folder. Trailing separators are normalised away by `Path`'s own iteration.
fn root_covering(roots: &[String], candidate: &Path) -> Option<String> {
    fn components(path: &Path) -> Vec<String> {
        path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect()
    }

    let target = components(candidate);
    roots
        .iter()
        .find(|folder| {
            let root = components(Path::new(folder.as_str()));
            !root.is_empty() && root.len() <= target.len() && target[..root.len()] == root[..]
        })
        .cloned()
}

fn roots_of(settings: &Settings) -> Vec<PathBuf> {
    settings.library.folders.iter().map(PathBuf::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adding a folder twice under two spellings used to scan it twice, and
    /// because `tracks.path` is `UNIQUE` under binary collation the second
    /// spelling wrote a second row per file — every track shown twice.
    #[test]
    fn a_root_already_configured_is_recognised_whatever_its_casing() {
        let roots = vec![r"C:\Users\me\Music".to_string()];

        assert_eq!(
            root_covering(&roots, Path::new(r"c:\users\me\music")).as_deref(),
            Some(r"C:\Users\me\Music")
        );
        assert_eq!(
            root_covering(&roots, Path::new(r"C:\USERS\ME\MUSIC")).as_deref(),
            Some(r"C:\Users\me\Music")
        );
    }

    #[test]
    fn a_folder_inside_a_configured_root_is_already_covered() {
        let roots = vec![r"C:\Users\me\Music".to_string()];
        assert_eq!(
            root_covering(&roots, Path::new(r"C:\Users\me\Music\Summer Playlist")).as_deref(),
            Some(r"C:\Users\me\Music")
        );
    }

    /// The reason this compares components rather than string prefixes: these
    /// two share every character of the shorter one and are different folders.
    #[test]
    fn a_sibling_whose_name_starts_with_a_configured_root_is_not_covered() {
        let roots = vec![r"C:\Music".to_string()];
        assert_eq!(root_covering(&roots, Path::new(r"C:\Music2")), None);
        assert_eq!(root_covering(&roots, Path::new(r"C:\Musicians\Demos")), None);
    }

    #[test]
    fn a_folder_above_a_configured_root_is_not_covered_by_it() {
        // Adding the parent is legitimate: it indexes more, not the same twice.
        let roots = vec![r"C:\Users\me\Music\Rock".to_string()];
        assert_eq!(root_covering(&roots, Path::new(r"C:\Users\me\Music")), None);
    }

    /// A batch add judges each folder against the configured list *and*
    /// against the batch itself: `Music` and `Music\Rock` together scan Rock
    /// once, and the covered one is reported rather than failing the batch.
    #[test]
    fn a_batch_add_covers_nested_folders_within_itself() {
        let configured = vec![r"D:\Tunes".to_string()];
        let candidates = vec![
            PathBuf::from(r"C:\Music"),
            PathBuf::from(r"C:\Music\Rock"),
            PathBuf::from(r"d:\tunes"),
            PathBuf::from(r"E:\Elsewhere"),
        ];

        let (added, skipped) = plan_additions(&configured, &candidates);

        assert_eq!(added, vec![PathBuf::from(r"C:\Music"), PathBuf::from(r"E:\Elsewhere")]);
        assert_eq!(skipped.len(), 2, "{skipped:?}");
        assert!(skipped[0].reason.contains("in this batch"), "{skipped:?}");
        assert!(skipped[1].reason.contains("already in your library"), "{skipped:?}");
    }

    #[test]
    fn a_batch_add_stops_at_the_folder_cap_and_says_so() {
        let configured: Vec<String> =
            (0..MAX_LIBRARY_FOLDERS).map(|i| format!(r"C:\F{i}")).collect();
        let (added, skipped) = plan_additions(&configured, &[PathBuf::from(r"C:\OneTooMany")]);

        assert!(added.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].reason.contains("maximum"), "{skipped:?}");
    }

    #[test]
    fn nothing_is_covered_when_no_folder_is_configured() {
        assert_eq!(root_covering(&[], Path::new(r"C:\Users\me\Music")), None);
        assert_eq!(
            root_covering(&[String::new()], Path::new(r"C:\Users\me\Music")),
            None,
            "a blank entry must not match every folder on the machine"
        );
    }
}
