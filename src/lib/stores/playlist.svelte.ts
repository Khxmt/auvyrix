/** What plays next.
 *
 *  A deliberately small stand-in: whatever list the user last played from —
 *  a folder, an album, an artist, a genre, a set of search hits — plus an
 *  index. It gives next, previous, and auto-advance at the end of a track,
 *  which is the minimum needed to actually listen to a record.
 *
 *  This is **not** the queue. Phase 6 brings the real one — an explicit queue
 *  the user edits, modes that survive a change of list, and m3u/pls import and
 *  export — and replaces this file rather than extending it.
 *
 *  Shuffle and repeat were held back from here originally and are now in,
 *  because a player without them is awkward to actually listen to. They act on
 *  this stand-in list and nothing wider: they are session state, reset on
 *  restart (persisting them needs a `settings.rs` field and a settings-schema
 *  bump, which is its own change), and "category" means the list that is
 *  playing rather than a saved collection.
 *
 *  Phase 4 widened the item type: every screen that plays something — an
 *  album, an artist, a genre, a folder, a set of search hits — reduces its
 *  rows to a path, a label and a thumbnail key, so one list serves all of them
 *  and the player's art pager can show the covers either side of the current
 *  track. Nothing else about the shape changed. */

import { ipc, IpcUnavailableError, type LibraryTrack } from '../ipc';
import { player, type RepeatMode } from './player.svelte';

/** How many tracks a library-wide shuffle pulls. The bridge caps a page at
 *  2000 rows anyway, and 2000 tracks is several days of music — long enough
 *  that reaching the end of one is not a thing that happens in a sitting. */
const LIBRARY_SHUFFLE_ROWS = 2000;

/** One playable row, from wherever it came.
 *
 *  `subtitle` is the artist where the library has one and empty where it does
 *  not; `artworkId` is a thumbnail cache key, null for a file the scanner has
 *  never seen. `duration` is seconds, 0 when it is not known without
 *  decoding. */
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

/**
 * A new array holding the same rows in a random order, with the row at
 * `anchor` left exactly where it is.
 *
 * Fisher–Yates over the other positions. The anchor exists so turning shuffle
 * on mid-track does not move the track that is playing: the index keeps
 * pointing at it, and only what comes next changes. Pass -1 to shuffle
 * everything, which is what a list arriving fresh wants.
 */
function shuffledAround(items: PlaylistItem[], anchor: number): PlaylistItem[] {
  const out = [...items];
  // Positions that may move: every index except the anchor.
  const movable: number[] = [];
  for (let i = 0; i < out.length; i++) if (i !== anchor) movable.push(i);

  for (let i = movable.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    const a = movable[i] as number;
    const b = movable[j] as number;
    const tmp = out[a] as PlaylistItem;
    out[a] = out[b] as PlaylistItem;
    out[b] = tmp;
  }
  return out;
}

class PlaylistState {
  /** Tracks in the order the list gave them. */
  items = $state<PlaylistItem[]>([]);
  /** Index of the playing track, or -1 when it came from somewhere else. */
  index = $state(-1);
  /** Where these came from — a folder path or an album name — shown as the
   *  list heading and as the fallback subtitle for an untagged file. */
  source = $state<string | null>(null);

  /** `'all'` is "repeat this category" — loop the list that is playing.
   *  `'one'` loops the current track. */
  repeat = $state<RepeatMode>('off');

  /** Whether the list is being played in a random order. */
  shuffle = $state(false);

  /** The order `items` had before it was shuffled, so turning shuffle off puts
   *  it back. Null when there is nothing to restore — which is the case after
   *  a library-wide shuffle, because that list was never in another order.
   *  Plain field: nothing renders it. */
  private unshuffled: PlaylistItem[] | null = null;

  /** Path last handed to the engine as the gapless hint. Plain field, not
   *  `$state`: it is bookkeeping for the IPC call, nothing renders it. */
  private armedNext: string | null = null;

  /** Under repeat-all the ends join up, so the transport keeps both arrows
   *  live: greying Next out on the last track of a looping list would say the
   *  loop does not exist. */
  readonly hasNext = $derived(this.step(1) >= 0);
  readonly hasPrevious = $derived(this.step(-1) >= 0);
  readonly current = $derived(this.index >= 0 ? (this.items[this.index] ?? null) : null);
  /** The rows either side of the current one, for the player's art pager. */
  readonly nextItem = $derived(this.items[this.step(1)] ?? null);
  readonly previousItem = $derived(this.items[this.step(-1)] ?? null);

  /** The index `delta` steps away, wrapping under repeat-all, or -1 when
   *  there is nothing there. One place so next, previous, the gapless hint
   *  and the art pager cannot disagree about where the list ends. */
  step(delta: number): number {
    const count = this.items.length;
    if (this.index < 0 || count === 0) return -1;
    const target = this.index + delta;
    if (target >= 0 && target < count) return target;
    if (this.repeat !== 'all') return -1;
    return ((target % count) + count) % count;
  }

