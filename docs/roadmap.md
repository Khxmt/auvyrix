# Auvyrix roadmap

Each phase ends with something that runs. Nothing is merged half-wired.

The current build is **2.5.0**. The README's status table is this file at a glance. A phase is
ticked here when its *done when* line is true and not before, which is why 4 and 6 carry a
sentence instead of a tick: both are mostly built, and the sentence says which part is not.

## Phase 0 — Scaffold ✅

Tauri 2 + Svelte 5 project, design token system, app shell (custom titlebar, nav rail,
now-playing bar), original icon set with a reproducible generator, GPL-3.0 licensing, CI.

Settings persistence in Rust (`settings.rs`, atomic writes, defaults on a corrupt file) and the
settings screen whose root lists each category and drills into it, with a working Look and Feel
page: three skins, theme, accent, gradients, density, motion, window transparency, and the
player's album-art backdrop. See [ui-skins.md](ui-skins.md) and [settings.md](settings.md).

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
reopens the stream rather than stopping, and `bit_perfect_blockers` is asserted against each of
its conditions independently. The Audio section drives real settings — device, exclusive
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

A second endpoint, Realtek onboard audio (2026-12-24), was asked which formats it accepts and nothing
was played: 44.1 and 48 kHz at 16 and at 24 bits, the latter both padded and packed. It refused 32-bit
and every rate from 88.2 kHz up.

Added later: bit-perfect mode, the reasons beside the badge, packed 24-bit, and dither at 16 bits. All
of it is tested headlessly, with a stand-in for the device's volume. **Not yet tried on hardware:** the
mode itself and the volume hand-over, packed 24-bit on a device that takes nothing else, any rate above
48 kHz, and a device without a volume of its own.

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
- Library views: albums, artists, genres, songs, folders
- Virtualized lists with alphabet fast-scroller
- Shared-element transition from list row into the player

*Done when:* a 50k-track library scrolls at 60 fps.

**Half met, and the half that is met was measured rather than asserted.** Every bullet exists
and the gates are green — `npm run check` is clean and the Rust suite passes 202 tests (3 more
are ignored: the 10k/50k measurements and the real-directory tag probe). The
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

To measure the frame rate: `npm run tauri dev`, press Ctrl+Shift+B for the bench panel,
seed 50k, then press Measure on Albums and Artists. It drives the list at 600, 2000 and
6000 px/s and reports p50/p95/p99, worst frame and dropped frames. It records
`requestAnimationFrame` intervals, which is main-thread frame delivery — the right target,
since the risk is Svelte re-rendering rows and artwork crossing the bridge — but it is not a
compositor measurement, so a clean result means the main thread kept up, not that no frame was
ever late anywhere.

What is built:

- **Albums, Artists and Genres**, each virtualized: a window of rows plus overscan, a spacer
  carrying the full height so the scrollbar is honest, and the window moved with `transform`
  rather than `top`. Loading and error state is per list (`isLoading(list)` / `errorOf(list)`):
  one shared boolean let whichever of three concurrent reloads finished first clear the flag
  while the others were still in flight, which presented as a screen stuck on an empty grid.
  A `generation` counter lets a view reset its virtual scroll when the lists are replaced
  wholesale, instead of sitting blank past the end of a shorter list.
- **Songs**, every track in one list — the only browse screen that is not an aggregate, and
  therefore the only one as long as the library itself. It streams 2,000-row pages
  (`library_tracks`, five index-served orders in `db::TrackSort`) so it is scrollable before
  the library has finished arriving, caps at 100,000 rows *and says so on screen*, and offers
  the alphabet strip only under the two alphabetical sorts. A shared `ScanStatus` note (the
  same sentence in LibraryShell, Folders and Settings) replaces three hand-formatted copies
  of the scan counters.
- **Folders**, which is now a library view rather than the phase 1 directory browse. See
  below.
- **The alphabet fast-scroller**, built from the browse list's own order — SQLite returns it
  sorted `COLLATE NOCASE`, so the stops are one pass over the keys. Only letters that have rows
  are offered; a strip that lets you press `Q` on a library with no Q is a strip that lies.
  Anything not starting with an ASCII letter files under `#`, which is a simplification rather
  than a claim: an A–Z strip cannot index Cyrillic or CJK.
