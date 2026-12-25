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
/** How a set of things is laid out. */
export type LayoutId = 'grid' | 'list';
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
/** What the player's artwork is drawn as: the flat cover, or a CD case ajar
 *  with a turning disc in it. */
export type PlayerArtId = 'cover' | 'cd';
/** How the seek bar is drawn. One control in every case; see `Slider.svelte`. */
export type SeekStyleId = 'default' | 'line' | 'pulse' | 'wave' | 'capsule' | 'segments';
/** Where the player's queue pane sits when it is open: a band under the
 *  artwork, or a portrait column against the nav rail. */
export type QueuePlacementId = 'under' | 'side';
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
  /** How the Settings page lays out its categories. */
  settings_view: LayoutId;
  motion: MotionId;
  gradient: GradientId;
  transparency: TransparencyId;
  art_backdrop: ArtBackdropId;
  player_art: PlayerArtId;
  art_cover_bg: boolean;
  art_hide_carousel: boolean;
  seek_style: SeekStyleId;
  footer_art_disc: boolean;
  /** Whether the full-screen player offers its queue pane — the collapsible
   *  column listing of the queue. Off ships: the key is not in the player's
   *  header either, so this is whether the deck has a list in it at all, not
   *  whether that list is open. */
  player_queue_pane: boolean;
  /** Where that pane sits. Only means anything with `player_queue_pane` on. */
  queue_pane_placement: QueuePlacementId;
  icon_colors: boolean;
  /** Whether the brand mark holds still rather than breathing through its
   *  colours. Named for the off state so an absent field means the shipped
   *  behaviour — the mark ships lit. */
  pulse_breath_off: boolean;
  /** Whether the full-screen player leaves out its level meter. Named for the
   *  off state for the same reason. */
  side_meter_off: boolean;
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
  led_sound: string | null;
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
 *  there the mixer owns the period.
 *
 *  `bit_perfect` overrides `exclusive` and the DSP settings while it is on, and
 *  changes neither. It is a request, like `exclusive`: whether the result is
 *  bit-perfect is in the player snapshot. */
export interface AudioSettings {
  device_id: string | null;
  exclusive: boolean;
  buffer_ms: number;
  bit_perfect: boolean;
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
  /** Composer as tagged; empty when the file never declared one. */
  composer: string;
  /** Comment as tagged; empty when the file never declared one. */
  comment: string;
}

/** What a group actually is, which decides whether deleting from it is
 *  advisable at all.
 *
 *  - `exact` — title, artist, album and length all agree. The extra copies
 *    really are spares, and only these are preselected.
 *  - `release` — the same performance issued differently: a remaster, a
 *    reissue, a single against an album cut. A different master is not a
 *    spare copy, so none is preselected.
 *  - `variant` — different performances of one song: acoustic, live,
 *    instrumental, demo, remix. Not duplicates at all; every copy is flagged
 *    to keep, and the group is reported only so the user can see why two
 *    near-identical rows exist. */
export type DuplicateConfidence = 'exact' | 'release' | 'variant';

/** One member of a duplicate group: the library row, how worth keeping it
 *  is, and why.
 *
 *  `keep` means *do not advise deleting this copy*: one member of an `exact`
 *  group — the best one — and every present member of a `release` or
 *  `variant` group. A missing file is never flagged, and a group of nothing
 *  but missing files flags none. The panel seeds its ticks from this and the
 *  user overrules it per copy.
 *
 *  `quality_score` is tiered rather than weighted: being on disk outranks
 *  belonging to an album folder, which outranks lossless, which outranks
 *  resolution and bitrate. A copy whose folder holds the rest of its album
 *  wins even at a lower bitrate — deleting it would punch a hole in a record
 *  the library keeps together. `reasons[0]` is the one that decided it. */
export interface DuplicateTrack {
  track: LibraryTrack;
  quality_score: number;
  reasons: string[];
  keep: boolean;
  /** File size in bytes, 0 when the file could not be read. */
  size_bytes: number;
  /** Average bitrate measured from size and duration; 0 when unknown. */
  bitrate_kbps: number;
  /** The row is indexed but the file is gone. Nothing to delete, and never
   *  the copy to keep — a rescan is what clears it. */
  missing: boolean;
}

/** One detected set of duplicates. `id` is the group's identity (the lowest
 *  path in it) and `key` is only its label — two recordings of one song at
 *  different lengths carry the same label and must stay distinct. */
export interface DuplicateGroup {
  id: string;
  key: string;
  confidence: DuplicateConfidence;
  tracks: DuplicateTrack[];
}

/** One path a delete would not remove, and why. Its library row is kept. */
export interface RemoveFailure {
  path: string;
  error: string;
}

/** What a duplicate deletion actually did, per path. A half-completed sweep
 *  is the case worth reporting precisely, so the three outcomes are separate:
 *  files this call removed, rows dropped for files that had already gone, and
 *  files still on disk (whose rows are kept — a row dropped for a file that is
 *  still there hides the track while it goes on taking up the space). */
export interface RemoveReport {
  removed: string[];
  already_gone: string[];
  failed: RemoveFailure[];
}

/** One file’s editable tags, from the main player’s ⋯ editor. Read straight
 *  from the file (the library row supplies only `artwork_id`), so an
 *  unscanned file still opens with its real tags. `directory` is the file’s
 *  parent folder, shown read-only. `deferred` is true only on a save result
 *  whose file write is queued until the playing file unloads — the library
 *  row already holds the new values either way. */
export interface TrackTagInfo {
  path: string;
  directory: string;
  title: string;
  artist: string;
  album: string;
  album_artist: string;
  genre: string;
  composer: string;
  comment: string;
  year: number | null;
  track_no: number | null;
  disc_no: number | null;
  artwork_id: string | null;
  has_art: boolean;
  deferred: boolean;
}

