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
 * Two renditions exist per key: the 320px thumbnail browse screens use, and
 * a 720px rendition for the player, whose hero cover is far larger than a
 * tile. They are memoized separately — a key's small answer must never
 * stand in for its large one — and the player paints the small rendition
 * first and swaps up when the large one lands (`Artwork.svelte`).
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
 * Bumped by `forgetArtwork`.
 *
 * Clearing the maps is not enough on its own: a request already in flight
 * still holds its `.then`, and when it lands it would write its pre-scan
 * answer straight back into `resolved` — resurrecting exactly what the
 * forget was meant to drop. Capturing the epoch at request time and
 * comparing on arrival is what makes the clear stick.
 */
let epoch = 0;

/** Memo slot for one rendition of one key. The two renditions resolve to
 * different files, so they never share an answer. */
function memoKey(key: string, large: boolean): string {
  return large ? `l:${key}` : `s:${key}`;
}

/**
 * The URL for a key if it is already known, without starting a request.
 *
 * `undefined` means "not asked yet" and is deliberately distinct from `null`,
 * which means "asked, and the cache has no file for it" — a tile that got
 * `null` must stop asking and draw its fallback.
 */
export function knownArtworkUrl(key: string, large = false): string | null | undefined {
  return resolved.get(memoKey(key, large));
}

/** Resolve a key, reusing a cached answer or an in-flight request. */
export function artworkUrl(key: string, large = false): Promise<string | null> {
  const slot = memoKey(key, large);
  const already = resolved.get(slot);
  if (already !== undefined) return Promise.resolve(already);

  const inFlight = pending.get(slot);
  if (inFlight) return inFlight;

  const myEpoch = epoch;
  let request: Promise<string | null>;
  request = fetchUrl(key, large)
    .then((url) => {
      // A forget during flight owns the memo now; this answer predates it.
      // A large request that fell back to the 320px thumb (backend serves
      // it when no `_720` file exists yet, e.g. a library indexed before
      // the rendition landed) must not be memoized as the large answer:
      // the backfill rescan writes the real file later, and a memoized
      // fallback would keep serving the thumbnail until the app restarts.
      const fellBack = large && url !== null && !url.includes('_720');
      if (epoch === myEpoch && !fellBack) resolved.set(slot, url);
      return url;
    })
    .finally(() => {
      // Identity, not just the slot: a newer request may already have
      // replaced this one in `pending`.
      if (pending.get(slot) === request) pending.delete(slot);
    });

  pending.set(slot, request);
  return request;
}

/**
 * Resolve a key and decode the image into the browser's cache, without
 * putting it on screen.
 *
 * Resolving alone does not decode: the first `<img>` to use the URL still
 * pays the decode. The player's neighbours and the now-playing cover are
 * warmed this way so a drag or an open finds the bitmap ready instead of
 * a placeholder fading in mid-gesture.
 */
export function preloadArtwork(key: string | null, large = false): void {
  if (!key) return;
  void artworkUrl(key, large).then((url) => {
    if (!url) return;
    const img = new Image();
    img.decoding = 'async';
    img.src = url;
  });
}

/** Most pictures asked of a source at once. It is a free and shared service,
 *  and a screen of tiles would otherwise be a burst of thirty requests. */
const STREAM_COVERS_AT_ONCE = 4;

/** Thumbnail keys of streamed albums and artists, by their stream key. */
const streamCovers = new Map<string, string | null>();
/** Questions on their way, so a banner and a tile showing one album ask once. */
const askedCovers = new Map<string, Promise<string | null>>();
const waiting: (() => void)[] = [];
let asking = 0;

/** The cover of something streamed, if known: `null` for one that has none and
 *  `undefined` for one nobody has asked about. */
export function knownStreamCover(key: string): string | null | undefined {
  return streamCovers.get(key);
}

/**
 * Find the picture of a streamed album or artist, taking turns with others.
 *
 * `signal` gives up the place in the queue: a list that is scrolled past fast
 * should fetch what is on screen, not everything that went by. A failure is
 * not remembered, so the next tile to want the picture asks again.
 */
export async function streamCover(
  key: string,
  fallback: string | null,
  signal?: AbortSignal
): Promise<string | null> {
  const asked = askedCovers.get(key);
  if (asked) return asked.catch(() => null);
  if (asking >= STREAM_COVERS_AT_ONCE) {
    // Whoever finishes hands over the place, so the count stays as it is.
    await new Promise<void>((go) => waiting.push(go));
  } else {
    asking += 1;
  }
  try {
    const known = streamCovers.get(key);
    if (known !== undefined) return known;
    if (signal?.aborted) return null;
    const myEpoch = epoch;
    let request = askedCovers.get(key);
    if (!request) {
      request = ipc.streamThumbnail(key, fallback).finally(() => askedCovers.delete(key));
      askedCovers.set(key, request);
    }
    const id = await request;
    if (epoch === myEpoch) streamCovers.set(key, id);
    return id;
  } catch (e) {
    // Offline, or asked to slow down. The page says so; a tile need not.
    if (!(e instanceof IpcUnavailableError)) console.debug('stream_thumbnail failed', e);
    return null;
  } finally {
    const next = waiting.shift();
    if (next) next();
    else asking -= 1;
  }
}

async function fetchUrl(key: string, large: boolean): Promise<string | null> {
  try {
    const path = await ipc.artworkPath(key, large);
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
  epoch += 1;
  resolved.clear();
  pending.clear();
  streamCovers.clear();
}
