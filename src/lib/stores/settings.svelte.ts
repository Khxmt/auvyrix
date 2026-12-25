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

import { language, setLanguage, type MessageKey } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError } from '../ipc';
import type {
  ArtBackdropId,
  AudioSettings,
  BackgroundGradientId,
  BackgroundSettings,
  HeroSettings,
  CloseActionId,
  DensityId,
  LayoutId,
  GeneralSettings,
  GradientId,
  LanguageId,
  LyricsFontSizeId,
  LyricsSettings,
  MiniModeId,
  MotionId,
  PlayerArtId,
  QueuePlacementId,
  SeekStyleId,
  SkinId,
  SkippedFolder,
  SaveFormatId,
  StreamingSettings,
  StreamPreferId,
  ThemeId,
  TransparencyId,
  UiSettings,
  VisualizerSettings,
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
  PlayerArtId,
  QueuePlacementId,
  SeekStyleId,
  SkinId,
  ThemeId,
  TransparencyId,
  WindowEffectStatus
};

/** What ships, and what a file older than the visualiser loads as. */
const VISUALIZER_DEFAULTS: VisualizerSettings = {
  player: false,
  mini: false,
  preset: null,
  cycle: 'random',
  cycle_seconds: 30,
  blend_seconds: 3,
  change_on_track: true,
  sensitivity_pct: 100,
  dim_pct: 35,
  quality: 'medium',
  fps: 60,
  hide_art: false
};

/** What ships, and what a file older than the background loads as. */
const BACKGROUND_DEFAULTS: BackgroundSettings = {
  mode: 'gradient',
  gradient: 'accent',
  color_a: null,
  color_b: null,
  strength_pct: 30,
  change: 'day',
  fade_pct: 75,
  blur_px: 4
};

/** What ships, and what a file older than the banners loads as. */
const HERO_DEFAULTS: HeroSettings = { show: true, online: true };

/** The gradients that come with their own colours. Mixed thinly into the page's
 *  surface, so one pair serves both themes. Original values — see
 *  CONTRIBUTING.md on provenance. */
const BACKGROUND_GRADIENTS: Record<
  Exclude<BackgroundGradientId, 'accent' | 'custom'>,
  { a: string; b: string }
> = {
  ocean: { a: '#0ea5e9', b: '#4338ca' },
  sunset: { a: '#f97316', b: '#be185d' },
  forest: { a: '#22c55e', b: '#0f766e' },
  violet: { a: '#a855f7', b: '#3b82f6' }
};

/** The two colours of the library background's gradient, as CSS. */
export function gradientColors(from: BackgroundSettings): { a: string; b: string } {
  const accent = { a: 'var(--accent)', b: 'var(--accent-alt)' };
  if (from.gradient === 'accent') return accent;
  if (from.gradient === 'custom') {
    return { a: from.color_a ?? accent.a, b: from.color_b ?? accent.b };
  }
  return BACKGROUND_GRADIENTS[from.gradient];
}

/** Accents the picker offers, beside the theme's own.
 *
 *  Chosen for contrast against both themes' surfaces rather than for a palette:
 *  each is readable as a 1px focus ring on `--bg-base` and as a fill behind
 *  `--on-accent`. Original values — see CONTRIBUTING.md on provenance. */
export const ACCENT_PRESETS: { hex: string; name: MessageKey }[] = [
  { hex: '#2dd4bf', name: 'color.teal' },
  { hex: '#60a5fa', name: 'color.azure' },
  { hex: '#a78bfa', name: 'color.iris' },
  { hex: '#f472b6', name: 'color.rose' },
  { hex: '#fb923c', name: 'color.amber' },
  { hex: '#4ade80', name: 'color.lime' }
];

/** The one shape an accent may take, matching `UiSettings::sanitized` in Rust.
 *  Validated on both sides: the webview to keep a half-typed value out of the
 *  DOM, the Rust side because a settings file can be hand-edited. */
export const ACCENT_PATTERN = /^#[0-9a-f]{6}$/i;

/** Which indicator lamp a colour belongs to. One key per stage that has a lamp
 *  beside its switch, and `sound` for the one under the player's Sound key,
 *  which reports that whole modal — see `dsp/Led.svelte`. */
export type LedId = 'eq' | 'tone' | 'limiter' | 'crossfade' | 'sound';

