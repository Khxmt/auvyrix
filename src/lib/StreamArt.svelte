<script lang="ts">
  /** The picture of something streamed, fetched when it comes into view.
   *
   *  `Artwork` draws a key that is already known. Something found at a source
   *  has none yet, so this asks for it, and only once the tile is on screen or
   *  about to be: a shelf is wider than the window, and most of it is never
   *  scrolled to. */

  import Artwork from './Artwork.svelte';
  import type { IconName } from './icons/paths';
  import { knownStreamCover, streamCover } from './artwork';

  interface Props {
    /** `archive/<id>`: an album or an artist. */
    itemKey: string;
    /** Whose picture to use when it has none: a concert's artist. */
    fallbackKey?: string | null;
    /** Edge in pixels. With `fill`, only the size of the stand-in glyph. */
    size?: number;
    fill?: boolean;
    radius?: string;
    fallback?: IconName;
  }

  let {
    itemKey,
    fallbackKey = null,
    size = 160,
    fill = false,
    radius,
    fallback = 'album'
  }: Props = $props();

  /** Pauses before asking again when a picture could not be had, in ms. One
   *  request in many fails at a busy source and works a moment later. */
  const RETRIES = [3_000, 10_000, 30_000];

  let box = $state<HTMLDivElement | undefined>();
  let artworkId = $state<string | null>(null);

  $effect.pre(() => {
    artworkId = knownStreamCover(itemKey) ?? null;
  });

  $effect(() => {
    const [key, other] = [itemKey, fallbackKey];
    if (!box || knownStreamCover(key) !== undefined) return;
    const gone = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const find = async (attempt = 0) => {
      const id = await streamCover(key, other, gone.signal);
      if (gone.signal.aborted) return;
      artworkId = id;
      const pause = RETRIES[attempt];
      // Known by now, unless asking failed.
      if (knownStreamCover(key) === undefined && pause !== undefined) {
        timer = setTimeout(() => void find(attempt + 1), pause);
      }
    };
    const watcher = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        watcher.disconnect();
        void find();
      },
      { rootMargin: '160px' }
    );
    watcher.observe(box);
    return () => {
      watcher.disconnect();
      clearTimeout(timer);
      gone.abort();
    };
  });
</script>

<div class="box" class:fill bind:this={box} style:--edge="{size}px">
  <Artwork {artworkId} {size} {radius} {fallback} fill />
</div>

<style>
  .box {
    flex: none;
    width: var(--edge);
    height: var(--edge);
  }

  .box.fill {
    width: 100%;
    height: 100%;
  }
</style>
