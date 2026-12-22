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

  import { untrack } from 'svelte';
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

  /** Scroll to a pixel offset and record where the viewport actually landed.
   *
   *  Read back rather than assumed. The viewport clamps a request past the end
   *  to `scrollHeight - clientHeight`, and a clamped request that lands where
   *  the scroll already was fires no `scroll` event at all — so storing the
   *  asked-for number leaves this state ahead of the real position, `first`
   *  ahead with it, and the window translated down by the difference: a band
   *  of empty rows above the list. The queue pane hit exactly that, following
   *  the playing track into the last screenful of the queue. */
  function scrollTo(top: number): number {
    if (!viewport) return 0;
    // No smooth behaviour anywhere here: a jump of several thousand rows
    // animated through every intervening row is both slow and useless.
    viewport.scrollTop = Math.max(0, top);
    // The landed offset is read into a local and returned from there rather
    // than read back out of `scrollTop`: this state is written here, and a
    // function that both writes and reads it hands its caller a subscription
    // to every scroll the user makes. See the note on `scrollToIndex`.
    const landed = viewport.scrollTop;
    scrollTop = landed;
    return landed;
  }

  /** Put a row at the top of the viewport. Used by the alphabet strip, and by
   *  a following list arriving at its row for the first time.
   *
   *  Untracked, because the callers are `$effect`s. Svelte tracks state read
   *  anywhere inside a running effect, including inside a method it calls, so
   *  an imperative method that reads `scrollTop` or `rowHeight` subscribes its
   *  caller to them. The browse screens call `reset()` from an effect that is
   *  meant to depend on `library.generation` alone — and a tracked read turned
   *  that into "reset on every scroll event": the wheel moved the list, the
   *  effect re-ran, and `reset()` put it straight back at row 0, so Songs,
   *  Albums, Artists and Genres could not be scrolled at all. The reset must
   *  depend on what the caller read, and nothing this list did on the way. */
  export function scrollToIndex(index: number) {
    untrack(() => {
      if (!viewport) return;
      const want = Math.max(0, index) * rowHeight;
      const landed = scrollTo(want);
      firstVisible = landed === want ? index : Math.floor(landed / rowHeight);
    });
  }

  /** Bring a row into view with `margin` rows of context, and leave the scroll
   *  exactly where it is when the row is already there.
   *
   *  What a list that *follows* something wants, as against the strip's jump.
   *  Playing down a queue moves the highlight one row at a time, and a pane
   *  that re-anchored the list on every track change would drag it out from
   *  under a reader once a song. This moves by the least that brings the row
   *  and its margin back inside the viewport — for a step past the bottom
   *  edge, one row — and by nothing at all the rest of the time.
   *
   *  The margin is capped against the viewport's own height: in a pane too
   *  short to hold the row plus its context either side, an uncapped margin
   *  would make both edges overflow at once and the two branches below would
   *  fight each other on every call. */
  export function revealIndex(index: number, margin = 2) {
    // Untracked for the same reason as `scrollToIndex`: the queue pane follows
    // the playing track from an `$effect`, and that effect must wake for a
    // track change, not for the reader's own scrolling.
    untrack(() => {
      if (!viewport || index < 0 || index >= items.length) return;
      const view = viewport.clientHeight;
      const pad = Math.min(margin * rowHeight, Math.max(0, (view - rowHeight) / 2));
      const top = index * rowHeight;
      const current = viewport.scrollTop;
      let landed: number;

      if (top - pad < current) landed = scrollTo(top - pad);
      else if (top + rowHeight + pad > current + view) {
        landed = scrollTo(top + rowHeight + pad - view);
      } else return;

      firstVisible = Math.floor(landed / rowHeight);
    });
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
