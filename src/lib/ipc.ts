/**
 * Typed wrapper around the Rust command surface.
 *
 * Every backend call goes through here rather than calling `invoke` inline, so
 * the command names and payload shapes exist in exactly one place and the rest
 * of the UI stays free of stringly-typed calls.
 *
 * Outside Tauri (plain `vite dev` in a browser) each call rejects with a clear
 * error instead of throwing something opaque from the missing bridge.
 */
import { inTauri } from './tauri';

export interface AppInfo {
  name: string;
  version: string;
  bit_perfect_capable: boolean;
}

/** Interface skin: form and motion, never colour. Mirrors `SkinId` in Rust. */
export type SkinId = 'aurora' | 'deck' | 'mono';
/** Colour theme. `system` is a preference, resolved before it reaches the DOM. */
export type ThemeId = 'dark' | 'light' | 'system';
/** Scale of rows, controls and gaps. */
export type DensityId = 'comfortable' | 'compact';
/** Motion preference. `reduced` forces the token collapse on; it can never turn
 *  the OS setting off. */
export type MotionId = 'full' | 'reduced';
/** How much the interface leans on gradients. Geometry, not colour: every level
 *  composes from the accent, so this and a custom accent are independent. */
export type GradientId = 'off' | 'soft' | 'vivid';
/** Window transparency. A request — see `WindowEffectStatus` for what Windows
 *  actually granted. */
export type TransparencyId = 'off' | 'subtle' | 'strong';
/** How album art backs the full-screen player. `default` is the plain cover on
 *  the app surface; `blend` bleeds it into the background. */
export type ArtBackdropId = 'blend' | 'default';
export type SeekStyleId = 'default' | 'line' | 'pulse';
/** Which mini-player size the mini window opens at. The pixel sizes live in
 *  Rust (`os::window::mini_size`) and in the mode's CSS; these names are the
 *  stored value, which must not change when a size is tuned. */
export type MiniModeId = 'square-sm' | 'square-md' | 'footer' | 'footer-sm';
/** What the window's close button does. `tray` hides every window and keeps
 *  playing; `quit` ends the app. */
export type CloseActionId = 'tray' | 'quit';
/** How large the player's lyrics viewer sets its text. */
export type LyricsFontSizeId = 'small' | 'medium' | 'large';

/** The appearance axes, as the Rust side stores them.
 *
 *  `accent` is `#rrggbb` or null for the theme's own accent. The Rust side
 *  validates it: anything else comes back as null rather than reaching the DOM
 *  as an inline custom property. */
export interface UiSettings {
  skin: SkinId;
  theme: ThemeId;
  density: DensityId;
  motion: MotionId;
  gradient: GradientId;
  transparency: TransparencyId;
  art_backdrop: ArtBackdropId;
  art_cover_bg: boolean;
  art_hide_carousel: boolean;
  seek_style: SeekStyleId;
  footer_art_disc: boolean;
  icon_colors: boolean;
  /** Whether the brand mark holds still rather than breathing through its
   *  colours. Named for the off state so an absent field means the shipped
   *  behaviour — the mark ships lit. */
  pulse_breath_off: boolean;
  accent: string | null;
  /** Indicator-lamp colours as `#rrggbb`, or null for the shipped colour.
   *
   *  Appearance rather than processing, which is why they are here and not in
   *  `DspSettings`: a lamp reports what the chain has switched on, and its hue
   *  changes nothing about the audio. Keeping them out of `dsp` also keeps a
   *  colour pick off the write path that rebuilds filter coefficients. */
  led_eq: string | null;
  led_tone: string | null;
  led_limiter: string | null;
  led_crossfade: string | null;
}

/** What `set_ui_settings` managed to apply outside the document.
 *
 *  Mica needs Windows 11 and Acrylic needs 1809, so the request can be refused.
 *  `applied` is null both when transparency is off and when every candidate was
 *  refused; `requested` tells the two apart. The settings screen reports this,
 *  never the request — the UI does not claim a capability it only asked for. */
