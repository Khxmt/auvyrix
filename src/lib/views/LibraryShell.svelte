<script lang="ts">
  /** Frame shared by the four library browse screens.
   *
   *  Each of Albums, Artists, Genres and Songs is a heading, a search box and a list;
   *  only the list differs. The states around it — an unscanned library, a
   *  scan in progress, a failed query, a search that replaces the browse —
   *  are identical, and are handled once here so the three views cannot drift
   *  into saying different things about the same condition.
   *
   *  Search is global by default: the index covers titles, artists, albums
   *  and genres together, so filtering it down to one field would hide the
   *  track the user is typing the name of. A screen may opt out with
   *  `scopedSearch` — Albums does: it is a grid of album tiles, so a query
   *  there narrows the albums themselves, and the tracks stay one click away
   *  in the album's detail screen rather than burying the tile under rows. */

  import { t, tn, type CountKey } from '../i18n/index.svelte';
  import type { Snippet } from 'svelte';
  import Icon from '../icons/Icon.svelte';
  import ScanStatus from '../ScanStatus.svelte';
  import TrackList from '../TrackList.svelte';
  import LibraryDetail from './LibraryDetail.svelte';
  import { library, type BrowseList } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';

  interface Props {
    title: string;
    /** Which store list this screen shows, so loading and errors are read per
     *  list rather than from one flag shared by all of them. */
    list: BrowseList;
    /** Rows in the browse list, for the count line. */
    count: number;
    /** What the count line counts. */
    noun: CountKey;
    /** Optional controls beside the search box — a sort picker, filters. */
    controls?: Snippet;
    /** What to say when the browse list is empty for a reason this screen
     *  knows and the shell does not, such as filters that match nothing.
     *  Null falls back to the shell's own reading of an empty list. */
    emptyNote?: string | null;
    browse: Snippet;
    /** Narrow this screen's own browse list by the query instead of showing
     *  global track hits. The caller filters its rows and passes the filtered
     *  length as `count`; this shell then renders `browse` under a query and
     *  does not run the FTS search at all. */
    scopedSearch?: boolean;
  }

  let {
    title,
    list,
    count,
    noun,
    controls,
    emptyNote = null,
    scopedSearch = false,
    browse
  }: Props = $props();

  const loading = $derived(library.isLoading(list));
  const error = $derived(library.errorOf(list));

  /** What a track has to carry to appear on this screen at all.
   *
   *  A library with tracks can still have nothing here: no file has to carry a
   *  genre, and plenty do not. That is not an empty library and not a failure,
   *  and showing an empty grid under "0 genres" leaves the user to work out
   *  which of the three it is. */
  const dimension = $derived(
    list === 'genres'
      ? 'library.none.genres'
      : list === 'artists'
        ? 'library.none.artists'
        : list === 'albums'
          ? 'library.none.albums'
          : null
  );

  /** The sentence for an empty browse list, or null when an empty list needs
   *  no explaining and the view's own rendering of nothing will do. */
  const emptyMessage = $derived(
    emptyNote ?? (dimension !== null ? t(dimension) : null)
  );

  const query = $derived(ui.query.trim());

  /** A drill-down covers the browse screen rather than replacing it.
   *
   *  Unmounting the list would throw away its scroll position, and coming back
   *  from one album to the top of a four-thousand-tile grid is not an
   *  acceptable way to browse. It also gives the shared-element transition
   *  something to grow out of: the tile is still there, behind the cover. */
  const drilled = $derived(library.selection !== null);

  // One watcher per mounted library screen, torn down with it. The store
  // keeps the timer to the life of a running scan.
  $effect(() => library.watchScan());

  // The search box drives the backend's FTS index, debounced in the store —
  // unless this screen filters its own list, in which case there is no track
  // search to run and the caller narrows the rows it hands to `browse`.
  $effect(() => {
    if (!scopedSearch) library.search(ui.query);
  });

  /** One line under the heading: what the view holds. A running scan gets
   * its own line below (`ScanStatus`) rather than replacing this one, so a
   * search made during a scan still reads as a search. */
  const summary = $derived.by(() => {
    if (query && scopedSearch) {
      // `count` is the filtered browse length here, so the line counts the
      // rows actually on screen rather than FTS track hits never fetched.
      return t('library.resultsFor', { results: tn(noun, count), query });
    }
    if (query) {
      const hits = library.hits.length;
      // "2000 results" with nothing else said reads as "all of them".
      const count = library.hitsTruncated
        ? t('library.firstResults', { count: hits })
        : tn('count.results', hits);
      return t('library.resultsFor', { results: count, query });
    }
    return tn(noun, count);
  });