- **The player screen**: a blurred backdrop (the same 320px thumbnail, scaled up — a static
  filter on a small image, never an animated one), a cover pager dragged with pointer
  capture and rubber-banding at the ends, seek, and transport. Covers slide at one constant
  size — no grow/shrink — and the badges row reserves a fixed height, so neither the covers
  nor the pager between them resize when a track change empties and refills the badges
  (measured in the running app: cover scale previously animated 0.88 → 1.0 on every Next,
  and the stage stepped ±24 px mid-transition as the badges row collapsed). The pager's covers are keyed by
  track identity and positioned by distance from the current index, so the incoming cover is
  the same element before and after a commit — no image swap, no scale snap at the end of a
  slide. Hero and flanking covers are served by a 720px rendition (`<key>_720.jpg`) rather
  than the 320px browse thumbnail, which upscaled to a 420px hero — further on any display
  scaled past 100% — and read as blur; the backdrop stays on the 320px thumb, where the blur
  is the point. The shared-element FLIPs pin `transform-origin: 0 0` in their animation
  keyframes (the math always assumed it; nothing ever set it), and a screen opening under a
  FLIP drops its entrance translate so the measured destination stops moving mid-flight.
  Hiding the player fades and drops it out over `--t-med` — the entrance lift reversed —
  instead of unmounting in the same tick; the shell keeps the view mounted for the exit
  (reopening mid-fade reverses cleanly), and reduced motion collapses the wait to 1ms.
  Neighbours rest at 70% opacity: at 45% they read as haze over the blurred backdrop
  rather than as covers.
- **Right click is the app's, in both documents.** `src/lib/contextmenu.ts` cancels the
  webview's own menu: Reload throws away the session the window is holding, Save as offers to
  write the page to disk, and the menu is the one thing that gives away that the window is a
  browser. It cancels the *default* menu only — the event still reaches the app, so an element
  that wants a menu of its own gets one, and the listener is in the capture phase so a handler
  that keeps the event to itself still loses the native menu. `data-native-menu` opts a subtree
  back in, for a text field where the platform's cut and paste is worth more than the quiet.
- **The shared-element transition**, as a chain rather than one jump: an album tile grows into
  the detail screen's cover, and that cover grows into the player's hero. Both are FLIPs on
  `transform` alone, with the duration read from `--t-slow` at run time so the reduced-motion
  collapse applies to them too.

### Folders, and what fixing it found

Folders was the last screen reading the disk instead of the library, and it showed: a real
folder of 294 files listed 294 file names, no artist, no album and no cover, while every one
of those files carried all four. It is now built from both sources, each answering only what
it can. The directory listing says which files are *there* — including ones the scanner has
not reached — and the library says what each one *is*. A file never disappears for being
unindexed, and never shows a file name where a real title exists. The screen also walks now:
subdirectories are listed, the breadcrumb goes back up, and a folder outside every configured
root says so and offers to index itself rather than silently showing names.

Pointing the pipeline at that folder is also what found three tag-reading bugs, none of which
any synthetic fixture would have produced. They are measured, not asserted — `AUVYRIX_SCAN_DIR`
runs the whole pipeline over a real directory and prints its coverage:

```sh
AUVYRIX_SCAN_DIR="C:\Users\you\Music" cargo test \
  --manifest-path src-tauri/Cargo.toml --lib \
  a_real_directory_of_music -- --ignored --nocapture
```

| Field | Before | After |
|---|---|---|
| title | 100% | 100% |
| artist | 99.3% | **100%** |
| album | 98.3% | 99.0% |
| year | 60.2% | **96.9%** |
| artwork | 99.3% | **100%** |
| duration | 99.3% | **100%** |

- **Only the primary tag was read**, and 115 of 294 files kept their release year in an ID3v1
  trailer and nowhere else — the tagger wrote a date frame ID3v2.3 does not define, or lofty's
  v2.3 date handling dropped it on the way through. Fields now fall back tag by tag, each field
  independently: an ID3v2 title beside an ID3v1 year yields both, where picking one tag meant
  choosing which half of the metadata to lose. 96.9% is the ceiling here, not a shortfall —
  the remaining nine files carry no date tag at all.
- **Two MP3s read as completely untagged** because lofty sniffed them as AAC. Both carry a
  long ID3 tag followed by junk whose first sync-looking bytes are `FF F9`: a valid ADTS sync
  and an invalid MPEG layer. The parse then failed on the sample-rate index and the files came
  back with no tags, no artwork and no duration — on screen, indistinguishable from an untagged
  file. The sniff still goes first, but when it fails and the extension names a different
  container, the extension gets its turn.
- **A failed tag read was silent.** It is logged now. "Untagged" and "unparsed" look identical
  in the UI and are completely different problems, and the second one is a bug in here.

Three smaller corrections went with them: track and disc *totals* are read, so a row can say
`2/15`; values a file stored more than once — including ID3v2.4's NUL-separated form, which
used to arrive welded into one name belonging to nobody — are joined rather than truncated to
the first; and an ALAC file in an MP4 container is no longer labelled `aac`, which had a
lossless rip reading as lossy while the decoder reported `alac` for the same file.

Schema v3 carries the folder and path indexes these need, in the collation the queries use —
the same lesson v2 learned, applied to `WHERE folder = ? COLLATE NOCASE`. `track_by_path` now
matches case-insensitively too: Windows paths are case-insensitive, and the two sides of that
lookup are spelled by different people — the scanner stores what its walk produced, the
Folders view asks with what the user typed. A binary match dropped the artwork of every file
whose spelling disagreed, which looked exactly like a file with no cover. The `UNIQUE(path)`
constraint stays binary, since changing it needs a table rebuild; what actually created
duplicate rows was adding one folder twice under two spellings, and `library_add_folder` now
refuses a root that only differs in case or nests inside another.

