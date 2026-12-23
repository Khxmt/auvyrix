<script lang="ts">
  /** The album grid: the library's front door.
   *
   *  Virtualized, because a tile is an image and a 4000-album grid with every
   *  tile in the DOM is a 4000-element layout on every scroll frame. */

  import { t } from '../i18n/index.svelte';
  import Artwork from '../Artwork.svelte';
  import VirtualGrid from '../VirtualGrid.svelte';
  import FastScroller from '../FastScroller.svelte';
  import LibraryShell from './LibraryShell.svelte';
  import type { Album } from '../ipc';
  import { library } from '../stores/library.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import { captureOrigin } from '../shared-art';
  import { letterAtIndex, letterStops } from '../letters';
  import { tokenPx } from '../tokens';

  let grid = $state<VirtualGrid<Album> | undefined>();
  let firstVisible = $state(0);

  $effect(() => {
    void library.ensureAlbums();
  });

  // A reloaded list is a different list under the same scroll offset: the grid
  // keeps its own copy of `scrollTop`, and a shorter list leaves it pointing
  // past the end, which paints nothing until the user scrolls.
  $effect(() => {
    void library.generation;
    grid?.reset();
  });

  /** Tile size is the skin's to set — Deck exists to show large artwork and
   *  Mono to fit as much on screen as possible — but the grid needs a number
   *  before layout, so the token is read rather than applied. Re-read when the
   *  skin or the density changes, which is when its value changes. */
  const tileMin = $derived.by(() => {
    void settings.skin;
    void settings.density;
    return tokenPx('--art-tile-min', 168);
  });

  // Albums come back sorted by name, so the stops are one pass over the list.
  const stops = $derived(letterStops(library.albums.map((a) => a.album)));
  const activeLetter = $derived(letterAtIndex(stops, firstVisible));

  function open(album: Album, event: MouseEvent) {
    // The tile's cover is where the detail screen's cover grows from.
    ui.detailArtOrigin = captureOrigin(
      (event.currentTarget as HTMLElement).querySelector('[data-artwork]')
    );
    // The tile's own cover travels with the selection, so the detail screen's
    // hero has a picture to land on while its track list is still in flight.
    void library.openSelection({
      kind: 'album',
      album: album.album,
      artist: album.artist,
      artworkId: album.artwork_id
    });
  }
</script>

<LibraryShell title={t('nav.albums')} list="albums" count={library.albums.length} noun="count.albums">
  {#snippet browse()}
    <div class="body">
      <VirtualGrid
        bind:this={grid}
        bind:firstVisible
        items={library.albums}
        key={(album) => `${album.album}\u0000${album.artist}`}
        minTileWidth={tileMin}
        captionHeight={54}
        label={t('nav.albums')}
      >
        {#snippet cell(album: Album, _index: number, edge: number)}
          <button class="tile" onclick={(e) => open(album, e)}>
            <Artwork artworkId={album.artwork_id} size={edge} />
            <span class="caption">
              <span class="name truncate">{album.album || t('common.unknownAlbum')}</span>
              <span class="by truncate">
                {album.artist || t('common.unknownArtist')}{album.year ? ` · ${album.year}` : ''}
              </span>
            </span>
          </button>
        {/snippet}
      </VirtualGrid>

      <FastScroller
        {stops}
        active={activeLetter}
        onPick={(index) => grid?.scrollToIndex(index)}
      />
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

  .tile {
    display: flex;
    flex-direction: column;
    gap: 7px;
    width: 100%;
    text-align: left;
    /* Scale only: the tile's box stays where the grid put it, so hovering a
       row of covers costs no layout. */
    transition: scale var(--t-fast) var(--ease-spring);
  }

  .tile:hover {
    scale: 1.025;
  }

  .tile:active {
    scale: var(--press-scale);
  }

  .caption {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .name {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .by {
    font-size: 11px;
    color: var(--text-faint);
  }
</style>
