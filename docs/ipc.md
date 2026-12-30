# Auvyrix IPC

One narrow seam between the webview and Rust. Requests go one way as commands, state comes back
the other way as events.

```
┌──────────────────────── WebView2 ────────────────────────┐
│  src/lib/ipc.ts — the only file that imports `invoke`    │
└──────────┬───────────────────────────────▲───────────────┘
           │ commands (request/response)   │ events (coalesced, ~60Hz)
┌──────────▼───────────────────────────────┴───────────────┐
│  src-tauri/src/commands/ — thin handlers only            │
└──────────────────────────────────────────────────────────┘
```

## The rule that shapes it

**The frontend never computes playback truth.** It renders what the engine reports.

This matters most for `player.bitPerfect`, which is written only from an engine event and never
derived in TypeScript — not from "exclusive mode is on", not from comparing the device format to
the source format. Only the engine knows whether `IsFormatSupported` accepted the exact source
rate and depth and whether the DSP chain was genuinely bypassed. See
[`architecture.md`](architecture.md) for the four conditions.

## Command surface

| Command | Args | Returns | Owner |
|---|---|---|---|
| `app_info` | – | `AppInfo` | `commands/mod.rs` |
| `get_settings` | – | `Settings` | `settings.rs` |
| `set_ui_settings` | `ui: UiSettings` | `Result<WindowEffectStatus, String>` | `settings.rs` |
| `set_general_settings` | `general: GeneralSettings` | `Result<(), String>` | `settings.rs` + `os/tray.rs` |
| `window_effect_status` | – | `WindowEffectStatus` | `os/effects.rs` |
| `set_audio_settings` | `audio: AudioSettings` | `Result<(), String>` | `settings.rs` + engine |
| `set_last_folder` | `path: String` | `Result<(), String>` | `settings.rs` |
| `set_window_settings` | `window: WindowSettings` | `Result<(), String>` | `settings.rs` |
| `window_enter_mini` | `mode: MiniModeId` | `Result<(), String>` | `os/window.rs` |
| `window_exit_mini` | – | `Result<(), String>` | `os/window.rs` |
| `window_quit` | – | – | `os/window.rs` |
| `tray_available` | – | `bool` | `os/tray.rs` |
| `player_load` | `path: String`, `play: Option<bool>` | `Result<(), String>` | `audio/engine.rs` |
| `player_play` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_pause` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_toggle` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_stop` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_seek` | `seconds: f64` | `Result<(), String>` | `audio/engine.rs` |
| `player_set_volume` | `volume: f32` | `Result<(), String>` | `audio/engine.rs` |
| `player_snapshot` | – | `EngineSnapshot` | `audio/engine.rs` |
| `queue_state` | – | `QueueSnapshot` | `queue.rs` |
| `queue_play_list` | `source`, `items: Vec<QueueItem>`, `index`, `already_shuffled` | `Result<QueueSnapshot, String>` | `queue.rs` + engine |
| `queue_play_at` | `index` | `Result<QueueSnapshot, String>` | `queue.rs` + engine |
| `queue_next` / `queue_previous` | – | `Result<QueueSnapshot, String>` | `queue.rs` + engine |
| `queue_set_list` | `source`, `items` | `Result<QueueSnapshot, String>` | `queue.rs` |
| `queue_enqueue` / `queue_remove` / `queue_move` / `queue_clear` | `items` / `index` / `from`,`to` / – | `QueueSnapshot` | `queue.rs` |
| `queue_set_repeat` / `queue_set_shuffle` | `repeat` / `shuffle` | `Result<QueueSnapshot, String>` | `queue.rs` + `settings.rs` |
| `playlist_list` | – | `Result<Vec<PlaylistSummary>, String>` | `library/db.rs` |
| `playlist_create` | `name`, `items` | `Result<i64, String>` | `library/db.rs` |
| `playlist_tracks` | `id` | `Result<Vec<PlaylistTrack>, String>` | `library/db.rs` |
| `playlist_artworks` | `id`, `limit` | `Result<Vec<String>, String>` | `library/db.rs` |
| `playlist_add` / `playlist_delete` | `id`, `items` / `id` | `Result<(), String>` | `library/db.rs` |
| `playlist_remove_track` | `id`, `position` | `Result<Vec<PlaylistTrack>, String>` | `library/db.rs` |
| `playlist_move_track` | `id`, `from`, `to` | `Result<Vec<PlaylistTrack>, String>` | `library/db.rs` |
| `playlist_sort_tracks` | `id`, `sort`, `desc` | `Result<Vec<PlaylistTrack>, String>` | `library/db.rs` |
| `playlist_play` | `id`, `index` | `Result<QueueSnapshot, String>` | `library/db.rs` + `queue.rs` |
| `playlist_import_file` | `path` | `Result<PlaylistSummary, String>` | `queue.rs` + `library/db.rs` |
| `playlist_export` / `queue_export` | `id, path` / `path` | `Result<(), String>` | `queue.rs` |
| `recent_list` / `recent_clear` | — / — | `Result<Vec<RecentTrack>, String>` / `Result<(), String>` | `library/db.rs` |
| `list_folder` | `path: String` | `Result<FolderListing, String>` | `library/mod.rs` |
| `list_folder_places` | – | `Vec<FolderPlace>` | `library/mod.rs` |
| `pick_folder` | `start` | `Result<Option<String>, String>` | `os/picker.rs` |
| `pick_file` / `pick_save_file` | `start` / `name` | `Result<Option<String>, String>` | `os/picker.rs` |
| `pick_image_file` | `start` | `Result<Option<String>, String>` | `os/picker.rs` |
| `pick_lyrics_file` | `start` | `Result<Option<String>, String>` | `os/picker.rs` |
| `folder_picker_available` / `file_picker_available` | – | `bool` | `os/picker.rs` |
| `list_output_devices` | – | `Result<Vec<DeviceInfo>, String>` | `audio/output` |
| `library_stats` | – | `Result<LibraryStats, String>` | `library/db.rs` |
| `library_scan` | – | `Result<(), String>` | `library/scanner.rs` |
| `library_scan_progress` | – | `ScanProgress` | `library/scanner.rs` |
| `library_cancel_scan` | – | – | `library/scanner.rs` |
| `library_add_folder` | `path: String` | `Result<Vec<String>, String>` | `settings.rs` + library |
| `library_add_folders` | `paths: Vec<String>` | `Result<AddFoldersOutcome, String>` | `settings.rs` + library |
| `library_remove_folder` | `path: String` | `Result<Vec<String>, String>` | `settings.rs` + library |
| `library_albums` | `limit`, `offset` | `Result<Vec<Album>, String>` | `library/db.rs` |
| `library_artists` | `limit`, `offset` | `Result<Vec<NamedGroup>, String>` | `library/db.rs` |
| `library_genres` | `limit`, `offset` | `Result<Vec<NamedGroup>, String>` | `library/db.rs` |
| `library_years` | – | `Result<Vec<Option<i64>>, String>` | `library/db.rs` |
| `library_tracks` | `sort`, `desc`, `genre`, `quality`, `year`, `added`, `limit`, `offset` | `Result<Vec<Track>, String>` | `library/db.rs` (`TrackSort`, `TrackFilter`) |
| `library_random_tracks` | `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_album_tracks` | `album`, `artist`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_artist_albums` | `artist: String`, `limit` | `Result<Vec<Album>, String>` | `library/db.rs` |
| `library_artist_tracks` | `artist`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_genre_tracks` | `genre`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_track` | `path: String` | `Result<Option<Track>, String>` | `library/db.rs` |
| `library_tracks_by_paths` | `paths: Vec<String>` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_track_tags` | `path: String` | `Result<TrackTagInfo, String>` | `library/tags.rs` |
| `library_update_tags` | `path: String`, `edits: TrackTagEdits` | `Result<TrackTagInfo, String>` | `library/tags.rs` + `library/db.rs` |
| `library_folder_tracks` | `folder`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_folder_indexed` | `folder: String` | `Result<bool, String>` | `library/db.rs` |
| `library_search` | `query`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_artwork_path` | `key: String`, `large` | `Option<String>` | `library/artwork.rs` |
| `library_preview_artwork` | `path: String` | `Result<String, String>` | `library/artwork.rs` |
| `library_auto_artwork` | `path: String` | `Result<AutoArtworkOutcome, String>` | `commands` (iTunes/MusicBrainz search) |
| `library_duplicates` | – | `Result<Vec<DuplicateGroup>, String>` | `library/db.rs` |
| `library_delete_duplicate_tracks` | `paths: Vec<String>`, `permanent` | `Result<RemoveReport, String>` | `library/db.rs` + `os/recycle.rs` |
| `set_lyrics_settings` | `lyrics: LyricsSettings` | `Result<(), String>` | `settings.rs` |
| `set_streaming_settings` | `streaming: StreamingSettings` | `Result<(), String>` | `settings.rs` |
| `stream_search` | `source`, `query`, `cursor` | `Result<StreamPage, String>` | the source, in `stream/` |
| `stream_album` | `key: String` | `Result<StreamAlbum, String>` | the source, in `stream/` |
| `stream_conversions` | – | `Vec<Convert>` | `stream/convert/mod.rs` |
| `stream_cache_size` | – | `u64` | `stream/transfer.rs` |
| `stream_cache_clear` | – | `u64`, the bytes left | `stream/transfer.rs` |
| `stream_artwork` | `key: String` | `Result<Option<String>, String>` | the source + `library/artwork.rs` |
| `stream_shelf` | `source`, `shelf`, `today` | `Result<Vec<StreamItem>, String>` | the source, in `stream/` |
| `stream_thumbnail` | `key`, `fallback` | `Result<Option<String>, String>` | the source + `stream/covers.rs` |
| `stream_open_page` | `key: String` | `Result<(), String>` | `os/open.rs` |
| `jamendo_set_id` | `id: Option<String>` | `Result<(), String>` | `stream/jamendo.rs` + `os/credentials.rs` |
| `jamendo_status` | – | `JamendoStatus` | `stream/jamendo.rs` |
| `jamendo_open_portal` | – | `Result<(), String>` | `os/open.rs` |
| `credits_open_page` | `credit: Credit` | `Result<(), String>` | `credits.rs` + `os/open.rs` |
| `download_start` | `album`, `tracks`, `format`, `convert`, `artwork` | `Result<Added, String>` | `stream/download.rs` |
| `download_list` | – | `Vec<Download>` | `stream/download.rs` |
| `download_state` | – | `DownloadsState` | `stream/download.rs` |
| `download_pause` | `ids: Option<Vec<i64>>` | `()` | `stream/download.rs` |
| `download_resume` | `ids: Option<Vec<i64>>` | `Result<(), String>` | `stream/download.rs` |
| `download_remove` | `ids: Vec<i64>` | `()` | `stream/download.rs` |
| `download_clear_done` | – | `()` | `stream/download.rs` |
| `download_folder_path` | – | `Option<String>` | `commands` |
| `download_open_folder` | – | `Result<(), String>` | `os/open.rs` |
| `set_visualizer_settings` | `visualizer: VisualizerSettings` | `Result<(), String>` | `settings.rs` |
| `visualizer_waveform` | – | raw bytes | `audio/scope.rs` through the engine |
| `set_background_settings` | `background: BackgroundSettings` | `Result<(), String>` | `settings.rs` |
| `set_dsp_settings` | `dsp: DspSettings` | `Result<(), String>` | `settings.rs` + `audio/dsp/mod.rs` |
| `wallpaper` | `next: bool` | `Result<Shown, String>` | `wallpaper.rs` |
| `wallpaper_open_page` | – | `Result<(), String>` | `wallpaper.rs` + `os/open.rs` |
| `set_hero_settings` | `heroes: HeroSettings` | `Result<(), String>` | `settings.rs` |
| `library_features` | `kind: GroupKind` | `Result<Vec<Feature>, String>` | `library/db.rs` |
| `hero_photo` | `kind: GroupKind`, `name: String` | `Result<Option<Shown>, String>` | `heroes.rs` |
| `hero_open_page` | `kind: GroupKind`, `name: String` | `Result<(), String>` | `heroes.rs` + `os/open.rs` |
| `lyrics_scan` | `path: String` | `LyricsResult` | `library/lyrics.rs` |
| `lyrics_fetch_and_embed` | `path: String` | `LyricsFetchOutcome` | `library/lyrics.rs` + engine snapshot |
| `library_embedded_lyrics` | `path: String` | `Result<EmbeddedLyricsInfo, String>` | `library/tags.rs` + `library/lyrics.rs` |
| `library_update_embedded_lyrics` | `path: String`, `text: String` | `Result<EmbeddedLyricsOutcome, String>` | `library/tags.rs` + `library/lyrics.rs` |
| `library_read_lyrics_file` | `path: String` | `Result<String, String>` | `commands/mod.rs` (decode + bound) |
| `library_write_lyrics_file` | `path: String`, `text: String` | `Result<(), String>` | `commands/mod.rs` |

