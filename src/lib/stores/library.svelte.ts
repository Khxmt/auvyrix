/** The scanned library, as the browse screens see it.
 *
 *  The Rust side owns the database; this holds the rows the UI is currently
 *  showing and nothing more. No filtering, sorting or grouping happens here —
 *  SQLite does all of it, indexed, and the page renders what comes back. The
 *  one thing this layer owns is *when* to ask.
 *
 *  Browse lists are loaded whole, in pages, rather than fetched as the user
 *  scrolls. Two reasons: the alphabet fast-scroller has to know where each
 *  letter starts, which means knowing every row, and a virtual list can only
 *  size its scrollbar honestly if it knows how many rows there are. Albums and
 *  artists are aggregates over tracks — a 50k-track library has a few thousand
 *  albums, not 50k — so the whole list is a few hundred kilobytes. Track lists
 *  are per album, artist or genre and are bounded by the same cap the bridge
 *  imposes. */

import { ipc, IpcUnavailableError } from '../ipc';
import type { Album, LibraryStats, LibraryTrack, NamedGroup, ScanProgress } from '../ipc';
import { forgetArtwork } from '../artwork';

/** Rows per request for a browse list.
 *
 *  Matches the Rust side's aggregate cap (`MAX_GROUP_ROWS`), which means one
 *  request rather than several: `GROUP BY` cannot resume at an offset, so each
 *  page of an aggregate re-groups the whole table. Paged at 1000, a 50k-track
 *  library's 4167 albums took five scans to assemble; asked for in one request
 *  they cost about what a single page did. The loop below is kept for the
 *  pathological case — a library with more albums than this cap — where it
 *  still pages correctly. */
const PAGE = 20_000;

/** Hard stop on a browse list, so a pathological library cannot page forever
 *  and exhaust memory. Reached only by a library with more distinct albums
 *  than most people have tracks. */
const MAX_ROWS = 50_000;

/** Upper bound on one track list. Albums and genres are fetched in a single
 *  query; this is the Rust side's own cap, restated so the UI can say when it
 *  has been hit rather than silently showing a truncated record. */
const TRACK_CAP = 2000;

/** How often a running scan is polled. A scan is the only long operation in
 *  the app, and the timer only exists while one is running. */
const SCAN_POLL_MS = 500;

/** Debounce on the search box. Long enough that a typed word is one query,
 *  short enough that the results feel live. */
const SEARCH_DEBOUNCE_MS = 180;

/** The three browse lists, each loaded whole and cached. */
type BrowseList = 'albums' | 'artists' | 'genres';

/** What the user has drilled into, if anything. */
export type Selection =
  | { kind: 'album'; album: string; artist: string }
  | { kind: 'artist'; name: string }
  | { kind: 'genre'; name: string };

/** Heading for a selection, used by the detail panel and as the playlist's
 *  source label. */
export function selectionTitle(selection: Selection): string {
  return selection.kind === 'album' ? selection.album : selection.name;
}

function ignoreOutsideTauri(what: string) {
  return (e: unknown) => {
    if (!(e instanceof IpcUnavailableError)) console.error(`${what} failed`, e);
  };
}

class LibraryState {
  stats = $state<LibraryStats | null>(null);
  scan = $state<ScanProgress | null>(null);

  albums = $state<Album[]>([]);
  artists = $state<NamedGroup[]>([]);
  genres = $state<NamedGroup[]>([]);

  /** Per-list load state. A list is "loaded" once it has been fetched whole,
   *  which is what lets a view tell an empty library from one it has not asked
   *  about yet. */
  loading = $state(false);
  error = $state<string | null>(null);

  /** Lists some screen has asked for. Sticky for the life of the session, so
   *  a scan that finishes can refresh a screen whose list came back empty —
   *  which is exactly the case of a first scan on a new install. */
  private requested = new Set<BrowseList>();
  /** Lists currently holding a fetched result. Cleared by `invalidate`. */
  private fetched = new Set<BrowseList>();

  /** The album, artist or genre whose tracks are open. */
  selection = $state<Selection | null>(null);
  tracks = $state<LibraryTrack[]>([]);
  tracksLoading = $state(false);
  /** True when a track list hit the bridge's row cap, so the view can say so
   *  rather than presenting a partial record as complete. */
  tracksTruncated = $state(false);

