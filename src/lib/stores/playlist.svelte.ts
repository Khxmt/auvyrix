/** The play queue, as the webview mirrors it.
 *
 *  The queue itself lives in Rust (`src-tauri/src/queue.rs`), behind one
 *  mutex every surface can reach: the main window, the mini player, the tray
 *  menu, and the state pump that notices a track ending. This store holds a
 *  copy for rendering and nothing else — every field here is written by
 *  [`apply`] from a `QueueSnapshot` a command returned, or by [`refresh`]
 *  after an engine-driven change (a gapless advance, a loop) that no click
 *  caused. What plays next is never computed here, which is the whole point:
 *  computing it here is what used to strand the mini player and the tray
 *  relaying arrows to whichever window happened to be playing.
 *
 *  The public shape is the stand-in's, deliberately: `items`, `index`,
 *  `source`, `repeat`, `shuffle`, the transport methods. The views that
 *  play from a list — an album, a folder, search hits — still call
 *  `playList` and mean it; it now goes to Rust and comes back as a snapshot.
 *
 *  Outside Tauri (a plain browser) there is no queue to mirror and no
 *  engine to play through. `playList` then keeps a local copy so the UI
 *  still renders the list that was clicked — presentation only, the same
 *  rule the rest of the frontend follows. */

import { t } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError, type LibraryTrack, type QueueItem, type QueueSnapshot } from '../ipc';
import type { RepeatMode } from './player.svelte';

/** How many tracks a library-wide shuffle pulls. The bridge caps a page at
 *  2000 rows anyway, and 2000 tracks is several days of music — long enough
 *  that reaching the end of one is not a thing that happens in a sitting. */
const LIBRARY_SHUFFLE_ROWS = 2000;

/** One playable row. The queue's own item type, re-exported under the name
 *  the views already use. */
export type PlaylistItem = QueueItem;

/** What a repeat mode is called, on its button and in its toast. */
export function repeatLabel(mode: RepeatMode): string {
  return mode === 'one'
    ? t('repeat.song')
    : mode === 'all'
      ? t('repeat.category')
      : t('repeat.off');
}

/** A scanned track as a playable row. */
export function itemOfTrack(track: LibraryTrack): PlaylistItem {
  return {
    path: track.path,
    title: track.title,
    subtitle: track.artist,
    artwork_id: track.artwork_id,
    duration: track.duration
  };
}

/** Run a queue command and mirror its answer. Real failures are logged; the
 *  one that means "no Tauri here" is swallowed, like everywhere else. Settles
 *  once the mirror is up to date, and never rejects. */
function run(
  what: string,
  promise: Promise<QueueSnapshot>,
  store: PlaylistState
): Promise<void> {
  return promise
    .then((snapshot) => store.apply(snapshot))
    .catch((e) => {
      if (!(e instanceof IpcUnavailableError)) console.error(`${what} failed`, e);
    });
}

class PlaylistState {
  /** Tracks in play order, as Rust holds them. */
  items = $state<PlaylistItem[]>([]);
  /** Play position of the playing track, or -1. */
  index = $state(-1);
  /** Where the queue came from — a folder path, an album name, a playlist
   *  name — shown as the list heading. */
  source = $state<string | null>(null);

  /** `'all'` loops the queue, `'one'` loops the current track. Persisted
   *  Rust-side (the `playback` settings section); this is a mirror. */
  repeat = $state<RepeatMode>('off');

  /** Whether the queue plays in a shuffled order. */
  shuffle = $state(false);

  readonly hasNext = $derived(this.step(1) >= 0);
  readonly hasPrevious = $derived(this.step(-1) >= 0);
  readonly current = $derived(this.index >= 0 ? (this.items[this.index] ?? null) : null);
  /** The rows either side of the current one, for the player's art pager. */
  readonly nextItem = $derived(this.items[this.step(1)] ?? null);
  readonly previousItem = $derived(this.items[this.step(-1)] ?? null);

  /** The position `delta` steps away, wrapping under repeat-all, or -1.
   *  Purely a reading of the mirror — Rust's queue steps the same way, and
   *  the art pager only needs to know what Rust will do next. */
  step(delta: number): number {
    const count = this.items.length;
    if (this.index < 0 || count === 0) return -1;
    const target = this.index + delta;
    if (target >= 0 && target < count) return target;
    if (this.repeat !== 'all') return -1;
    return ((target % count) + count) % count;
  }

