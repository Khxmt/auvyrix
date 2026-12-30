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
 UI ──EngineCommand──▶ ┌──────────────┐ device-format bytes ┌──────────────┐
                       │ engine thread│ ───────────────▶ │ SPSC ring    │
 UI ◀──atomics────────  │ decode + DSP │                  └──────┬───────┘
      (60Hz poll,       └──────────────┘                         │ memcpy
       one event)                                        ┌───────▼────────┐
                                                         │ output callback│
                                                         └────────────────┘
```

Streaming adds a rule one tier up: **the engine thread must not wait for the network**, because it
is the thread that answers Pause and Stop. A transfer has a thread of its own, and a worker opens and
seeks remote files and hands the engine a decoder that is ready. A read on the engine thread that
finds nothing fails at once. See
[streaming.md](streaming.md#the-engine-thread-must-not-wait-for-the-network).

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

`cpal` does not expose exclusive mode, so the exclusive backend talks to WASAPI directly. Its render
thread asks Windows for "Pro Audio" scheduling, without which a busy machine can hold it up for
longer than a device period.

An exclusive device takes the formats it takes, so the engine offers it a list. The track's own depth
comes first, and after it only wider ones, which carry the same samples. 24-bit is offered both in
four bytes and packed into three: they are separate formats to a driver, and some accept only one. A
lossy track has no depth of its own and is offered 32, then 24, then 16. Nothing accepted means shared
mode for that track, and the next one is tried again.

A track follows on the open stream, without a gap, when the stream can carry it whole: the same rate,
and no fewer bits. Otherwise the stream is reopened between the two, which is a short silence.

Processed audio that ends up at 16 bits is dithered (`dither.rs`). The integer path is not processed
and never is.

### The bit-perfect conditions

Reported as active only when **all** of these hold:

1. Exclusive mode is engaged.
2. The DSP chain is fully bypassed — EQ, tone, ReplayGain, limiter, balance, stereo width,
   tempo, crossfade, and resampling all off, with no stage still ramping to flat.
3. `IsFormatSupported` accepted the source's exact sample rate and bit depth.
4. The digital level is at unity. Scaling a sample is modifying it, whatever the control is called.

The blocker set in `engine.rs` also refuses a lossy or float source and a channel-count
mismatch between source and device — cases the four above group under conditions 2–3.

Then samples travel an integer path (i16/i24/i32) with no float round-trip. Exclusive mode *alone*
does not imply bit-perfect, and Auvyrix does not claim it does.

Condition 4 is worth saying out loud, because the player **starts at 75%**: out of the box, nothing
is bit-perfect until the volume knob is turned to 100%, and the badge stays dark until it is. That
is the engine being honest rather than the feature being broken.

`bit_perfect_blockers` in `engine.rs` is where the conditions are judged. It returns the set of those
that fail, and the claim is that the set is empty, so the badge and the reasons shown beside it are
one value. A new stage in the signal path has to be added there.

### Bit-perfect mode

`audio.bit_perfect` is one switch for everything above that is the player's to decide:

- Exclusive output is tried first, whatever `audio.exclusive` says.
- The chain runs with its master switch off and no crossfade. The listener's settings are kept as
  they are and come back into force when the mode goes off.
- The level moves out of the samples and into the device: the volume slider turns the endpoint's own
  volume (`output/endpoint_volume.rs`), the one the Windows volume keys turn, and follows it when
  something else does.
- A track of another depth gets a stream of its own, where plain exclusive mode would keep a wider one.

What it cannot decide is left to the blockers: a lossy file, or a device that refuses the format.

Only a **hardware** volume is used. Where the device has none, Windows does the scaling in its mixer,
which exclusive mode bypasses, so turning that control would do nothing and the music would play at
full level. There the slider goes on scaling samples, and "volume" is a blocker.

The hand-over is made so that the level does not jump. Going in, the device is lowered by what the
samples were being lowered by. Coming out it is raised by the same, but only once the full-level
stream has been closed. At startup the device is left where it stands. Switching an equaliser or
ReplayGain out can still change how loud a track is.

### What it is worth

Bit-perfect output is a guarantee that nothing was changed, not a promise that it sounds better. What
can be heard is the processing it removes: the equaliser, the limiter, the Windows resampler. The
difference between 16 and 24 bits is a noise floor near -96 dB or near -144, and either is below the
noise of most rooms. FLAC stores at most 32-bit integers and converters resolve about 21 bits, so
64-bit audio exists only as arithmetic inside a player.

## Testing the audio path

Two tests carry most of the weight:

**Null test.** `file.rs` writes the post-DSP stream to WAV through the same code path a device
would use. With DSP bypassed, the output must hash identically to the decoded source. This proves
sample-exactness in `cargo test`, with no loopback hardware and no listening. It is run in
bit-perfect mode too, with every effect configured and the volume at half.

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
`TAG_REV = 4` forces, since the scanner only touches art for files it re-reads — and the
orphan sweep recognises and reclaims both files by key. Covers shown on Discover belong to no table, so
the sweep spares every one handed out since the app started.

**What the webview may read.** `assetProtocol.scope` is empty in `tauri.conf.json`. `lib.rs`
widens it at startup to the artwork cache, the wallpaper and banner photo caches and the configured
music folders, and `library_add_folder` widens it to a folder the user just typed. Nothing else
grants access, and it is never `**`. A thumbnail key arriving from the webview is validated as a bare 16-character
hex key before it is joined to a path.

## Module map

```
src-tauri/src/
  audio/
    engine.rs    playback state machine; owns the engine thread
    decoder.rs   Symphonia wrapper; interleaved f32 blocks out
    dither.rs    noise for the step down to 16 bits
    resample.rs  Blackman windowed-sinc SRC for shared mode
    ring.rs      lock-free SPSC sample buffer
    meter.rs     output peaks, held until the audio they measure is heard
    scope.rs     the waveform being heard, for the visualiser
    alloc_audit.rs  panicking allocator the callback is audited under
    output/      AudioSink trait + backends (above)
                 endpoint_volume.rs the device's own volume, for bit-perfect mode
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
  library/
    mod.rs       list_folder (unindexed browse) + the Library handle
    db.rs        SQLite schema, migrations, queries, FTS5 search
    scanner.rs   walk, change detection, parallel tag read, batched writes
    tags.rs      lofty wrapper; bounded, never guesses
    artwork.rs   embedded + folder art, content-hashed thumbnail cache
    lyrics.rs    embedded + sidecar .lrc lyrics
    watcher.rs   filesystem watch, debounced into a rescan
    bench.rs     synthetic-library measurement (cfg-gated; not shipped paths)
  stream/        see streaming.md; the other sources are planned
    mod.rs       stream keys, what a source is, and what it resolves a key to
    http.rs      bounded requests, and the pauses a source asks for
    transfer.rs  ranged HTTP into a cache file, with a map of what is there
    progressive.rs  the reader the decoder is given, and how far ahead it is
    opener.rs    opens a stream on a worker, for the engine
    archive.rs   Internet Archive search, home page lists, albums and files
    jamendo.rs   Jamendo, with the listener's own ID; to play and not to save
    covers.rs    which cached thumbnail belongs to which item
    download.rs  saving: the list, and the threads that work through it
    naming.rs    what a saved file is called, from names nobody vouched for
    saved.rs     which file each stream was saved as
    convert/     lossless files into ALAC, AAC or MP3, and the check on each
  queue.rs       explicit play queue (shuffle as play order), m3u/pls
  os/
    effects.rs   Mica / Acrylic / blur, and what Windows actually granted
    picker.rs    IFileOpenDialog folder picker, main thread only
    window.rs    window modes: full, mini player, hidden in the tray
    tray.rs      notification-area icon and its menu
    media.rs     SMTC now-playing overlay and the media keys routed through it
    open.rs      audio file paths from the command line (associations, Open with)
    credentials.rs  secrets in Windows Credential Manager
    recycle.rs   IFileOperation deletes — Recycle Bin by default, main thread
  settings.rs    persisted user settings; atomic write, defaults on a bad file
  commons.rs     photos from Wikimedia Commons: asking, checking, crediting, saving
  wallpaper.rs   the photo behind the library pages
  heroes.rs      the photo of a featured artist or genre
  credits.rs     where the links on the Credits page lead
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
- **No words in the markup.** Text comes from `t('some.key')`, or `tn` when it depends on a number,
  out of the one JSON file per language in `src/lib/i18n/`. The keys are typed from `en-US.json`, so
  a key missing from another language fails `npm run check`. A table built when a module loads holds
  keys and not text, or it would keep the language the app started in. Errors that come from Rust or
  Windows are shown as they arrive, in English.
