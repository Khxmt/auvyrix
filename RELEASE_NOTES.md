# Auvyrix release notes

## 2.5.0

A bit-perfect lossless music player for Windows.

### Highlights

- **Bit-perfect mode (new in 2.5.0):** bypasses all processing and hands the volume to
  the device. Tested headlessly only — it has not yet been tried on hardware. Bit-perfect
  still requires all four conditions: exclusive engaged, DSP chain bypassed, device
  accepting the source's exact rate and depth, and sample gain at unity (in bit-perfect
  mode the device volume may differ; the samples themselves are unscaled)
  ([details](docs/architecture.md#the-bit-perfect-conditions)).
- WASAPI exclusive output with automatic sample-rate switching, gapless playback, and a
  real-time-safe engine (no allocation on the audio callback).
- Library: fast parallel scanning, browse by folder/album/artist/genre/song, full-text
  search, and embedded/folder artwork.
- DSP: 10-band equalizer (graphic and parametric), tone, ReplayGain, limiter, crossfade,
  and an output level meter.
- Play queue in Rust with shuffle/repeat, saved playlists, recently played history,
  mini player, tray playback, SMTC now-playing, media keys, and file associations.
- Streaming: search and play from the Internet Archive, save recordings to the library,
  convert while saving, and play (not save) from Jamendo (built, held pending Jamendo's
  reply on per-listener client IDs).

### Not yet

- Internet radio, podcasts, your own Subsonic/Navidrome/Jellyfin server, and DLNA are
  planned, not built. The Android version is a design only.
- DSD/DSF, WavPack, APE, and Musepack have no decoder. ASIO output is not planned.

See [`README.md`](README.md) for the full feature list and
[`docs/roadmap.md`](docs/roadmap.md) for the status of each phase.
