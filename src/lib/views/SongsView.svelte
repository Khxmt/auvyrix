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
   *  Sorting and filtering belong to SQLite. Nothing here sorts, filters or groups;
   *  picking a sort or a filter re-asks. Narrowing fifty thousand rows in the
   *  page would mean paging all fifty thousand across the bridge to show three
   *  hundred. */

  import { t, tn } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import TrackList from '../TrackList.svelte';
  import FastScroller from '../FastScroller.svelte';
  import LibraryShell from './LibraryShell.svelte';
  import Select from '../settings/Select.svelte';
  import DuplicatesPanel from './DuplicatesPanel.svelte';
  import {
    library,
    type SongAdded,
    type SongQuality,
    type SongSort,
    type SongYear
  } from '../stores/library.svelte';
  import { letterAtIndex, letterStops } from '../letters';

  let list = $state<TrackList | undefined>();
  let firstVisible = $state(0);

  /** Whether the duplicate review is open. The review owns its own selection,
   *  confirmation and reporting — this screen only launches it, so that a
   *  task with an irreversible end is not an appendix to a 50k-row list. */
  let reviewing = $state(false);

  /** Open the review, scanning first when there is nothing to review yet.
   *
   *  The panel opens before the scan rather than after, so the wait is shown
   *  where its result will appear instead of in a button that looks stuck. */
  async function review() {
    reviewing = true;
    if (library.duplicates.length === 0 && !library.duplicatesLoading) {
      await library.findDuplicates();
    }
  }

  const sorts: { value: SongSort; label: string }[] = $derived([
    { value: 'title', label: t('field.title') },
    { value: 'artist', label: t('field.artist') },
    { value: 'album', label: t('field.album') },
    { value: 'added', label: t('field.added') },
    { value: 'duration', label: t('field.length') }
  ]);

  /** The format bands, named the way a listener would describe them rather
   *  than by the field they are decided from. */
  const qualities: { value: SongQuality; label: string }[] = $derived([
    { value: 'any', label: t('songs.allFormats') },
    { value: 'lossless', label: t('songs.lossless') },
    { value: 'hires', label: t('songs.hires') },
    { value: 'lossy', label: t('songs.lossy') }
  ]);

  const ages: { value: SongAdded; label: string }[] = $derived([
    { value: 'any', label: t('songs.anyAge') },
    { value: 'day', label: t('songs.addedDay') },
    { value: 'week', label: t('songs.addedWeek') },
    { value: 'month', label: t('songs.addedMonth') },
    { value: 'quarter', label: t('songs.addedQuarter') }
  ]);

  // The genre filter offers what the library actually holds, which is the genre
  // browse's own list — so the two can never disagree about which genres exist.
  $effect(() => {
    void library.ensureSongs();
    void library.ensureGenres();
    void library.ensureYears();
  });

  /** Genres that exist, plus whatever is currently chosen.
   *
   *  A filter outlives a rescan and a rescan can remove the genre it names. A
   *  native `<select>` whose value matches no option renders blank, which would
   *  leave the control claiming no filter while the list was still narrowed, so
   *  the chosen genre is offered whether or not the library still has it. */
  const genreOptions = $derived.by(() => {
    const options = [{ value: '', label: t('songs.allGenres') }];
    for (const genre of library.genres) options.push({ value: genre.name, label: genre.name });
    const chosen = library.songGenre;
    if (chosen !== '' && !options.some((option) => option.value === chosen)) {
      options.push({ value: chosen, label: t('songs.genreGone', { genre: chosen }) });
    }
    return options;
  });

  /** Years that exist, plus the chosen one, for the reason `genreOptions` has. */
  const yearOptions = $derived.by(() => {
    const options: { value: SongYear; label: string }[] = [
      { value: 'any', label: t('songs.allYears') }
    ];
    for (const year of library.years) {
      if (year === null) options.push({ value: 'none', label: t('songs.noYear') });
      else options.push({ value: `${year}`, label: String(year) });
    }
    const chosen = library.songYear;
    if (!options.some((option) => option.value === chosen)) {
      const label =
        chosen === 'none' ? t('songs.noYear') : t('songs.genreGone', { genre: chosen });
      options.push({ value: chosen, label });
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

  const direction = $derived(library.songsDesc ? t('songs.descending') : t('songs.ascending'));
</script>

<LibraryShell
  title={t('nav.songs')}
  list="songs"
  count={library.songs.length}
  noun="count.songs"
  emptyNote={library.songsFiltered ? t('songs.noMatch') : null}
>
  {#snippet controls()}
    {#if library.songsTruncated}
      <!-- A list that stopped early must say so; otherwise its last row reads
           as the last track in the library. -->
      <p class="capped">{t('songs.firstOnly', { count: library.songs.length })}</p>
    {/if}

    <!-- Compact pickers rather than a segmented control per axis: five
         segmented rows do not fit beside a search box, and a native select
         brings the platform's keyboard handling and type-ahead with it. -->
    <Select
      value={library.songGenre}
      options={genreOptions}
      onChange={(genre) => library.setSongGenre(genre)}
      label={t('songs.filterGenre')}
    />
    <Select
      value={library.songYear}
      options={yearOptions}
      onChange={(year) => library.setSongYear(year)}
      label={t('songs.filterYear')}
    />
    <Select
      value={library.songAdded}
      options={ages}
      onChange={(age) => library.setSongAdded(age)}
      label={t('songs.filterAdded')}
    />
    <Select
      value={library.songQuality}
      options={qualities}
      onChange={(quality) => library.setSongQuality(quality)}
      label={t('songs.filterFormat')}
    />

    {#if library.songsFiltered}
      <button class="reset" onclick={() => library.clearSongFilters()}>{t('songs.clearFilters')}</button>
    {/if}

    <Select
      value={library.songSort}
      options={sorts}
      onChange={(sort) => library.setSongSort(sort)}
      label={t('songs.sortBy')}
    />
    <button
      class="dir"
      onclick={() => library.toggleSongDirection()}
      title={direction}
      aria-label={t('songs.sortDirection', { direction })}
    >
      <span class="glyph" class:down={library.songsDesc}>
        <Icon name="chevronDown" size={15} />
      </span>
    </button>
    <!-- Icon and a count, not a sentence: the toolbar already carries five
         pickers and a direction toggle, and the button's job is to open a
         review that explains itself. -->
    <button
      class="dup"
      onclick={review}
      disabled={library.duplicatesLoading}
      title={library.duplicatesLoading
        ? t('songs.dupScanning')
        : library.duplicates.length > 0
          ? tn('songs.dupReview', library.duplicates.length)
          : t('songs.dupFindAll')}
      aria-label={library.duplicatesLoading ? t('songs.dupFinding') : t('songs.dupFind')}
    >
      <Icon name="copies" size={15} />
      {#if library.duplicates.length > 0}
        <span class="badge">{library.duplicates.length}</span>
      {/if}
    </button>
  {/snippet}

  {#snippet browse()}
    <div class="body">
      <TrackList
        bind:this={list}
        bind:firstVisible
        tracks={library.songs}
        source={t('nav.songs')}
        showArtwork
        showArtist
        label={t('nav.songs')}
      />

      {#if stops.length > 0}
        <FastScroller
          {stops}
          active={activeLetter}
          onPick={(index) => list?.scrollToIndex(index)}
        />
      {/if}
    </div>

    {#if reviewing}
      <DuplicatesPanel onClose={() => (reviewing = false)} />
    {/if}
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

  /* The duplicate review's launcher: the same square control as the sort
     direction, with a count once a scan has found something. */
  .dup {
    flex: none;
    position: relative;
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .dup:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .dup:active:not(:disabled) {
    scale: var(--press-scale);
  }

  .dup:disabled {
    opacity: 0.5;
  }

  /* Over the glyph's corner rather than beside it, so a found-duplicates count
     cannot widen the toolbar and reflow the pickers next to it. */
  .badge {
    position: absolute;
    top: -5px;
    right: -5px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: var(--r-full);
    background: var(--accent);
    color: var(--on-accent);
    font-size: 10px;
    font-weight: 700;
    line-height: 16px;
    font-variant-numeric: tabular-nums;
  }
</style>
