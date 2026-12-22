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
│  audio engine · library · OS integration                          │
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
4. The volume is at unity. Scaling a sample is modifying it, whatever the control is called.

Then samples travel an integer path (i16/i24/i32) with no float round-trip. Exclusive mode *alone*
does not imply bit-perfect, and Auvyrix does not claim it does.

Condition 4 is worth saying out loud, because the player **starts at 75%**: out of the box, nothing
is bit-perfect until the volume knob is turned to 100%, and the badge stays dark until it is. That
is the engine being honest rather than the feature being broken — `bit_perfect_active` checks the
level alongside the other three — but it does mean the shipped default and the headline feature
pull against each other. The null test asks for unity explicitly for the same reason.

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
  size + mtime + tag_rev vs db ─▶ changed paths only  an unchanged tree reads no tags
  tags + artwork (rayon)──▶ records                lofty parse, image decode
  upsert batch (1 txn)  ──▶ tracks + FTS triggers  256 rows per transaction
  paths in db, not on disk ─▶ deleted
```

The third comparison is `tag_rev`, the revision of the tag reader that wrote the row
(`tags::TAG_REV`, schema v4). Size and mtime say the *file* did not change; they say nothing
about whether the *reader* reads it better than it used to. A row stamped behind the current
revision is re-read on the next scan even when the file is untouched, then goes quiet again —
which is how a tag-reading fix reaches a library that was indexed before the fix existed,
instead of only files edited afterwards.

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
size check alone lets through. Each key carries two renditions from that one decode: a 320px
thumbnail for browse screens and a 720px rendition (`<key>_720.jpg`) for the player hero, which
renders up to 420 CSS px and read as blur upscaled from 320px. The sized path falls back to the
thumbnail when no large file exists yet — existing libraries gain theirs on the rescan that
`TAG_REV = 2` forces, since the scanner only touches art for files it re-reads — and the
orphan sweep recognises and reclaims both files by key.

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
    resample.rs  linear SRC for shared mode; a windowed-sinc replacement
                 under dsp/ is still ahead
    ring.rs      lock-free SPSC sample buffer
    meter.rs     output peaks, held until the audio they measure is heard
    alloc_audit.rs  panicking allocator the callback is audited under
    output/      AudioSink trait + backends (above)
    dsp/         mod.rs    the chain, its settings, and what a bypass is
                 biquad.rs RBJ sections with ramped coefficients
                 eq.rs     ten octave bands + preamp
                 tone.rs   bass and treble shelves
                 stereo.rs balance and mid/side width
                 limiter.rs feed-forward peak limiter
                 tempo.rs  WSOLA time-stretch (speed without pitch)
                 crossfade.rs equal-power curve for track transitions
                 replaygain.rs per-track gain from the file's tags, applied by
                 the engine ahead of the chain (crossfade sides each carry
                 their own into the mix)
    spectrum.rs  FFT taps for the visualiser                         (planned)
  library/
    mod.rs       list_folder (unindexed browse) + the Library handle
    db.rs        SQLite schema, migrations, queries, FTS5 search
    scanner.rs   walk, change detection, parallel tag read, batched writes
    tags.rs      lofty wrapper; bounded, never guesses
    artwork.rs   embedded + folder art, content-hashed thumbnail cache
    watcher.rs   filesystem watch, debounced into a rescan
  stream/        radio, podcast, subsonic, dlna — one StreamSource    (phase 7)
                 trait
  queue.rs       explicit play queue (shuffle as play order), m3u/pls
  os/
    effects.rs   Mica / Acrylic / blur, and what Windows actually granted
    picker.rs    IFileOpenDialog folder picker, main thread only
    window.rs    window modes: full, mini player, hidden in the tray
    tray.rs      notification-area icon and its menu
    media.rs     SMTC now-playing overlay and the media keys routed through it
    open.rs      audio file paths from the command line (associations, Open with)
    recycle.rs   IFileOperation deletes — Recycle Bin by default, main thread
  settings.rs    persisted user settings; atomic write, defaults on a bad file
  commands/      Tauri IPC surface (thin handlers only)
```