/** One file’s raw lyrics text for the tag editor’s Lyrics tab: embedded tag
 *  first, then a `.lrc` sidecar, unparsed so metadata tags and untimed lines
 *  survive an edit. `source` is `'embedded'`, `'sidecar'`, or null when the
 *  file has neither. */
export interface EmbeddedLyricsInfo {
  source: string | null;
  text: string | null;
}

/** What a lyrics save did. `deferred` is true when the file is loaded and
 *  the write waits for it to unload; the editor says so rather than claiming
 *  the file already carries the new text. */
export interface EmbeddedLyricsOutcome {
  deferred: boolean;
}

/** What an auto album-art search did. A confident match (`confident`) has
 *  already been written to the album — `applied` files now, `deferred` ones
 *  queued until unload, `failed` ones that could not be written. A weak
 *  match writes nothing and returns only the cached `artwork_id` preview to
 *  stage. `paths` are the files that have the new cover or are about to. */
export interface AutoArtworkOutcome {
  artwork_id: string;
  source: string;
  candidate: string;
  confident: boolean;
  applied: number;
  deferred: number;
  failed: number;
  album_tracks: number;
  paths: string[];
}

/** What a tag-editor save changes. A field left out stays as the file has it;
 *  an empty text or a null number clears it. `art_action` is `'keep'`,
 *  `'remove'` or `'replace'` (with `art_path` picked from disk, or `art_key` —
 *  the preview key of the auto art search — for the last). */
