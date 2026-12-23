# Android playback

**Design only.** See the [status](README.md). The engine, its DSP chain and its ring are the
[desktop's](../architecture.md#threading). This is about the two ends that differ: where the samples go, and
what Android demands of an app that plays them.

## Output

cpal's Android backend is [AAudio, from Android 8.0](https://github.com/RustAudio/cpal). Auvyrix's
`SharedSink` is written against cpal and not against WASAPI, so it is the Android sink too. It always opens an
`f32` stream, asks for the source's rate, and falls back to the device's own with the engine resampling.

- **cpal must be given the app's context first.** Outside the harness it expects, its
  [AAudio backend needs the JavaVM and context set](https://github.com/RustAudio/cpal/blob/master/README.md)
  through `ndk-context`, or the first call panics. The release profile aborts on a panic, so this would be a crash
  on the first Play. Whether Tauri sets it is to be found out in A0. If it does not, the host does, with the
  application's context and not an activity's.
- **Period.** Nothing here needs low latency. A longer buffer wakes the processor less often.
- **The ring holds half a second.** That is enough against scheduling on a desktop. With the screen off, a
  phone may slow the engine thread more. It is measured in A1, and `RING_SECONDS` raised for Android if needed.

The rules for the callback are the same and so is the audit: AAudio's callback is as unforgiving as WASAPI's.

### When the output goes away

Plugging in headphones, or a Bluetooth speaker leaving, can disconnect an AAudio stream. It does not move to
the new output by itself: the app has to
[close it](https://developer.android.com/ndk/guides/audio/aaudio/aaudio) and open another. It must not do so from the
error callback, which can deadlock.

**Today that would play silence.** The error callback in `shared.rs` writes a log line and nothing else, and the
engine goes on believing it is playing. So:

1. The error callback sets an atomic flag. It takes no lock and sends nothing
2. The engine thread sees the flag, and reopens the sink at the position last *heard*, as `SetOutput` does
3. The new device may have another rate, and the resampler is set up again for it
4. If nothing opens after a few tries the engine pauses and gives the reason

This is worth having on Windows as well, where unplugging a USB DAC in shared mode ends in the same callback.

## The service

Android stops an app in the background that is only playing. What keeps it is a foreground service of the type
`mediaPlayback`, and Media3's
[`MediaSessionService`](https://developer.android.com/media/media3/session/background-playback) provides one with its
notification.

| Manifest | For |
|---|---|
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK` | The service |
| `WAKE_LOCK` | Decoding with the screen off |
| `INTERNET`, `ACCESS_NETWORK_STATE` | Streaming, and telling "no connection" from a slow one |
| `foregroundServiceType="mediaPlayback"` on the service | Required from Android 14 |

`mediaPlayback` [has no time limit](https://developer.android.com/develop/background-work/services/fgs/timeout),
unlike the type meant for downloads.

**Android 17 makes this strict.** An app that plays in the background without a proper service
[is silenced, with no exception and no error from any API](https://developer.android.com/about/versions/17/changes/bg-audio).
For an app targeting Android 17, the service must also have been started
by something the listener did, or while the app was visible. Three things follow:

- The service starts on Play, while the app is on screen, and not later when it goes to the background
- It stays through a short interruption. Stopping it for a phone call would mean that it may not start again
- Silence is not proof of a bug in the engine. `adb logcat` is searched for `AudioHardening` first, and
  `adb shell cmd audio set-enable-hardening throw` makes the failure visible while testing

**The wake lock** is held while playing and dropped on pause. A stream holds a Wi-Fi lock too. A lock left behind
is a flat battery in the morning, so both are released in one place, `end_playback`, and have a test of their own.

## Before the first sample

Focus must be asked for before anything is heard, and the service must be up. Play has many sources: the
interface, a playlist, the notification, a headset. So there is one gate in front of the engine, and not a check
in each:

```
 Play / Load{play} / Toggle ─▶ gate ─▶ begin_playback (service, focus)
                                          ├─ granted ─▶ EngineCommand to the engine
                                          └─ refused ─▶ stays paused, and says why
```

Going from one track to the next is not a new start and does not ask again.

## Audio focus

Android gives [focus](https://developer.android.com/media/optimize/audio-focus) to one app at a time and expects
the others to behave. ExoPlayer would do this for us. We do not use it, so the host does.

| Android says | Auvyrix does |
|---|---|
| Lost for good: another player started | Pauses, and does not start again by itself |
| Lost for now: a call, a voice message | Pauses, and resumes when focus returns, if it was playing |
| Lost, may duck: a navigation prompt | Nothing. Android lowers the volume itself |
| Regained | Resumes, only if this is what paused it |
| Refused | Stays paused, with a message |

**Who paused is remembered.** If the listener pauses during a call, the music must not start when the call ends.

The volume is not turned down by the engine for a prompt. Android does it from version 8, and doing it twice
would be heard.

**Headphones unplugged** pauses, through `ACTION_AUDIO_BECOMING_NOISY`, and plugging them in again does not start
anything. This pause wins over reopening the output: the stream is opened again on the next Play, or a train
carriage hears the next half second.

## The media session

One session gives the notification, the lock screen, headset and Bluetooth buttons, a watch and a car's
display. It takes the place of SMTC, the tray and the global media keys.

Media3's session wants a `Player`. Ours is a thin one, built on
[`SimpleBasePlayer`](https://developer.android.com/reference/androidx/media3/common/SimpleBasePlayer), which exists
for players that are not ExoPlayer. Media3 marks it as unstable API, so its version is pinned. It holds the last `publish_state` and turns every press into a call to Rust.

| Shown | From |
|---|---|
| Title, artist, album, length | `os::media::now_playing`, which SMTC uses |
| Position | Sent on play, pause, seek and track change. Media3 counts between |
| Cover | The 720 px rendition in the artwork cache. SMTC has none, so this is new |
| Play, Pause, Next, Previous, seek | Rust. Previous restarts a track past three seconds, as everywhere |
| Buffering | `EngineSnapshot.state`, while a stream waits |

Seeking is offered only when `stream.can_seek` allows it. The `Player` never moves its own state ahead of
Rust's answer beyond what Media3 needs to look responsive: it asks, and shows what comes back.

**Starting from a cold app**, from a headset button or the system's resume card, is left out at first. The queue
is not stored across a restart, on the desktop either, so there would be nothing true to resume.

## Bit-perfect

**The badge stays dark on Android until [A6](roadmap.md#a6--bit-perfect-over-usb), and may stay dark on most phones
after it.** Ordinary Android output goes through the system mixer, which resamples and applies volume and effects.
That is shared mode, and `can_be_bit_perfect` already says no for it.

Android 14 added a way past the mixer,
[`MIXER_BEHAVIOR_BIT_PERFECT`](https://source.android.com/docs/core/audio/preferred-mixer-attr). What it comes with:

- USB devices only. Not the headphone socket, not Bluetooth, not the speaker
- Optional for the maker of the phone. Many will not have it
- The app must send exactly the format it configured
- The framework provides no software volume. The level is the DAC's

Auvyrix would report bit-perfect on Android only when **all** of these hold, being the
[desktop's four](../architecture.md#the-bit-perfect-conditions) in this platform's terms:

1. A bit-perfect mixer mode is set on the USB device the stream is really open on, and Android has confirmed it.
2. The DSP chain is fully bypassed: EQ, tone, ReplayGain, balance and resampling all off.
3. The mode has the source's exact sample rate and bit depth.
4. The level is at unity, in the engine and in the stream.

`SharedSink` cannot do it, since it always opens `f32`, and an `F32` path may never report bit-perfect. This is
a sink of its own, probably over `AudioTrack` in the host because the API is Java's, carrying integer samples from
the same ring. Whether AAudio streams can use the mode is not something the documentation settled.

Bypassing Android's audio with a USB driver of our own is not planned.

## Tests

| Claim | How |
|---|---|
| Samples unchanged with the chain bypassed | The null test, on the development machine. Same code |
| No allocation in the callback | The audit, the same way. It does not run inside AAudio |
| Focus rules, and who paused | Unit tests of the rules in Rust, with the events made up |
| A lost output is reopened where it was heard | A test sink that fails on demand |
| An album with the screen off, a call, unplugged headphones, Bluetooth, a flat battery's worth of time | A phone. Reported with its model and Android version, and as untested until then |