- **One clock**, `stores/clock.svelte.ts`: the title bar, the greeting and "On this day" read the
  same minute in the same zone. Country names, zones and 12 or 24 hours come from the webview's
  `Intl`, so there is no table of them to go out of date.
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
- **Hotkeys are one table**, `src/lib/hotkeys.ts`, and the shortcuts dialog is drawn from it. Add a
  key there, not as another `keydown` on the window. A plain key is handled as it bubbles, so the
  focused control has first use of it. A Ctrl combination is handled in the capture phase, because
  the sliders take any arrow without looking at Ctrl. Nothing plain fires while a text field has
  the focus, and only the transport's Ctrl keys reach past a dialog — the full-screen player is one
  too, and opts out with `data-hotkeys`.
- **Space is the button's only if the button was reached by key.** The focus stays behind on
  whatever was last clicked, and Space after a click on Next would skip another track. In a list it
  is always play/pause, and Enter does the pressing.
- Arrow keys in a list come from `src/lib/list-keys.ts`, which `VirtualList` and `VirtualGrid`
  already carry. A list drawn by hand gets them by attaching `listKeys` and putting `data-index` on
  its rows. A new search box needs `data-search` for Ctrl+F to find it.
- **A click in a library list selects; it does not play.** Browsing means moving through a
  list, and a list that starts a song on every click makes the pointer dangerous — one stray
  click on the way to the scrollbar cuts off what was playing. Playing is deliberate:
  double-click, Enter, or Play from the right-click menu, which also carries add-to-playlist
  and the song's tags. Selection is local to the list and marked differently from the playing
  row; the two are usually different rows.
