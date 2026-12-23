<script lang="ts">
  /** The background of the library pages: a gradient, or a photo under a scrim.
   *
   *  Mounted by the shell inside `<main>`, so it ends at the nav rail, the title
   *  bar and the now-playing bar. Those keep their own backing, which is what
   *  the transparency setting clears for Windows' material to show through.
   *
   *  Nothing here moves with the lists. The blur and the scrim are static, and a
   *  new photo arrives by opacity alone. */

  import { gradientColors, settings } from './stores/settings.svelte';
  import { background } from './stores/background.svelte';

  interface Props {
    /** The window is showing something else edge to edge. */
    hidden?: boolean;
  }

  let { hidden = false }: Props = $props();

  const stored = $derived(settings.background);
  const colors = $derived(gradientColors(stored));
  const photo = $derived(stored.mode === 'wallpaper' ? background.photo : null);

  /** The photo that has been decoded, by address. The gradient stays under a
   *  photo until then, and comes back if the file cannot be read. */
  let ready = $state<string | null>(null);
</script>

<div class="bg" class:hidden aria-hidden="true">
  <div
    class="gradient"
    style:--a={colors.a}
    style:--b={colors.b}
    style:--amount="{stored.strength_pct}%"
  ></div>
  {#if photo}
    {#key photo.url}
      <div
        class="photo"
        class:ready={ready === photo.url}
        style:--fade="{stored.fade_pct}%"
        style:--blur="{stored.blur_px}px"
      >
        <img
          src={photo.url}
          alt=""
          decoding="async"
          draggable="false"
          onload={() => (ready = photo.url)}
          onerror={() => (ready = null)}
        />
      </div>
    {/key}
  {/if}
</div>

<style>
  /* Behind the page by a negative z-index rather than the page above it by a
     positive one: a stacking context around the pages would trap their dialogs
     under the now-playing bar. The shell isolates instead, as it does for the
     cover. */
  .bg {
    position: absolute;
    inset: 0;
    z-index: -1;
    overflow: hidden;
    background: var(--bg-sunken);
    pointer-events: none;
    transition: opacity var(--t-med) var(--ease-out);
  }

  .bg.hidden {
    opacity: 0;
  }

  .bg > div {
    position: absolute;
    inset: 0;
  }

  /* Over the page's own surface, so a colour picked for the dark theme is a
     tint of the light one too and never a slab of itself. */
  .gradient {
    background:
      radial-gradient(
        120% 95% at 0% 0%,
        color-mix(in oklab, var(--a) var(--amount), transparent),
        transparent 64%
      ),
      radial-gradient(
        110% 95% at 100% 100%,
        color-mix(in oklab, var(--b) var(--amount), transparent),
        transparent 66%
      );
  }

  .photo {
    background: var(--bg-sunken);
    opacity: 0;
    transition: opacity var(--t-slow) var(--ease-out);
  }

  .photo.ready {
    opacity: 1;
  }

  /* Reaching past the frame by more than the blur does, so that its faded edge
     falls outside. */
  img {
    position: absolute;
    inset: calc(var(--blur) * -2);
    width: calc(100% + var(--blur) * 4);
    height: calc(100% + var(--blur) * 4);
    object-fit: cover;
    filter: blur(var(--blur));
  }

  .photo::after {
    content: '';
    position: absolute;
    inset: 0;
    background: color-mix(in oklab, var(--bg-sunken) var(--fade), transparent);
  }
</style>