export interface WindowEffectStatus {
  requested: TransparencyId;
  applied: 'mica' | 'acrylic' | 'blur' | null;
}

/** Audio output settings, as the Rust side stores them.
 *
 *  `device_id` is a WASAPI endpoint ID, or null for the system default. It is
 *  not validated here: a device can be unplugged between runs, and a stale id
 *  falls back to the default when the stream is opened.
 *
 *  `buffer_ms` is the exclusive-mode device period. Shared mode ignores it —
 *  there the mixer owns the period. */
export interface AudioSettings {
  device_id: string | null;
  exclusive: boolean;
  buffer_ms: number;
}

/** Library settings: the folder the Folders view reopens, and the roots the
 *  scanner indexes. `folders` is also the webview's filesystem allowlist —
 *  artwork and audio can be read from these paths and nowhere else. */
export interface LibrarySettings {
  last_folder: string | null;
  folders: string[];
}

/** What the indexed library holds. `duration` is total seconds. */
export interface LibraryStats {
  tracks: number;
  albums: number;
  artists: number;
  duration: number;
}

/** One line of the scan log. `level` is `'info'`, `'warn'` or `'error'`;
 *  `seq` increases monotonically within a scan, so a view can tell a line it
 *  has already rendered from a new one. */
export interface ScanLogEntry {
  seq: number;
  level: string;
  message: string;
}

/** Live scan counters. `files_total` is what the walk found; `files_seen` is
 *  how far the tag reads have got, so the two together give "n of m". A scan
 *  that re-reads nothing still reports every file as seen.
 *
 *  `phase` is `'walking'`, `'checking'`, `'reading'`, `'removing'`, `'done'`,
 *  `'cancelled'` or `'failed'` (`'idle'` before the first scan). While it is
 *  `'walking'`, `files_total` is still growing and a progress bar must be
 *  indeterminate — dividing by a moving total would show a percentage that
 *  falls as more files are found. `logs` is the tail of the scan log (the
 *  backend caps it), kept after the scan ends until the next one starts. */
export interface ScanProgress {
  running: boolean;
  phase: string;
  files_seen: number;
  files_total: number;
  tracks_written: number;
  tracks_removed: number;
  dirs_seen: number;
  unchanged: number;
  videos_skipped: number;
  files_skipped: number;
  dirs_skipped: number;
  errors: number;
  roots_total: number;
  roots_done: number;
  /** Folder or file currently being scanned; empty between steps. */
  current_path: string;
  logs: ScanLogEntry[];
}

/** One folder a batch add skipped, and why. */
export interface SkippedFolder {
  path: string;
  reason: string;
}

/** What `library_add_folders` did: the full configured list, what that call
 *  added, and what it skipped. */
export interface AddFoldersOutcome {
  folders: string[];
  added: string[];
  skipped: SkippedFolder[];
}

/** A track as the library stores it. `title` falls back to the file name;
 *  `artist` and `album` stay empty rather than being guessed from the path.
 *  `bit_depth` is 0 for a lossy codec, and `artwork_id` is null when the
 *  track has no art — otherwise it is a thumbnail cache key. */
export interface LibraryTrack {
  id: number;
  path: string;
  title: string;
  artist: string;
  album_artist: string;
  album: string;
  genre: string;
  year: number | null;
  track_no: number | null;
  track_total: number | null;
  disc_no: number | null;
  disc_total: number | null;
  duration: number;
  sample_rate: number;
  bit_depth: number;
  channels: number;
  codec: string;
  artwork_id: string | null;
  /** Declared ReplayGain gains in decibels, or null when the file was never
   *  measured. A fact about the file — not a claim about what is applied;
   *  that is `replay_gain_db` on the engine snapshot. */
  replay_track_gain: number | null;
  replay_track_peak: number | null;
  replay_album_gain: number | null;
  replay_album_peak: number | null;
}

