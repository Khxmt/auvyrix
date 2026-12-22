<script lang="ts">
  /** A playlist's cover mosaic, sliding through every random cover fetched.
   *
   *  The tile count comes from how many distinct covers the playlist actually
   *  has, not from the layout: a nine-tile grid card holding one album and
   *  eight placeholder glyphs is worse than that one album shown whole. A
   *  grid card uses 3x3 from nine covers, 2x2 from four, and a single
   *  full-bleed cover below that; a list row, a quarter of the size, uses 2x2
   *  from four and a single cover below that. Because the count never exceeds
   *  the covers available, every tile on every page is a real cover.
   *
   *  Covers arrive already shuffled from `playlist_artworks`. They are
   *  grouped into pages that fill the mosaic, and it advances one page at a
   *  time on a transform-only track; a partial last page wraps around the
   *  list so it stays full. A clone of the first page sits after the last, so
   *  the wrap slides one page forward like every other step and then snaps
   *  back with the transition disabled.
   *
   *  Each instance draws its own interval and starting phase, so a screen of
   *  playlists does not flip as one block. Reduced motion stops the
   *  auto-advance and the token durations collapse the slide to a frame, as
   *  everywhere else in the frontend. */

  import { untrack } from 'svelte';
  import Artwork from '../Artwork.svelte';
  import { preloadArtwork } from '../artwork';

  interface Props {
    /** Shuffled cover keys from the playlist's songs; may be short or empty. */
    artworks: string[];
    /** `list` is a 46px row thumbnail, `grid` a card-width cover. */
    variant: 'list' | 'grid';
  }

  let { artworks, variant }: Props = $props();

  /** Rendered edge of the mosaic, for scaling a tile's fallback glyph. The
   *  grid card is fluid (`minmax(190px, 1fr)` columns); this is its floor. */
  const EDGE = { list: 46, grid: 190 } as const;

  /** Each mosaic draws its own cadence and its own starting phase.
   *
   *  One shared interval made every playlist on screen flip at the same
   *  instant, which reads as the page redrawing rather than as a set of
   *  covers idling. The phase is random as well, so two playlists that
   *  happen to draw a similar interval still drift apart instead of pairing
   *  up a few steps in. */
  const SLIDE_MIN = 3400;
  const SLIDE_MAX = 7200;
  const slideInterval = SLIDE_MIN + Math.random() * (SLIDE_MAX - SLIDE_MIN);
  const slidePhase = Math.random() * slideInterval;

  let root = $state<HTMLElement | undefined>(undefined);
  let page = $state(0);
  let snapping = $state(false);
  let inView = $state(true);
  let reduceMotion = $state(false);
  let snapFrame = 0;

  /** Tiles per side: 3 and 2 are mosaics, 1 is a single cover. */
  const cols = $derived.by(() => {
    const total = artworks.length;
    if (variant === 'grid' && total >= 9) return 3;
    if (total >= 4) return 2;
    return 1;
  });

  const slots = $derived(cols * cols);
  const pageCount = $derived(
    artworks.length === 0 ? 1 : Math.max(1, Math.ceil(artworks.length / slots))
  );

  /** Cover keys per mosaic page. The index wraps around the list so a partial
   *  last page is still full; with `slots` never above the number of covers,
   *  that wrap is the only place a repeat can appear. */
  const pages = $derived.by(() => {
    const total = artworks.length;
    const out: (string | null)[][] = [];
    for (let p = 0; p < pageCount; p++) {
      const tiles: (string | null)[] = [];
      for (let i = 0; i < slots; i++) {
        tiles.push(total === 0 ? null : artworks[(p * slots + i) % total] ?? null);
      }
      out.push(tiles);
    }
    return out;
  });

  /** The first page is appended as a clone for a seamless forward wrap. */
  const trackPages = $derived(pageCount > 1 ? [...pages, pages[0] ?? []] : pages);

  /** Edge length of one tile, which is what scales its fallback glyph. */
  const tileSize = $derived(Math.round(EDGE[variant] / cols));

  $effect(() => {
    const query = window.matchMedia('(prefers-reduced-motion: reduce)');
    reduceMotion = query.matches;
    const onChange = () => (reduceMotion = query.matches);
    query.addEventListener('change', onChange);
    return () => query.removeEventListener('change', onChange);
  });

  // Only tick while the mosaic is on screen. The callback reads state via
  // closure rather than tracking it, so a slide does not restart the timer.
  $effect(() => {
    const el = root;
    if (!el || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        if (entry) inView = entry.isIntersecting;
      },
      { rootMargin: '120px 0px' }
    );
    observer.observe(el);
    return () => observer.disconnect();
  });

  // New covers mean a new shuffle: jump to the first page without animating.
  // The tile count can change with them, which makes the current page index
  // meaningless, so this runs on `slots` too.
  $effect(() => {
    void artworks;
    void slots;
    untrack(() => {
      if (page !== 0) snapToStart();
    });
  });

  // Every cover this mosaic will slide through is resolved and decoded up
  // front. `eager` on the tiles stops the browser skipping an <img> it has
  // clipped out of frame; this stops a page's first paint waiting on the IPC
  // round trip that turns a cache key into a URL.
  $effect(() => {
    for (const key of artworks) preloadArtwork(key);
  });

  // A chained timeout rather than an interval: the first step is offset by
  // this mosaic's phase, and the steps after it keep its own spacing.
  $effect(() => {
    const count = pageCount;
    if (count < 2 || !inView || reduceMotion) return;

    let timer = 0;
    const step = () => {
      // A hidden window or an in-flight snap skips this turn; the cycle
      // itself keeps running, so the next cover is one interval away rather
      // than waiting for the page to be looked at again.
      if (!document.hidden && !snapping) {
        if (page < count - 1) page += 1;
        else if (page === count - 1) page = count;
        else snapToStart();
      }
      timer = window.setTimeout(step, slideInterval);
    };

    timer = window.setTimeout(step, slidePhase + slideInterval);
    return () => window.clearTimeout(timer);
  });

  $effect(() => () => cancelAnimationFrame(snapFrame));

  function snapToStart() {
    snapping = true;
    page = 0;
    cancelAnimationFrame(snapFrame);
    snapFrame = requestAnimationFrame(() => {
      snapFrame = requestAnimationFrame(() => {
        snapping = false;
      });
    });
  }

  function onTransitionEnd(event: TransitionEvent) {
    if (event.target !== event.currentTarget || event.propertyName !== 'transform') return;
    if (pageCount > 1 && page === pageCount) snapToStart();
  }
