//! Auvyrix — bit-perfect lossless music player.
//!
//! The Rust side owns everything real-time or I/O bound: the audio engine, the
//! media library, and streaming sources. The webview owns presentation only.

pub mod audio;
mod commands;
pub mod library;
pub mod os;
pub mod settings;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tracing_subscriber::EnvFilter;

use audio::engine::{Engine, EngineCommand, EngineSnapshot};
use library::Library;

/// Counts heap traffic so the real-time path can be asserted allocation-free.
/// Test builds only — it adds a thread-local read per allocation.
#[cfg(test)]
#[global_allocator]
static ALLOC_AUDIT: audio::alloc_audit::AuditAllocator = audio::alloc_audit::AuditAllocator;

/// Event carrying engine state to the webview.
pub const PLAYER_STATE_EVENT: &str = "player:state";

/// Event asking the main window to move to another track.
pub const PLAYER_CONTROL_EVENT: &str = "player:control";

/// Event telling the mini window which size it is now.
///
/// Switching sizes resizes the existing window rather than rebuilding it — that
/// is the point, since rebuilding would pay a webview's startup each time — so
/// its document is not reloaded and would otherwise keep laying itself out for
/// the size it opened at.
pub const MINI_MODE_EVENT: &str = "window:mini-mode";

/// Sampling interval for that event — roughly 60 Hz.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(16);

/// A transport action that only the webview can carry out.
///
/// Play, pause and seek go straight to the engine, because the engine knows
/// what they mean. Previous and Next do not: what follows the current track is
/// decided by the frontend's stand-in playlist, so these are relayed rather
/// than executed. Phase 6's `queue.rs` is what moves that answer into Rust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerControl {
    Previous,
    Next,
}

/// Ask the **main** window to act on a transport control.
///
/// Addressed to one window on purpose. Each webview has its own copy of the
/// frontend's playlist state, and only the main window's copy holds the list
/// the user is listening to; broadcast, the mini player would advance a second,
/// empty playlist of its own and the track would move twice.
pub fn relay_player_control(app: &AppHandle, action: PlayerControl) {
    if let Err(e) = app.emit_to(os::window::MAIN, PLAYER_CONTROL_EVENT, action) {
        tracing::warn!(error = %e, ?action, "could not relay a transport control");
    }
}