export interface TrackTagEdits {
  title?: string;
  artist?: string;
  album?: string;
  album_artist?: string;
  genre?: string;
  composer?: string;
  comment?: string;
  year?: number | null;
  track_no?: number | null;
  disc_no?: number | null;
  art_action: 'keep' | 'remove' | 'replace';
  art_path?: string | null;
  /** The cover auto art search found, embedded instead of a picked file. */
  art_key?: string | null;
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

export type GroupKind = 'artist' | 'genre';

/** An artist or a genre picked out for the banner over its list. */
export interface Feature extends NamedGroup {
  /** Covers of its tracks, the most used first. Up to four; may be empty. */
  artwork_ids: string[];
}

/** What the Songs list is asking for: an order, and how it is narrowed.
 *
 *  `sort` is one of the names `db::TrackSort::parse` accepts, `quality` one of
 *  `db::TrackQuality::parse`'s and `added` one of `db::TrackAdded::parse`'s.
 *  `year` is `any`, `none` for the tracks without one, or the year in digits.
 *  An unknown name is an error rather than a
 *  silent default, so a screen can never claim to be filtered while showing
 *  everything. `genre` is matched against the whole tag in the same collation
 *  the genre browse groups in — null or empty means every genre. */
export interface TrackPageQuery {
  sort: string;
  desc?: boolean;
  genre?: string | null;
  quality?: string;
  year?: string;
  added?: string;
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

/** Which file is played when a source has several of one track: the lossless
 *  original, or a smaller copy for a slow or metered connection. */
export type StreamPreferId = 'original' | 'smaller';

/** What a lossless file can be converted to while it is saved: Apple Lossless
 *  or AAC, both in an M4A, or MP3. */
export type ConvertId = 'alac' | 'aac' | 'mp3';

export type SaveFormatId = 'original' | ConvertId;

/** Streaming, as the Rust side stores it. Discover works and is shown by
 *  default. Radio, Podcasts and Servers are placeholders for later stages and
 *  default to hidden; showing one does not make anything stream. */
export interface StreamingSettings {
  show_discover: boolean;
  show_radio: boolean;
  show_podcasts: boolean;
  show_servers: boolean;
  prefer: StreamPreferId;
  /** Most the stream cache may hold on disk, in megabytes. */
  cache_limit_mb: number;
  /** Where saved tracks go. Empty means the default; `download_folder_path`
   *  says where that is. */
  download_folder: string;
  /** What Save converts to. Tracks with nothing lossless are saved as they are. */
  save_format: SaveFormatId;
}

/** Somewhere music is streamed from. Jamendo needs an ID of the listener's own. */
export type SourceId = 'archive' | 'jamendo';

/** Something on the Credits page, named the way `credits.rs` finds its page: a
 *  Rust library, an npm package, or one of the few things in neither registry. */
export interface Credit {
  from: 'crate' | 'npm' | 'project';
  name: string;
  /** Only a library has one. */
  version?: string;
}

/** What is known about the listener's Jamendo client ID. Never the ID. */
export interface JamendoStatus {
  has_id: boolean;
  /** What was wrong last, or how long Jamendo is being left alone. */
  problem: string | null;
}

/** One search result. */
export interface StreamItem {
  /** What `stream_album` takes. */
  key: string;
  title: string;
  /** Empty when the item names nobody. */
  artist: string;
  /** `1977-05-08`, or as much of it as is known. */
  date: string;
  /** What tells it from a result like it: the start of the uploader's note on
   *  what was recorded from, or at Jamendo the track that matched. May be
   *  empty. */
  source: string;
  /** Whose picture to show when this has none of its own. */
  artist_key: string | null;
  /** Something of it is saved on this computer. */
  saved: boolean;
}

/** A row of the Discover home page. `artists` holds artists, whose keys are
 *  good for a picture and a search and do not open as albums. `popular` and
 *  `newest` are Jamendo's, the others the Archive's. */
export type ShelfId =
  | 'today'
  | 'trending'
  | 'netlabels'
  | 'fresh'
  | 'artists'
  | 'popular'
  | 'newest';

export interface StreamPage {
  items: StreamItem[];
  /** How many there are in all, or null when the source does not say. */
  total: number | null;
  /** Pass back for the next page; null on the last. */
  cursor: string | null;
}

/** What the uploader wrote about how a recording was made. Their words,
 *  unchecked; null for what they left out. */
export interface RecordingDetails {
  source: string | null;
  lineage: string | null;
  taper: string | null;
  transferer: string | null;
}

export interface StreamTrack {
  /** A `QueueItem.path`. Not a URL, and not a file. */
  key: string;
  title: string;
  artist: string;
  /** Seconds; 0 when the source does not say. */
  duration: number;
  /** The file that will be played: `FLAC`, `MP3`. */
  format: string;
  size_bytes: number;
  /** That file is saved on this computer and plays from there. */
  saved: boolean;
}

/** One way to save an album: files the source has, never a conversion. */
export interface SaveFormat {
  /** What `download_start` takes as its format. */
  id: string;
  /** Set when it is made here from lossless files, and passed instead. */
  convert: ConvertId | null;
  label: string;
  /** How many tracks have it, or can be converted to it. The others are saved
   *  as the best they have. */
  track_count: number;
  /** A guess when it is converted. */
  size_bytes: number;
  /** The files that are being played, so what has arrived is used. */
  is_played: boolean;
}

export interface StreamAlbum {
  source: SourceId;
  key: string;
  title: string;
  artist: string;
  date: string;
  /** Null when none is given, or not the same one for every track. */
  license_url: string | null;
  page_url: string;
  /** The source lets this be played and not kept. */
  stream_only: boolean;
  /** Best first. Empty when it cannot be saved. */
  formats: SaveFormat[];
  /** Null at a source that has no such thing. */
  recording: RecordingDetails | null;
  tracks: StreamTrack[];
}

/** `finishing` is checking, tagging and moving into place. */
export type DownloadStateId =
  | 'waiting'
  | 'fetching'
  | 'finishing'
  | 'paused'
  | 'failed'
  | 'done';

/** One row of the Downloads page. */
export interface Download {
  id: number;
  /** The stream key being saved. */
  key: string;
  album_key: string;
  title: string;
  artist: string;
  album: string;
  artwork_id: string | null;
  /** What it is converted to. */
  convert: ConvertId | null;
  /** 0 when the source does not say. */
  size_bytes: number;
  state: DownloadStateId;
  /** Why it failed, paused by itself or was not converted, in words to show. */
  reason: string | null;
  /** The saved file, once it is done. */
  path: string | null;
}

/** What changes while downloads run. */
export interface DownloadsState {
  /** Goes up when the list has changed and is worth asking for again. */
  revision: number;
  moving: { id: number; done_bytes: number }[];
  /** Rows that wait or move. */
  unfinished: number;
  /** Why nothing moves although something waits, or null. */
  held: string | null;
}

export interface DownloadsAdded {
  added: number;
  /** Already saved, or already in the list. */
  skipped: number;
}

/** What a streamed track can say about itself that a file cannot. */
export interface StreamStatus {
  /** How far the track has arrived without a gap, 0 to 1. */
  buffered: number;
  /** False while seeking would need a part that cannot be fetched. */
  can_seek: boolean;
  /** Why playback stopped, in words to show, or null. Play tries again. */
  failure: string | null;
}

/** What the visualiser does when a preset's time is up. */
export type VisualizerCycleId = 'off' | 'order' | 'random';
/** How much of the real resolution the visualiser is drawn at. */
export type VisualizerQualityId = 'low' | 'medium' | 'high';

/** The MilkDrop visualiser, as the Rust side stores it. The ranges are
 *  enforced there, in `VisualizerSettings::sanitized`. */
export interface VisualizerSettings {
  /** Background of the full-screen player. */
  player: boolean;
  /** Background of the mini player. */
  mini: boolean;
  /** Id from `visualizer/presets.json`, or null for the first in the pack. */
  preset: string | null;
  cycle: VisualizerCycleId;
  /** Seconds, 10..300. */
  cycle_seconds: number;
  /** Seconds, 0..10. */
  blend_seconds: number;
  /** Also change with the track, when cycling. */
  change_on_track: boolean;
  /** Percent, 25..300. 100 is what the preset was drawn for. */
  sensitivity_pct: number;
  /** Percent, 0..80. */
  dim_pct: number;
  quality: VisualizerQualityId;
  fps: 30 | 60;
  /** Leave the player's artwork out while the visualiser is behind it. */
  hide_art: boolean;
}

/** What is behind the library pages. Of these only `wallpaper` contacts anyone. */
export type BackgroundModeId = 'off' | 'gradient' | 'wallpaper';
/** Which two colours the gradient has. */
export type BackgroundGradientId = 'accent' | 'ocean' | 'sunset' | 'forest' | 'violet' | 'custom';
/** When the wallpaper changes by itself. */
export type WallpaperChangeId = 'launch' | 'hour' | 'day' | 'manual';

/** The background of the library pages, as the Rust side stores it. The ranges
 *  are enforced there, in `BackgroundSettings::sanitized`. */
export interface BackgroundSettings {
  mode: BackgroundModeId;
  gradient: BackgroundGradientId;
  /** The custom gradient's colours as `#rrggbb`, or null for the accent's. */
  color_a: string | null;
  color_b: string | null;
  /** Percent, 10..60. */
  strength_pct: number;
  change: WallpaperChangeId;
  /** Percent, 50..95: how far the photo is faded into the page. */
  fade_pct: number;
  /** Pixels, 0..40. */
  blur_px: number;
}

/** The photo in use: a file the webview may read, and its credit. */
export interface Wallpaper {
  path: string;
  title: string;
  author: string;
  license: string;
}

/** The banner over the Artists and Genres lists, as the Rust side stores it. */
export interface HeroSettings {
  show: boolean;
  /** Whether the featured name may be sent to Wikimedia to find a photo. */
  online: boolean;
}

/** Playback modes, as the Rust side stores them. The queue is seeded from
 *  these at startup and writes back through `queue_set_repeat` /
 *  `queue_set_shuffle`, so the saved modes and the live ones cannot drift:
 *  repeat is `'off' | 'all' | 'one'`, matching `RepeatMode` in Rust. */
export interface PlaybackSettings {
  repeat: 'off' | 'all' | 'one';
  shuffle: boolean;
}

/** Languages of the interface, as `settings.rs` spells them. `fil` is Tagalog:
 *  the name the locale data has for it. */
export type LanguageId = 'en-US' | 'fil';

/** Who is listening and where. Mirrors `GeneralSettings` in `settings.rs`.
 *
 *  `region` is an ISO country code and `time_zone` an IANA name; null for
 *  either follows Windows. `nickname` is empty for none. */
export interface GeneralSettings {
  language: LanguageId;
  region: string | null;
  time_zone: string | null;
  nickname: string;
  /** The setup page was finished or skipped. */
  setup_done: boolean;
  /** The navigation hints were finished or skipped. */
  hints_done: boolean;
}

export interface Settings {
  version: number;
  general: GeneralSettings;
  ui: UiSettings;
  audio: AudioSettings;
  library: LibrarySettings;
  window: WindowSettings;
  lyrics: LyricsSettings;
  streaming: StreamingSettings;
  visualizer: VisualizerSettings;
  background: BackgroundSettings;
  heroes: HeroSettings;
  dsp: DspSettings;
  playback: PlaybackSettings;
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
  /** Audio bitrate in kbps as the file declares it; 0 when unknown.
   *
   *  The encoded audio's own rate, read from the container — not the file's
   *  size over its duration, which counts tags and embedded artwork and reads
   *  a 320 kbps MP3 as 326. */
  bitrate_kbps: number;
  /** The file's declared ReplayGain gains in decibels, as written, or null
   *  when undeclared. Reported whether or not ReplayGain mode is on; what is
   *  applied is `replay_gain_db` on the snapshot. */
  replay_gain_track_db: number | null;
  replay_gain_album_db: number | null;
}

/** A reason the engine gives for playback not being bit-perfect. Each has its
 *  words under `blocker.*`. */
export type BitPerfectBlocker =
  | 'lossy_source'
  | 'exclusive_off'
  | 'exclusive_refused'
  | 'volume'
  | 'dsp'
  | 'replay_gain'
  | 'crossfade'
  | 'rate'
  | 'depth'
  | 'channels';

/** One coalesced view of engine state, delivered on `player:state` at ~60Hz. */
export interface EngineSnapshot {
  state: PlayState;
  /** Seconds, corrected for audio still buffered in the ring. */
  position: number;
  duration: number;
  volume: number;
  /** Set by the engine alone. Always false in shared mode. */
  bit_perfect: boolean;
  /** Everything that keeps `bit_perfect` from being true. Empty when it is
   *  true, and when nothing is loaded. */
  bit_perfect_blockers: BitPerfectBlocker[];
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
  /** Friendly name of the device the stream is actually open on, or null when
   *  nothing is open.
   *
   *  What was opened, not what the settings asked for: an exclusive attempt a
   *  device refuses falls back to shared mode, and a configured device that is
   *  gone falls back to the system default. */
  device_name: string | null;
  /** ReplayGain actually applied to the track being decoded, in decibels,
   *  after mode, preamp and the clipping cap — or null when nothing is
   *  applied. Set by the engine alone; never computed here from the tags. */
  replay_gain_db: number | null;
  /** Loudest sample on the left and right since the last event, linear, as it
   *  is heard. Measured on the engine's output; above 1 is clipping. */
  peak: [number, number];
  /** Set while the track is a stream, null for a file. */
  stream: StreamStatus | null;
  track: TrackSnapshot | null;
  /** How many times the engine has moved on to the next track by itself. The
   *  sign of a new track when a song follows itself and the path is the same. */
  advances: number;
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

/** One playable row, from wherever it came. `subtitle` is the artist where
 *  the source has one and empty where it does not; `artworkId` is a
 *  thumbnail cache key, null for a file the scanner has never seen;
 *  `duration` is seconds, 0 when not known without decoding. */
export interface QueueItem {
  path: string;
  title: string;
  subtitle: string;
  artwork_id: string | null;
  duration: number;
}

/** The play queue as Rust holds it: tracks already in play order, with the
 *  position of the playing track (-1 when the queue is not pointed at
 *  anything). The frontend mirrors this; it does not compute it. */
export interface QueueSnapshot {
  source: string | null;
  items: QueueItem[];
  index: number;
  repeat: 'off' | 'all' | 'one';
  shuffle: boolean;
  has_next: boolean;
  has_previous: boolean;
}

/** Fields a custom playlist can be sorted by. Playlist rows copy title,
 *  artist (`subtitle`) and duration, not the library album, so those are the
 *  sort keys both sides offer. */
export type PlaylistSortKey = 'title' | 'artist' | 'duration';

/** One line of the playlist list. Timestamps are seconds since the epoch.
 *  `total_duration` is in seconds: how long playing every track takes, summed
 *  in Rust, and 0 when the playlist is empty or no track lengths are known. */
export interface PlaylistSummary {
  id: number;
  name: string;
  track_count: number;
  total_duration: number;
  created_at: number;
  updated_at: number;
}

/** One entry in the recently-played history: the queue row it was when it
 *  played, plus when it last started (seconds since the epoch). The history
 *  lives in the library database; the tab shows the last 7 days of it. */
export interface RecentTrack {
  path: string;
  title: string;
  subtitle: string;
  artwork_id: string | null;
  duration: number;
  played_at: number;
}

/** Commands the Rust side exposes, with their argument and return types. */
interface Commands {
  app_info: { args: void; returns: AppInfo };
  get_settings: { args: void; returns: Settings };
  /** Also puts the tray menu in the language given. */
  set_general_settings: { args: { general: GeneralSettings }; returns: void };
  set_ui_settings: { args: { ui: UiSettings }; returns: WindowEffectStatus };
  window_effect_status: { args: void; returns: WindowEffectStatus };
  set_audio_settings: { args: { audio: AudioSettings }; returns: void };
  set_last_folder: { args: { path: string }; returns: void };
  set_window_settings: { args: { window: WindowSettings }; returns: void };
  set_lyrics_settings: { args: { lyrics: LyricsSettings }; returns: void };
  /** Replace the streaming settings and apply the cache limit. */
  set_streaming_settings: { args: { streaming: StreamingSettings }; returns: void };
  /** Search a source. `cursor` is null for the first page. */
  stream_search: {
    args: { source: SourceId; query: string; cursor: string | null };
    returns: StreamPage;
  };
  /** One album or concert and its tracks. */
  stream_album: { args: { key: string }; returns: StreamAlbum };
  /** What this machine can convert to. */
  stream_conversions: { args: void; returns: ConvertId[] };
  /** Bytes of streamed audio on disk. */
  stream_cache_size: { args: void; returns: number };
  /** Delete the streamed audio on disk. Returns the bytes that are left: what
   *  is playing, or still to be saved, stays. */
  stream_cache_clear: { args: void; returns: number };
  /** An album's cover as a thumbnail key, or null when it has none. */
  stream_artwork: { args: { key: string }; returns: string | null };
  /** One row of the Discover home page. `today` is the local date. */
  stream_shelf: {
    args: { source: SourceId; shelf: ShelfId; today: string };
    returns: StreamItem[];
  };
  /** A small picture for an album or artist, as a thumbnail key. */
  stream_thumbnail: { args: { key: string; fallback: string | null }; returns: string | null };
  /** Open the page of an album or a track at its source in the default browser. */
  stream_open_page: { args: { key: string }; returns: void };
  /** Try a Jamendo client ID and keep it, or remove it with null. */
  jamendo_set_id: { args: { id: string | null }; returns: void };
  jamendo_status: { args: void; returns: JamendoStatus };
  /** Open the site where a client ID is made. */
  jamendo_open_portal: { args: void; returns: void };
  /** Open the page of something on the Credits page in the default browser. */
  credits_open_page: { args: { credit: Credit }; returns: void };
  /** Save an album, or some `tracks` of it, in `format` where a track has it
   *  and in the best there is where it does not. Null means all, and best. */
  download_start: {
    args: {
      album: string;
      tracks: string[] | null;
      format: string | null;
      convert: ConvertId | null;
      artwork: string | null;
    };
    returns: DownloadsAdded;
  };
  download_list: { args: void; returns: Download[] };
  /** The last `downloads:state`, for a window that has just opened. */
  download_state: { args: void; returns: DownloadsState };
  /** Null for all. */
  download_pause: { args: { ids: number[] | null }; returns: void };
  /** Null for all that are paused or failed. */
  download_resume: { args: { ids: number[] | null }; returns: void };
  /** Take off the list, stopping what runs. Saved files are kept. */
  download_remove: { args: { ids: number[] }; returns: void };
  download_clear_done: { args: void; returns: void };
  /** Where saved tracks go, or null when no folder can be found for them. */
  download_folder_path: { args: void; returns: string | null };
  /** Show that folder in Explorer. */
  download_open_folder: { args: void; returns: void };
  /** Replace the visualiser settings. */
  set_visualizer_settings: { args: { visualizer: VisualizerSettings }; returns: void };
  /** The waveform being heard now: 1024 unsigned bytes of the left channel,
   *  then 1024 of the right, 128 being silence. Empty when nothing is playing.
   *  Asked for once a drawn frame; the engine keeps no waveform otherwise. */
  visualizer_waveform: { args: void; returns: ArrayBuffer };
  /** Replace the settings of the library pages' background. */
  set_background_settings: { args: { background: BackgroundSettings }; returns: void };
  /** The photo to show, fetched if one is due or `next` asks for another.
   *  Rejects while the background is anything but a wallpaper. */
  wallpaper: { args: { next: boolean }; returns: Wallpaper };
  /** Open the photo's page on Wikimedia Commons. */
  wallpaper_open_page: { args: void; returns: void };
  /** Replace the settings of the banner over the Artists and Genres lists. */
  set_hero_settings: { args: { heroes: HeroSettings }; returns: void };
  /** A few artists or genres at random to feature, with their covers. */
  library_features: { args: { kind: GroupKind }; returns: Feature[] };
  /** The photo for a featured name, or null when there is none. Rejects while
   *  that is switched off, and when Wikimedia did not answer. */
  hero_photo: { args: { kind: GroupKind; name: string }; returns: Wallpaper | null };
  /** Open that photo's page on Wikimedia Commons. */
  hero_open_page: { args: { kind: GroupKind; name: string }; returns: void };
  /** Replace the DSP settings: persisted, and applied inside the running
   *  stream. Sent while a slider is being dragged, so the handler is thin and
   *  a write that changes nothing is dropped on the Rust side. */
  set_dsp_settings: { args: { dsp: DspSettings }; returns: void };
  /** Scan one audio file (embedded tag and/or `.lrc` sidecar) for lyrics. */
  lyrics_scan: { args: { path: string }; returns: LyricsResult };
  /** Look a track up on LRCLIB and save the lyrics into its file. */
  lyrics_fetch_and_embed: { args: { path: string }; returns: LyricsFetchOutcome };
  /** One file’s raw lyrics text (embedded, else sidecar) for the editor. */
  library_embedded_lyrics: { args: { path: string }; returns: EmbeddedLyricsInfo };
  /** Write edited lyrics into the file’s embedded tag (deferred while loaded). */
  library_update_embedded_lyrics: {
    args: { path: string; text: string };
    returns: EmbeddedLyricsOutcome;
  };
  /** Read a picked lyrics file for import (bounded, lyric extensions only). */
  library_read_lyrics_file: { args: { path: string }; returns: string };
  /** Write the editor’s lyrics out to a user-chosen file (export). */
  library_write_lyrics_file: { args: { path: string; text: string }; returns: void };
  /** Shrink to the mini player. Rust owns the transition: it builds or reuses
   *  the mini window, sizes and places it, and hides the main window. */
  window_enter_mini: { args: { mode: MiniModeId }; returns: void };
  window_exit_mini: { args: void; returns: void };
  /** Quit for real, whatever the close button is set to do. */
  window_quit: { args: void; returns: void };
  /** Whether an icon could actually be put in the notification area at
   *  startup — capability and outcome, not a request. */
  tray_available: { args: void; returns: boolean };
  player_load: { args: { path: string; play?: boolean }; returns: void };
  player_play: { args: void; returns: void };
  player_pause: { args: void; returns: void };
  player_toggle: { args: void; returns: void };
  player_stop: { args: void; returns: void };
  player_seek: { args: { seconds: number }; returns: void };
  player_set_volume: { args: { volume: number }; returns: void };
  player_snapshot: { args: void; returns: EngineSnapshot };