/** One row of the album browse. `artist` is the album artist where tagged,
 *  so a compilation lists once rather than once per featured performer. */
export interface Album {
  album: string;
  artist: string;
  year: number | null;
  track_count: number;
  duration: number;
  artwork_id: string | null;
}

/** One row of the artist or genre browse. */
export interface NamedGroup {
  name: string;
  track_count: number;
  album_count: number;
}

/** What the Songs list is asking for: an order, and how it is narrowed.
 *
 *  `sort` is one of the names `db::TrackSort::parse` accepts and `quality` one
 *  of `db::TrackQuality::parse`'s; an unknown name is an error rather than a
 *  silent default, so a screen can never claim to be filtered while showing
 *  everything. `genre` is matched against the whole tag in the same collation
 *  the genre browse groups in — null or empty means every genre. */
export interface TrackPageQuery {
  sort: string;
  desc?: boolean;
  genre?: string | null;
  quality?: string;
  limit?: number;
  offset?: number;
}

/** Root of the settings file. `version` is the schema version, for migration. */
/** Window and mini-player settings, as the Rust side stores them.
 *
 *  `mini_x` / `mini_y` are the mini window's top-left in physical screen
 *  coordinates, written by Rust when that window is hidden. The webview does
 *  not own them: it sends back whatever it last loaded, so a write from the
 *  settings screen cannot undo a position the user just dragged to. They are
 *  null until the window has been placed once, and are dropped on load when the
 *  monitor they name is no longer attached. */
export interface WindowSettings {
  close_action: CloseActionId;
  mini_mode: MiniModeId;
  mini_x: number | null;
  mini_y: number | null;
}

/** Lyrics settings, as the Rust side stores them.
 *
 *  `scan_embedded` reads the file's own tags (USLT in MP3, `©lyr` in MP4,
 *  `LYRICS` in FLAC/Ogg); `scan_sidecar` reads a `<stem>.lrc` beside the
 *  audio file. `prefer_embedded` decides which wins when both exist.
 *  `highlight` follows the playback position in a synced viewer. */
export interface LyricsSettings {
  show_by_default: boolean;
  highlight: boolean;
  scan_embedded: boolean;
  scan_sidecar: boolean;
  prefer_embedded: boolean;
  /** Search LRCLIB online when a track has no local lyrics. Sends the
   *  track's title, artist, album and duration to lrclib.net. */
  auto_search: boolean;
  /** Write fetched lyrics into the file's tags (deferred while that file
   *  is playing; written when it unloads). */
  embed_fetched: boolean;
  font_size: LyricsFontSizeId;
}

/** One word of an enhanced-LRC line, with the second it is sung. */
export interface LyricsWord {
  time: number;
  text: string;
}

/** One lyric line. `time` is seconds into the track for a synced line, or
 *  null for plain text. `words` is empty unless the source carried
 *  per-word timestamps. */
export interface LyricsLine {
  time: number | null;
  text: string;
  words: LyricsWord[];
}

/** What a lyrics scan found for one track. `source` is `'embedded'` or
 *  `'sidecar'`, or null when neither source had lyrics — an outcome rather
 *  than an error, so the viewer can say nothing was found. */
export interface LyricsResult {
  source: string | null;
  synced: boolean;
  lines: LyricsLine[];
}

/** What an online (LRCLIB) lookup came back with. `status` is `found`,
 *  `not_found`, `rate_limited`, `error`, or `disabled` (auto-search off).
 *  On `found`, `result` is ready to show and sync immediately. `saved` is
 *  where the lyrics were put — `embedded`, `sidecar`, or `pending`
 *  (queued until the playing file unloads) — or null when writing fetched
 *  lyrics is off. */
export interface LyricsFetchOutcome {
  status: string;
  result: LyricsResult | null;
  saved: string | null;
  retry_after_secs: number | null;
}

