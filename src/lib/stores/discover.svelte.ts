/** The Discover page: its shelves, a search, and the album that is open.
 *
 *  Kept outside the view so that leaving the page and coming back finds it as
 *  it was. Nothing is asked of a source until the page is opened. */

import { t } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError } from '../ipc';
import type {
  RecentTrack,
  ShelfId,
  SourceId,
  StreamAlbum,
  StreamItem,
  StreamTrack
} from '../ipc';
import { knownStreamCover, streamCover } from '../artwork';
import { jamendo } from './jamendo.svelte';
import { playlist, type PlaylistItem } from './playlist.svelte';

/** Pause after the last keystroke before a search is sent. The service is free
 *  and shared, and a request a letter is how to be asked to slow down. */
const DEBOUNCE_MS = 500;

/** Shelves are asked for again after this long. The Rust side remembers the
 *  answers for as long, so asking sooner would change nothing. */
const SHELF_LIFE_MS = 60 * 60 * 1000;

/** In the order they are on the page, which is the order they are asked for,
 *  two at a time. */
const SHELVES: ShelfId[] = ['today', 'trending', 'artists', 'netlabels', 'fresh'];
/** After those, for a listener with an ID there. */
const JAMENDO_SHELVES: ShelfId[] = ['popular', 'newest'];
const SHELVES_AT_ONCE = 2;

/** Tiles of what was streamed lately. */
const RECENT_TILES = 18;

/** Longest that Play waits for a cover that is still on its way. */
const COVER_WAIT_MS = 600;

interface Shelf {
  items: StreamItem[];
  loading: boolean;
  /** The day `items` are for, and when they came. */
  day: string;
  at: number;
}

const emptyShelf = (): Shelf => ({ items: [], loading: false, day: '', at: 0 });

const shelfSource = (id: ShelfId): SourceId =>
  JAMENDO_SHELVES.includes(id) ? 'jamendo' : 'archive';

/** The album a streamed track belongs to, `archive/<id>`, or null for a file. */
export function itemKeyOf(path: string): string | null {
  return /^stream:((?:archive|jamendo)\/[^/]+)\//.exec(path)?.[1] ?? null;
}

function reason(e: unknown): string {
  if (e instanceof IpcUnavailableError) return t('discover.needsApp');
  return typeof e === 'string' ? e : t('common.wentWrong');
}

class DiscoverState {
  shelves = $state<Record<ShelfId, Shelf>>({
    today: emptyShelf(),
    trending: emptyShelf(),
    netlabels: emptyShelf(),
    fresh: emptyShelf(),
    artists: emptyShelf(),
    popular: emptyShelf(),
    newest: emptyShelf()
  });
  homeError = $state<string | null>(null);
  /** Whose answer `homeError` is. */
  homeErrorSource = $state<SourceId>('archive');
  /** Streamed tracks played lately, newest first. */
  recent = $state.raw<RecentTrack[]>([]);
  /** Where the home page was scrolled to, for coming back to it. */
  homeScroll = 0;

  /** Where a search is sent. One place at a time: two would mix two orders of
   *  relevance, and cost a request nobody asked for. */
  source = $state<SourceId>('archive');
  query = $state('');
  results = $state.raw<StreamItem[]>([]);
  /** Null when the source does not say. */
  total = $state<number | null>(0);
  searching = $state(false);
  error = $state<string | null>(null);
  /** The query `results` answer. Empty before the first answer. */
  answered = $state('');

  /** The album that is open, by its search result, which is all there is to
   *  show until `album` arrives. */
  opened = $state.raw<StreamItem | null>(null);
  album = $state.raw<StreamAlbum | null>(null);
  albumError = $state<string | null>(null);
  artworkId = $state<string | null>(null);

  private cursor: string | null = null;
  /** The open album's small picture, on its way or here. */
  private cover: Promise<string | null> = Promise.resolve(null);
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** Counts searches and album openings, so an answer to an old one is
   *  dropped when it arrives after a newer question. */
  private searchTurn = 0;
  private albumTurn = 0;

  /** Fill the shelves that are empty, old, or for another day. */
  async loadHome(day: string) {
    this.homeError = null;
    const shelves = jamendo.hasId ? [...SHELVES, ...JAMENDO_SHELVES] : SHELVES;
    const due = shelves.filter((id) => {
      const shelf = this.shelves[id];
      const stale = Date.now() - shelf.at > SHELF_LIFE_MS || (id === 'today' && shelf.day !== day);
      return stale && !shelf.loading;
    });
    for (const id of due) this.shelves[id].loading = true;
    const work = async () => {
      for (let id = due.shift(); id; id = due.shift()) await this.loadShelf(id, day);
    };
    await Promise.all(Array.from({ length: SHELVES_AT_ONCE }, work));
  }

  private async loadShelf(id: ShelfId, day: string) {
    const shelf = this.shelves[id];
    try {
      shelf.items = await ipc.streamShelf(shelfSource(id), id, day);
      shelf.day = day;
      shelf.at = Date.now();
    } catch (e) {
      // What is already there is worth more than an empty row.
      if (this.homeError === null) {
        this.homeError = reason(e);
        this.homeErrorSource = shelfSource(id);
      }
    }
    shelf.loading = false;
  }

  async loadRecent() {
    const rows = await ipc.recentList().catch(() => []);
    this.recent = rows.filter((row) => itemKeyOf(row.path) !== null).slice(0, RECENT_TILES);
  }

