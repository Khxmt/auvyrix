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
  import ContextMenu, { type ContextAction } from '../ContextMenu.svelte';
  import AlbumTagsDialog from './AlbumTagsDialog.svelte';
  import { input } from '../stores/input.svelte';

  let grid = $state<VirtualGrid<Album> | undefined>();
  let firstVisible = $state(0);

  $effect(() => {
    void library.ensureAlbums();
  });

  // A reloaded list is a different list under the same scroll offset: the grid
  // keeps its own copy of `scrollTop`, and a shorter list leaves it pointing
  // past the end, which paints nothing until the user scrolls. A query change
  // is a shorter list too, so results start from the top.
  $effect(() => {
    void library.generation;
    void ui.query;
    grid?.reset();
  });

  /** Albums matching the search box. Filtering here, in the page, is sound —
   *  unlike Songs, albums are an aggregate already loaded whole (see the
   *  store), so narrowing a few thousand rows costs nothing and needs no
   *  extra query. The result type stays albums: matches are on the album's
   *  own fields, and its tracks are reached by opening the tile. */
  const visible = $derived.by(() => {
    const q = ui.query.trim().toLowerCase();
    if (!q) return library.albums;
    return library.albums.filter(
      (album) =>
        album.album.toLowerCase().includes(q) ||
        album.artist.toLowerCase().includes(q) ||
        (album.year !== null && String(album.year).includes(q))
    );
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
  const stops = $derived(letterStops(visible.map((a) => a.album)));
  const activeLetter = $derived(letterAtIndex(stops, firstVisible));

  function open(album: Album, tile: HTMLElement) {
    // The tile's cover is where the detail screen's cover grows from.
    ui.detailArtOrigin = captureOrigin(tile.querySelector('[data-artwork]'));
    // The tile's own cover travels with the selection, so the detail screen's
    // hero has a picture to land on while its track list is still in flight.
    void library.openSelection({
      kind: 'album',
      album: album.album,
      artist: album.artist,
      artworkId: album.artwork_id
    });
  }

  /** The open right-click menu: where it was opened, on which album, and the
   *  tile itself — the anchor the shared-cover flight grows out of if the
   *  menu's Open entry is chosen. */
  let menu = $state<{ x: number; y: number; album: Album; anchor: HTMLElement } | null>(null);
  /** The album whose tags are open in the editor, if any. */
  let editing = $state<Album | null>(null);

  const actions = $derived.by(
    (): ContextAction<'open' | 'tags'>[] => [
      { value: 'open', label: t('album.open'), icon: 'album' },
      { value: 'tags', label: t('album.editTags'), icon: 'info', divider: true }
    ]
  );

  function openMenu(event: MouseEvent, album: Album) {
    event.preventDefault();
    event.stopPropagation();
    // Say the press opened a menu, so a finger lifting from a long press does
    // not also open the album underneath — see `input.menuOpened`.
    input.menuOpened(event);
    const anchor = event.currentTarget;
    if (!(anchor instanceof HTMLElement)) return;
    menu = { x: event.clientX, y: event.clientY, album, anchor };
  }

  function choose(value: 'open' | 'tags') {
    const current = menu;
    menu = null;
    if (current === null) return;
    if (value === 'open') open(current.album, current.anchor);
    else editing = current.album;
  }
</script>

<LibraryShell
  title={t('nav.albums')}
  list="albums"
  count={visible.length}
  noun="count.albums"
  scopedSearch
>
  {#snippet browse()}
    <div class="body">
      <VirtualGrid
        bind:this={grid}
        bind:firstVisible
        items={visible}
        key={(album) => `${album.album}\u0000${album.artist}`}
        minTileWidth={tileMin}
        captionHeight={54}
        label={t('nav.albums')}
      >
        {#snippet cell(album: Album, _index: number, edge: number)}
          <button
            class="tile"
            onclick={(e) => open(album, e.currentTarget)}
            oncontextmenu={(e) => openMenu(e, album)}
          >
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

{#if menu !== null}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    items={actions}
    heading={menu.album.album || t('common.unknownAlbum')}
    label={t('album.actions')}
    onChoose={choose}
    onClose={() => (menu = null)}
  />
{/if}

{#if editing !== null}
  <AlbumTagsDialog
    album={editing}
    onClose={() => (editing = null)}
    onSaved={(paths) => void library.tagsChanged(paths)}
  />
{/if}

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