Library reads are paged: `limit` is clamped to 2000 rows (`MAX_ROWS`), because nothing in the UI
needs a 50k-row payload and serialising one would jank the bridge — with two exceptions that
exist because of how the queries resume. The aggregate browse lists (`library_albums`,
`library_artists`, `library_genres`) clamp to 20,000 (`MAX_GROUP_ROWS`), because `GROUP BY`
cannot resume at an offset, so they are fetched whole in one request. And `library_tracks` —
the Songs screen, every track in the library — really does page by `limit`/`offset`, because it
is not an aggregate and an offset resumes it exactly; `sort` names one of `db::TrackSort`'s five
orders (`title`, `artist`, `album`, `added`, `duration`) and an unknown sort is an error rather
than a silent fall back to the default.

`library_tracks` also carries the Songs screen's filters, for the same reason it carries the
sort: the list can be the whole library, so narrowing it in the webview would mean paging 50k
rows across the bridge to show 300 of them. `genre` is matched against the whole tag in the
collation the genre browse groups in — null or empty means every genre — and `quality` names
one of `db::TrackQuality`'s bands (`any`, `lossless`, `hires`, `lossy`), decided from the
recorded bit depth and sample rate rather than from a list of codec names. `year` is `any`,
`none` for the tracks whose file declares no year, or the year in digits; `library_years` lists
the ones there are. `added` is one of `db::TrackAdded`'s spans (`any`, `day`, `week`, `month`,
`quarter`: 1, 7, 30 and 90 days), counted from when the scanner first saw the file, which a rescan
does not change. An unknown name in any of them is
an error on the same grounds as an unknown sort: a screen that silently showed everything
while saying it was filtered is worse than one that reports a failure.