/// Build and run the Tauri application.
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("AUVYRIX_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting Auvyrix");

    tauri::Builder::default()
        // First in the chain, as the plugin requires. One running Auvyrix per
        // machine: with the close button hiding to the tray, launching the
        // shortcut again is the normal way someone comes back, and a second
        // process would fight the first for the exclusive WASAPI endpoint and
        // write into the same SQLite WAL. Reveal the one already running
        // instead.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tracing::info!("a second launch was asked for; showing the running window");
            os::window::show_main(app);
        }))
        .setup(|app| {
            // Loaded once at startup and held in memory; the webview reads this
            // copy rather than the file. A bad file yields defaults instead of
            // failing setup — see `settings::load_from`.
            let loaded = settings::load(app.handle());
            tracing::debug!(?loaded, "settings loaded");
            let output = audio::engine::OutputConfig {
                device_id: loaded.audio.device_id.clone(),
                exclusive: loaded.audio.exclusive,
                buffer_ms: loaded.audio.buffer_ms,
            };
            // Read before the move: the window effect is not a stylesheet, so
            // nothing in the webview can restore it. Without this a chosen
            // backdrop would be lost on every restart until the user opened
            // Settings and touched the control again.
            let (transparency, theme) = (loaded.ui.transparency, loaded.ui.theme);
            // Read before the move for the same reason, and for one more: the
            // chain is not part of opening a stream, so nothing on the audio
            // path would ever ask for it. Without this an equaliser set last
            // session would sit in the settings file doing nothing until a
            // control was touched.
            let dsp = loaded.dsp;
            app.manage(Mutex::new(loaded));

            // The status is managed state rather than a local, so the settings
            // screen can report what the compositor granted at startup instead
            // of having nothing to say until the control is touched.
            let status = match app.get_webview_window("main") {
                Some(window) => os::effects::apply(&window, transparency, theme),
                None => {
                    tracing::warn!("no main window at setup; window effects not applied");
                    os::effects::WindowEffectStatus::default()
                }
            };
            app.manage(Mutex::new(status));

            // The engine opens no device until the first load, so this is safe
            // on a machine with no audio endpoint at all.
            let engine = Engine::spawn_with_output(output);
            if let Err(e) = engine.send(EngineCommand::SetDsp(dsp)) {
                tracing::warn!(error = %e, "could not apply the stored DSP settings");
            }
            app.manage(engine);

            // The library is opened after the settings, because the folders it
            // watches and the paths the webview may read both come from them.
            let library = Arc::new(open_library(app.handle()));
            let roots: Vec<PathBuf> = app
                .state::<Mutex<settings::Settings>>()
                .lock()
                .library
                .folders
                .iter()
                .map(PathBuf::from)
                .collect();

            // The webview may read thumbnails and the user's own music, and
            // nothing else. The scope starts empty in `tauri.conf.json` and is
            // widened here, from configured paths only — never `**`.
            grant_asset_access(app.handle(), &[library.cache_dir().to_path_buf()]);
            grant_asset_access(app.handle(), &roots);

            // Watch, but do not scan on startup: a rescan at every launch
            // would hammer the disk of a listener with a large library for no
            // benefit. Changes made while the app was closed are picked up by
            // the next explicit rescan.
            library.watch_roots(roots);
            app.manage(library);

            // Lyrics fetched online while their file was playing, waiting
            // for that file to unload before the tag write (see
            // `library::lyrics::PendingEmbeds`). Managed here because the
            // state pump below is what flushes it.
            app.manage(library::lyrics::PendingEmbeds::default());

            // The tray is what makes the close button something other than a
            // quit, so it is built before anything can be closed. A tray that
            // will not build is survived rather than fatal — but the settings
            // screen then stops offering close-to-tray, because a close button
            // that hides the app with no icon to bring it back is worse than
            // one that quits.
            // Which window the user is in. Managed rather than inferred from
            // visibility; see `os::window::MiniActive`.
            app.manage(os::window::MiniActive::default());

            match os::tray::build(app.handle()) {
                Ok(handles) => {
                    app.manage(handles);
                }
                Err(e) => tracing::warn!(error = %e, "no tray icon; closing will quit"),
            }

            spawn_state_pump(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close is intercepted here rather than in `TitleBar.svelte` so that
            // Alt+F4 and a close from the taskbar behave the same as the chrome
            // button — the webview only ever sees its own button.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if close_hides(app) {
                    api.prevent_close();
                    os::window::hide_to_tray(app);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::get_settings,
            commands::set_ui_settings,
            commands::window_effect_status,
            commands::set_audio_settings,
            commands::set_last_folder,
            commands::set_window_settings,
            commands::set_lyrics_settings,
            commands::set_streaming_settings,
            commands::set_dsp_settings,
            commands::lyrics_scan,
            commands::lyrics_fetch_and_embed,
            commands::window_enter_mini,
            commands::window_exit_mini,
            commands::window_quit,
            commands::tray_available,
            commands::player_relay,
            commands::player_load,
            commands::player_play,
            commands::player_pause,
            commands::player_toggle,
            commands::player_stop,
            commands::player_seek,
            commands::player_set_volume,
            commands::player_set_next,
            commands::player_snapshot,
            commands::list_folder,
            commands::list_folder_places,
            commands::pick_folder,
            commands::folder_picker_available,
            commands::list_output_devices,
            commands::library_stats,
            commands::library_scan,
            commands::library_scan_progress,
            commands::library_cancel_scan,
            commands::library_add_folder,
            commands::library_add_folders,
            commands::library_remove_folder,
            commands::library_albums,
            commands::library_artists,
            commands::library_genres,
            commands::library_tracks,
            commands::library_random_tracks,
            commands::library_album_tracks,
            commands::library_artist_albums,
            commands::library_artist_tracks,
            commands::library_genre_tracks,
            commands::library_track,
            commands::library_folder_tracks,
            commands::library_folder_indexed,
            commands::library_search,
            commands::library_artwork_path,
            // Debug only; see `commands::dev_seed_library`. `generate_handler!`
            // takes no `cfg` on the list itself, so the attribute goes on the
            // handlers and these two names simply do not exist in a release
            // build — which is why the whole entry is cfg'd here too.
            #[cfg(debug_assertions)]
            commands::dev_seed_library,
            #[cfg(debug_assertions)]
            commands::dev_clear_seeded_library
        ])
        .build(tauri::generate_context!())
        .expect("failed to start the Auvyrix window")
        .run(|app, event| match event {
            // Tauri exits when the last window closes. With close-to-tray that
            // is exactly what must not happen: the windows are hidden, nothing
            // is on screen, and the music is still playing. `os::window::quit`
            // is the one path that is allowed through, and it reaches `Exit`
            // below.
            // `os::window::quit` is allowed through; a close is not. Both arrive
            // as this one event, and without the first condition Quit would be
            // refused by the guard meant for the close button.
            tauri::RunEvent::ExitRequested { api, .. }
                if !os::window::quit_requested() && close_hides(app) =>
            {
                api.prevent_exit();
            }
            // The write-ahead log only auto-checkpoints on a write commit, so
            // the log left by the last write of a session — a folder added, a
            // scan cancelled — would otherwise stay on disk until something
            // writes again, which may be never. Exit is the one moment nothing
            // more is coming.
            tauri::RunEvent::Exit => {
                if let Some(library) = app.try_state::<Arc<Library>>() {
                    library.checkpoint();
                }
            }
            _ => {}
        });
}