The queue is Rust-side (`queue.rs`, phase 6), and the frontend's `playlist` store is a mirror
of it for rendering. Shuffle is a play order over the stored list rather than a second list,
so edits cannot desynchronise the two. The state pump owns the transitions the engine makes
by itself — gapless advance, loop, track end — applying each to the queue and re-arming the
gapless hint, which is what an engine-driven change needed a living webview for while the
list was frontend-side.

OS integration is the same shape: the tray and the SMTC overlay (`os::media`) are fed by the
state pump off the same snapshot diff — the track and the transport state, not the position.
Both hop to the UI thread with `run_on_main_thread` because their native objects (`muda` menu
items, the WinRT `SystemMediaTransportControls` obtained from the main window's HWND in
`setup`) belong there. The overlay's timeline is re-synced once a second while playing, so a
seek is picked up without a per-frame thread hop. Media-key presses arrive as SMTC button
events and send to the engine or step the queue through the same helpers the tray uses.
Files handed to the app by Explorer go through `os::open`: the first launch reads argv in
`setup`, a second launch reads it from the single-instance callback, and both replace the queue
through the same code path (`commands::play_paths`).

Recently played is the history side of the same pump: `recent_tracks` (schema v7) keeps one row
per path with the queue-row display fields and the last time it started, upserted on replay.
The pump stamps that row when the engine starts a track and the Queue page's second tab reads
the last 7 days of it; rows are only removed by the view's Clear command.

## Two windows

There are two: `main`, declared in `tauri.conf.json`, and `mini`, built at runtime by
`os::window::enter_mini` the first time a mini size is asked for. Afterwards it is hidden
and reshown rather than destroyed — rebuilding would pay a webview's startup, and show a
blank frame, on every switch between sizes.

```
                 ┌──────────────── Rust: os::window ────────────────┐
  title bar  ───▶│  enter_mini / exit_mini / hide_to_tray / quit    │
  tray menu  ───▶│  the only code that shows, hides, sizes or       │
  CloseRequested │  positions a window                              │
                 └───────┬──────────────────────────┬───────────────┘
                         │                          │
                  ┌──────▼──────┐            ┌──────▼──────┐
                  │ main window │            │ mini window │
                  │ index.html  │            │  mini.html  │
                  │  App.svelte │            │ MiniApp.…   │
                  └─────────────┘            └─────────────┘
```

Four things follow from that split, and each is a thing that would otherwise be a bug:

- **The webview never moves a window.** Every transition is a command. That is what keeps
  the mini window's capability at dragging and close, and the main window's to dragging,
  close and the title-bar buttons — in neither case `allow-set-size`, `allow-set-always-on-top`
  or `allow-hide`.
- **Close is intercepted in Rust**, on `CloseRequested`, not in `TitleBar.svelte`. The
  webview only ever sees its own button; Alt+F4 and a close from the taskbar never reach it.
  Handling it there would make the button and the keyboard disagree.
- **Each webview has its own copy of every store.** Engine state is fine — `player:state` is
  a broadcast and both windows render the same snapshot from it. The *queue* is not a
  webview store at all since phase 6: it lives in Rust, and Previous/Next from the mini
  player and from the tray are queue commands, executed once, not relayed to a window.
  The main window's `playlist` store is a rendering mirror of it, refreshed when the
  track changes.
- **A window that has just opened has been told nothing.** The pump skips a snapshot
  identical to the last one it sent, so the mini window seeds itself with `player_snapshot`
  on mount; without it a window opened while paused renders empty until something changes.

The window *effect* — Mica, Acrylic — stays `main`'s. `os::effects::apply` takes any window,
but the status it records in managed state describes one of them, and the mini player's
surface is the cover art, which has nothing to show through a Mica backing.

