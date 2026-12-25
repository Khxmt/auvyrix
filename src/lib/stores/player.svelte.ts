/** Mirror of the Rust engine's playback state.
 *
 *  Everything here is written from the coalesced `player:state` event and
 *  nothing is computed locally. Transport methods send a command and return;
 *  they do not optimistically change `state`, because the engine is the only
 *  thing that knows whether the device actually started.
 *
 *  `bitPerfect` in particular is never inferred — not from "exclusive is on",
 *  not from comparing formats. Only the engine knows whether the device
 *  accepted the native format and whether the DSP chain was genuinely
 *  bypassed. See docs/ipc.md. */

import { t } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError } from '../ipc';
import type { BitPerfectBlocker, EngineSnapshot, PlayState, StreamStatus, TrackSnapshot } from '../ipc';

export type { PlayState, TrackSnapshot };
export type RepeatMode = 'off' | 'all' | 'one';

/** How close the engine has to land to a requested seek for the seek bar to
 *  start following it again, in seconds. A seek reopens the output device, so
 *  the first position published afterwards is a fraction of a second past the
 *  target, never exactly on it. */
const SEEK_SETTLE_SECONDS = 0.6;

/** How long the bar will hold a requested position before giving up and
 *  following the engine again. The safety net for a seek the engine refused:
 *  a failed decoder seek returns early and never moves the position, and
 *  without this the read-out would sit at a place playback never reached. */
const SEEK_SETTLE_TIMEOUT_MS = 800;

/** How long after the last nudge the seek is sent. Longer than the keyboard's
 *  repeat interval, so a held key is one seek rather than thirty a second, each
 *  of them reopening the output device. */
const NUDGE_COMMIT_MS = 200;

/** Swallow the one error that means "running in a browser", log anything else. */
function ignoreOutsideTauri(what: string) {
  return (e: unknown) => {
    if (!(e instanceof IpcUnavailableError)) console.error(`${what} failed`, e);
  };
}

class PlayerState {
  state = $state<PlayState>('stopped');
  track = $state<TrackSnapshot | null>(null);
  /** Playback position in seconds, as the engine reports it. */
  position = $state(0);
  /** Three quarters at startup, which is what the engine starts at too
   *  (`audio/engine.rs`). Worth knowing: anything below unity scales samples,
   *  so the engine will not report `bitPerfect` until the level is back at
   *  100%. Except in bit-perfect mode, where this is the level of the output
   *  device itself and moves with the Windows volume keys. */
  volume = $state(0.75);
  readonly muted = $derived(this.volume === 0);

  /** True only when the engine confirms the full bit-perfect chain is active:
   *  exclusive mode, DSP bypassed, and the device accepting the native format.
   *  Never inferred on the frontend. */
  bitPerfect = $state(false);

  /** Why not, in the engine's words. Translated for display, never added to. */
  bitPerfectBlockers = $state.raw<BitPerfectBlocker[]>([]);

  /** Those reasons as a sentence fragment, or null when there are none. */
  readonly blockersLabel = $derived(
    this.bitPerfectBlockers.length === 0
      ? null
      : this.bitPerfectBlockers.map((reason) => t(`blocker.${reason}`)).join(', ')
  );

  /** Rate the output device was opened at; 0 when nothing is open. Differs
   *  from the track's rate whenever the shared-mode mixer forces a conversion. */
  deviceRate = $state(0);

  /** Significant bits the device was opened at; 0 when nothing is open.
   *  Display only — never used to derive `bitPerfect`. */
  deviceBits = $state(0);

  /** Whether the engine reports the stream engaged in exclusive mode. A
   *  display fact, like `deviceRate`; exclusive is not bit-perfect. */
  exclusive = $state(false);

  /** Friendly name of the device the engine actually opened, null when
   *  nothing is open.
   *
   *  The device that answered, not the one in Settings: an exclusive attempt
   *  a device refuses falls back to shared mode, and a configured device that
   *  has been unplugged falls back to the system default. Reading the setting
   *  instead would name the wrong device in exactly the cases a listener is
   *  looking at this to understand. */
  deviceName = $state<string | null>(null);

  /** ReplayGain the engine reports applying to the track being decoded, in
   *  decibels, or null when nothing is applied (mode off, or the file
   *  declares no gain for the mode). Written from the snapshot only — the
   *  declared tags on `track` are a different fact, and deriving this from
   *  them would skip the preamp and the clipping cap the engine applies. */
  replayGainDb = $state<number | null>(null);

  /** Loudest output sample on the left and right since the last event, linear.
   *  Above 1 the output is clipping. Raw, because it is replaced whole at
   *  ~60Hz and nothing watches one side of it. */
  peak = $state.raw<readonly [number, number]>([0, 0]);

