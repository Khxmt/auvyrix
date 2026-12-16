/**
 * Thumbnail cache keys resolved to URLs the webview can load.
 *
 * The library hands out an `artwork_id`: a 16-character hex key naming a file
 * in the Rust side's thumbnail cache. Turning one into something an `<img>`
 * can use costs an IPC round trip, because the Rust side — not the page —
 * decides where that cache lives and whether the file is really there.
 *
 * An album grid asks for the same handful of keys over and over as rows
 * recycle through the viewport, so every answer is memoized and every
 * in-flight request is shared. Without that, a fast scroll through a 5000-tile
 * grid would issue thousands of duplicate round trips and the grid would
 * stutter waiting on the bridge.
 *
 * Nothing here is evicted. A resolved key costs two short strings, the cache
 * tops out at the number of distinct covers in the library, and a player that
 * has been open long enough to browse all of them has bigger allocations.
 */
import { ipc, IpcUnavailableError } from './ipc';

/** Resolved keys. A `null` value means "asked, and there is no file". */
const resolved = new Map<string, string | null>();

/** Requests in flight, so n cells asking for one key make one call. */
const pending = new Map<string, Promise<string | null>>();

/**
 * The URL for a key if it is already known, without starting a request.
 *
 * `undefined` means "not asked yet" and is deliberately distinct from `null`,
 * which means "asked, and the cache has no file for it" — a tile that got
 * `null` must stop asking and draw its fallback.
 */
export function knownArtworkUrl(key: string): string | null | undefined {
  return resolved.get(key);
}

/** Resolve a key, reusing a cached answer or an in-flight request. */
export function artworkUrl(key: string): Promise<string | null> {
  const already = resolved.get(key);
  if (already !== undefined) return Promise.resolve(already);

  const inFlight = pending.get(key);
  if (inFlight) return inFlight;

  const request = fetchUrl(key)
    .then((url) => {
      resolved.set(key, url);
      return url;
    })
    .finally(() => pending.delete(key));

  pending.set(key, request);
  return request;
}

async function fetchUrl(key: string): Promise<string | null> {
  try {
    const path = await ipc.artworkPath(key);
    if (path === null) return null;
    // The asset protocol is the only way the webview may read a local file,
    // and its scope is granted per directory by the Rust side — see
    // `grant_asset_access` in src-tauri/src/lib.rs.
    const { convertFileSrc } = await import('@tauri-apps/api/core');
    return convertFileSrc(path);
  } catch (e) {
    if (!(e instanceof IpcUnavailableError)) console.error('library_artwork_path failed', e);
    return null;
  }
}

/**
 * Forget every resolved key.
 *
 * Called after a rescan: re-tagging a file changes its key, and a removed
 * folder takes its thumbnails with it, so answers from before a scan can name
 * files that no longer exist.
 */
export function forgetArtwork() {
  resolved.clear();
}