  // The queue (phase 6). Every mutating command returns the queue after the
  // change, loaded and hint-armed where that applies, so the caller renders
  // from the answer rather than predicting it.
  queue_state: { args: void; returns: QueueSnapshot };
  queue_play_list: {
    args: { source: string; items: QueueItem[]; index: number; already_shuffled?: boolean };
    returns: QueueSnapshot;
  };
  queue_play_at: { args: { index: number }; returns: QueueSnapshot };
  queue_next: { args: void; returns: QueueSnapshot };
  queue_previous: { args: void; returns: QueueSnapshot };
  queue_set_list: {
    args: { source: string; items: QueueItem[] };
    returns: QueueSnapshot;
  };
  queue_enqueue: { args: { items: QueueItem[] }; returns: QueueSnapshot };
  queue_remove: { args: { index: number }; returns: QueueSnapshot };
  queue_move: { args: { from: number; to: number }; returns: QueueSnapshot };
  queue_clear: { args: void; returns: QueueSnapshot };
  queue_set_repeat: { args: { repeat: 'off' | 'all' | 'one' }; returns: QueueSnapshot };
  queue_set_shuffle: { args: { shuffle: boolean }; returns: QueueSnapshot };

  // Saved playlists (schema v6) and their files.
  playlist_list: { args: void; returns: PlaylistSummary[] };
  playlist_create: { args: { name: string; items: QueueItem[] }; returns: number };
  playlist_tracks: { args: { id: number }; returns: QueueItem[] };
  /** Up to `limit` random cover keys from the songs in one playlist. */
  playlist_artworks: { args: { id: number; limit?: number }; returns: string[] };
  playlist_add: { args: { id: number; items: QueueItem[] }; returns: void };
  /** Remove the entry at `position`; resolves to the renumbered saved order. */
  playlist_remove_track: {
    args: { id: number; position: number };
    returns: QueueItem[];
  };
  /** Move an entry from one saved position to another; returns the new order. */
  playlist_move_track: {
    args: { id: number; from: number; to: number };
    returns: QueueItem[];
  };
  /** Sort by one of the fields a playlist row carries; returns the new order. */
  playlist_sort_tracks: {
    args: { id: number; sort: PlaylistSortKey; desc?: boolean };
    returns: QueueItem[];
  };
  playlist_delete: { args: { id: number }; returns: void };
  playlist_play: { args: { id: number; index?: number }; returns: QueueSnapshot };
  playlist_import_file: { args: { path: string }; returns: PlaylistSummary };
  playlist_export: { args: { id: number; path: string }; returns: void };
  queue_export: { args: { path: string }; returns: void };

