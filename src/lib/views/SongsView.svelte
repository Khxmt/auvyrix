<script lang="ts">
  /** Every track in the library, in one list.
   *
   *  The other three browse screens are aggregates — they answer "which
   *  albums", "which artists" — and this one is the tracks themselves, which
   *  makes it the only browse list that is as long as the library. It streams:
   *  the store appends pages as they arrive, so a large library is scrollable
   *  before all of it has crossed the bridge, and the virtual list's spacer
   *  grows with it rather than lying about a length it does not have yet.
   *
   *  Sorting and filtering belong to SQLite, which has an index per order and
 *  one per filtered column. Nothing here sorts, filters or groups; picking a
 *  sort or a filter re-asks. Narrowing fifty thousand rows in the page would
 *  mean paging all fifty thousand across the bridge to show three hundred. */

  import Icon from '../icons/Icon.svelte';
  import TrackList from '../TrackList.svelte';
  import FastScroller from '../FastScroller.svelte';
  import LibraryShell from './LibraryShell.svelte';
  import Select from '../settings/Select.svelte';
  import { library, type SongQuality, type SongSort } from '../stores/library.svelte';
  import { letterAtIndex, letterStops } from '../letters';

  let list = $state<TrackList | undefined>();
  let firstVisible = $state(0);

  const sorts: { value: SongSort; label: string }[] = [
    { value: 'title', label: 'Title' },
    { value: 'artist', label: 'Artist' },
    { value: 'album', label: 'Album' },
    { value: 'added', label: 'Added' },
    { value: 'duration', label: 'Length' }
  ];

  /** The format bands, named the way a listener would describe them rather
   *  than by the field they are decided from. */
  const qualities: { value: SongQuality; label: string }[] = [
    { value: 'any', label: 'All formats' },
    { value: 'lossless', label: 'Lossless' },
    { value: 'hires', label: 'Hi-res' },
    { value: 'lossy', label: 'Lossy' }
  ];

  // The genre filter offers what the library actually holds, which is the genre
  // browse's own list — so the two can never disagree about which genres exist.
  $effect(() => {
    void library.ensureSongs();
    void library.ensureGenres();
  });

  /** Genres that exist, plus whatever is currently chosen.
   *
   *  A filter outlives a rescan and a rescan can remove the genre it names. A
   *  native `<select>` whose value matches no option renders blank, which would
   *  leave the control claiming no filter while the list was still narrowed, so
   *  the chosen genre is offered whether or not the library still has it. */
  const genreOptions = $derived.by(() => {
    const options = [{ value: '', label: 'All genres' }];
    for (const genre of library.genres) options.push({ value: genre.name, label: genre.name });
    const chosen = library.songGenre;
    if (chosen !== '' && !options.some((option) => option.value === chosen)) {
      options.push({ value: chosen, label: `${chosen} (not in the library)` });
    }
    return options;
  });

  // A re-sort replaces the list under a scroll offset that belonged to the
  // previous order.
  $effect(() => {
    void library.generation;
    list?.reset();
  });

  /** The alphabet strip, but only where the list is actually alphabetical.
   *
   *  `letterStops` reads the list's own order and trusts it to be sorted by
   *  the key it is given — true for Title and Artist, nonsense for Added or
   *  Length. A strip over a date-sorted list would offer to jump to `M` and
   *  land somewhere arbitrary, so it is not offered at all. */
  const stops = $derived.by(() => {
    if (library.songSort === 'title') return letterStops(library.songs.map((t) => t.title));
    if (library.songSort === 'artist') return letterStops(library.songs.map((t) => t.artist));
    return [];
  });
  const activeLetter = $derived(letterAtIndex(stops, firstVisible));

  const direction = $derived(library.songsDesc ? 'Descending' : 'Ascending');
</script>

<LibraryShell
  title="Songs"
  list="songs"
  count={library.songs.length}
  noun="songs"
  emptyNote={library.songsFiltered ? 'No songs match these filters.' : null}
>
  {#snippet controls()}
    {#if library.songsTruncated}
      <!-- A list that stopped early must say so; otherwise its last row reads
           as the last track in the library. -->
      <p class="capped">First {library.songs.length} only</p>
    {/if}

    <!-- Compact pickers rather than a segmented control per axis: three
         segmented rows do not fit beside a search box, and a native select
         brings the platform's keyboard handling and type-ahead with it. -->
    <Select
      value={library.songGenre}
      options={genreOptions}
      onChange={(genre) => library.setSongGenre(genre)}
      label="Filter songs by genre"
    />
    <Select
      value={library.songQuality}
      options={qualities}
      onChange={(quality) => library.setSongQuality(quality)}
      label="Filter songs by format"
    />

    {#if library.songsFiltered}
      <button class="reset" onclick={() => library.clearSongFilters()}>Clear filters</button>
    {/if}

    <Select
      value={library.songSort}
      options={sorts}
      onChange={(sort) => library.setSongSort(sort)}
      label="Sort songs by"
    />
    <button
      class="dir"
      onclick={() => library.toggleSongDirection()}
      title={direction}
      aria-label="Sort direction: {direction}"
    >
      <span class="glyph" class:down={library.songsDesc}>
        <Icon name="chevronDown" size={15} />
      </span>
    </button>
  {/snippet}

  {#snippet browse()}
    <div class="body">
      <TrackList
        bind:this={list}
        bind:firstVisible
        tracks={library.songs}
        source="Songs"
        showArtwork
        showArtist
        label="Songs"
      />

      {#if stops.length > 0}
        <FastScroller
          {stops}
          active={activeLetter}
          onPick={(index) => list?.scrollToIndex(index)}
        />
      {/if}
    </div>
  {/snippet}
</LibraryShell>

<style>
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: 6px;
  }

  .dir {
    flex: none;
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  .dir:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* The glyph turns rather than being swapped for a second icon: one rotation
     is one transform, and transform is the only thing that animates cheaply
     in WebView2. */
  .glyph {
    display: grid;
    place-items: center;
    transform: rotate(180deg);
    transition: transform var(--t-fast) var(--ease-out);
  }

  .glyph.down {
    transform: rotate(0deg);
  }

  .capped {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-faint);
  }

  .reset {
    flex: none;
    padding: 0 11px;
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .reset:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .reset:active {
    scale: var(--press-scale);
  }
</style>
