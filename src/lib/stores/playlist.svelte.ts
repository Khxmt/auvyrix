/** What plays next.
 *
 *  A deliberately small stand-in: whatever list the user last played from —
 *  a folder, an album, an artist, a genre, a set of search hits — plus an
 *  index. It gives next, previous, and auto-advance at the end of a track,
 *  which is the minimum needed to actually listen to a record.
 *
 *  This is **not** the queue. Phase 6 brings the real one — an explicit queue
 *  the user edits, shuffle and repeat that survive a change of list, and
 *  m3u/pls import and export — and replaces this file rather than extending
 *  it. Shuffle and repeat are deliberately absent here instead of being
 *  half-implemented.
 *
 *  Phase 4 widened the item type: a folder listing and a library album both
 *  reduce to a path, a label and a thumbnail key, so one list serves both and
 *  the player's art pager can show the covers either side of the current
 *  track. Nothing else about the shape changed. */

import type { FolderEntry, LibraryTrack } from '../ipc';
import { player } from './player.svelte';

/** One playable row, from wherever it came.
 *
 *  `subtitle` is the artist for a library track and empty for a folder
 *  listing, where the tags have not been read; `artworkId` is a thumbnail
 *  cache key, null for a file the scanner has never seen. `duration` is
 *  seconds, 0 when it is not known without decoding. */
export interface PlaylistItem {
  path: string;
  title: string;
  subtitle: string;
  artworkId: string | null;
  duration: number;
}

/** A scanned track as a playable row. */
export function itemOfTrack(track: LibraryTrack): PlaylistItem {
  return {
    path: track.path,
    title: track.title,
    subtitle: track.artist,
    artworkId: track.artwork_id,
    duration: track.duration
  };
}

/** A folder listing entry as a playable row. The file name stands in for a
 *  title and nothing is guessed for the rest — the Folders view reads the
 *  directory, not the database. */
export function itemOfFolderEntry(entry: FolderEntry): PlaylistItem {
  return { path: entry.path, title: entry.name, subtitle: '', artworkId: null, duration: 0 };
}

class PlaylistState {
  /** Tracks in the order the list gave them. */
  items = $state<PlaylistItem[]>([]);
  /** Index of the playing track, or -1 when it came from somewhere else. */
  index = $state(-1);
  /** Where these came from — a folder path or an album name — shown as the
   *  list heading and as the fallback subtitle for an untagged file. */
  source = $state<string | null>(null);

  /** Path last handed to the engine as the gapless hint. Plain field, not
   *  `$state`: it is bookkeeping for the IPC call, nothing renders it. */
  private armedNext: string | null = null;

  readonly hasNext = $derived(this.index >= 0 && this.index < this.items.length - 1);
  readonly hasPrevious = $derived(this.index > 0);
  readonly current = $derived(this.index >= 0 ? (this.items[this.index] ?? null) : null);
  /** The rows either side of the current one, for the player's art pager. */
  readonly nextItem = $derived(this.hasNext ? (this.items[this.index + 1] ?? null) : null);
  readonly previousItem = $derived(this.hasPrevious ? (this.items[this.index - 1] ?? null) : null);

  /** Replace the list without disturbing playback. The index is re-pointed at
   *  the playing track if it is still present, so reloading a folder does not
   *  make next and previous jump somewhere unrelated. */
  setItems(source: string, items: PlaylistItem[]) {
    this.source = source;
    this.items = items;

    const playing = player.track?.path;
    this.index = playing ? items.findIndex((e) => e.path === playing) : -1;
    this.armNext();
  }

  playAt(index: number) {
    const entry = this.items[index];
    if (!entry) return;
    this.index = index;
    // Loading clears the engine's hint, so the local record of what is armed
    // has to go with it — otherwise re-playing the current track would skip
    // re-arming and lose the gapless transition out of it.
    this.armedNext = null;
    player.load(entry.path);
    this.armNext();
  }

  playPath(path: string) {
    this.playAt(this.items.findIndex((e) => e.path === path));
  }

  /** Replace the list and start it at `index` in one step — what clicking a
   *  track in an album does, where the album becomes the list and the clicked
   *  row becomes the current track. */
  playList(source: string, items: PlaylistItem[], index = 0) {
    this.source = source;
    this.items = items;
    this.index = -1;
    this.armedNext = null;
    this.playAt(index);
  }

  next() {
    if (this.hasNext) this.playAt(this.index + 1);
  }

  /** Previous track, or restart the current one if we are past the first few
   *  seconds — the behaviour every transport control has had for decades. */
  previous() {
    if (player.position > 3) {
      player.seekTo(0);
      return;
    }
    if (this.hasPrevious) this.playAt(this.index - 1);
  }

  /** Called when the engine reports a track ran out on its own.
   *
   *  Only reached when the engine did *not* make the transition itself: a
   *  gapless or format-switching advance keeps playing and reports the new
   *  track, which `syncToEngine` picks up instead. */
  advanceAfterEnd() {
    if (this.hasNext) {
      this.playAt(this.index + 1);
    } else {
      this.index = -1;
      this.armNext();
    }
  }

  /** Re-point the index at whatever the engine says is playing, and keep the
   *  gapless hint one track ahead of it.
   *
   *  Called on every engine event because the engine advances on its own at a
   *  gapless boundary: the track changes without the playlist asking, and the
   *  index would otherwise stay on the track that already finished. */
  syncToEngine() {
    const playing = player.track?.path;
    // Cheap guard first: this runs at ~60Hz and `items` can hold thousands
    // of rows, so the scan only happens when the track actually changed.
    if (playing !== undefined && playing !== this.current?.path) {
      this.index = this.items.findIndex((e) => e.path === playing);
    }
    this.armNext();
  }

  /** Tell the engine which file follows, so it can pre-open the decoder before
   *  the boundary arrives. Sent only on change: the engine keeps the hint, and
   *  re-sending it every event would reopen the decoder 60 times a second. */
  private armNext() {
    const next = (this.index >= 0 ? this.items[this.index + 1]?.path : undefined) ?? null;
    if (next === this.armedNext) return;
    this.armedNext = next;
    player.setNext(next);
  }
}

export const playlist = new PlaylistState();