  /** Progress and trouble of a streamed track, null for a file. Raw, for the
   *  same reason as `peak`. */
  stream = $state.raw<StreamStatus | null>(null);

  /** Why the streamed track stopped, or null. Pressing Play tries again. */
  readonly failure = $derived(this.stream?.failure ?? null);

  /** What to say in place of the artist while a stream is not playing: the
   *  reason it stopped, or that it is waiting for the network. */
  readonly streamNote = $derived(
    this.failure ?? (this.stream && this.state === 'buffering' ? t('player.buffering') : null)
  );

  /** Whether the seek bar can be used. It needs a length, and a stream whose
   *  server cannot jump has to arrive whole first. */
  readonly seekable = $derived.by(() => this.duration > 0 && (this.stream?.can_seek ?? true));

  /** Position shown while the user drags the seek bar, so engine updates at
   *  60Hz do not fight the drag. Null when not scrubbing. */
  scrubbing = $state<number | null>(null);

  /** Position shown after a drag is released, until the engine agrees with it.
   *
   *  `player_seek` is handled on the engine thread, which seeks the decoder and
   *  then tears down and reopens the output device before publishing the new
   *  position — tens of milliseconds in shared mode. The ~60Hz state event
   *  keeps reporting the *old* position throughout, so a bar that followed the
   *  engine would snap back to where the drag started and sit there until the
   *  device came back. Holding the requested position until the engine reaches
   *  it is what makes a seek land where it was dropped. */
  private seekPending = $state<number | null>(null);

  /** When to stop holding `seekPending` regardless. Plain, not `$state`: it is
   *  only ever read inside `applySnapshot`, which a state event has already
   *  invalidated. */
  private seekDeadline = 0;

  readonly duration = $derived(this.track?.duration ?? 0);
  readonly displayPosition = $derived(this.scrubbing ?? this.seekPending ?? this.position);
  readonly progress = $derived(
    this.duration > 0 ? Math.min(1, this.displayPosition / this.duration) : 0
  );
  readonly isPlaying = $derived(this.state === 'playing' || this.state === 'buffering');
  readonly hasTrack = $derived(this.track !== null);

  /** "FLAC 16/44.1" style badge, or null when nothing is loaded. */
  readonly formatLabel = $derived.by(() => {
    const t = this.track;
    // A stream that is still being opened has no format yet.
    if (!t || t.sample_rate <= 0) return null;
    const khz =
      t.sample_rate % 1000 === 0 ? t.sample_rate / 1000 : (t.sample_rate / 1000).toFixed(1);
    return t.bit_depth > 0 ? `${t.codec} ${t.bit_depth}/${khz}` : `${t.codec} ${khz}kHz`;
  });

  /** "MP3 320 kbps": what the file was encoded at.
   *
   *  Falls back to [`formatLabel`] when the container declares no bitrate, so
   *  a file lofty cannot measure still names its codec rather than going
   *  blank. The number is the engine's, read from the file that is playing —
   *  never size over duration, which counts tags and artwork as if they were
   *  audio. */
  readonly codecBitrateLabel = $derived.by(() => {
    const t = this.track;
    if (!t) return null;
    return t.bitrate_kbps > 0 ? `${t.codec} ${t.bitrate_kbps} kbps` : this.formatLabel;
  });

  /** "16-bit · 44.1 kHz" for a lossless file, "48 kHz" for a lossy one —
   *  what the samples in the file actually are. Depth is left out where it
   *  would be a fiction: a lossy codec has no significant-bit count. */
  readonly sourceFormatLabel = $derived.by(() => {
    const t = this.track;
    if (!t || t.sample_rate <= 0) return null;
    const khz =
      t.sample_rate % 1000 === 0 ? t.sample_rate / 1000 : (t.sample_rate / 1000).toFixed(1);
    return t.bit_depth > 0 ? `${t.bit_depth}-bit · ${khz} kHz` : `${khz} kHz`;
  });

  /** "48 kHz" — the rate the output device was opened at, or null when
   *  nothing is open. The device's rate, which is the track's only when
   *  nothing resampled on the way. */
  readonly deviceRateLabel = $derived.by(() => {
    if (this.deviceRate <= 0) return null;
    const khz =
      this.deviceRate % 1000 === 0 ? this.deviceRate / 1000 : (this.deviceRate / 1000).toFixed(1);
    return `${khz} kHz`;
  });

  /** True when the mixer is converting the track's rate to the device's.
   *  Worth surfacing: it is the reason shared mode cannot be bit-perfect. */
  readonly resampling = $derived(
    this.track !== null && this.deviceRate > 0 && this.deviceRate !== this.track.sample_rate
  );

