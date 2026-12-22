<script lang="ts">
  /** An on/off switch: a thumb that slides along a track.
   *
   *  For a thing that is in or out and takes effect at once. A choice between
   *  named options is `settings/SegmentedControl.svelte`.
   *
   *  The label is part of the button, so the words are as good a target as the
   *  track, and it never changes with the state: assistive technology reads
   *  the name and then "on" or "off" from `aria-checked`, and a label that also
   *  said so would say it twice or, mid-change, disagree.
   *
   *  Nothing moves but `transform` and `opacity`. The lit track is a layer over
   *  the dark one, faded in, because a gradient cannot be interpolated and a
   *  glow cannot be without dropping frames in WebView2. Under the finger the
   *  thumb stretches towards where it is about to go.
   */

  interface Props {
    checked: boolean;
    onChange: (checked: boolean) => void;
    /** What is being switched. Drawn beside the track, or read out only when
     *  `hideLabel` is set. */
    label: string;
    hideLabel?: boolean;
    /** `lg` for the one switch that governs the others. */
    size?: 'md' | 'lg';
    title?: string;
  }

  let { checked, onChange, label, hideLabel = false, size = 'md', title }: Props = $props();
</script>

<button
  type="button"
  role="switch"
  class="switch {size}"
  class:on={checked}
  aria-checked={checked}
  aria-label={hideLabel ? label : undefined}
  {title}
  onclick={() => onChange(!checked)}
>
  {#if !hideLabel}<span class="label">{label}</span>{/if}
  <span class="track" aria-hidden="true">
    <span class="lit"></span>
    <span class="slide"><span class="thumb"></span></span>
  </span>
</button>

<style>
  .switch {
    --h: 20px;
    --w: 36px;
    --inset: 3px;
    --thumb: calc(var(--h) - 2 * var(--inset));
    display: inline-flex;
    align-items: center;
    flex: none;
    gap: 8px;
    /* Taller than the track, so the target is comfortable. */
    min-height: 28px;
    border-radius: var(--r-sm);
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
    transition: color var(--t-fast) var(--ease-out);
  }

  .switch.lg {
    --h: 24px;
    --w: 44px;
  }

  .switch:hover,
  .switch.on {
    color: var(--text);
  }

  .label {
    white-space: nowrap;
  }

  /* A slot cut into the panel, like the fader grooves. */
  .track {
    position: relative;
    flex: none;
    width: var(--w);
    height: var(--h);
    border-radius: var(--ctl-radius);
    background: color-mix(in oklab, var(--text) 14%, var(--bg-sunken));
    box-shadow:
      inset 0 1px 3px rgb(var(--shadow-color) / calc(0.55 * var(--shadow-strength))),
      inset 0 0 0 1px var(--border);
  }

  .lit {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--accent-gradient);
    box-shadow:
      inset 0 1px 0 rgb(255 255 255 / 0.28),
      0 0 12px var(--accent-glow);
    opacity: 0;
    transition: opacity var(--t-med) var(--ease-out);
  }

  .on .lit {
    opacity: 1;
  }

  /* Position and stretch are two elements so that each has a transform of its
     own and the press cannot cut the slide short. */
  .slide {
    position: absolute;
    top: var(--inset);
    left: var(--inset);
    width: var(--thumb);
    height: var(--thumb);
    transition: translate var(--t-med) var(--ease-spring);
  }

  .on .slide {
    translate: calc(var(--w) - var(--h)) 0;
  }

  /* Light in both themes, as the glyph on the primary key is: it has to stand
     out from the slot and from any accent. */
  .thumb {
    position: absolute;
    inset: 0;
    border-radius: var(--ctl-radius);
    background: var(--ctl-primary-fg);
    box-shadow:
      0 1px 3px rgb(0 0 0 / 0.45),
      inset 0 -1px 1px rgb(0 0 0 / 0.12);
    opacity: 0.8;
    transform-origin: left center;
    transition:
      scale var(--t-fast) var(--ease-out),
      opacity var(--t-fast) var(--ease-out);
  }

  .switch:hover .thumb,
  .on .thumb {
    opacity: 1;
  }

  .on .thumb {
    transform-origin: right center;
  }

  .switch:active .thumb {
    scale: 1.22 1;
  }

  .switch:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
</style>