  // Recently played (schema v7): history written by the Rust state pump when
  // a track starts, read for the last 7 days, cleared only by the user.
  recent_list: { args: void; returns: RecentTrack[] };
  recent_clear: { args: void; returns: void };
  list_folder: { args: { path: string }; returns: FolderListing };
  list_folder_places: { args: void; returns: FolderPlace[] };
  /** Show the shell's folder picker. Null is a cancelled dialog, which is an
   *  outcome rather than an error. */
  pick_folder: { args: { start?: string | null }; returns: string | null };
  /** Show the shell's file picker over the playlist formats. */
  pick_file: { args: { start?: string | null }; returns: string | null };
  /** Show the shell's save dialog with the name pre-filled. */
  pick_save_file: { args: { name: string }; returns: string | null };
  /** Show the shell's image picker, for embedding cover art from a file. */
  pick_image_file: { args: { start?: string | null }; returns: string | null };
  /** Show the shell's lyrics picker, for importing lyric files (.lrc/.krc/.srt/.txt). */
  pick_lyrics_file: { args: { start?: string | null }; returns: string | null };
  folder_picker_available: { args: void; returns: boolean };
  file_picker_available: { args: void; returns: boolean };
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
  library_years: { args: void; returns: (number | null)[] };
  library_tracks: { args: TrackPageQuery; returns: LibraryTrack[] };
  /** A random run of tracks from the whole library, for "shuffle library".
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
  /** The rows for a set of paths, for the facts a queue row does not carry —
   *  the album and the year. Paths the scanner has never seen are absent from
   *  the answer rather than null in it. */
  library_tracks_by_paths: { args: { paths: string[] }; returns: LibraryTrack[] };
  /** One file’s tags as read from the file, for the main player’s ⋯ editor. */
  library_track_tags: { args: { path: string }; returns: TrackTagInfo };
  /** Write what the tag editor changed into the file (deferred while it is
   *  loaded), its library row, and its copies in playlists, the history and
   *  the queue; returns the tags as saved. */
  library_update_tags: {
    args: { path: string; edits: TrackTagEdits };
    returns: TrackTagInfo;
  };
  library_folder_tracks: { args: { folder: string; limit?: number }; returns: LibraryTrack[] };
  library_folder_indexed: { args: { folder: string }; returns: boolean };
  library_search: { args: { query: string; limit?: number }; returns: LibraryTrack[] };
  library_artwork_path: { args: { key: string; large?: boolean }; returns: string | null };
  /** Cache a just-picked cover image and return its thumbnail key, for the
   *  tag editor’s art preview. The save reuses the same content-addressed key. */
  library_preview_artwork: { args: { path: string }; returns: string };
  /** Search cover art online for one track; a confident match is also
   *  written to every other track of its album. */
  library_auto_artwork: { args: { path: string }; returns: AutoArtworkOutcome };
  /** Groups of likely duplicate recordings, with the best copy flagged.
   *  Read-only — nothing is deleted or moved. */
  library_duplicates: { args: void; returns: DuplicateGroup[] };
  /** Delete `paths` and remove the library rows of whatever actually left the
   *  disk. `permanent` false (the default) sends the files to the Recycle Bin
   *  as one undoable batch; true unlinks them and cannot be undone. */
  library_delete_duplicate_tracks: {
    args: { paths: string[]; permanent?: boolean };
    returns: RemoveReport;
  };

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
  setGeneralSettings: (general: GeneralSettings) => call('set_general_settings', { general }),
  setUiSettings: (ui: UiSettings) => call('set_ui_settings', { ui }),
  windowEffectStatus: () => call('window_effect_status'),
  setAudioSettings: (audio: AudioSettings) => call('set_audio_settings', { audio }),
  setLastFolder: (path: string) => call('set_last_folder', { path }),
  setWindowSettings: (window: WindowSettings) => call('set_window_settings', { window }),
  setLyricsSettings: (lyrics: LyricsSettings) => call('set_lyrics_settings', { lyrics }),
  setStreamingSettings: (streaming: StreamingSettings) =>
    call('set_streaming_settings', { streaming }),
  streamSearch: (source: SourceId, query: string, cursor: string | null) =>
    call('stream_search', { source, query, cursor }),
  streamAlbum: (key: string) => call('stream_album', { key }),
  streamConversions: () => call('stream_conversions'),
  streamCacheSize: () => call('stream_cache_size'),
  streamCacheClear: () => call('stream_cache_clear'),
  streamArtwork: (key: string) => call('stream_artwork', { key }),
  streamShelf: (source: SourceId, shelf: ShelfId, today: string) =>
    call('stream_shelf', { source, shelf, today }),
  streamThumbnail: (key: string, fallback: string | null) =>
    call('stream_thumbnail', { key, fallback }),
  streamOpenPage: (key: string) => call('stream_open_page', { key }),
  jamendoSetId: (id: string | null) => call('jamendo_set_id', { id }),
  jamendoStatus: () => call('jamendo_status'),
  jamendoOpenPortal: () => call('jamendo_open_portal'),
  /** Only the name goes over: a `Library` carries its licence as well. */
  creditsOpenPage: ({ from, name, version = '' }: Credit) =>
    call('credits_open_page', { credit: { from, name, version } }),
  downloadStart: (
    album: string,
    tracks: string[] | null,
    saveAs: { format: string | null; convert: ConvertId | null },
    artwork: string | null
  ) => call('download_start', { album, tracks, ...saveAs, artwork }),
  downloadList: () => call('download_list'),
  downloadState: () => call('download_state'),
  downloadPause: (ids: number[] | null) => call('download_pause', { ids }),
  downloadResume: (ids: number[] | null) => call('download_resume', { ids }),
  downloadRemove: (ids: number[]) => call('download_remove', { ids }),
  downloadClearDone: () => call('download_clear_done'),
  downloadFolderPath: () => call('download_folder_path'),
  downloadOpenFolder: () => call('download_open_folder'),
  setVisualizerSettings: (visualizer: VisualizerSettings) =>
    call('set_visualizer_settings', { visualizer }),
  visualizerWaveform: () => call('visualizer_waveform'),
  setBackgroundSettings: (background: BackgroundSettings) =>
    call('set_background_settings', { background }),
  wallpaper: (next: boolean) => call('wallpaper', { next }),
  wallpaperOpenPage: () => call('wallpaper_open_page'),
  setHeroSettings: (heroes: HeroSettings) => call('set_hero_settings', { heroes }),
  libraryFeatures: (kind: GroupKind) => call('library_features', { kind }),
  heroPhoto: (kind: GroupKind, name: string) => call('hero_photo', { kind, name }),
  heroOpenPage: (kind: GroupKind, name: string) => call('hero_open_page', { kind, name }),
  setDspSettings: (dsp: DspSettings) => call('set_dsp_settings', { dsp }),
  scanLyrics: (path: string) => call('lyrics_scan', { path }),
  fetchLyrics: (path: string) => call('lyrics_fetch_and_embed', { path }),
  embeddedLyrics: (path: string) => call('library_embedded_lyrics', { path }),
  updateEmbeddedLyrics: (path: string, text: string) =>
    call('library_update_embedded_lyrics', { path, text }),
  readLyricsFile: (path: string) => call('library_read_lyrics_file', { path }),
  writeLyricsFile: (path: string, text: string) =>
    call('library_write_lyrics_file', { path, text }),

