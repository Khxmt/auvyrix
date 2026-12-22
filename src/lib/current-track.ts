import type { QueueItem } from './ipc';

/** The engine's current track as a playlist row.
 *
 *  The engine snapshot is the track's identity (path, title, artist,
 *  duration); the queue row is consulted only when it names the same file,
 *  for the cover key the snapshot does not carry and as a duration fallback.
 *  `libraryArtworkId` is the library's row for the playing path, already
 *  resolved by the caller from `library.nowPlaying`, and is the cover
 *  fallback for files the queue did not supply. */
export function playableCurrent(
  track: { path: string; title: string; artist: string; duration: number },
  libraryArtworkId: string | null,
  listed: QueueItem | null | undefined,
  libraryArtist?: string
): QueueItem {
  const matching =
    listed && listed.path.toLowerCase() === track.path.toLowerCase() ? listed : null;
  return {
    path: track.path,
    title: track.title,
    subtitle: track.artist || libraryArtist || matching?.subtitle || '',
    artwork_id: matching?.artwork_id ?? libraryArtworkId,
    duration: track.duration > 0 ? track.duration : (matching?.duration ?? 0)
  };
}