`library_random_tracks` takes no `offset` at all, which is the third way a read can relate to
paging. It is what "shuffle library" plays: a run drawn at random from the whole library. A
random order has no page two — an offset would re-roll the order and hand back rows the first
page already showed — so it is one bounded request clamped to the same `MAX_ROWS`. Two thousand
tracks is several days of music, which is longer than a sitting.

`pick_folder` is the one handler that is **synchronous on purpose**. Tauri runs sync handlers
on the main thread and async ones on the runtime's pool, and `IFileOpenDialog::Show` runs a
nested modal message loop that belongs on the thread owning the window — making it `async`
would be a hang. `Ok(None)` is a cancelled dialog, which the view treats as an outcome rather
than an error. It grants nothing: the result is a string, and it becomes readable only if the
page then calls `library_add_folder`, which is the one command that widens the asset-protocol
scope.

`list_folder_places` is what makes the Folders view navigable without a path typed into it —
the configured library folders, the per-user locations (`Music`, `Downloads`, `Desktop`), and
the drives. The drives come from `GetLogicalDrives`, not from probing each letter: probing an
optical drive with no disc can block for seconds and pop a "There is no disk in the drive"
dialog the app never asked for.

The queue commands are the transport now. Each mutating one returns the `QueueSnapshot` after
the change — loaded and with its gapless hint armed, where loading applies — so the webview
renders from the answer rather than predicting it. The engine's `SetNext` hint still exists, but
nothing in `src/` names it any more: the queue arms it, and the state pump re-arms it when the
engine advances by itself. `player_load` remains for loading a single file outside the queue;
the pump's sync then points the queue at it if the queue holds it, or at nothing if it does not.

Recently played (schema v7) is history, not queue state. The state pump records a row when the
engine actually starts a track (`commands::record_played`), keyed by path so a replay moves the
row rather than duplicating it; plays driven from the tray or mini player are remembered too,
and the webview never records what it clicked. `recent_list` returns the last 7 days of rows
(newest first, bounded); older rows stay in the table, and `recent_clear` — the Queue page's
Clear button — is the only thing that deletes them.

