# Auvyrix architecture

## Shape

Two halves with a deliberately narrow seam.

```
┌─────────────────────────── WebView2 ───────────────────────────┐
│  Svelte 5 · runes state · CSS transforms + WAAPI animation     │
│  Presentation only. No audio logic, no filesystem, no network. │
└───────────────┬────────────────────────────▲───────────────────┘
                │ commands (request)         │ events (coalesced, ~60Hz)
┌───────────────▼────────────────────────────┴───────────────────┐
│                          Rust (Tauri)                           │
│  audio engine · library · streaming sources · OS integration    │
└─────────────────────────────────────────────────────────────────┘
```

The frontend never computes playback truth. It renders what the engine reports. This matters most
for the bit-perfect indicator: the UI cannot infer it, because only the engine knows whether the
device accepted the native format and whether the DSP chain was genuinely bypassed.

The contract across that seam — the command surface, the coalesced event, and the rules for
adding to either — is [ipc.md](ipc.md).

## Threading

Three tiers. The rule that drives the design: **the output callback must never block.**

| Tier | Owns | May allocate? |
|---|---|---|
| Command thread | Tauri IPC handlers | yes |
| Engine thread | decoder, DSP chain, ring producer | yes, up front |
| Output callback | ring consumer → device buffer | **never** |

```
 UI ──EngineCommand──▶ ┌──────────────┐  f32/i32 frames  ┌──────────────┐
                       │ engine thread│ ───────────────▶ │ SPSC ring    │
 UI ◀──atomics────────  │ decode + DSP │                  └──────┬───────┘
      (60Hz poll,       └──────────────┘                         │ memcpy
       one event)                                        ┌───────▼────────┐
                                                         │ output callback│
                                                         └────────────────┘
```

Commands travel on a `crossbeam-channel`. State travels back as atomics — an `AtomicU64` frame
position and an atomic state enum — which a 60 Hz task samples and emits as **one** coalesced
Tauri event. Per-frame IPC would saturate the bridge and jank the UI.

### Why this is strict

A heap allocation inside a WASAPI exclusive render callback can stall past the device period and
underrun the DAC, which the listener hears as a click or dropout. It is not a theoretical concern;
it is the most common way real projects break exclusive-mode playback. The callback therefore does
one thing: read the ring and copy.

## Output backends

All backends implement one `AudioSink` trait, which makes them swappable and testable.

| Backend | Use | Bit-perfect |
|---|---|---|
| `shared.rs` (cpal → WASAPI shared) | default | no — goes through the Windows mixer |
| `exclusive.rs` (`wasapi` crate, event-driven) | opt-in | yes, when conditions hold |
| `file.rs` (WAV writer) | tests only | n/a — it *is* the test |

`cpal` does not expose exclusive mode, so the exclusive backend talks to WASAPI directly.

### The bit-perfect conditions

Reported as active only when **all** of these hold:

1. Exclusive mode is engaged.
2. The DSP chain is fully bypassed — EQ, tone, ReplayGain, balance, and resampling all off.
3. `IsFormatSupported` accepted the source's exact sample rate and bit depth.

Then samples travel an integer path (i16/i24/i32) with no float round-trip. Exclusive mode *alone*
does not imply bit-perfect, and Auvyrix does not claim it does.

## Testing the audio path

Two tests carry most of the weight:

**Null test.** `file.rs` writes the post-DSP stream to WAV through the same code path a device
would use. With DSP bypassed, the output must hash identically to the decoded source. This proves
sample-exactness in `cargo test`, with no loopback hardware and no listening.

**Allocation audit.** `audio/alloc_audit.rs` installs a counting global allocator in test builds.
`assert_no_alloc` wraps the real-time path and fails if it made any allocator call — including a
free, which takes the same lock. Counting is per thread, so tests running in parallel do not
pollute each other. The suite also asserts the harness itself catches a deliberate allocation,
because a silently-broken audit is worse than none.

## The library

Two ways in, deliberately. `list_folder` reads one directory straight from disk — no database,
no tags — so a drive plugged in a minute ago is playable before it is indexed. Everything else
goes through SQLite.

```text
  walk (serial)         ──▶ candidate paths        walkdir, no symlinks, depth 16
  size + mtime vs db    ──▶ changed paths only     an unchanged tree reads no tags
  tags + artwork (rayon)──▶ records                lofty parse, image decode
  upsert batch (1 txn)  ──▶ tracks + FTS triggers  256 rows per transaction
  paths in db, not on disk ─▶ deleted
```

The walk stays serial because it is I/O-bound on directory metadata; the per-file work is
CPU-bound and goes through rayon. Writes are batched because one transaction per file turns a
10k-track scan into 10k fsyncs.

**Two connections, on purpose.** `Connection` is not `Sync`. Queries take the one behind the
mutex in `Library`; a scan opens its own on the scan thread. WAL mode is what makes that pair
safe — the scanner's writes never block a browse, which is the whole reason the app stays usable
while a library is being indexed.

**Albums and artists are derived, not stored.** A denormalised album table would need
invalidating on every rescan and every tag edit; a `GROUP BY` over an indexed column does not.
The cost is paid once per browse rather than once per scan — 28 ms for the album grid at 50k
tracks, measured.