  /** Replace the mirror with a queue snapshot from Rust. The only writer. */
  apply(snapshot: QueueSnapshot) {
    this.items = snapshot.items;
    this.index = snapshot.index;
    this.source = snapshot.source;
    this.repeat = snapshot.repeat;
    this.shuffle = snapshot.shuffle;
  }

  /** Re-read the queue from Rust. Called when the engine changed track
   *  without a click — a gapless boundary, a crossfade, a loop — which the
   *  state pump has already applied Rust-side before emitting the event
   *  that reaches us. */
  refresh() {
    ipc
      .queueState()
      .then((snapshot) => this.apply(snapshot))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('queue_state failed', e);
      });
  }

  /** Refresh the copied display fields of every row naming `path`, after a
   *  tag edit. The queue rows were copied from the file when the list was
   *  played, so without this the player keeps painting the old title and
   *  cover for a file whose tags were just rewritten under it. */
  retitle(path: string, title: string, subtitle: string, artworkId: string | null) {
    run(
      'queue_update_item',
      ipc.queueUpdateItem(path, title, subtitle, artworkId),
      this
    );
  }

  /** Replace the queue without disturbing playback. */
  setItems(source: string, items: PlaylistItem[]) {
    run('queue_set_list', ipc.queueSetList(source, items), this);
  }

  playAt(index: number) {
    run('queue_play_at', ipc.queuePlayAt(index), this);
  }

  playPath(path: string) {
    const at = this.items.findIndex((e) => e.path === path);
    if (at >= 0) this.playAt(at);
  }

  /** Replace the queue and start it at `index` — what clicking a track in a
   *  list does. With shuffle on, Rust still plays the clicked row. */
  playList(source: string, items: PlaylistItem[], index = 0) {
    if (items.length === 0) return;
    ipc
      .queuePlayList(source, items, index)
      .then((snapshot) => this.apply(snapshot))
      .catch((e) => {
        if (e instanceof IpcUnavailableError) {
          // No backend to play through: keep the clicked list on screen so
          // a browser run still shows what was clicked.
          this.source = source;
          this.items = items;
          this.index = index;
        } else {
          console.error('queue_play_list failed', e);
        }
      });
  }

  next() {
    run('queue_next', ipc.queueNext(), this);
  }

  /** Previous track — or the current one restarted, a few seconds in. The
   *  restart rule lives in Rust now (`commands::queue_step`), next to the
   *  engine position it reads, so the tray and the mini player restart
   *  exactly like the bar does. */
  previous() {
    run('queue_previous', ipc.queuePrevious(), this);
  }

  setRepeat(mode: RepeatMode) {
    return run('queue_set_repeat', ipc.queueSetRepeat(mode), this);
  }

  setShuffle(on: boolean) {
    return run('queue_set_shuffle', ipc.queueSetShuffle(on), this);
  }

  /** Replace the queue with a random run drawn from the whole library and
   *  play it — "shuffle category". The run arrives shuffled by SQLite;
   *  Rust records shuffle as on with nothing to restore, so turning it off
   *  afterwards leaves this list as it arrived. The outcome comes back so
   *  the control that asked can say what happened rather than guess. */
  async shuffleLibrary(): Promise<'ok' | 'empty' | 'failed' | 'unavailable'> {
    try {
      const rows = await ipc.randomTracks(LIBRARY_SHUFFLE_ROWS);
      if (rows.length === 0) return 'empty';
      this.apply(await ipc.queuePlayList(t('shuffle.library'), rows.map(itemOfTrack), 0, true));
      return 'ok';
    } catch (e) {
      if (e instanceof IpcUnavailableError) return 'unavailable';
      console.error('library shuffle failed', e);
      return 'failed';
    }
  }

  /** Append tracks to the end of the queue. */
  enqueue(items: PlaylistItem[]) {
    run('queue_enqueue', ipc.queueEnqueue(items), this);
  }

  /** Remove the track at a play position. Removing the playing track
   *  leaves it playing, untracked. */
  removeAt(index: number) {
    run('queue_remove', ipc.queueRemove(index), this);
  }

  /** Move a track to a new play position. */
  move(from: number, to: number) {
    run('queue_move', ipc.queueMove(from, to), this);
  }

  /** Empty the queue. Playback continues, untracked. */
  clear() {
    run('queue_clear', ipc.queueClear(), this);
  }
}

export const playlist = new PlaylistState();
