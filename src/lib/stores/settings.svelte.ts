/** Appearance settings, mirrored from the Rust side.
 *
 *  The backend owns the settings file; this holds a copy and writes changes
 *  back through `ipc`. Nothing here touches the filesystem — see
 *  `docs/settings.md`.
 *
 *  Seven independent axes, each applied as an attribute on `<html>`: theme owns
 *  colour, skin owns form and motion, density owns scale, motion overrides
 *  duration, gradient shapes the accent ramps, transparency clears the window
 *  backing, and the art backdrop decides how the player is backed.
 *  `docs/ui-skins.md` has the token contract.
 *
 *  The accent is the exception: a continuous value rather than an enum, written
 *  as an inline custom property. See `apply`. */

import { ipc, IpcUnavailableError } from '../ipc';
import type {
  ArtBackdropId,
  AudioSettings,
  DensityId,
  GradientId,
  MotionId,
  SkinId,
  ThemeId,
  TransparencyId,
  UiSettings,
  WindowEffectStatus
} from '../ipc';

// The axis types are the serde contract, so they are defined alongside the
// command surface in ipc.ts. Re-exported here because components reach for the
// store, not the IPC layer.
export type {
  ArtBackdropId,
  AudioSettings,
  DensityId,
  GradientId,
  MotionId,
  SkinId,
  ThemeId,
  TransparencyId,
  WindowEffectStatus
};

/** Accents the picker offers, beside the theme's own.
 *
 *  Chosen for contrast against both themes' surfaces rather than for a palette:
 *  each is readable as a 1px focus ring on `--bg-base` and as a fill behind
 *  `--on-accent`. Original values — see CONTRIBUTING.md on provenance. */
export const ACCENT_PRESETS: { hex: string; name: string }[] = [
  { hex: '#2dd4bf', name: 'Teal' },
  { hex: '#60a5fa', name: 'Azure' },
  { hex: '#a78bfa', name: 'Iris' },
  { hex: '#f472b6', name: 'Rose' },
  { hex: '#fb923c', name: 'Amber' },
  { hex: '#4ade80', name: 'Lime' }
];

/** The one shape an accent may take, matching `UiSettings::sanitized` in Rust.
 *  Validated on both sides: the webview to keep a half-typed value out of the
 *  DOM, the Rust side because a settings file can be hand-edited. */
export const ACCENT_PATTERN = /^#[0-9a-f]{6}$/i;

/** Custom properties the accent override writes, cleared together. */
const ACCENT_PROPS = ['--accent', '--accent-alt', '--on-accent'] as const;

/** Readable text and iconography over `hex`.
 *
 *  Without this a pale custom accent puts near-white on near-white in the
 *  player's primary transport button, which is a fill of `--accent` carrying
 *  `--on-accent`. Relative luminance per WCAG; the threshold is where white
 *  and near-black cross over in contrast against the fill. */
function readableOn(hex: string): string {
  const channel = (offset: number) => {
    const srgb = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
  };
  const luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
  return luminance > 0.36 ? '#07100f' : '#ffffff';
}

/** Exclusive-mode device periods the picker offers, in milliseconds.
 *
 *  Below ~5 ms WASAPI refuses the period on most endpoints; above ~50 ms the
 *  latency is audible when seeking and buys nothing, since the ring already
 *  absorbs decode jitter. The Rust side clamps to 5..1000 regardless. */
export const BUFFER_MS_OPTIONS = [5, 10, 20, 50] as const;

/** Resolved colour theme — what actually lands on `data-theme`. */
type ResolvedTheme = 'dark' | 'light';

const LIGHT_QUERY = '(prefers-color-scheme: light)';

class SettingsState {
  skin = $state<SkinId>('aurora');
  theme = $state<ThemeId>('dark');
  density = $state<DensityId>('comfortable');
  motion = $state<MotionId>('full');
  gradient = $state<GradientId>('soft');
  transparency = $state<TransparencyId>('off');
  artBackdrop = $state<ArtBackdropId>('blend');

  /** Accent override as `#rrggbb`, or null for the theme's own accent. */
  accent = $state<string | null>(null);

  /** What Windows actually granted for `transparency`, as the Rust side
   *  reported it, or null before anything has been asked for.
   *
   *  Mica needs Windows 11 and Acrylic needs 1809, so the request can be
   *  refused. The screen reports this rather than the request: claiming an
   *  effect that was refused is the same class of dishonesty as a bit-perfect
   *  badge the engine never set. */
  effect = $state<WindowEffectStatus | null>(null);

