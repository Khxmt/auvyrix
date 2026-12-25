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

import { t } from '../i18n/index.svelte';
import { ipc, IpcUnavailableError, type DuplicateGroup, type RemoveReport } from '../ipc';
import type { Album, LibraryStats, LibraryTrack, NamedGroup, ScanProgress } from '../ipc';
import { forgetArtwork } from '../artwork';
import { playlist } from './playlist.svelte';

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

/** Hard stop on the Songs list.
 *
 *  Songs is the one browse list that is not an aggregate: a 50k-track library
 *  has 50k rows here, not a few thousand, and each row is eighteen fields. At
 *  this cap the array is a few tens of megabytes, which is the point past
 *  which holding the whole library in the page stops being reasonable — the
 *  view says so rather than quietly ending early. */
const MAX_SONG_ROWS = 100_000;

/** How often a running scan is polled. A scan is the only long operation in
 *  the app, and the timer only exists while one is running. */
const SCAN_POLL_MS = 250;

/** Idle heartbeat: how often a watcher checks whether a scan has started.
 *  One cheap progress read per second while no scan is running, so a scan
 *  started from this very screen (Rescan, adding a folder) or by the
 *  filesystem watcher is picked up without the screen being reopened. */
const SCAN_IDLE_POLL_MS = 1000;

/** Debounce on the search box. Long enough that a typed word is one query,
 *  short enough that the results feel live. */
const SEARCH_DEBOUNCE_MS = 180;

/** The browse lists, each loaded whole and cached. */
export type BrowseList = 'albums' | 'artists' | 'genres' | 'years' | 'songs';

/** How the Songs list is ordered. Mirrors `db::TrackSort` on the Rust side,
 *  which owns the actual `ORDER BY`; this is only the name sent over. */
export type SongSort = 'title' | 'artist' | 'album' | 'added' | 'duration';

/** Audio-format band the Songs list can be narrowed to. Mirrors
 *  `db::TrackQuality`, which owns the predicates — `hires` in particular is
 *  the engine's definition of beyond-CD, not one restated here. */
export type SongQuality = 'any' | 'lossless' | 'hires' | 'lossy';

/** Release year the Songs list can be narrowed to: `none` is the songs whose
 *  file declares no year. Mirrors `db::TrackYear`. */
export type SongYear = 'any' | 'none' | `${number}`;

/** How lately a song joined the library: a day, 7, 30 or 90 of them. Mirrors
 *  `db::TrackAdded`, which owns the lengths. */
export type SongAdded = 'any' | 'day' | 'week' | 'month' | 'quarter';

/** What the user has drilled into, if anything.
 *
 *  An album carries the cover its tile was showing. The detail screen derives
 *  the cover from the tracks once they arrive — so the same album looks the
 *  same however it was reached — but that is a query away, and the shared
 *  element flying out of the tile has to land on a picture rather than on a
 *  placeholder that swaps a frame later. */
