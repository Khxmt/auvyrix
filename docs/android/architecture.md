# Android architecture

**Design only.** See the [status](README.md). This describes what changes from
[the desktop architecture](../architecture.md); what it does not mention is meant to stay as it is there.

## Shape

```
┌──────────────────── Android System WebView ────────────────────┐
│  Svelte 5: the same components, stores, tokens and skins       │
│  Presentation only. No audio, no files, no network.            │
└───────────────┬────────────────────────────▲───────────────────┘
                │ commands (ipc.ts)          │ player:state, downloads:state
┌───────────────▼────────────────────────────┴───────────────────┐
│  Rust: engine · DSP · queue · library · streaming · settings   │
│  Decides what plays. The only owner of playback state.         │
└──────┬─────────────────────────▲──────────────────────┬────────┘
       │ plugin commands         │ JNI calls            │ cpal
┌──────▼─────────────────────────┴──────────┐   ┌───────▼────────┐
│  Kotlin host plugin                       │   │ AAudio         │
│  media service · session · notification   │   │ (output        │
│  focus · permissions · MediaStore · keys  │   │  callback)     │
└───────────────────────────────────────────┘   └────────────────┘
```

Two rules decide where something goes.

- **Rust decides, Kotlin reports and obeys.** A press on the notification's Next button is reported to
  Rust, which steps the queue. Kotlin holds no queue and no idea of what comes next.
- **Nothing that must work with the screen off may pass through the webview.** Android can destroy the
  activity, and the webview with it, while music plays. This is why the queue being in Rust
  (`src-tauri/src/queue.rs`) matters more here than on Windows.

## Threads

