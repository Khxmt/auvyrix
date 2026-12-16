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
   *  Sorting belongs to SQLite, which has an index per order. Nothing here
   *  sorts, filters or groups; picking a sort re-asks. */

  import Icon from '../icons/Icon.svelte';
  import TrackList from '../TrackList.svelte';
  import FastScroller from '../FastScroller.svelte';
  import LibraryShell from './LibraryShell.svelte';
  import SegmentedControl from '../settings/SegmentedControl.svelte';
  import { library, type SongSort } from '../stores/library.svelte';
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

  $effect(() => {
    void library.ensureSongs();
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

<LibraryShell title="Songs" list="songs" count={library.songs.length} noun="songs">
  {#snippet controls()}
    <SegmentedControl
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
    {#if library.songsTruncated}
      <!-- A list that stopped early must say so; otherwise its last row reads
           as the last track in the library. -->
      <p class="capped">First {library.songs.length} only</p>
    {/if}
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
</style>