  enterMini: (mode: MiniModeId) => call('window_enter_mini', { mode }),
  exitMini: () => call('window_exit_mini'),
  quit: () => call('window_quit'),
  trayAvailable: () => call('tray_available'),

  load: (path: string, play = true) => call('player_load', { path, play }),
  play: () => call('player_play'),
  pause: () => call('player_pause'),
  toggle: () => call('player_toggle'),
  stop: () => call('player_stop'),
  seek: (seconds: number) => call('player_seek', { seconds }),
  setVolume: (volume: number) => call('player_set_volume', { volume }),
  snapshot: () => call('player_snapshot'),

  queueState: () => call('queue_state'),
  queuePlayList: (source: string, items: QueueItem[], index: number, alreadyShuffled?: boolean) =>
    call('queue_play_list', { source, items, index, already_shuffled: alreadyShuffled }),
  queuePlayAt: (index: number) => call('queue_play_at', { index }),
  queueNext: () => call('queue_next'),
  queuePrevious: () => call('queue_previous'),
  queueSetList: (source: string, items: QueueItem[]) => call('queue_set_list', { source, items }),
  queueEnqueue: (items: QueueItem[]) => call('queue_enqueue', { items }),
  queueRemove: (index: number) => call('queue_remove', { index }),
  queueMove: (from: number, to: number) => call('queue_move', { from, to }),
  queueClear: () => call('queue_clear'),
  queueSetRepeat: (repeat: 'off' | 'all' | 'one') => call('queue_set_repeat', { repeat }),
  queueSetShuffle: (shuffle: boolean) => call('queue_set_shuffle', { shuffle }),

