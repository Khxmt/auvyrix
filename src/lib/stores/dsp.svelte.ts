/** The DSP settings, mirrored from the Rust side.
 *
 *  The same arrangement as `settings.svelte.ts`: the backend owns the file,
 *  this holds a copy, and every change goes back through one command. Nothing
 *  here processes audio or predicts what processing will sound like — the
 *  engine owns the chain, and `player.bitPerfect` is how the consequences of
 *  anything switched on here come back.
 *
 *  Its own store rather than more fields on the settings one, for the reason
 *  the Rust side gives the section its own command: these change *while being
 *  dragged*, dozens of times a second, and they have no business sharing a
 *  write path with a colour that changes when someone picks one.
 *
 *  The response curve is the one piece of real computation here, and it is
 *  presentation only — see {@link curvePoints}.
 */

import { t, type MessageKey } from '../i18n/index.svelte';
import {
  ipc,
  IpcUnavailableError,
  type DspSettings,
  type EqMode,
  type ReplayGainMode
} from '../ipc';
import { settings } from './settings.svelte';

export type { DspSettings, EqMode, ReplayGainMode };

/** Band centres in hertz: the ISO octave series, matching `dsp::eq`. */
export const BAND_FREQS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000] as const;

/** What each fader is labelled. Thousands as `K`, the way every EQ has. */
export const BAND_LABELS = ['31', '62', '125', '250', '500', '1K', '2K', '4K', '8K', '16K'];

/** Band Q, matching `dsp::eq::BAND_Q`. */
export const BAND_Q = 1.41;

/** Parametric placement ranges, matching `dsp::eq`. */
export const MIN_BAND_FREQ_HZ = 20;
export const MAX_BAND_FREQ_HZ = 20000;
export const MIN_BAND_Q = 0.2;
export const MAX_BAND_Q = 18;

/** The EQ modes the panel offers. */
export const EQ_MODES: { id: EqMode; label: MessageKey }[] = [
  { id: 'graphic', label: 'dsp.graphic' },
  { id: 'parametric', label: 'dsp.parametric' }
];

/** A band centre as the panel writes it: `220`, `1.2K`, `16K`. */
export function formatBandFreq(hz: number): string {
  if (!Number.isFinite(hz)) return '?';
  if (hz >= 1000) {
    const khz = hz / 1000;
    return `${khz >= 10 ? Math.round(khz) : khz.toFixed(1).replace(/\.0$/, '')}K`;
  }
  return `${Math.round(hz)}`;
}

/** Range of a band, the preamp and each tone knob, in decibels either way. */
export const MAX_GAIN_DB = 12;

/** Tone shelf corners, matching `dsp::tone`. */
const BASS_HZ = 120;
const TREBLE_HZ = 6000;

/** Tempo limits, matching `dsp::tempo`. */
export const MIN_TEMPO = 0.5;
export const MAX_TEMPO = 2;

/** Crossfade lengths the setting offers, in milliseconds. 0 is off.
 *
 *  Discrete rather than a slider: the difference between 4 and 4.2 seconds is
 *  not a thing anyone has an opinion about, and a list can be clicked exactly
 *  where a slider has to be aimed. */
export const CROSSFADE_OPTIONS = [0, 1000, 2000, 4000, 6000, 8000, 12000] as const;

/** ReplayGain preamp range in decibels, matching `dsp::replaygain`. */
export const MAX_REPLAY_GAIN_PREAMP_DB = 12;

/** The ReplayGain modes the panel offers, in signal terms: off, the track's
 *  own declared gain, or its album's. */
export const REPLAY_GAIN_MODES: { id: ReplayGainMode; label: MessageKey }[] = [
  { id: 'off', label: 'common.off' },
  { id: 'track', label: 'field.track' },
  { id: 'album', label: 'field.album' }
];

/** A named curve. The gains are this project's own, chosen by ear against the
 *  band Q above rather than lifted from anywhere: a preset for a 10-band EQ at
 *  these centres is a set of numbers that only makes sense for these filters.
 *
 *  Each carries a preamp that takes back roughly half of whatever it boosts,
 *  so switching presets does not also change how loud the music is. */
