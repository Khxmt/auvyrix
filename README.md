<div align="center">

<img src="assets/breathing-logo.svg" width="132" alt="Auvyrix breathing pulse logo">

# Auvyrix

**A bit-perfect lossless music player for Windows.**

Free and open source · Rust + Tauri · GPL-3.0

[Features](#features) · [Building](#building) · [Documentation](#documentation) · [Roadmap](docs/roadmap.md) · [License](#license)

</div>

---

Auvyrix is a desktop music player built for people who care how their music actually sounds, and
who also want an interface that doesn't look like it shipped in 2006. The audio engine is native
Rust with a real-time-safe output path and WASAPI exclusive-mode support; the interface is a
modern, animated Svelte front end.

## Status

**Version 2.5.0.** Phases 0 to 3 are done and verified on hardware. Phase 4 is built and its
browse queries are measured; its one remaining gate is a frame-rate figure nobody has watched
yet, so the phase stays unticked. Phase 5 (DSP) and phase 6 (the Rust-side queue, saved
playlists, mini player, tray and background playback, SMTC now-playing, global media keys and
file associations) are built. Of streaming (7), the first three stages are built: searching the
Internet Archive, playing what is found, saving it to the library and converting it. So is playing from
Jamendo, out of the fifth. Radio, podcasts, the user's own
servers and release engineering (8) are outstanding, which is the honest shape of this build: a player that browses a 50k-track library,
plays a queue it owns in Rust, and renders bit-perfect when all four conditions hold — exclusive engaged, the DSP
chain bypassed, the device accepting the source's exact rate and depth, and the digital volume at unity,
which the shipped 75% default is not. Bit-perfect mode in the Audio settings sees to all but the device's part
([the conditions in full](docs/architecture.md#the-bit-perfect-conditions)). That mode is new in 2.5.0 and
tested headlessly only: it has not yet been tried on hardware.

See [`docs/roadmap.md`](docs/roadmap.md) for each phase's "done when" and what is deliberately
carried, and [`docs/architecture.md`](docs/architecture.md) for how the halves fit together.

| Phase | Area | State |
|---|---|---|
| 0 | Project scaffold, brand system, settings and skins | done |
| 1 | Audio engine core (decode, shared output) | done |
| 2 | WASAPI exclusive + bit-perfect path | done |
| 3 | Library: scan, tags, artwork, search | done |
| 4 | Player and library UI | built; browse queries measured, frame rate not |
| 5 | DSP: equalizer, tone, ReplayGain | done |
| 6 | Queue, playlists, OS integration | done |
| 7 | Streaming and downloads: open catalogues, radio, podcasts, your own server | first three of five stages built: playing, saving and converting from the Internet Archive. Jamendo built, to play only |
| 8 | Packaging and release | planned |

## Features

Built unless a group says otherwise. The roadmap names the phase each one belongs to.

**Playback**
- Bit-perfect WASAPI exclusive output with automatic sample-rate switching
- A bit-perfect mode that bypasses all processing and hands the volume to the device, where the device
  has a hardware volume of its own. Whenever playback is not bit-perfect, the engine's reasons are shown
- 24-bit output both padded and packed into three bytes, which is all that some USB devices accept
- Dither when processed audio is output at 16 bits; untouched samples are never dithered
- Gapless playback, including a seamless repeat-one loop
- An explicit, editable play queue in Rust, with shuffle and repeat that persist
- Saved playlists, with a list/grid view switch — list rows show a 2×2 mosaic and grid
  cards a 3×3 collage of random covers from the playlist's songs, both sliding through
  every fetched cover — m3u/pls import and export, a Custom playlist tab to add songs,
  delete entries, reorder and sort, and a 3-dot add-to-playlist menu on queue rows, the
  now-playing bar and the full player
- Recently played history (last 7 days, saved across restarts, cleared only by the user), with a per-song menu to add it to a playlist
- FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis
- Real-time-safe engine: no allocation on the audio callback

**Processing** — phase 5
- 10-band equalizer (31 Hz – 16 kHz) with presets, a draggable response curve, and a
  parametric mode placing each band's frequency and Q
- Bass/treble shelves, preamp, limiter, balance and stereo width, tempo with pitch held
- ReplayGain from the file's own tags (track or album gain, preamp, clipping prevention)
- Crossfade between tracks on an equal-power curve; windowed-sinc sample-rate conversion
  for shared mode
- The DSP panel in the full-screen player as two see-through modals — Equaliser and Sound —
  behind header keys, whole on the DSP page in Settings
- Per-stage indicator lamps showing whether the equaliser, tone, limiter or crossfade is in
  the path, each with its own colour
- An output level meter under the player's Equaliser and Sound keys: left and right LED
  columns in 1.5 dB steps, red only when a sample is driven past full scale. It reads the
  engine's output level included, timed to what is heard rather than what has been decoded,
  and metering only reads samples — it cannot take a stream off the bit-perfect path

**Credits and support** — under Settings → General
- Every library that ships, with its licence text, in a list generated from the build itself
- A Ko-fi link and a Solana address for anyone who wants to support the project. Nothing is sent anywhere
  until the link is opened

**First run and language**
- English (US) and Tagalog, switchable without a restart, in the tray menu as well. Error messages
  from Windows and the audio engine stay in English
- A setup page, shown once, for the language, the country the clock follows and an optional nickname
  for the greeting. It can be skipped, and all of it is under Settings → General
- A clock in the title bar, in the country's time zone and its 12 or 24 hours
- Six short hints round the window after setup, which can be shown again

**Appearance**
- Three interface skins (`aurora`, `deck`, `mono`) selectable at runtime
- Dark, light, and follow-system themes; comfortable or compact density
- Custom accent colour, with the whole accent family derived from it
- UI gradients off, soft, or vivid
- Window transparency using Mica or Acrylic, reporting what Windows granted
- Album art as a blurred player backdrop, or the plain cover
- Reduced-motion preference, independent of the OS setting
- The breathing pulse brand mark can be stilled in Look and Feel ("Logo breathing");
  reduced motion stops it whatever the setting says
- Floating, skin- and theme-aware toast feedback for actions across the app, with no hard-coded colours

**Visualizer**
- MilkDrop presets drawn from the music, as the background of the full-screen player, the mini
  player, or both — each with its own switch, and off until one is turned on
- Thirty presets, credited to their authors, kept or cycled in order or at random, with a live
  preview and settings for blend, sensitivity, dimming, quality and frame rate
- Reads the audio without touching it: it cannot take a stream off the bit-perfect path. It
  follows the reduced-motion preference and stops drawing while paused, minimized or in the tray

**Window**
- Mini player in four sizes — two squares and two strips — always on top, remembering
  where you left it. Dragged by its artwork from anywhere on its surface; the small square
  shows the cover alone and reveals its controls on hover, the medium square keeps them on
  screen
- Closing keeps playing: every window hides and Auvyrix stays in the notification area,
  with transport and the mini sizes on the tray icon's menu. Switchable back to a plain
  quit in Look and Feel
- One instance per machine: launching the shortcut again reveals the one already running
- Right click belongs to the app: the webview's own "Back / Reload / Save as" menu never
  appears, in either window
- Now-playing overlay (Windows SMTC) showing title, artist, album, playback state and a
  timeline, with play/pause, stop, next and previous; the hardware media keys are routed
  through it, so they work while Auvyrix is in the tray and play on the active session
- Hotkeys for the transport, every page, search and moving through lists, so the app can be
  used without a mouse. Press `?` for the list, or see [Hotkeys](#hotkeys)
- File associations for FLAC, MP3, M4A, AAC, WAV, AIFF and Ogg, registered by the
  installer; files opened from Explorer start playing whether or not Auvyrix is already
  running

**Library**
- Fast parallel folder scanning with incremental rescan
- Browse by folder, album, artist, genre and song
- Songs filtered by genre, year, format and how recently they were added
- Full-text search, embedded and folder artwork

**Streaming** — no account needed, except for Jamendo
- Search and play live concerts, netlabel releases and openly licensed music from the
  [Internet Archive](https://archive.org/details/audio), many of them in FLAC
- A home page to browse: concerts played on this day, what is popular this week, artists, new
  netlabel releases, and what you streamed last
- What each recording was made from, as its uploader described it
- Save a track or an album to the library from the same transfer that is playing it, as the file the
  source has: checked against its checksum, tagged, and with its cover. A Downloads page with pause and
  resume, kept across a restart
- Convert a lossless recording while saving it: to M4A lossless (ALAC) with the same samples, or to a
  smaller M4A (AAC) or MP3. Tags and cover are kept, and no gap is added between tracks
- Creative Commons music from [Jamendo](https://www.jamendo.com), to play and not to save, for listeners
  who register for a free developer ID there ([how to get one](docs/jamendo-client-id.md))
- One player for both: streamed and local tracks share the queue, playlists and controls

Planned, not built yet:
- Internet radio via the keyless [Radio Browser](https://api.radio-browser.info) database
- Podcasts by RSS feed, with offline download
- Your own Subsonic / Navidrome / Jellyfin server
- DLNA / UPnP media servers on the local network
- An Android version: a design only, in [`docs/android/`](docs/android/README.md)

Auvyrix does not fetch music from Spotify, YouTube or other commercial services;
[`docs/streaming.md`](docs/streaming.md#what-counts-as-a-source) says why.

### Not supported (yet)

DSD/DSF, WavPack, APE, and Musepack have no decoder in the current audio backend. ASIO output is
not planned: WASAPI exclusive already hands the driver the same samples.

### Hotkeys

These work while an Auvyrix window has the focus. From another application, use the keyboard's
media keys.

| Key | Does |
|---|---|
| Space, or Ctrl+Space while typing | play or pause |
| Ctrl+→ / Ctrl+← | next / previous track |
| Shift+→ / Shift+← | forward / back 5 seconds |
| Ctrl+↑ / Ctrl+↓ | volume |
| M, S, R | mute, shuffle, repeat |
| Ctrl+1 to Ctrl+9 | the sidebar's pages, in order, as far as Downloads |
| Ctrl+, | Settings |
| Ctrl+F or / | search |
| ↓ ↑ PgUp PgDn Home End | into the list, and along it |
| Enter | play the song, open the album |
| Esc | back, or close |
| P | full-screen player |
| Ctrl+M | mini player, and back |
| ? or F1 | the whole list, in the app |
| Ctrl+Q | quit, even when closing hides to the tray |

The mini player answers the transport keys, M, Ctrl+M and Ctrl+Q.

## Building

Requirements: Rust 1.85+, Node 20+, and the MSVC build tools with the Windows SDK.

```sh
npm install
npm run tauri dev      # development build with hot reload
npm run tauri build    # production MSI/NSIS installer
```

> **First build takes a while** — expect 15-30 minutes. Tauri and the WASAPI
> backend both pull in the very large `windows` crate, and `src-tauri/Cargo.toml`
> compiles dependencies at `opt-level = 3` even in debug profile so that audio
> decoding runs in real time while you develop. Later builds only recompile
> Auvyrix itself and take seconds.

Regenerate the icon set after changing the brand tokens:

```sh
python tools/gen_icons.py src-tauri/icons
python tools/gen_breathing_logo.py   # transparent animated README logo above (GIF needs Pillow)
```

Regenerate the Credits list after adding, removing or updating a dependency:

```sh
npm run credits               # rewrites src/lib/credits/libraries.json
npm run credits -- --check    # only says whether it is stale
```

Before pushing, run the same checks CI runs:

```sh
npm run check                                                # Svelte + TypeScript
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test  --manifest-path src-tauri/Cargo.toml --all-targets
```

If linking fails with unresolved `anon.…llvm.…` symbols after an interrupted
build, the incremental cache for the crate is corrupt — see Troubleshooting in
[`CONTRIBUTING.md`](CONTRIBUTING.md) for the targeted clean that fixes it.

## Documentation

- [`docs/roadmap.md`](docs/roadmap.md) — phases 0–8, what is done, and what is deliberately carried
- [`docs/architecture.md`](docs/architecture.md) — threading model, output backends, and the bit-perfect conditions in full
- [`docs/streaming.md`](docs/streaming.md) — streaming: sources, how the engine is fed from a network, and saving
- [`docs/jamendo.md`](docs/jamendo.md) — Jamendo: what its terms allow, what was built, and what is still to be asked
- [`docs/jamendo-client-id.md`](docs/jamendo-client-id.md) — how a listener gets their own Jamendo client ID
- [`docs/ipc.md`](docs/ipc.md) — the Tauri command surface and events
- [`docs/settings.md`](docs/settings.md) — the settings file, its defaults and versioning
- [`docs/ui-skins.md`](docs/ui-skins.md) — the appearance axes and the skin token contract
- [`docs/android/`](docs/android/README.md) — Android: the design for a phone version, not built yet
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — clean-room requirement, dev setup, and the audio-path rules

## About this project

Auvyrix is an **independent, clean-room implementation**. It is inspired by the modern hi-fi
player category on Android — full-bleed album art, gesture-driven navigation, a
direct-manipulation equalizer, deep output control — but it shares no code, assets, or resources
with any proprietary player. All source, icons, and artwork here are original
and GPL-3.0 licensed, except the visualizer's engine and presets, the country flags, and the Ko-fi and Solana logos, which are
other people's work and credited in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md). Auvyrix is not affiliated with or endorsed by any proprietary player or its vendor.

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE), and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)
for the visualizer, the country flags and the two logos. Settings → General → Credits lists every library that
ships, with its licence.