  /** Output device id (a WASAPI endpoint ID), or null for the system default.
   *  Kept even when the device is absent: unplugging a DAC should not silently
   *  rewrite the choice, and the engine falls back to the default at open
   *  time. */
  deviceId = $state<string | null>(null);

  /** Whether to ask WASAPI for the device exclusively. A request, not a
   *  result: the engine reports whether it was granted, and exclusive mode
   *  alone is not bit-perfect. */
  exclusive = $state(false);

  /** Exclusive-mode device period in milliseconds. */
  bufferMs = $state(20);

  /** Folder the Folders view last opened, reopened on launch. Null on a
   *  fresh install. */
  lastFolder = $state<string | null>(null);

  /** Roots the library scans and watches. The Rust side owns this list and
   *  returns the new one from every change, so it is never edited locally —
   *  adding a folder also grants the webview read access under it, and the
   *  backend is the only thing allowed to decide that happened. */
  folders = $state<string[]>([]);

  /** False until the backend has answered, so the shell can avoid showing a
   *  frame of the default skin before the chosen one arrives. */
  loaded = $state(false);

  /** Tracks the OS colour preference so `theme: 'system'` stays live rather
   *  than being sampled once at startup. */
  private systemPrefersLight = $state(false);

  readonly resolvedTheme = $derived<ResolvedTheme>(
    this.theme === 'system' ? (this.systemPrefersLight ? 'light' : 'dark') : this.theme
  );

  constructor() {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia(LIGHT_QUERY);
    this.systemPrefersLight = mq.matches;
    // Never removed: this instance lives for the lifetime of the document.
    mq.addEventListener('change', (e) => (this.systemPrefersLight = e.matches));
  }

  /** Write the appearance axes onto `<html>`. Called from one `$effect` in the
   *  shell, and the only place any of this is written.
   *
   *  The accent is the one axis that is not an attribute, because it is not an
   *  enum: a colour the user typed cannot be matched by a stylesheet rule. It
   *  goes on as an inline custom property, which is this codebase's first
   *  runtime token write. `src/lib/tokens.ts` argues against reaching for one,
   *  and rightly — a token belongs in CSS where the cascade applies it — but
   *  that reasoning covers tokens the *app* defines, not a value only the user
   *  can supply. This is the exception, not drift.
   *
   *  Inline on `<html>` also outranks `[data-theme="light"]`, which is the
   *  intent: a colour someone picked should not change when they flip the
   *  theme. `--accent-soft`, `--accent-glow` and `--accent-gradient` are mixed
   *  from `--accent` in tokens.css, so they follow with nothing written here. */
  apply() {
    if (typeof document === 'undefined') return;
    const el = document.documentElement;
    el.dataset.theme = this.resolvedTheme;
    el.dataset.skin = this.skin;
    el.dataset.density = this.density;
    el.dataset.motion = this.motion;
    el.dataset.gradient = this.gradient;
    el.dataset.transparency = this.transparency;

    const accent = this.accent;
    if (accent !== null && ACCENT_PATTERN.test(accent)) {
      el.style.setProperty('--accent', accent);
      // Lightened rather than hue-shifted: the shipped pair is a hue step the
      // brand chose, and guessing a second hue from an arbitrary colour lands
      // somewhere unintended as often as not. A lighter tint of the same hue is
      // a gradient in every case.
      el.style.setProperty('--accent-alt', `color-mix(in oklab, ${accent} 76%, white)`);
      el.style.setProperty('--on-accent', readableOn(accent));
    } else {
      for (const prop of ACCENT_PROPS) el.style.removeProperty(prop);
    }
  }