  /** Apply one engine event. The only place playback truth enters the UI.
   *
   *  A track ending is not reported here any more: the Rust queue advances
   *  from the same snapshots in the state pump, so the webview has nothing
   *  to decide when playback stops — it only renders what followed. */
  applySnapshot(s: EngineSnapshot) {
    // Stop holding a requested seek once the engine has acted on it — it
    // landed near the target, or playback moved on to something else, or it
    // has had long enough. Before the fields below are overwritten, because
    // "something else" is judged against the track this event replaces.
    if (this.seekPending !== null) {
      const landed = Math.abs(s.position - this.seekPending) < SEEK_SETTLE_SECONDS;
      const movedOn = s.track?.path !== this.track?.path || s.state === 'stopped';
      if (landed || movedOn || performance.now() > this.seekDeadline) {
        this.seekPending = null;
      }
    }

    this.state = s.state;
    this.track = s.track;
    this.position = s.position;
    this.volume = s.volume;
    if (s.volume > 0) this.audibleVolume = s.volume;
    this.bitPerfect = s.bit_perfect;
    this.bitPerfectBlockers = s.bit_perfect_blockers ?? [];
    this.deviceRate = s.device_rate;
    this.deviceBits = s.device_bits;
    this.exclusive = s.exclusive;
    this.deviceName = s.device_name ?? null;
    this.replayGainDb = s.replay_gain_db ?? null;
    this.peak = s.peak ?? [0, 0];
    this.stream = s.stream ?? null;
  }

  load(path: string, play = true) {
    this.seekPending = null;
    ipc.load(path, play).catch(ignoreOutsideTauri('player_load'));
  }

  toggle() {
    ipc.toggle().catch(ignoreOutsideTauri('player_toggle'));
  }

  play() {
    ipc.play().catch(ignoreOutsideTauri('player_play'));
  }

  pause() {
    ipc.pause().catch(ignoreOutsideTauri('player_pause'));
  }

  stop() {
    this.seekPending = null;
    ipc.stop().catch(ignoreOutsideTauri('player_stop'));
  }

  /** Live feedback while dragging; no IPC until the drag is released. */
  scrubTo(ratio: number) {
    this.scrubbing = ratio * this.duration;
  }

  seekTo(ratio: number) {
    const seconds = ratio * this.duration;
    this.scrubbing = null;
    if (this.duration <= 0) return;
    // Show the target and keep showing it until the engine reaches it; see
    // `seekPending`. The position is set as well so nothing that reads it
    // directly sees the pre-seek value.
    this.position = seconds;
    this.seekPending = seconds;
    this.seekDeadline = performance.now() + SEEK_SETTLE_TIMEOUT_MS;
    ipc.seek(seconds).catch(ignoreOutsideTauri('player_seek'));
  }

  private nudgeTimer: ReturnType<typeof setTimeout> | undefined;

  /** Move the position by some seconds, as a hotkey does. The bar follows every
   *  press; the engine hears about the last. */
  nudge(seconds: number) {
    if (!this.hasTrack || !this.seekable) return;
    const path = this.track?.path;
    // Short of the very end, which is not a place there is anything to play from.
    const last = Math.max(0, this.duration - 1);
    this.scrubbing = Math.min(last, Math.max(0, this.displayPosition + seconds));
    clearTimeout(this.nudgeTimer);
    this.nudgeTimer = setTimeout(() => {
      const target = this.scrubbing;
      this.scrubbing = null;
      // The track may have run out while the key was down.
      if (target !== null && this.track?.path === path) this.seekTo(target / this.duration);
    }, NUDGE_COMMIT_MS);
  }

  setVolume(volume: number) {
    const clamped = Math.min(1, Math.max(0, volume));
    this.volume = clamped;
    ipc.setVolume(clamped).catch(ignoreOutsideTauri('player_set_volume'));
  }

  /** The last level above zero, for unmuting to go back to. Taken from the
   *  engine, because in bit-perfect mode the level is the device's and may have
   *  been changed, or muted, from outside. Low until the engine has reported
   *  one: a guess that is too loud goes straight to the amplifier. */
  private audibleVolume = 0.2;

  toggleMute() {
    // Dragging to zero passes through levels too low to unmute to.
    this.setVolume(this.muted ? Math.max(this.audibleVolume, 0.05) : 0);
  }
}

export const player = new PlayerState();

/** mm:ss, or h:mm:ss past an hour. */
export function formatTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '0:00';
  const total = Math.floor(seconds);
  const s = total % 60;
  const m = Math.floor(total / 60) % 60;
  const h = Math.floor(total / 3600);
  const ss = String(s).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}