`queue_play_list`, `queue_play_at` and `playlist_play` all go through `play_or_resume`:
starting on the file the engine is **already holding** resumes it rather than reloading it,
because picking the row you are listening to means "play this", not "play this from the
beginning". Paused, it resumes where it stopped; playing, it is left alone; stopped or a
different file is an ordinary load. The queue is still replaced around it, so the list that
was picked is what plays next either way — only the decoder is spared. `previous` is
deliberately outside this: restarting the track when more than three seconds in is that
button's whole job.

`queue_play_list`'s `already_shuffled` is the library-wide shuffle: the rows arrive randomised
by SQLite, so the queue takes their order as given and records shuffle as on with nothing to
restore. The mode is saved, as it is when `queue_set_shuffle` turns it on. The frontend's old toggle-off-then-on dance around that call is gone.

### `library_duplicates` / `library_delete_duplicate_tracks`

```ts
ipc.libraryDuplicates(): Promise<DuplicateGroup[]>
ipc.deleteDuplicateTracks(paths: string[], permanent = false): Promise<RemoveReport>
```

The only pair on this surface that removes a file the user did not hand to Auvyrix, so both
halves are deliberately lopsided: the first is read-only and says everything it knows, and the
second does as little as it is told.

`library_duplicates` groups indexed rows by normalized title and artist plus a **duration
window** (`DURATION_TOLERANCE`, two seconds) — two rips of one track rarely agree to the
sample, and matching on the rounded second missed every pair that straddled it. Normalization
strips a leading track number and version words (`Remastered`, `2011 Mix`) as **whole words**;
a substring test had folded "Stayin' Alive" into "Stayin".

Version words come in two lists, and which list a word is on decides what the group *is*.
`EDITION_WORDS` (remaster, reissue, deluxe, mono, a bare year) name a different pressing of
the same performance. `PERFORMANCE_WORDS` (live, acoustic, unplugged, instrumental, demo,
remix, karaoke, …) name a different recording. Both are stripped so the rows meet — otherwise
the acoustic version never finds the studio cut and the user never learns the pair exists —
but the performance markers are **remembered**, and a group whose members do not all carry the
same ones is a `variant`:

| `confidence` | what it is | advice |
| --- | --- | --- |
| `exact` | one album across the group | the spares are surplus; `keep` on the best copy only |
| `release` | several albums, same performance — remaster, reissue, single cut | `keep` on every present copy |
| `variant` | performance markers differ — acoustic, live, instrumental, demo, remix | `keep` on every present copy |

`keep` therefore means *do not advise deleting this copy*, and the webview seeds its ticks from
it directly rather than reasoning about `confidence` itself. A missing file is never flagged,
and a group of nothing but missing files flags none.

`quality_score` is **tiered, not weighted**: each tier is worth more than everything below it
can add up to, so one integer carries a lexicographic comparison the UI can still sort by.
On disk (`MISSING_PENALTY`) outranks belonging to an album folder (`ALBUM_FOLDER_WEIGHT`,
1000), which outranks lossless (`LOSSLESS_WEIGHT`, 400), which outranks resolution (≤192) and
measured bitrate (≤120). The album-folder tier is deliberately above every quality signal: a
320 kbps copy whose folder holds the rest of the record beats a stray 24/96 copy of one track,
because re-ripping a hole in an album is the expensive mistake and keeping a slightly worse
file is the cheap one. `reasons[0]` is the tier that decided it. Each member also carries its
measured size and bitrate and a `missing` flag for a row whose file is gone.

`library_delete_duplicate_tracks` takes the paths the user ticked and nothing else. With
`permanent` false — the default — the files go to the Recycle Bin as one undoable batch via
`IFileOperation` (`FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE`, so a file that *cannot* be recycled
fails instead of being destroyed quietly); `true` unlinks them. The `RemoveReport` is per path
— `removed`, `already_gone`, `failed` — and a library row is dropped only for a file the
filesystem confirms is gone, read back after the delete rather than taken from the shell's
word. A file that would not go keeps its row: a row dropped for a file still on disk hides the
track while it goes on taking up the space.

### `set_dsp_settings`

```ts
ipc.setDspSettings(dsp: DspSettings): Promise<void>
```

Replaces the DSP chain's settings: persisted to the settings file, and applied inside the
running stream. No reopen and no flush — the chain lives *inside* the stream, not around it —
and the engine ramps its filter coefficients over about 20 ms so a change arrives smoothly.

The one command on this surface that is sent **while a control is moving**, which shapes both
ends of it. The store (`stores/dsp.svelte.ts`) batches to one send per 50 ms, leading edge
first, so the first movement is immediate and only the stream behind it is throttled; the
handler compares against what is stored and returns early when nothing changed, so a knob
reporting the value it already has costs neither a file write nor a disturbance to the chain.

The payload mirrors `audio::dsp::DspConfig` field for field — see `docs/settings.md` for the
ranges. Every value is clamped on arrival.

ReplayGain's three fields (`replay_gain_mode`, `replay_gain_preamp_db`,
`replay_gain_prevent_clipping`) are settings like the rest, but the gain they produce is
not a setting: it depends on the playing file's tags. The engine therefore reports the
gain actually applied (`replay_gain_db` on the snapshot, null when nothing is applied)
and the declared track/album values ride on the track snapshot; the UI displays both and
computes neither.

### `visualizer_waveform`

```ts
ipc.visualizerWaveform(): Promise<ArrayBuffer>
```

