---
name: auvyrix-tester
description: Write, run, and diagnose Auvyrix tests — cargo unit/integration tests, the null test for sample-exactness, the allocation audit around the audio callback, DSP coefficient tests, svelte-check, and local CI parity. Use when adding tests for new code, when a test or CI job fails, when asked whether a change is covered, or when verifying playback correctness without listening hardware. Knows what can be tested headlessly and what genuinely needs a device.
---

# Auvyrix tester

Two commands cover nearly everything:

```sh
npm run check                                                           # Svelte + TypeScript
cargo test --manifest-path src-tauri/Cargo.toml --all-targets           # Rust
```

CI (`.github/workflows/ci.yml`) runs, on `windows-latest` with `RUSTFLAGS: -D warnings`:
`npm ci`, `npm run check`, `npm run build`, and `cargo fmt --check`, `cargo clippy
-D warnings`, `cargo test --all-targets`. Reproduce a CI failure locally with exactly
those commands before changing anything — a clippy or fmt failure is a CI failure.

Run a single test: `cargo test --manifest-path src-tauri/Cargo.toml <name> -- --nocapture`.

## The two tests that carry the weight

### Null test — proves sample-exactness in CI, with no hardware

`audio/output/file.rs` (phase 2) is a WAV-writing `AudioSink`. It goes through the **same
code path** a real device would. With the DSP chain bypassed, the written output must hash
identically to the decoded source. That is what makes "bit-perfect" a testable claim rather
than a marketing line.

When adding anything to the signal path, extend the null test: bypassed must still round-trip
byte-identically. A new DSP stage that isn't in the bypass check will show up here as a hash
mismatch — that is the test doing its job, not a test to loosen.

### Allocation audit — proves the callback is real-time safe

A harness installs a **panicking global allocator** for the duration of the output callback.
Any allocation there fails the test instead of shipping a dropout to a user.

Keep it installed and not `#[ignore]`d. If it fires, the fix is to hoist the allocation to
the engine thread, never to disable the harness. Note it catches allocation only — locks,
syscalls and `tracing` calls on the callback still need the review in auvyrix-audit.

## What to test, by area

**Ring buffer** (`audio/ring.rs`) — the existing suite is the model: capacity rounding,
round-trip, write capped at capacity (must not overwrite unread data), read capped at
available, wrap-around ordering, `read_full` padding with silence not stale data, `skip`,
and a two-thread `survives_many_wraps_across_threads` run asserting samples arrive in order
with no gaps. Any ordering change needs the threaded test re-run; it is the one that catches
a wrong `Ordering`.

**Formats** (`audio/output/mod.rs`) — `frame_bytes` per channel count and width (I24 is
padded to 4 bytes, not packed into 3), `bits()` reporting significant not storage bits, and
`is_integer()` excluding `F32`.

**DSP** (phase 5) — compare biquad magnitude response against analytic RBJ values at the
band centres; assert coefficient interpolation over ~20 ms is monotonic and click-free;
assert bypass is exactly identity. Property-test gain staging for no clipping at plus/minus
12 dB with the preamp engaged.

**Decoder** — round-trip a tiny generated WAV/FLAC fixture; assert gapless pre-decode
produces no sample gap at the boundary. Keep fixtures tiny and generated in-test where
possible; do not commit copyrighted audio.

**Library** (phase 3) — scanner dedups on rescan, FTS5 search returns expected hits,
migrations apply forward from an empty DB. Use a temp dir and an in-memory or temp SQLite
file, never the user's real library.

**Streaming** (phase 7) — parse fixtures of real-world-ugly RSS and Subsonic responses from
local files. No test may hit the network; CI has no guarantee of one, and flaky network
tests get disabled, which means untested.

**Commands** — handlers are thin by design, so test the subsystem they delegate to. If a
handler has logic worth testing, that logic is in the wrong place.

## Frontend

`npm run check` is the gate: `svelte-check` plus `tsc` under `strict`, `noUnusedLocals`,
`noUncheckedIndexedAccess`. There is no JS test runner configured — don't add one as a side
effect of another change; propose it on its own.

Pure functions are the testable surface (`formatTime` in `player.svelte.ts`, rune-class
derivations). If a UI behaviour needs verification in the real app, run it and look:
`npm run tauri dev`, or `npm run dev` in a plain browser for pure-UI work — outside Tauri,
`ipc` calls reject with `IpcUnavailableError` by design and the UI must still render.

## What needs real hardware

Be honest about the boundary — say which side a claim falls on:

- **Headless, in CI:** ring correctness, format maths, DSP response, decode, null test,
  allocation audit, library, parsing.
- **Needs a device:** exclusive-mode acquisition and `IsFormatSupported` negotiation against
  a real endpoint, automatic sample-rate switching, the bit-perfect badge lighting on real
  hardware, media keys and SMTC, device hot-plug.

Never report a hardware-dependent behaviour as verified because the headless tests passed.
Phase 2 is done when the null test passes **and** the badge lights on real hardware — those
are two separate claims.

## Reporting results

Paste the failing output rather than summarizing it. If a test was skipped, say so. If a
change is untested because it needs a device, say that explicitly rather than implying
coverage.
