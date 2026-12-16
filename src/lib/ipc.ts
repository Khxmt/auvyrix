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

/** The appearance axes, as the Rust side stores them. */
export interface UiSettings {
  skin: SkinId;
  theme: ThemeId;
  density: DensityId;
  motion: MotionId;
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

/** Live scan counters. `files_total` is what the walk found; `files_seen` is
 *  how far the tag reads have got, so the two together give "n of m". A scan
 *  that re-reads nothing still reports every file as seen. */
export interface ScanProgress {
  running: boolean;
  files_seen: number;
  files_total: number;
  tracks_written: number;
  tracks_removed: number;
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
  disc_no: number | null;
  duration: number;
  sample_rate: number;
  bit_depth: number;
  channels: number;
  codec: string;
  artwork_id: string | null;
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

/** Root of the settings file. `version` is the schema version, for migration. */
export interface Settings {
  version: number;
  ui: UiSettings;
  audio: AudioSettings;
  library: LibrarySettings;
}

/** Playback state as reported by the engine. Never inferred in the UI. */
export type PlayState = 'stopped' | 'playing' | 'paused' | 'buffering';

/** The loaded track. `artist` and `album` are blank until phase 3 reads tags;
 *  they are empty rather than guessed from the file path. */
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
  track: TrackSnapshot | null;
}

export interface FolderEntry {
  path: string;
  /** File name without its extension — the phase 1 stand-in for a title. */
  name: string;
  extension: string;
  size_bytes: number;
}

export interface FolderListing {
  path: string;
  entries: FolderEntry[];
  /** True when the directory held more playable files than the listing cap. */
  truncated: boolean;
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
  set_ui_settings: { args: { ui: UiSettings }; returns: void };
  set_audio_settings: { args: { audio: AudioSettings }; returns: void };
  set_last_folder: { args: { path: string }; returns: void };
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
  list_output_devices: { args: void; returns: DeviceInfo[] };

  library_stats: { args: void; returns: LibraryStats };
  library_scan: { args: void; returns: void };
  library_scan_progress: { args: void; returns: ScanProgress };
  library_cancel_scan: { args: void; returns: void };
  library_add_folder: { args: { path: string }; returns: string[] };
  library_remove_folder: { args: { path: string }; returns: string[] };
  library_albums: { args: { limit?: number; offset?: number }; returns: Album[] };
  library_artists: { args: { limit?: number; offset?: number }; returns: NamedGroup[] };
  library_genres: { args: { limit?: number; offset?: number }; returns: NamedGroup[] };
  library_album_tracks: { args: { album: string; artist: string }; returns: LibraryTrack[] };
  library_artist_albums: { args: { artist: string }; returns: Album[] };
  library_artist_tracks: { args: { artist: string; limit?: number }; returns: LibraryTrack[] };
  library_genre_tracks: { args: { genre: string; limit?: number }; returns: LibraryTrack[] };
  library_track: { args: { path: string }; returns: LibraryTrack | null };
  library_search: { args: { query: string; limit?: number }; returns: LibraryTrack[] };
  library_artwork_path: { args: { key: string }; returns: string | null };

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
  setAudioSettings: (audio: AudioSettings) => call('set_audio_settings', { audio }),
  setLastFolder: (path: string) => call('set_last_folder', { path }),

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
  listOutputDevices: () => call('list_output_devices'),

  libraryStats: () => call('library_stats'),
  scanLibrary: () => call('library_scan'),
  scanProgress: () => call('library_scan_progress'),
  cancelScan: () => call('library_cancel_scan'),
  addMusicFolder: (path: string) => call('library_add_folder', { path }),
  removeMusicFolder: (path: string) => call('library_remove_folder', { path }),
  albums: (limit?: number, offset?: number) => call('library_albums', { limit, offset }),
  artists: (limit?: number, offset?: number) => call('library_artists', { limit, offset }),
  genres: (limit?: number, offset?: number) => call('library_genres', { limit, offset }),
  albumTracks: (album: string, artist: string) =>
    call('library_album_tracks', { album, artist }),
  artistAlbums: (artist: string) => call('library_artist_albums', { artist }),
  artistTracks: (artist: string, limit?: number) =>
    call('library_artist_tracks', { artist, limit }),
  genreTracks: (genre: string, limit?: number) => call('library_genre_tracks', { genre, limit }),
  libraryTrack: (path: string) => call('library_track', { path }),
  searchLibrary: (query: string, limit?: number) => call('library_search', { query, limit }),
  artworkPath: (key: string) => call('library_artwork_path', { key }),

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