  /** Fetch the stored settings. Outside Tauri the defaults stand and the UI
   *  still works — skins switch, nothing persists. */
  async load() {
    try {
      const stored = await ipc.getSettings();
      this.skin = stored.ui.skin;
      this.theme = stored.ui.theme;
      this.density = stored.ui.density;
      this.motion = stored.ui.motion;
      // Guarded like the audio section below: a backend older than this build
      // has no gradient, transparency, art-backdrop or accent field, and a
      // TypeError here would throw away the skin and theme too.
      this.gradient = stored.ui.gradient ?? 'soft';
      this.transparency = stored.ui.transparency ?? 'off';
      this.artBackdrop = stored.ui.art_backdrop ?? 'blend';
      this.accent = stored.ui.accent ?? null;
      // Guarded: a backend older than this build has no `audio` or `library`
      // section, and a TypeError here would throw away the appearance settings
      // too.
      this.deviceId = stored.audio?.device_id ?? null;
      this.exclusive = stored.audio?.exclusive ?? false;
      this.bufferMs = stored.audio?.buffer_ms ?? 20;
      this.lastFolder = stored.library?.last_folder ?? null;
      this.folders = stored.library?.folders ?? [];
      // The window effect is applied at startup, from the file, before this
      // runs. Asking what it achieved is a separate read because the answer is
      // the compositor's, not the settings file's.
      this.effect = await ipc.windowEffectStatus();
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) console.error('get_settings failed', e);
    } finally {
      this.loaded = true;
    }
  }

  /** Persisted separately from the appearance axes: it changes on navigation
   *  rather than on a settings change, and shares none of their validation. */
  setLastFolder(path: string) {
    if (this.lastFolder === path) return;
    this.lastFolder = path;
    ipc.setLastFolder(path).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_last_folder failed', e);
    });
  }

  setSkin(skin: SkinId) {
    this.skin = skin;
    this.persist();
  }

  setTheme(theme: ThemeId) {
    this.theme = theme;
    this.persist();
  }

  setDensity(density: DensityId) {
    this.density = density;
    this.persist();
  }

  setMotion(motion: MotionId) {
    this.motion = motion;
    this.persist();
  }

  setGradient(gradient: GradientId) {
    this.gradient = gradient;
    this.persist();
  }

  setTransparency(transparency: TransparencyId) {
    this.transparency = transparency;
    this.persist();
  }

  setArtBackdrop(artBackdrop: ArtBackdropId) {
    this.artBackdrop = artBackdrop;
    this.persist();
  }

  /** Null restores the theme's own accent. A malformed value is ignored rather
   *  than stored: the Rust side would drop it anyway, and writing it here first
   *  would put it on `<html>` for one frame. */
  setAccent(accent: string | null) {
    if (accent !== null && !ACCENT_PATTERN.test(accent)) return;
    this.accent = accent === null ? null : accent.toLowerCase();
    this.persist();
  }

  /** Null selects the system default endpoint. */
  setDevice(deviceId: string | null) {
    this.deviceId = deviceId;
    this.persistAudio();
  }

  setExclusive(exclusive: boolean) {
    this.exclusive = exclusive;
    this.persistAudio();
  }

  setBufferMs(bufferMs: number) {
    this.bufferMs = bufferMs;
    this.persistAudio();
  }

  /** Add a music folder. The backend validates the path, persists it, grants
   *  read access under it and starts a scan; the list it returns replaces this
   *  one. Rejections (a path that is not a directory) are the caller's to
   *  show, so this one does not swallow them. */
  async addFolder(path: string): Promise<void> {
    this.folders = await ipc.addMusicFolder(path);
  }

  /** Remove a music folder and forget its tracks. */
  async removeFolder(path: string): Promise<void> {
    this.folders = await ipc.removeMusicFolder(path);
  }

  /** Current axes in the shape the Rust side stores them. */
  private snapshot(): UiSettings {
    return {
      skin: this.skin,
      theme: this.theme,
      density: this.density,
      motion: this.motion,
      gradient: this.gradient,
      transparency: this.transparency,
      art_backdrop: this.artBackdrop,
      accent: this.accent
    };
  }

  /** Fire-and-forget: the UI has already updated, and a failed write should not
   *  roll back what the user sees. The choices are discrete, so there is nothing
   *  to debounce.
   *
   *  The reply is not fire-and-forget, though: transparency and the native
   *  window theme are applied by the handler, and the status it returns is the
   *  only honest account of what the compositor granted. */
  private persist() {
    ipc
      .setUiSettings(this.snapshot())
      .then((status) => (this.effect = status))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('set_ui_settings failed', e);
      });
  }

  /** Current output choices in the shape the Rust side stores them. */
  private audioSnapshot(): AudioSettings {
    return {
      device_id: this.deviceId,
      exclusive: this.exclusive,
      buffer_ms: this.bufferMs
    };
  }

  /** Unlike the appearance axes this one has an audible effect: the handler
   *  saves the file *and* reopens the stream at the heard position. Still
   *  fire-and-forget — if the device refuses the new format the engine falls
   *  back and reports what it actually opened, which is what the UI shows. */
  private persistAudio() {
    ipc.setAudioSettings(this.audioSnapshot()).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_audio_settings failed', e);
    });
  }
}

export const settings = new SettingsState();
