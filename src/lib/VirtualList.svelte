<script lang="ts" generics="T">
  /** A fixed-height virtualized list.
   *
   *  Only the visible window plus overscan is in the DOM; a spacer carries the
   *  full height so the scrollbar is honest about how long the list is. Rows
   *  must be a fixed height for that to work — a measured-height list would
   *  need a second pass per row and could not size its scrollbar until it had
   *  rendered everything, which is the thing being avoided.
   *
   *  The window is positioned with `transform`, not `top`: translating keeps
   *  the scroll on the compositor, and in WebView2 that is the difference
   *  between 60 fps and visible tearing on a 50k-row list. */

  import type { Snippet } from 'svelte';

  interface Props {
    items: T[];
    /** Row height in pixels. Must match what `row` actually renders. */
    rowHeight: number;
    /** Rows rendered beyond each edge of the viewport. */
    overscan?: number;
    /** Keeps rows keyed across updates; without it Svelte recycles by index
     *  and a scrolled list re-renders every row on any change. */
    key: (item: T, index: number) => string;
    row: Snippet<[T, number]>;
    /** Index of the first visible row, for an alphabet strip to follow. */
    firstVisible?: number;
    /** Space below the last row, so a floating control does not cover it. */
    padBottom?: number;
    label?: string;
  }

  let {
    items,
    rowHeight,
    overscan = 6,
    key,
    row,
    firstVisible = $bindable(0),
    padBottom = 0,
    label
  }: Props = $props();

  let viewport = $state<HTMLDivElement | undefined>();
  let scrollTop = $state(0);
  let viewportH = $state(600);

  const first = $derived(Math.max(0, Math.floor(scrollTop / rowHeight) - overscan));
  const count = $derived(Math.ceil(viewportH / rowHeight) + overscan * 2);
  const slice = $derived(items.slice(first, first + count));

  function onScroll() {
    if (!viewport) return;
    scrollTop = viewport.scrollTop;
    firstVisible = Math.floor(scrollTop / rowHeight);
  }

  /** Put a row at the top of the viewport. Used by the alphabet strip. */
  export function scrollToIndex(index: number) {
    if (!viewport) return;
    const top = Math.max(0, index) * rowHeight;
    // No smooth behaviour: a jump of several thousand rows animated through
    // every intervening row is both slow and useless — the point of the strip
    // is to arrive.
    viewport.scrollTop = top;
    scrollTop = top;
    firstVisible = index;
  }

  /** Back to the top, for when the list itself is replaced. */
  export function reset() {
    scrollToIndex(0);
  }

  /** Dev-only: shout when the parent is not constraining this list's height.
   *
   *  The viewport sizes itself with `flex: 1; min-height: 0`, which only works
   *  inside a flex column. In a block parent it grows to the spacer's full
   *  height instead, and then every single row renders — silently, because the
   *  screen still looks right until the list is long enough to stutter. That
   *  shipped once, on the Folders view. A viewport taller than 200 rows is not
   *  a viewport. */
  $effect(() => {
    if (!import.meta.env.DEV) return;
    if (viewportH > rowHeight * 200) {
      console.warn(
        `VirtualList "${label ?? 'unlabelled'}" has a ${Math.round(viewportH)}px viewport ` +
          `(${Math.round(viewportH / rowHeight)} rows): its parent is not a flex column, ` +
          'so virtualization is doing nothing.'
      );
    }
  });
</script>

<div
  class="viewport"
  bind:this={viewport}
  bind:clientHeight={viewportH}
  onscroll={onScroll}
  role="list"
  aria-label={label}
>
  <div class="spacer" style:height="{items.length * rowHeight + padBottom}px">
    <div class="window" style:transform="translateY({first * rowHeight}px)">
      {#each slice as item, i (key(item, first + i))}
        <div class="row" style:height="{rowHeight}px" role="listitem">
          {@render row(item, first + i)}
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
    /* Bleed the inline padding so a row's hover background reaches past the
       content column without the scrollbar sitting on top of it. */
    margin-inline: -6px;
    padding-inline: 6px;
  }

  .spacer {
    position: relative;
  }

  .window {
    position: absolute;
    inset-inline: 0;
    top: 0;
    will-change: transform;
  }

  .row {
    overflow: hidden;
  }
</style>
