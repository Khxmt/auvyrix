//! Auvyrix — bit-perfect lossless music player.
//!
//! The Rust side owns everything real-time or I/O bound: the audio engine, the
//! media library, and streaming sources. The webview owns presentation only.

pub mod audio;
mod commands;
mod commons;
mod credits;
mod heroes;
pub mod library;
pub mod os;
pub mod queue;
pub mod settings;
pub mod stream;
mod wallpaper;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

use audio::engine::{Engine, EngineCommand, EngineSnapshot, PlayState};
use library::Library;
use stream::download::Downloads;
use stream::opener::Streams;

/// Counts heap traffic so the real-time path can be asserted allocation-free.
/// Test builds only — it adds a thread-local read per allocation.
#[cfg(test)]
#[global_allocator]
static ALLOC_AUDIT: audio::alloc_audit::AuditAllocator = audio::alloc_audit::AuditAllocator;

/// Event carrying engine state to the webview.
pub const PLAYER_STATE_EVENT: &str = "player:state";

/// Event carrying what is being saved, sent only while that changes.
pub const DOWNLOADS_STATE_EVENT: &str = "downloads:state";

/// Event telling the mini window which size it is now.
///
/// Switching sizes resizes the existing window rather than rebuilding it — that
/// is the point, since rebuilding would pay a webview's startup each time — so
/// its document is not reloaded and would otherwise keep laying itself out for
/// the size it opened at.
pub const MINI_MODE_EVENT: &str = "window:mini-mode";

/// Sampling interval for that event — roughly 60 Hz.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(16);

/// How often the media overlay's scrubber is re-synced with the engine while
/// playing. Windows extrapolates between timeline updates, so once a second is
/// enough to recover from a seek without hopping the UI thread every frame.
const MEDIA_TIMELINE_INTERVAL: Duration = Duration::from_secs(1);

/// Everything that is logged goes through here.
///
/// The HTTP client is left out whatever the filter says. At `debug` it writes
/// the address of every request, a Jamendo address has the listener's own ID in
/// it, and logs get attached to bug reports.
pub(crate) fn logging<W>(filter: EnvFilter, to: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    let quiet = filter_fn(|about| !about.target().starts_with("ureq"));
    let layer = tracing_subscriber::fmt::layer().with_target(false).with_writer(to);
    tracing_subscriber::registry().with(filter).with(quiet).with(layer)
}