export interface EqPreset {
  /** Identifies the curve. Shown through `label`. */
  name: string;
  label: MessageKey;
  preamp: number;
  bands: number[];
}

export const EQ_PRESETS: EqPreset[] = [
  { name: 'Flat', label: 'eq.flat', preamp: 0, bands: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  { name: 'Acoustic', label: 'eq.acoustic', preamp: -2, bands: [4, 4, 3, 1, 1.5, 1.5, 3, 3.5, 3, 1.5] },
  { name: 'Bass boost', label: 'eq.bassBoost', preamp: -3.5, bands: [7, 6, 4.5, 2.5, 0.5, 0, 0, 0, 0, 0] },
  { name: 'Bass cut', label: 'eq.bassCut', preamp: 0, bands: [-7, -6, -4.5, -2.5, -0.5, 0, 0, 0, 0, 0] },
  { name: 'Classical', label: 'eq.classical', preamp: -2, bands: [4.5, 3.5, 3, 2.5, -1, -1, 0, 2, 3, 4] },
  { name: 'Dance', label: 'eq.dance', preamp: -3, bands: [6, 5.5, 3, 0, 1.5, 3, 4.5, 4, 2.5, 0] },
  { name: 'Hip-hop', label: 'eq.hipHop', preamp: -3, bands: [6, 5, 1.5, 3, -1, -1, 1.5, -0.5, 2, 3] },
  { name: 'Jazz', label: 'eq.jazz', preamp: -2, bands: [4, 3, 1.5, 2, -1.5, -1.5, 0, 1.5, 3, 4] },
  { name: 'Loudness', label: 'eq.loudness', preamp: -3.5, bands: [7, 5.5, 0, 0, -1.5, 0, -2.5, 0, 5, 6.5] },
  { name: 'Pop', label: 'eq.pop', preamp: -2, bands: [-1.5, -1, 0, 2.5, 4, 4, 2.5, 0, -1, -1.5] },
  { name: 'Rock', label: 'eq.rock', preamp: -3, bands: [5.5, 4.5, 3, 1, -1, -1.5, 1, 3, 4.5, 5] },
  { name: 'Treble boost', label: 'eq.trebleBoost', preamp: -3.5, bands: [0, 0, 0, 0, 0, 0.5, 2, 4, 5.5, 7] },
  { name: 'Vocal', label: 'eq.vocal', preamp: -2, bands: [-3, -2.5, -1.5, 2, 4, 4.5, 3.5, 2, 0, -1] }
];

/** A preset's name in the language in force. */
export function presetLabel(name: string): string {
  const preset = EQ_PRESETS.find((candidate) => candidate.name === name);
  return preset ? t(preset.label) : name;
}

/** How long changes are batched for before they are sent, in milliseconds.
 *
 *  A dragged fader produces a value per pointer event — up to one per frame.
 *  Each one costs an IPC hop and an atomic settings-file write, and no ear can
 *  tell 50 ms of batching from none: the filters ramp onto a new curve over
 *  about 20 ms anyway, so the change is still arriving smoothly rather than in
 *  steps. The leading edge is sent immediately, so the first movement of a
 *  control is heard at once and only the stream behind it is throttled. */
const SEND_INTERVAL_MS = 50;

/** Sample rate the curve is drawn at.
 *
 *  Drawing needs *a* rate — a biquad's response is defined against one — and
 *  the curve is a picture of the settings rather than of the stream. 48 kHz is
 *  where the shapes are closest to what most material gets. The engine builds
 *  its real coefficients at whatever the device actually opened. */
const CURVE_RATE = 48000;

/** Decibels to a linear ratio. */
function dbToLinear(db: number): number {
  return 10 ** (db / 20);
}

/** One section's coefficients, normalised by a0 — the same cookbook forms as
 *  `dsp::biquad`, for drawing only.
 *
 *  Duplicated from Rust deliberately and narrowly: the curve has to be the
 *  *same* curve the filters make, so it is drawn from the same formula rather
 *  than from an interpolation through the fader tops, which would show a shape
 *  nobody is hearing. Only the response is duplicated; no audio passes through
 *  this. */
interface Section {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

const IDENTITY: Section = { b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 };

function normalise(b0: number, b1: number, b2: number, a0: number, a1: number, a2: number) {
  if (a0 === 0) return IDENTITY;
  return { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
}

function peaking(rate: number, freq: number, q: number, gainDb: number): Section {
  if (gainDb === 0 || freq >= rate * 0.49) return IDENTITY;
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * freq) / rate;
  const sin = Math.sin(w0);
  const cos = Math.cos(w0);
  const alpha = sin / (2 * q);
  return normalise(
    1 + alpha * a,
    -2 * cos,
    1 - alpha * a,
    1 + alpha / a,
    -2 * cos,
    1 - alpha / a
  );
}

function shelf(rate: number, freq: number, gainDb: number, high: boolean): Section {
  if (gainDb === 0 || freq >= rate * 0.49) return IDENTITY;
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * freq) / rate;
  const sin = Math.sin(w0);
  const cos = Math.cos(w0);
  const alpha = (sin / 2) * Math.SQRT2;
  const twoSqrtAlpha = 2 * Math.sqrt(a) * alpha;
  const sign = high ? 1 : -1;

  return normalise(
    a * (a + 1 + sign * (a - 1) * cos + twoSqrtAlpha),
    -2 * sign * a * (a - 1 + sign * (a + 1) * cos),
    a * (a + 1 + sign * (a - 1) * cos - twoSqrtAlpha),
    a + 1 - sign * (a - 1) * cos + twoSqrtAlpha,
    2 * sign * (a - 1 - sign * (a + 1) * cos),
    a + 1 - sign * (a - 1) * cos - twoSqrtAlpha
  );
}

/** Response of one section at `freq`, in decibels. */
function sectionDb(section: Section, rate: number, freq: number): number {
  const w = (2 * Math.PI * freq) / rate;
  const numRe = section.b0 + section.b1 * Math.cos(w) + section.b2 * Math.cos(2 * w);
  const numIm = -(section.b1 * Math.sin(w) + section.b2 * Math.sin(2 * w));
  const denRe = 1 + section.a1 * Math.cos(w) + section.a2 * Math.cos(2 * w);
  const denIm = -(section.a1 * Math.sin(w) + section.a2 * Math.sin(2 * w));

  const num = Math.hypot(numRe, numIm);
  const den = Math.hypot(denRe, denIm);
  if (den === 0 || num === 0) return 0;
  return 20 * Math.log10(num / den);
}

/** A point on the drawn curve: a frequency and the gain the chain gives it. */
export interface CurvePoint {
  hz: number;
  db: number;
}

class DspState {
  /** The master switch. Everything below it is gated by this one, so it is
   *  an A/B of the whole chain rather than ten switches to find. */
  enabled = $state(true);

  eqEnabled = $state(false);
  preampDb = $state(0);
  /** Ten gains in decibels, low to high. Replaced rather than mutated in
   *  place, so a `$derived` over it re-runs. */
  bands = $state<number[]>(new Array(BAND_FREQS.length).fill(0));
  eqMode = $state<EqMode>('graphic');
  /** Per-band parametric centres/Q. Replaced rather than mutated, like
   *  `bands`. Stored in graphic mode too, so switching modes keeps them. */
  bandsFreqHz = $state<number[]>([...BAND_FREQS]);
  bandsQ = $state<number[]>(new Array(BAND_FREQS.length).fill(BAND_Q));

  toneEnabled = $state(false);
  bassDb = $state(0);
  trebleDb = $state(0);

  limiter = $state(false);
  balance = $state(0);
  stereoExpand = $state(0);
  tempo = $state(1);
  crossfadeMs = $state(0);

  replayGainMode = $state<ReplayGainMode>('off');
  replayGainPreampDb = $state(0);
  replayGainPreventClipping = $state(true);

  /** False until the backend has answered.
   *
   *  {@link send} holds everything back until it is true, because a control
   *  touched before the stored settings arrive is working against the
   *  defaults: the snapshot it would send carries a default for every *other*
   *  field, and writing that to the file replaces a stored curve with a flat
   *  one. Nothing is lost by holding it — {@link adopt} is about to
   *  overwrite that control's own value with the stored one anyway.
   *
   *  It is set even when the fetch fails, so that outside Tauri, where there
   *  is nothing to fetch and nothing to persist, every control still works. */
  loaded = $state(false);

  /** The centres actually in use: the placed ones in parametric mode, the
   *  ISO series in graphic. What fader labels and the drawn curve resolve
   *  against, so both describe the same sections the engine built. */
  readonly effectiveBandFreqs = $derived(
    this.eqMode === 'parametric' ? this.bandsFreqHz : [...BAND_FREQS]
  );

  /** Which preset the current band gains are, or null for a curve of your
   *  own. Compared on the bands alone: the preamp is a headroom decision and
   *  someone who nudges it has not stopped listening to Rock. */
  readonly preset = $derived.by(() => {
    const found = EQ_PRESETS.find((candidate) =>
      candidate.bands.every((gain, i) => Math.abs(gain - (this.bands[i] ?? 0)) < 0.05)
    );
    return found?.name ?? null;
  });

  /** Whether bit-perfect mode is holding all of this out of the path. The
   *  settings stay as they are, can still be changed, and come back into force
   *  when the mode goes off. */
  readonly bypassed = $derived(settings.bitPerfect);

  /** Whether the chain is switched in, as far as its switches go. */
  readonly live = $derived(this.enabled && !this.bypassed);

  /** Whether anything in the chain is actually doing something.
   *
   *  What the UI badges, and deliberately not what it *claims*: the engine's
   *  `bit_perfect` is the honest account of the consequences, and this is
   *  only whether the panel has something switched on. */
  readonly active = $derived.by(() => {
    if (!this.live) return false;
    const eq = this.eqEnabled && (this.preampDb !== 0 || this.bands.some((g) => g !== 0));
    const tone = this.toneEnabled && (this.bassDb !== 0 || this.trebleDb !== 0);
    return (
      eq ||
      tone ||
      this.limiter ||
      this.balance !== 0 ||
      this.stereoExpand !== 0 ||
      this.tempo !== 1 ||
      // Settings-side only, like everything else in this derivation: whether
      // a gain is actually applied depends on the playing file's tags, and
      // only the engine's snapshot can say that. The panel reads both.
      this.replayGainMode !== 'off'
    );
  });

  /** Whether anything in the player's Sound modal is switched in — what the
   *  lamp under its key reports.
   *
   *  Tone counts by its switch, as its own lamp does, so this one is lit
   *  whenever any lamp inside the modal is. The crossfade alone counts without
   *  the master switch, because the engine runs it without consulting it: it
   *  happens between two decoders rather than in the chain, and a lamp that
   *  went dark while it carried on would be wrong. */
  readonly soundEngaged = $derived(
    (this.crossfadeMs > 0 && !this.bypassed) ||
      (this.live &&
        (this.replayGainMode !== 'off' ||
          this.toneEnabled ||
          this.limiter ||
          this.balance !== 0 ||
          this.stereoExpand !== 0 ||
          this.tempo !== 1))
  );

  /** The chain's combined response, as points to draw.
   *
   *  Log-spaced across the audible band, because that is how the ear is
   *  spaced and how the faders are laid out: linear points would spend most
   *  of their resolution above 10 kHz, where the curve is one line. */
  readonly curvePoints = $derived.by<CurvePoint[]>(() => {
    const points: CurvePoint[] = [];
    const sections: Section[] = [];

    if (this.enabled && this.eqEnabled) {
      // The shape being heard: graphic centres in graphic mode, the placed
      // ones in parametric — the same resolution the engine applies.
      const freqs = this.eqMode === 'parametric' ? this.bandsFreqHz : BAND_FREQS;
      for (const [i, hz] of freqs.entries()) {
        const q = this.eqMode === 'parametric' ? (this.bandsQ[i] ?? BAND_Q) : BAND_Q;
        sections.push(peaking(CURVE_RATE, hz, q, this.bands[i] ?? 0));
      }
    }
    if (this.enabled && this.toneEnabled) {
      sections.push(shelf(CURVE_RATE, BASS_HZ, this.bassDb, false));
      sections.push(shelf(CURVE_RATE, TREBLE_HZ, this.trebleDb, true));
    }
    const preamp = this.enabled && this.eqEnabled ? this.preampDb : 0;

    const steps = 128;
    for (let i = 0; i <= steps; i += 1) {
      const hz = 20 * (20000 / 20) ** (i / steps);
      let db = preamp;
      for (const section of sections) db += sectionDb(section, CURVE_RATE, hz);
      points.push({ hz, db });
    }
    return points;
  });

  /** Gain at the loudest point of the curve, in decibels.
   *
   *  What the preamp is for, and worth showing: a curve peaking at +9 dB will
   *  clip anything mastered loud, and the number is the argument for pulling
   *  the preamp down (or switching the limiter on). */
  readonly peakDb = $derived(
    this.curvePoints.reduce((peak, point) => Math.max(peak, point.db), 0)
  );

  // --- loading and sending -------------------------------------------------

  private timer: ReturnType<typeof setTimeout> | null = null;
  private pending = false;
  private lastSent = 0;

  /** Fetch the stored settings. Outside Tauri the defaults stand and every
   *  control still works — nothing persists and nothing is heard. */
  async load() {
    try {
      const stored = await ipc.getSettings();
      // Guarded like every other section: a backend older than this build has
      // no `dsp`, and a TypeError here would leave the panel half-loaded.
      const dsp = stored.dsp;
      if (dsp) this.adopt(dsp);
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) console.error('get_settings failed', e);
    } finally {
      this.loaded = true;
    }
  }

  /** Take a settings payload as the new truth, without sending it back. */
  adopt(dsp: DspSettings) {
    this.enabled = dsp.enabled ?? true;
    this.eqEnabled = dsp.eq_enabled ?? false;
    this.preampDb = dsp.preamp_db ?? 0;
    this.bands = normaliseBands(dsp.bands_db);
    this.eqMode = dsp.eq_mode ?? 'graphic';
    this.bandsFreqHz = normaliseFreqs(dsp.bands_freq_hz);
    this.bandsQ = normaliseQs(dsp.bands_q);
    this.toneEnabled = dsp.tone_enabled ?? false;
    this.bassDb = dsp.bass_db ?? 0;
    this.trebleDb = dsp.treble_db ?? 0;
    this.limiter = dsp.limiter ?? false;
    this.balance = dsp.balance ?? 0;
    this.stereoExpand = dsp.stereo_expand ?? 0;
    this.tempo = dsp.tempo ?? 1;
    this.crossfadeMs = dsp.crossfade_ms ?? 0;
    this.replayGainMode = dsp.replay_gain_mode ?? 'off';
    this.replayGainPreampDb = dsp.replay_gain_preamp_db ?? 0;
    this.replayGainPreventClipping = dsp.replay_gain_prevent_clipping ?? true;
  }

  /** The settings in the shape the Rust side stores them. */
  snapshot(): DspSettings {
    return {
      enabled: this.enabled,
      eq_enabled: this.eqEnabled,
      preamp_db: this.preampDb,
      bands_db: [...this.bands],
      eq_mode: this.eqMode,
      bands_freq_hz: [...this.bandsFreqHz],
      bands_q: [...this.bandsQ],
      tone_enabled: this.toneEnabled,
      bass_db: this.bassDb,
      treble_db: this.trebleDb,
      limiter: this.limiter,
      balance: this.balance,
      stereo_expand: this.stereoExpand,
      tempo: this.tempo,
      crossfade_ms: this.crossfadeMs,
      replay_gain_mode: this.replayGainMode,
      replay_gain_preamp_db: this.replayGainPreampDb,
      replay_gain_prevent_clipping: this.replayGainPreventClipping
    };
  }

  // --- the controls --------------------------------------------------------

  setEnabled(value: boolean) {
    this.enabled = value;
    this.send();
  }

  setEqEnabled(value: boolean) {
    this.eqEnabled = value;
    this.send();
  }

  setToneEnabled(value: boolean) {
    this.toneEnabled = value;
    this.send();
  }

  setLimiter(value: boolean) {
    this.limiter = value;
    this.send();
  }

  setBand(index: number, db: number) {
    if (index < 0 || index >= BAND_FREQS.length) return;
    const next = [...this.bands];
    next[index] = clampGain(db);
    this.bands = next;
    // Moving a fader is a statement about the EQ, so it switches it on
    // rather than being filed away for later. Nobody drags a control they
    // expect to do nothing.
    if (!this.eqEnabled) this.eqEnabled = true;
    this.send();
  }

  setPreamp(db: number) {
    this.preampDb = clampGain(db);
    this.send();
  }

  setEqMode(mode: EqMode) {
    this.eqMode = mode;
    this.send();
  }

  /** Place one band's centre. Like a fader move, it switches the EQ on:
   *  nobody drags a control they expect to do nothing. */
  setBandFreq(index: number, hz: number) {
    if (index < 0 || index >= BAND_FREQS.length) return;
    const next = [...this.bandsFreqHz];
    next[index] = Math.round(clamp(hz, MIN_BAND_FREQ_HZ, MAX_BAND_FREQ_HZ));
    this.bandsFreqHz = next;
    if (!this.eqEnabled) this.eqEnabled = true;
    this.send();
  }

  setBandQ(index: number, q: number) {
    if (index < 0 || index >= BAND_FREQS.length) return;
    const next = [...this.bandsQ];
    next[index] = Math.round(clamp(q, MIN_BAND_Q, MAX_BAND_Q) * 100) / 100;
    this.bandsQ = next;
    if (!this.eqEnabled) this.eqEnabled = true;
    this.send();
  }

  setBass(db: number) {
    this.bassDb = clampGain(db);
    if (!this.toneEnabled) this.toneEnabled = true;
    this.send();
  }

  setTreble(db: number) {
    this.trebleDb = clampGain(db);
    if (!this.toneEnabled) this.toneEnabled = true;
    this.send();
  }

  setBalance(value: number) {
    this.balance = clamp(value, -1, 1);
    this.send();
  }

  setStereoExpand(value: number) {
    this.stereoExpand = clamp(value, 0, 1);
    this.send();
  }

  setTempo(value: number) {
    // Two decimal places: the knob is continuous but the readout is not, and
    // a tempo of 1.0000001 would show as 1.00x while refusing to match the
    // reset it looks identical to.
    this.tempo = Math.round(clamp(value, MIN_TEMPO, MAX_TEMPO) * 100) / 100;
    this.send();
  }

  nudgeTempo(delta: number) {
    this.setTempo(this.tempo + delta);
  }

  setCrossfadeMs(ms: number) {
    this.crossfadeMs = Math.max(0, Math.round(ms));
    this.send();
  }

  setReplayGainMode(mode: ReplayGainMode) {
    this.replayGainMode = mode;
    this.send();
  }

  setReplayGainPreamp(db: number) {
    this.replayGainPreampDb = clamp(db, -MAX_REPLAY_GAIN_PREAMP_DB, MAX_REPLAY_GAIN_PREAMP_DB);
    this.send();
  }

  setReplayGainPreventClipping(value: boolean) {
    this.replayGainPreventClipping = value;
    this.send();
  }

  /** Apply a named preset's curve and its preamp. */
  applyPreset(name: string) {
    const preset = EQ_PRESETS.find((candidate) => candidate.name === name);
    if (!preset) return;
    this.bands = [...preset.bands];
    this.preampDb = preset.preamp;
    if (!this.eqEnabled) this.eqEnabled = true;
    this.send();
  }

  /** Flatten the EQ, leaving everything else alone. */
  resetEq() {
    this.bands = new Array(BAND_FREQS.length).fill(0);
    this.preampDb = 0;
    this.send();
  }

  /** Put every control back to neutral, including the ones that are not
   *  part of the EQ. The way out of a setting you cannot find. */
  resetAll() {
    this.bands = new Array(BAND_FREQS.length).fill(0);
    this.preampDb = 0;
    this.eqEnabled = false;
    this.eqMode = 'graphic';
    this.bandsFreqHz = [...BAND_FREQS];
    this.bandsQ = new Array(BAND_FREQS.length).fill(BAND_Q);
    this.toneEnabled = false;
    this.bassDb = 0;
    this.trebleDb = 0;
    this.limiter = false;
    this.balance = 0;
    this.stereoExpand = 0;
    this.tempo = 1;
    this.replayGainMode = 'off';
    this.replayGainPreampDb = 0;
    this.replayGainPreventClipping = true;
    // Including the crossfade. It is the one control here that is not in the
    // sample chain — which is why the master switch and `active` leave it
    // alone — but it is still a control on this panel, and "the way out of a
    // setting you cannot find" has to mean all of them.
    this.crossfadeMs = 0;
    this.send();
  }

  /** Send the current settings, at most one every {@link SEND_INTERVAL_MS}.
   *
   *  Leading edge first so the first movement is immediate, then a trailing
   *  send so the value the control came to rest at is never the one that got
   *  dropped. Fire and forget: the UI has already moved, and a failed write
   *  must not drag a fader back under the hand holding it. */
  private send() {
    // See `loaded`: before the stored settings have arrived, this snapshot is
    // mostly defaults, and sending it would write them over the file.
    if (!this.loaded) return;

    const now = Date.now();
    const since = now - this.lastSent;

    if (since >= SEND_INTERVAL_MS && this.timer === null) {
      this.lastSent = now;
      this.push();
      return;
    }

    this.pending = true;
    if (this.timer !== null) return;
    this.timer = setTimeout(
      () => {
        this.timer = null;
        if (!this.pending) return;
        this.pending = false;
        this.lastSent = Date.now();
        this.push();
      },
      Math.max(0, SEND_INTERVAL_MS - since)
    );
  }

  private push() {
    ipc.setDspSettings(this.snapshot()).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_dsp_settings failed', e);
    });
  }
}