</script>

<span bind:this={root} class="mosaic {variant}" aria-hidden="true">
  <span
    class="track"
    class:snapping
    style:transform="translateX(-{page * 100}%)"
    ontransitionend={onTransitionEnd}
  >
    {#each trackPages as pageArt, p (p)}
      <span class="page" class:two={cols === 2} class:three={cols === 3}>
        {#each pageArt as art, i (i)}
          <Artwork artworkId={art} fill eager size={tileSize} radius="0" />
        {/each}
      </span>
    {/each}
  </span>
</span>

<style>
  .mosaic {
    position: relative;
    flex: none;
    display: block;
    width: 46px;
    height: 46px;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    /* Shows through the 1px seams between tiles, and is all a playlist with
       no covers at all is left as. */
    background: var(--border);
  }

  .mosaic.grid {
    width: 100%;
    height: auto;
    aspect-ratio: 1;
  }

  .track {
    position: absolute;
    inset: 0;
    display: flex;
    /* Percentages are of the track, which `inset: 0` sizes to exactly one
       page, so a step moves the track by one page. */
    transition: transform var(--t-slow) var(--ease-in-out);
    /* The slide is the only thing moving in a list of these, and promoting
       the track keeps a card's nine decoded covers out of the repaint. */
    will-change: transform;
  }

  .track.snapping {
    transition: none;
  }

  /* Static rules per tile count rather than `repeat(var(--cols), ...)`: a
     custom property that fails to substitute in a track list is invalid at
     computed-value time, and the grid silently collapses to one column. */
  .page {
    flex: none;
    width: 100%;
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    gap: 1px;
  }

  .page.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-template-rows: repeat(2, minmax(0, 1fr));
  }

  .page.three {
    grid-template-columns: repeat(3, minmax(0, 1fr));
    grid-template-rows: repeat(3, minmax(0, 1fr));
  }
</style>