</script>

<div class="stack">
  <!-- `inert` rather than only hidden: the list behind the detail must not be
       reachable by tab or by a screen reader while it is covered. -->
  <div class="screen" inert={drilled}>
    <header class="head">
      <h1>{title}</h1>
      <p>{summary}</p>
    </header>

    <ScanStatus />

    <div class="toolbar">
      <div class="search" data-hint="search">
        <Icon name="search" size={15} />
        <input
          type="text"
          data-search
          bind:value={ui.query}
          placeholder={t('library.searchHint')}
          spellcheck="false"
          autocomplete="off"
          aria-label={t('library.search')}
        />
        {#if ui.query !== ''}
          <button class="clear" onclick={() => (ui.query = '')} aria-label={t('common.clearSearch')}>
            <Icon name="close" size={14} />
          </button>
        {/if}
      </div>

      <!-- Opposite the search box rather than stacked under it. The two narrow
           the same list and belong on one line; stacked they cost a row of
           height on every browse screen, and the search box stretched to the
           window's full width to fill the line it had to itself. -->
      {#if controls}
        <div class="controls">{@render controls()}</div>
      {/if}
    </div>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    {#if query && !scopedSearch}
      {#if library.hits.length > 0}
        <TrackList
          tracks={library.hits}
          source={t('library.searchSource', { query })}
          showArtwork
          showAlbum
          label={t('common.searchResults')}
        />
      {:else}
        <div class="empty">
          <Icon name="search" size={36} weight={1.4} />
          <p>{library.searching ? t('common.searching') : t('common.nothingMatches', { query })}</p>
        </div>
      {/if}
    {:else if library.isEmpty && !library.scanning}
      <div class="empty">
        <Icon name="folder" size={36} weight={1.4} />
        <p>{t('library.empty')}</p>
        <button class="link" onclick={() => ui.go('settings')}>
          {t('library.addInSettings')}
        </button>
      </div>
    {:else if count === 0 && loading}
      <div class="empty">
        <Icon name="waveform" size={36} weight={1.4} />
        <p>{t('common.loading')}</p>
      </div>
    {:else if query && scopedSearch && count === 0}
      <div class="empty">
        <Icon name="search" size={36} weight={1.4} />
        <p>{t('common.nothingMatches', { query })}</p>
      </div>
    {:else if count === 0 && emptyMessage !== null}
      <div class="empty">
        <Icon name="genre" size={36} weight={1.4} />
        <p>{emptyMessage}</p>
      </div>
    {:else}
      {@render browse()}
    {/if}
  </div>

  {#if library.selection}
    <div class="over">
      <LibraryDetail selection={library.selection} />
    </div>
  {/if}
</div>

<style>
  .stack {
    position: relative;
    height: 100%;
  }

  .over {
    position: absolute;
    inset: 0;
    z-index: 5;
  }

  .screen {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 22px 24px 0;
    gap: 12px;
  }

  /* The detail has no backing of its own, so that the library background shows
     behind it as it does behind the list. The list goes instead; it keeps its
     layout, which is what the scroll position and the cover's way back need. */
  .screen[inert] {
    opacity: 0;
  }

  .head {
    flex: none;
  }

  .toolbar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    /* Wraps rather than squeezing: a narrow window puts the filters on their
       own line instead of shrinking every control into illegibility. */
    flex-wrap: wrap;
  }

  .controls {
    /* `auto` is what puts these at the far end of the row, however many of
       them a screen passes. */
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    justify-content: flex-end;
    min-width: 0;
  }

  h1 {
    font-family: var(--font-display);
    font-size: 22px;
  }

  .head p {
    margin: 2px 0 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .search {
    display: flex;
    align-items: center;
    gap: 9px;
    /* Grows into the row but stops: a search box spanning a 1600px window is a
       target the eye has to travel the width of the screen to find, for a
       query that is a word or two. */
    flex: 1 1 200px;
    max-width: 340px;
    padding: 0 12px;
    height: calc(var(--ctl-size) + 6px);
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text-faint);
  }

  .search:focus-within {
    border-color: var(--accent);
  }

  input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    outline: none;
    font-size: 13px;
    color: var(--text);
  }

  input::placeholder {
    color: var(--text-faint);
  }

  .clear {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: var(--r-full);
    color: var(--text-faint);
  }

  .clear:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .error {
    flex: none;
    margin: 0;
    padding: 9px 12px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12.5px;
  }

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--text-faint);
  }

  .empty p {
    margin: 0;
    font-size: 13px;
  }

  .link {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--accent);
  }

  .link:hover {
    text-decoration: underline;
  }
</style>