/** The colour each lamp is when nothing has been picked for it.
 *
 *  Chosen the way a rack of hardware is lettered rather than from the accent:
 *  a panel of lamps in one accent is a row of identical dots, and the point of a
 *  lamp beside a switch is that you know which switch it belongs to without
 *  reading the label. Green for the equaliser, blue for tone, amber for the
 *  limiter — amber because the limiter is the one that is working hardest when
 *  it is lit — and violet for crossfade. Cyan for the Sound key, which stands
 *  for several stages at once and so borrows the colour of none of them. */
export const LED_DEFAULTS: Record<LedId, string> = {
  eq: '#4ade80',
  tone: '#60a5fa',
  limiter: '#fb923c',
  crossfade: '#a78bfa',
  sound: '#2dd4bf'
};

/** Lamp colours the picker offers, beside each lamp's own.
 *
 *  A lamp is a small bright dot on a dark bezel, so these are chosen for how
 *  they read lit at 11 px rather than for how they read as a fill: each stays
 *  a recognisable hue once the bloom around it has washed its centre towards
 *  white. Original values — see CONTRIBUTING.md on provenance. */
export const LED_PRESETS: { hex: string; name: MessageKey }[] = [
  { hex: '#4ade80', name: 'color.green' },
  { hex: '#2dd4bf', name: 'color.cyan' },
  { hex: '#60a5fa', name: 'color.blue' },
  { hex: '#a78bfa', name: 'color.violet' },
  { hex: '#fb923c', name: 'color.amber' },
  { hex: '#f43f5e', name: 'color.red' }
];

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

const REDUCED_MOTION_QUERY = '(prefers-reduced-motion: reduce)';

/** Longest nickname, as `settings.rs` cuts it. */
export const MAX_NICKNAME = 32;

class SettingsState {
  /** Country whose clock is shown, or null to follow Windows. What is in force
   *  is `clock.region`. */
  region = $state<string | null>(null);

  /** Its time zone, or null to follow Windows. */
  timeZone = $state<string | null>(null);

  /** What the greeting calls the listener. Empty for no name. */
  nickname = $state('');

  /** Whether the setup page has been finished or skipped. Not to be read
   *  before {@link loaded}: until then nobody has said either way. */
  setupDone = $state(false);

  /** Whether the navigation hints have been finished or skipped. */
  hintsDone = $state(false);

  skin = $state<SkinId>('aurora');
  theme = $state<ThemeId>('dark');
  density = $state<DensityId>('comfortable');
  /** How the Settings page lays out its categories. */
  settingsView = $state<LayoutId>('grid');
  motion = $state<MotionId>('full');
  gradient = $state<GradientId>('soft');
  transparency = $state<TransparencyId>('off');
  artBackdrop = $state<ArtBackdropId>('blend');

  /** What the player's artwork is drawn as. Independent of `artBackdrop`,
   *  which is what is behind it. */
  playerArt = $state<PlayerArtId>('cover');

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

  /** Whether the full-screen player offers its queue pane: the collapsible
   *  listing of the queue, as text in columns. Off hides the pane's key in the
   *  player header too — this says whether the deck has a list in it at all.
   *  Whether an offered pane is open is the player's own state, not stored. */
  playerQueuePane = $state(false);

  /** Where that pane sits when it is open: `under` is the band across the deck,
   *  `side` stands it against the nav rail. Only means anything with
   *  {@link playerQueuePane} on. */
  queuePanePlacement = $state<QueuePlacementId>('under');

  /** Whether the nav rail's and Settings' icons each take a colour of their
   *  own rather than following the text around them. The colour per icon is
   *  derived in `src/lib/icons/colors.ts`; this is only whether it is used. */
  iconColors = $state(false);

  /** Whether the brand mark holds still instead of breathing through its
   *  colours. Named for the off state so that absent means the shipped
   *  behaviour, the way `artHideCarousel` is — the lit mark is what ships.
   *
   *  Read through {@link pulseBreathing}, never directly: this is the switch,
   *  not the answer. */
  pulseBreathOff = $state(false);

  /** Whether the full-screen player leaves out its left and right level meter.
   *  Named for the off state, as above: the meter is what ships. */
  sideMeterOff = $state(false);

  /** Accent override as `#rrggbb`, or null for the theme's own accent. */
  accent = $state<string | null>(null);