  playlistList: () => call('playlist_list'),
  playlistCreate: (name: string, items: QueueItem[]) => call('playlist_create', { name, items }),
  playlistTracks: (id: number) => call('playlist_tracks', { id }),
  playlistArtworks: (id: number, limit?: number) =>
    call('playlist_artworks', { id, limit }),
  playlistAdd: (id: number, items: QueueItem[]) => call('playlist_add', { id, items }),
  playlistRemoveTrack: (id: number, position: number) =>
    call('playlist_remove_track', { id, position }),
  playlistMoveTrack: (id: number, from: number, to: number) =>
    call('playlist_move_track', { id, from, to }),
  playlistSortTracks: (id: number, sort: PlaylistSortKey, desc = false) =>
    call('playlist_sort_tracks', { id, sort, desc }),
  playlistDelete: (id: number) => call('playlist_delete', { id }),
  playlistPlay: (id: number, index?: number) => call('playlist_play', { id, index }),
  playlistImportFile: (path: string) => call('playlist_import_file', { path }),
  playlistExport: (id: number, path: string) => call('playlist_export', { id, path }),
  queueExport: (path: string) => call('queue_export', { path }),

  recentList: () => call('recent_list'),
  recentClear: () => call('recent_clear'),

  listFolder: (path: string) => call('list_folder', { path }),
  folderPlaces: () => call('list_folder_places'),
  pickFolder: (start?: string | null) => call('pick_folder', { start }),
  pickFile: (start?: string | null) => call('pick_file', { start }),
  pickSaveFile: (name: string) => call('pick_save_file', { name }),
  pickImageFile: (start?: string | null) => call('pick_image_file', { start }),
  pickLyricsFile: (start?: string | null) => call('pick_lyrics_file', { start }),
  folderPickerAvailable: () => call('folder_picker_available'),
  filePickerAvailable: () => call('file_picker_available'),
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
  years: () => call('library_years'),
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
  tracksByPaths: (paths: string[]) => call('library_tracks_by_paths', { paths }),
  trackTags: (path: string) => call('library_track_tags', { path }),
  updateTags: (path: string, edits: TrackTagEdits) =>
    call('library_update_tags', { path, edits }),
  folderTracks: (folder: string, limit?: number) =>
    call('library_folder_tracks', { folder, limit }),
  folderIndexed: (folder: string) => call('library_folder_indexed', { folder }),
  searchLibrary: (query: string, limit?: number) => call('library_search', { query, limit }),
  artworkPath: (key: string, large?: boolean) => call('library_artwork_path', { key, large }),
  previewArtworkImage: (path: string) => call('library_preview_artwork', { path }),
  autoArtwork: (path: string) => call('library_auto_artwork', { path }),
  libraryDuplicates: () => call('library_duplicates'),
  deleteDuplicateTracks: (paths: string[], permanent = false) =>
    call('library_delete_duplicate_tracks', { paths, permanent }),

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

/** Name of the event saying what is being saved. Sent at most four times a
 *  second, and not at all while nothing changes. */
export const DOWNLOADS_STATE_EVENT = 'downloads:state';

/** Name of the event telling the mini window which size it is now. */
export const MINI_MODE_EVENT = 'window:mini-mode';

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

/** Subscribe to what is being saved. Once, at the shell level, like
 *  {@link onPlayerState}. */
export async function onDownloadsState(
  handler: (state: DownloadsState) => void
): Promise<Unlisten> {
  if (!inTauri) return () => {};
  const { listen } = await import('@tauri-apps/api/event');
  return listen<DownloadsState>(DOWNLOADS_STATE_EVENT, (e) => handler(e.payload));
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