/** Streaming sidebar visibility, as the Rust side stores them. Streaming is
 *  phase 7 and not built yet, so the Radio, Podcasts and Servers pages are
 *  placeholders and all three default to hidden. Showing one puts its
 *  placeholder in the sidebar; it does not make anything stream. */
export interface StreamingSettings {
  show_radio: boolean;
  show_podcasts: boolean;
  show_servers: boolean;
}

export interface Settings {
  version: number;
  ui: UiSettings;
  audio: AudioSettings;
  library: LibrarySettings;
  window: WindowSettings;
  lyrics: LyricsSettings;
  streaming: StreamingSettings;
  dsp: DspSettings;
}

/** Every DSP setting, as the Rust side stores them. Mirrors
 *  `audio::dsp::DspConfig`, which is where the ranges and the meaning of each
 *  field live.
 *
 *  Gains are decibels, ±12. `balance` is -1 (hard left) to 1, `stereo_expand`
 *  0 to 1, `tempo` a playback rate from 0.5x to 2x with the pitch held, and
 *  `crossfade_ms` a length with 0 for off.
 *
 *  `bands_db` is ten entries, low to high — the ISO octave centres from 31 Hz
 *  to 16 kHz. A plain array rather than a tuple because that is what serde
 *  makes of a `[f32; 10]`; the Rust side is the one that enforces the length.
 *
 *  `enabled` is the master switch and gates everything below it. None of this
 *  is a claim about what is *audible*: the engine decides that, and reports
 *  the consequence through `bit_perfect` in the player snapshot. */
/** Which declared ReplayGain gain the engine applies. `off` is the shipped
 *  default: ReplayGain moves level by whole decibels, which is a choice. */
export type ReplayGainMode = 'off' | 'track' | 'album';
/** Whether the EQ sections sit on the ISO centres at fixed Q (`graphic`, the
 *  shipped default) or on each band's stored frequency and Q (`parametric`). */
export type EqMode = 'graphic' | 'parametric';

export interface DspSettings {
  enabled: boolean;
  eq_enabled: boolean;
  preamp_db: number;
  bands_db: number[];
  eq_mode: EqMode;
  /** Per-band parametric centres in hertz, ten entries low to high. Stored
   *  and round-tripped in graphic mode too; only heard in parametric. */
  bands_freq_hz: number[];
  /** Per-band parametric Q factors, ten entries. Same storage rule. */
  bands_q: number[];
  tone_enabled: boolean;
  bass_db: number;
  treble_db: number;
  limiter: boolean;
  balance: number;
  stereo_expand: number;
  tempo: number;
  crossfade_ms: number;
  /** Which declared gain to apply; see {@link ReplayGainMode}. */
  replay_gain_mode: ReplayGainMode;
  /** Listener's offset on top of the declared gain, in decibels (±12). Only
   *  applied together with a declared gain — an untagged file gets no gain
   *  at all, this included. */
  replay_gain_preamp_db: number;
  /** Cap the applied gain so the declared peak stays under full scale. */
  replay_gain_prevent_clipping: boolean;
}

/** Playback state as reported by the engine. Never inferred in the UI. */
export type PlayState = 'stopped' | 'playing' | 'paused' | 'buffering';

/** The loaded track, as the engine reports it. The engine reads the container,
 *  not the library, so `artist` and `album` are whatever the file declares and
 *  are empty rather than guessed from its path. Library metadata for the same
 *  file — artwork above all — comes from `library_track`. */
export interface TrackSnapshot {
  path: string;
  title: string;
  artist: string;
  album: string;
  /** Seconds; 0 when the container declares no duration. */
  duration: number;
  sample_rate: number;
  /** Significant bits, or 0 for a lossy codec. */
  bit_depth: number;
  codec: string;
  /** The file's declared ReplayGain gains in decibels, as written, or null
   *  when undeclared. Reported whether or not ReplayGain mode is on; what is
   *  applied is `replay_gain_db` on the snapshot. */
  replay_gain_track_db: number | null;
  replay_gain_album_db: number | null;
}

