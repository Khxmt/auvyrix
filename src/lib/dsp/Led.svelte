<script lang="ts">
  import { t } from '../i18n/index.svelte';

  /** One indicator lamp: a small LED set into the surface beside its switch.
   *
   *  It reports a stage of the chain being in or out. It is never a control —
   *  the switch beside it is — so it takes no pointer events and, where the
   *  switch already carries the state for assistive technology (`aria-checked`
   *  on the switches in `DspPanel`), it is hidden from it rather than announcing
   *  the same fact twice. Pass `label` only where nothing else says it, as the
   *  player's header does.
   *
   *  The lamp is built as three stacked layers so that lighting it animates
   *  nothing but `opacity`, which is the rule in this codebase (see
   *  `docs/ui-skins.md`): the bloom around a lit LED is a `box-shadow`, and a
   *  `box-shadow` cannot be interpolated without dropping frames in WebView2.
   *
   *    - the bezel (this element) is the hole the lamp sits in: a dark well
   *      with an inset shadow at the top and a hairline of light along the
   *      bottom, which is what makes the rim read as a lip above the lens
   *      rather than a ring drawn on top of it;
   *    - `::before` is the unlit lens — the lamp's own colour, nearly black,
   *      so an LED that is off still reads as a green one that is off;
   *    - `.lit` is everything that only exists when it is on: the bright core
   *      and the bloom. Its opacity is the only thing that moves.
   *    - `::after` is the specular highlight on the dome, painted last so it
   *      sits over the lit core the way a reflection does. It is static: a
   *      dome reflects the room whether the lamp is on or not.
   *
   *  Every colour here is composed from the one `--led` the caller passes, so
   *  a recoloured lamp stays a lamp — see `stores/settings.svelte.ts` for where
   *  that colour is stored and `views/settings/DspPage.svelte` for the picker.
   */

  interface Props {
    /** Whether the stage this reports is in the path. */
    on: boolean;
    /** The lit colour, as a CSS colour. Comes from `settings.led`. */
    color: string;
    /** Diameter in pixels, bezel included. */
    size?: number;
    /** What the lamp reports, for assistive technology — "Equaliser", say,
     *  which is announced as "Equaliser on". Omit where the control beside it
     *  already carries the state. */
    label?: string;
    /** Hover text. The lamp is inert, so this is the only thing it says to a
     *  pointer. */
    title?: string;
  }

  let { on, color, size = 11, label, title }: Props = $props();
</script>

<span
  class="led"
  class:on
  style:--led={color}
  style:--led-size="{size}px"
  role={label ? 'img' : undefined}
  aria-label={label ? t(on ? 'dsp.isOn' : 'dsp.isOff', { label }) : undefined}
  aria-hidden={label ? undefined : 'true'}
  {title}
>
  <span class="lit"></span>
</span>

<style>
  .led {
    position: relative;
    display: inline-block;
    flex: none;
    width: var(--led-size);
    height: var(--led-size);
    border-radius: var(--r-full);
    /* The well. Darker than any surface the lamp sits on, so the bezel reads
       as a hole rather than a disc, whatever skin is in force. */
    background: radial-gradient(
      circle at 50% 120%,
      rgb(255 255 255 / 0.07),
      rgb(0 0 0 / 0.55) 70%
    );
    box-shadow:
      inset 0 1px 1.5px rgb(0 0 0 / 0.75),
      inset 0 -1px 0.5px rgb(255 255 255 / 0.1),
      0 0.5px 0 rgb(255 255 255 / 0.06);
    /* Hoverable, so `title` has somewhere to come from — `pointer-events: none`
       would suppress the tooltip — but never a target: the cursor stays an
       arrow, and there is nothing here to click. */
    cursor: default;
  }

  /* The lens, unlit: the lamp's own colour taken down to almost nothing. The
     hue survives, so the row of lamps is still readable with every stage
     switched out — which is what tells you which switch each belongs to. */
  .led::before {
    content: "";
    position: absolute;
    inset: 17%;
    border-radius: var(--r-full);
    background: radial-gradient(
      circle at 50% 32%,
      color-mix(in oklab, var(--led) 26%, #04060a),
      #04060a 78%
    );
  }

  /* Lit: the core and the bloom. Static, revealed by opacity alone. */
  .lit {
    position: absolute;
    inset: 17%;
    border-radius: var(--r-full);
    background: radial-gradient(
      circle at 50% 36%,
      color-mix(in oklab, var(--led) 55%, white),
      var(--led) 52%,
      color-mix(in oklab, var(--led) 72%, black) 100%
    );
    box-shadow:
      0 0 3px color-mix(in oklab, var(--led) 85%, transparent),
      0 0 7px color-mix(in oklab, var(--led) 55%, transparent),
      0 0 14px color-mix(in oklab, var(--led) 32%, transparent);
    opacity: 0;
    transition: opacity var(--t-med) var(--ease-out);
  }

  .led.on .lit {
    opacity: 1;
  }

  /* The dome's reflection: a small bright spot high on the lens, offset from
     centre so the lamp reads as curved glass rather than a flat fill. Its
     softness is in the gradient rather than a `filter: blur()` — a blur on an
     11px element is a compositing layer for nothing. */
  .led::after {
    content: "";
    position: absolute;
    left: 26%;
    top: 20%;
    width: 34%;
    height: 26%;
    border-radius: var(--r-full);
    background: radial-gradient(
      circle at 50% 50%,
      rgb(255 255 255 / 0.62),
      rgb(255 255 255 / 0) 72%
    );
  }
</style>
