---
name: auvyrix-backend
description: Build or change the Auvyrix Rust side under src-tauri/ — audio engine, output backends, DSP, decoder, ring buffer, library/SQLite, streaming sources, OS integration, and Tauri command handlers. Use when touching anything in src-tauri/src/, adding a #[tauri::command], changing Cargo.toml or tauri.conf.json or capabilities, working on WASAPI/exclusive mode/bit-perfect output, or anything that runs on or near the audio callback. Not for Svelte/TS in src/ — use auvyrix-frontend for that.
---

# Auvyrix backend

Rust + Tauri 2 on Windows. The Rust side owns everything real-time or I/O bound: audio
engine, media library, streaming sources. Edition 2021, MSRV 1.85, `max_width = 100`.

## The hard rule

**The output callback must never block.** Code that runs on the output callback may not:

- **allocate** — no `Vec::push`, no `format!`, no `Box`, no collection growth, no `to_string`
- **lock** — no `Mutex`, no `RwLock`, no `parking_lot` guard; use the ring or atomics
- **syscall** — no file or network I/O, **no logging** (`tracing` allocates and can block)

Allocate everything up front on the engine thread. A heap allocation inside a WASAPI
exclusive render callback can stall past the device period and underrun the DAC — the
listener hears a click. The callback does one thing: read the ring and copy.

A test harness installs a panicking global allocator around the callback. If your change
allocates there the suite fails. **Do not disable or weaken that harness.**

## Threading

| Tier | Owns | May allocate? |
|---|---|---|
| Command thread | Tauri IPC handlers | yes |
| Engine thread | decoder, DSP chain, ring producer | yes, up front |
| Output callback | ring consumer → device buffer | **never** |

Commands travel to the engine on a `crossbeam-channel`. State travels back as **atomics**
(an `AtomicU64` frame position, an atomic state enum) which a 60 Hz task samples and emits
as **one coalesced Tauri event**. Never emit per-frame events — it saturates the bridge and
janks the UI.

## Module map

```
src-tauri/src/
  main.rs        thin: calls auvyrix_lib::run()
  lib.rs         tracing init (AUVYRIX_LOG env filter) + tauri::Builder
  audio/
    ring.rs      lock-free SPSC buffer                      [exists]
    output/
      mod.rs     AudioSink trait, SampleFormat, StreamFormat, DeviceInfo, SinkError
      shared.rs  cpal → WASAPI shared, the default backend   [exists]
      exclusive.rs  event-driven WASAPI exclusive            (phase 2)
      file.rs    WAV writer, tests only                      (phase 2)
    engine.rs    playback state machine; owns the engine thread
    decoder.rs   Symphonia wrapper; gapless pre-decode of next track
    dsp/         biquad, eq, tone, preamp, limiter, replaygain, crossfade, resample, balance
    spectrum.rs  FFT taps for the visualiser
  library/       db (SQLite+FTS5), scanner, tags, artwork, watcher
  stream/        radio, podcast, subsonic, dlna — one StreamSource trait
  queue.rs       play queue, shuffle, repeat, m3u/pls
  os/            SMTC now-playing, media keys, tray
  commands/      Tauri IPC surface — thin handlers only
```

Build in roadmap phase order (`docs/roadmap.md`); each phase ends with something that runs.

## The ring buffer

`audio::ring` is the only thing between the engine thread and the callback. Its soundness
rests on two invariants — preserve them in any change:

- Exactly one thread owns the `Producer`, exactly one owns the `Consumer`. Both are `Send`
  and deliberately **not** `Sync` (enforced by `PhantomData<UnsafeCell<()>>`). Do not add
  `Clone`, do not wrap a handle in an `Arc` to share it.
- Indices are free-running counters masked on access, so full and empty are unambiguous.
  Use `wrapping_add`/`wrapping_sub`; do not pre-wrap.
- Memory ordering: producer `Release`s the tail after writing, consumer `Acquire`s it;
  consumer `Release`s the head after reading. Every `unsafe` block carries a `// SAFETY:`
  comment explaining the partition — keep them accurate if you touch the code.

On the callback use `read_full`, which pads an underrun with silence. Silence is correct on
underrun; stale samples are not.

## Output backends

Every backend implements `AudioSink`. `AudioSink` is deliberately **not** `Send`: on Windows
a cpal stream owns COM state bound to its creating thread, so a sink is opened, used and
dropped on the engine thread. Device *enumeration* (`list_devices`) returns plain data and is
callable from any thread.

`can_be_bit_perfect()` is a property of the backend, not a claim about the current stream.
Report bit-perfect **active** only when all three hold:

1. Exclusive mode is engaged.
2. The DSP chain is fully bypassed — EQ, tone, ReplayGain, balance and resampling all off.
3. `IsFormatSupported` accepted the source's exact sample rate and bit depth.

Then samples travel an integer path (i16/i24/i32) with no float round-trip. `F32` can never
be bit-perfect. Exclusive mode alone does not imply bit-perfect and Auvyrix must not claim
it does. `cpal` cannot do exclusive mode, so the exclusive backend talks to the `wasapi`
crate directly, behind `#[cfg(windows)]`.

Shared mode negotiates: the mixer dictates the rate, so `start()` returns the format
actually opened and the engine resamples to match. Report the format you actually opened,
not the device's preferred one.

## Tauri commands

Handlers in `commands/` stay thin: translate a request into a message for the owning
subsystem and return. Never block the UI thread, never do work inline.

Adding one:

1. Write the handler with `#[tauri::command]`; return `Serialize` types or
   `Result<T, String>` (serialize errors — `anyhow::Error` is not `Serialize`).
2. Register it in `tauri::generate_handler![...]` in `lib.rs`.
3. Add the matching entry to `src/lib/ipc.ts` (see auvyrix-frontend).

Any new window/filesystem/shell permission goes in `src-tauri/capabilities/default.json`,
narrowest scope that works. CSP lives in `tauri.conf.json` — do not widen it to make
something work; fix the resource instead.

## Errors and logging

`thiserror` for typed library errors (`SinkError`), `anyhow` at the application edges.
`tracing` for logs, filtered by `AUVYRIX_LOG`. Logging is free on the command and engine
threads and **forbidden** on the callback.

## Before you push

```sh
cargo fmt   --manifest-path src-tauri/Cargo.toml --all
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test  --manifest-path src-tauri/Cargo.toml --all-targets
```

CI runs these on windows-latest with `RUSTFLAGS: -D warnings`. Clippy must be clean — fix
the lint rather than `#[allow]`-ing it, unless the allow carries a comment saying why.

First build is 15–30 minutes (the `windows` crate, plus `opt-level = 3` for dependencies
even in debug so decoding runs in real time while developing). Don't "fix" the dev profile's
optimization settings — playback stutters without them.
