<div align="center">

<img src="src-tauri/icons/128x128.png" width="96" alt="Auvyrix">

# Auvyrix

**A bit-perfect lossless music player for Windows.**

Free and open source · Rust + Tauri · GPL-3.0

</div>

---

Auvyrix is a desktop music player built for people who care how their music actually sounds, and
who also want an interface that doesn't look like it shipped in 2006. The audio engine is native
Rust with a real-time-safe output path and WASAPI exclusive-mode support; the interface is a
modern, animated Svelte front end.

## Status

Early development. See [`docs/roadmap.md`](docs/roadmap.md) for the phase plan, and
[`docs/architecture.md`](docs/architecture.md) for how the halves fit together.

| Phase | Area | State |
|---|---|---|
| 0 | Project scaffold, brand system, settings and skins | done |
| 1 | Audio engine core (decode, shared output) | done |
| 2 | WASAPI exclusive + bit-perfect path | done |
| 3 | Library: scan, tags, artwork, search | done |
| 4 | Player and library UI | built; browse queries measured, frame rate not |
| 5 | DSP: equalizer, tone, ReplayGain | planned |
| 6 | Queue, playlists, OS integration | planned |
| 7 | Streaming: radio, podcasts, Subsonic, DLNA | planned |
| 8 | Packaging and release | planned |

## Planned features

**Playback**
- Bit-perfect WASAPI exclusive output with automatic sample-rate switching
- Gapless playback
- FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis
- Real-time-safe engine: no allocation on the audio callback

**Processing**
- 10-band graphic equalizer (31 Hz – 16 kHz) with a direct-manipulation curve
- Parametric mode, bass/treble shelves, preamp, limiter
- ReplayGain, crossfade, balance

**Appearance**
- Three interface skins (`aurora`, `deck`, `mono`) selectable at runtime
- Dark, light, and follow-system themes; comfortable or compact density
- Custom accent colour, with the whole accent family derived from it
- UI gradients off, soft, or vivid
- Window transparency using Mica or Acrylic, reporting what Windows granted
- Album art as a blurred player backdrop, or the plain cover
- Reduced-motion preference, independent of the OS setting

**Library**
- Fast parallel folder scanning with incremental rescan
- Browse by folder, album, artist, genre, playlist
- Full-text search, embedded and folder artwork

**Streaming** — all without an account
- Internet radio via the keyless [Radio Browser](https://api.radio-browser.info) database
- Podcasts by RSS feed, with offline download
- Your own Subsonic / Navidrome / Jellyfin server
- DLNA / UPnP media servers on the local network

### Not supported (yet)

DSD/DSF, WavPack, APE, and Musepack have no decoder in the current audio backend. ASIO output is
not planned, since its SDK cannot be redistributed with an open-source build.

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
```

## About this project

Auvyrix is an **independent, clean-room implementation**. It is inspired by the category of
player that Poweramp defined on Android — full-bleed album art, gesture-driven navigation, a
direct-manipulation equalizer, deep output control — but it shares no code, assets, or resources
with Poweramp or any other proprietary player. All source, icons, and artwork here are original
and GPL-3.0 licensed. Auvyrix is not affiliated with or endorsed by Max MP.

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE).