/** One coalesced view of engine state, delivered on `player:state` at ~60Hz. */
export interface EngineSnapshot {
  state: PlayState;
  /** Seconds, corrected for audio still buffered in the ring. */
  position: number;
  duration: number;
  volume: number;
  /** Set by the engine alone. Always false in shared mode. */
  bit_perfect: boolean;
  /** Rate the device was opened at; 0 when nothing is open. */
  device_rate: number;
  /** Significant bits the device was opened at; 0 when nothing is open.
   *  An engine-reported fact for display — never a basis for inferring
   *  `bit_perfect` on the frontend. */
  device_bits: number;
  /** Whether the stream is engaged in WASAPI exclusive mode, as the engine
   *  reports it. Exclusive is not bit-perfect; this only says the mixer
   *  was bypassed. */
  exclusive: boolean;
  /** ReplayGain actually applied to the track being decoded, in decibels,
   *  after mode, preamp and the clipping cap — or null when nothing is
   *  applied. Set by the engine alone; never computed here from the tags. */
  replay_gain_db: number | null;
  track: TrackSnapshot | null;
}

export interface FolderEntry {
  path: string;
  /** File name without its extension — the stand-in for a title until the
   *  library has a row for this file. */
  name: string;
  extension: string;
  size_bytes: number;
}

/** A subdirectory, for descending into. */
export interface FolderDir {
  path: string;
  name: string;
}

export interface FolderListing {
  path: string;
  /** The directory above this one, or null at a drive root. */
  parent: string | null;
  dirs: FolderDir[];
  entries: FolderEntry[];
  /** True when the directory held more playable files or subdirectories than
   *  the listing cap. */
  truncated: boolean;
}

/** A starting point the Folders view offers instead of a typed path.
 *
 *  `kind` is `library` for a folder that is already indexed, `known` for a
 *  per-user location such as Music or Downloads, and `drive` for a drive root.
 *  The view marks the first kind differently — those are the folders whose tags
 *  and artwork have been read. */
export interface FolderPlace {
  path: string;
  name: string;
  kind: 'library' | 'known' | 'drive';
}

export interface DeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
  sample_rates: number[];
}

/** Commands the Rust side exposes, with their argument and return types. */
interface Commands {
  app_info: { args: void; returns: AppInfo };
  get_settings: { args: void; returns: Settings };
  set_ui_settings: { args: { ui: UiSettings }; returns: WindowEffectStatus };
  window_effect_status: { args: void; returns: WindowEffectStatus };
  set_audio_settings: { args: { audio: AudioSettings }; returns: void };
  set_last_folder: { args: { path: string }; returns: void };
  set_window_settings: { args: { window: WindowSettings }; returns: void };
  set_lyrics_settings: { args: { lyrics: LyricsSettings }; returns: void };
  /** Replace the streaming sidebar-visibility settings. */
  set_streaming_settings: { args: { streaming: StreamingSettings }; returns: void };
  /** Replace the DSP settings: persisted, and applied inside the running
   *  stream. Sent while a slider is being dragged, so the handler is thin and
   *  a write that changes nothing is dropped on the Rust side. */
  set_dsp_settings: { args: { dsp: DspSettings }; returns: void };
  /** Scan one audio file (embedded tag and/or `.lrc` sidecar) for lyrics. */
  lyrics_scan: { args: { path: string }; returns: LyricsResult };
  /** Look a track up on LRCLIB and save the lyrics into its file. */
  lyrics_fetch_and_embed: { args: { path: string }; returns: LyricsFetchOutcome };
  /** Shrink to the mini player. Rust owns the transition: it builds or reuses
   *  the mini window, sizes and places it, and hides the main window. */
  window_enter_mini: { args: { mode: MiniModeId }; returns: void };
  window_exit_mini: { args: void; returns: void };
  /** Quit for real, whatever the close button is set to do. */
  window_quit: { args: void; returns: void };
  /** Whether an icon could actually be put in the notification area at
   *  startup — capability and outcome, not a request. */
  tray_available: { args: void; returns: boolean };
  /** Ask the main window to change track. See {@link PlayerControl}. */
  player_relay: { args: { action: PlayerControl }; returns: void };
  player_load: { args: { path: string; play?: boolean }; returns: void };
  player_play: { args: void; returns: void };
  player_pause: { args: void; returns: void };
  player_toggle: { args: void; returns: void };
  player_stop: { args: void; returns: void };
  player_seek: { args: { seconds: number }; returns: void };
  player_set_volume: { args: { volume: number }; returns: void };
  player_set_next: { args: { path: string | null }; returns: void };
  player_snapshot: { args: void; returns: EngineSnapshot };
  list_folder: { args: { path: string }; returns: FolderListing };
  list_folder_places: { args: void; returns: FolderPlace[] };
  /** Show the shell's folder picker. Null is a cancelled dialog, which is an
   *  outcome rather than an error. */
  pick_folder: { args: { start?: string | null }; returns: string | null };
  folder_picker_available: { args: void; returns: boolean };
  list_output_devices: { args: void; returns: DeviceInfo[] };

