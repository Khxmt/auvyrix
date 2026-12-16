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

import { ipc, IpcUnavailableError } from '../ipc';
import type { EngineSnapshot, PlayState, TrackSnapshot } from '../ipc';

export type { PlayState, TrackSnapshot };
export type RepeatMode = 'off' | 'all' | 'one';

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
  volume = $state(1);
  muted = $state(false);

  /** True only when the engine confirms the full bit-perfect chain is active:
   *  exclusive mode, DSP bypassed, and the device accepting the native format.
   *  Never inferred on the frontend. */
  bitPerfect = $state(false);

  /** Rate the output device was opened at; 0 when nothing is open. Differs
   *  from the track's rate whenever the shared-mode mixer forces a conversion. */
  deviceRate = $state(0);

  /** Significant bits the device was opened at; 0 when nothing is open.
   *  Display only — never used to derive `bitPerfect`. */
  deviceBits = $state(0);

  /** Whether the engine reports the stream engaged in exclusive mode. A
   *  display fact, like `deviceRate`; exclusive is not bit-perfect. */
  exclusive = $state(false);

  /** Position shown while the user drags the seek bar, so engine updates at
   *  60Hz do not fight the drag. Null when not scrubbing. */
  scrubbing = $state<number | null>(null);

  /** Set while a stop was asked for, so the playlist can tell a user-initiated
   *  stop from a track reaching its end. */
  private stopRequested = false;

  readonly duration = $derived(this.track?.duration ?? 0);
  readonly displayPosition = $derived(this.scrubbing ?? this.position);
  readonly progress = $derived(
    this.duration > 0 ? Math.min(1, this.displayPosition / this.duration) : 0
  );
  readonly isPlaying = $derived(this.state === 'playing' || this.state === 'buffering');
  readonly hasTrack = $derived(this.track !== null);

  /** "FLAC 16/44.1" style badge, or null when nothing is loaded. */
  readonly formatLabel = $derived.by(() => {
    const t = this.track;
    if (!t) return null;
    const khz =
      t.sample_rate % 1000 === 0 ? t.sample_rate / 1000 : (t.sample_rate / 1000).toFixed(1);
    return t.bit_depth > 0 ? `${t.codec} ${t.bit_depth}/${khz}` : `${t.codec} ${khz}kHz`;
  });

  /** True when the mixer is converting the track's rate to the device's.
   *  Worth surfacing: it is the reason shared mode cannot be bit-perfect. */
  readonly resampling = $derived(
    this.track !== null && this.deviceRate > 0 && this.deviceRate !== this.track.sample_rate
  );

  /** Apply one engine event. The only place playback truth enters the UI. */
  applySnapshot(s: EngineSnapshot): { ended: boolean } {
    const wasPlaying = this.state === 'playing' || this.state === 'buffering';

    this.state = s.state;
    this.track = s.track;
    this.position = s.position;
    this.volume = s.volume;
    this.bitPerfect = s.bit_perfect;
    this.deviceRate = s.device_rate;
    this.deviceBits = s.device_bits;
    this.exclusive = s.exclusive;

    // A track that runs out leaves the engine stopped with nothing loaded. A
    // user pressing Stop looks identical from here, so the request is flagged.
    const ended = wasPlaying && s.state === 'stopped' && !this.stopRequested;
    this.stopRequested = false;
    return { ended };
  }

  load(path: string, play = true) {
    this.stopRequested = false;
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
    this.stopRequested = true;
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
    // Show the target immediately; the next event corrects it to where the
    // engine actually landed.
    this.position = seconds;
    ipc.seek(seconds).catch(ignoreOutsideTauri('player_seek'));
  }

  /** Name the file that follows the current one so the engine can pre-open its
   *  decoder and cross the boundary without a gap. Null clears the hint.
   *
   *  A hint, not a queue: the engine uses it for the transition and nothing
   *  else, and loading anything clears it. Phase 6 brings the real queue. */
  setNext(path: string | null) {
    ipc.setNext(path).catch(ignoreOutsideTauri('player_set_next'));
  }

  setVolume(volume: number) {
    const clamped = Math.min(1, Math.max(0, volume));
    this.volume = clamped;
    this.muted = clamped === 0;
    ipc.setVolume(clamped).catch(ignoreOutsideTauri('player_set_volume'));
  }

  /** Mute keeps the previous level so unmuting restores it. */
  private premuteVolume = 1;

  toggleMute() {
    if (this.muted || this.volume === 0) {
      this.setVolume(this.premuteVolume > 0 ? this.premuteVolume : 0.8);
      this.muted = false;
    } else {
      this.premuteVolume = this.volume;
      this.setVolume(0);
      this.muted = true;
    }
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
