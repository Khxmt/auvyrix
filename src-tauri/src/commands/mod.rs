//! Tauri IPC surface. Handlers stay thin: they translate a request into a
//! message for the owning subsystem and return, never blocking the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::audio::engine::{Engine, EngineCommand, EngineSnapshot, OutputConfig, PlayState};
use crate::audio::output::{self as output, DeviceInfo};
use crate::commons::Shown;
use crate::heroes::Heroes;
use crate::library::db::{Album, Feature, GroupKind, LibraryStats, NamedGroup, Track};
use crate::library::lyrics::{self, LyricsFetchOutcome, LyricsResult};
use crate::library::scanner::ScanProgress;
use crate::library::{self, artwork, db, FolderListing, Library};
use crate::os::credentials;
use crate::os::effects::{self, WindowEffectStatus};
use crate::os::{self, picker, tray};
use crate::queue::{PlayQueue, QueueItem, QueueSnapshot, RepeatMode};
use crate::settings::{
    self, AudioSettings, BackgroundModeId, BackgroundSettings, DspSettings, GeneralSettings,
    HeroSettings, LyricsSettings, MiniModeId, PlaybackSettings, Settings, StreamingSettings,
    UiSettings, VisualizerSettings, WindowSettings,
};
use crate::stream;
use crate::stream::archive::SaveAs;
use crate::stream::convert::Convert;
use crate::stream::download::{Added, Download, Downloads, DownloadsState};
use crate::stream::jamendo::JamendoStatus;
use crate::stream::opener::Streams;
use crate::stream::{ShelfId, SourceId, StreamAlbum, StreamItem, StreamPage};
use crate::wallpaper::Wallpapers;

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
        bit_perfect: audio.bit_perfect,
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