  /** Replace the list without disturbing playback. The index is re-pointed at
   *  the playing track if it is still present, so reloading a folder does not
   *  make next and previous jump somewhere unrelated. */
  setItems(source: string, items: PlaylistItem[]) {
    this.source = source;
    // A list arriving while shuffle is on is shuffled, so the mode means the
    // same thing for the next list as it did for this one. The incoming order
    // is what "off" restores.
    this.unshuffled = this.shuffle ? [...items] : null;
    this.items = this.shuffle ? shuffledAround(items, -1) : items;

    const playing = player.track?.path;
    this.index = playing ? this.items.findIndex((e) => e.path === playing) : -1;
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

    // With shuffle on, the row the user clicked is still the row that plays —
    // it moves to the front and the rest are randomised behind it. Clicking a
    // track and hearing a different one is the shuffle behaving like a bug.
    //
    // To the front, rather than left wherever the permutation put it: a row
    // that landed four fifths of the way down a shuffled album would leave
    // only the last fifth to play before the list ran out.
    let start = index;
    if (this.shuffle) {
      this.unshuffled = [...items];
      const chosen = items[index];
      if (chosen) {
        const rest = items.filter((_, i) => i !== index);
        this.items = [chosen, ...shuffledAround(rest, -1)];
        start = 0;
      } else {
        this.items = shuffledAround(items, -1);
        start = 0;
      }
    } else {
      this.unshuffled = null;
      this.items = items;
    }

    this.index = -1;
    this.armedNext = null;
    this.playAt(start);
  }

  next() {
    const target = this.step(1);
    if (target >= 0) this.playAt(target);
  }

  /** Previous track, or restart the current one if we are past the first few
   *  seconds — the behaviour every transport control has had for decades.
   *  The restart rule comes first, ahead of any wrap: pressing Previous three
   *  seconds into the first track of a looping list means "start this again",
   *  not "jump to the end of the album". */
  previous() {
    if (player.position > 3) {
      player.seekTo(0);
      return;
    }
    const target = this.step(-1);
    if (target >= 0) this.playAt(target);
  }

  /** Set the repeat mode.
   *
   *  Re-arms the gapless hint, because the mode decides what — if anything —
   *  follows the current track: switching to repeat-all at the end of a list
   *  has to arm the wrap, and switching to repeat-one has to clear a hint
   *  that is no longer what plays next. */
  setRepeat(mode: RepeatMode) {
    this.repeat = mode;
    this.armNext();
  }

  /** Turn shuffle on or off over the list that is playing.
   *
   *  The playing track stays exactly where it is and the rest are permuted
   *  around it, so turning shuffle on does not interrupt what you are
   *  listening to. Turning it off restores the order the list arrived in —
   *  unless it arrived from [`shuffleLibrary`], which had no other order. */
  setShuffle(on: boolean) {
    if (on === this.shuffle) return;
    this.shuffle = on;

    if (on) {
      this.unshuffled = [...this.items];
      this.items = shuffledAround(this.items, this.index);
    } else if (this.unshuffled) {
      // Read before the list is replaced: `current` is the index into whatever
      // `items` currently holds, so asking after the swap would name whichever
      // track the *restored* order happens to have at the old position.
      const playing = player.track?.path ?? this.current?.path;
      this.items = this.unshuffled;
      this.unshuffled = null;
      // Re-point at the playing track rather than keeping the index: it is a
      // position in a list that no longer exists in that order.
      this.index = playing ? this.items.findIndex((e) => e.path === playing) : -1;
    }
    this.armNext();
  }

  /** Replace the list with a random run drawn from the whole library and play
   *  it — "shuffle category".
   *
   *  The run is fetched already shuffled by SQLite, so there is no original
   *  order to go back to. Turning shuffle off afterwards therefore means "do
   *  not shuffle the next list I play", not "put this one back in order". */
  async shuffleLibrary() {
    try {
      const rows = await ipc.randomTracks(LIBRARY_SHUFFLE_ROWS);
      if (rows.length === 0) return;

      // Off across the call, so `playList` takes SQLite's order as given: it
      // is already random, and permuting it a second time would buy nothing.
      this.shuffle = false;
      this.playList('Library shuffle', rows.map(itemOfTrack), 0);
      // On afterwards, with nothing to restore — this list never had another
      // order, so turning shuffle off later cannot put it back.
      this.shuffle = true;
      this.unshuffled = null;
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) console.error('library_random_tracks failed', e);
    }
  }

  /** Called when the engine reports a track ran out on its own.
   *
   *  Only reached when the engine did *not* make the transition itself: a
   *  gapless or format-switching advance keeps playing and reports the new
   *  track, which `syncToEngine` picks up instead. */
  advanceAfterEnd() {
    // Repeat-one loops here rather than through the engine's gapless hint,
    // because `set_next` refuses to arm the file already playing — looping one
    // file would need the open decoder rewound, not a second decoder opened.
    // So the track ends, stops, and is reloaded: there is a short gap at the
    // loop point. Repeat-all has no such gap, because the track it wraps to is
    // a different file and the hint arms normally.
    if (this.repeat === 'one' && this.current) {
      this.armedNext = null;
      player.load(this.current.path);
      return;
    }

    const target = this.step(1);
    if (target >= 0) {
      this.playAt(target);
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
    // Nothing is armed under repeat-one: the engine rejects the current path,
    // and a hint left over from before the mode changed would pre-open a file
    // that is no longer what plays next.
    const next =
      this.repeat === 'one' ? null : (this.items[this.step(1)]?.path ?? null);
    if (next === this.armedNext) return;
    this.armedNext = next;
    player.setNext(next);
  }
}

export const playlist = new PlaylistState();