The waveform being heard at this moment: 1024 unsigned bytes of the left channel, then 1024 of the
right, with silence at 128. Empty when nothing is playing.

Engine state is pushed, as one event, and this is asked for. The difference is who needs it. The
event goes to every window whether or not it is drawing anything; a waveform is 2 KB that one
canvas wants, and only on the frames it draws. Asking makes the picture its own throttle: at 30 fps
it is 30 requests a second, paused or hidden it is none, and the engine stops keeping a waveform a
second after the last one. `milkdrop.ts` has one request out at a time, so a slow bridge repeats a
picture rather than building a queue.

It returns `tauri::ipc::Response`, which crosses as bytes rather than as a JSON array of numbers.

## Window modes

The four `window_*` commands are the whole of the webview's reach over the windows. Nothing
in `src/` shows, hides, sizes or positions one; `os::window` does all of it. That is what
keeps the mini window's capability down to `allow-start-dragging` and `allow-close`; the
main window's adds the title-bar buttons (`allow-minimize`, `allow-toggle-maximize`,
`allow-is-maximized`), but neither window can show, hide, size or position itself.

They are **synchronous on purpose**, like `pick_folder` and for the same reason: Tauri runs a
sync handler on the main thread, and Win32 window manipulation belongs on the thread that owns
the window.

`window_enter_mini` is the one exception, and it is the opposite case: it may have to *build*
the mini window, and `WebviewWindowBuilder::build` blocks until the event loop has created the
webview — which on the event loop's own thread is a deadlock, not a wait (wry#583). It is
therefore `#[tauri::command(async)]`: the body stays synchronous, Tauri runs it on a worker.
The tray menu reaches the same switch through `os::window::choose_mini_detached`, which spawns
a thread for it, because a menu handler runs on the main thread and cannot be made `async`.
Moving or resizing a window that already exists has no such problem, so `window_exit_mini`,
`window_quit` and the rest stay sync.

There is deliberately **no** `window_hide_to_tray`. The title bar's close button keeps calling
`window.close()`, which raises `CloseRequested`, which Rust answers — hiding every window or
letting the close through. Hiding from the webview instead would leave Alt+F4 and a close from
the taskbar doing something different, because the webview never sees those.

`window_quit` is the one real-exit path. It goes through `app.exit`, so `RunEvent::Exit` still
runs and the library's write-ahead log is still checkpointed; closing the windows instead would
be caught by the close-to-tray handler and merely hide them.

`tray_available` reports capability *and* outcome — the platform supports a tray icon **and**
one was actually created at startup. The settings screen offers close-to-tray only while it is
true, and the Rust side enforces the same condition regardless of what is stored: a close
button that hides the last window with no icon to bring it back leaves a process the user can
hear and cannot reach. Same rule as `window_effect_status` — report what was granted.

Two further commands exist only in debug builds and are deliberately absent from the table:
`dev_seed_library` and `dev_clear_seeded_library` fill the library with synthetic bench rows
and remove them again (see `library/bench.rs`). Both handlers are `cfg(debug_assertions)`, and
on the frontend they sit on the separate `devIpc` export in `ipc.ts`, which only
`src/lib/bench/` imports — so no release bundle carries them, and a release binary would reject
the calls outright.

`library_scan` starts a scan on a worker thread and returns; the UI follows it by polling
`library_scan_progress` while `running` is true. `ScanProgress` carries the scan's `phase`
(`walking`, `checking`, `reading`, `removing`, then `done`, `cancelled` or `failed`), the folder
and file currently being scanned, counters for folders visited, files written, removed and
unchanged, videos and other files skipped, and unreadable entries, plus the tail of the scan log
(bounded at 240 lines, oldest first, each with a monotonically increasing `seq`). The log and
counters stay readable after the scan ends until the next one starts. While the phase is
`walking`, `files_total` is still growing, so the UI renders the progress bar indeterminate and
reports files *found* rather than a percentage over a moving total.

Asking for a scan while one is running is not refused and not queued unboundedly: the newest
roots replace the remembered ones and the worker runs exactly one follow-up pass when it
finishes, claimed through a single worker slot so two scans never touch the same rows. That is
what lets `library_add_folders` persist a whole batch of folders and scan them once: folders
that name no directory, are already covered by a configured root (case-insensitively, by path
component), are covered by an earlier folder in the same batch, or run past the 64-folder cap
come back in `skipped` with a reason instead of failing the batch. `library_add_folder` is the
single-folder form of the same path, for the Folders view.

The walk itself is recursive over every configured root (subfolders included, depth-capped,
symlinks not followed, hidden-and-system and reserved Windows folders pruned below the root).
Videos are skipped and counted: by extension for the unambiguous ones (`.mkv`, `.mov`, …), and
for `.mp4`/`.m4a` by the container's own track table — a file whose `hdlr` declares a `vide`
track is a video however it is spelled, and an audio-only MP4 stays indexed.

`library_track` is how the player and the now-playing bar get a cover: the engine reports a
path and knows nothing about artwork, so the library is asked for that path's row. It returns
`null` — not an error — for a file the scanner has never seen, which is the normal case for
something played from the Folders view outside every configured music folder. The caller is
guarded on the path, because engine state arrives at ~60 Hz and this must not become a query
per frame.