/// Replace the general settings, persist them, and put the tray menu in the
/// language they name. The tray is the only text Rust draws.
#[tauri::command]
pub fn set_general_settings(
    general: GeneralSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let general = general.sanitized();
    let (relabel, snapshot) = {
        let mut settings = state.lock();
        let relabel = settings.general.language != general.language;
        settings.general = general;
        (relabel, settings.clone())
    };
    if relabel {
        if let Some(engine) = app.try_state::<Engine>() {
            tray::relabel(&app, &engine.snapshot());
        }
    }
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

/// Replace the streaming settings, persist them, and apply the cache limit.
/// The rest is read where it is used: the sidebar by the webview, and the
/// preferred file when an album page is opened.
#[tauri::command(async)]
pub fn set_streaming_settings(
    streaming: StreamingSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
    streams: tauri::State<'_, Arc<Streams>>,
    downloads: tauri::State<'_, Arc<Downloads>>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<(), String> {
    let streaming = streaming.sanitized();
    streams.cache.set_limit(streaming.cache_limit_bytes());
    streams.set_prefer(streaming.prefer);
    let (moved, snapshot) = {
        let mut settings = state.lock();
        let moved = settings.streaming.download_folder != streaming.download_folder;
        settings.streaming = streaming;
        (moved, settings.clone())
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())?;
    // Otherwise the folder joins the library with the first track saved in it.
    if moved && downloads.state().unfinished > 0 {
        prepare_download_folder(&app, &library, &state)?;
    }
    Ok(())
}

// --- streaming ------------------------------------------------------------
//
// Asking a source, which waits on the network: every handler here is async.
// There is no command to play a stream. Its key goes in a queue item, and the
// queue commands play it like anything else.

/// Refuse to treat a stream as a file on disk, by name. Without this the
/// listener would be told that a file is missing.
fn refuse_stream(path: &str) -> Result<(), String> {
    if stream::is_stream_key(path) {
        return Err("This track is streamed. Its tags, cover and lyrics cannot be changed".into());
    }
    Ok(())
}

/// Search one source.
#[tauri::command(async)]
pub fn stream_search(
    source: SourceId,
    query: String,
    cursor: Option<String>,
    streams: tauri::State<'_, Arc<Streams>>,
) -> Result<StreamPage, String> {
    let mut page = streams.source(source).search(&query, cursor.as_deref())?;
    mark_saved(&mut page.items, &streams.library);
    Ok(page)
}

fn mark_saved(items: &mut [StreamItem], library: &Library) {
    for item in items {
        item.saved = stream::saved::has_album(library, &item.key);
    }
}

/// One album or concert, with the file of each track that the settings prefer.
#[tauri::command(async)]
pub fn stream_album(
    key: String,
    streams: tauri::State<'_, Arc<Streams>>,
    settings: tauri::State<'_, Mutex<Settings>>,
) -> Result<StreamAlbum, String> {
    let prefer = settings.lock().streaming.prefer;
    Ok(streams.album(&key, prefer)?)
}

/// What this machine can convert a lossless file to while saving it.
#[tauri::command(async)]
pub fn stream_conversions() -> Vec<Convert> {
    stream::convert::available().to_vec()
}

/// Bytes of streamed audio on disk.
#[tauri::command(async)]
pub fn stream_cache_size(streams: tauri::State<'_, Arc<Streams>>) -> u64 {
    streams.cache.size()
}

/// Delete the streamed audio on disk and return the bytes that are left: what is
/// playing, or still to be saved, stays.
#[tauri::command(async)]
pub fn stream_cache_clear(streams: tauri::State<'_, Arc<Streams>>) -> u64 {
    streams.cache.clear();
    streams.cache.size()
}

/// The cover of an album, as a key into the thumbnail cache, or `None` when it
/// has no picture. Apart from [`stream_album`] so that the page does not wait
/// for it. The picture passes the same size and dimension limits as one found
/// in a file, and the webview is only ever given the key.
///
/// Tracks of the album that are already queued get it too.
#[tauri::command(async)]
pub fn stream_artwork(
    key: String,
    streams: tauri::State<'_, Arc<Streams>>,
    library: tauri::State<'_, Arc<Library>>,
    queue: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<Option<String>, String> {
    let picture = streams.source_of(&key)?.cover(&key)?;
    let cover =
        picture.and_then(|bytes| artwork::cache_unlisted_thumbnail(library.cache_dir(), &bytes));
    if let (Some(cover), Some(item)) = (&cover, stream::album_key(&key)) {
        queue.lock().set_stream_cover(item.0, item.1, cover);
    }
    Ok(cover)
}

/// One row of the Discover home page. `today` is the date where the listener
/// is, `2026-12-22`.
#[tauri::command]
pub async fn stream_shelf(
    source: SourceId,
    shelf: ShelfId,
    today: String,
    streams: tauri::State<'_, Arc<Streams>>,
) -> Result<Vec<StreamItem>, String> {
    let streams = Arc::clone(&streams);
    waiting(move || {
        let mut items = streams.source(source).shelf(shelf, &today)?;
        mark_saved(&mut items, &streams.library);
        Ok(items)
    })
    .await
}

/// A small picture for a tile or a row, as a key into the thumbnail cache.
///
/// `key` is an album or an artist. When it has no picture of its own,
/// `fallback` is tried, which for a concert is its artist. `None` when there is
/// neither. The answer is kept on disk, so a picture is fetched once.
#[tauri::command]
pub async fn stream_thumbnail(
    key: String,
    fallback: Option<String>,
    streams: tauri::State<'_, Arc<Streams>>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Option<String>, String> {
    let (streams, library) = (Arc::clone(&streams), Arc::clone(&library));
    waiting(move || {
        for key in std::iter::once(key).chain(fallback) {
            if let Some(found) = thumbnail_of(&streams, library.cache_dir(), &key)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    })
    .await
}

fn thumbnail_of(streams: &Streams, dir: &Path, key: &str) -> Result<Option<String>, String> {
    match streams.covers.get(key) {
        Some(None) => return Ok(None),
        // The folder is a cache, and may have been emptied since.
        Some(Some(id)) if artwork::thumbnail_path(dir, &id).is_some() => return Ok(Some(id)),
        _ => {}
    }
    let picture = streams.source_of(key)?.picture(key)?;
    let found = picture.and_then(|bytes| artwork::cache_unlisted_thumbnail(dir, &bytes));
    match stream::album_key(key) {
        Some((SourceId::Jamendo, _)) => streams.covers.put_for_now(key, found.clone()),
        _ => streams.covers.put(key, found.clone()),
    }
    Ok(found)
}

/// Run something that waits on a server where waiting holds nothing else up.
/// A page of pictures is several of these at once, and the threads that
/// `command(async)` handlers run on are as few as the machine's cores.
async fn waiting<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

/// Open the page of an album or a track at its source in the default browser.
///
/// Takes the key and builds the address here. A command that opened whatever
/// address it was given would let a page start any program with a URL scheme.
#[tauri::command]
pub fn stream_open_page(key: String) -> Result<(), String> {
    let url = stream::page_url(&key).ok_or("not from a source this version has")?;
    crate::os::open::open_in_browser(&url)
}

/// Use another Jamendo client ID, or none. Tries it with one request first, and
/// keeps it in Windows Credential Manager. There is no command that gives it
/// back.
#[tauri::command(async)]
pub fn jamendo_set_id(
    id: Option<String>,
    streams: tauri::State<'_, Arc<Streams>>,
) -> Result<(), String> {
    streams.jamendo.set_id(id.as_deref(), |id| credentials::write(credentials::JAMENDO, id))
}

/// Whether there is a Jamendo client ID, and what is wrong with it.
#[tauri::command]
pub fn jamendo_status(streams: tauri::State<'_, Arc<Streams>>) -> JamendoStatus {
    streams.jamendo.status()
}

/// Open the site where a Jamendo client ID is made. Takes no address, for the
/// reason [`stream_open_page`] takes none.
#[tauri::command]
pub fn jamendo_open_portal() -> Result<(), String> {
    crate::os::open::open_in_browser("https://devportal.jamendo.com/")
}

/// Open the page of something on the Credits page. Takes a name and builds the
/// address, for the reason [`stream_open_page`] takes none.
#[tauri::command]
pub fn credits_open_page(credit: crate::credits::Credit) -> Result<(), String> {
    let url = crate::credits::page_url(&credit).ok_or("not something Auvyrix credits")?;
    crate::os::open::open_in_browser(&url)
}

// --- downloads --------------------------------------------------------------
//
// Progress is not polled: `downloads:state` says what moves, and the list is
// asked for again when that says it has changed.

/// The folder saved tracks go to, as chosen or as given by default.
pub(crate) fn download_folder(app: &tauri::AppHandle) -> Option<PathBuf> {
    let chosen = app.state::<Mutex<Settings>>().lock().streaming.download_folder.clone();
    if !chosen.is_empty() {
        return Some(PathBuf::from(chosen));
    }
    app.path().audio_dir().ok().map(|music| music.join("Auvyrix"))
}

fn make_download_folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let folder = download_folder(app).ok_or("Choose a folder for downloads in Settings first")?;
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("Could not use '{}': {e}", folder.display()))?;
    Ok(folder)
}

/// Make the download folder and put it in the library, if no folder there covers
/// it. Without that, a saved track would not appear anywhere.
fn prepare_download_folder(
    app: &tauri::AppHandle,
    library: &tauri::State<'_, Arc<Library>>,
    state: &tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let folder = make_download_folder(app)?;
    let configured = state.lock().library.folders.clone();
    let (added, _) = plan_additions(&configured, std::slice::from_ref(&folder));
    if !added.is_empty() {
        commit_additions(&added, app, library, state)?;
    }
    Ok(())
}

/// Save an album, or some `tracks` of it: the source's own files, in `format`
/// where a track has it, or its lossless files converted to `convert`.
/// `artwork` is the cover the page shows, for the list to show too.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)] // Five are the request, the rest is state.
pub fn download_start(
    album: String,
    tracks: Option<Vec<String>>,
    format: Option<String>,
    convert: Option<Convert>,
    artwork: Option<String>,
    app: tauri::AppHandle,
    downloads: tauri::State<'_, Arc<Downloads>>,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<Added, String> {
    make_download_folder(&app)?;
    let save_as = SaveAs { format: format.as_deref(), convert };
    let added = downloads.add(&album, save_as, tracks.as_deref(), artwork)?;
    // Second, because this may start a scan, and a scan ends by deleting covers
    // that nothing names. By now the list names this one.
    prepare_download_folder(&app, &library, &state)?;
    Ok(added)
}

#[tauri::command(async)]
pub fn download_list(downloads: tauri::State<'_, Arc<Downloads>>) -> Vec<Download> {
    downloads.list()
}

/// The same as the last `downloads:state` event, for a window that has just
/// opened.
#[tauri::command(async)]
pub fn download_state(downloads: tauri::State<'_, Arc<Downloads>>) -> DownloadsState {
    downloads.state()
}

/// Pause some downloads, or all without `ids`.
#[tauri::command(async)]
pub fn download_pause(ids: Option<Vec<i64>>, downloads: tauri::State<'_, Arc<Downloads>>) {
    downloads.pause(ids.as_deref());
}

/// Carry on with some that are paused or failed, or with all without `ids`.
#[tauri::command(async)]
pub fn download_resume(
    ids: Option<Vec<i64>>,
    app: tauri::AppHandle,
    downloads: tauri::State<'_, Arc<Downloads>>,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    prepare_download_folder(&app, &library, &state)?;
    downloads.resume(ids.as_deref());
    Ok(())
}

/// Stop some downloads and take them off the list. Finished files are kept.
#[tauri::command(async)]
pub fn download_remove(ids: Vec<i64>, downloads: tauri::State<'_, Arc<Downloads>>) {
    downloads.remove(&ids);
}

/// Take everything that is finished off the list. The files are kept.
#[tauri::command(async)]
pub fn download_clear_done(downloads: tauri::State<'_, Arc<Downloads>>) {
    downloads.clear_done();
}

/// Where saved tracks go, for the settings page to show.
#[tauri::command]
pub fn download_folder_path(app: tauri::AppHandle) -> Option<String> {
    download_folder(&app).map(|folder| folder.display().to_string())
}

/// Show the download folder in Explorer.
#[tauri::command(async)]
pub fn download_open_folder(app: tauri::AppHandle) -> Result<(), String> {
    let folder = download_folder(&app).ok_or("There is no folder for downloads")?;
    crate::os::open::open_folder(&folder)
}

/// Replace the visualiser settings and persist them. Drawing is the webview's
/// business, so there is nothing to apply here.
#[tauri::command]
pub fn set_visualizer_settings(
    visualizer: VisualizerSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.visualizer = visualizer.sanitized();
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// Replace the settings of the library pages' background and persist them.
/// Fetches nothing: the webview asks for a photo once it has one to show.
#[tauri::command]
pub fn set_background_settings(
    background: BackgroundSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.background = background.sanitized();
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// The photo to show behind the library pages, fetching another when `next`
/// asks for it or the old one has had its time.
///
/// Refused unless the wallpaper is what the listener chose. That is checked
/// here and not only in the webview, because it is the promise that the other
/// backgrounds contact nobody.
#[tauri::command(async)]
pub fn wallpaper(
    next: bool,
    state: tauri::State<'_, Mutex<Settings>>,
    wallpapers: tauri::State<'_, Wallpapers>,
) -> Result<Shown, String> {
    let (mode, change) = {
        let settings = state.lock();
        (settings.background.mode, settings.background.change)
    };
    if mode != BackgroundModeId::Wallpaper {
        return Err("The wallpaper is switched off".into());
    }
    wallpapers.get(change, next).map_err(|refusal| refusal.reason)
}

/// Open the page of the photo in use, with its full credit and licence. Takes
/// no address, for the reason [`stream_open_page`] takes none.
#[tauri::command(async)]
pub fn wallpaper_open_page(wallpapers: tauri::State<'_, Wallpapers>) -> Result<(), String> {
    let page = wallpapers.page().ok_or("There is no wallpaper")?;
    crate::os::open::open_in_browser(&page)
}

/// Replace the settings of the banner over the Artists and Genres lists.
#[tauri::command]
pub fn set_hero_settings(
    heroes: HeroSettings,
    app: tauri::AppHandle,
    state: tauri::State<'_, Mutex<Settings>>,
) -> Result<(), String> {
    let snapshot = {
        let mut settings = state.lock();
        settings.heroes = heroes;
        settings.clone()
    };

    settings::save(&app, &snapshot).map_err(|e| e.to_string())
}

/// A few artists or genres at random to feature, with their covers.
#[tauri::command(async)]
pub fn library_features(
    kind: GroupKind,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Feature>, String> {
    library.query(|conn| db::features(conn, kind)).map_err(|e| e.to_string())
}

/// The photo for a featured artist or genre, or null when there is none.
///
/// Refused unless the listener allows it, and for a name the library does not
/// hold: what leaves here is a name out of the tags and nothing else.
#[tauri::command(async)]
pub fn hero_photo(
    kind: GroupKind,
    name: String,
    state: tauri::State<'_, Mutex<Settings>>,
    library: tauri::State<'_, Arc<Library>>,
    heroes: tauri::State<'_, Heroes>,
) -> Result<Option<Shown>, String> {
    let allowed = state.lock().heroes.may_ask();
    let known =
        library.query(|conn| db::has_group(conn, kind, &name)).map_err(|e| e.to_string())?;
    may_send(allowed, known)?;
    heroes.photo(kind, &name).map_err(|refusal| refusal.reason)
}

/// Whether a featured name may leave this machine.
fn may_send(allowed: bool, known: bool) -> Result<(), String> {
    match (allowed, known) {
        (false, _) => Err("Photos from the internet are switched off".into()),
        (true, false) => Err("That is not in the library".into()),
        (true, true) => Ok(()),
    }
}

/// Open the page of a banner's photo, with its full credit and licence. Takes
/// no address, for the reason [`stream_open_page`] takes none.
#[tauri::command(async)]
pub fn hero_open_page(
    kind: GroupKind,
    name: String,
    heroes: tauri::State<'_, Heroes>,
) -> Result<(), String> {
    let page = heroes.page(kind, &name).ok_or("There is no photo")?;
    crate::os::open::open_in_browser(&page)
}

/// The waveform being heard: 1024 bytes of the left channel, then 1024 of the
/// right, silence at 128. Empty while nothing is playing.
///
/// Raw bytes rather than JSON, and pulled by whichever window is drawing
/// rather than pushed to both: it is called once a frame, and only for as long
/// as there is a frame to draw. `async` to keep that off the main thread.
#[tauri::command(async)]
pub fn visualizer_waveform(engine: tauri::State<'_, Engine>) -> tauri::ipc::Response {
    tauri::ipc::Response::new(engine.waveform().map(|w| w.to_vec()).unwrap_or_default())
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
    if stream::is_stream_key(&path) {
        // Matching reads the file's tags, and there is no file. Asking with
        // what the key looks like would send LRCLIB nonsense.
        return LyricsFetchOutcome {
            status: "not_found".to_string(),
            result: None,
            saved: None,
            retry_after_secs: None,
        };
    }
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

/// Show the shell's lyrics picker (for importing karaoke/LRC/SRT/text lyrics
/// into the editor), starting at `start` when it names a real directory.
/// Synchronous and owned like [`pick_image_file`]; picking grants nothing —
/// `library_read_lyrics_file` re-validates the extension and bounds the read.
#[tauri::command]
pub fn pick_lyrics_file(
    start: Option<String>,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        None
    };
    picker::pick_lyrics_file(start.as_deref(), owner)
}

/// Extensions the lyrics editor imports: LRC (plain and word-timed karaoke),
/// KRC, SRT subtitles, and plain text. Anything else is refused before a
/// read, so an import can never become an arbitrary-file read.
const LYRICS_IMPORT_EXTENSIONS: [&str; 4] = ["lrc", "krc", "srt", "txt"];

/// Read an imported lyrics file, bounded to [`lyrics::MAX_LYRICS_BYTES`] and
/// decoded the way sidecars are (lossy UTF-8, BOM dropped). The bound caps
/// the read itself (`take`), as with `read_sidecar`, so a huge file costs
/// one bounded read rather than a bounded substring of a huge one.
fn read_lyrics_file(path: &Path) -> Result<String, String> {
    let extension =
        path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !LYRICS_IMPORT_EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!(
            "'.{extension}' lyrics cannot be imported — use .lrc, .krc, .srt or .txt"
        ));
    }
    if !path.is_file() {
        return Err(format!("'{}' is not a file", path.display()));
    }
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(lyrics::MAX_LYRICS_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("reading {}: {e}", path.display()))?;
    Ok(lyrics::decode(&bytes))
}

/// Write exported lyrics to the path the save dialog chose. The path is the
/// user's own choice, made in that dialog; what is enforced here is the same
/// size bound the readers apply, so an export can always be re-imported.
fn write_lyrics_file(path: &Path, text: &str) -> Result<(), String> {
    if text.len() as u64 > lyrics::MAX_LYRICS_BYTES {
        return Err("those lyrics are too large to export".into());
    }
    std::fs::write(path, text).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Read a lyrics file for import into the editor. `async`: file I/O.
#[tauri::command(async)]
pub fn library_read_lyrics_file(path: String) -> Result<String, String> {
    read_lyrics_file(Path::new(&path))
}

/// Write the editor’s lyrics out to a user-chosen file (export). `async`:
/// file I/O.
#[tauri::command(async)]
pub fn library_write_lyrics_file(path: String, text: String) -> Result<(), String> {
    write_lyrics_file(Path::new(&path), &text)
}

/// One file’s lyrics as the tag editor’s Lyrics tab reads them: the raw text
/// (embedded tag first, then a `.lrc` sidecar), unparsed, so the editor can
/// round-trip metadata tags and untimed lines the playback parser drops.
/// `source` is `"embedded"`, `"sidecar"`, or `None` when neither exists —
/// an outcome, not an error.
#[derive(Debug, Clone, Serialize)]
pub struct EmbeddedLyricsInfo {
    pub source: Option<String>,
    pub text: Option<String>,
}

/// What a lyrics save did. `deferred` is true when the file is loaded for
/// playback and the write waits in [`lyrics::PendingEmbeds`] for it to
/// unload — the same deferral a fetched-lyrics save makes, for the same
/// reason (rewriting a tag header under the decoder shifts the audio).
#[derive(Debug, Clone, Serialize)]
pub struct EmbeddedLyricsOutcome {
    pub deferred: bool,
}

fn embedded_or_sidecar(path: &Path) -> EmbeddedLyricsInfo {
    if let Some(text) = crate::library::tags::embedded_lyrics(path) {
        return EmbeddedLyricsInfo { source: Some("embedded".to_string()), text: Some(text) };
    }
    match lyrics::read_sidecar(path) {
        Some(text) => EmbeddedLyricsInfo { source: Some("sidecar".to_string()), text: Some(text) },
        None => EmbeddedLyricsInfo { source: None, text: None },
    }
}

/// Read one file’s raw embedded (or sidecar) lyrics for the editor. `async`
/// like `lyrics_scan`: file I/O, off the main thread.
#[tauri::command(async)]
pub fn library_embedded_lyrics(path: String) -> Result<EmbeddedLyricsInfo, String> {
    refuse_stream(&path)?;
    let path = Path::new(&path);
    if !path.is_file() {
        return Err(format!("'{}' is not a file", path.display()));
    }
    Ok(embedded_or_sidecar(path))
}

/// Write the editor’s lyrics text into the file’s embedded lyrics tag.
///
/// Saving is always *into the file*: a sidecar the editor started from is
/// copied in, not edited in place, so what the viewer shows afterwards is
/// the file’s own. A loaded file defers through the same queue the
/// fetched-lyrics path uses. Oversized text is rejected rather than written,
/// at the same bound the readers apply, so a save can never produce a file
/// this app would then refuse to read back.
#[tauri::command(async)]
pub fn library_update_embedded_lyrics(
    path: String,
    text: String,
    engine: tauri::State<'_, Engine>,
    pending: tauri::State<'_, lyrics::PendingEmbeds>,
) -> Result<EmbeddedLyricsOutcome, String> {
    refuse_stream(&path)?;
    let file_path = PathBuf::from(&path);
    if !file_path.is_file() {
        return Err(format!("'{}' is not a file", file_path.display()));
    }
    if text.len() as u64 > lyrics::MAX_LYRICS_BYTES {
        return Err("those lyrics are too large to embed".into());
    }
    let loaded =
        engine.snapshot().track.is_some_and(|track| track.path.eq_ignore_ascii_case(&path));
    if loaded {
        pending.queue(file_path, text);
        Ok(EmbeddedLyricsOutcome { deferred: true })
    } else {
        crate::library::tags::write_embedded_lyrics(&file_path, &text)
            .map_err(|e| e.to_string())?;
        Ok(EmbeddedLyricsOutcome { deferred: false })
    }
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

/// Step the queue one track either way and play what it lands on.
///
/// Shared by the `queue_next`/`queue_previous` commands and by the tray menu
/// (which has no webview to ask), so the restart rule — Previous a few
/// seconds in means "start this again", ahead of any step back — is stated
/// once. The queue lives in Rust since phase 6, so none of this needs a
/// window alive.
pub(crate) fn queue_step(app: &tauri::AppHandle, delta: i32) {
    let Some(engine) = app.try_state::<Engine>() else { return };
    let Some(queue) = app.try_state::<Mutex<PlayQueue>>() else { return };

    if delta < 0 && engine.snapshot().position > 3.0 {
        let _ = engine.send(EngineCommand::Seek(0.0));
        return;
    }

    let mut queue = queue.lock();
    let stepped = if delta < 0 { queue.previous() } else { queue.next_track() };
    let Some(item) = stepped else { return };
    if let Err(e) = engine.send(EngineCommand::Load { path: PathBuf::from(item.path), play: true })
    {
        tracing::warn!(error = %e, "queue step load did not reach the engine");
        return;
    }
    arm_hint(&engine, &queue);
}

/// Tell the engine which file follows the queue's current track.
fn arm_hint(engine: &Engine, queue: &PlayQueue) {
    let _ = engine.send(EngineCommand::SetNext(queue.hint_path().map(PathBuf::from)));
}

/// Load `item` on the engine and arm the hint behind it.
fn load_and_arm(engine: &Engine, queue: &PlayQueue, item: &QueueItem) -> Result<(), String> {
    engine.send(EngineCommand::Load { path: PathBuf::from(&item.path), play: true })?;
    arm_hint(engine, queue);
    Ok(())
}

/// Start `item`, or carry on with it when the engine already holds that
/// exact file.
///
/// What every "the user picked this row" path goes through. Choosing the
/// track that is already playing means *play this*, not *play this from the
/// beginning*: re-loading it would throw away the listener's position in a
/// song they are in the middle of, which is the one thing a click on the row
/// they are already hearing must not do. Paused, it resumes where it stopped.
/// Stopped, or a different file, is an ordinary load.
///
/// `previous` deliberately does **not** come through here — "restart the
/// track when more than three seconds in" is that button's whole job, and it
/// seeks to zero itself (see [`queue_step`]).
///
/// The queue is still replaced around it, so the list the user clicked in is
/// what plays next either way; only the decoder is left alone.
fn play_or_resume(engine: &Engine, queue: &PlayQueue, item: &QueueItem) -> Result<(), String> {
    let snapshot = engine.snapshot();
    let holding = snapshot.track.as_ref().is_some_and(|track| same_file(&track.path, &item.path));
    if holding && snapshot.state != PlayState::Stopped {
        if snapshot.state == PlayState::Paused {
            engine.send(EngineCommand::Play)?;
        }
        // The queue around it may be new, so the gapless hint is re-armed
        // even when the decoder is untouched.
        arm_hint(engine, queue);
        return Ok(());
    }
    load_and_arm(engine, queue, item)
}

/// Whether two paths name the same file.
///
/// Windows filesystems are case-insensitive, and the two strings reach here
/// from different places — one from a SQLite row written by the scanner, the
/// other from the engine's own snapshot — so a difference in case must not
/// read as a different song and restart it. Compared as paths as well, which
/// settles separator spelling.
fn same_file(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || Path::new(a) == Path::new(b)
}

/// Persist the queue's repeat/shuffle modes into the settings file.
///
/// The modes are preferences, so they outlive the session list. Cloned out
/// from under both locks before any file I/O, like every settings writer.
fn persist_modes(
    app: &tauri::AppHandle,
    settings: &Mutex<Settings>,
    queue: &PlayQueue,
) -> Result<(), String> {
    let snapshot = {
        let mut stored = settings.lock();
        stored.playback = PlaybackSettings { repeat: queue.repeat(), shuffle: queue.shuffle() };
        stored.clone()
    };
    settings::save(app, &snapshot).map_err(|e| e.to_string())
}

fn as_playlist_track(item: &QueueItem) -> db::PlaylistTrack {
    db::PlaylistTrack {
        path: item.path.clone(),
        title: item.title.clone(),
        subtitle: item.subtitle.clone(),
        artwork_id: item.artwork_id.clone(),
        duration: item.duration,
    }
}

fn as_queue_item(track: &db::PlaylistTrack) -> QueueItem {
    QueueItem {
        path: track.path.clone(),
        title: track.title.clone(),
        subtitle: track.subtitle.clone(),
        artwork_id: track.artwork_id.clone(),
        duration: track.duration,
    }
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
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

/// Play `paths` as a fresh queue, starting with the first.
///
/// The route Windows uses for file associations and "Open with": the queue is
/// replaced the same way clicking a track in a list replaces it, and the
/// item carries the file name until the engine's tag read supplies the real
/// metadata to the UI. The queue's repeat mode is kept; shuffle, if on,
/// permutes the list in [`crate::queue::PlayQueue::play_list`] the same way it
/// does for any list.
pub(crate) fn play_paths(app: &tauri::AppHandle, paths: &[PathBuf]) -> Result<(), String> {
    let Some(engine) = app.try_state::<Engine>() else {
        return Err("the engine is not running".into());
    };
    let Some(queue_state) = app.try_state::<Mutex<PlayQueue>>() else {
        return Err("the queue is not ready".into());
    };
    let items: Vec<QueueItem> = paths
        .iter()
        .map(|path| QueueItem {
            path: path.to_string_lossy().into_owned(),
            title: path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            subtitle: String::new(),
            artwork_id: None,
            // Unknown until the engine opens it; zero is the queue's own
            // "not known without decoding" value.
            duration: 0.0,
        })
        .collect();
    let source = if items.len() == 1 { "Opened file" } else { "Opened files" }.to_string();
    let mut queue = queue_state.lock();
    if let Some(item) = queue.play_list(source, items, 0, false) {
        load_and_arm(engine.inner(), &queue, &item)?;
    }
    Ok(())
}

/// Seek to an absolute position in seconds.
#[tauri::command]
pub fn player_seek(seconds: f64, engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::Seek(seconds))
}

/// Set the level, 0.0 to 1.0. Values outside the range are clamped. In
/// bit-perfect mode this turns the output device's own volume, if it has one.
#[tauri::command]
pub fn player_set_volume(volume: f32, engine: tauri::State<'_, Engine>) -> Result<(), String> {
    engine.send(EngineCommand::SetVolume(volume))
}

/// The queue as it stands, for the first render and whenever a surface
/// needs to catch up with a change another surface made.
#[tauri::command]
pub fn queue_state(state: tauri::State<'_, Mutex<PlayQueue>>) -> QueueSnapshot {
    state.lock().snapshot()
}

/// Replace the queue with `items` and start it at `index` — what playing a
/// track from a list does. Returns the queue after the change, loaded and
/// with its gapless hint armed, so the caller renders from the answer
/// rather than predicting it.
///
/// Starting on the file the engine is already holding continues it rather
/// than restarting it — see [`play_or_resume`].
///
/// A library shuffle turns shuffle on, which is saved like any other way of
/// turning it on. Failing to save it is logged, not returned: the list is
/// already playing.
#[tauri::command]
pub fn queue_play_list(
    source: String,
    items: Vec<QueueItem>,
    index: usize,
    already_shuffled: Option<bool>,
    app: tauri::AppHandle,
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let mut queue = state.lock();
    let was_shuffled = queue.shuffle();
    let loaded = queue.play_list(source, items, index, already_shuffled.unwrap_or(false));
    if let Some(item) = &loaded {
        play_or_resume(&engine, &queue, item)?;
    }
    if queue.shuffle() != was_shuffled {
        if let Err(e) = persist_modes(&app, &app.state::<Mutex<Settings>>(), &queue) {
            tracing::warn!(error = %e, "could not save the shuffle mode");
        }
    }
    Ok(queue.snapshot())
}

/// Play the track at a queue position. Picking the row that is already
/// playing continues it — see [`play_or_resume`].
#[tauri::command]
pub fn queue_play_at(
    index: i32,
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let mut queue = state.lock();
    if let Some(item) = queue.play_at(index) {
        play_or_resume(&engine, &queue, &item)?;
    }
    Ok(queue.snapshot())
}

/// The next track in the queue. No-op at the end of a non-looping queue.
#[tauri::command]
pub fn queue_next(app: tauri::AppHandle) -> Result<QueueSnapshot, String> {
    queue_step(&app, 1);
    let state = app.state::<Mutex<PlayQueue>>();
    let snapshot = state.lock().snapshot();
    Ok(snapshot)
}

/// The previous track — or the current one restarted, a few seconds in.
#[tauri::command]
pub fn queue_previous(app: tauri::AppHandle) -> Result<QueueSnapshot, String> {
    queue_step(&app, -1);
    let state = app.state::<Mutex<PlayQueue>>();
    let snapshot = state.lock().snapshot();
    Ok(snapshot)
}

/// Replace the queue without disturbing playback, re-pointing it at
/// whatever the engine is playing.
#[tauri::command]
pub fn queue_set_list(
    source: String,
    items: Vec<QueueItem>,
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let playing = engine.snapshot().track.map(|t| t.path);
    let mut queue = state.lock();
    queue.set_items(source, items, playing.as_deref());
    arm_hint(&engine, &queue);
    Ok(queue.snapshot())
}

/// Append tracks to the queue.
#[tauri::command]
pub fn queue_enqueue(
    items: Vec<QueueItem>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> QueueSnapshot {
    let mut queue = state.lock();
    queue.enqueue(items);
    queue.snapshot()
}

/// Remove a track from the queue by play position.
#[tauri::command]
pub fn queue_remove(
    index: i32,
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> QueueSnapshot {
    let mut queue = state.lock();
    queue.remove_at(index);
    arm_hint(&engine, &queue);
    queue.snapshot()
}

/// Move a track to a new play position.
#[tauri::command]
pub fn queue_move(
    from: i32,
    to: i32,
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> QueueSnapshot {
    let mut queue = state.lock();
    queue.move_to(from, to);
    arm_hint(&engine, &queue);
    queue.snapshot()
}

/// Empty the queue. Playback continues, untracked; the hint is cleared.
#[tauri::command]
pub fn queue_clear(
    engine: tauri::State<'_, Engine>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> QueueSnapshot {
    let mut queue = state.lock();
    queue.clear();
    let _ = engine.send(EngineCommand::SetNext(None));
    queue.snapshot()
}

/// Set the repeat mode, persist it, and re-arm the hint it changes.
#[tauri::command]
pub fn queue_set_repeat(
    repeat: RepeatMode,
    app: tauri::AppHandle,
    engine: tauri::State<'_, Engine>,
    settings: tauri::State<'_, Mutex<Settings>>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let snapshot = {
        let mut queue = state.lock();
        queue.set_repeat(repeat);
        arm_hint(&engine, &queue);
        let snapshot = queue.snapshot();
        persist_modes(&app, &settings, &queue)?;
        snapshot
    };
    Ok(snapshot)
}

/// Turn shuffle on or off over the queue that is playing. Persisted like
/// repeat: a mode is a preference, not list state.
#[tauri::command]
pub fn queue_set_shuffle(
    shuffle: bool,
    app: tauri::AppHandle,
    engine: tauri::State<'_, Engine>,
    settings: tauri::State<'_, Mutex<Settings>>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let playing = engine.snapshot().track.map(|t| t.path);
    let mut queue = state.lock();
    queue.set_shuffle(shuffle, playing.as_deref());
    arm_hint(&engine, &queue);
    let snapshot = queue.snapshot();
    persist_modes(&app, &settings, &queue)?;
    Ok(snapshot)
}

// --- playlists --------------------------------------------------------------
//
// Saved playlists (schema v6). Handlers stay thin: the SQL lives in
// `library::db`, the file formats in `crate::queue`, and these only
// translate between the two and the queue.

#[tauri::command]
pub fn playlist_list(
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::PlaylistSummary>, String> {
    library.query(db::list_playlists).map_err(|e| e.to_string())
}

/// Save `items` as a new playlist. Returns the new playlist's id.
#[tauri::command]
pub fn playlist_create(
    name: String,
    items: Vec<QueueItem>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<i64, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a playlist needs a name".into());
    }
    let tracks: Vec<db::PlaylistTrack> = items.iter().map(as_playlist_track).collect();
    let now = now_seconds();
    library.write(|conn| db::create_playlist(conn, name, &tracks, now)).map_err(|e| e.to_string())
}

/// A playlist's tracks in their saved order.
#[tauri::command]
pub fn playlist_tracks(
    id: i64,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::PlaylistTrack>, String> {
    library.query(|conn| db::playlist_tracks(conn, id)).map_err(|e| e.to_string())
}

/// Up to `limit` artwork keys for a saved playlist, drawn at random from the
/// covers its songs carry. Defaults to 9 (a 3x3 grid mosaic) and is capped so
/// a large playlist never serialises more than the thumbnails need.
#[tauri::command]
pub fn playlist_artworks(
    id: i64,
    limit: Option<usize>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<String>, String> {
    const MAX_ARTWORKS: usize = 64;
    let limit = limit.unwrap_or(9).clamp(1, MAX_ARTWORKS);
    library.query(|conn| db::playlist_artworks(conn, id, limit)).map_err(|e| e.to_string())
}

/// Append tracks to a saved playlist.
#[tauri::command]
pub fn playlist_add(
    id: i64,
    items: Vec<QueueItem>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<(), String> {
    let tracks: Vec<db::PlaylistTrack> = items.iter().map(as_playlist_track).collect();
    let now = now_seconds();
    library.write(|conn| db::add_to_playlist(conn, id, &tracks, now)).map_err(|e| e.to_string())
}

/// Delete one entry from a playlist, renumbering the rest. Returns the new
/// saved order so the editor renders what Rust stored.
#[tauri::command]
pub fn playlist_remove_track(
    id: i64,
    position: i64,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::PlaylistTrack>, String> {
    let now = now_seconds();
    library
        .write(|conn| db::remove_playlist_track(conn, id, position, now))
        .map_err(|e| e.to_string())
}

/// Move one entry to a new position in a playlist's saved order.
#[tauri::command]
pub fn playlist_move_track(
    id: i64,
    from: i64,
    to: i64,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::PlaylistTrack>, String> {
    let now = now_seconds();
    library
        .write(|conn| db::move_playlist_track(conn, id, from, to, now))
        .map_err(|e| e.to_string())
}

/// Sort a playlist's songs by title, artist or length and persist that order.
#[tauri::command]
pub fn playlist_sort_tracks(
    id: i64,
    sort: String,
    desc: Option<bool>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::PlaylistTrack>, String> {
    let sort =
        db::PlaylistSort::parse(&sort).ok_or_else(|| format!("unknown playlist sort: {sort}"))?;
    let now = now_seconds();
    library
        .write(|conn| db::sort_playlist_tracks(conn, id, sort, desc.unwrap_or(false), now))
        .map_err(|e| e.to_string())
}

/// Delete a saved playlist and its tracks.
#[tauri::command]
pub fn playlist_delete(id: i64, library: tauri::State<'_, Arc<Library>>) -> Result<(), String> {
    library.query(|conn| db::delete_playlist(conn, id)).map_err(|e| e.to_string())
}

/// Play a saved playlist as the queue, starting at `index` (0 by default).
#[tauri::command]
pub fn playlist_play(
    id: i64,
    index: Option<usize>,
    engine: tauri::State<'_, Engine>,
    library: tauri::State<'_, Arc<Library>>,
    state: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<QueueSnapshot, String> {
    let (name, tracks) = library
        .query(|conn| {
            let name = db::playlist_name(conn, id)?;
            let tracks = db::playlist_tracks(conn, id)?;
            Ok((name, tracks))
        })
        .map_err(|e| e.to_string())?;
    let Some(name) = name else {
        return Err("that playlist no longer exists".into());
    };
    if tracks.is_empty() {
        return Err("that playlist is empty".into());
    }
    let items: Vec<QueueItem> = tracks.iter().map(as_queue_item).collect();
    let mut queue = state.lock();
    let loaded = queue.play_list(name, items, index.unwrap_or(0), false);
    if let Some(item) = &loaded {
        play_or_resume(&engine, &queue, item)?;
    }
    Ok(queue.snapshot())
}

/// Import an m3u/pls file as a new saved playlist, named after the file.
/// Returns the new playlist's summary.
#[tauri::command]
pub fn playlist_import_file(
    path: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<db::PlaylistSummary, String> {
    let file = Path::new(&path);
    let items = crate::queue::read_playlist_file(file)?;
    let name = file
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported playlist")
        .to_string();
    let tracks: Vec<db::PlaylistTrack> = items.iter().map(as_playlist_track).collect();
    let now = now_seconds();
    let id = library
        .write(|conn| db::create_playlist(conn, &name, &tracks, now))
        .map_err(|e| e.to_string())?;
    let summaries = library.query(db::list_playlists).map_err(|e| e.to_string())?;
    summaries
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| "the imported playlist could not be read back".into())
}

/// Write a saved playlist out as an m3u/pls file (by the path's extension).
#[tauri::command]
pub fn playlist_export(
    id: i64,
    path: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<(), String> {
    let tracks = library.query(|conn| db::playlist_tracks(conn, id)).map_err(|e| e.to_string())?;
    let items: Vec<QueueItem> = tracks.iter().map(as_queue_item).collect();
    crate::queue::write_playlist_file(Path::new(&path), &items)
}

/// Write the current queue out as an m3u/pls file.
#[tauri::command]
pub fn queue_export(path: String, state: tauri::State<'_, Mutex<PlayQueue>>) -> Result<(), String> {
    let snapshot = state.lock().snapshot();
    crate::queue::write_playlist_file(Path::new(&path), &snapshot.items)
}

// --- recently played --------------------------------------------------------
//
// History of what the engine has played (schema v7). The state pump records a
// row when a track actually starts — never the webview — so playback with no
// window up (tray, mini player) is remembered too, and the tab renders facts
// rather than what the UI happened to click.

/// How far back the Recently played tab looks. Older rows stay stored; this is
/// the window, not a pruning rule.
const RECENT_WINDOW_SECS: i64 = 7 * 24 * 60 * 60;

/// Upper bound on one history read. A week of normal listening is well under
/// this; a machine left looping on repeat stays bounded.
const RECENT_LIMIT: i64 = 500;

#[tauri::command]
pub fn recent_list(
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::RecentTrack>, String> {
    let since = now_seconds() - RECENT_WINDOW_SECS;
    library
        .query(|conn| db::list_recent_tracks(conn, since, RECENT_LIMIT))
        .map_err(|e| e.to_string())
}

/// Forget the whole played history. The only thing that removes rows.
#[tauri::command]
pub fn recent_clear(library: tauri::State<'_, Arc<Library>>) -> Result<(), String> {
    library.query(db::clear_recent_tracks).map_err(|e| e.to_string())
}

/// Remember that the engine started playing the snapshot's track. Called by
/// the state pump once per track start; a failure is logged and never reaches
/// playback. Artwork comes from the library row for the path when there is
/// one, because the engine snapshot carries no cover key.
pub(crate) fn record_played(app: &tauri::AppHandle, snapshot: &EngineSnapshot) {
    let Some(track) = snapshot.track.as_ref() else { return };
    let Some(library) = app.try_state::<Arc<Library>>() else { return };
    let now = now_seconds();
    let duration = if snapshot.duration > 0.0 { snapshot.duration } else { track.duration };
    // A stream has no library row; its cover is on the queue item it was
    // played from.
    let queued = app.try_state::<Mutex<PlayQueue>>().filter(|_| stream::is_stream_key(&track.path));
    let queued = queued.and_then(|queue| queue.lock().artwork_of(&track.path));
    let result = library.write(|conn| {
        let artwork_id =
            db::track_by_path(conn, &track.path)?.and_then(|t| t.artwork_id).or(queued);
        db::record_recent(
            conn,
            &db::RecentTrack {
                path: track.path.clone(),
                title: track.title.clone(),
                subtitle: track.artist.clone(),
                artwork_id,
                duration,
                played_at: now,
            },
        )
    });
    if let Err(e) = result {
        tracing::warn!(error = %e, "could not record the played track");
    }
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

/// Show the shell's file picker (playlist formats) and return what was
/// chosen. Synchronous on purpose, like [`pick_folder`] and for the same
/// reason: a COM modal dialog belongs on the thread that owns the window.
#[tauri::command]
pub fn pick_file(
    start: Option<String>,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        None
    };
    picker::pick_file(start.as_deref(), owner)
}

/// Show the shell's save dialog with `name` pre-filled. Synchronous, like
/// [`pick_file`].
#[tauri::command]
pub fn pick_save_file(
    name: String,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        None
    };
    picker::pick_save_file(&name, owner)
}

/// Whether this build has a file picker — the same shell dialogs as the
/// folder picker, so the same answer.
#[tauri::command]
pub fn file_picker_available() -> bool {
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

/// The release years the library holds, newest first, and `null` last if some
/// track has none. What the Songs screen's year filter offers.
#[tauri::command]
pub fn library_years(library: tauri::State<'_, Arc<Library>>) -> Result<Vec<Option<i64>>, String> {
    library.query(db::years).map_err(|e| e.to_string())
}

/// Every track in the library, one page at a time.
///
/// The Songs screen. This one really does page — it is not an aggregate, so an
/// offset resumes — and `sort` picks between `ORDER BY` clauses written in
/// [`db::TrackSort`]; nothing from here reaches the SQL. An unknown sort is an
/// error rather than a silent fall back to the default, which would show a
/// list that looks almost right.
///
/// `genre`, `quality`, `year` and `added` narrow the list the same way:
/// `quality` and `added` choose between predicates written in
/// [`db::TrackQuality`] and [`db::TrackAdded`], and the genre and the year are
/// bound as parameters. An unknown name is refused for the same reason an
/// unknown sort is — a filter that silently did nothing would be a screen
/// claiming to be filtered.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // The arguments are the wire format.
pub fn library_tracks(
    sort: String,
    desc: Option<bool>,
    genre: Option<String>,
    quality: Option<String>,
    year: Option<String>,
    added: Option<String>,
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
    let year = match year.as_deref() {
        None => db::TrackYear::Any,
        Some(name) => {
            db::TrackYear::parse(name).ok_or_else(|| format!("unknown track year: {name}"))?
        }
    };
    let added = match added.as_deref() {
        None => db::TrackAdded::Any,
        Some(name) => {
            db::TrackAdded::parse(name).ok_or_else(|| format!("unknown track age: {name}"))?
        }
    };
    let filter = db::TrackFilter { genre, quality, year, added };
    let (limit, offset) = page(limit, offset);
    library
        .query(|conn| db::tracks(conn, sort, desc.unwrap_or(false), &filter, limit, offset))
        .map_err(|e| e.to_string())
}

/// A random run of tracks from the whole library — what "shuffle library"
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

/// The library's rows for a set of paths, for the callers that need facts a
/// queue row does not carry.
///
/// The player's queue pane: the queue holds a title, an artist and a duration
/// per row, copied when the list was played, and the pane also shows the album
/// and the year, which only the library has. Paths the scanner has never seen
/// are missing from the answer rather than null in it, and the caller matches
/// what came back to its own list by path.
#[tauri::command]
pub fn library_tracks_by_paths(
    paths: Vec<String>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<Track>, String> {
    library.query(|conn| db::tracks_by_paths(conn, &paths)).map_err(|e| e.to_string())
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

/// Show the shell's image picker (for the tag editor's cover art), starting
/// at `start` when it names a real directory. Synchronous and owned like
/// [`pick_file`], for the same COM thread-affinity reasons. Picking grants
/// nothing: `library_update_tags` re-validates the chosen file (size and
/// decodability) before embedding it.
#[tauri::command]
pub fn pick_image_file(
    start: Option<String>,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &window;
        None
    };
    picker::pick_image_file(start.as_deref(), owner)
}

/// One file’s editable tags, as the main player’s ⋯ editor reads and writes
/// them. `directory` is the file’s parent folder, shown read-only: moving a
/// file is a filesystem operation on a path the queue, the database and the
/// decoder all key on, not a tag edit, so the editor never offers it. `deferred`
/// is true only in a save result whose file write is queued until the playing
/// file unloads (see [`library::tags::PendingTagWrites`]). `has_art` says a
/// picture is embedded in the file; with an `artwork_id` and no `has_art`, the
/// cover is a picture beside it, which the editor cannot remove.
#[derive(Debug, Clone, Serialize)]
pub struct TrackTagInfo {
    pub path: String,
    pub directory: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub composer: String,
    pub comment: String,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub artwork_id: Option<String>,
    pub has_art: bool,
    pub deferred: bool,
}

/// The tag editors’ save payload: the fields that were changed, and no others.
/// An absent field is left as the file has it; an empty string or a null number
/// clears it. `art_action` is `"keep"`, `"remove"` or `"replace"` — for the
/// last, `art_path` names a picked image file, or `art_key` a cover the online
/// search found.
#[derive(Debug, Clone, Deserialize)]
pub struct TrackTagEdits {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub composer: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default, deserialize_with = "null_is_a_value")]
    pub year: Option<Option<i64>>,
    #[serde(default, deserialize_with = "null_is_a_value")]
    pub track_no: Option<Option<i64>>,
    #[serde(default, deserialize_with = "null_is_a_value")]
    pub disc_no: Option<Option<i64>>,
    pub art_action: String,
    #[serde(default)]
    pub art_path: Option<String>,
    #[serde(default)]
    pub art_key: Option<String>,
}

/// Tell a number that is null, which clears the tag, from one that is absent.
/// Serde reads both as `None` otherwise.
fn null_is_a_value<'de, D>(deserializer: D) -> Result<Option<Option<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<i64>::deserialize(deserializer).map(Some)
}

fn tag_info(
    path: &Path,
    tags: &library::tags::TrackTags,
    artwork_id: Option<String>,
    deferred: bool,
) -> TrackTagInfo {
    TrackTagInfo {
        path: path.display().to_string(),
        directory: path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        title: tags.title.clone().unwrap_or_else(|| library::tags::title_from_path(path)),
        artist: tags.artist.clone().unwrap_or_default(),
        album: tags.album.clone().unwrap_or_default(),
        album_artist: tags.album_artist.clone().unwrap_or_default(),
        genre: tags.genre.clone().unwrap_or_default(),
        composer: tags.composer.clone().unwrap_or_default(),
        comment: tags.comment.clone().unwrap_or_default(),
        year: tags.year,
        track_no: tags.track_no,
        disc_no: tags.disc_no,
        has_art: tags.art.is_some(),
        artwork_id,
        deferred,
    }
}

/// The cover key of a file: its library row's, or for a file with no row the key
/// of the picture a scan would find.
fn cover_key(library: &Library, path: &Path, art: Option<&[u8]>) -> Result<Option<String>, String> {
    let row = library
        .query(|conn| db::track_by_path(conn, &path.to_string_lossy()))
        .map_err(|e| e.to_string())?;
    if let Some(row) = row {
        return Ok(row.artwork_id);
    }
    let dir = library.cache_dir();
    Ok(match art {
        Some(bytes) => artwork::cache_unlisted_thumbnail(dir, bytes),
        None => artwork::folder_art(path)
            .and_then(|bytes| artwork::cache_unlisted_thumbnail(dir, &bytes)),
    })
}

/// Read one file’s tags for the tag editor: the file itself, with an edit still
/// waiting to be written laid over it, and the library row supplying only the
/// cover key. Reading the file (rather than
/// the row) means an unscanned file still opens with its real tags, and a
/// scanned one shows composer/comment even before the rescan that `TAG_REV`
/// 4 implies has run.
///
/// `async` like the lyrics scan: this is file I/O, kept off the main thread.
#[tauri::command(async)]
pub fn library_track_tags(
    path: String,
    library: tauri::State<'_, Arc<Library>>,
    pending: tauri::State<'_, library::tags::PendingTagWrites>,
) -> Result<TrackTagInfo, String> {
    refuse_stream(&path)?;
    let path = Path::new(&path);
    if !path.is_file() {
        return Err(format!("'{}' is not a file", path.display()));
    }
    let mut tags = library::tags::read(path);
    pending.overlay(path, &mut tags);
    let artwork_id = cover_key(&library, path, tags.art.as_deref())?;
    Ok(tag_info(path, &tags, artwork_id, false))
}

/// Whether the engine is on `path` right now.
fn is_loaded(engine: &Engine, path: &str) -> bool {
    engine.snapshot().track.is_some_and(|track| same_file(&track.path, path))
}

/// Carry a tag edit that is in the file, or on its way there, to everything that
/// shows it: the library row, playlists, the history and the queue.
fn publish_edit(
    library: &Library,
    queue: &Mutex<PlayQueue>,
    path: &str,
    patch: &library::tags::TagPatch,
    artwork_id: Option<Option<&str>>,
) -> Result<(), String> {
    library
        .write(|conn| db::update_tags(conn, path, patch, artwork_id))
        .map_err(|e| e.to_string())?;
    let title = patch.title.as_deref().map(|title| match title {
        "" => library::tags::title_from_path(Path::new(path)),
        title => title.to_string(),
    });
    queue.lock().update_item(path, title.as_deref(), patch.artist.as_deref(), artwork_id);
    Ok(())
}

/// Save what the tag editor changed into one file, and into every copy of it the
/// app keeps.
///
/// The file write comes first when the file is not loaded, so a format that
/// cannot hold a field fails the save with the database untouched. A file
/// that *is* loaded (the usual case: the editor edits what is playing) defers
/// its rewrite to [`library::tags::PendingTagWrites`] — the database updates
/// at once and the result says so via `deferred`. The chosen cover is cached now
/// either way, so the new art shows immediately; the pending write carries the
/// bytes, not a path that may not survive.
///
/// `async` like the lyrics fetch: file rewrite plus thumbnailing is seconds
/// of I/O on a large FLAC, none of it for the main thread.
#[tauri::command(async)]
pub fn library_update_tags(
    path: String,
    edits: TrackTagEdits,
    library: tauri::State<'_, Arc<Library>>,
    engine: tauri::State<'_, Engine>,
    pending: tauri::State<'_, library::tags::PendingTagWrites>,
    found: tauri::State<'_, artwork::FoundCover>,
    queue: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<TrackTagInfo, String> {
    refuse_stream(&path)?;
    let file_path = PathBuf::from(&path);
    if !file_path.is_file() {
        return Err(format!("'{}' is not a file", file_path.display()));
    }

    // Resolve the cover first: its bytes must be valid (and cached) before
    // anything — file, database, or pending queue — changes. The key is always
    // that of the bytes that are embedded, which is the one a rescan computes.
    let dir = library.cache_dir();
    let (art, artwork_id) = match edits.art_action.as_str() {
        "keep" => (library::tags::ArtEdit::Keep, None),
        "remove" => {
            let fallback = artwork::folder_art(&file_path)
                .and_then(|bytes| artwork::cache_thumbnail(dir, &bytes));
            (library::tags::ArtEdit::Remove, Some(fallback))
        }
        "replace" => {
            let chosen = if let Some(key) = edits.art_key.as_deref().filter(|key| !key.is_empty()) {
                found
                    .bytes(key, dir)
                    .ok_or_else(|| "that preview image is no longer cached".to_string())?
            } else {
                let picked = edits.art_path.as_deref();
                read_picked_image(Path::new(
                    picked.ok_or("no image was chosen for the new cover art")?,
                ))?
            };
            let bytes =
                artwork::for_embedding(&chosen).ok_or("that image cannot be used as cover art")?;
            let key = artwork::cache_thumbnail(dir, &bytes)
                .ok_or("that image cannot be used as cover art")?;
            (library::tags::ArtEdit::Replace(bytes), Some(Some(key)))
        }
        other => return Err(format!("unknown cover-art action: {other}")),
    };

    let patch = library::tags::TagPatch {
        title: edits.title,
        artist: edits.artist,
        album: edits.album,
        album_artist: edits.album_artist,
        genre: edits.genre,
        composer: edits.composer,
        comment: edits.comment,
        year: edits.year,
        track_no: edits.track_no,
        disc_no: edits.disc_no,
        art,
    }
    .sanitized();

    let deferred = pending.submit(&file_path, patch.clone(), is_loaded(&engine, &path))?;
    let new_cover = artwork_id.as_ref().map(|key| key.as_deref());
    publish_edit(&library, &queue, &path, &patch, new_cover)?;

    let mut tags = library::tags::read(&file_path);
    pending.overlay(&file_path, &mut tags);
    let artwork_id = cover_key(&library, &file_path, tags.art.as_deref())?;
    Ok(tag_info(&file_path, &tags, artwork_id, deferred))
}

/// Extensions the cover-art picker offers, and the preview accepts. The
/// decoder guesses format from content either way; this list only decides
/// what the editor will even attempt.
const ARTWORK_IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "bmp"];

/// Read an image the listener picked, size-checked before any of it is.
fn read_picked_image(path: &Path) -> Result<Vec<u8>, String> {
    let extension =
        path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !ARTWORK_IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!("'.{extension}' is not an image the editor can use"));
    }
    if !path.is_file() {
        return Err(format!("'{}' is not a file", path.display()));
    }
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX);
    if len > library::tags::MAX_ART_BYTES as u64 {
        return Err("that image is too large to use as cover art".into());
    }
    std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))
}

/// Thumbnail a picked image into the artwork cache and return its key — the
/// preview half of a cover-art replace. The image is decoded before anything is
/// cached, so the editor learns “unusable” here, at pick time, rather than at
/// save. The webview only ever receives a key — the picked path’s bytes never
/// cross the bridge except as thumbnails through the asset protocol, like every
/// other cover.
fn preview_artwork_key(path: &Path, cache_dir: &Path) -> Result<String, String> {
    artwork::cache_unlisted_thumbnail(cache_dir, &read_picked_image(path)?)
        .ok_or_else(|| "that image cannot be used as cover art".to_string())
}

/// Preview a just-picked cover image: cache its thumbnail and return the
/// key for [`library_artwork_path`]. `async`: file read plus image decode.
#[tauri::command(async)]
pub fn library_preview_artwork(
    path: String,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<String, String> {
    preview_artwork_key(Path::new(&path), library.cache_dir())
}

/// What an auto album-art search did. `confident` is the match-quality
/// verdict: only a confident match is written to the album’s files
/// (`applied` now, `deferred` queued until unload); a weak one comes back as
/// a preview key for the editor to stage, with `applied`/`deferred` at zero.
/// `paths` are the files that have the new cover or are about to.
#[derive(Debug, Clone, Serialize)]
pub struct AutoArtworkOutcome {
    pub artwork_id: String,
    pub source: String,
    pub candidate: String,
    pub confident: bool,
    pub applied: usize,
    pub deferred: usize,
    pub failed: usize,
    pub album_tracks: usize,
    pub paths: Vec<String>,
}

/// One search result with a usable cover URL, scored against the track.
#[derive(Debug, Clone)]
struct ArtCandidate {
    title: String,
    artist: String,
    album: String,
    image_url: String,
    source: &'static str,
    score: i32,
}

/// Lowercase, punctuation-free, single-spaced text for match comparison.
fn normalize_match_text(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// How well a candidate is the track being searched for, out of 100: exact
/// title 50, exact artist 30, exact album 20, substring hits scoring less.
/// The threshold in [`is_confident`] sits at 70 — an exact title plus artist, or
/// title plus album — so a same-titled different recording does not qualify on
/// its title alone.
fn match_score(want_title: &str, want_artist: &str, want_album: &str, cand: &ArtCandidate) -> i32 {
    fn part(want: &str, got: &str, exact: i32, partial: i32) -> i32 {
        let want = normalize_match_text(want);
        let got = normalize_match_text(got);
        if want.is_empty() || got.is_empty() {
            return 0;
        }
        if want == got {
            exact
        } else if got.contains(&want) || want.contains(&got) {
            partial
        } else {
            0
        }
    }
    part(want_title, &cand.title, 50, 30)
        + part(want_artist, &cand.artist, 30, 18)
        + part(want_album, &cand.album, 20, 12)
}

/// Whether a search result is from the album being looked for, allowing for the
/// "(Deluxe Edition)" and "- Single" that shops add. Whole words only: an album
/// called "1" is not on every record with a 1 in its name.
fn same_album(want: &str, got: &str) -> bool {
    let want = format!(" {} ", normalize_match_text(want));
    let got = format!(" {} ", normalize_match_text(got));
    !want.trim().is_empty()
        && !got.trim().is_empty()
        && (want.contains(&got) || got.contains(&want))
}

/// Whether a match may be written without asking. With an album to go by it has
/// to be that album: the cover goes on every track of it, and the same song by
/// the same artist is also on compilations with covers of their own.
fn is_confident(score: i32, want_album: &str, got_album: &str) -> bool {
    score >= 70 && (want_album.trim().is_empty() || same_album(want_album, got_album))
}

/// Drop a leading track-number prefix (`03 `, `03 - `) from a title used as
/// a search term. With the track’s declared number known, only that number
/// strips (a title legitimately starting with other digits is its name, as
/// in the frontend’s `display-title`); unknown, only a 1–3 digit prefix —
/// never a year — strips.
fn strip_track_prefix(title: &str, track_no: Option<i64>) -> String {
    let trimmed = title.trim();
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return trimmed.to_string();
    }
    let rest =
        trimmed[digits.len()..].trim().trim_start_matches(['-', '–', '—', '.', '_', ':']).trim();
    if rest.is_empty() {
        return trimmed.to_string();
    }
    match track_no {
        Some(n) if digits.parse::<i64>().ok() == Some(n) => rest.to_string(),
        Some(_) => trimmed.to_string(),
        None => rest.to_string(),
    }
}

/// iTunes Search results → candidates, artwork upgraded to 640×640 (the
/// served image is the label’s cover at whatever size the URL asks for;
/// `100x100` is just the thumbnail the API defaults to).
fn itunes_candidates(body: &str) -> Vec<ArtCandidate> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(results) = value.get("results").and_then(|r| r.as_array()) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|item| {
            let art = item.get("artworkUrl100")?.as_str()?;
            Some(ArtCandidate {
                title: item.get("trackName")?.as_str().unwrap_or_default().to_string(),
                artist: item.get("artistName")?.as_str().unwrap_or_default().to_string(),
                album: item.get("collectionName")?.as_str().unwrap_or_default().to_string(),
                image_url: art.replace("100x100", "640x640"),
                source: "iTunes",
                score: 0,
            })
        })
        .collect()
}

/// MusicBrainz recording search → candidates on the Cover Art Archive’s
/// 500px front image. The fallback when iTunes has nothing: slower to be
/// exact, but the archive is the release’s own scan.
fn musicbrainz_candidates(body: &str) -> Vec<ArtCandidate> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    let Some(recordings) = value.get("recordings").and_then(|r| r.as_array()) else {
        return Vec::new();
    };
    recordings
        .iter()
        .filter_map(|rec| {
            let artist = rec
                .get("artist-credit")
                .and_then(|c| c.as_array())
                .and_then(|credits| credits.first())
                .and_then(|credit| credit.get("name"))
                .and_then(|name| name.as_str())
                .unwrap_or_default()
                .to_string();
            let release = rec.get("releases")?.as_array()?.first()?;
            let mbid = release.get("id")?.as_str()?;
            Some(ArtCandidate {
                title: rec.get("title")?.as_str().unwrap_or_default().to_string(),
                artist,
                album: release.get("title")?.as_str().unwrap_or_default().to_string(),
                image_url: format!("https://coverartarchive.org/release/{mbid}/front-500"),
                source: "MusicBrainz",
                score: 0,
            })
        })
        .collect()
}

/// One bounded GET as bytes: 12 s timeout like the lyrics lookup, redirects
/// followed (the Cover Art Archive answers with one), and the read itself
/// capped so a hostile or broken server cannot grow memory with a response.
fn http_get_bounded(url: &str, accept: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(12)).build();
    let user_agent = format!("Auvyrix/{} (album art lookup)", env!("CARGO_PKG_VERSION"));
    let response =
        agent.get(url).set("User-Agent", &user_agent).set("Accept", accept).call().map_err(
            |e| {
                tracing::debug!(url, error = %e, "artwork lookup request failed");
                e.to_string()
            },
        )?;
    let mut bytes = Vec::new();
    response.into_reader().take(max_bytes).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Search iTunes first (640×640 artwork, no credentials), MusicBrainz only
/// when that comes back empty — then score every candidate against the
/// track and sort best-first, stable for ties.
fn search_art_candidates(artist: &str, title: &str, album: &str) -> Vec<ArtCandidate> {
    let mut candidates = Vec::new();
    let term = [artist, title, album]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let itunes_url = format!(
        "https://itunes.apple.com/search?term={}&entity=song&limit=8",
        lyrics::percent_encode(&term)
    );
    match http_get_bounded(&itunes_url, "application/json", 512 * 1024) {
        Ok(bytes) => candidates = itunes_candidates(&String::from_utf8_lossy(&bytes)),
        Err(e) => tracing::warn!(error = %e, "iTunes artwork search failed"),
    }
    if candidates.is_empty() {
        // The query is Lucene's: a quote in a title would end the phrase.
        let plain = |text: &str| text.replace(['"', '\\'], " ");
        let (artist, title) = (plain(artist), plain(title));
        let query = if artist.trim().is_empty() {
            format!("recording:\"{title}\"")
        } else {
            format!("artist:\"{artist}\" AND recording:\"{title}\"")
        };
        let mb_url = format!(
            "https://musicbrainz.org/ws/2/recording/?query={}&fmt=json&limit=8",
            lyrics::percent_encode(&query)
        );
        match http_get_bounded(&mb_url, "application/json", 512 * 1024) {
            Ok(bytes) => candidates = musicbrainz_candidates(&String::from_utf8_lossy(&bytes)),
            Err(e) => tracing::warn!(error = %e, "MusicBrainz artwork search failed"),
        }
    }
    for cand in &mut candidates {
        cand.score = match_score(title, artist, album, cand);
    }
    candidates.sort_by_key(|cand| std::cmp::Reverse(cand.score));
    candidates
}

/// The playable files in the track’s own directory that say they are from the
/// same album, for a track the library has no row for (played from Folders
/// before it was ever scanned).
fn folder_mates(current: &Path, album: &str, artist: &str) -> Vec<PathBuf> {
    let listing = current.parent().and_then(|dir| library::list_folder(dir).ok());
    let entries = listing.map(|listing| listing.entries).unwrap_or_default();
    entries
        .into_iter()
        .map(|entry| PathBuf::from(entry.path))
        .filter(|path| {
            let tags = library::tags::read(path);
            let theirs = tags.album_artist.or(tags.artist).unwrap_or_default();
            tags.album.is_some_and(|theirs| theirs.eq_ignore_ascii_case(album))
                && theirs.eq_ignore_ascii_case(artist)
        })
        .collect()
}

/// Auto-search cover art for the track at `path` and, on a confident match,
/// write it into every other track of the same album as well.
///
/// Sources, in order: the iTunes Search API at 640×640 (the label-supplied
/// cover — the same images the streaming services serve, without needing
/// Spotify app credentials this build could not ship), then MusicBrainz →
/// Cover Art Archive at 500px. Candidates are scored on title/artist/album
/// agreement; see [`is_confident`] for the line. A confident match is embedded
/// into each album mate now (art-only writes; the loaded file — usually
/// this one — defers through [`library::tags::PendingTagWrites`]) and every
/// copy of its cover key follows. A track that names no album has no mates: what
/// else is in its folder may be anything. A weak match writes nothing: it comes
/// back as a cached preview key for the editor to stage like a picked image.
///
/// `async`: network plus up to an album’s worth of file rewrites, none of
/// it for the main thread. Blocking network/IO throughout, like the lyrics
/// fetch.
#[tauri::command(async)]
pub fn library_auto_artwork(
    path: String,
    library: tauri::State<'_, Arc<Library>>,
    engine: tauri::State<'_, Engine>,
    pending: tauri::State<'_, library::tags::PendingTagWrites>,
    found: tauri::State<'_, artwork::FoundCover>,
    queue: tauri::State<'_, Mutex<PlayQueue>>,
) -> Result<AutoArtworkOutcome, String> {
    refuse_stream(&path)?;
    let file_path = PathBuf::from(&path);
    if !file_path.is_file() {
        return Err(format!("'{}' is not a file", file_path.display()));
    }

    let existing =
        library.query(|conn| db::track_by_path(conn, &path)).map_err(|e| e.to_string())?;
    let (title, artist, album, album_artist) = match &existing {
        Some(row) => (
            strip_track_prefix(&row.title, row.track_no),
            row.artist.clone(),
            row.album.clone(),
            row.album_artist.clone(),
        ),
        None => {
            let tags = library::tags::read(&file_path);
            (
                strip_track_prefix(
                    &tags.title.unwrap_or_else(|| library::tags::title_from_path(&file_path)),
                    tags.track_no,
                ),
                tags.artist.unwrap_or_default(),
                tags.album.unwrap_or_default(),
                tags.album_artist.unwrap_or_default(),
            )
        }
    };
    if title.trim().is_empty() {
        return Err("this song has no title to search by".into());
    }

    let candidates = search_art_candidates(&artist, &title, &album);
    if candidates.is_empty() {
        return Err(format!("no album art found online for “{artist} — {title}”"));
    }

    // Best candidate whose artwork actually downloads and decodes; a dead
    // URL or undecodable bytes move on to the next-best match.
    let mut chosen: Option<(ArtCandidate, Vec<u8>, String)> = None;
    for cand in candidates {
        let Ok(bytes) =
            http_get_bounded(&cand.image_url, "image/*", library::tags::MAX_ART_BYTES as u64 + 1)
        else {
            continue;
        };
        if bytes.len() as u64 > library::tags::MAX_ART_BYTES as u64 {
            continue;
        }
        let Some(bytes) = artwork::for_embedding(&bytes) else { continue };
        let Some(key) = artwork::cache_unlisted_thumbnail(library.cache_dir(), &bytes) else {
            continue;
        };
        chosen = Some((cand, bytes, key));
        break;
    }
    let Some((cand, bytes, key)) = chosen else {
        return Err("a match was found online, but its artwork could not be downloaded".into());
    };
    // For the editor to save, should it not be written here.
    found.keep(&key, &bytes);
    let confident = is_confident(cand.score, &album, &cand.album);
    let candidate_label = [cand.artist.as_str(), cand.title.as_str(), cand.album.as_str()]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" — ");

    if !confident {
        return Ok(AutoArtworkOutcome {
            artwork_id: key,
            source: cand.source.to_string(),
            candidate: candidate_label,
            confident: false,
            applied: 0,
            deferred: 0,
            failed: 0,
            album_tracks: 0,
            paths: Vec::new(),
        });
    }

    // The album’s tracks: the library’s album group when this song has a row,
    // else its folder's files that name the same album. The current file is
    // always among them, capped so a pathological album cannot turn one search
    // into a thousand rewrites.
    let effective_artist = if album_artist.is_empty() { &artist } else { &album_artist };
    let mut mates: Vec<PathBuf> = if album.trim().is_empty() {
        Vec::new()
    } else if existing.is_some() {
        library
            .query(|conn| db::album_tracks(conn, &album, effective_artist, 500))
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|track| PathBuf::from(track.path))
            .collect()
    } else {
        folder_mates(&file_path, &album, effective_artist)
    };
    let mut deduped: Vec<PathBuf> = Vec::with_capacity(mates.len() + 1);
    for mate in mates.drain(..) {
        let text = mate.to_string_lossy();
        if !deduped.iter().any(|seen: &PathBuf| seen.to_string_lossy().eq_ignore_ascii_case(&text))
        {
            deduped.push(mate);
        }
    }
    if !deduped.iter().any(|seen| seen.to_string_lossy().eq_ignore_ascii_case(&path)) {
        deduped.insert(0, file_path.clone());
    }
    deduped.truncate(500);
    let album_tracks = deduped.len();

    let (mut applied, mut deferred, mut failed) = (0usize, 0usize, 0usize);
    let mut paths = Vec::with_capacity(deduped.len());
    for mate in &deduped {
        let mate_text = mate.to_string_lossy().into_owned();
        let patch = library::tags::TagPatch::cover(bytes.clone());
        match pending.submit(mate, patch.clone(), is_loaded(&engine, &mate_text)) {
            Ok(was_deferred) => {
                if was_deferred {
                    deferred += 1;
                } else {
                    applied += 1;
                }
                if let Err(e) = publish_edit(&library, &queue, &mate_text, &patch, Some(Some(&key)))
                {
                    tracing::warn!(path = %mate.display(), error = %e, "artwork key not stored for album track");
                }
                paths.push(mate_text);
            }
            Err(e) => {
                failed += 1;
                tracing::warn!(path = %mate.display(), error = %e, "auto artwork not written");
            }
        }
    }

    Ok(AutoArtworkOutcome {
        artwork_id: key,
        source: cand.source.to_string(),
        candidate: candidate_label,
        confident: true,
        applied,
        deferred,
        failed,
        album_tracks,
        paths,
    })
}

/// Groups of very likely duplicate recordings, with the best copy flagged.
///
/// Read-only: nothing is deleted or moved. The webview decides what to do with
/// the suggestion; the engine only says which copy is highest quality and
/// which copy belongs to an album folder, so a deletion cannot lose the best
/// source or break an indexed album.
#[tauri::command]
pub fn library_duplicates(
    library: tauri::State<'_, Arc<Library>>,
) -> Result<Vec<db::DuplicateGroup>, String> {
    library.query(db::duplicate_tracks).map_err(|e| e.to_string())
}

/// Delete every path in `paths` and remove the library row of whatever
/// actually left the disk.
///
/// `permanent` picks the route. The default — `false` — is the shell's
/// Recycle Bin as one undoable batch, which is what Explorer's Delete does and
/// what makes a mistaken duplicate sweep recoverable. `true` unlinks the
/// files outright and cannot be undone, so the webview only sends it when the
/// user explicitly chose that.
///
/// Synchronous deliberately: the Recycle Bin route is COM, and Tauri runs sync
/// handlers on the main thread (see `os::picker` for the same constraint).
///
/// The report is per path — removed, already gone, or still here with the
/// reason — because a half-completed sweep is the case the user most needs
/// told about, and a row is only dropped for a file that is genuinely gone.
#[tauri::command]
pub fn library_delete_duplicate_tracks(
    paths: Vec<String>,
    permanent: Option<bool>,
    library: tauri::State<'_, Arc<Library>>,
) -> Result<db::RemoveReport, String> {
    let permanent = permanent.unwrap_or(false);
    library
        .write(|conn| {
            db::remove_tracks(conn, &paths, |present| {
                let failures = if permanent {
                    crate::os::recycle::delete_permanently(present)
                } else {
                    crate::os::recycle::recycle(present)
                };
                failures
                    .into_iter()
                    .map(|f| db::RemoveFailure { path: f.path, error: f.error })
                    .collect()
            })
        })
        .map_err(|e| e.to_string())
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

    #[test]
    fn a_name_is_sent_only_when_allowed_and_out_of_the_library() {
        assert_eq!(may_send(true, true), Ok(()));
        for (allowed, known) in [(false, true), (true, false), (false, false)] {
            assert!(may_send(allowed, known).is_err());
        }
    }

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

    /// The lyrics editor’s load order: embedded text when the file has it,
    /// else the sidecar beside it, else honestly nothing. (The embedded arm
    /// itself is covered end-to-end in `library::lyrics`’ scan tests; what is
    /// pinned here is the fallback the editor depends on.)
    #[test]
    fn embedded_or_sidecar_falls_back_to_the_sidecar_then_to_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let song = dir.path().join("song.flac");
        std::fs::write(&song, b"not really audio").expect("writing the dummy song");

        let none = embedded_or_sidecar(&song);
        assert_eq!(none.source, None);
        assert_eq!(none.text, None);

        std::fs::write(dir.path().join("song.lrc"), "[00:01.00]From the sidecar")
            .expect("writing the sidecar");
        let found = embedded_or_sidecar(&song);
        assert_eq!(found.source.as_deref(), Some("sidecar"));
        assert_eq!(found.text.as_deref(), Some("[00:01.00]From the sidecar"));
    }

    /// Import reads only the lyric extensions the editor offers, bounded;
    /// export writes exactly the text it was given and refuses oversized
    /// text rather than producing a file the readers would truncate.
    #[test]
    fn lyrics_import_reads_only_lyric_extensions_and_export_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let srt = dir.path().join("karaoke.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").expect("writing");

        assert_eq!(
            read_lyrics_file(&srt).expect("import"),
            "1\n00:00:01,000 --> 00:00:02,000\nHello\n"
        );
        let mp3 = dir.path().join("song.mp3");
        std::fs::write(&mp3, b"[00:01.00]not lyrics").expect("writing");
        assert!(read_lyrics_file(&mp3).is_err(), "an audio extension is never imported");

        let out = dir.path().join("exported.lrc");
        write_lyrics_file(&out, "[00:01.00]Hello\n").expect("export");
        assert_eq!(read_lyrics_file(&out).expect("re-import"), "[00:01.00]Hello\n");

        let oversized = "x".repeat(lyrics::MAX_LYRICS_BYTES as usize + 1);
        assert!(write_lyrics_file(&dir.path().join("big.lrc"), &oversized).is_err());
    }

    /// The cover-art preview path: a decodable image is cached and keyed, an
    /// undecodable one and a non-image extension are refused before anything
    /// lands in the cache — the editor must learn “unusable” at pick time.
    #[test]
    fn preview_artwork_key_caches_decodable_images_and_refuses_the_rest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = dir.path().join("cache");

        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([10, 20, 30])))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encoding the fixture cover");
        let good = dir.path().join("cover.png");
        std::fs::write(&good, &png).expect("writing the cover");
        let key = preview_artwork_key(&good, &cache).expect("preview key");
        assert_eq!(key.len(), 16);
        assert!(
            artwork::thumbnail_path(&cache, &key).is_some(),
            "the preview thumbnail is cached under the returned key"
        );

        let lying = dir.path().join("lying.png");
        std::fs::write(&lying, b"not a picture").expect("writing");
        assert!(preview_artwork_key(&lying, &cache).is_err(), "undecodable bytes are refused");

        let text = dir.path().join("notes.txt");
        std::fs::write(&text, &png).expect("writing");
        assert!(preview_artwork_key(&text, &cache).is_err(), "a non-image extension is refused");
    }

    /// What the webview leaves out is left alone; what it sends as null is
    /// cleared. Serde takes the two for the same thing unless told.
    #[test]
    fn a_save_tells_a_cleared_number_from_an_untouched_one() {
        let edits: TrackTagEdits =
            serde_json::from_str(r#"{"art_action":"keep","genre":"","year":null,"disc_no":2}"#)
                .expect("a payload");
        assert_eq!((edits.year, edits.track_no, edits.disc_no), (Some(None), None, Some(Some(2))));
        assert_eq!((edits.genre.as_deref(), edits.title), (Some(""), None));
    }

    /// The cover goes on every track of the album, so it has to be that album's.
    #[test]
    fn a_cover_is_written_unasked_only_for_the_same_album() {
        assert!(is_confident(80, "Power", "Power (Deluxe Edition)"));
        assert!(!is_confident(80, "Power", "Now 45"), "the same song on a compilation");
        assert!(!is_confident(80, "1", "Now 100"), "a digit is not an album");
        assert!(!is_confident(80, "Power", ""));
        assert!(is_confident(80, "", "Now 45"), "a loose song changes only itself");
        assert!(!is_confident(50, "Power", "Power"));
    }

    #[test]
    fn folder_mates_are_only_files_of_the_same_album() {
        let dir = tempfile::tempdir().expect("temp dir");
        let samples: Vec<i16> = (0..20_000).map(|i| i as i16).collect();
        for (name, album) in [("a", "Power"), ("b", "POWER"), ("c", "Other"), ("d", "")] {
            let path = dir.path().join(format!("{name}.flac"));
            std::fs::write(&path, crate::stream::testing::flac(&samples)).expect("writing");
            let patch = library::tags::TagPatch {
                album: Some(album.into()),
                artist: Some("Unit".into()),
                ..Default::default()
            };
            library::tags::write_tags(&path, &patch).expect("tagging");
        }
        let mates = folder_mates(&dir.path().join("a.flac"), "Power", "Unit");
        let names: Vec<_> = mates.iter().filter_map(|p| p.file_stem()?.to_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    /// iTunes artwork URLs upgrade from the 100px default to 640×640, and
    /// MusicBrainz recordings resolve to their Cover Art Archive front —
    /// both parsed from fixtures, no network in tests.
    #[test]
    fn artwork_candidates_parse_and_upgrade_to_the_large_rendition() {
        let itunes = r#"{"resultCount":1,"results":[{"trackName":"Temptation","artistName":"New Order","collectionName":"Power, Corruption & Lies","artworkUrl100":"https://example.test/100x100bb.jpg"}]}"#;
        let candidates = itunes_candidates(itunes);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].image_url, "https://example.test/640x640bb.jpg");
        assert_eq!(candidates[0].album, "Power, Corruption & Lies");
        assert!(itunes_candidates("not json").is_empty());

        let mb = r#"{"recordings":[{"title":"Temptation","artist-credit":[{"name":"New Order"}],"releases":[{"id":"abc-123","title":"Power, Corruption & Lies"}]}]}"#;
        let candidates = musicbrainz_candidates(mb);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].artist, "New Order");
        assert_eq!(
            candidates[0].image_url,
            "https://coverartarchive.org/release/abc-123/front-500"
        );
        assert!(musicbrainz_candidates("{}").is_empty(), "no recordings, no candidates");
    }

    /// Confidence needs the title plus artist or album — a same-titled
    /// different recording alone must not clear the album-wide write bar.
    #[test]
    fn artwork_match_scoring_gates_on_title_plus_artist_or_album() {
        let exact = ArtCandidate {
            title: "Temptation".into(),
            artist: "New Order".into(),
            album: "Power, Corruption & Lies".into(),
            image_url: String::new(),
            source: "iTunes",
            score: 0,
        };
        assert_eq!(match_score("Temptation", "New Order", "Power, Corruption & Lies", &exact), 100);
        assert_eq!(match_score("Temptation", "New Order", "", &exact), 80);
        assert_eq!(match_score("Temptation", "", "Power, Corruption & Lies", &exact), 70);
        assert_eq!(match_score("Temptation", "", "", &exact), 50, "title alone stays unconfident");
        assert_eq!(match_score("Different", "Someone Else", "Other", &exact), 0);
        assert_eq!(
            strip_track_prefix("03 Temptation", Some(3)),
            "Temptation",
            "the declared number strips"
        );
        assert_eq!(
            strip_track_prefix("99 Luftballons", Some(9)),
            "99 Luftballons",
            "a different number is the name, not the position"
        );
        assert_eq!(strip_track_prefix("2001 Odyssee", None), "2001 Odyssee", "never a year");
        assert_eq!(strip_track_prefix("01 - Song", None), "Song");
    }

    /// The engine's path and the library's path reach `play_or_resume` from
    /// different writers, and a difference that is not a different file must
    /// not restart the song the listener is in the middle of.
    #[test]
    fn the_same_file_spelled_differently_is_the_same_file() {
        assert!(same_file(r"C:\Music\a.flac", r"C:\Music\a.flac"));
        assert!(same_file(r"C:\Music\A.FLAC", r"c:\music\a.flac"), "Windows ignores case");
        assert!(!same_file(r"C:\Music\a.flac", r"C:\Music\b.flac"));
        assert!(!same_file(r"C:\Music\a.flac", ""));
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