/// Build and run the Tauri application.
pub fn run() {
    let filter = EnvFilter::try_from_env("AUVYRIX_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    logging(filter, std::io::stdout).init();

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting Auvyrix");

    tauri::Builder::default()
        // First in the chain, as the plugin requires. One running Auvyrix per
        // machine: with the close button hiding to the tray, launching the
        // shortcut again is the normal way someone comes back, and a second
        // process would fight the first for the exclusive WASAPI endpoint and
        // write into the same SQLite WAL. Reveal the one already running
        // instead.
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            tracing::info!("a second launch was asked for; showing the running window");
            // A file handed to the running instance — a double-click in
            // Explorer while Auvyrix is in the tray — plays it instead of
            // being ignored. The window is shown either way.
            os::open::open_from_args(app, argv, Path::new(&cwd));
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
                bit_perfect: loaded.audio.bit_perfect,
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
            // The persisted repeat/shuffle modes seed the queue the same
            // way: they are preferences, so they must still hold on the
            // first list played this session, not only after the modes menu
            // is opened. The queue's contents are session state and start
            // empty. Read before the move, like `dsp` above.
            let playback = loaded.playback;
            // Streaming sends nothing by existing: a source is asked when its
            // page is searched or one of its tracks is played.
            let cache_dir = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir());
            // Like the sources below, it sends nothing by existing.
            let commons = Arc::new(commons::Commons::new());
            let wallpapers =
                wallpaper::Wallpapers::new(cache_dir.join("wallpaper"), Arc::clone(&commons));
            let heroes = heroes::Heroes::new(cache_dir.join("heroes"), commons);
            // The library comes first because a stream that has been saved plays
            // from its file, and only the library knows which those are.
            let library = Arc::new(open_library(app.handle()));
            let jamendo = os::credentials::read(os::credentials::JAMENDO).unwrap_or_default();
            let streams = Arc::new(Streams::new(
                Default::default(),
                stream::jamendo::Jamendo::new(jamendo),
                Arc::new(stream::transfer::Cache::new(
                    cache_dir.join("streams"),
                    loaded.streaming.cache_limit_bytes(),
                    Default::default(),
                )),
                stream::covers::Covers::new(cache_dir.join("stream-covers.tsv")),
                Arc::clone(&library),
            ));
            streams.set_prefer(loaded.streaming.prefer);
            app.manage(Arc::clone(&streams));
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
            let engine = Engine::spawn_with_output(output, Arc::clone(&streams) as _);
            if let Err(e) = engine.send(EngineCommand::SetDsp(dsp)) {
                tracing::warn!(error = %e, "could not apply the stored DSP settings");
            }
            app.manage(engine);

            // The queue: what plays next, decided in Rust so the main
            // window, the mini player, the tray and the state pump all ask
            // the same object. Managed beside the engine it feeds.
            let mut play_queue = queue::PlayQueue::new();
            play_queue.set_repeat(playback.repeat);
            if playback.shuffle {
                play_queue.set_shuffle(true, None);
            }
            app.manage(Mutex::new(play_queue));

            // Files in the launch command line — Explorer's "Open with" and
            // the installer's file associations both start the exe with the
            // path in argv. Same path as a second launch, so an association
            // behaves identically whether or not Auvyrix is already running.
            let cwd = std::env::current_dir().unwrap_or_default();
            os::open::open_from_args(app.handle(), std::env::args_os().skip(1), &cwd);

            // The folders the library watches and the paths the webview may read
            // both come from the settings.
            let roots: Vec<PathBuf> = app
                .state::<Mutex<settings::Settings>>()
                .lock()
                .library
                .folders
                .iter()
                .map(PathBuf::from)
                .collect();

            // The webview may read thumbnails, the wallpaper, the banners' photos and
            // the user's own music, and nothing else. The scope starts empty in `tauri.conf.json` and is
            // widened here, from configured paths only — never `**`.
            grant_asset_access(app.handle(), &[library.cache_dir().to_path_buf()]);
            grant_asset_access(app.handle(), &[wallpapers.dir().to_path_buf()]);
            app.manage(wallpapers);
            grant_asset_access(app.handle(), &[heroes.dir().to_path_buf()]);
            app.manage(heroes);
            grant_asset_access(app.handle(), &roots);

            // Watch, but do not scan on startup: a rescan at every launch
            // would hammer the disk of a listener with a large library for no
            // benefit. Changes made while the app was closed are picked up by
            // the next explicit rescan.
            library.watch_roots(roots);
            app.manage(library);

            // What was being saved when the app closed carries on by itself,
            // unless it was paused. After the watch, which is what notices the
            // files.
            let handle = app.handle().clone();
            let downloads =
                Arc::new(Downloads::new(streams, move || commands::download_folder(&handle)));
            app.manage(Arc::clone(&downloads));
            let handle = app.handle().clone();
            downloads.start(move |state| {
                if let Err(e) = handle.emit(DOWNLOADS_STATE_EVENT, state) {
                    tracing::debug!(error = %e, "could not publish the downloads");
                }
            });

            // Lyrics fetched online while their file was playing, waiting
            // for that file to unload before the tag write (see
            // `library::lyrics::PendingEmbeds`). Managed here because the
            // state pump below is what flushes it.
            app.manage(library::lyrics::PendingEmbeds::default());

            // Tag edits made against the playing file, waiting for it to
            // unload before the file rewrite (see
            // `library::tags::PendingTagWrites`). Managed for the same reason
            // as the lyrics queue above, and flushed by the same pump.
            app.manage(library::tags::PendingTagWrites::default());

            // The last cover found online, until the editor showing it saves.
            app.manage(library::artwork::FoundCover::default());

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

            // The media overlay and global media keys: built after the tray,
            // anchored to the main window, in `setup` on the UI thread as SMTC
            // requires. A failure is survived the same way a missing tray is.
            match os::media::build(app.handle()) {
                Ok(controls) => {
                    app.manage(controls);
                }
                Err(e) => tracing::warn!(error = %e, "no media overlay; media keys unavailable"),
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
            commands::set_general_settings,
            commands::set_ui_settings,
            commands::window_effect_status,
            commands::set_audio_settings,
            commands::set_last_folder,
            commands::set_window_settings,
            commands::set_lyrics_settings,
            commands::set_streaming_settings,
            commands::stream_search,
            commands::stream_album,
            commands::stream_conversions,
            commands::stream_cache_size,
            commands::stream_cache_clear,
            commands::stream_artwork,
            commands::stream_shelf,
            commands::stream_thumbnail,
            commands::stream_open_page,
            commands::jamendo_set_id,
            commands::jamendo_status,
            commands::jamendo_open_portal,
            commands::credits_open_page,
            commands::download_start,
            commands::download_list,
            commands::download_state,
            commands::download_pause,
            commands::download_resume,
            commands::download_remove,
            commands::download_clear_done,
            commands::download_folder_path,
            commands::download_open_folder,
            commands::set_visualizer_settings,
            commands::visualizer_waveform,
            commands::set_background_settings,
            commands::wallpaper,
            commands::wallpaper_open_page,
            commands::set_hero_settings,
            commands::library_features,
            commands::hero_photo,
            commands::hero_open_page,
            commands::set_dsp_settings,
            commands::lyrics_scan,
            commands::lyrics_fetch_and_embed,
            commands::library_embedded_lyrics,
            commands::library_update_embedded_lyrics,
            commands::pick_lyrics_file,
            commands::library_read_lyrics_file,
            commands::library_write_lyrics_file,
            commands::window_enter_mini,
            commands::window_exit_mini,
            commands::window_quit,
            commands::tray_available,
            commands::player_load,
            commands::player_play,
            commands::player_pause,
            commands::player_toggle,
            commands::player_stop,
            commands::player_seek,
            commands::player_set_volume,
            commands::player_snapshot,
            commands::queue_state,
            commands::queue_play_list,
            commands::queue_play_at,
            commands::queue_next,
            commands::queue_previous,
            commands::queue_set_list,
            commands::queue_enqueue,
            commands::queue_remove,
            commands::queue_move,
            commands::queue_clear,
            commands::queue_set_repeat,
            commands::queue_set_shuffle,
            commands::playlist_list,
            commands::playlist_create,
            commands::playlist_tracks,
            commands::playlist_artworks,
            commands::playlist_add,
            commands::playlist_remove_track,
            commands::playlist_move_track,
            commands::playlist_sort_tracks,
            commands::playlist_delete,
            commands::playlist_play,
            commands::playlist_import_file,
            commands::playlist_export,
            commands::queue_export,
            commands::recent_list,
            commands::recent_clear,
            commands::list_folder,
            commands::list_folder_places,
            commands::pick_folder,
            commands::pick_file,
            commands::pick_image_file,
            commands::pick_save_file,
            commands::folder_picker_available,
            commands::file_picker_available,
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
            commands::library_years,
            commands::library_tracks,
            commands::library_random_tracks,
            commands::library_album_tracks,
            commands::library_artist_albums,
            commands::library_artist_tracks,
            commands::library_genre_tracks,
            commands::library_track,
            commands::library_tracks_by_paths,
            commands::library_track_tags,
            commands::library_update_tags,
            commands::library_folder_tracks,
            commands::library_folder_indexed,
            commands::library_search,
            commands::library_artwork_path,
            commands::library_preview_artwork,
            commands::library_auto_artwork,
            commands::library_duplicates,
            commands::library_delete_duplicate_tracks,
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
                if let Some(downloads) = app.try_state::<Arc<Downloads>>() {
                    downloads.stop();
                }
                // What has arrived of a file is only of use next time with a note
                // of which part it is.
                if let Some(streams) = app.try_state::<Arc<Streams>>() {
                    streams.cache.close_all();
                }
                // Lyrics and tag edits still waiting for their file to unload are
                // nowhere but in memory, while the library already shows them.
                if let Some(engine) = app.try_state::<Engine>() {
                    let _ = engine.send(audio::engine::EngineCommand::Stop);
                }
                if let Some(pending) = app.try_state::<library::tags::PendingTagWrites>() {
                    pending.flush_all();
                }
                if let Some(pending) = app.try_state::<library::lyrics::PendingEmbeds>() {
                    pending.flush_all();
                }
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
            let mut media_tick = Instant::now();
            // The last path recorded in the recently-played history. Cleared
            // on stop so starting the same file again later counts as a new
            // play; pausing keeps it, so resuming does not re-stamp the row.
            let mut last_recorded_path: Option<String> = None;

            loop {
                std::thread::sleep(SAMPLE_INTERVAL);

                // The engine is dropped during shutdown; that is the signal to
                // stop, not an error.
                let Some(engine) = app.try_state::<Engine>() else { break };
                let snapshot = engine.sample();

                if last.as_ref() == Some(&snapshot) {
                    continue;
                }

                // The queue follows the engine across its own transitions:
                // a track that ended, one that changed under a gapless
                // boundary, one that looped. This is Rust-side, so it works
                // with every window hidden — the stand-in playlist needed
                // the main window's webview alive for exactly this.
                if let Some(prev) = &last {
                    queue_transition(&app, prev, &snapshot);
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
                    // The tag editor's deferred file writes unload on the
                    // same transition (see `library::tags::PendingTagWrites`).
                    if let Some(pending) = app.try_state::<library::tags::PendingTagWrites>() {
                        let current = snapshot.track.as_ref().map(|t| t.path.as_str());
                        let stopped = snapshot.state == audio::engine::PlayState::Stopped;
                        pending.flush_ready(current, stopped);
                    }
                }

                // Recently played: one DB row per file, stamped once when the
                // engine actually starts it (not when a row is clicked, and
                // not for a track only queued or paused). Before the emit, so
                // a view refreshing on the state event sees the new row.
                if snapshot.state == PlayState::Playing {
                    if let Some(track) = snapshot.track.as_ref() {
                        if last_recorded_path.as_deref() != Some(track.path.as_str()) {
                            commands::record_played(&app, &snapshot);
                            last_recorded_path = Some(track.path.clone());
                        }
                    }
                } else if snapshot.state == PlayState::Stopped || snapshot.track.is_none() {
                    last_recorded_path = None;
                }

                // The media overlay follows the same diff as the tray: the
                // track and the transport state, not the position — a tick
                // that only moved the position still re-syncs the scrubber,
                // just once a second rather than sixty times.
                if last.as_ref().map(os::media::now_playing)
                    != Some(os::media::now_playing(&snapshot))
                {
                    os::media::update(&app, &snapshot);
                    media_tick = Instant::now();
                } else if snapshot.state == PlayState::Playing
                    && media_tick.elapsed() >= MEDIA_TIMELINE_INTERVAL
                {
                    os::media::update_timeline(&app, &snapshot);
                    media_tick = Instant::now();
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

/// Keep the queue where the engine has gone.
///
/// Three transitions, all read off the same diff the pump already computes:
///
/// - **Ended**: playing one tick, stopped with nothing loaded the next. The
///   queue decides what follows — and the
///   engine says in the snapshot when it stopped because it was told to,
///   which is otherwise the identical pair. A stream that failed also stops, and is told apart by the reason it
///   carries: the queue stays on it, or one lost connection would walk the
///   whole list and fail every track in turn.
/// - **Changed**: the shown track is a different file than last tick. The
///   engine advanced by itself at a gapless/crossfade boundary, so the
///   queue re-points at it and arms the hint behind it — this re-arming is
///   what used to need a living webview, and is why auto-advance stopped
///   one track past the armed one when the window was hidden.
/// - **Crossed**: the engine counted a move onto the track it was told comes
///   next. Usually the path changes with it; under repeat-one, a one-track
///   repeat-all, or a song queued twice in a row it does not, and the count
///   is the only sign. The swap consumed the hint, so it is armed again.
/// - **Rewound**: same file, position jumped back. A seek can drop a hint
///   that was already being mixed in, so it is armed again; the queue does
///   not move.
fn queue_transition(app: &AppHandle, prev: &EngineSnapshot, curr: &EngineSnapshot) {
    use queue::Advance;

    let ended = track_ended(prev, curr);
    let prev_path = prev.track.as_ref().map(|t| t.path.as_str());
    let curr_path = curr.track.as_ref().map(|t| t.path.as_str());
    let changed = curr_path.is_some() && curr_path != prev_path;
    let crossed = curr_path.is_some() && curr.advances != prev.advances;
    let rewound = curr_path.is_some()
        && curr_path == prev_path
        && curr.state != audio::engine::PlayState::Stopped
        && prev.position > curr.position + 1.0;
    if !ended && !changed && !crossed && !rewound {
        return;
    }

    let Some(queue) = app.try_state::<Mutex<queue::PlayQueue>>() else { return };
    let Some(engine) = app.try_state::<Engine>() else { return };

    let mut queue = queue.lock();
    if ended {
        match queue.advance_after_end() {
            Advance::Load(path) => {
                if let Err(e) =
                    engine.send(EngineCommand::Load { path: PathBuf::from(path), play: true })
                {
                    tracing::warn!(error = %e, "queue advance load did not reach the engine");
                    return;
                }
                arm_hint(&engine, &queue);
            }
            Advance::Stop => {
                let _ = engine.send(EngineCommand::SetNext(None));
            }
        }
        return;
    }
    if let Some(path) = curr_path {
        if crossed {
            queue.follow_boundary(path);
        } else if changed {
            queue.sync_to_engine(path);
        }
    }
    // All three end here: (re-)arm whatever follows now.
    arm_hint(&engine, &queue);
}

/// Whether the engine went from playing a track to having finished it, rather
/// than having been stopped or having failed.
fn track_ended(prev: &EngineSnapshot, curr: &EngineSnapshot) -> bool {
    let failed = curr.stream.as_ref().is_some_and(|stream| stream.failure.is_some());
    prev.state == PlayState::Playing
        && curr.state == PlayState::Stopped
        && prev.track.is_some()
        && !curr.stopped_by_request
        && !failed
}

/// Tell the engine which file follows the current one, from the queue's
/// current position. The engine ignores a hint it already holds, so calling
/// this when nothing moved costs one channel send.
fn arm_hint(engine: &Engine, queue: &queue::PlayQueue) {
    if let Err(e) = engine.send(EngineCommand::SetNext(queue.hint_path().map(PathBuf::from))) {
        tracing::warn!(error = %e, "queue hint did not reach the engine");
    }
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
