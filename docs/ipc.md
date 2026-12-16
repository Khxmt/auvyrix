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
[`architecture.md`](architecture.md) for the three conditions.

## Command surface

| Command | Args | Returns | Owner |
|---|---|---|---|
| `app_info` | – | `AppInfo` | `commands/mod.rs` |
| `get_settings` | – | `Settings` | `settings.rs` |
| `set_ui_settings` | `ui: UiSettings` | `Result<WindowEffectStatus, String>` | `settings.rs` |
| `window_effect_status` | – | `WindowEffectStatus` | `os/effects.rs` |
| `set_audio_settings` | `audio: AudioSettings` | `Result<(), String>` | `settings.rs` + engine |
| `set_last_folder` | `path: String` | `Result<(), String>` | `settings.rs` |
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
| `list_output_devices` | – | `Result<Vec<DeviceInfo>, String>` | `audio/output` |
| `library_stats` | – | `Result<LibraryStats, String>` | `library/db.rs` |
| `library_scan` | – | `Result<(), String>` | `library/scanner.rs` |
| `library_scan_progress` | – | `ScanProgress` | `library/scanner.rs` |
| `library_cancel_scan` | – | – | `library/scanner.rs` |
| `library_add_folder` | `path: String` | `Result<Vec<String>, String>` | `settings.rs` + library |
| `library_remove_folder` | `path: String` | `Result<Vec<String>, String>` | `settings.rs` + library |
| `library_albums` | `limit`, `offset` | `Result<Vec<Album>, String>` | `library/db.rs` |
| `library_artists` | `limit`, `offset` | `Result<Vec<NamedGroup>, String>` | `library/db.rs` |
| `library_genres` | `limit`, `offset` | `Result<Vec<NamedGroup>, String>` | `library/db.rs` |
| `library_tracks` | `sort`, `desc`, `limit`, `offset` | `Result<Vec<Track>, String>` | `library/db.rs` (`TrackSort`) |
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

Library reads are paged: `limit` is clamped to 2000 rows (`MAX_ROWS`), because nothing in the UI
needs a 50k-row payload and serialising one would jank the bridge — with two exceptions that
exist because of how the queries resume. The aggregate browse lists (`library_albums`,
`library_artists`, `library_genres`) clamp to 20,000 (`MAX_GROUP_ROWS`), because `GROUP BY`
cannot resume at an offset, so they are fetched whole in one request. And `library_tracks` —
the Songs screen, every track in the library — really does page by `limit`/`offset`, because it
is not an aggregate and an offset resumes it exactly; `sort` names one of `db::TrackSort`'s five
orders (`title`, `artist`, `album`, `added`, `duration`) and an unknown sort is an error rather
than a silent fall back to the default.

`library_random_tracks` takes no `offset` at all, which is the third way a read can relate to
paging. It is what "shuffle category" plays: a run drawn at random from the whole library. A
random order has no page two — an offset would re-roll the order and hand back rows the first
page already showed — so it is one bounded request clamped to the same `MAX_ROWS`. Two thousand
tracks is several days of music, which is longer than a sitting.

`player_set_next` is a hint for the
gapless transition, not a queue — the engine pre-opens that file's decoder and forgets it at
the boundary. The real queue is phase 6.

Two further commands exist only in debug builds and are deliberately absent from the table:
`dev_seed_library` and `dev_clear_seeded_library` fill the library with synthetic bench rows
and remove them again (see `library/bench.rs`). Both handlers are `cfg(debug_assertions)`, and
on the frontend they sit on the separate `devIpc` export in `ipc.ts`, which only
`src/lib/bench/` imports — so no release bundle carries them, and a release binary would reject
the calls outright.

`library_scan` starts a scan on a worker thread and returns; the UI follows it by polling
`library_scan_progress` while `running` is true. A second scan is refused rather than queued,
so a double-click on Rescan gets one scan and a clear error.

`library_track` is how the player and the now-playing bar get a cover: the engine reports a
path and knows nothing about artwork, so the library is asked for that path's row. It returns
`null` — not an error — for a file the scanner has never seen, which is the normal case for
something played from the Folders view outside every configured music folder. The caller is
guarded on the path, because engine state arrives at ~60 Hz and this must not become a query
per frame.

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