function clamp(value: number, low: number, high: number): number {
  if (!Number.isFinite(value)) return low;
  return Math.min(high, Math.max(low, value));
}

function clampGain(db: number): number {
  return clamp(db, -MAX_GAIN_DB, MAX_GAIN_DB);
}

/** Ten band centres, whatever arrived: a finite value clamps into range, a
 *  missing or non-finite one falls back to that band's graphic centre —
 *  the same resolution the Rust side applies, so the two never disagree
 *  about what a corrupt entry means. */
function normaliseFreqs(freqs: number[] | undefined): number[] {
  const out: number[] = [...BAND_FREQS];
  if (!Array.isArray(freqs)) return out;
  for (let i = 0; i < out.length; i += 1) {
    const value = freqs[i];
    out[i] =
      typeof value === 'number' && Number.isFinite(value)
        ? clamp(value, MIN_BAND_FREQ_HZ, MAX_BAND_FREQ_HZ)
        : BAND_FREQS[i] ?? MIN_BAND_FREQ_HZ;
  }
  return out;
}

function normaliseQs(qs: number[] | undefined): number[] {
  const out = new Array(BAND_FREQS.length).fill(BAND_Q);
  if (!Array.isArray(qs)) return out;
  for (let i = 0; i < out.length; i += 1) {
    const value = qs[i];
    out[i] =
      typeof value === 'number' && Number.isFinite(value)
        ? clamp(value, MIN_BAND_Q, MAX_BAND_Q)
        : BAND_Q;
  }
  return out;
}

/** Ten gains, whatever arrived.
 *
 *  A file written by a build with a different band count — or hand-edited —
 *  must not leave the panel with nine faders and an `undefined`. */
function normaliseBands(bands: number[] | undefined): number[] {
  const out = new Array(BAND_FREQS.length).fill(0);
  if (!Array.isArray(bands)) return out;
  for (let i = 0; i < out.length; i += 1) {
    const value = bands[i];
    out[i] = typeof value === 'number' && Number.isFinite(value) ? clampGain(value) : 0;
  }
  return out;
}

/** Decibels as the panel writes them: one decimal place, signed, and a bare
 *  zero rather than `+0.0`. */
export function formatDb(db: number): string {
  if (Math.abs(db) < 0.05) return '0.0';
  return `${db > 0 ? '+' : ''}${db.toFixed(1)}`;
}

/** A crossfade length as the panel writes it. */
export function formatCrossfade(ms: number): string {
  if (ms === 0) return t('dsp.crossfadeOff');
  return `${(ms / 1000).toFixed(ms % 1000 === 0 ? 0 : 1)}s`;
}

export { dbToLinear };

export const dsp = new DspState();