The desktop's three tiers are unchanged, and so is the rule that
[the output callback never blocks](../architecture.md#threading). Android adds one thread to know about.

| Thread | Owns | Must not |
|---|---|---|
| Android main thread | activity, service callbacks, plugin commands | wait. Android reports an app whose main thread stalls as not responding |
| Command workers | Tauri handlers | |
| Engine thread | decoder, DSP, ring producer, the sink | wait for the network, or for Kotlin |
| AAudio callback | ring consumer to device buffer | allocate, lock, or make a system call |
| State pump | samples the engine, moves the queue on, tells the UI and the host | |

[Tauri runs Kotlin plugin commands on the main thread](https://v2.tauri.app/develop/plugins/develop-mobile/).
So a command that reads files or queries MediaStore hands the work to a coroutine, and Rust calls the
plugin from a worker, never from the main thread waiting on itself.

**The pump slows down when nobody is looking.** It wakes about 60 times a second (`SAMPLE_INTERVAL` in
`lib.rs`), which the interface needs and a phone in a pocket pays for. With no visible activity it should run
at about 4 Hz: often enough to notice a track change, since the engine crosses a gapless boundary by itself.
`queue_transition` reads differences between two samples, so it needs a test at the slower rate, with
tracks shorter than a second among them.

## The host plugin

A local plugin crate, proposed at `src-tauri/plugins/host/`, with its Kotlin in `android/`. It is not
written into `src-tauri/gen/android/`, which `tauri android init` generates and may have to generate again.

### Rust to Kotlin

Called with Tauri's mobile plugin API.

| Command | Does |
|---|---|
| `begin_playback` | Starts the service and asks for audio focus. Answers whether playing is allowed |
| `publish_state` | Title, artist, album, cover path, length, position, state, and which controls work |
| `end_playback` | Gives up focus and the wake lock, and lets the service leave the foreground |
| `audio_permission` | Says whether audio can be read, and asks when told to |
| `storage_volumes` | Shared storage and any SD card, for the Folders screen |
| `library_generation` | MediaStore's version and generation, to tell whether a rescan is worth it |
| `request_write`, `request_trash`, `request_delete` | The system's confirmation for files the app does not own |
| `publish_file` | Puts a finished download in the shared Music folder |
| `run_transfers` | Starts the Android job that downloads run under |
| `secret_read`, `secret_write` | Keystore-backed storage for the Jamendo ID |
| `open_url` | Opens an address Rust has built, HTTPS only |

`publish_state` is sent when something changed and not on every tick, by the comparison the pump already
makes for the tray and the media overlay. Media3 works out the position between updates.

### Kotlin to Rust

| Event | Rust does |
|---|---|
| transport: play, pause, next, previous, stop, seek | the same queue and engine helpers the tray uses on Windows |
| focus: lost, lost for now, may duck, regained | [playback.md](playback.md#audio-focus) |
| headphones unplugged | pause |
| output route changed | reopen the stream |
| transfers allowed, transfers must stop | resume or rest the downloads |

These go through JNI straight into Rust. Tauri's `trigger` sends plugin events to JavaScript, and the
webview may not exist when the notification is pressed.

A command from Kotlin arrives on the main thread. It may send to the engine's channel or take the queue's
lock, as the media key handler does today, and nothing slower.

## Lifecycle

```
 app opened ─▶ activity + webview ─▶ Rust setup: settings, library, engine, queue
                    │
              Play pressed ─▶ begin_playback: service in the foreground, focus granted
                    │
              screen off / Home ─▶ activity stopped; the service keeps the process
                    │
        activity destroyed by Android ─▶ webview gone; Rust, engine and queue still running
                    │
              opened again ─▶ new activity and webview ─▶ seeded from player_snapshot
```

- **Rust state belongs to the process.** Engine, queue, library and settings are managed by the Tauri app
  and must not be built twice because an activity was.
- **A new webview has been told nothing.** `App.svelte` already seeds itself with `player_snapshot` on
  mount, because the mini window had the same problem.
- **Tauri 2.13 has an event for the last step.** `RunEvent::ActivityRequested` is raised when the app is
  opened again and
  [a foreground service has kept its process alive](https://v2.tauri.app/blog/tauri-2.13/). The window is then
  attached to the new activity. The repository is on 2.13.1.
- **Exit is not a safe place for work.** `lib.rs` closes the stream cache and checkpoints the database in
  `RunEvent::Exit`. Android ends processes without a word, so both have to happen when the app goes to the
  background too.
- **Swiping the app away** stops it when paused and leaves it playing otherwise, which is the
  [default for a media service](https://developer.android.com/media/media3/session/background-playback).

Whether Tauri's event loop, the managed state and the engine really do survive the activity is the largest
unknown in this design. It is stage [A1](roadmap.md#a1--it-plays-with-the-screen-off), before any screen is
redrawn, because if the answer is no then the shell has to change and not only the layout.

## What has to change in the crate

Found by reading the code on 2026-12-23. None of it has been done.

### The library type

Android loads the app as a shared library, so
[Tauri needs `cdylib`](https://v2.tauri.app/start/migrate/from-tauri-1/) in `crate-type`.
`src-tauri/Cargo.toml` has `rlib` only, on purpose: linking the `cdylib` with MSVC failed on symbols from
`symphonia-core` and `zune-jpeg`, and the comment there says so. Cargo has no per-target `crate-type`.

1. **Try it again first.** Add `cdylib` and build debug and release on Windows with the current compiler.
   The failure belonged to a toolchain and a set of dependencies that have both moved.
2. **If it still fails, split the crate.** The application moves to its own crate, an `rlib`. The one in
   `src-tauri/` becomes a `cdylib` whose contents exist only on mobile. On Windows it then links an almost empty
   DLL with nothing from Symphonia in it, and `main.rs` uses the application crate directly.

Windows must not pay for this. The second is more work, and it is not to be skipped by leaving CI red.

### The Rust version

`Cargo.toml` declares `rust-version = "1.85"`. Tauri raised its own minimum to 1.90
[in 2.12](https://v2.tauri.app/blog/tauri-2.12/) and to 1.92 [in 2.13](https://v2.tauri.app/blog/tauri-2.13/).
So the declared version is already wrong for the desktop build, and the README and CONTRIBUTING repeat it.
That is a fix of its own and does not wait for Android.

### `lib.rs`

- `run` gets `#[cfg_attr(mobile, tauri::mobile_entry_point)]`.
- Behind `cfg(desktop)`: the single-instance plugin, the tray, window effects, `on_window_event`, the
  close-to-tray branch of `ExitRequested`, the mini window commands, and reading `argv`.
- `tauri-plugin-single-instance` and Tauri's `tray-icon` feature become desktop-only dependencies.
- Logging goes to `logcat`. The rule that the HTTP client's lines are dropped stays, because they hold the
  listener's Jamendo ID.

### Capabilities

`capabilities/default.json` grants window dragging, minimise, maximise and close. It is limited to desktop
platforms, and a `mobile.json` grants the core set and the host plugin.

## Module by module

"As is" means nothing in it was seen that needs Windows. It has not been compiled for Android.

| Module | On Android |
|---|---|
| `audio/engine.rs` | As is, plus reopening when the route changes. Its non-Windows branch already uses the shared sink |
| `audio/ring.rs`, `decoder.rs`, `resample.rs`, `meter.rs`, `scope.rs`, `dsp/` | As is |
| `audio/output/shared.rs` | As is for opening. Its error callback only logs, which is [not enough here](playback.md#when-the-output-goes-away) |
| `audio/output/exclusive.rs` | Not compiled. Already `cfg(windows)` |
| `audio/output/file.rs`, `alloc_audit.rs` | As is. Tests run on the development machine |
| `queue.rs` | As is |
| `settings.rs` | As is. A few defaults differ, [below](#settings) |
| `library/db.rs`, `artwork.rs`, `lyrics.rs` | As is. Paths compare without case, as shared storage does; to be confirmed on an SD card |
| `library/scanner.rs`, `mod.rs` | Walk by path. `folder_places` needs volumes from the host, since there are no drives and `HOME` may not be set |
| `library/tags.rs` | Reading as is. Writing needs [permission for each file](library-and-streaming.md#writing-to-files) |
| `library/watcher.rs` | To be tried. MediaStore's change notice is the fallback |
| `stream/` | As is, except the two rows below |
| `stream/transfer.rs` | `free_disk_bytes` answers `None` off Windows, and `has_room` reads that as yes. Android needs a real answer |
| `stream/convert/` | ALAC as is. `encoder.rs` already says it can make nothing off Windows, and the menu follows |
| `os/credentials.rs` | Off Windows it reads nothing and refuses to write. Keystore, through the host |
| `os/media.rs` | The media session. `now_playing` is reused |
| `os/open.rs` | `audio_paths` for `argv` is not used. A file opened from another app comes as an intent |
| `os/picker.rs` | Off Windows it reports an error and the buttons hide. The system picker, through the host |
| `os/recycle.rs` | Off Windows every path fails, honestly. MediaStore's trash |
| `os/effects.rs`, `tray.rs`, `window.rs` | Not compiled |
| `commands/` | As is, less the window commands |

### Settings

The file, its shape and its versioning do not change. On Android these differ:

| Setting | On Android | Why |
|---|---|---|
| Playback level | 100%, with the knob hidden | The phone's volume keys are the volume. Two in series only lose resolution |
| `ui.transparency` | not shown | Nothing is behind the window |
| `audio.exclusive`, `audio.device_id` | not shown | Android routes audio, and the listener chooses the output there |
| `window.*` | not shown | No tray and no mini window |
| `lyrics.embed_fetched` | off | It would raise a confirmation for every song |
| `streaming.cache_limit_mb` | 512, not 2048 | A phone's storage |
| `library.folders` | the shared `Music` folder | |

Hidden settings keep their stored values, so one file format serves both.

## Testing

The Rust suite goes on running on Windows, with the null test and the allocation audit as they are. What it
cannot show is listed with each stage in the [roadmap](roadmap.md): anything about routes, focus, the service
or a locked screen needs a phone, and is reported as untested until somebody has held one.