  /** Indicator-lamp overrides as `#rrggbb`, or null for the lamp's shipped
   *  colour. Read through {@link led}, which resolves the nulls. */
  ledEq = $state<string | null>(null);
  ledTone = $state<string | null>(null);
  ledLimiter = $state<string | null>(null);
  ledCrossfade = $state<string | null>(null);
  ledSound = $state<string | null>(null);

  /** The colour each lamp is actually lit in.
   *
   *  Resolved here rather than at each lamp so a component never has to know
   *  what null means, and so the two surfaces that draw the same lamp — the
   *  player and the Settings page — cannot disagree about it. */
  readonly led = $derived<Record<LedId, string>>({
    eq: this.ledEq ?? LED_DEFAULTS.eq,
    tone: this.ledTone ?? LED_DEFAULTS.tone,
    limiter: this.ledLimiter ?? LED_DEFAULTS.limiter,
    crossfade: this.ledCrossfade ?? LED_DEFAULTS.crossfade,
    sound: this.ledSound ?? LED_DEFAULTS.sound
  });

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

  /** Bit-perfect mode: exclusive output, no processing, and the volume set on
   *  the device. Also a request; `player.bitPerfect` is the result. */
  bitPerfect = $state(false);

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

  /** Streaming pages shown in the sidebar. Discover works and is on. The rest
   *  are placeholders and stay out of the rail until the user shows one —
   *  which shows the placeholder, nothing more. */
  streamingShowDiscover = $state(true);
  streamingShowRadio = $state(false);
  streamingShowPodcasts = $state(false);
  streamingShowServers = $state(false);
  /** Which file is played when a source has several of one track. */
  streamingPrefer = $state<StreamPreferId>('original');
  /** Most the stream cache may hold on disk, in megabytes. */
  streamingCacheMb = $state(2048);
  /** Where saved tracks go. Empty for the default, which Rust knows. */
  streamingDownloadFolder = $state('');
  /** What Save converts a lossless track to, or `original` for not at all. */
  streamingSaveFormat = $state<SaveFormatId>('original');

  /** The MilkDrop visualiser, in the shape Rust stores it. Whether it is
   *  really on screen is `stores/visualizer.svelte.ts`: a machine without
   *  WebGL 2 can have it switched on here and still not show it. */
  readonly visualizer = $state<VisualizerSettings>({ ...VISUALIZER_DEFAULTS });

  /** The background of the library pages, in the shape Rust stores it. */
  readonly background = $state<BackgroundSettings>({ ...BACKGROUND_DEFAULTS });

  /** Settles once Rust has the last change to {@link background}. Rust answers
   *  for the wallpaper by its own copy, so asking sooner would be refused. */
  backgroundWritten: Promise<void> = Promise.resolve();

  /** The banner over the Artists and Genres lists, as Rust stores it. */
  readonly heroes = $state<HeroSettings>({ ...HERO_DEFAULTS });

  /** The same for {@link heroes}. */
  heroesWritten: Promise<void> = Promise.resolve();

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

  /** Tracks the OS reduced-motion preference, for the one piece of motion the
   *  duration tokens cannot reach. `reduced-motion.css` collapses `--t-*`,
   *  which covers every transition in the app; a keyframe animation that runs
   *  forever has no duration token to collapse, so the mark asks here. */
  private systemReducedMotion = $state(false);

  readonly resolvedTheme = $derived<ResolvedTheme>(
    this.theme === 'system' ? (this.systemPrefersLight ? 'light' : 'dark') : this.theme
  );

  /** Whether motion is unwelcome: the OS preference or Settings' own Motion
   *  axis. For motion the duration tokens cannot reach. */
  readonly reducedMotion = $derived(this.motion === 'reduced' || this.systemReducedMotion);

  /** Whether the brand mark is actually lit and cycling.
   *
   *  Resolved here so no surface that draws it has to know what the switch
   *  means, and so the four that do — the title bar, the player's deck, the
   *  mini player and Settings — can never disagree.
   *  Reduced motion wins over the switch in both directions it can: the OS
   *  preference and Settings' own Motion axis both stop it, and there is no
   *  forcing it back on — the same rule as `reduced-motion.css`. */
  readonly pulseBreathing = $derived(!this.pulseBreathOff && !this.reducedMotion);