  /** Search hits for the current query, across every field the FTS index
   *  covers. Empty for an empty query — the backend returns nothing rather
   *  than everything, and so does this. */
  hits = $state<LibraryTrack[]>([]);
  searching = $state(false);
  private searchTimer: ReturnType<typeof setTimeout> | null = null;
  private searchSeq = 0;

  /** The library's row for the track the engine is playing, when it has one.
   *  This is where the player and the now-playing bar get their artwork: the
   *  engine reports a path, and only the library knows the cover for it. */
  nowPlaying = $state<LibraryTrack | null>(null);
  private nowPlayingPath: string | null = null;

  readonly isEmpty = $derived(this.stats !== null && this.stats.tracks === 0);
  readonly scanning = $derived(this.scan?.running === true);

  // --- status --------------------------------------------------------------

  /** Refresh the counts and the scan state. Cheap; both are single queries. */
  async refreshStatus() {
    try {
      this.stats = await ipc.libraryStats();
      this.scan = await ipc.scanProgress();
    } catch (e) {
      ignoreOutsideTauri('library status')(e);
    }
  }

  /** Poll a running scan, and refresh the browse lists when it finishes.
   *
   *  Returns a teardown function, for use from an `$effect`. Polling rather
   *  than a second event channel: the scan is the only long operation in the
   *  app, the timer exists only while one is running, and the alternative is
   *  another coalesced event stream for something that changes twice a second.
   *
   *  The reload on completion is the point. A scan that finishes while the
   *  user is looking at an empty Albums screen should fill it, not leave them
   *  wondering whether to press something. */
  watchScan(): () => void {
    let timer: ReturnType<typeof setInterval> | null = null;
    let stopped = false;

    const tick = async () => {
      const wasRunning = this.scan?.running === true;
      await this.refreshStatus();
      if (stopped) return;

      const running = this.scan?.running === true;
      if (running && timer === null) {
        timer = setInterval(() => void tick(), SCAN_POLL_MS);
      } else if (!running && timer !== null) {
        clearInterval(timer);
        timer = null;
      }
      if (wasRunning && !running) this.invalidate();
    };

    void tick();

    return () => {
      stopped = true;
      if (timer !== null) clearInterval(timer);
    };
  }

  /** Throw away everything cached and reload whatever is on screen.
   *
   *  Called when a scan finishes and when a folder is added or removed. The
   *  artwork memo goes too: re-tagging a file changes its thumbnail key, and
   *  a removed folder takes its thumbnails with it, so a resolved URL from
   *  before the scan can name a file that is gone. */
  invalidate() {
    this.fetched.clear();
    forgetArtwork();
    void this.refreshStatus();

    // Reload the lists some screen has asked for, rather than the ones that
    // happen to be non-empty: the list that most needs refreshing after a
    // scan is the one that came back empty because there was nothing to show
    // yet. A list nothing has asked for stays unloaded.
    if (this.requested.has('albums')) void this.ensureAlbums(true);
    if (this.requested.has('artists')) void this.ensureArtists(true);
    if (this.requested.has('genres')) void this.ensureGenres(true);
    if (this.selection) void this.openSelection(this.selection);
  }

  // --- browse lists ---------------------------------------------------------

  async ensureAlbums(force = false) {
    if (!this.claim('albums', force)) return;
    await this.load(
      'albums',
      (limit, offset) => ipc.albums(limit, offset),
      (rows) => {
        this.albums = rows;
      }
    );
  }

  async ensureArtists(force = false) {
    if (!this.claim('artists', force)) return;
    await this.load(
      'artists',
      (limit, offset) => ipc.artists(limit, offset),
      (rows) => {
        this.artists = rows;
      }
    );
  }

  async ensureGenres(force = false) {
    if (!this.claim('genres', force)) return;
    await this.load(
      'genres',
      (limit, offset) => ipc.genres(limit, offset),
      (rows) => {
        this.genres = rows;
      }
    );
  }

  /** Record that a list was asked for, and say whether it needs fetching.
   *  Marking it fetched before the request rather than after is what stops two
   *  screens mounting at once from paging the same list twice. */
  private claim(list: BrowseList, force: boolean): boolean {
    this.requested.add(list);
    if (this.fetched.has(list) && !force) return false;
    this.fetched.add(list);
    return true;
  }