- **A finger's tap does play**, and pauses the row that is playing. It scrolls by dragging, so
  there is no stray click to guard against. Its menu is a long press, or the ⋮ each row shows in
  touch mode. A handler that opens something on `contextmenu` calls `input.menuOpened(event)`, or
  the finger lifting also presses what is under it.
- **Whether it is a finger is one store**, `src/lib/stores/input.svelte.ts`. It follows the last
  pointer used, not what the machine has, and writes `data-input` on `<html>`. Sizes change
  350 ms after the press, never under it.
- **Never hide a control with `opacity` alone.** A tap hovers what it lands on before it clicks,
  so a key drawn on hover is uncovered and pressed by the same tap. Pair the opacity with
  `pointer-events: none`, and put the hover rule behind `:root:not([data-touched])`.
- **A window drag region is `app-region: drag` where there is touch** (`styles/touch.css`).
  Tauri's own starts on `mousedown`, which a finger only sends once it has lifted. The cost is
  that a right click there gets the system menu, so it is not on for everybody.
- Only `transform` and `opacity` are animated; everything else drops frames in WebView2.
- Transient confirmations and failures go through `stores/toast.svelte.ts` and the one
  `ToastHost`, portalled above popups. Its colours, radii, elevation and durations are the
  ordinary theme and skin tokens, so it needs no per-skin stylesheet.
- Long lists are virtualized. A 50k-track library must scroll at 60 fps.

### The first run

```
index.html #boot  →  SetupPage  →  the shell  →  NavHints
   every start         once                       once
```

- **The loading screen is markup in `index.html`**, so it is painted before the bundle has run.
  `src/lib/boot.ts` takes it away once settings have loaded, and not before 1.2 s: a logo that only
  flickers looks like a fault.
- **Its styles are a linked file, `styles/boot.css`, and must stay one.** Tauri gives an inline
  `<style>` a nonce and adds that to `style-src`. A nonce there makes the browser ignore
  `'unsafe-inline'`, and every `style=` attribute in the app would stop working, in release builds
  only.
- **The setup page stands in for the rail, the views and the bar**, not over them. The title bar
  stays, so the window can still be moved and closed.
- **A hint points at an element with `data-hint`.** One whose element is not on screen is skipped,
  so moving a control cannot leave a hint pointing at nothing.
- The mini window has none of this. It is a popup and opens over a running app.

### The visualiser

