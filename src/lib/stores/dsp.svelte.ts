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

import { ipc, IpcUnavailableError, type DspSettings } from '../ipc';

export type { DspSettings };

/** Band centres in hertz: the ISO octave series, matching `dsp::eq`. */
export const BAND_FREQS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000] as const;

/** What each fader is labelled. Thousands as `K`, the way every EQ has. */
export const BAND_LABELS = ['31', '62', '125', '250', '500', '1K', '2K', '4K', '8K', '16K'];

/** Band Q, matching `dsp::eq::BAND_Q`. Only used for drawing the curve. */
const BAND_Q = 1.41;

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

/** A named curve. The gains are this project's own, chosen by ear against the
 *  band Q above rather than lifted from anywhere: a preset for a 10-band EQ at
 *  these centres is a set of numbers that only makes sense for these filters.
 *
 *  Each carries a preamp that takes back roughly half of whatever it boosts,
 *  so switching presets does not also change how loud the music is. */
export interface EqPreset {
  name: string;
  preamp: number;
  bands: number[];
}

export const EQ_PRESETS: EqPreset[] = [
  { name: 'Flat', preamp: 0, bands: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  { name: 'Acoustic', preamp: -2, bands: [4, 4, 3, 1, 1.5, 1.5, 3, 3.5, 3, 1.5] },
  { name: 'Bass boost', preamp: -3.5, bands: [7, 6, 4.5, 2.5, 0.5, 0, 0, 0, 0, 0] },
  { name: 'Bass cut', preamp: 0, bands: [-7, -6, -4.5, -2.5, -0.5, 0, 0, 0, 0, 0] },
  { name: 'Classical', preamp: -2, bands: [4.5, 3.5, 3, 2.5, -1, -1, 0, 2, 3, 4] },
  { name: 'Dance', preamp: -3, bands: [6, 5.5, 3, 0, 1.5, 3, 4.5, 4, 2.5, 0] },
  { name: 'Hip-hop', preamp: -3, bands: [6, 5, 1.5, 3, -1, -1, 1.5, -0.5, 2, 3] },
  { name: 'Jazz', preamp: -2, bands: [4, 3, 1.5, 2, -1.5, -1.5, 0, 1.5, 3, 4] },
  { name: 'Loudness', preamp: -3.5, bands: [7, 5.5, 0, 0, -1.5, 0, -2.5, 0, 5, 6.5] },
  { name: 'Pop', preamp: -2, bands: [-1.5, -1, 0, 2.5, 4, 4, 2.5, 0, -1, -1.5] },
  { name: 'Rock', preamp: -3, bands: [5.5, 4.5, 3, 1, -1, -1.5, 1, 3, 4.5, 5] },
  { name: 'Treble boost', preamp: -3.5, bands: [0, 0, 0, 0, 0, 0.5, 2, 4, 5.5, 7] },
  { name: 'Vocal', preamp: -2, bands: [-3, -2.5, -1.5, 2, 4, 4.5, 3.5, 2, 0, -1] }
];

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

  toneEnabled = $state(false);
  bassDb = $state(0);
  trebleDb = $state(0);

  limiter = $state(false);
  balance = $state(0);
  stereoExpand = $state(0);
  tempo = $state(1);
  crossfadeMs = $state(0);

  /** False until the backend has answered. The panel reads it so a fader
   *  cannot be dragged from the default position before the stored one has
   *  arrived — which would send the default back as if it were a choice. */
  loaded = $state(false);

  /** Which preset the current band gains are, or null for a curve of your
   *  own. Compared on the bands alone: the preamp is a headroom decision and
   *  someone who nudges it has not stopped listening to Rock. */
  readonly preset = $derived.by(() => {
    const found = EQ_PRESETS.find((candidate) =>
      candidate.bands.every((gain, i) => Math.abs(gain - (this.bands[i] ?? 0)) < 0.05)
    );
    return found?.name ?? null;
  });

  /** Whether anything in the chain is actually doing something.
   *
   *  What the UI badges, and deliberately not what it *claims*: the engine's
   *  `bit_perfect` is the honest account of the consequences, and this is
   *  only whether the panel has something switched on. */
  readonly active = $derived.by(() => {
    if (!this.enabled) return false;
    const eq = this.eqEnabled && (this.preampDb !== 0 || this.bands.some((g) => g !== 0));
    const tone = this.toneEnabled && (this.bassDb !== 0 || this.trebleDb !== 0);
    return (
      eq ||
      tone ||
      this.limiter ||
      this.balance !== 0 ||
      this.stereoExpand !== 0 ||
      this.tempo !== 1
    );
  });

  /** The chain's combined response, as points to draw.
   *
   *  Log-spaced across the audible band, because that is how the ear is
   *  spaced and how the faders are laid out: linear points would spend most
   *  of their resolution above 10 kHz, where the curve is one line. */
  readonly curvePoints = $derived.by<CurvePoint[]>(() => {
    const points: CurvePoint[] = [];
    const sections: Section[] = [];

    if (this.enabled && this.eqEnabled) {
      for (const [i, hz] of BAND_FREQS.entries()) {
        sections.push(peaking(CURVE_RATE, hz, BAND_Q, this.bands[i] ?? 0));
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
    this.toneEnabled = dsp.tone_enabled ?? false;
    this.bassDb = dsp.bass_db ?? 0;
    this.trebleDb = dsp.treble_db ?? 0;
    this.limiter = dsp.limiter ?? false;
    this.balance = dsp.balance ?? 0;
    this.stereoExpand = dsp.stereo_expand ?? 0;
    this.tempo = dsp.tempo ?? 1;
    this.crossfadeMs = dsp.crossfade_ms ?? 0;
  }

  /** The settings in the shape the Rust side stores them. */
  snapshot(): DspSettings {
    return {
      enabled: this.enabled,
      eq_enabled: this.eqEnabled,
      preamp_db: this.preampDb,
      bands_db: [...this.bands],
      tone_enabled: this.toneEnabled,
      bass_db: this.bassDb,
      treble_db: this.trebleDb,
      limiter: this.limiter,
      balance: this.balance,
      stereo_expand: this.stereoExpand,
      tempo: this.tempo,
      crossfade_ms: this.crossfadeMs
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
    this.toneEnabled = false;
    this.bassDb = 0;
    this.trebleDb = 0;
    this.limiter = false;
    this.balance = 0;
    this.stereoExpand = 0;
    this.tempo = 1;
    this.send();
  }

  /** Send the current settings, at most one every {@link SEND_INTERVAL_MS}.
   *
   *  Leading edge first so the first movement is immediate, then a trailing
   *  send so the value the control came to rest at is never the one that got
   *  dropped. Fire and forget: the UI has already moved, and a failed write
   *  must not drag a fader back under the hand holding it. */
  private send() {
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
  if (ms === 0) return 'Off';
  return `${(ms / 1000).toFixed(ms % 1000 === 0 ? 0 : 1)}s`;
}

export { dbToLinear };

export const dsp = new DspState();
