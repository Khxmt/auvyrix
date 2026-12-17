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
  CloseActionId,
  DensityId,
  GradientId,
  LyricsFontSizeId,
  LyricsSettings,
  MiniModeId,
  MotionId,
  SeekStyleId,
  SkinId,
  ThemeId,
  TransparencyId,
  UiSettings,
  WindowEffectStatus,
  WindowSettings
} from '../ipc';

// The axis types are the serde contract, so they are defined alongside the
// command surface in ipc.ts. Re-exported here because components reach for the
// store, not the IPC layer.
export type {
  ArtBackdropId,
  AudioSettings,
  CloseActionId,
  DensityId,
  GradientId,
  LyricsFontSizeId,
  LyricsSettings,
  MiniModeId,
  MotionId,
  SeekStyleId,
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

  /** Whether the playing cover bleeds edge-to-edge into the background of the
   *  player and of the now-playing bar. Only has an effect while
   *  `artBackdrop` is `blend`: that choice is whether the cover is in the
   *  background at all, this one is how it gets there. */
  artCoverBg = $state(false);

  /** Whether the player drops its artwork carousel and lets the cover in the
   *  background be the artwork. Only has an effect with `artCoverBg` on:
   *  without a cover behind it, a player with no carousel has no artwork. */
  artHideCarousel = $state(false);

  /** How the seek bar is drawn. Presentation only: every variant is the same
   *  control, with the same drag and the same keyboard. */
  seekStyle = $state<SeekStyleId>('default');

  /** Whether the now-playing bar draws its cover as a turning disc. */
  footerArtDisc = $state(false);

  /** Whether the nav rail's and Settings' icons each take a colour of their
   *  own rather than following the text around them. The colour per icon is
   *  derived in `src/lib/icons/colors.ts`; this is only whether it is used. */
  iconColors = $state(false);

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

  /** What the window's close button does. `tray` keeps playing with every
   *  window hidden; `quit` ends the app. */
  closeAction = $state<CloseActionId>('tray');

  /** Which mini-player size the title bar's button and the tray both open.
   *  Persisted, so the popup shows the size last chosen as the one in
   *  effect. */
  miniMode = $state<MiniModeId>('square-md');

  /** Where the mini window was last left, as the Rust side recorded it.
   *
   *  Carried rather than used: nothing here reads it, and nothing here may set
   *  it — Rust writes it when the window is hidden. It is kept so that
   *  {@link windowSnapshot} sends back what it loaded instead of nulling a
   *  position the user just dragged to. */
  private miniPosition: { x: number | null; y: number | null } = { x: null, y: null };

  /** Whether the lyrics viewer starts open with the full-screen player. */
  lyricsShowByDefault = $state(false);

  /** Whether a synced viewer highlights the line at the playback position
   *  and keeps it in view. */
  lyricsHighlight = $state(true);

  /** Whether the lyrics scan reads the audio file's own tags. */
  lyricsScanEmbedded = $state(true);

  /** Whether the lyrics scan reads a `.lrc` sidecar beside the audio file. */
  lyricsScanSidecar = $state(true);

  /** Whether embedded lyrics win over a sidecar when both exist. */
  lyricsPreferEmbedded = $state(true);

  /** Whether a track with no local lyrics is looked up on LRCLIB. */
  lyricsAutoSearch = $state(true);

  /** Whether fetched lyrics are written into the audio file. */
  lyricsEmbedFetched = $state(true);

  /** Text size in the lyrics viewer. */
  lyricsFontSize = $state<LyricsFontSizeId>('medium');

  /** Whether an icon was actually put in the notification area at startup.
   *
   *  False outside Tauri and false when the tray failed to build, in which case
   *  the close button quits whatever `closeAction` says — the settings screen
   *  reads this and stops offering the choice. The same rule as the window
   *  effect: report what was granted, never what was asked for. */
  trayAvailable = $state(false);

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
      this.artCoverBg = stored.ui.art_cover_bg ?? false;
      this.artHideCarousel = stored.ui.art_hide_carousel ?? false;
      this.seekStyle = stored.ui.seek_style ?? 'default';
      this.footerArtDisc = stored.ui.footer_art_disc ?? false;
      this.iconColors = stored.ui.icon_colors ?? false;
      this.accent = stored.ui.accent ?? null;
      // Guarded: a backend older than this build has no `audio` or `library`
      // section, and a TypeError here would throw away the appearance settings
      // too.
      this.deviceId = stored.audio?.device_id ?? null;
      this.exclusive = stored.audio?.exclusive ?? false;
      this.bufferMs = stored.audio?.buffer_ms ?? 20;
      this.lastFolder = stored.library?.last_folder ?? null;
      this.folders = stored.library?.folders ?? [];
      // Guarded the same way, and for the same reason: a file written before
      // the `window` section existed must keep everything above.
      this.closeAction = stored.window?.close_action ?? 'tray';
      this.miniMode = stored.window?.mini_mode ?? 'square-md';
      this.miniPosition = {
        x: stored.window?.mini_x ?? null,
        y: stored.window?.mini_y ?? null
      };
      // Guarded the same way: a file written before the `lyrics` section
      // existed loads with the shipped behaviour (viewer shut, both sources
      // scanned, following on) rather than throwing the appearance away.
      this.lyricsShowByDefault = stored.lyrics?.show_by_default ?? false;
      this.lyricsHighlight = stored.lyrics?.highlight ?? true;
      this.lyricsScanEmbedded = stored.lyrics?.scan_embedded ?? true;
      this.lyricsScanSidecar = stored.lyrics?.scan_sidecar ?? true;
      this.lyricsPreferEmbedded = stored.lyrics?.prefer_embedded ?? true;
      this.lyricsAutoSearch = stored.lyrics?.auto_search ?? true;
      this.lyricsEmbedFetched = stored.lyrics?.embed_fetched ?? true;
      this.lyricsFontSize = stored.lyrics?.font_size ?? 'medium';
      // The window effect is applied at startup, from the file, before this
      // runs. Asking what it achieved is a separate read because the answer is
      // the compositor's, not the settings file's. The tray is the same kind of
      // question: whether the icon exists, not whether one was wanted.
      this.effect = await ipc.windowEffectStatus();
      this.trayAvailable = await ipc.trayAvailable();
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

  setArtCoverBg(artCoverBg: boolean) {
    this.artCoverBg = artCoverBg;
    this.persist();
  }

  setArtHideCarousel(artHideCarousel: boolean) {
    this.artHideCarousel = artHideCarousel;
    this.persist();
  }

  setSeekStyle(seekStyle: SeekStyleId) {
    this.seekStyle = seekStyle;
    this.persist();
  }

  setFooterArtDisc(footerArtDisc: boolean) {
    this.footerArtDisc = footerArtDisc;
    this.persist();
  }

  setIconColors(iconColors: boolean) {
    this.iconColors = iconColors;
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
      art_cover_bg: this.artCoverBg,
      art_hide_carousel: this.artHideCarousel,
      seek_style: this.seekStyle,
      footer_art_disc: this.footerArtDisc,
      icon_colors: this.iconColors,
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

  /** What the close button does. */
  setCloseAction(action: CloseActionId) {
    if (this.closeAction === action) return;
    this.closeAction = action;
    this.persistWindow();
  }

  /** Remember a mini-player size without opening it.
   *
   *  `window_enter_mini` stores the size itself, Rust-side, because the tray
   *  menu chooses one too and a tray click has no webview round trip to carry
   *  the value back through. This exists for the case where the mode is set
   *  without a window change — and it keeps the local copy in step so the
   *  popup's tick does not wait for the next `load`. */
  setMiniMode(mode: MiniModeId) {
    if (this.miniMode === mode) return;
    this.miniMode = mode;
    this.persistWindow();
  }

  /** Current window choices in the shape the Rust side stores them.
   *
   *  The position is echoed back rather than sent as null: it belongs to Rust,
   *  which records it when the mini window is hidden, and a screen that wrote
   *  null here would forget where the user had put the window. */
  private windowSnapshot(): WindowSettings {
    return {
      close_action: this.closeAction,
      mini_mode: this.miniMode,
      mini_x: this.miniPosition.x,
      mini_y: this.miniPosition.y
    };
  }

  private persistWindow() {
    ipc.setWindowSettings(this.windowSnapshot()).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_window_settings failed', e);
    });
  }

  // --- lyrics --------------------------------------------------------------
  //
  // Persisted through their own command for the same reason as the window
  // section: these are behaviour (what a scan may read), and a write has no
  // business re-applying a window effect.

  setLyricsShowByDefault(value: boolean) {
    if (this.lyricsShowByDefault === value) return;
    this.lyricsShowByDefault = value;
    this.persistLyrics();
  }

  setLyricsHighlight(value: boolean) {
    if (this.lyricsHighlight === value) return;
    this.lyricsHighlight = value;
    this.persistLyrics();
  }

  setLyricsScanEmbedded(value: boolean) {
    if (this.lyricsScanEmbedded === value) return;
    this.lyricsScanEmbedded = value;
    this.persistLyrics();
  }

  setLyricsScanSidecar(value: boolean) {
    if (this.lyricsScanSidecar === value) return;
    this.lyricsScanSidecar = value;
    this.persistLyrics();
  }

  setLyricsPreferEmbedded(value: boolean) {
    if (this.lyricsPreferEmbedded === value) return;
    this.lyricsPreferEmbedded = value;
    this.persistLyrics();
  }

  setLyricsAutoSearch(value: boolean) {
    if (this.lyricsAutoSearch === value) return;
    this.lyricsAutoSearch = value;
    this.persistLyrics();
  }

  setLyricsEmbedFetched(value: boolean) {
    if (this.lyricsEmbedFetched === value) return;
    this.lyricsEmbedFetched = value;
    this.persistLyrics();
  }

  setLyricsFontSize(value: LyricsFontSizeId) {
    if (this.lyricsFontSize === value) return;
    this.lyricsFontSize = value;
    this.persistLyrics();
  }

  /** Current lyrics choices in the shape the Rust side stores them. */
  private lyricsSnapshot(): LyricsSettings {
    return {
      show_by_default: this.lyricsShowByDefault,
      highlight: this.lyricsHighlight,
      scan_embedded: this.lyricsScanEmbedded,
      scan_sidecar: this.lyricsScanSidecar,
      prefer_embedded: this.lyricsPreferEmbedded,
      auto_search: this.lyricsAutoSearch,
      embed_fetched: this.lyricsEmbedFetched,
      font_size: this.lyricsFontSize
    };
  }

  private persistLyrics() {
    ipc.setLyricsSettings(this.lyricsSnapshot()).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_lyrics_settings failed', e);
    });
  }
}

export const settings = new SettingsState();