The Folders screen then produced one more bug of a different kind, found only by running the
app: its `.list` was a block container, so the `VirtualList` viewport — which sizes itself with
`flex: 1; min-height: 0` — grew to its spacer's full height. On the 294-file folder that is
roughly 15,000 px: `clientHeight` reported the whole list, so every row rendered with its
artwork at once and the page scrolled the header away. Nothing was wrong that a type system
could see. Fixed with a flex column on `.list`, plus a dev-only warning in `VirtualList` and
`VirtualGrid` when a viewport exceeds 200 rows, so the next occurrence is loud instead of
silent.

### Songs, and schema v4 — the fixes that could not reach the library

The coverage table above is a *pipeline* measurement: a fresh in-memory database, so every
file is read. The already-indexed library told a different story — year coverage stuck at
60.2% and `track_total` NULL on all 294 rows, exactly the table's *before* numbers. The cause
is the change check: `changed_paths` skips any file whose size and mtime match the database,
which is correct for files nobody edited and wrong for files the *reader* now reads better.
The three tag fixes above changed nothing for any library indexed before them.

Schema **v4** closes that hole: a `tag_rev` column (pre-v4 rows default to 0),
`tags::TAG_REV = 1`, and the change check now also re-reads a row whose stamp is behind the
reader. One scan re-reads everything and then goes quiet. The same migration adds the three
indexes the Songs screen sorts by (`title`, `added_at`, `duration`, each with a trailing `id`
so every order is total). Bumping `TAG_REV` when `tags.rs` changes is now a stated rule in
`CONTRIBUTING.md`, because the next reader fix will otherwise ship the same way this one did.

Re-measured after v4, rather than carried forward: the pipeline test re-run on the same
294-file folder reproduces the table exactly (100% title/artist/artwork/duration, 99.0% album,
96.9% year, plus `track_total` on 25.2% and 181 distinct covers). The real library — 922 tracks
across the four configured folders — after one post-v4 rescan: every row stamped
`tag_rev >= 1`, year on 904 tracks (98.0% of that wider set), track totals on 149, artwork and
duration on all 922. Disk housekeeping went with it: `checkpoint_truncate` at scan end and app
exit, `reclaim_if_bloated` (VACUUM past a freelist threshold) at open, and an orphan-thumbnail
sweep. The database that measured 49 MB with a 48 MB WAL behind 294 real tracks now sits at
2.41 MB with an empty WAL — the seeded-bench bloat that prompted the work is gone, and the
clear-seeded path runs the same reclaim so a bench run cannot leave it behind again.

`TAG_REV` is now 2, for the rendition backfill rather than a reader change: the bump re-reads
every file once so each cover gains its 720px rendition beside the 320px thumb (tag output is
unchanged; see `library/artwork.rs`).

Deliberately carried, and not done here: the track rows play in place rather than navigating, so
the transition runs from a cover rather than from a row; the explicit, user-edited queue is
still phase 6, and the list on screen is still the list that plays; nothing on these screens
infers `bitPerfect` — the player's badge is written from the engine's event and from nothing
else; a multi-artist tag is joined for display rather than split into separate Artists rows,
which would change what an artist *is* and belongs with its own schema and screens; and a genre
of `Genre: ` stays a genre, because deciding a tag is nonsense is guessing, and this library
does not guess.

### Shuffle and repeat, brought forward

These were held back from phase 4 on the grounds that they belong to the real queue. That was
the wrong call for a player people actually listen to, so they are in now — against the
stand-in list in `src/lib/stores/playlist.svelte.ts`, not against a queue that does not exist
yet. Each control is a menu rather than a cycle, because "this song" and "this category" are
different enough that pressing a button twice to find out which one you are in is not an
interface:

- **Repeat** — off, this song, or this category (the list that is playing).
- **Shuffle** — off, songs (randomise the list that is playing), or library (a random run
  drawn from the whole library, `library_random_tracks`).

Three things about it are limitations rather than choices, and are stated here instead of
being discovered:

- **Repeat-one has a gap at the loop point.** `engine.rs`'s `set_next` refuses to arm the file
  already playing as the gapless next — looping one file needs the open decoder rewound, not a
  second decoder opened — so the track ends, stops, and is reloaded. Repeat-*category* has no
  gap, because the track it wraps to is a different file and the hint arms normally. A
  seamless single-track loop is an engine change, and it is phase 6's to make.
- **The modes are session state.** They reset on restart. Persisting them needs a `settings.rs`
  field and a settings-schema bump, which is its own change rather than a rider on this one.