  library_stats: { args: void; returns: LibraryStats };
  library_scan: { args: void; returns: void };
  library_scan_progress: { args: void; returns: ScanProgress };
  library_cancel_scan: { args: void; returns: void };
  library_add_folder: { args: { path: string }; returns: string[] };
  /** Add several folders at once: persisted together, one scan. Folders
   *  already covered are reported in `skipped`, not failed whole. */
  library_add_folders: { args: { paths: string[] }; returns: AddFoldersOutcome };
  library_remove_folder: { args: { path: string }; returns: string[] };
  library_albums: { args: { limit?: number; offset?: number }; returns: Album[] };
  library_artists: { args: { limit?: number; offset?: number }; returns: NamedGroup[] };
  library_genres: { args: { limit?: number; offset?: number }; returns: NamedGroup[] };
  /** Every track, paged and optionally narrowed. See {@link TrackPageQuery}. */
  library_tracks: { args: TrackPageQuery; returns: LibraryTrack[] };
  /** A random run of tracks from the whole library, for "shuffle category".
   *  No offset: a random order has no page two to resume. */
  library_random_tracks: { args: { limit?: number }; returns: LibraryTrack[] };
  library_album_tracks: {
    args: { album: string; artist: string; limit?: number };
    returns: LibraryTrack[];
  };
  library_artist_albums: { args: { artist: string; limit?: number }; returns: Album[] };
  library_artist_tracks: { args: { artist: string; limit?: number }; returns: LibraryTrack[] };
  library_genre_tracks: { args: { genre: string; limit?: number }; returns: LibraryTrack[] };
  library_track: { args: { path: string }; returns: LibraryTrack | null };
  library_folder_tracks: { args: { folder: string; limit?: number }; returns: LibraryTrack[] };
  library_folder_indexed: { args: { folder: string }; returns: boolean };
  library_search: { args: { query: string; limit?: number }; returns: LibraryTrack[] };
  library_artwork_path: { args: { key: string; large?: boolean }; returns: string | null };

  // Debug builds only. The Rust handlers are behind `cfg(debug_assertions)`,
  // so in a release build these names resolve to nothing and the calls reject.
  // Only `src/lib/bench/` calls them, and that whole directory is imported
  // under `import.meta.env.DEV`.
  dev_seed_library: { args: { tracks: number }; returns: SeedReport };
  dev_clear_seeded_library: { args: void; returns: number };
}

/** What a synthetic-library seed produced. Mirrors `bench::SeedReport`. */
export interface SeedReport {
  tracks: number;
  albums: number;
  artists: number;
  covers: number;
  /** Wall-clock seconds the seed took, Rust-side. */
  seconds: number;
}

export class IpcUnavailableError extends Error {
  constructor(command: string) {
    super(`Cannot call "${command}": not running inside Tauri.`);
    this.name = 'IpcUnavailableError';
  }
}