  /** Page one browse list to the end.
   *
   *  A page shorter than `PAGE` means the end of the list, which is why the
   *  count is not asked for separately: one extra round trip per browse, every
   *  time, to learn something the last page already says. */
  private async load<T>(
    what: string,
    fetchPage: (limit: number, offset: number) => Promise<T[]>,
    assign: (rows: T[]) => void
  ) {
    this.loading = true;
    this.error = null;
    try {
      const rows: T[] = [];
      for (let offset = 0; offset < MAX_ROWS; offset += PAGE) {
        const page = await fetchPage(PAGE, offset);
        rows.push(...page);
        if (page.length < PAGE) break;
      }
      assign(rows);
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        this.error = 'The library needs the desktop app; it is unavailable in a browser.';
      } else {
        this.error = String(e);
        console.error(`library ${what} failed`, e);
      }
      assign([]);
    } finally {
      this.loading = false;
    }
  }

  // --- drill-down -----------------------------------------------------------

  /** Open an album, artist or genre and load its tracks. */
  async openSelection(selection: Selection) {
    this.selection = selection;
    this.tracksLoading = true;
    this.tracksTruncated = false;
    try {
      const rows = await this.fetchTracks(selection);
      // A later selection may have landed while this one was in flight; the
      // newest click wins, and a stale answer is dropped rather than painted.
      if (this.selection !== selection) return;
      this.tracks = rows;
      this.tracksTruncated = rows.length >= TRACK_CAP;
    } catch (e) {
      if (this.selection === selection) this.tracks = [];
      ignoreOutsideTauri('library tracks')(e);
    } finally {
      if (this.selection === selection) this.tracksLoading = false;
    }
  }

  private fetchTracks(selection: Selection): Promise<LibraryTrack[]> {
    switch (selection.kind) {
      case 'album':
        return ipc.albumTracks(selection.album, selection.artist);
      case 'artist':
        return ipc.artistTracks(selection.name, TRACK_CAP);
      case 'genre':
        return ipc.genreTracks(selection.name, TRACK_CAP);
    }
  }

  closeSelection() {
    this.selection = null;
    this.tracks = [];
    this.tracksTruncated = false;
  }

  /** Albums of the open artist, for the artist screen's grid. Loaded
   *  separately from the track list because the two are independent: the grid
   *  is how you pick a record, the list is how you play one. */
  artistAlbums = $state<Album[]>([]);

  async loadArtistAlbums(artist: string) {
    try {
      const rows = await ipc.artistAlbums(artist);
      if (this.selection?.kind === 'artist' && this.selection.name === artist) {
        this.artistAlbums = rows;
      }
    } catch (e) {
      ignoreOutsideTauri('library_artist_albums')(e);
    }
  }

  // --- search ---------------------------------------------------------------

  /** Run a search, debounced. An empty query clears the hits without a call. */
  search(query: string) {
    if (this.searchTimer !== null) clearTimeout(this.searchTimer);

    const trimmed = query.trim();
    if (trimmed === '') {
      this.hits = [];
      this.searching = false;
      return;
    }

    this.searching = true;
    const seq = ++this.searchSeq;
    this.searchTimer = setTimeout(() => {
      ipc
        .searchLibrary(trimmed, TRACK_CAP)
        .then((rows) => {
          // Answers can arrive out of order; only the newest query may write.
          if (seq !== this.searchSeq) return;
          this.hits = rows;
        })
        .catch((e) => {
          if (seq === this.searchSeq) this.hits = [];
          ignoreOutsideTauri('library_search')(e);
        })
        .finally(() => {
          if (seq === this.searchSeq) this.searching = false;
        });
    }, SEARCH_DEBOUNCE_MS);
  }

  // --- now playing ----------------------------------------------------------

  /** Attach the library's row to whatever the engine is playing.
   *
   *  Called on every track change, so it is guarded on the path: the engine
   *  reports state at ~60 Hz and this must not become a query per frame. A
   *  file the scanner has never seen — played from the Folders view, outside
   *  every configured music folder — resolves to null, and the player falls
   *  back to no artwork rather than showing the previous track's cover. */
  syncNowPlaying(path: string | null) {
    if (path === this.nowPlayingPath) return;
    this.nowPlayingPath = path;
    this.nowPlaying = null;
    if (path === null) return;

    ipc
      .libraryTrack(path)
      .then((track) => {
        if (this.nowPlayingPath === path) this.nowPlaying = track;
      })
      .catch(ignoreOutsideTauri('library_track'));
  }
}

export const library = new LibraryState();
