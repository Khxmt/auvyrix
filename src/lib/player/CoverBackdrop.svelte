<script lang="ts">
  /** The playing cover, behind the whole window.
   *
   *  Mounted by the shell rather than by the player, because it reaches
   *  further than the player does: under the title bar and under the nav rail,
   *  so the window carries one continuous background instead of the artwork
   *  stopping against a dark frame on two sides. The surfaces above it wear a
   *  scrim of the window backing for as long as it is up — see
   *  `.shell.art-window` in `App.svelte`.
   *
   *  Three bands down the screen:
   *
   *    - the cover itself, unblurred and edge to edge, across the artwork;
   *    - a fade out of it where the title sits;
   *    - below that, a heavy blur of the same cover: its own colours and
   *      nothing more, carrying the transport.
   *
   *  Two `<img>` of one URL, so the browser decodes it once, and both filters
   *  and the mask are static — the whole background composites once and none
   *  of it is on the animation path with the player's deck. */

  import { artworkUrl } from '../artwork';
  import { playlist } from '../stores/playlist.svelte';
  import { library } from '../stores/library.svelte';

  interface Props {
    /** The player is on its way out, so the art leaves with it. */
    closing?: boolean;
  }

  let { closing = false }: Props = $props();

  /** The list's own row first and the library's second, for the reason
   *  `views/PlayerView.svelte` sets out where it derives the same thing: the
   *  library's row is fetched from the engine's event, which lands an event
   *  after the playlist has already moved, so reading it first shows the
   *  previous track's cover for the frames in between. */
  const artworkId = $derived(
    playlist.current?.artwork_id ?? library.nowPlaying?.artwork_id ?? null
  );

  let url = $state<string | null>(null);

  // The 720px rendition: the sharp band is the full width of the window, and
  // the player has already warmed this one for its own hero, so it is free.
  $effect(() => {
    const key = artworkId;
    if (!key) {
      url = null;
      return;
    }
    let current = true;
    artworkUrl(key, true).then((resolved) => {
      if (current) url = resolved;
    });
    return () => {
      current = false;
    };
  });
</script>

{#if url}
  <div class="art" class:closing aria-hidden="true">
    <img class="wash" src={url} alt="" />
    <img class="sharp" src={url} alt="" />
  </div>
{/if}

<style>
  /* Fixed to the window, and painting the base colour under the art: with the
     surfaces above it translucent, this is what the window is made of, and a
     gap in it would show the desktop through a Mica backdrop. */
  .art {
    position: fixed;
    inset: 0;
    z-index: -1;
    overflow: hidden;
    background: var(--bg-base);
    pointer-events: none;
    /* The whole layer, base colour included, so there is nothing to see
       arriving: underneath is the window backing, which is the same colour by
       definition (see `--bg-window` in tokens.css). */
    animation: cover-in var(--t-med) var(--ease-out);
  }

  @keyframes cover-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  /* Leaving is the other way round: the layers go and the base colour stays.
     By the time the shell drops the scrim off the rail and the title bar,
     what is behind them is already flat base colour, so they come back to
     opaque without a step. */
  .art img,
  .art::after,
  .art::before {
    transition: opacity var(--t-med) var(--ease-out);
  }

  .art.closing img,
  .art.closing::after,
  .art.closing::before {
    opacity: 0;
  }

  .art img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  /* Band three, and the floor under all of them: the cover's colours with the
     cover blurred out of them. Scaled so the blur's own faded edge falls
     outside the clip instead of showing as a pale border. */
  .wash {
    filter: blur(52px) saturate(1.6);
    scale: 1.3;
    opacity: 0.85;
  }

  /* Band one, and band two is the mask ending it: the cover itself, not
     blurred, gone again before it reaches the title. The stops are fractions
     of the window rather than of the player, which is why they sit a little
     higher than they read. */
  .sharp {
    opacity: 0.85;
    -webkit-mask-image: linear-gradient(to bottom, #000 0%, #000 48%, transparent 64%);
    mask-image: linear-gradient(to bottom, #000 0%, #000 48%, transparent 64%);
  }

  /* Enough at the very top for the title bar, almost nothing across the art,
     and rising again under the title and the transport — but never reaching
     the base colour, because the bottom band is meant to be the cover's
     colours, not an absence of them. */
  .art::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(
      to bottom,
      color-mix(in oklab, var(--bg-base) 34%, transparent) 0%,
      color-mix(in oklab, var(--bg-base) 8%, transparent) 18%,
      color-mix(in oklab, var(--bg-base) 20%, transparent) 55%,
      color-mix(in oklab, var(--bg-base) 48%, transparent) 72%,
      color-mix(in oklab, var(--bg-base) 58%, transparent) 100%
    );
  }

  /* The gradient axis reaching the window, over the scrim rather than instead
     of it, exactly as it does in the player. `none` at gradient: off, which
     costs no paint. */
  .art::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: 1;
    background: var(--surface-gradient);
  }
</style>