- **A library shuffle has no order to go back to.** Shuffling the list on screen can be undone,
  because the order it arrived in is kept. A library-wide run arrives already shuffled by
  SQLite, so turning shuffle off afterwards means "do not shuffle the next list", not "put
  this one back".

Shuffle moves the playing track to the front and permutes the rest behind it, so turning it
on does not interrupt what you are listening to and the whole list is still to come. (It first
left the track where it was, so shuffling at the last track played nothing after it.) Clicking
a row with shuffle already on plays *that* row — a shuffle that answers a click with a
different track reads as a bug in the shuffle.

## Phase 5 — DSP ✅

- 10-band graphic EQ, 31 Hz – 16 kHz, cascaded RBJ peaking biquads, ±12 dB
- Parametric mode (per-band frequency / Q / gain)
- Low and high shelf tone controls, preamp, limiter
- ReplayGain, crossfade, balance
- Coefficient interpolation over ~20 ms to prevent zipper noise
- Direct-manipulation EQ curve over the band sliders; preset chips

*Done when:* biquad response matches analytic values in tests and the curve drags smoothly.
**Met.**

**All of it is in.** What is built:

- **The chain**, under `audio/dsp/`, between the resampler and the level: tempo, preamp and
  ten octave bands, bass and treble shelves, balance and stereo width, and a peak limiter —
  in that order, which is argued for in `dsp/mod.rs`. Coefficients ramp onto their new values
  over ~20 ms, so a dragged fader is heard moving rather than clicking, and a section that has
  arrived takes a cheaper settled path until the next change.
- **Tempo** is a WSOLA time-stretch, not a resample: 0.5x to 2x with the pitch held. It is the
  one stage that changes how many frames there are, which is why the position readout counts
  the *track's* own time and not device frames.
- **Crossfade**, 1 to 12 seconds, as a real overlap: a second decode path brings the incoming
  track to the device's format and the two are mixed on an equal-power curve, so the loudness
  holds across the join. Both tracks have to be on one device clock — an exclusive stream
  cannot change rate under a playing buffer — and a next track at another rate takes the
  existing format-switch path instead.
- **ReplayGain**, reading the values the file itself declares. Track and album gains and
  peaks are parsed from the tags lofty already maps (`REPLAYGAIN_*` in Vorbis/FLAC/ID3,
  the iTunes atoms in MP4), stored by the scanner (schema v5, `TAG_REV` 3), and read
  again by the engine when a track opens — the file actually playing is the authority,
  indexed or not. The mode picks track or album gain; a listener preamp rides on top;
  prevent-clipping caps the result at `1/peak` for the mode in use. No tag for the mode
  means no gain at all, preamp included. It is a stage of its own in front of the chain
  rather than inside it, because a crossfade's two sides each carry their own track's
  gain into the mix; its settled-at-unity bypass joins the chain's in the bit-perfect
  claim, and its gain changes ramp over ~20 ms like every other level here. The engine
  reports the gain actually applied on the snapshot (`replay_gain_db`), the declared
  values ride on the track snapshot, and the panel displays both without computing
  either.
- **Parametric mode.** The same ten sections, with each band's centre (20 Hz – 20 kHz,
  log-placed) and Q (0.2 – 18) its own setting, edited for a selected band under the
  faders. Graphic mode remains the shipped default and ignores the stored placement
  rather than erasing it, so switching modes back and forth loses nothing. The engine
  resolves mode into effective centres/Q before the sections are tuned, and a band the
  rate cannot carry still becomes a pass-through.
- **A draggable curve.** Dragging the drawn response sets the gain of the band nearest
  the pointer, through the same store setter the faders use — one writer, so the two
  controls cannot disagree. The curve redraws from the same cookbook formulae the
  engine builds its coefficients from, in whichever mode is active, so what is dragged
  is the shape being heard. The faders remain the keyboard and precise path.