  constructor() {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia(LIGHT_QUERY);
    this.systemPrefersLight = mq.matches;
    // Never removed: this instance lives for the lifetime of the document.
    mq.addEventListener('change', (e) => (this.systemPrefersLight = e.matches));

    const motionMq = window.matchMedia(REDUCED_MOTION_QUERY);
    this.systemReducedMotion = motionMq.matches;
    motionMq.addEventListener('change', (e) => (this.systemReducedMotion = e.matches));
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
    // For hyphenation, for the screen reader's voice, and for the webview not
    // to offer to translate it.
    el.lang = language();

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
      // Guarded like the sections below. A file from before this section leaves
      // `setup_done` false, which is what shows the setup page once.
      setLanguage(stored.general?.language ?? 'en-US');
      this.region = stored.general?.region ?? null;
      this.timeZone = stored.general?.time_zone ?? null;
      this.nickname = stored.general?.nickname ?? '';
      this.setupDone = stored.general?.setup_done ?? false;
      this.hintsDone = stored.general?.hints_done ?? false;
      this.skin = stored.ui.skin;
      this.theme = stored.ui.theme;
      this.density = stored.ui.density;
      this.motion = stored.ui.motion;
      // Guarded like the audio section below: a backend older than this build
      // has no gradient, transparency, art-backdrop or accent field, and a
      // TypeError here would throw away the skin and theme too.
      this.gradient = stored.ui.gradient ?? 'soft';
      this.settingsView = stored.ui.settings_view ?? 'grid';
      this.transparency = stored.ui.transparency ?? 'off';
      this.artBackdrop = stored.ui.art_backdrop ?? 'blend';
      this.playerArt = stored.ui.player_art ?? 'cover';
      this.artCoverBg = stored.ui.art_cover_bg ?? false;
      this.artHideCarousel = stored.ui.art_hide_carousel ?? false;
      this.seekStyle = stored.ui.seek_style ?? 'default';
      this.footerArtDisc = stored.ui.footer_art_disc ?? false;
      this.playerQueuePane = stored.ui.player_queue_pane ?? false;
      this.queuePanePlacement = stored.ui.queue_pane_placement ?? 'under';
      this.iconColors = stored.ui.icon_colors ?? false;
      this.pulseBreathOff = stored.ui.pulse_breath_off ?? false;
      this.sideMeterOff = stored.ui.side_meter_off ?? false;
      this.accent = stored.ui.accent ?? null;
      // Guarded the same way: a build older than the indicator lamps wrote no
      // colour for them, and null is exactly right — it means the shipped one.
      this.ledEq = stored.ui.led_eq ?? null;
      this.ledTone = stored.ui.led_tone ?? null;
      this.ledLimiter = stored.ui.led_limiter ?? null;
      this.ledCrossfade = stored.ui.led_crossfade ?? null;
      this.ledSound = stored.ui.led_sound ?? null;
      // Guarded: a backend older than this build has no `audio` or `library`
      // section, and a TypeError here would throw away the appearance settings
      // too.
      this.deviceId = stored.audio?.device_id ?? null;
      this.exclusive = stored.audio?.exclusive ?? false;
      this.bufferMs = stored.audio?.buffer_ms ?? 20;
      this.bitPerfect = stored.audio?.bit_perfect ?? false;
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
      // Guarded the same way: a file written before the `streaming` section
      // existed loads with the shipped defaults: Discover shown, the
      // placeholders hidden.
      this.streamingShowDiscover = stored.streaming?.show_discover ?? true;
      this.streamingPrefer = stored.streaming?.prefer ?? 'original';
      this.streamingCacheMb = stored.streaming?.cache_limit_mb ?? 2048;
      this.streamingDownloadFolder = stored.streaming?.download_folder ?? '';
      this.streamingSaveFormat = stored.streaming?.save_format ?? 'original';
      this.streamingShowRadio = stored.streaming?.show_radio ?? false;
      this.streamingShowPodcasts = stored.streaming?.show_podcasts ?? false;
      this.streamingShowServers = stored.streaming?.show_servers ?? false;
      // The defaults first, for the same reason. Assigned into rather than
      // replaced, so that only what changed is seen to change.
      Object.assign(this.visualizer, VISUALIZER_DEFAULTS, stored.visualizer);
      Object.assign(this.background, BACKGROUND_DEFAULTS, stored.background);
      Object.assign(this.heroes, HERO_DEFAULTS, stored.heroes);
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

  // --- general -------------------------------------------------------------

  /** The language itself is the i18n module's; this is where it is stored. */
  setLanguage(id: LanguageId) {
    if (language() === id) return;
    setLanguage(id);
    this.persistGeneral();
  }

  /** The two go together: a zone belongs to a country. */
  setRegion(region: string | null, timeZone: string | null) {
    this.region = region;
    this.timeZone = timeZone;
    this.persistGeneral();
  }

  setNickname(nickname: string) {
    const name = nickname.trim();
    if (this.nickname === name) return;
    this.nickname = name;
    this.persistGeneral();
  }

  finishSetup() {
    this.setupDone = true;
    this.persistGeneral();
  }

  setHintsDone(done: boolean) {
    this.hintsDone = done;
    this.persistGeneral();
  }

  private persistGeneral() {
    const general: GeneralSettings = {
      language: language(),
      region: this.region,
      time_zone: this.timeZone,
      nickname: this.nickname,
      setup_done: this.setupDone,
      hints_done: this.hintsDone
    };
    ipc.setGeneralSettings(general).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_general_settings failed', e);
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

  setSettingsView(view: LayoutId) {
    this.settingsView = view;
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

  setPlayerArt(playerArt: PlayerArtId) {
    this.playerArt = playerArt;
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

  setPlayerQueuePane(playerQueuePane: boolean) {
    this.playerQueuePane = playerQueuePane;
    this.persist();
  }

  setQueuePanePlacement(queuePanePlacement: QueuePlacementId) {
    this.queuePanePlacement = queuePanePlacement;
    this.persist();
  }

  setIconColors(iconColors: boolean) {
    this.iconColors = iconColors;
    this.persist();
  }

  /** Takes the state the switch is in — breathing on — and stores its
   *  negation, so the stored field keeps meaning "not the shipped behaviour". */
  setPulseBreathing(breathing: boolean) {
    this.pulseBreathOff = !breathing;
    this.persist();
  }

  /** Takes the state the switch is in, and stores its negation, as above. */
  setSideMeter(shown: boolean) {
    this.sideMeterOff = !shown;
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

  /** Recolour one indicator lamp. Null restores its shipped colour, and a
   *  malformed value is ignored for the same reason as the accent: the Rust
   *  side would drop it anyway, and storing it first would put it in a
   *  `color-mix()` for one frame. */
  setLed(id: LedId, color: string | null) {
    if (color !== null && !ACCENT_PATTERN.test(color)) return;
    const value = color === null ? null : color.toLowerCase();
    if (id === 'eq') this.ledEq = value;
    else if (id === 'tone') this.ledTone = value;
    else if (id === 'limiter') this.ledLimiter = value;
    else if (id === 'crossfade') this.ledCrossfade = value;
    else this.ledSound = value;
    this.persist();
  }

  /** Every lamp back to its shipped colour. */
  resetLeds() {
    this.ledEq = null;
    this.ledTone = null;
    this.ledLimiter = null;
    this.ledCrossfade = null;
    this.ledSound = null;
    this.persist();
  }

  /** The override stored for one lamp, or null. The pickers bind to this; the
   *  lamps themselves read {@link led}. */
  ledOverride(id: LedId): string | null {
    if (id === 'eq') return this.ledEq;
    if (id === 'tone') return this.ledTone;
    if (id === 'limiter') return this.ledLimiter;
    if (id === 'crossfade') return this.ledCrossfade;
    return this.ledSound;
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

  setBitPerfect(bitPerfect: boolean) {
    this.bitPerfect = bitPerfect;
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

  /** Add several music folders in one gesture. The backend persists them
   *  together and starts one scan; folders already covered come back in
   *  `skipped` for the caller to show, rather than failing the batch. */
  async addFolders(paths: string[]): Promise<{ added: string[]; skipped: SkippedFolder[] }> {
    const outcome = await ipc.addMusicFolders(paths);
    this.folders = outcome.folders;
    return { added: outcome.added, skipped: outcome.skipped };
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
      settings_view: this.settingsView,
      motion: this.motion,
      gradient: this.gradient,
      transparency: this.transparency,
      art_backdrop: this.artBackdrop,
      player_art: this.playerArt,
      art_cover_bg: this.artCoverBg,
      art_hide_carousel: this.artHideCarousel,
      seek_style: this.seekStyle,
      footer_art_disc: this.footerArtDisc,
      player_queue_pane: this.playerQueuePane,
      queue_pane_placement: this.queuePanePlacement,
      icon_colors: this.iconColors,
      pulse_breath_off: this.pulseBreathOff,
      side_meter_off: this.sideMeterOff,
      accent: this.accent,
      led_eq: this.ledEq,
      led_tone: this.ledTone,
      led_limiter: this.ledLimiter,
      led_crossfade: this.ledCrossfade,
      led_sound: this.ledSound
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
      buffer_ms: this.bufferMs,
      bit_perfect: this.bitPerfect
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

  // --- streaming -----------------------------------------------------------
  //
  // Which streaming pages the sidebar shows, and how a stream is played. Its
  // own setter for the same reason the lyrics section has one: this is not
  // appearance, and writing it must not re-apply a window effect.

  setStreamingShowDiscover(value: boolean) {
    if (this.streamingShowDiscover === value) return;
    this.streamingShowDiscover = value;
    this.persistStreaming();
  }

  setStreamingPrefer(value: StreamPreferId) {
    if (this.streamingPrefer === value) return;
    this.streamingPrefer = value;
    this.persistStreaming();
  }

  /** Resolves when Rust has it, and has deleted what no longer fits. */
  async setStreamingCacheMb(value: number) {
    if (this.streamingCacheMb === value) return;
    this.streamingCacheMb = value;
    await this.persistStreaming();
  }

  /** Resolves when Rust has it, so that the folder it stands for can be read. */
  async setStreamingDownloadFolder(value: string) {
    if (this.streamingDownloadFolder === value) return;
    this.streamingDownloadFolder = value;
    await this.persistStreaming();
  }

  setStreamingSaveFormat(value: SaveFormatId) {
    if (this.streamingSaveFormat === value) return;
    this.streamingSaveFormat = value;
    this.persistStreaming();
  }

  setStreamingShowRadio(value: boolean) {
    if (this.streamingShowRadio === value) return;
    this.streamingShowRadio = value;
    this.persistStreaming();
  }

  setStreamingShowPodcasts(value: boolean) {
    if (this.streamingShowPodcasts === value) return;
    this.streamingShowPodcasts = value;
    this.persistStreaming();
  }

  setStreamingShowServers(value: boolean) {
    if (this.streamingShowServers === value) return;
    this.streamingShowServers = value;
    this.persistStreaming();
  }

  /** Current streaming settings in the shape the Rust side stores them. */
  private streamingSnapshot(): StreamingSettings {
    return {
      show_discover: this.streamingShowDiscover,
      show_radio: this.streamingShowRadio,
      show_podcasts: this.streamingShowPodcasts,
      show_servers: this.streamingShowServers,
      prefer: this.streamingPrefer,
      cache_limit_mb: this.streamingCacheMb,
      download_folder: this.streamingDownloadFolder,
      save_format: this.streamingSaveFormat
    };
  }

  private persistStreaming(): Promise<void> {
    return ipc.setStreamingSettings(this.streamingSnapshot()).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_streaming_settings failed', e);
    });
  }

  // --- visualizer ----------------------------------------------------------

  /** Change some of the visualiser settings.
   *
   *  Two steps because of the sliders: a drag previews on every move, which
   *  must not be a file write each, and `saveVisualizer` keeps the last one. */
  previewVisualizer(change: Partial<VisualizerSettings>) {
    Object.assign(this.visualizer, change);
  }

  saveVisualizer(change: Partial<VisualizerSettings> = {}) {
    this.previewVisualizer(change);
    ipc.setVisualizerSettings({ ...this.visualizer }).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_visualizer_settings failed', e);
    });
  }

  // --- library background ----------------------------------------------------

  /** Change some of the background settings, in two steps for the reason the
   *  visualiser has two. */
  previewBackground(change: Partial<BackgroundSettings>) {
    Object.assign(this.background, change);
  }

  saveBackground(change: Partial<BackgroundSettings> = {}) {
    // The write is started before the change is seen, so that whoever reacts to
    // it already has this write to wait for.
    this.backgroundWritten = ipc
      .setBackgroundSettings({ ...this.background, ...change })
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('set_background_settings failed', e);
      });
    this.previewBackground(change);
  }

  // --- library banners -------------------------------------------------------

  saveHeroes(change: Partial<HeroSettings>) {
    // Written before it is seen, for the reason `saveBackground` does.
    this.heroesWritten = ipc.setHeroSettings({ ...this.heroes, ...change }).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error('set_hero_settings failed', e);
    });
    Object.assign(this.heroes, change);
  }
}

export const settings = new SettingsState();