## Frontend conventions

- State lives in `.svelte.ts` rune classes (`src/lib/stores/`), not Svelte stores.
- Colours come from `src/lib/styles/tokens.css`. Nothing hard-codes a hex value.
- Appearance has six independent axes, set as attributes on `<html>`: theme owns colour, skin
  owns form and motion, density owns scale, motion overrides duration, gradient shapes the accent
  ramps, transparency clears the window backing. A skin may not redefine a colour token, which is
  what keeps skin and theme from multiplying. The accent override is the one continuous value and
  the one runtime token write. See [ui-skins.md](ui-skins.md).
- Window transparency is half stylesheet and half OS: `--bg-window` opens the hole, and
  `src-tauri/src/os/effects.rs` asks Windows for Mica or Acrylic behind it. The request can be
  refused, so the screen reports what was granted — never what was asked for.
- Settings are owned by Rust, not the webview. See [settings.md](settings.md).
- A window is dragged by `data-tauri-drag-region="deep"`, never the bare attribute. Bare, Tauri
  drags only when the element carrying it is itself what was clicked — and both drag surfaces
  here, the title bar and the whole mini player, are covered by children, so bare is a window
  that does not move. Tauri's walk stops at the first clickable element it meets, which is what
  keeps the window buttons, the transport keys and the seek bar clickable inside the region.
- Right click belongs to the app. `src/lib/contextmenu.ts` cancels the webview's own menu in
  both documents; an element that wants a menu of its own handles `contextmenu` and gets the
  event either way. `data-native-menu` opts a subtree back into the platform's menu.
  `ContextMenu.svelte` is what takes its place: an action list placed at the pointer, as
  against `Menu.svelte` (a radio choice anchored to a button).
- **A click in a library list selects; it does not play.** Browsing means moving through a
  list, and a list that starts a song on every click makes the pointer dangerous — one stray
  click on the way to the scrollbar cuts off what was playing. Playing is deliberate:
  double-click, Enter, or Play from the right-click menu, which also carries add-to-playlist
  and the song's tags. Selection is local to the list and marked differently from the playing
  row; the two are usually different rows.
- Only `transform` and `opacity` are animated; everything else drops frames in WebView2.
- Transient confirmations and failures go through `stores/toast.svelte.ts` and the one
  `ToastHost`, portalled above popups. Its colours, radii, elevation and durations are the
  ordinary theme and skin tokens, so it needs no per-skin stylesheet.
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

Songs is the exception, because it is the one browse screen that is not an aggregate: a
50k-track library has 50k rows there. It streams instead — the store appends 2,000-row pages
as they arrive (`library_tracks`, offset-resumable because there is no `GROUP BY` to restart),
so the list is scrollable before the whole library has crossed the bridge, and the spacer grows
with it rather than claiming a length it does not have yet. The cap that stops a pathological
library paging forever (100,000 rows in the store) is shown in the view, not applied silently;
sorting belongs to SQLite, one index per order (`db::TrackSort`), and the alphabet strip is
offered only for the two alphabetical orders.

### Artwork in the webview

The library hands out an `artwork_id` — a thumbnail cache key, not a path. Resolving one costs
an IPC call, because the Rust side owns where the cache lives and whether the file is there, so
`artwork.ts` memoizes every answer and shares in-flight requests: a grid asks for the same keys
repeatedly as rows recycle, and without that a fast scroll would issue thousands of duplicate
round trips. The memo is cleared when a scan finishes, since re-tagging a file changes its key.

Images are always a cached rendition, never the source file: the 320px thumbnail for browse
screens, the 720px rendition (`large` in `Artwork.svelte`) for the player's covers — the
blurred backdrop deliberately stays on the 320px thumb. A grid of full-resolution covers
decoded at once is how a browse screen runs out of memory; the large rendition exists only
where one cover at a time is on screen at several hundred pixels.
