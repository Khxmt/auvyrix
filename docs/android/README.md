# Auvyrix for Android

**Status: design only. Nothing here is built.** There is no Android project in the repository, no APK, and
none of the commands in [building.md](building.md) have been run. It is written before the code for the
reason [streaming.md](../streaming.md) was: so the hard decisions can be argued about while they are cheap.
As a stage of the [Android roadmap](roadmap.md) lands, its part is rewritten to say what the code does.

The aim: the same player on a phone. The same mark, icons, skins and player screen, the same local
library, the same Discover and downloads, from one codebase.

## The documents

| Document | Holds |
|---|---|
| [architecture.md](architecture.md) | What is Rust, what is Kotlin, what is Svelte; threads; the app's lifecycle; every module and whether it carries over |
| [ui.md](ui.md) | Brand assets, phone and tablet layouts, navigation, Back, touch |
| [playback.md](playback.md) | Audio output, the playback service, audio focus, headphones, media controls, bit-perfect |
| [library-and-streaming.md](library-and-streaming.md) | Permissions, scanning, tag edits and deletes, streaming, downloads, secrets |
| [building.md](building.md) | Toolchain, building an APK on Windows, icons, signing, distribution |
| [roadmap.md](roadmap.md) | Stages A0 to A6, what each must prove, and the open questions |

## The stack

| Layer | Choice | Why |
|---|---|---|
| Interface | The existing Svelte 5 app, in Android System WebView | It is the same interface because it is the same code |
| Core | The existing Rust crate: engine, DSP, queue, library, streaming | It is the part that took the longest to get right, and little of it knows about Windows |
| Host | A small Kotlin plugin | A media service, audio focus, permissions and Keystore are Android APIs, and Kotlin is where they are documented |
| Shell | Tauri 2, which already targets Android | It is what joins the first two on Windows |

There is no second player. ExoPlayer is not used, because then the DSP chain, ReplayGain, gapless and the
stream reader would each exist twice and differ.

## What carries over

| Feature | On Android | Where |
|---|---|---|
| Mark, icons, skins, themes, density, accent, gradients | same | [ui.md](ui.md#brand) |
| Full-screen player, covers, lyrics, queue pane, level meter | same, laid out for a phone | [ui.md](ui.md#the-player) |
| FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis | same | |
| Gapless, crossfade, equaliser, tone, limiter, tempo, ReplayGain | same | [playback.md](playback.md) |
| Queue, shuffle, repeat, playlists, recently played | same | |
| Library scan, browse, search, embedded artwork | adapted: Android decides which files can be read | [library-and-streaming.md](library-and-streaming.md#permissions) |
| Folder artwork, `.lrc` files, m3u import | adapted: these are not audio files, and need a folder grant | [library-and-streaming.md](library-and-streaming.md#files-that-are-not-audio) |
| Tag editing, deleting duplicates | adapted: Android asks the listener to confirm | [library-and-streaming.md](library-and-streaming.md#writing-to-files) |
| Internet Archive and Jamendo | same sources, same rules | [library-and-streaming.md](library-and-streaming.md#streaming) |
| Saving, M4A lossless (ALAC) conversion | same, with the transfer run as an Android job | [library-and-streaming.md](library-and-streaming.md#downloads) |
| Media keys and now-playing overlay | replaced by a media session and its notification | [playback.md](playback.md#the-media-session) |
| Visualizer | later: needs measuring for heat and battery | [roadmap.md](roadmap.md#after-a6) |
| AAC and MP3 conversion | not at first: desktop uses the encoders in Windows | |
| Bit-perfect output | later, over USB only, on phones that support it | [playback.md](playback.md#bit-perfect) |
| WASAPI exclusive mode, tray, mini player window, Mica and Acrylic | not on Android | |

Radio, podcasts and the listener's own servers are planned on both platforms by phases
[7d and 7e](../roadmap.md#phase-7--streaming). They arrive on Android when they are built, since they are
Rust.

## Where the design comes from

Three sources only: Auvyrix's own code and documents, the public Android and Tauri documentation, and how
Android apps ordinarily behave.

Decompiled code of a proprietary player is not a source. That holds for its code, logic, navigation,
layouts, icons and strings, on Android as on Windows, and it holds for these documents too. A decompiled
app on somebody's disk is not licensed for reuse, and Auvyrix could not be released under
GPL-3.0 with any of it inside. [CONTRIBUTING.md](../../CONTRIBUTING.md#originality-requirement) is the rule,
including its request that anyone who has read such code stays out of the matching area.
