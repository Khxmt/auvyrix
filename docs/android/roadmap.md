# Android roadmap

**No stage is started.** The stages are numbered apart from the [main roadmap](../roadmap.md)'s phases, since
neither waits for the other. As there, each ends with something that runs, and is done when its *done when* is
true and not before.

The order puts the risk first. A0 and A1 ask whether this shape works at all. Nothing is redrawn before
they have answered.

| Stage | What | State |
|---|---|---|
| [A0](#a0--it-builds) | The crate builds for Android and the interface opens | planned |
| [A1](#a1--it-plays-with-the-screen-off) | Playback, the service, focus | planned |
| [A2](#a2--the-library) | Permissions, scanning, tags | planned |
| [A3](#a3--a-phones-interface) | Layout, navigation, touch | planned |
| [A4](#a4--streaming-and-downloads) | Discover and saving | planned |
| [A5](#a5--a-release) | A signed APK | planned |
| [A6](#a6--bit-perfect-over-usb) | Bit-perfect over USB | planned |

## A0 — It builds

- `cdylib` without bringing back the MSVC link failure, by whichever of the
  [two ways](architecture.md#the-library-type) works
- Desktop code behind `cfg(desktop)`, a mobile entry point, and capabilities for each
- `tauri android init`, the project committed, and a CI job
- Find out whether cpal is given its Android context, and what `audio_dir` and the other directories are

*Done when:* a debug APK opens the existing interface on a phone, however badly it fits, and every Windows check
in CI still passes.

## A1 — It plays with the screen off

- The host plugin: service, session, notification, focus, wake lock
- The gate in front of Play, and the rules for who paused
- Reopening the output when the route changes
- The app closed and opened again while the music goes on

One file from the app's own storage is enough. No library yet.

*Done when:* an hour's album plays to its end, gapless, with the screen off and the activity destroyed. A call pauses
it and gives it back. Unplugged headphones pause it. Opening the app again shows the right track and position.

"Don't keep activities" in Android's developer options is how the activity is destroyed on purpose.

**If the activity takes Rust with it**, stop here. The choices are to start Tauri's runtime from the service or to
give Android an interface of its own over the same core, and either changes [architecture.md](architecture.md)
before anything else is built on it.

## A2 — The library

- Permission, asked for at the right moment, and an app that works without it
- Scanning by path, volumes, and the check for whether a scan is needed
- Artwork, search and all browse screens
- Tag edits and deletes through Android's confirmations
- The folder grant for covers and `.lrc` files

*Done when:* a real phone's library of at least 5,000 tracks is scanned, browsed and searched, and a second scan of
it, unchanged, reads no tags. The time of the first scan is written down here.

## A3 — A phone's interface

- The bottom bar, tabs, Back, and what goes into the insets
- Touch sizes in all three skins, in both themes
- The player, the equaliser and Settings on a narrow screen
- The tablet layout
- Launcher, themed and notification icons from the script

*Done when:* every offline screen can be used with one thumb at 360 px wide, in every skin; Back does what
[the list](ui.md#back) says from everywhere; TalkBack can play an album; and a long list scrolls at 60 fps on a
cheap phone, measured.

## A4 — Streaming and downloads

- Discover, playing from the Archive, and Jamendo behind the listener's own ID
- The Keystore, free disk space, and the metered network setting
- Downloads under an Android job, and publishing to the Music folder

*Done when:* an album from the Archive is saved with the app in the background while something else plays. It is in the
library, other players on the phone can see it, and each file was fetched once. A walk from Wi-Fi to mobile data
interrupts neither for longer than the buffer.

## A5 — A release

- The signing key, and where it is kept
- The [checks](building.md#checking-an-apk) on the APK
- The decision on [developer verification](building.md#giving-it-to-people)
- Third-party notices and the licence inside the app, and a page for users on how to install it

*Done when:* somebody who has never built Auvyrix installs the signed APK from a release page, and then installs the
next version over it with their library intact.

## A6 — Bit-perfect over USB

- A sink for Android 14's bit-perfect mixer mode, with integer samples
- The [four conditions](playback.md#bit-perfect), reported by the engine
- The USB device's own formats on the audio page

*Done when:* the badge lights with a USB DAC on a phone that supports it, and the DAC shows the source's rate. It
stays dark on a phone that does not, and when any one of the conditions is broken.

It needs a phone and a DAC that support the mode. Without them it stays unticked, whatever the tests say.

## After A6

Not planned in detail, and in no order:

- The visualizer, if its heat and battery use are acceptable
- A home screen widget
- Resuming from the notification after a restart, once the queue is stored
- Android Auto, which needs a browsable library in the session
- AAC and MP3 conversion with Android's own encoders, after the trial that
  [Windows' encoders had](../streaming.md#the-encoders)
- Moving settings and playlists between desktop and phone

## Not planned

Besides [what the desktop leaves out](../roadmap.md#explicitly-out-of-scope):

- **A USB audio driver of our own.** It would take a device away from every other app and is a project in itself.
- **Android 10 and older.** [Why](library-and-streaming.md#permissions).
- **"All files access".** [Why](library-and-streaming.md#permissions).
- **iOS.** Tauri supports it and nothing here has looked at it.

## Risks

| Risk | If it happens | Found out in |
|---|---|---|
| Tauri does not outlive its activity | The shell changes, as under A1 | A1 |
| The MSVC link fails with `cdylib` again | The crate is split | A0 |
| Audio breaks up with the screen off | A longer ring on Android, and a look at thread priority | A1 |
| Some makers end background apps whatever they are allowed | A help page. There is no fix in code | A1 |
| The webview is slow on cheap phones | Backdrop first, then animation | A3 |
| Scanning by path is too slow | Read MediaStore's list for what changed, and only those files by path | A2 |
| A dialog for each tag edit annoys | Point to Android's media management permission, for those who want it | A2 |

## Open questions

- Whether a tap should play or select. It [plays in this design](ui.md#touch), and on a Windows touch screen; a
  mouse click there still selects.
- Whether the minimum should be lower than Android 11, and who would be helped.
- Whether Jamendo's answer covers a second platform. [What is being asked](../jamendo.md#questions-for-jamendo) should
  mention Android before it is sent.
- Who holds the signing key.
- Whether Google Play is wanted at all.