`library_tracks_by_paths` is the same question asked for a list, and exists for the player's
queue pane. A queue row carries the title, artist and duration Rust copied into it when the list
was played, but not the album or the year — a saved playlist and an imported m3u have no such
columns to copy from — so the pane fetches those two facts by path. One query for the whole queue
rather than one per row: 2000 rows would otherwise be 2000 round trips across the bridge. Paths
are matched `COLLATE NOCASE`, like `library_track`, and an unscanned path is simply absent from
the answer rather than null in it; the caller matches rows back to its own list by path, so the
order is the database's. The query is chunked at 400 paths so a long queue cannot exceed SQLite's
bound-parameter limit.

`library_auto_artwork` backs the art editor's Auto search button. It searches iTunes first (the
artwork URL upgraded to 640×640 — the label-supplied cover, no credentials needed; a Spotify
*API* search would need app secrets this build cannot ship), falling back to MusicBrainz via the
Cover Art Archive at 500px. Candidates are scored on title/artist/album agreement out of 100. A
match counts as confident from 70 (exact title plus artist or album), and only if it is from the
same album when the track names one: the same song is also on compilations with covers of their own.
A confident match is embedded into every track of the album (art-only writes; the loaded file defers
through `PendingTagWrites`), each track's row is repointed at the new key, and `paths` lists the
files. A track with no album tag changes alone. A weaker match writes nothing and returns a preview
key the editor stages like a picked image, embeddable on Save via the `art_key` field of
`library_update_tags`. The last cover found is kept in memory as it was downloaded, so that Save
embeds the original and not the cached thumbnail.

`library_track_tags` and `library_update_tags` back the tag editors. `library_track_tags` reads the
file itself, with any edit still waiting to be written laid over it, so an unscanned file still shows
its real tags. `has_art` means a picture is embedded; an `artwork_id` without it is a picture in the
folder.

`library_update_tags` takes only the fields that were changed. An absent field stays as the file has
it, and an empty text or a null number clears it. The editor shows a reading of the file (a year out
of a full date, several artists on one line), so sending everything back would replace the original
with the reading. A cleared field is also taken out of the file's other tags, such as the ID3v1 block
behind an ID3v2 one, or the next scan would find it there.

The file is written first when it is not loaded — a format that cannot hold a field fails the save
with the database untouched. The new file is built beside the old one and renamed over it, so a crash
or a full disk leaves the song as it was. The library row then follows, with the copies of its title,
artist and cover in playlists, the history and the queue; the frontend re-reads them through
`library.tagsChanged`. Editing the loaded track, or a file another program holds open, defers the
file write to `library::tags::PendingTagWrites` (the result's `deferred` says so). Edits waiting for
one file are merged. The state pump writes them when the track changes, on the same transition as the
lyrics embeds, and the app writes what is left as it closes. A crash before then loses them from the
file, though the library has them. Directory is reported read-only: moving a file is not a tag edit.

`library_embedded_lyrics` / `library_update_embedded_lyrics` back the song-information dialog's
Lyrics tab. The read returns the raw text (embedded tag first, then a `.lrc` sidecar) rather than
a parsed scan, because the editor must round-trip metadata tags and untimed lines that
`parse_lyrics` drops for playback. The write always lands in the embedded tag — starting from
sidecar text copies it in — and defers through `PendingEmbeds` while the file is loaded, with
`deferred` in the result saying so. Text past the readers' 1 MiB bound is rejected.

Import and export ride the same tab: `pick_lyrics_file` (`.lrc`/`.krc`/`.srt`/`.txt`),
`library_read_lyrics_file` (extension-checked, bounded to the same 1 MiB, lossy-decoded like a
sidecar) and `library_write_lyrics_file` to whatever path the save dialog chose. Parsing into
editor rows — LRC, word-timed karaoke LRC, KRC millisecond stamps rewritten as enhanced-LRC word
tags, and SRT cues — is the webview's (`lrc.ts`), because it is presentation over a string the
backend already bounded. An encrypted KRC matches no lyric line and imports as nothing, honestly
reported, rather than as garbage rows. Format detection is content-first on both sides: import
sniffs SRT/KRC/LRC shapes before trusting the file name, and export defaults to `.krc` (converted
back to millisecond stamps) while the rows carry word timings, `.lrc` otherwise — renaming the
export in the save dialog overrides the detection.

`lyrics_scan` is `async` where most handlers are sync: reading and parsing a file belongs on a
worker, not the main thread. It is the lyrics viewer's local backend — embedded tag (USLT,
`©lyr`, `LYRICS`) and/or a `<stem>.lrc` sidecar, per the stored lyrics settings, parsed into
timed or plain lines and bounded (1 MiB read, 5000 lines). No lyrics found is a result with
`source: null`, not an error, so the viewer says so rather than failing. The handler stays
thin: it reads the settings, derives the scan options, and hands the path to `library::lyrics`.

`lyrics_fetch_and_embed` is the online half, called when the local scan finds nothing: LRCLIB
lookup by signature (`/api/get`, ±2 s on duration) with a scored `/api/search` fallback, synced
text preferred, instrumental records treated as answers. It is the one command that writes to a
user's audio files, so it is careful in two specific ways. The match is verified locally (title,
artist, duration) before anything is believed — a wrong lyric embedded in a file is worse than
none. And when the engine snapshot shows that file loaded, the tag write is queued
(`PendingEmbeds`) and flushed by the state pump on the next track change or stop, because
rewriting a header under the streaming decoder would shift the audio it is reading; the lyrics
are returned either way. Network happens only here, in Rust, bounded (512 KiB, 12 s) — the webview
makes no network calls and the CSP is unchanged.

Phase 5 adds the DSP surface (EQ bands, tone, preamp, ReplayGain); phase 6 the queue and
playlist commands above, which replace `player_set_next` and the `player:control` relay.

### Streaming