- **The windowed-sinc resampler.** Shared mode converts with a Blackman-windowed sinc
  kernel (16 zero crossings per side, cutoff at the lower rate's Nyquist), holding the
  passband flat where linear interpolation rolled it off. Emission is delayed by the
  kernel half-width, which is what keeps block-splitting bit-identical; the engine
  flushes the tail at EOF and before a gapless swap, so converted tracks lose nothing
  at their ends. Unit ratio is still an exact bypass.
- **Honesty**, which is the part that matters: `DspChain::is_bypass` is a third condition in
  `bit_perfect_blockers`, and it reports false while a filter is still ramping back to flat as
  well as while one is engaged. A crossfade takes the claim off for the length of the
  transition. The master switch sets every stage neutral rather than skipping the chain, so a
  bypass is a bypass.
- **The panel**, `src/lib/dsp/`, rendered in two places from one component: whole on the DSP
  page in Settings, and in the full-screen player as two see-through modals, Equaliser and
  Sound, each behind a key in the header (`DspModal.svelte`). Ten faders, a preamp, a drawn
  response curve and thirteen presets; then one rack holding the ReplayGain, tone and limiter
  switches over bass and treble as a large pair, with ReplayGain preamp, balance, width and
  tempo beside them.
- **The indicator lamps**, `src/lib/dsp/Led.svelte`: one beside the equaliser, tone and
  limiter switches and the crossfade heading, and one set into the player's surface under each
  of the equaliser and Sound keys, which are the two visible with both modals shut. Each reports
  whether what it stands beside is in the path — the Sound key's, anything in that modal — and each takes a colour of its own (`ui.led_*` in the settings file). They
  are appearance, not processing — see `docs/settings.md`.
- **The level meter**, `src/lib/player/LevelMeter.svelte` over `audio/meter.rs`: a left and a
  right column of square LEDs standing under the player's Equaliser and Sound keys, 31 steps of
  1.5 dB and a red one that lights only when a sample is driven past full scale. It reads the
  engine's output, level included, and is timed to what is heard rather than to what has been
  decoded. Its switch is on the DSP page and in the Sound modal.

Headless: biquad magnitudes are asserted against the analytic figures at every band, gain and
rate (and every band is checked for pole stability); each stage is asserted to be
sample-identical when neutral; the chain is asserted not to claim a bypass while ramping; and
two end-to-end renders through the file sink check that a preamp actually changes the samples
*and* takes the claim off, and that a crossfade comes out shorter than the two tracks butted
together by the length of the fade. ReplayGain adds its own layer: the gain maths (mode
selection, preamp, the peak cap, absurd tags) and the ramp are unit-tested, tag parsing is
tested through a real MP3 carrying a `TXXX` frame, and an untagged file rendered through the
engine with Track mode engaged is asserted sample-identical to its source with nothing
reported applied. What no headless fixture can do is render decodable audio that also
carries ReplayGain tags, so the tagged-file path through the engine to the device is
verified by the unit layers it composes, not by a render — listening on a tagged library
remains the check that closes it. Parametric placement is asserted at the placed centre
(not the octave one) and through settings sanitisation; the resampler asserts unit-ratio
exactness, block-split identity, flushed tail counts, and a 10 kHz sine keeping its
amplitude through a 48→44.1 kHz conversion. The curve drag itself is a pointer path with
no headless harness, so its smoothness is a listening-and-dragging check in the running
app, like the phase 4 frame rate.

## Phase 6 — Queue, playlists, OS integration ✅

- Play queue — explicit and user-edited, replacing the phase-4 stand-in list; the shuffle and
  repeat modes built above move onto it, and gain a seamless single-track loop
- m3u / pls import and export
- SMTC now-playing (Windows media overlay)
- Global media keys, tray icon, single instance, file associations

**All of it is in.** The play queue, saved playlists, m3u/pls, the window half (tray icon,
single instance, background playback, mini player) and the OS half: the SMTC now-playing
overlay with the hardware media keys routed through it, and installer file associations whose
paths play on first launch or are handed to the running instance.

What is built:

- **A mini player in four sizes**, chosen from a button left of minimize or from the tray:
  220x220 and 320x320 squares, a 420x96 strip, and a 280x72 strip that is the cover and the
  three transport keys and nothing else. It is a **second window** — borderless, transparent,
  always on top, off the taskbar — built the first time it is asked for and then hidden and
  reshown rather than rebuilt, so switching sizes does not pay a webview's startup. The main
  window hides while it is up. Its size and its position on screen are remembered, and a
  position on a monitor that is no longer attached is forgotten rather than restored to
  coordinates nothing draws.
- **It is dragged by its whole surface**, which is one attribute: `data-tauri-drag-region="deep"`.
  Bare, Tauri drags only when the element carrying the attribute is itself what was clicked —
  and here the cover fills the window with the panel over its foot, so every click landed on a
  child and the window did not move at all. Tauri's walk stops at the first clickable element
  it meets, which is what keeps the transport keys, the chrome chips and the seek bar clickable
  inside the region, and the cover is `draggable="false"` so a press-and-move tears off no
  ghost image. The small square shows the cover alone and reveals its panel on hover, the way
  the chrome chips already did; the other three sizes keep their controls on screen.
- **Opening it happens off the main thread**, and that is a correctness rule rather than a
  preference. Building a webview blocks until the event loop has created it, so asking for one
  from the thread that runs that loop deadlocks WebView2 and the whole app with it (wry#583) —
  which is what picking a mini size did, the first time in every session. `window_enter_mini`
  is `#[tauri::command(async)]` so Tauri runs it on a worker, the tray's menu handler hands the
  switch to a thread of its own because a menu handler cannot be made `async`, and a mutex in
  `os::window` serializes the two so the second pick finds the window the first built instead
  of racing it to build a second.
- **Closing keeps playing.** The close button hides every window and leaves Auvyrix in the
  notification area. This is intercepted in Rust on `CloseRequested`, not in the title bar, so
  Alt+F4 and a close from the taskbar behave the same way — the webview never sees those.
  `ui.close_action` switches it back to a plain quit, and a tray that failed to build switches
  it back regardless of the setting: hiding the last window with no icon to bring it back
  leaves a process the user can hear and cannot reach.
- **The tray menu**: the playing track as a disabled label, Play/Pause, Previous, Next, Show
  Auvyrix, the four mini sizes as a submenu, and Quit. The label and the Play/Pause text follow
  the state pump, which already skips an unchanged snapshot, so the menu costs nothing while
  the engine is idle.
- **One instance per machine**, via `tauri-plugin-single-instance`. Not decoration: with the
  close button hiding to the tray, launching the shortcut again is the normal way back, and a
  second process would fight the first for the exclusive WASAPI endpoint and write into the same
  SQLite WAL.

- **The queue itself** (`queue.rs`). An explicit, user-edited list in Rust, behind one
  mutex, replacing the phase-4 stand-in in the frontend. Every surface asks the same
  object what follows the current track: the main window's transport, the mini
  player's arrows, the tray menu, and the state pump. The pump is the load-bearing
  part — it already samples the engine at 60 Hz, so it is what re-points the queue
  and re-arms the gapless hint when the *engine* advances by itself at a boundary,
  and what advances past a track that ran out with no hint armed. Both used to need
  the main window's webview alive; neither does now, so a hidden app keeps its place
  in the list indefinitely, not for two more tracks.
  - Shuffle is a play order, not a second list: tracks are stored as they arrived
    and a permutation plays over them, so turning shuffle off is resetting the
    permutation to the identity and edits (enqueue, remove, move) renumber it
    rather than copying a list that can drift. The phase-4 semantics carry over —
    the playing track keeps playing when shuffle turns on, a clicked row plays even
    with shuffle on, and a library-wide shuffle has no order to go back to.
  - Repeat-one is now seamless. The engine's `set_next` used to refuse the file
    already playing, on the grounds that looping it would need a rewind; a second
    decoder on the same file is independent of the playing one, so the refusal is
    gone and the queue names the current file as its own hint. Verified the way
    the gapless test verifies anything: `naming_the_playing_file_as_next_loops_it_
    without_a_stop` renders the track twice through the file sink, sample for
    sample, with no stop between. The pump re-arms the hint when it sees the
    position restart, because the swap that carried the loop consumed it.
  - Repeat and shuffle persist (the `playback` settings section, seeded into the
    queue at startup). The queue's contents do not: they are session state, and a
    list restored from nowhere would be music nobody asked to hear again.
- **Saved playlists** (schema v6) and **m3u/pls**. A playlist stores the queue row as
  saved — path plus display fields, copied rather than joined to `tracks` — so it
  keeps working for files outside every indexed folder. The file formats live in
  `queue.rs` as pure parse/write functions: extended m3u (`#EXTINF`) and plain
  entries, numbered pls keys, paths resolved against the playlist's folder and
  written relative to it when inside it. Import reads are bounded (16 MiB); export
  writes by the target name's extension. The Playlists view creates from the current
  queue and has a **Custom playlist** tab beside the saved list, with a list/grid view
  switch: list rows carry a 2x2 mosaic of random covers from the playlist's songs and
  grid cards carry a 3x3 collage of up to nine, both sliding between pages so every
  fetched cover is shown. Pick a playlist or
  create an empty one, search the library or append the current queue to add songs,
  delete individual entries, move them up/down, and sort by title, artist or length.
  Edits rewrite the saved positions atomically and return the order Rust stored; the
  tab's Play action still loads it as the queue. Queue rows and recent rows carry a
  3-dot menu that appends that track to any playlist (or creates one with it), and
  the now-playing bar and full player carry the same menu for whatever the engine
  is playing. Destructive clears and deletes go through a confirmation dialog;
  completed actions and failures raise floating toasts through one portalled host
  above popups, composed from theme and skin tokens so they follow every appearance
  axis and reduced motion.
- **Recently played** (schema v7) is the Queue page's second tab, next to the current queue.
  The state pump writes a row when the engine actually starts a track — one row per path,
  stamped with the latest play, carrying the queue-row display fields — so the history is
  right even for plays started from the tray or mini player. It is never cleared
  automatically, survives restarts in the library database, shows the last 7 days (older rows
  stay stored), and its Clear button is the only thing that deletes. Each row plays the list
  as a new queue and has a 3-dot menu to append that song to a saved playlist (or create one
  with it).

- **The media overlay and global media keys** (`os/media.rs`). `SystemMediaTransportControls`
  is what Windows 10/11 draws in the media flyout and the taskbar's thumbnail controls, and it
  is how hardware media keys reach an application: Windows sends `ButtonPressed` to the active
  session rather than to a window, so the keys work while Auvyrix is hidden in the tray and
  another window has focus. No low-level hook and no `RegisterHotKey` — both would steal the
  key from whichever player is actually the active session. Play, Pause, Stop, Next and
  Previous are wired through the same Rust helpers the tray uses (Stop records the
  user-requested stop so the pump does not read it as a track ending; Next/Previous step the
  queue with the restart rule).
  - What the overlay shows: title, artist, album, playback status, and the timeline (position
    and length). The track and state are pushed when they change, read off the same snapshot
    diff as the tray; the position is re-synced once a second while playing, so a seek shows up
    without hopping the UI thread sixty times a second. All SMTC writes run on the UI thread via
    `run_on_main_thread`; the interop is created in `setup`, and a failure to create it is
    warned and survived like a missing tray.
  - Not attached: artwork. The updater wants a WinRT stream reference built from a
    `StorageFile`; the overlay shows the app icon tile, which is a gap rather than a claim.
- **File associations** (`os/open.rs`). The installer registers FLAC, MP3, M4A, AAC, WAV/WAVE,
  AIFF/AIF and Ogg with Windows (`bundle.fileAssociations` in `tauri.conf.json`); an installed
  Auvyrix appears in Explorer's "Open with" for those files. `.mp4` is deliberately left out
  of the installer list because the extension belongs to video players too, though passing one
  on the command line still works — the filter is `library::is_audio`, the same decoder list
  the scanner uses. Two routes deliver a path and both go through the same code: a first
  launch reads `std::env::args_os` in `setup`, and a second launch while Auvyrix is running
  arrives in the single-instance plugin's callback, which plays the file(s) and shows the
  window. The opened files replace the queue as a fresh list (the same as clicking a track),
  under the source label "Opened file(s)"; the item shows the file name until the engine's tag
  read supplies the real metadata. Arguments that are not existing decodable audio files are
  ignored.

Limitations, stated rather than discovered:

- **The queue is session state.** Repeat and shuffle persist, the list does not — see
  above. A saved playlist is the durable form of a list worth keeping.
- **Recently played displays the last 7 days; rows are not pruned.** Older entries stay in
  the table until the user clears the history, so widening or changing the window later needs
  no migration. The tab reads a bounded 500 rows newest-first.
- **Removing the playing track untracks it; playback continues.** The queue no longer
  claims the file, so nothing is armed after it and the Queue view shows no current
  row. Stopping it would be worse: the user removed a row, not pressed stop.
- **Ctrl+Q is in-window only.** It quits past a close button set to hide, and it is the keyboard
  equivalent of the tray's Quit. Media keys (play/pause/stop/next/previous) work globally
  through SMTC, but Ctrl+Q is not a shell hotkey, and Windows routes media keys to the active
  media session — if another player takes over, the keys go there until Auvyrix plays again.
- **File associations come from the installer.** `tauri dev` and a copy run from a folder
  register nothing, so files are played by passing them on the command line (Windows'
  "Open with") — that route still works. Whether Auvyrix becomes the double-click handler is
  the installer's registration plus Windows' choice.
- **The overlay has no artwork thumbnail**, and what the SMTC/media-key path does needs a real
  desktop session to see. Headless tests cover the argv filter, the overlay facts and the
  timeline tick conversion; SMTC registration, button delivery and installer registration are
  unchecked here.

### Hotkeys, added after phase 6

In-window keys for the transport, the pages, search and lists, in both windows; the table is in the
[README](../README.md#hotkeys). None of it is global, for the reason `os/media.rs` gives: the media
keys already reach the active player, and `RegisterHotKey` would take a combination from every other
program.

Holding Shift+→ moves the bar on every repeat and seeks once, when the key has been quiet for 200 ms.
A seek reopens the output device, and thirty of those a second is not a fast-forward.

Limitations: the keys cannot be rebound. The mini player has no shuffle or repeat key, because its
window does not mirror the queue and could not say which way it was switching.

### The visualiser, added after phase 6

MilkDrop behind the full-screen player and the mini player, in no phase's plan. How it is put
together, and why the CSP and the output callback are untouched by it, is in
[architecture.md](architecture.md#the-visualiser).

The suite tests that the waveform waits until its audio is heard and that watching it leaves the
rendered output byte-identical. That every preset loads and draws under the app's own CSP was
checked by running them in a release build, not by a test. The thirty were chosen from 158 rendered
candidates, leaving out those that flashed more than three times a second across a quarter of the
picture. That was measured on a synthetic beat at the default sensitivity, so it is a filter and not
a guarantee, and the settings page says so.

Not included: loading `.milk` files, which would need the run-time compilation the CSP rules out, a
window of its own, and favourites.

### First run, languages and a clock, added after phase 6

A loading screen, a setup page that asks for a language, a country and an optional nickname, and six
hints that point round the window. Everyone sees the setup page once, including people who already
had Auvyrix; the choices are then under Settings → General. The interface and the tray menu are in
English and Tagalog, and the clock is in the title bar and on Discover. How it is put together is in
[architecture.md](architecture.md#the-first-run).

Limitations: errors from Rust and Windows stay in English, and so do the installer and the names of
audio things that are the same in both languages. The Tagalog has not been checked by a second
reader. The type check catches a missing translation, not a wrong one.

### Touch screens on Windows, added after phase 6

- A tap plays, a long press or ⋮ opens the menu, and a mouse click still only selects
- Rows and controls grow while a finger is in use, in every skin, and shrink back for the mouse
- Controls drawn on hover are always drawn, and cannot be pressed while they are not
- The title bar and the mini player are moved by finger

**Not verified on a physical touch screen.** The taps, the long press, the scrolling and the sizes were
checked with simulated touch in Chrome. Moving the window by finger has not been seen to work anywhere yet.

## Phase 7 — Streaming

**The first three of five stages are built, and Jamendo from the fifth.** The design, and what those
turned out to be, is in [streaming.md](streaming.md). The sources are open catalogues, public feeds, and servers the listener
runs. None needs a subscription, and only Jamendo needs a sign-up, for a free developer ID. All of them
play through the same queue and engine as a file.

Five stages, each ending with something that runs.

### 7a — Stream an open catalogue ✅

- Ranged transfer into a cache file that the decoder reads while it is still arriving
- Opening, seeking and pre-opening moved to a worker, so the engine thread never waits on a network
- Internet Archive: search, album pages, playback, gapless between tracks
- The uploader's own recording details on the album page: what it was recorded from, and its history
- A home page: a greeting for the time of day, a featured concert, shelves to browse, and a picture
  for each album, artist and track where the source has one
- Search answers remembered, a source's request to slow down honoured, and a setting to play the
  smaller file on a limited connection

*Done when:* a FLAC from the Archive plays, seeks past what has been fetched, and Pause and Stop
answer while the connection is stalled.

The first two were done in the running app against the Archive, 2026-12-22. The stall is a test: the
engine is fed from a local server that goes silent, and Pause and Stop answer within 250 ms. Still to
be seen by hand are an unplugged network and the bit-perfect badge on a streamed FLAC.

### 7b — Save ✅

- Save a track or an album from the transfer that is playing it
- A Downloads page with pause, resume and cancel, kept across a restart
- Checksum, tags, cover, and an entry in the library

*Done when:* an album saved while it plays is in the library, with each file fetched once.

### 7c — Convert ✅

- Lossless sources to M4A lossless (ALAC), M4A (AAC) or MP3. A trial found Windows' AAC and MP3
  encoders good enough and its ALAC encoder able to crash the app, so ALAC has an encoder of its own
- The source's own file stays the default, and a lossy source is never converted
- Each file compared with its source before it is kept, and no silence added between tracks

*Done when:* a converted album plays in Auvyrix and in another player with its tags and cover, and an
ALAC file decodes to exactly the samples of its source.

### 7d — Radio and podcasts

- Internet radio — Radio Browser, keyless, mirror-aware, with the station's live titles
- Podcasts — RSS subscribe, offline download, resume position

*Done when:* a station plays for an hour and shows its titles, and an episode saved for offline
listening resumes where it stopped after a restart.

### 7e — More sources

- Subsonic / Navidrome / Jellyfin — the user's own server
- DLNA / UPnP — SSDP discovery and ContentDirectory browse
- Jamendo — Creative Commons music, with the listener's own free developer ID. To play and not to
  save. **Built**, ahead of the others because it depends on none of them: [jamendo.md](jamendo.md) says
  how, and [jamendo-client-id.md](jamendo-client-id.md) how a listener gets an ID. Not to be released
  before Jamendo has answered whether an ID for each listener is right

*Done when:* each one browses and plays.

## Phase 8 — Release

NSIS and MSI installers, signed builds, release notes, screenshots, user documentation.

The version number does not wait for this phase: **2.5.0** names the build, not a published
release. `npm run tauri build` already produces an NSIS and an MSI installer, because that is
configured in `tauri.conf.json` — what phase 8 adds is the signing, the release notes, the
screenshots and the user documentation that turn a build into something to hand to someone.

## Android — planned

An Android build with the same interface, engine, library and streaming. It is a design so far and nothing is
built: [android/README.md](android/README.md). It has stages of its own, A0 to A6, in
[android/roadmap.md](android/roadmap.md), and none of the phases above waits for it.

## Explicitly out of scope

- **DSD/DSF, WavPack, APE, Musepack** — no decoder in the current backend. Revisit if a
  maintained Rust crate appears, or behind an optional FFmpeg feature.
- **ASIO** — WASAPI exclusive already hands the driver the same samples, so it would add a second
  backend and a licence to keep track of, and change nothing that can be heard.
- **Fetching music from Spotify, YouTube, Deezer, Tidal and other commercial services**, directly
  or by matching their links to audio found elsewhere. It copies recordings without permission and
  in some cases means removing encryption. See [streaming.md](streaming.md#what-counts-as-a-source).
- **Anything derived from a proprietary player.** See [CONTRIBUTING.md](../CONTRIBUTING.md).