export type Selection =
  | { kind: 'album'; album: string; artist: string; artworkId?: string | null }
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
  /** Release years in the library, newest first, then null if any song has
   *  none. */
  years = $state<(number | null)[]>([]);

  /** Every track in the library, for the Songs screen. Unlike the three
   *  aggregates this one streams: pages are appended as they arrive, so a
   *  large library is scrollable before all of it has crossed the bridge. */
  songs = $state<LibraryTrack[]>([]);
  songSort = $state<SongSort>('title');
  songsDesc = $state(false);
  /** Genre the Songs list is narrowed to; the empty string is every genre. */
  songGenre = $state('');
  /** Format band the Songs list is narrowed to. */
  songQuality = $state<SongQuality>('any');
  songYear = $state<SongYear>('any');
  songAdded = $state<SongAdded>('any');
  /** True when Songs stopped at [`MAX_SONG_ROWS`] rather than at the end. */
  songsTruncated = $state(false);
  /** Whether Songs is showing less than the whole library, so a view can tell
   *  "no songs match" apart from "no songs indexed". */
  readonly songsFiltered = $derived(
    this.songGenre !== '' ||
      this.songQuality !== 'any' ||
      this.songYear !== 'any' ||
      this.songAdded !== 'any'
  );

  /** Detected duplicate groups, one row per copy with the best flagged `keep`.
   *  Empty until the user asks for them, and cleared on every rescan. */
  duplicates = $state<DuplicateGroup[]>([]);
  duplicatesLoading = $state(false);

  /** Per-list load state, genuinely per list.
   *
   *  One shared boolean was wrong in a way that looked exactly like a hung
   *  screen: `invalidate` reloads every requested list at once, so the first
   *  to answer cleared the flag while the others were still in flight, and a
   *  view testing "no rows and still loading" fell through to an empty grid.
   *  One shared error string was wrong the other way round — a failure on
   *  Albums stayed on screen above Genres. */
  private loadingLists = $state<BrowseList[]>([]);
  private listErrors = $state<Partial<Record<BrowseList, string>>>({});

  /** Bumped whenever the lists are replaced wholesale, for a view to reset its
   *  scroll position against. A virtual list keeps its own copy of the scroll
   *  offset, and a shorter list leaves it pointing past the end — the browser
   *  clamps the real offset, the component does not hear about it, and the
   *  screen stays blank until the user scrolls. */
  generation = $state(0);

  /** Whether `list` has a request in flight. */
  isLoading(list: BrowseList): boolean {
    return this.loadingLists.includes(list);
  }

  /** The last error for `list`, if its most recent load failed. */
  errorOf(list: BrowseList): string | null {
    return this.listErrors[list] ?? null;
  }

  /** Lists some screen has asked for. Sticky for the life of the session, so
   *  a scan that finishes can refresh a screen whose list came back empty —
   *  which is exactly the case of a first scan on a new install. */
  private requested = new Set<BrowseList>();
  /** Lists currently holding a fetched result. Cleared by `invalidate`. */
  private fetched = new Set<BrowseList>();

  /** The album, artist or genre whose tracks are open. */
  selection = $state<Selection | null>(null);
  /** Selections behind the open one, innermost last.
   *
   *  An artist's screen drills into one of its records, and that record
   *  replaces the detail in place rather than stacking a second screen on top
   *  of it. Without a trail, Back from there landed on the Artists list and the
   *  artist it was reached through was gone.
   *
   *  A plain field, not `$state`: nothing renders it, so pushing to it must not
   *  invalidate anything. */
  private trail: Selection[] = [];
  /** Bumped on every selection change, so a track list that arrives late can
   *  tell whether it is still wanted.
   *
   *  A counter rather than a comparison against `selection` itself. `$state`
   *  wraps an object in a proxy on assignment, so the value read back is never
   *  reference-equal to the object that was handed in: `this.selection !==
   *  selection` was true even on the *first* and only selection, and the guard
   *  threw away the very answer it was waiting for. A detail screen opened on
   *  an album then said "Loading…" for ever, because nothing ever cleared
   *  `tracksLoading` either. The same mistake cannot be made with a number.
   *
   *  Plain field, not `$state`: nothing renders it. */
  private selectionSeq = 0;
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
  /** True when the search stopped at the bridge's cap. A result list that is
   *  2000 long and says nothing is a result list claiming to be complete. */
  hitsTruncated = $state(false);
  private searchTimer: ReturnType<typeof setTimeout> | null = null;
  private searchSeq = 0;

  /** The library's row for the track the engine is playing, when it has one.
   *  This is where the player and the now-playing bar get their artwork: the
   *  engine reports a path, and only the library knows the cover for it. */
  nowPlaying = $state<LibraryTrack | null>(null);
  private nowPlayingPath: string | null = null;

  /** The library's rows for the directory the Folders view is showing, and
   *  whether that directory is in the library at all.
   *
   *  Kept here rather than in the view so a scan finishing refreshes it: the
   *  whole point of the Add-to-library offer is that the rows fill in without
   *  the user doing anything else. `folderPath` is the directory those rows
   *  belong to, so a stale answer can be told apart from a current one. */
  folderRows = $state<LibraryTrack[]>([]);
  folderIndexed = $state(false);
  folderLoading = $state(false);
  private folderPath: string | null = null;

  readonly isEmpty = $derived(this.stats !== null && this.stats.tracks === 0);
  readonly scanning = $derived(this.scan?.running === true);

  // --- status --------------------------------------------------------------

  /** Refresh the counts and the scan state. Cheap; both are single queries.
   *
   *  Hands the scan progress back rather than only storing it, so a caller can
   *  branch on it without reading `scan` out of the store again. [`watchScan`]
   *  depends on that — see the note there. */
  async refreshStatus(): Promise<ScanProgress | null> {
    try {
      this.stats = await ipc.libraryStats();
      const scan = await ipc.scanProgress();
      this.scan = scan;
      return scan;
    } catch (e) {
      ignoreOutsideTauri('library status')(e);
      return null;
    }
  }

  /** Refresh only the scan state (progress, phase, log), not the library
   *  counts. The idle heartbeat in [`watchScan`] uses it: while no scan is
   *  running there is nothing for the stats query to learn, and skipping it
   *  keeps a one-second heartbeat to a single cheap read. */
  async refreshScan(): Promise<ScanProgress | null> {
    try {
      const scan = await ipc.scanProgress();
      this.scan = scan;
      return scan;
    } catch (e) {
      ignoreOutsideTauri('library scan state')(e);
      return null;
    }
  }

  /** Poll the scan state, fast while one runs, and refresh the browse lists
   *  when it finishes.
   *
   *  Returns a teardown function, for use from an `$effect`. Polling rather
   *  than a second event channel: the scan is the only long operation in the
   *  app, and the alternative is another coalesced event stream for something
   *  that changes twice a second.
   *
   *  The timer never stops, it only slows: while running it ticks every
   *  250 ms with a full status refresh (so counts move live with the bar);
   *  while idle it heartbeats every second with a progress-only read. It has
   *  to keep checking while idle because scans start from places this watcher
   *  cannot see coming — Rescan or adding a folder on the very screen being
   *  watched, or the filesystem watcher firing while the user looks at the
   *  library. A watcher that only polls scans already running at mount time
   *  (the obvious shape, and the one this replaced) left those screens stale
   *  for the whole scan and after it.
   *
   *  The reload on completion is the point. A scan that finishes while the
   *  user is looking at an empty Albums screen should fill it, not leave them
   *  wondering whether to press something — including a scan so fast it
   *  starts and finishes between two heartbeats, which the signature check
   *  below catches where `wasRunning` alone would miss it. */
  watchScan(): () => void {
    let timer: ReturnType<typeof setTimeout> | null = null;
    let stopped = false;
    /** Whether the previous tick saw a scan, as a plain local.
     *
     *  Every caller invokes this from an `$effect`, and the first tick runs
     *  synchronously inside it — so anything read from the store here becomes
     *  a dependency of that effect. Reading `scan`, which `refreshStatus`
     *  then writes, made the effect invalidate itself: teardown, re-run,
     *  another pair of queries, forever. Every library screen sat in a
     *  continuous `library_stats` + `library_scan_progress` loop, which is
     *  why they felt sluggish and why a scan's progress appeared to flicker.
     *  Nothing in this function may read reactive state before its first
     *  `await`. */
    let wasRunning = false;
    /** The previous tick's progress as one comparable string, so a scan that
     *  ran entirely between heartbeats still triggers the completion reload. */
    let prevSignature: string | null = null;

    const tick = async () => {
      // Full refresh on the first tick (initial counts) and while running
      // (counts move with the bar); progress-only on idle heartbeats.
      const progress =
        wasRunning || prevSignature === null ? await this.refreshStatus() : await this.refreshScan();
      if (stopped) return;

      const running = progress?.running === true;
      const terminal =
        progress !== null &&
        !running &&
        (progress.phase === 'done' || progress.phase === 'cancelled' || progress.phase === 'failed');
      const signature = progress
        ? [
            progress.phase,
            progress.files_seen,
            progress.files_total,
            progress.tracks_written,
            progress.tracks_removed,
            progress.logs.length,
            progress.logs.at(-1)?.seq ?? 0
          ].join('|')
        : null;

      if ((wasRunning && !running) || (terminal && prevSignature !== null && signature !== prevSignature)) {
        this.invalidate();
      }
      wasRunning = running;
      prevSignature = signature;

      timer = setTimeout(() => void tick(), running ? SCAN_POLL_MS : SCAN_IDLE_POLL_MS);
    };

    void tick();

    return () => {
      stopped = true;
      if (timer !== null) clearTimeout(timer);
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
    this.duplicates = [];
    void this.refreshStatus();

    // Reload the lists some screen has asked for, rather than the ones that
    // happen to be non-empty: the list that most needs refreshing after a
    // scan is the one that came back empty because there was nothing to show
    // yet. A list nothing has asked for stays unloaded.
    if (this.requested.has('albums')) void this.ensureAlbums(true);
    if (this.requested.has('artists')) void this.ensureArtists(true);
    if (this.requested.has('genres')) void this.ensureGenres(true);
    if (this.requested.has('years')) void this.ensureYears(true);
    if (this.requested.has('songs')) void this.ensureSongs(true);
    // `loadSelection`, not `openSelection`: a reload is not a navigation and
    // must leave the trail that Back walks alone.
    if (this.selection) void this.loadSelection(this.selection);
    if (this.folderPath !== null) void this.loadFolder(this.folderPath);

    // Last, so a view's reset runs against the reload rather than ahead of it.
    this.generation += 1;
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

  async ensureYears(force = false) {
    if (!this.claim('years', force)) return;
    await this.load(
      'years',
      () => ipc.years(),
      (rows) => {
        this.years = rows;
      }
    );
  }

  /** Load the Songs list under the current sort. */
  async ensureSongs(force = false) {
    if (!this.claim('songs', force)) return;
    const sort = this.songSort;
    const desc = this.songsDesc;
    const genre = this.songGenre;
    const quality = this.songQuality;
    const year = this.songYear;
    const added = this.songAdded;
    this.songsTruncated = false;
    await this.load(
      'songs',
      (limit, offset) =>
        ipc.tracksPage({ sort, desc, genre, quality, year, added, limit, offset }),
      (rows) => {
        // A sort or filter change while this was in flight owns the list now.
        const stale =
          this.songSort !== sort ||
          this.songsDesc !== desc ||
          this.songGenre !== genre ||
          this.songQuality !== quality ||
          this.songYear !== year ||
          this.songAdded !== added;
        if (stale) return;
        this.songs = rows;
        this.songsTruncated = rows.length >= MAX_SONG_ROWS;
      },
      TRACK_CAP,
      MAX_SONG_ROWS
    );
  }

  /** Re-sort Songs. */
  setSongSort(sort: SongSort) {
    if (this.songSort === sort) return;
    this.songSort = sort;
    // Newest first is the only useful default for a date; everything else
    // reads forwards.
    this.songsDesc = sort === 'added';
    this.reloadSongs();
  }

  /** Flip the current sort's direction. */
  toggleSongDirection() {
    this.songsDesc = !this.songsDesc;
    this.reloadSongs();
  }

  /** Narrow Songs to one genre, or to all of them with the empty string.
   *
   *  Narrowing is a query, not a pass over the rows already on screen: Songs
   *  can be the whole library, and filtering it here would mean paging fifty
   *  thousand rows across the bridge to show three hundred of them. */
  setSongGenre(genre: string) {
    if (this.songGenre === genre) return;
    this.songGenre = genre;
    this.reloadSongs();
  }

  /** Narrow Songs to one audio-format band. */
  setSongQuality(quality: SongQuality) {
    if (this.songQuality === quality) return;
    this.songQuality = quality;
    this.reloadSongs();
  }

  /** Narrow Songs to one release year, or to the songs without one. */
  setSongYear(year: SongYear) {
    if (this.songYear === year) return;
    this.songYear = year;
    this.reloadSongs();
  }

  /** Narrow Songs to what joined the library lately.
   *
   *  Turning it on also sorts by date, newest first: after a first scan that is
   *  the whole library, and in title order nothing about it would look recent.
   *  Any other sort can be picked afterwards and stays. */
  setSongAdded(added: SongAdded) {
    if (this.songAdded === added) return;
    if (this.songAdded === 'any') {
      this.songSort = 'added';
      this.songsDesc = true;
    }
    this.songAdded = added;
    this.reloadSongs();
  }

  /** Drop every Songs filter. The sort is a view of the list rather than a
   *  narrowing of it, so it is left alone. */
  clearSongFilters() {
    if (!this.songsFiltered) return;
    this.songGenre = '';
    this.songQuality = 'any';
    this.songYear = 'any';
    this.songAdded = 'any';
    this.reloadSongs();
  }

  /** Scan the whole library for likely duplicate songs and score every copy,
   *  flagging the one worth keeping. Read-only: nothing is deleted or moved. */
  async findDuplicates() {
    this.duplicatesLoading = true;
    this.duplicates = [];
    try {
      this.duplicates = await ipc.libraryDuplicates();
    } catch (e) {
      ignoreOutsideTauri('library duplicates')(e);
      this.duplicates = [];
    } finally {
      this.duplicatesLoading = false;
    }
  }

  /** Delete `paths` and drop the library rows of whatever actually left the
   *  disk. `permanent` false sends them to the Recycle Bin as one undoable
   *  batch; true unlinks them for good.
   *
   *  Returns the engine's per-path report so the caller can say what happened
   *  — including the files that would not go — and rethrows anything other
   *  than "not running in Tauri", because a failed deletion is not something
   *  the review may quietly swallow.
   *
   *  The surviving rows are pruned from the groups rather than the whole
   *  review being thrown away: a sweep that half worked should leave the user
   *  looking at exactly what is left, not at an empty panel. */
  async deleteDuplicateTracks(paths: string[], permanent = false): Promise<RemoveReport> {
    let report: RemoveReport = { removed: [], already_gone: [], failed: [] };
    try {
      report = await ipc.deleteDuplicateTracks(paths, permanent);
    } catch (e) {
      ignoreOutsideTauri('delete duplicate tracks')(e);
      if (e instanceof IpcUnavailableError) return report;
      throw e;
    }

    const gone = new Set([...report.removed, ...report.already_gone]);
    if (gone.size > 0) {
      this.duplicates = this.duplicates
        .map((group) => ({
          ...group,
          tracks: group.tracks.filter((track) => !gone.has(track.track.path))
        }))
        // A group with one copy left is no longer a duplicate of anything.
        .filter((group) => group.tracks.length > 1);
      this.songs = this.songs.filter((track) => !gone.has(track.path));
      void this.refreshStatus();
    }
    return report;
  }

  /** Drop the list and fetch it again under the current sort and filters.
   *
   *  Emptied first rather than replaced on arrival: the rows on screen are in
   *  the old order, or from outside the new filter, and leaving them there
   *  under a heading that says otherwise is worse than an empty list for the
   *  moment it takes to answer. */
  private reloadSongs() {
    this.songs = [];
    this.generation += 1;
    void this.ensureSongs(true);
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
   *  A page shorter than the page size means the end of the list, which is why
   *  the count is not asked for separately: one extra round trip per browse,
   *  every time, to learn something the last page already says.
   *
   *  `assign` runs after **every** page, not only at the end. For the three
   *  aggregates there is exactly one page and that is the same thing; for
   *  Songs it is the difference between a list that appears and a blank screen
   *  until fifty thousand rows have crossed the bridge.
   *
   *  A page that fails keeps the pages before it. Throwing away 20,000 rows
   *  because the 21st request failed helps nobody; the error says what
   *  happened and the rows that arrived are still true. */
  private async load<T>(
    list: BrowseList,
    fetchPage: (limit: number, offset: number) => Promise<T[]>,
    assign: (rows: T[]) => void,
    pageSize = PAGE,
    maxRows = MAX_ROWS
  ) {
    this.setLoading(list, true);
    this.setError(list, null);
    const rows: T[] = [];
    try {
      for (let offset = 0; offset < maxRows; offset += pageSize) {
        const page = await fetchPage(Math.min(pageSize, maxRows - offset), offset);
        // A spread of a whole page is an argument per row; at these page sizes
        // that is a stack frame nobody needs.
        for (const item of page) rows.push(item);
        assign(rows.slice());
        if (page.length < pageSize) break;
      }
    } catch (e) {
      if (e instanceof IpcUnavailableError) {
        this.setError(list, t('library.needsApp'));
      } else {
        this.setError(list, String(e));
        console.error(`library ${list} failed`, e);
      }
      assign(rows.slice());
    } finally {
      this.setLoading(list, false);
    }
  }

  private setLoading(list: BrowseList, active: boolean) {
    const held = this.loadingLists.includes(list);
    if (active && !held) this.loadingLists.push(list);
    else if (!active && held) this.loadingLists = this.loadingLists.filter((l) => l !== list);
  }

  private setError(list: BrowseList, message: string | null) {
    if (message === null) delete this.listErrors[list];
    else this.listErrors[list] = message;
  }

  // --- drill-down -----------------------------------------------------------

  /** Open an album, artist or genre from a browse list. Back leaves the
   *  detail screen, because a browse list is where it came from. */
  async openSelection(selection: Selection) {
    this.trail = [];
    await this.loadSelection(selection);
  }

  /** Open `selection` from inside the one already open — an album reached
   *  through its artist — so Back returns there rather than to the browse
   *  list two screens up. */
  async drillInto(selection: Selection) {
    if (this.selection) this.trail.push(this.selection);
    await this.loadSelection(selection);
  }

  /** Back one step: to whatever the open selection was reached through, or out
   *  of the detail screen entirely. */
  back() {
    const previous = this.trail.pop();
    if (previous) void this.loadSelection(previous);
    else this.closeSelection();
  }

  /** Point the detail screen at `selection` and fetch its tracks. */
  private async loadSelection(selection: Selection) {
    const seq = ++this.selectionSeq;
    this.selection = selection;
    this.tracksLoading = true;
    this.tracksTruncated = false;
    // The rows belong to the record that was open, not to this one. Left in
    // place they are painted under the new record's name — and summed into its
    // running time — until the query answers. An empty list for that moment is
    // honest; another album's tracks are not.
    this.tracks = [];
    // Same for the discography, which belongs to the artist that was open.
    this.artistAlbums = [];
    try {
      const rows = await this.fetchTracks(selection);
      // A later selection may have landed while this one was in flight; the
      // newest click wins, and a stale answer is dropped rather than painted.
      if (seq !== this.selectionSeq) return;
      this.tracks = rows;
      this.tracksTruncated = rows.length >= TRACK_CAP;
    } catch (e) {
      if (seq === this.selectionSeq) this.tracks = [];
      ignoreOutsideTauri('library tracks')(e);
    } finally {
      if (seq === this.selectionSeq) this.tracksLoading = false;
    }
  }

  /** The tracks a selection stands for, up to the bridge's cap. */
  fetchTracks(selection: Selection): Promise<LibraryTrack[]> {
    switch (selection.kind) {
      case 'album':
        return ipc.albumTracks(selection.album, selection.artist, TRACK_CAP);
      case 'artist':
        return ipc.artistTracks(selection.name, TRACK_CAP);
      case 'genre':
        return ipc.genreTracks(selection.name, TRACK_CAP);
    }
  }

  closeSelection() {
    this.selectionSeq += 1;
    this.selection = null;
    this.trail = [];
    this.tracks = [];
    this.tracksTruncated = false;
    this.tracksLoading = false;
    this.artistAlbums = [];
  }

  /** Albums of the open artist, for the artist screen's grid. Loaded
   *  separately from the track list because the two are independent: the grid
   *  is how you pick a record, the list is how you play one. */
  artistAlbums = $state<Album[]>([]);

  async loadArtistAlbums(artist: string) {
    try {
      const rows = await ipc.artistAlbums(artist, TRACK_CAP);
      if (this.selection?.kind === 'artist' && this.selection.name === artist) {
        this.artistAlbums = rows;
      }
    } catch (e) {
      ignoreOutsideTauri('library_artist_albums')(e);
    }
  }

  // --- folders --------------------------------------------------------------

  /** Load the library's rows for one directory.
   *
   *  Both calls are issued together rather than in sequence: "is it indexed"
   *  and "what is in it" are independent questions, and a folder being walked
   *  quickly should not pay two round trips per step.
   *
   *  Every write is guarded on `folderPath` for the same reason `openSelection`
   *  guards on its selection — descending through three directories faster than
   *  the queries answer must not paint the first one's rows under the third
   *  one's heading. */
  async loadFolder(path: string) {
    this.folderPath = path;
    this.folderLoading = true;
    try {
      const [rows, indexed] = await Promise.all([
        ipc.folderTracks(path, TRACK_CAP),
        ipc.folderIndexed(path)
      ]);
      if (this.folderPath !== path) return;
      this.folderRows = rows;
      this.folderIndexed = indexed;
    } catch (e) {
      if (this.folderPath === path) {
        this.folderRows = [];
        this.folderIndexed = false;
      }
      ignoreOutsideTauri('library folder')(e);
    } finally {
      if (this.folderPath === path) this.folderLoading = false;
    }
  }

  /** Forget the open folder, so a scan finishing does not reload a directory
   *  nothing is showing any more. */
  closeFolder() {
    this.folderPath = null;
    this.folderRows = [];
    this.folderIndexed = false;
    this.folderLoading = false;
  }

  // --- search ---------------------------------------------------------------

  /** Run a search, debounced. An empty query clears the hits without a call. */
  search(query: string) {
    if (this.searchTimer !== null) clearTimeout(this.searchTimer);

    const trimmed = query.trim();
    if (trimmed === '') {
      this.hits = [];
      this.hitsTruncated = false;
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
          this.hitsTruncated = rows.length >= TRACK_CAP;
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
  /** Re-read edited files wherever they are on screen.
   *
   *  What every tag and cover edit needs: the rows changed under paths that
   *  have not moved, and each loaded list holds the pre-edit copies. Re-fetched
   *  rather than patched from the editor's own fields, because a row carries
   *  more than the editor shows (artwork key, ReplayGain, format) and a
   *  hand-written patch would be the one place the two could disagree.
   *
   *  One query for all of them, since an album is edited as a whole. The browse
   *  lists are summed over the rows, so the ones in use are asked for again;
   *  those keep what they show until the answer is in. */
  async tagsChanged(paths: string[]) {
    if (paths.length === 0) return;
    playlist.refresh();
    try {
      const fresh = new Map(
        (await ipc.tracksByPaths(paths)).map((row) => [row.path.toLowerCase(), row])
      );
      const swap = (rows: LibraryTrack[]) =>
        rows.some((row) => fresh.has(row.path.toLowerCase()))
          ? rows.map((row) => fresh.get(row.path.toLowerCase()) ?? row)
          : rows;
      this.songs = swap(this.songs);
      this.tracks = swap(this.tracks);
      this.hits = swap(this.hits);
      this.folderRows = swap(this.folderRows);
      const playing = this.nowPlayingPath && fresh.get(this.nowPlayingPath.toLowerCase());
      if (playing) this.nowPlaying = playing;
    } catch (e) {
      ignoreOutsideTauri('library_tracks_by_paths')(e);
    }
    if (this.requested.has('albums')) void this.ensureAlbums(true);
    if (this.requested.has('artists')) void this.ensureArtists(true);
    if (this.requested.has('genres')) void this.ensureGenres(true);
    if (this.requested.has('years')) void this.ensureYears(true);
    if (this.selection?.kind === 'artist') void this.loadArtistAlbums(this.selection.name);
  }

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
