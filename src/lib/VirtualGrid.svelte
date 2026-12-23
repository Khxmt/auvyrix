<script lang="ts" generics="T">
  /** A virtualized grid of square tiles — the album and artist browse.
   *
   *  Same contract as `VirtualList`: fixed geometry, a spacer carrying the
   *  full height, and a window moved with `transform`. The extra work here is
   *  that the column count depends on the measured width, so a tile's size is
   *  computed rather than declared, and the cell snippet is told what size it
   *  was given.
   *
   *  Deliberately not CSS grid with `auto-fill`: the row height has to be
   *  known in script to work out which rows are visible, and reading it back
   *  from a laid-out grid means a layout pass per scroll frame. */

  import { untrack } from 'svelte';
  import type { Snippet } from 'svelte';
  import { listKeys } from './list-keys';

  interface Props {
    items: T[];
    /** Smallest acceptable tile width; the real width divides the row evenly. */
    minTileWidth?: number;
    /** Height of the caption under each tile. */
    captionHeight?: number;
    gap?: number;
    /** Rows of tiles rendered beyond each edge of the viewport. */
    overscan?: number;
    key: (item: T, index: number) => string;
    /** Rendered per tile, with the item, its index, and the tile edge in px. */
    cell: Snippet<[T, number, number]>;
    /** Index of the first item in the first visible row. */
    firstVisible?: number;
    label?: string;
  }

  let {
    items,
    minTileWidth = 164,
    captionHeight = 52,
    gap = 16,
    overscan = 2,
    key,
    cell,
    firstVisible = $bindable(0),
    label
  }: Props = $props();

  let viewport = $state<HTMLDivElement | undefined>();
  let scrollTop = $state(0);
  let viewportH = $state(600);
  let viewportW = $state(900);

  /** Columns that fit, and the tile edge that divides the row exactly. The
   *  tiles grow to fill the row rather than leaving a ragged gutter. */
  const columns = $derived(
    Math.max(1, Math.floor((viewportW + gap) / (minTileWidth + gap)))
  );
  const tileEdge = $derived(Math.floor((viewportW - gap * (columns - 1)) / columns));
  const rowHeight = $derived(tileEdge + captionHeight + gap);
  const rowCount = $derived(Math.ceil(items.length / columns));

  const firstRow = $derived(Math.max(0, Math.floor(scrollTop / rowHeight) - overscan));
  const rowsShown = $derived(Math.ceil(viewportH / rowHeight) + overscan * 2);
  const firstIndex = $derived(firstRow * columns);
  const slice = $derived(items.slice(firstIndex, firstIndex + rowsShown * columns));

  function onScroll() {
    if (!viewport) return;
    scrollTop = viewport.scrollTop;
    firstVisible = Math.floor(scrollTop / rowHeight) * columns;
  }

  /** Scroll so the row holding `index` is at the top.
   *
   *  Untracked, and the landed offset read into a local rather than back out
   *  of `scrollTop` — see the note on `VirtualList.scrollToIndex`. The grid
   *  leaks more than the list would: `rowHeight` here is derived from the
   *  measured width, so a caller that tracked this would wake on every window
   *  resize as well as every scroll. */
  export function scrollToIndex(index: number) {
    untrack(() => {
      if (!viewport) return;
      const want = Math.floor(Math.max(0, index) / columns) * rowHeight;
      viewport.scrollTop = want;
      // The real position, not the asked-for one — see the note in
      // `VirtualList.scrollToIndex`: a request past the end is clamped, and a
      // clamped request that changes nothing fires no `scroll` event to correct
      // this state afterwards.
      const landed = viewport.scrollTop;
      scrollTop = landed;
      firstVisible = landed === want ? index : Math.floor(landed / rowHeight) * columns;
    });
  }

  /** Bring the row holding `index` into view, moving by the least that does it.
   *  See `VirtualList.revealIndex`. */
  function revealIndex(index: number) {
    if (!viewport) return;
    const top = Math.floor(index / columns) * rowHeight;
    const view = viewport.clientHeight;
    const current = viewport.scrollTop;
    if (top < current) viewport.scrollTop = top;
    else if (top + rowHeight > current + view) viewport.scrollTop = top + rowHeight - view;
    else return;
    // Not left to the scroll event, which arrives a frame after the caller
    // wants to focus the tile.
    onScroll();
  }

  /** See the same guard in `VirtualList`. */
  $effect(() => {
    if (!import.meta.env.DEV) return;
    if (viewportH > rowHeight * 200) {
      console.warn(
        `VirtualGrid "${label ?? 'unlabelled'}" has a ${Math.round(viewportH)}px viewport: ` +
          'its parent is not a flex column, so virtualization is doing nothing.'
      );
    }
  });

  export function reset() {
    scrollToIndex(0);
  }
</script>

<div
  class="viewport"
  bind:this={viewport}
  bind:clientHeight={viewportH}
  bind:clientWidth={viewportW}
  onscroll={onScroll}
  {@attach listKeys({ count: () => items.length, columns: () => columns, reveal: revealIndex })}
  role="list"
  aria-label={label}
>
  <div class="spacer" style:height="{rowCount * rowHeight}px">
    <div
      class="window"
      style:transform="translateY({firstRow * rowHeight}px)"
      style:grid-template-columns="repeat({columns}, {tileEdge}px)"
      style:gap="{gap}px"
    >
      {#each slice as item, i (key(item, firstIndex + i))}
        <div class="cell" style:height="{tileEdge + captionHeight}px" role="listitem" data-index={firstIndex + i}>
          {@render cell(item, firstIndex + i, tileEdge)}
        </div>
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .spacer {
    position: relative;
  }

  .window {
    position: absolute;
    inset-inline: 0;
    top: 0;
    display: grid;
    will-change: transform;
  }

  .cell {
    min-width: 0;
  }

  /* Inside the edge: the viewport clips a ring drawn outside the first column. */
  .cell :global(:focus-visible) {
    outline-offset: -2px;
  }
</style>