async function call<K extends keyof Commands>(
  command: K,
  args?: Commands[K]['args']
): Promise<Commands[K]['returns']> {
  if (!inTauri) throw new IpcUnavailableError(command);
  const { invoke } = await import('@tauri-apps/api/core');
  // `args` is `void` for no-argument commands, which is not an InvokeArgs.
  return invoke(command, (args ?? undefined) as Record<string, unknown> | undefined);
}

export const ipc = {
  appInfo: () => call('app_info'),
  getSettings: () => call('get_settings'),
  setUiSettings: (ui: UiSettings) => call('set_ui_settings', { ui }),
  windowEffectStatus: () => call('window_effect_status'),
  setAudioSettings: (audio: AudioSettings) => call('set_audio_settings', { audio }),
  setLastFolder: (path: string) => call('set_last_folder', { path }),
  setWindowSettings: (window: WindowSettings) => call('set_window_settings', { window }),
  setLyricsSettings: (lyrics: LyricsSettings) => call('set_lyrics_settings', { lyrics }),
  setStreamingSettings: (streaming: StreamingSettings) =>
    call('set_streaming_settings', { streaming }),
  setDspSettings: (dsp: DspSettings) => call('set_dsp_settings', { dsp }),
  scanLyrics: (path: string) => call('lyrics_scan', { path }),
  fetchLyrics: (path: string) => call('lyrics_fetch_and_embed', { path }),

  enterMini: (mode: MiniModeId) => call('window_enter_mini', { mode }),
  exitMini: () => call('window_exit_mini'),
  quit: () => call('window_quit'),
  trayAvailable: () => call('tray_available'),
  relay: (action: PlayerControl) => call('player_relay', { action }),

  load: (path: string, play = true) => call('player_load', { path, play }),
  play: () => call('player_play'),
  pause: () => call('player_pause'),
  toggle: () => call('player_toggle'),
  stop: () => call('player_stop'),
  seek: (seconds: number) => call('player_seek', { seconds }),
  setVolume: (volume: number) => call('player_set_volume', { volume }),
  setNext: (path: string | null) => call('player_set_next', { path }),
  snapshot: () => call('player_snapshot'),

  listFolder: (path: string) => call('list_folder', { path }),
  folderPlaces: () => call('list_folder_places'),
  pickFolder: (start?: string | null) => call('pick_folder', { start }),
  folderPickerAvailable: () => call('folder_picker_available'),
  listOutputDevices: () => call('list_output_devices'),

  libraryStats: () => call('library_stats'),
  scanLibrary: () => call('library_scan'),
  scanProgress: () => call('library_scan_progress'),
  cancelScan: () => call('library_cancel_scan'),
  addMusicFolder: (path: string) => call('library_add_folder', { path }),
  addMusicFolders: (paths: string[]) => call('library_add_folders', { paths }),
  removeMusicFolder: (path: string) => call('library_remove_folder', { path }),
  albums: (limit?: number, offset?: number) => call('library_albums', { limit, offset }),
  artists: (limit?: number, offset?: number) => call('library_artists', { limit, offset }),
  genres: (limit?: number, offset?: number) => call('library_genres', { limit, offset }),
  tracksPage: (query: TrackPageQuery) => call('library_tracks', query),
  randomTracks: (limit?: number) => call('library_random_tracks', { limit }),
  albumTracks: (album: string, artist: string, limit?: number) =>
    call('library_album_tracks', { album, artist, limit }),
  artistAlbums: (artist: string, limit?: number) =>
    call('library_artist_albums', { artist, limit }),
  artistTracks: (artist: string, limit?: number) =>
    call('library_artist_tracks', { artist, limit }),
  genreTracks: (genre: string, limit?: number) => call('library_genre_tracks', { genre, limit }),
  libraryTrack: (path: string) => call('library_track', { path }),
  folderTracks: (folder: string, limit?: number) =>
    call('library_folder_tracks', { folder, limit }),
  folderIndexed: (folder: string) => call('library_folder_indexed', { folder }),
  searchLibrary: (query: string, limit?: number) => call('library_search', { query, limit }),
  artworkPath: (key: string, large?: boolean) => call('library_artwork_path', { key, large }),

};