That figure depends on two things that are easy to undo. The grouping and the ordering must
use the **same collation**, or no index can serve both and SQLite sorts every row through a
temp B-tree. And the grouping expression must be **spelled out** rather than referred to by a
`SELECT` alias, because an index matches an expression as written: through the alias the same
query cost 259 ms. `ALBUM_ARTIST` in `db.rs` exists to keep the expression identical
everywhere it appears. A consequence worth knowing: grouping `COLLATE NOCASE` means tags
differing only in case are one album, one artist, one genre.

**Search is FTS5 over an external-content table**, so the text lives in `tracks` once and the
index stores only terms. The triggers that keep the two in step are the whole synchronisation
mechanism, including the `'delete'` rows — without those, an edited tag leaves its old terms
behind and the index returns hits that no longer exist. Queries from the search box are
tokenised and quoted before they reach SQLite: FTS5 has its own operator syntax, and a typed
`NOT` or a lone `"` would otherwise be live syntax rather than text.

**Artwork is content-addressed.** The cache key is a hash of the picture bytes, so every track
of an album that embeds the same cover shares one thumbnail and a rescan of unchanged art
decodes nothing. Order of operations when caching: reject on byte size, cap the decoder's
dimensions and allocation, then decode — a 60 KB PNG can declare 70000×70000 pixels, which a
size check alone lets through.

**What the webview may read.** `assetProtocol.scope` is empty in `tauri.conf.json`. `lib.rs`
widens it at startup to the artwork cache and the configured music folders, and
`library_add_folder` widens it to a folder the user just typed. Nothing else grants access, and
it is never `**`. A thumbnail key arriving from the webview is validated as a bare 16-character
hex key before it is joined to a path.

## Module map

```
src-tauri/src/
  audio/
    engine.rs    playback state machine; owns the engine thread
    decoder.rs   Symphonia wrapper; interleaved f32 blocks out
    resample.rs  linear SRC for shared mode; phase 5 replaces it under dsp/
    ring.rs      lock-free SPSC sample buffer
    alloc_audit.rs  panicking allocator the callback is audited under
    output/      AudioSink trait + backends (above)
    dsp/         biquad, eq, tone, preamp, limiter, replaygain,      (phase 5)
                 crossfade, balance
    spectrum.rs  FFT taps for the visualiser                         (phase 5)
  library/
    mod.rs       list_folder (unindexed browse) + the Library handle
    db.rs        SQLite schema, migrations, queries, FTS5 search
    scanner.rs   walk, change detection, parallel tag read, batched writes
    tags.rs      lofty wrapper; bounded, never guesses
    artwork.rs   embedded + folder art, content-hashed thumbnail cache
    watcher.rs   filesystem watch, debounced into a rescan
  stream/        radio, podcast, subsonic, dlna — one StreamSource    (phase 7)
                 trait
  queue.rs       play queue, shuffle, repeat, m3u/pls                 (phase 6)
  os/            SMTC now-playing, media keys, tray                   (phase 6)
  settings.rs    persisted user settings; atomic write, defaults on a bad file
  commands/      Tauri IPC surface (thin handlers only)
```

## Frontend conventions

- State lives in `.svelte.ts` rune classes (`src/lib/stores/`), not Svelte stores.
- Colours come from `src/lib/styles/tokens.css`. Nothing hard-codes a hex value.
- Appearance has four independent axes, set as attributes on `<html>`: theme owns colour, skin
  owns form and motion, density owns scale, motion overrides duration. A skin may not redefine a
  colour token, which is what keeps skin and theme from multiplying. See [ui-skins.md](ui-skins.md).
- Settings are owned by Rust, not the webview. See [settings.md](settings.md).
- Only `transform` and `opacity` are animated; everything else drops frames in WebView2.
- Long lists are virtualized. A 50k-track library must scroll at 60 fps.

### Virtualization

`VirtualList` and `VirtualGrid` share one shape: a window of rows plus overscan in the DOM, a
spacer carrying the full height so the scrollbar is honest about the list's length, and the
window positioned with `transform` rather than `top` so scrolling stays on the compositor.

Both need fixed geometry, which is why the grid computes its own tile size rather than using
CSS `auto-fill`: knowing which rows are visible means knowing the row height in script, and
reading it back from a laid-out grid would cost a layout pass per scroll frame. The tile size
is still the skin's to set — `--art-tile-min` — so `tokens.ts` reads that one token back,
which is one of only two places a token is read from script. The other is the shared-element
transition's duration.

Browse lists are loaded whole, in pages, rather than fetched as the user scrolls. The alphabet
strip has to know where every letter starts, and a virtual scrollbar can only be honest if it
knows the row count. That is affordable precisely because albums and artists are aggregates: a
50k-track library has a few thousand albums, not 50k.

### Artwork in the webview

The library hands out an `artwork_id` — a thumbnail cache key, not a path. Resolving one costs
an IPC call, because the Rust side owns where the cache lives and whether the file is there, so
`artwork.ts` memoizes every answer and shares in-flight requests: a grid asks for the same keys
repeatedly as rows recycle, and without that a fast scroll would issue thousands of duplicate
round trips. The memo is cleared when a scan finishes, since re-tagging a file changes its key.

Images are always the 320px thumbnail, never the source file. A grid of full-resolution covers
decoded at once is how a browse screen runs out of memory.
