/** Appearance settings, mirrored from the Rust side.
 *
 *  The backend owns the settings file; this holds a copy and writes changes
 *  back through `ipc`. Nothing here touches the filesystem — see
 *  `docs/settings.md`.
 *
 *  Four independent axes, each applied as an attribute on `<html>`:
 *  theme owns colour, skin owns form and motion, density owns scale, and
 *  motion overrides duration. `docs/ui-skins.md` has the token contract. */

import { ipc, IpcUnavailableError } from '../ipc';
import type { AudioSettings, DensityId, MotionId, SkinId, ThemeId, UiSettings } from '../ipc';

// The axis types are the serde contract, so they are defined alongside the
// command surface in ipc.ts. Re-exported here because components reach for the
// store, not the IPC layer.
export type { AudioSettings, DensityId, MotionId, SkinId, ThemeId };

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

  /** Write the four axes onto `<html>`. Called from one `$effect` in the shell. */
  apply() {
    if (typeof document === 'undefined') return;
    const el = document.documentElement;
    el.dataset.theme = this.resolvedTheme;
    el.dataset.skin = this.skin;
    el.dataset.density = this.density;
    el.dataset.motion = this.motion;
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
      // Guarded: a backend older than this build has no `audio` or `library`
      // section, and a TypeError here would throw away the appearance settings
      // too.
      this.deviceId = stored.audio?.device_id ?? null;
      this.exclusive = stored.audio?.exclusive ?? false;
      this.bufferMs = stored.audio?.buffer_ms ?? 20;
      this.lastFolder = stored.library?.last_folder ?? null;
      this.folders = stored.library?.folders ?? [];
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
      motion: this.motion
    };
  }

  /** Fire-and-forget: the UI has already updated, and a failed write should not
   *  roll back what the user sees. The choices are discrete, so there is nothing
   *  to debounce. */
  private persist() {
    ipc.setUiSettings(this.snapshot()).catch((e) => {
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