/**
 * Debug-only commands, kept out of `ipc` on purpose.
 *
 * The command names belong in this file like every other, but a property on
 * the shipped `ipc` object cannot be tree-shaken — the object is used, so all
 * of it survives, and a release bundle would carry two command names that the
 * Rust side does not have. A separate export is dropped wholesale by Rollup
 * when nothing in the graph imports it, and the only importer is
 * `src/lib/bench/`, which `App.svelte` loads under `import.meta.env.DEV`.
 *
 * The handlers behind these are `cfg(debug_assertions)`, so in a release build
 * they do not exist and a call would reject.
 */
export const devIpc = {
  /** Fill the library with synthetic rows for the phase 4 frame-rate
   *  measurement. Returns what it wrote. */
  seedLibrary: (tracks: number) => call('dev_seed_library', { tracks }),
  /** Remove every synthetic row, leaving real tracks alone. */
  clearSeededLibrary: () => call('dev_clear_seeded_library')
};

/** Name of the one event the engine emits. */
export const PLAYER_STATE_EVENT = 'player:state';

/** Name of the event the tray and the mini player send to the main window. */
export const PLAYER_CONTROL_EVENT = 'player:control';

/** Name of the event telling the mini window which size it is now. */
export const MINI_MODE_EVENT = 'window:mini-mode';

/** A transport action that only the webview can carry out.
 *
 *  Play, pause, seek and volume go straight to the engine, which knows what
 *  they mean. What follows the current track does not live in the engine — it
 *  is the frontend's stand-in playlist — so previous and next arrive here
 *  instead, addressed to the main window, which is the one holding the list
 *  being listened to. Phase 6's queue is what moves this into Rust. */
export type PlayerControl = 'previous' | 'next';

/** Function returned by {@link onPlayerState}; call it to stop listening. */
export type Unlisten = () => void;

/**
 * Subscribe to coalesced engine state.
 *
 * Subscribe **once, at the shell level**, and write into the store. A listener
 * per component multiplies the same ~60Hz payload by the number of mounted
 * components and leaks on unmount.
 *
 * Outside Tauri this resolves to a no-op rather than rejecting: there is no
 * engine to report anything, and the UI must still render.
 */
export async function onPlayerState(
  handler: (snapshot: EngineSnapshot) => void
): Promise<Unlisten> {
  if (!inTauri) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  const unlisten = await listen<EngineSnapshot>(PLAYER_STATE_EVENT, (e) => handler(e.payload));
  return unlisten;
}

/**
 * Subscribe to transport controls relayed from the tray or the mini player.
 *
 * Subscribed by the **main window only** — `App.svelte`. The event is addressed
 * to that window rather than broadcast, because each webview has its own copy
 * of the playlist store and only this one holds the list being listened to; a
 * broadcast would advance two playlists and move the track twice.
 *
 * Outside Tauri this resolves to a no-op, like {@link onPlayerState}.
 */
export async function onPlayerControl(
  handler: (action: PlayerControl) => void
): Promise<Unlisten> {
  if (!inTauri) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<PlayerControl>(PLAYER_CONTROL_EVENT, (e) => handler(e.payload));
}

/**
 * Subscribe to the mini window's size changing under it.
 *
 * Switching sizes resizes that window rather than rebuilding it, so its document
 * is not reloaded and has to be told. Subscribed by the mini window only; a
 * window that has just been built reads the mode from the settings instead.
 */
export async function onMiniMode(handler: (mode: MiniModeId) => void): Promise<Unlisten> {
  if (!inTauri) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<MiniModeId>(MINI_MODE_EVENT, (e) => handler(e.payload));
}
