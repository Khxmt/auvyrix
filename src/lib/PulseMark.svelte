<script lang="ts">
  /** The Auvyrix mark, lit like an RGB LED.
   *
   *  One glyph — `icons.pulse` — drawn once per hue and cross-faded, so the
   *  colour cycles and the whole mark breathes while **only `opacity` moves**.
   *  That is the rule this codebase animates by (`docs/ui-skins.md`): a hue
   *  sweep written as an animated `color`, `filter: hue-rotate()` or an
   *  animated gradient repaints the glyph every frame, and WebView2 drops
   *  frames doing it. Stacked layers stay on the compositor, which is the same
   *  reason `dsp/Led.svelte` builds a lamp out of three of them.
   *
   *  The stack is ordered so there is always an opaque layer underneath the one
   *  fading in: each layer holds full opacity through its own slot and the next
   *  layer's fade-in above it, then drops to zero at the instant it is fully
   *  covered. Two colours are visible at a time and nothing ever thins out, so
   *  the brightness the eye reads is the breath's and only the breath's.
   *
   *  Decorative throughout: every surface that uses it says what it is in text
   *  beside it, so the whole thing is hidden from assistive technology. */

  import Icon from './icons/Icon.svelte';

  interface Props {
    /** Edge of the square the glyph is drawn in, in pixels. */
    size?: number;
    /** Stroke width at the 24px grid, as `Icon` takes it. */
    weight?: number;
    /** Light it. False draws one still glyph in the accent — which is what
     *  Settings' switch turns off, and what reduced motion resolves to. */
    breathing?: boolean;
    /** Add a blurred copy behind, for the bloom around a lamp set into a dark
     *  surface. Worth it on the player's deck, too heavy in a 36px title bar.
     *  The blur itself never changes; only the opacity over it does. */
    glow?: boolean;
  }

  let { size = 18, weight = 1.8, breathing = false, glow = false }: Props = $props();

  /** The hues it cycles, in the order it cycles them.
   *
   *  The project's own lamp palette (`LED_PRESETS` in the settings store) taken
   *  round the wheel rather than an `hsl()` sweep: these are the six colours
   *  already chosen to stay a recognisable hue at a dozen pixels against both
   *  themes' surfaces, and a mechanical sweep spends a third of its time in
   *  yellows that wash out on the light theme. Original values — see
   *  CONTRIBUTING.md on provenance. */
  const HUES = ['#4ade80', '#2dd4bf', '#60a5fa', '#a78bfa', '#f472b6', '#fb923c'];

  /** Seconds for one trip round `HUES`, and for one dim-bright-dim. The breath
   *  divides the cycle exactly, so the two never drift into a slow beat
   *  against each other. */
  const CYCLE = 12;
  const BREATH = 3;
</script>

{#snippet stack()}
  {#each HUES as hue, i (hue)}
    <span class="layer" style:color={hue} style:animation-delay="{(i * CYCLE) / HUES.length}s">
      <Icon name="pulse" {size} {weight} />
    </span>
  {/each}
{/snippet}

<span
  class="mark"
  style:--mark-size="{size}px"
  style:--mark-cycle="{CYCLE}s"
  style:--mark-breath="{BREATH}s"
  aria-hidden="true"
>
  {#if breathing}
    <span class="breath">
      {#if glow}
        <span class="glow">{@render stack()}</span>
      {/if}
      <span class="lit">{@render stack()}</span>
    </span>
  {:else}
    <span class="still"><Icon name="pulse" {size} {weight} /></span>
  {/if}
</span>

<style>
  .mark {
    position: relative;
    display: block;
    flex: none;
    width: var(--mark-size);
    height: var(--mark-size);
  }

  .still {
    display: block;
    color: var(--accent);
  }

  .breath,
  .lit,
  .glow,
  .layer {
    position: absolute;
    inset: 0;
  }

  .breath {
    animation: mark-breath var(--mark-breath) var(--ease-in-out) infinite;
  }

  .layer {
    opacity: 0;
    animation: mark-hue var(--mark-cycle) linear infinite;
  }

  /* Static: the bloom is the same shape whatever colour it is, so the blur runs
     once and the breath above only re-composites the result. */
  .glow {
    filter: blur(calc(var(--mark-size) * 0.17));
    opacity: 0.75;
  }

  @keyframes mark-hue {
    0% {
      opacity: 0;
    }
    /* Faded in, and now the floor the next layer fades in over. */
    16.667%,
    33.333% {
      opacity: 1;
    }
    /* Covered by the layer above, which reached full opacity on the frame
       before this one — so the drop is invisible rather than a flicker. */
    33.4%,
    100% {
      opacity: 0;
    }
  }

  @keyframes mark-breath {
    0%,
    100% {
      opacity: 0.45;
    }
    50% {
      opacity: 1;
    }
  }

  /* Callers resolve the OS preference through `settings.pulseBreathing` and
     pass `breathing={false}`, which is the better fallback because it restores
     the accent. This is the backstop for a caller that does not: hold the first
     hue and stop, rather than leave an invisible stack of zero-opacity layers. */
  @media (prefers-reduced-motion: reduce) {
    .breath,
    .layer {
      animation: none;
    }

    .layer:first-child {
      opacity: 1;
    }
  }
</style>
