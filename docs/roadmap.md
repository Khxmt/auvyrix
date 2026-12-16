# Auvyrix roadmap

Each phase ends with something that runs. Nothing is merged half-wired.

## Phase 0 — Scaffold ✅

Tauri 2 + Svelte 5 project, design token system, app shell (custom titlebar, nav rail,
now-playing bar), original icon set with a reproducible generator, GPL-3.0 licensing, CI.

Settings persistence in Rust (`settings.rs`, atomic writes, defaults on a corrupt file) and the
settings screen with a working Appearance section: three skins, theme, density, and a motion
preference. See [ui-skins.md](ui-skins.md) and [settings.md](settings.md).

## Phase 1 — Engine core ✅

- `AudioSink` trait and device enumeration
- WASAPI shared backend via cpal
- Symphonia decode (FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis)
- Lock-free SPSC ring buffer
- Engine thread + command channel + atomic state readback
- play / pause / seek / stop, volume
- Linear resampler for the shared-mode path, bypassed at unit ratio
- One coalesced `player:state` event at ~60 Hz
- A Folders view that lists one directory and plays from it

*Done when:* a FLAC plays start to finish with working transport. **Met** — verified on
real hardware for FLAC, MP3 and AAC, with pause and seek.

Carried, and deliberately not done here: tags (phase 3 — titles come from file names and
artist/album are blank, not guessed), artwork (phase 3), a real queue with shuffle and repeat
(phase 6 — next/previous walk the listed folder and nothing more), and gapless (phase 2). The
resampler is linear and audibly imperfect on large ratios; phase 5 replaces it.

## Phase 2 — Exclusive output and bit-perfect ✅

- Event-driven WASAPI exclusive backend
- Device format negotiation via `IsFormatSupported`
- Integer pass-through path (i16/i24/i32), no float round-trip
- Automatic sample-rate switching between tracks
- Gapless pre-decode of the next track
- Settings screen — the Audio section is added to the screen built in phase 0: device picker,
  exclusive toggle, buffer size

*Done when:* the null test passes and the bit-perfect badge lights on real hardware. **Met.**

Headless: the null test renders i16/i24/i32 sources through the full engine path and hashes
identically to the source, gapless crosses a track boundary with no sample gap, a rate change
reopens the stream rather than stopping, and `bit_perfect_active` is asserted against each of
its three conditions independently. The Audio section drives real settings — device, exclusive
toggle, buffer size — and the status line reports what the engine actually opened.