  playRecent(index: number) {
    const items = this.recent.map((row) => ({
      path: row.path,
      title: row.title,
      subtitle: row.subtitle,
      artwork_id: row.artwork_id ?? knownStreamCover(itemKeyOf(row.path) ?? '') ?? null,
      duration: row.duration
    }));
    playlist.playList(t('discover.recentSource'), items, index);
  }

  /** Send searches somewhere else, starting with the one on screen. */
  setSource(source: SourceId) {
    if (source === this.source) return;
    this.source = source;
    this.results = [];
    this.answered = '';
    void this.search();
  }

  /** Take everything of Jamendo's off the page, once there is no ID for it.
   *
   *  Called where the ID is removed and not from the page, which would have to
   *  close an album it is in the middle of drawing. Asks nobody anything. */
  leaveJamendo() {
    this.shelves.popular = emptyShelf();
    this.shelves.newest = emptyShelf();
    if (this.homeErrorSource === 'jamendo') this.homeError = null;
    if (this.opened?.key.startsWith('jamendo/')) this.close();
    if (this.source === 'jamendo') {
      this.source = 'archive';
      this.query = '';
      void this.search();
    }
  }

  /** Search for something that was clicked and not typed: an artist at the
   *  Archive, which has the only shelf of them. */
  searchFor(query: string) {
    this.source = 'archive';
    this.query = query;
    void this.search();
  }

  setQuery(query: string) {
    this.query = query;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.search(), DEBOUNCE_MS);
  }

  /** Search now, for Enter and for trying again. */
  async search() {
    clearTimeout(this.timer);
    const query = this.query.trim();
    const turn = ++this.searchTurn;
    this.error = null;
    this.cursor = null;
    if (query === '') {
      this.results = [];
      this.total = 0;
      this.answered = '';
      this.searching = false;
      return;
    }
    this.searching = true;
    try {
      const page = await ipc.streamSearch(this.source, query, null);
      if (turn !== this.searchTurn) return;
      this.results = page.items;
      this.total = page.total;
      this.cursor = page.cursor;
      this.answered = query;
    } catch (e) {
      if (turn !== this.searchTurn) return;
      this.results = [];
      this.total = 0;
      this.error = reason(e);
    }
    this.searching = false;
  }

  /** Fetch the next page, if there is one and none is on its way. */
  async more() {
    const cursor = this.cursor;
    if (cursor === null || this.searching || this.error !== null) return;
    const turn = this.searchTurn;
    this.searching = true;
    try {
      const page = await ipc.streamSearch(this.source, this.answered, cursor);
      if (turn !== this.searchTurn) return;
      // The order can shift between two pages, and a row seen twice would
      // give the list two rows with one key.
      const seen = new Set(this.results.map((item) => item.key));
      this.results = [...this.results, ...page.items.filter((item) => !seen.has(item.key))];
      this.cursor = page.cursor;
    } catch (e) {
      if (turn !== this.searchTurn) return;
      this.error = reason(e);
    }
    this.searching = false;
  }

  async open(item: StreamItem) {
    const turn = ++this.albumTurn;
    this.opened = item;
    this.album = null;
    this.albumError = null;
    this.artworkId = knownStreamCover(item.key) ?? null;
    // The small picture first: it is usually on the tile that was clicked. The
    // uploader's full-size cover replaces it below, when there is one.
    this.cover = streamCover(item.key, item.artist_key).then((id) => {
      if (turn === this.albumTurn) this.artworkId ??= id;
      return id;
    });
    try {
      const album = await ipc.streamAlbum(item.key);
      if (turn !== this.albumTurn) return;
      this.album = album;
    } catch (e) {
      if (turn === this.albumTurn) this.albumError = reason(e);
      return;
    }
    // The cover comes on its own, so the page does not wait for it.
    const artwork = await ipc.streamArtwork(item.key).catch(() => null);
    if (artwork === null) return;
    if (turn === this.albumTurn) this.artworkId = artwork;
    // Rust has put it on the tracks that were already queued.
    playlist.refresh();
  }

  /** Read the open album again, after a track of it was saved or deleted: it
   *  then plays from another file. Asks nothing of the source. */
  async refreshSaved() {
    const [turn, key] = [this.albumTurn, this.album?.key];
    if (!key) return;
    const album = await ipc.streamAlbum(key).catch(() => null);
    if (album && turn === this.albumTurn) this.album = album;
  }

  /** Open an album and start it. */
  async openAndPlay(item: StreamItem) {
    const opening = this.open(item);
    const turn = this.albumTurn;
    // Not the end of `opening`, which waits for the full-size cover.
    while (turn === this.albumTurn && this.album === null && this.albumError === null) {
      await Promise.race([opening, new Promise((go) => setTimeout(go, 50))]);
    }
    if (turn === this.albumTurn) void this.play();
  }

  close() {
    this.albumTurn += 1;
    this.opened = null;
    this.album = null;
    this.albumError = null;
    this.artworkId = null;
  }

  /** The open album's tracks as queue rows, with its cover. */
  private async items(tracks: StreamTrack[]): Promise<PlaylistItem[]> {
    const late = new Promise<null>((go) => setTimeout(() => go(null), COVER_WAIT_MS));
    const cover = this.artworkId ?? (await Promise.race([this.cover, late]));
    return tracks.map((track) => ({
      path: track.key,
      title: track.title,
      subtitle: track.artist,
      artwork_id: cover,
      duration: track.duration
    }));
  }

  async play(index = 0) {
    const album = this.album;
    if (album) playlist.playList(album.title, await this.items(album.tracks), index);
  }

  async enqueue() {
    if (this.album) playlist.enqueue(await this.items(this.album.tracks));
  }
}

export const discover = new DiscoverState();