There is no `stream_play`. A streamed track is a `QueueItem` whose `path` is a stream key, so
`queue_play_list` already plays it, and `stream_album` returns the keys to put there.

All but `stream_open_page` wait on a server and are `async` handlers. `source` is `archive` or `jamendo`.
`StreamPage.total` is null when the source does not say how many there are, as Jamendo does not. `cursor` is null for the first
page and whatever the last page returned after that. `StreamAlbum` carries the uploader's recording
details (`source`, `lineage`, `taper`, `transferer`), each null when the item does not give it.
`recording` is null altogether for Jamendo, which has none.
`stream_artwork` is separate so that the album does not wait for its cover, and returns a thumbnail
key like any other. It is the uploader's full-size cover, and tracks of that album already in the
queue are given it too.

`stream_shelf` is one row of the Discover home page: `today`, `trending`, `netlabels`, `fresh` or
`artists` from the Archive, `popular` or `newest` from Jamendo. The date comes from the webview as `2026-12-22`, being the listener's own. The items of
`artists` have keys that are good for a picture and do not open as albums. `stream_thumbnail` is the
small picture for a tile or a row; `fallback` is tried when `key` has none, which for a concert is the
`artist_key` of its `StreamItem`. The webview asks for four at a time. Both run on blocking threads, so
a page of pictures does not hold up other commands.

`stream_open_page` takes the key of an album or a track and builds the address in Rust: a command that
opened whatever it was given would let a page start any program with a URL scheme.