/// Whether closing a window should hide the app instead of ending it.
///
/// Two conditions, not one. The setting says what the user asked for; the tray
/// says whether it can be honoured. Hiding the last window with no icon in the
/// notification area leaves a process the user can hear and cannot reach, so a
/// failed tray turns the close button back into a quit regardless of the
/// setting — the same rule as the window effects, where the UI reports what was
/// granted rather than what was asked for.
fn close_hides(app: &AppHandle) -> bool {
    if app.try_state::<os::tray::TrayHandles>().is_none() {
        return false;
    }
    app.try_state::<Mutex<settings::Settings>>()
        .is_some_and(|s| s.lock().window.close_action == settings::CloseActionId::Tray)
}

/// Open the library under the app's own data and cache directories.
///
/// The database is user data (it holds the user's folders' contents) and the
/// thumbnails are a cache (they can be rebuilt from the files), so they live
/// in the two directories the platform means for exactly that.
fn open_library(app: &AppHandle) -> Library {
    let data_dir = app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cache_dir = app.path().app_cache_dir().unwrap_or_else(|_| data_dir.clone());
    let db_path = data_dir.join("library.db");
    let artwork_cache = library::artwork::cache_dir(&cache_dir);
    tracing::info!(db = %db_path.display(), artwork = %artwork_cache.display(), "opening library");
    Library::open_or_degraded(&db_path, &artwork_cache)
}

/// Let the webview read files under `dirs` through the asset protocol.
///
/// This is the whole of the webview's filesystem reach: `assetProtocol.scope`
/// is empty in `tauri.conf.json`, and every widening of it happens here, from
/// a path the user configured. Artwork and audio are served from the user's
/// own folders, so the grant is recursive per folder rather than one pattern
/// covering the disk.
pub(crate) fn grant_asset_access(app: &AppHandle, dirs: &[PathBuf]) {
    let scope = app.asset_protocol_scope();
    for dir in dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        match scope.allow_directory(dir, true) {
            Ok(()) => tracing::debug!(dir = %dir.display(), "asset access granted"),
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "cannot grant asset access")
            }
        }
    }
}

/// Sample engine state at ~60 Hz and emit **one** coalesced event per tick.
///
/// Two deliberate properties:
///
/// * One event, not one per field. Position, state, format and track travel
///   together, so the UI never renders a frame where the position belongs to
///   the previous track.
/// * Nothing is emitted when nothing changed. While stopped the engine is
///   silent on the bridge; while playing the position advances every tick, so
///   it emits at the sampling rate and no faster.
///
/// Per-frame IPC — an event per audio callback — would saturate the bridge and
/// jank the UI. That is the failure this design exists to avoid.
fn spawn_state_pump(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("auvyrix-state-pump".into())
        .spawn(move || {
            let mut last: Option<EngineSnapshot> = None;

            loop {
                std::thread::sleep(SAMPLE_INTERVAL);

                // The engine is dropped during shutdown; that is the signal to
                // stop, not an error.
                let Some(engine) = app.try_state::<Engine>() else { break };
                let snapshot = engine.snapshot();

                if last.as_ref() == Some(&snapshot) {
                    continue;
                }

                // The tray's now-playing line and Play/Pause item follow the
                // same diff, so they cost nothing while the engine is idle. Ahead
                // of the emit: the tray is the only surface visible while the
                // app is hidden, which is exactly when an emit may fail.
                if last.as_ref().map(tray_facts) != Some(tray_facts(&snapshot)) {
                    os::tray::update(&app, &snapshot);
                    // A track change or a stop is the moment a file whose
                    // fetched lyrics were queued for writing has unloaded
                    // and can be rewritten safely. Each write runs on its
                    // own thread, so nothing here stalls the pump.
                    if let Some(pending) = app.try_state::<library::lyrics::PendingEmbeds>() {
                        let current = snapshot.track.as_ref().map(|t| t.path.as_str());
                        let stopped = snapshot.state == audio::engine::PlayState::Stopped;
                        pending.flush_ready(current, stopped);
                    }
                }

                // Logged and carried on, not fatal. Hidden to the tray there may
                // be no webview listening at this instant, and a pump that
                // stopped for good would leave the UI frozen on the next
                // reshow — with the music still playing behind it.
                if let Err(e) = app.emit(PLAYER_STATE_EVENT, &snapshot) {
                    tracing::warn!(error = %e, "could not emit player state");
                }
                last = Some(snapshot);
            }

            tracing::debug!("state pump exiting");
        })
        .expect("spawning the state pump");
}

/// The part of a snapshot the tray menu shows.
///
/// The pump ticks at 60 Hz and the position advances on every one of them; the
/// tray says what is playing and whether it is playing, which changes once a
/// track. Comparing only those two is what keeps the menu off the main thread
/// for the other 59 ticks a second.
fn tray_facts(snapshot: &EngineSnapshot) -> (Option<&str>, audio::engine::PlayState) {
    (snapshot.track.as_ref().map(|t| t.path.as_str()), snapshot.state)
}
