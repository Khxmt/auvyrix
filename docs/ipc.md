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
| `window_effect_status` | – | `WindowEffectStatus` | `os/effects.rs` |
| `set_audio_settings` | `audio: AudioSettings` | `Result<(), String>` | `settings.rs` + engine |
| `set_last_folder` | `path: String` | `Result<(), String>` | `settings.rs` |
| `set_window_settings` | `window: WindowSettings` | `Result<(), String>` | `settings.rs` |
| `window_enter_mini` | `mode: MiniModeId` | `Result<(), String>` | `os/window.rs` |
| `window_exit_mini` | – | `Result<(), String>` | `os/window.rs` |
| `window_quit` | – | – | `os/window.rs` |
| `tray_available` | – | `bool` | `os/tray.rs` |
| `player_relay` | `action: PlayerControl` | – | `lib.rs` |
| `player_load` | `path: String`, `play: Option<bool>` | `Result<(), String>` | `audio/engine.rs` |
| `player_play` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_pause` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_toggle` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_stop` | – | `Result<(), String>` | `audio/engine.rs` |
| `player_seek` | `seconds: f64` | `Result<(), String>` | `audio/engine.rs` |
| `player_set_volume` | `volume: f32` | `Result<(), String>` | `audio/engine.rs` |
| `player_set_next` | `path: Option<String>` | `Result<(), String>` | `audio/engine.rs` |
| `player_snapshot` | – | `EngineSnapshot` | `audio/engine.rs` |
| `list_folder` | `path: String` | `Result<FolderListing, String>` | `library/mod.rs` |
| `list_folder_places` | – | `Vec<FolderPlace>` | `library/mod.rs` |
| `pick_folder` | `start` | `Result<Option<String>, String>` | `os/picker.rs` |
| `folder_picker_available` | – | `bool` | `os/picker.rs` |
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
| `library_tracks` | `sort`, `desc`, `genre`, `quality`, `limit`, `offset` | `Result<Vec<Track>, String>` | `library/db.rs` (`TrackSort`, `TrackFilter`) |
| `library_random_tracks` | `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_album_tracks` | `album`, `artist`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_artist_albums` | `artist: String`, `limit` | `Result<Vec<Album>, String>` | `library/db.rs` |
| `library_artist_tracks` | `artist`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_genre_tracks` | `genre`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_track` | `path: String` | `Result<Option<Track>, String>` | `library/db.rs` |
| `library_folder_tracks` | `folder`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_folder_indexed` | `folder: String` | `Result<bool, String>` | `library/db.rs` |
| `library_search` | `query`, `limit` | `Result<Vec<Track>, String>` | `library/db.rs` |
| `library_artwork_path` | `key: String`, `large` | `Option<String>` | `library/artwork.rs` |
| `set_lyrics_settings` | `lyrics: LyricsSettings` | `Result<(), String>` | `settings.rs` |
| `set_streaming_settings` | `streaming: StreamingSettings` | `Result<(), String>` | `settings.rs` |
| `lyrics_scan` | `path: String` | `LyricsResult` | `library/lyrics.rs` |
| `lyrics_fetch_and_embed` | `path: String` | `LyricsFetchOutcome` | `library/lyrics.rs` + engine snapshot |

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
recorded bit depth and sample rate rather than from a list of codec names. An unknown band is
an error on the same grounds as an unknown sort: a screen that silently showed everything
while saying it was filtered is worse than one that reports a failure.

`library_random_tracks` takes no `offset` at all, which is the third way a read can relate to
paging. It is what "shuffle category" plays: a run drawn at random from the whole library. A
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

`player_set_next` is a hint for the
gapless transition, not a queue — the engine pre-opens that file's decoder and forgets it at
the boundary. The real queue is phase 6.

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

Phase 5 adds the DSP surface (EQ bands, tone, preamp, ReplayGain), phase 6 the queue and
playlist commands that replace `player_set_next`.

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
| `player:control` | `PlayerControl` | the tray menu and `player_relay` |
| `window:mini-mode` | `MiniModeId` | `os/window.rs` |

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

`player:control` is the opposite — addressed to **one** window, `main`, and subscribed only
there. It carries `previous` or `next` from the tray menu or from the mini player's arrows.
Play, pause, seek and volume are not on it: those go straight to the engine, which knows what
they mean. What follows the current track does not live in the engine — it is the frontend's
stand-in playlist (`src/lib/stores/playlist.svelte.ts`) — and each webview has its own copy of
that store, of which only the main window's holds the list being listened to. Broadcast, the
mini player would advance a second, empty playlist and the track would move twice. Phase 6's
queue is what moves the answer into Rust and makes this event unnecessary.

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

`EngineSnapshot` carries state, position, duration, volume, `bit_perfect`, `device_rate`,
`device_bits`, `exclusive` and the track together. They travel as one object on purpose: split
across events, the UI would render frames where the position belonged to the previous track.
`device_bits` and `exclusive` are engine-reported facts for display (the settings status line,
the badge tooltip); neither may be used to derive `bit_perfect` in TypeScript — that stays
whatever the engine computed.

## No invoke outside ipc.ts

`src/lib/ipc.ts` is the only place `invoke` appears. Command names and payload shapes exist in
exactly one file, so renaming a command is one edit and a type error rather than a grep.

The same boundary rule applies in the other direction: no audio logic, no filesystem access, and
no network calls anywhere in `src/`. If the UI needs data, it asks Rust for it.