`jamendo_set_id` tries an ID with one request and stores it only if Jamendo accepts it; null removes it.
`jamendo_status` says whether there is one and what was wrong last. No command returns the ID, and none
takes a client secret. `jamendo_open_portal` opens the site where an ID is made, and takes no address. See
[jamendo.md](jamendo.md#the-id) and [how to get a Jamendo client ID](jamendo-client-id.md).

Commands that read or write a file's tags, cover or lyrics refuse a stream key and say why.

`StreamItem.saved` and `StreamTrack.saved` say what is on disk already. `StreamAlbum.formats` is what
the album can be saved as, best first, and is empty when the source does not allow it. After the source's
own files come those that can be made from its lossless ones, with `convert` set and a size that is a
guess. `stream_conversions` is what this machine can make: always `alac`, and `aac` and `mp3` where
Windows has the encoders.

### Downloads

`download_start` takes an album key. `tracks` is some of its stream keys, or null for all; `format` is
an `id` from `StreamAlbum.formats`, or null for the best of each track, and `convert` goes before it:
`alac`, `aac`, `mp3`, or null for the source's own files. A track with nothing lossless is saved as it
is, whatever `convert` says. It answers once the source has
been asked and the rows are in the list, with how many were `added` and how many `skipped` for being
saved or listed already. `artwork` is the cover the page shows, for the list to show too.

`download_pause` and `download_resume` take null for everything. `download_remove` stops what is running
and takes rows off the list; saved files stay. The webview never names a folder to write to: it can
choose one through `set_streaming_settings`, and `download_open_folder` opens that one only.

A station's live title joins `EngineSnapshot.stream` in 7d.

## Adding a command

Four steps, in this order:

1. **Handler** in `src-tauri/src/commands/`, marked `#[tauri::command]`. It translates the
   request into a message for the owning subsystem and returns. No work inline.
2. **Register** it in `tauri::generate_handler![...]` in `lib.rs`. Forgetting this is the most
   common mistake; the symptom is a runtime "command not found", not a compile error.
3. **Type** it in the `Commands` interface in `src/lib/ipc.ts`, with its args and return shape.
   Fields are `snake_case` — they come straight from serde, and renaming them in TS would mean
   two names for one field.
4. **Method** on the exported `ipc` object, camelCase, one line.

## Handlers stay thin

A handler that contains logic has the logic in the wrong place. The subsystem owns it, which is
also what makes it testable: the test suite exercises `settings::load`, not `get_settings`.

Handlers must not block the UI thread. Anything slow goes to its subsystem's thread and reports
back by event.

## Errors

Return `Serialize` types, or `Result<T, String>`. Not `anyhow::Error` — it is not `Serialize`,
so it cannot cross the bridge. Convert at the boundary with `.map_err(|e| e.to_string())` and
keep `anyhow` internal to the subsystem.

On the TypeScript side, every call can reject with `IpcUnavailableError` when the UI is running
in a plain browser rather than in Tauri. Callers tolerate that one error and log anything else:

```ts
.catch((e) => {
  if (!(e instanceof IpcUnavailableError)) console.error('cmd failed', e);
});
```

A caller that swallows *all* errors hides real backend failures. A caller that logs
`IpcUnavailableError` fills the console during `npm run dev`. Both are wrong; the pattern above
is the one to copy.

## Events

| Event | Payload | Emitted by |
|---|---|---|
| `player:state` | `EngineSnapshot` | the state pump in `lib.rs` |
| `downloads:state` | `DownloadsState` | `stream/download.rs`, through `lib.rs` |
| `window:mini-mode` | `MiniModeId` | `os/window.rs` |

`downloads:state` is sent at most four times a second and only when something changed. It carries the
bytes of the files that are moving and a `revision`; the webview asks for the list again when that goes
up. It is not part of `player:state`, which runs at 60 Hz and has nothing to do with it.

`player:state` is a **broadcast**: every webview receives it, so the mini-player window renders
engine state with nothing added to the backend. Two consequences worth knowing. The pump skips
a snapshot identical to the last one it sent, so a window that has just opened has been told
nothing — the mini window seeds itself with `player_snapshot` on mount, or it would render
empty until something changed. And an emit that fails is logged and carried on rather than
stopping the pump: hidden to the tray there may be no webview listening at that instant, and a
pump that stopped for good would leave the UI frozen on the next reshow, with the music still
playing behind it.

`window:mini-mode` is addressed to the **mini** window, and subscribed only there. Switching
sizes resizes that window rather than rebuilding it, so its document is not reloaded and has
to be told which size it now is; a window built fresh reads the mode from the settings
instead.

There is no `player:control` event any more, and its absence is the point of phase 6's queue.
Previous and Next used to be relayed to the main window because what follows the current track
lived in that webview's stand-in playlist. The queue is Rust-side now, so the tray menu and the
mini player's arrows call the same `queue_next` / `queue_previous` commands as the main
window's transport — restart rule included — and the frontend's `playlist` store is a mirror
that renders what the commands return. The pump completes the loop: on a track change, a loop
or a track ending it applies the transition to the queue and re-arms the engine's hint, so a
hidden app advances indefinitely without a webview. A user pressing Stop and a track ending look
the same from outside, so the engine marks a stop it was told to make (`stopped_by_request`,
which is not serialised). The mark is part of the state and goes with it: when it was a flag kept
on the queue, a Stop pressed while paused was held over and ended a later list early.

Engine state arrives as **one coalesced event at approximately 60 Hz**, not as per-frame IPC and
not as one event per field.

The engine thread publishes state as atomics — an `AtomicU64` frame position and an atomic state
enum. A 60 Hz task samples them and emits a single Tauri event. Per-frame IPC saturates the
bridge and janks the UI; emitting separately for position, state, and format means three
round-trips where one would do.

Nothing is emitted when nothing changed: the pump compares each sample against the last and
skips an identical one. While stopped the bridge is silent; while playing the position advances
every tick, so it emits at the sampling rate and no faster.

On the frontend, subscribe **once at the shell level** and write into the store — `onPlayerState`
in `ipc.ts`, called from `App.svelte`. A listener per component multiplies the same payload by
the number of mounted components and leaks on unmount.

`EngineSnapshot` carries state, position, duration, volume, `bit_perfect`, `bit_perfect_blockers`, `device_rate`,
`device_bits`, `exclusive`, `device_name`, `peak`, `stream`, `advances` and the track together.
They travel as one object on purpose: split across events, the UI would render frames where the position belonged to the
previous track. `device_bits`, `exclusive` and `device_name` are engine-reported facts for
display (the settings status line, the format and device badges); none may be used to derive
`bit_perfect` in TypeScript — that stays whatever the engine computed.

`bit_perfect_blockers` says why `bit_perfect` is false. It is empty when it is true, and also when
nothing is loaded. The frontend has words for each (`blocker.*`) and adds none of its own.

| Reason | Means |
|---|---|
| `lossy_source` | The file is lossy, or lossless in floating point: there are no integers to pass through |
| `exclusive_off` | Shared output, because nothing asked for exclusive |
| `exclusive_refused` | Shared output, because the device refused exclusive for this track |
| `volume` | The level is applied to the samples |
| `dsp` | A stage of the chain is engaged, or still ramping to flat |
| `replay_gain` | The same, for ReplayGain |
| `crossfade` | Two tracks are being added together |
| `rate`, `depth`, `channels` | The device was opened at another one than the file's |

`volume` is the level in force, wherever that is. In bit-perfect mode it is the output device's own,
which `player_set_volume` then turns, and it changes without a command when the Windows volume keys
are used. A muted device is 0.

`advances` counts the times the engine has moved on to the track it was told comes next. The
state pump and the queue mirror read it beside the track's path, because the path does not
change when a song is queued twice in a row, or when one loops.

`device_name` is the device the stream is **actually** open on, taken from the sink rather than
from the settings: an exclusive attempt a device refuses falls back to shared mode, and a
configured device that has been unplugged falls back to the system default. Naming the
configured device would be wrong in exactly the cases a listener opens the badge to understand.

`peak` is the loudest sample on the left and right since the last event, linear, for the player's
level meter. It is measured on what goes to the device, after the chain and the level and before
the encoder clamps it, so above 1.0 means clipping; and it is held back until the listener reaches
it, or the meter would run up to a ring ahead of the sound (`audio/meter.rs`). It is zero unless
something is playing. Only the state pump resets it, through `Engine::sample`: a second reader
doing so would take peaks the pump then never reports, so `player_snapshot` leaves it alone. It
cannot see past the engine — not Windows' own volume, nor other applications in the mixer.

`stream` is null for a local file. For a stream it has `buffered` (how far the track has arrived
without a gap, 0 to 1, refreshed four times a second), `can_seek`, and `failure`: why it stopped, in
words to show, or null. A failed stream is `stopped` with its track still there, which is how the
queue tells it from one that ended, and `player_play` or `player_toggle` tries it again.

`TrackSnapshot` carries `bitrate_kbps` beside the codec, rate and depth: the encoded audio's own
rate as the container declares it, read with the ReplayGain tags when the decoder opens
(`library::tags::playback_facts`), and 0 when it cannot be known. It is deliberately not the
file's size over its duration — that counts ID3 tags and embedded artwork as if they were audio
and reads a 320 kbps MP3 as 326, a number no encoder ever wrote.

## No invoke outside ipc.ts

`src/lib/ipc.ts` is the only place `invoke` appears. Command names and payload shapes exist in
exactly one file, so renaming a command is one edit and a type error rather than a grep.

The same boundary rule applies in the other direction: no audio logic, no filesystem access, and
no network calls anywhere in `src/`. If the UI needs data, it asks Rust for it.
