<script lang="ts">
  /** Album art for a key, with an honest placeholder when there is none.
   *
   *  The image is always the cached thumbnail, never the source file: a grid
   *  of 4000-pixel covers decoded at full resolution is how a browse screen
   *  runs out of memory. `src/lib/artwork.ts` resolves the key. */

  import Icon from './icons/Icon.svelte';
  import type { IconName } from './icons/paths';
  import { artworkUrl, knownArtworkUrl } from './artwork';

  interface Props {
    /** Thumbnail cache key, or null for a track with no art. */
    artworkId: string | null;
    /** Rendered edge length in pixels; also scales the fallback glyph. */
    size?: number;
    /** Fill the parent instead of taking `size` as the box.
     *
     *  For a box whose size is a skin token rather than a number — the
     *  now-playing bar's cover is `--art-size-bar`, which the skins set
     *  anywhere from 36px to 72px — so the token keeps owning the geometry
     *  and `size` only scales the fallback glyph. */
    fill?: boolean;
    /** Glyph drawn when there is no art. */
    fallback?: IconName;
    /** Tile corner radius. Defaults to the skin's artwork radius. */
    radius?: string;
    /** Ask for the 720px rendition instead of the 320px thumbnail. For
     *  surfaces rendered several hundred CSS px across — the player's
     *  covers — where the thumbnail upscaled reads as blur. The small
     *  rendition still paints first when it is already known, and swaps
     *  up when the large one lands, so opening the player never flashes
     *  an empty box while the larger file decodes. */
    large?: boolean;
    /** Load the image immediately instead of lazily.
     *
     *  For a tile the browser cannot see is coming: the playlist mosaic keeps
     *  its next pages inside an `overflow: hidden` box, translated out of
     *  frame, and a lazy `<img>` there never intersects the viewport — the
     *  cover would only start loading once the slide had already uncovered
     *  it, so the tile slid in empty. A handful of 320px thumbnails per
     *  mosaic is a cheap thing to load up front. */
    eager?: boolean;
    class?: string;
  }

  let {
    artworkId,
    size = 160,
    fill = false,
    fallback = 'album',
    radius = 'var(--art-radius)',
    large = false,
    eager = false,
    class: className = ''
  }: Props = $props();

  let url = $state<string | null>(null);

  // `$effect.pre`, not `$effect`: it runs before the DOM is updated, so a key
  // already in the memo paints its cover on the first frame instead of
  // flashing the placeholder — which a grid does every time a tile scrolls
  // back into view.
  $effect.pre(() => {
    const key = artworkId;
    if (!key) {
      url = null;
      return;
    }

    const known = knownArtworkUrl(key, large);
    if (known !== undefined) {
      url = known;
      return;
    }

    // The key can change while a request is in flight — a recycled grid cell
    // does exactly that — so a late answer for the previous key is dropped
    // rather than painted over the new one.
    let current = true;

    if (large) {
      // Progressive swap: paint the small rendition now if it is known (or
      // fetch it for the same purpose), then replace it when the large
      // rendition resolves. The swap does not restart the img fade — the
      // CSS animation belongs to the element, not the `src`.
      const knownSmall = knownArtworkUrl(key, false);
      url = knownSmall ?? null;
      if (knownSmall === undefined) {
        void artworkUrl(key, false).then((small) => {
          if (current && url === null) url = small;
        });
      }
    } else {
      url = null;
    }

    artworkUrl(key, large).then((resolvedUrl) => {
      if (current) url = resolvedUrl;
    });
    return () => {
      current = false;
    };
  });
</script>

<!-- `data-artwork` is the deliberate hook a parent measures for the
     shared-element transition: the class names here are this component's own
     business and may change, the attribute is a contract. -->
<div
  class="art {className}"
  class:fill
  data-artwork
  style:--edge="{size}px"
  style:--radius={radius}
>
  {#if url}
    <!-- `draggable="false"` because an <img> is draggable by default, and the
         cover is a surface here rather than a file: in the mini player it is
         the window's drag handle, and in a grid a ghost image torn off a tile
         is the one thing a press-and-move there must not produce. -->
    <img
      src={url}
      alt=""
      loading={eager ? 'eager' : 'lazy'}
      decoding="async"
      draggable="false"
    />
  {:else}
    <span class="empty">
      <Icon name={fallback} size={Math.round(size * 0.34)} weight={1.3} />
    </span>
  {/if}
</div>

<style>
  .art {
    position: relative;
    flex: none;
    width: var(--edge);
    height: var(--edge);
    border-radius: var(--radius);
    overflow: hidden;
    background: var(--bg-elevated);
  }

  .art.fill {
    width: 100%;
    height: 100%;
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    /* Opacity only: a cover fading in must not cost a layout pass, and a grid
       is doing this for a dozen tiles at once while scrolling. */
    animation: fade var(--t-med) var(--ease-out);
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }
</style>