```
engine thread:  DSP → [scope] → volume → encode → ring → device
                         │ 1024 samples a side, as they are heard
webview:        frame → visualizer_waveform → Butterchurn → canvas
```

MilkDrop presets, drawn by [Butterchurn](https://github.com/jberg/butterchurn) in WebGL 2. It is
background to the full-screen player, where the shell mounts it for the reason it mounts the
cover there, and to the mini player.

- **The tap is on the engine thread and only reads.** The output callback does not know it is
  there, and the null test is run once more with the waveform being asked for throughout. It sits
  before the volume, so turning the music down does not flatten the picture.
- **It runs only while it is asked.** The first request allocates about six seconds of history and
  a second without one frees it. There is nothing to switch off, and so nothing left running by a
  window that closed without saying so.
- **The CSP did not move.** A MilkDrop preset is equations, and Butterchurn would compile them with
  `new Function`, which `script-src 'self'` forbids. `tools/milkdrop-presets.mjs` makes them into
  functions at build time instead. That turns somebody's preset into shipped code, so each equation
  is parsed, and one that names anything beyond its own variables, `Math` and Butterchurn's helpers
  fails the build. It is also why a `.milk` file cannot be loaded from disk.
- **Neither window pays for it switched off.** The library and each preset are separate chunks,
  loaded on first use.
- **It stops when it cannot be seen.** Tauri hides a window without telling the page, so
  `Visualizer.svelte` asks once a second whether its window is visible. While paused the last frame
  stands.
- `stores/visualizer.svelte.ts` says whether it is *really* on: not under reduced motion, not
  without WebGL 2, not after the driver has taken the context. Whatever gives way to it — the
  cover, the player's own background — asks that and not the setting.

### The library background

A gradient or a photo behind the library pages, drawn by `LibraryBackground.svelte` inside `<main>`.
The rail, the title bar and the now-playing bar keep their own backing, so the transparency setting
still has something to clear.

- **Photos come from two Wikimedia Commons categories that reviewers fill by hand**, concerts and
  musical instruments. A keyword search returns buildings and paintings for "music".
- **Nothing is sent unless the wallpaper is chosen.** The `wallpaper` command checks the setting
  itself. One request lists the photos and is not repeated until all of them have been shown.
- **The webview never loads the remote picture.** `commons.rs` accepts Wikimedia addresses only,
  bounds the download, decodes it under the artwork limits and writes its own JPEG to the cache.
- **The credit is shown in Settings**, with a link to the photo's page. Most licences require it, so a
  photo with no named author is skipped.
- Without a connection the last photo stays, and with none yet the gradient stands in.

### The Artists and Genres banners

`LibraryHero.svelte`, above the first row of each list. Rust picks five names at random, those with
three tracks or more first, and leaves out what a tagger writes when it has nothing to write
("Unknown genre", "Various Artists"). `stores/heroes.svelte.ts` keeps them until the app closes.

- **The covers are always there.** A photo replaces them once it has loaded, so no connection, no
  match and a switched-off setting all look the same.
- **An artist's photo is the one Wikidata names.** The entry must be called exactly what the tag says
  and carry a MusicBrainz artist ID. Two artists of the same name can still be mistaken for each other.
- **A genre's photo is of a concert.** `heroes.rs` has a table from the words of a tag to a category on
  Commons. It shows the kind of concert, not somebody in the library. A tag that fits none is settled
  without a request.
- **They slide past by themselves**, seven seconds each. They wait while the pointer or the keyboard is
  in the banner, while it is out of sight, and once paused; under reduced motion only the dots move it.
- **Only the one on screen and the next are looked up**, one name at a time, so that a slide arrives
  with its photo. The `hero_photo` command refuses a name that is not in the library. Wikimedia answers a handful of quick questions with a pause;
  `commons.rs` is shared with the wallpaper so that a pause holds for both.
- **Answers are kept for thirty days**, "there is none" included. That nobody answered is not kept.

### Virtualization

`VirtualList` and `VirtualGrid` share one shape: a window of rows plus overscan in the DOM, a
spacer carrying the full height so the scrollbar is honest about the list's length, and the
window positioned with `transform` rather than `top` so scrolling stays on the compositor.
`VirtualList` can take a `lead` of any height that scrolls away above the first row; it is measured,
and every conversion between a row and an offset adds it.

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