Hardware (2026-12-16, this machine's default endpoint, Headphones (ERAZER X5)): an
`IsFormatSupported` probe accepted only 48 kHz/16-bit stereo of the rates and depths tried
(44.1/96/192 kHz at every depth, and 48 kHz at 24/32-bit, were all rejected). The env-gated
tests then verified the rest on that endpoint: a 48/16 source loaded paused reports
`exclusive = true`, `bit_perfect = true` at 48 kHz/16-bit; a 44.1/16 source — rejected at every
depth — falls back to shared playback facts (`exclusive = false`, `bit_perfect = false`) rather
than playing silence; and a quiet sine actually plays, advances position, and pauses through
the exclusive path. Run them with `AUVYRIX_EXCLUSIVE_PROBE=1` / `AUVYRIX_EXCLUSIVE_TEST=1`.

The caveat is scope, not status: one endpoint, one accepted format. Other DACs, rates, and
depths go through the same negotiation and rendering code, but they are not individually
verified, and a given machine's answer is whatever its driver tells `IsFormatSupported`.

## Phase 3 — Library ✅

- SQLite schema and migrations
- Parallel scanner (walkdir + rayon), batched transactional inserts
- Tag reading via lofty; embedded and folder artwork
- Thumbnail cache keyed by content hash
- FTS5 search
- Incremental rescan on filesystem change

*Done when:* a 10k-file tree scans, dedups on rescan, and searches instantly. **Met**, and
measured rather than asserted: `a_ten_thousand_file_tree_scans_and_rescans` builds a 10k-file
tree and scans it in 2.6 s, rescans it in 0.8 s writing nothing at all, and answers a search in
0.7 ms. It is `#[ignore]`d because it writes 10000 files, so it does not run in the default
suite — run it explicitly:

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib \
  a_ten_thousand_file_tree_scans_and_rescans -- --ignored --nocapture
```

Artwork is capped before decode, not after: a 70000x70000 PNG unpacks to 19 GB from a 60 KB
file, so the decoder's dimension and allocation limits do the work the byte check cannot.
Thumbnail keys are hashes of the picture bytes, so one cover shared by twelve tracks is one
cached file, and a key arriving from the webview is validated as bare hex before it is joined
to a path.

## Phase 4 — Player and library UI

- Player screen: blurred art backdrop, drag-to-change-track art pager, seek, transport
- Library views: albums, artists, genres, folders
- Virtualized lists with alphabet fast-scroller
- Shared-element transition from list row into the player

*Done when:* a 50k-track library scrolls at 60 fps.

**Half met, and the half that is met was measured rather than asserted.** Every bullet exists
and the gates are green — `npm run check` is clean and the Rust suite passes 152 tests. The
"done when" is a frame-rate claim, and the frame rate is still **not** measured: that needs a
window, and no frame graph has been watched. The phase stays unticked until one is.

What *is* measured is the half underneath it. There was no 50k-track library on the machine
this was written on, so `library/bench.rs` builds one: 50k rows through the same
`db::upsert_batch` the scanner uses, one distinct cover per album through the same
`artwork::cache_thumbnail`. It is debug-only, every row sits under a sentinel root so `clear`
can remove exactly what it wrote, and the `bench` feature makes it available to a release
build so the timings are the ones a user would see. Run it:

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib   fifty_thousand -- --ignored --nocapture
```

That measurement found the browse screens were **query** limited long before they were frame
limited, and found a correctness bug on the way. At 50k tracks the album grid's first page
took 178 ms, and `library.svelte.ts` paged the list at 1000 rows — but `GROUP BY` cannot
resume at an offset, so each of the five pages re-grouped all 50k rows. Opening Albums cost
roughly five scans.

The cause was a collation mismatch: `GROUP BY` was binary while `ORDER BY` was `COLLATE
NOCASE`, so no index could serve both and SQLite sorted every row through a temp B-tree. Three
things fixed it, and the same change fixed the bug:

- **Grouping and ordering now agree**, both `COLLATE NOCASE`, with v2 indexes carrying the same
  expressions. Case-variant tags therefore **merge**: a library holding both `Dummy` and
  `DUMMY` shows one album of three tracks rather than two tiles. That is deliberate — the same
  record ripped twice by different software is one record.
- **The grouping expression is spelled out** rather than referred to by the `artist` output
  alias. An index matches an expression as written; through the alias SQLite still built the
  temp B-tree. This one change took the album page from 259 ms to 28 ms.
- **Aggregate lists are fetched in one request**, not paged. `MAX_GROUP_ROWS` is their own cap.

The bug: every drill-down filtered with binary `=`, while `artists` and `genres` already
grouped `COLLATE NOCASE`. A library tagged both `Björk` and `BJÖRK` showed one artist row
counting every track, then opened on only the tracks matching one casing — the row promised
more than the screen delivered. `COUNT(DISTINCT album)` miscounted the same way. Filters now
match in the collation their grouping used, and three tests pin it.

Measured at 50k tracks / 4167 albums / 1042 artists. The release column is what a user sees;
run it with `--release --features bench`, which is the reason that feature exists.

| Query | Before (debug) | After (debug) | After (release) |
|---|---|---|---|
| albums, first page | 178.2 ms | 28.1 ms | **24.2 ms** |
| artists, first page | 128.9 ms | 62.0 ms | 49.5 ms |
| genres, first page | 118.0 ms | 72.6 ms | 52.3 ms |
| stats | 95.4 ms | 82.4 ms | 70.8 ms |
| search (FTS5) | 0.9 ms | 0.9 ms | 0.7 ms |
| album tracks | 0.2 ms | 0.2 ms | 0.2 ms |

Debug and release are close because the slow part was never Rust: `[profile.dev.package."*"]
opt-level = 3` means the bundled SQLite is compiled optimized even in a debug build. That is
why the debug figures above are quoted at all rather than dismissed as an artifact.

Artists, genres and stats still build a temp B-tree for `COUNT(DISTINCT)`, which is inherent to
the aggregate rather than a missing index. They run once per browse, not once per frame.

To measure the frame rate: `npm run tauri dev`, open the `bench` panel at the bottom right,
seed 50k, then press Measure on Albums and Artists. It drives the list at 600, 2000 and
6000 px/s and reports p50/p95/p99, worst frame and dropped frames. It records
`requestAnimationFrame` intervals, which is main-thread frame delivery — the right target,
since the risk is Svelte re-rendering rows and artwork crossing the bridge — but it is not a
compositor measurement, so a clean result means the main thread kept up, not that no frame was
ever late anywhere.

What is built:

- **Albums, Artists and Genres**, each virtualized: a window of rows plus overscan, a spacer
  carrying the full height so the scrollbar is honest, and the window moved with `transform`
  rather than `top`. Folders stays the unindexed directory browse it was in phase 1.
- **The alphabet fast-scroller**, built from the browse list's own order — SQLite returns it
  sorted `COLLATE NOCASE`, so the stops are one pass over the keys. Only letters that have rows
  are offered; a strip that lets you press `Q` on a library with no Q is a strip that lies.
  Anything not starting with an ASCII letter files under `#`, which is a simplification rather
  than a claim: an A–Z strip cannot index Cyrillic or CJK.
- **The player screen**: a blurred backdrop (the same 320px thumbnail, scaled up — a static
  filter on a small image, never an animated one), a three-cover pager dragged with pointer
  capture and rubber-banding at the ends, seek, and transport.
- **The shared-element transition**, as a chain rather than one jump: an album tile grows into
  the detail screen's cover, and that cover grows into the player's hero. Both are FLIPs on
  `transform` alone, with the duration read from `--t-slow` at run time so the reduced-motion
  collapse applies to them too.

Deliberately carried, and not done here: the track rows play in place rather than navigating, so
the transition runs from a cover rather than from a row; a real queue with shuffle and repeat is
still phase 6, and the list on screen is still the list that plays; and nothing on these screens
infers `bitPerfect` — the player's badge is written from the engine's event and from nothing
else.

## Phase 5 — DSP

- 10-band graphic EQ, 31 Hz – 16 kHz, cascaded RBJ peaking biquads, ±12 dB
- Parametric mode (per-band frequency / Q / gain)
- Low and high shelf tone controls, preamp, limiter
- ReplayGain, crossfade, balance
- Coefficient interpolation over ~20 ms to prevent zipper noise
- Direct-manipulation EQ curve over the band sliders; preset chips

*Done when:* biquad response matches analytic values in tests and the curve drags smoothly.

## Phase 6 — Queue, playlists, OS integration

- Play queue, shuffle, repeat modes
- m3u / pls import and export
- SMTC now-playing (Windows media overlay)
- Global media keys, tray icon, single instance, file associations

## Phase 7 — Streaming

All sources behind one `StreamSource` trait, surfaced in the same library UI.

- Internet radio — Radio Browser, keyless, mirror-aware
- Podcasts — RSS subscribe, offline download, resume position
- Subsonic / Navidrome / Jellyfin — the user's own server
- DLNA / UPnP — SSDP discovery and ContentDirectory browse

## Phase 8 — Release

NSIS and MSI installers, signed builds, release notes, screenshots, user documentation.

## Explicitly out of scope

- **DSD/DSF, WavPack, APE, Musepack** — no decoder in the current backend. Revisit if a
  maintained Rust crate appears, or behind an optional FFmpeg feature.
- **ASIO** — the SDK cannot be redistributed with an open-source build.
- **Anything derived from a proprietary player.** See [CONTRIBUTING.md](../CONTRIBUTING.md).
