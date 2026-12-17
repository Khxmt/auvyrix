<script lang="ts">
  /** One transport key.
   *
   *  Every control on the now-playing bar and on the player screen is one of
   *  these. Three near-identical copies of this button's CSS used to live in
   *  `NowPlayingBar.svelte`, `views/PlayerView.svelte` and
   *  `TransportModes.svelte`; the press treatment is the kind of detail that
   *  drifts between copies until the same button feels different depending on
   *  which surface it is on.
   *
   *  The key is raised and sinks when pressed, and it does that without
   *  animating anything but `translate`, `scale` and `opacity`:
   *
   *    - the face (`--ctl-face`) and the rim (`--ctl-rim`, an inset shadow)
   *      are static;
   *    - the lift — the drop shadow under the key's edge — lives on a
   *      pseudo-element so the press can fade it out by opacity rather than
   *      interpolating a `box-shadow`;
   *    - the press itself is `translate: 0 var(--ctl-depth)` plus the skin's
   *      `--press-scale`.
   *
   *  A skin that wants no depth sets `--ctl-depth: 0` and `none` for the
   *  three surfaces (see `styles/skins/mono.css`); nothing here needs to know. */

  import type { Snippet } from 'svelte';

  interface Props {
    /** The glyph. */
    children: Snippet;
    /** Names the key for both the tooltip and assistive technology. */
    label: string;
    /** Hit size, in control tokens: `--ctl-size-sm`, `--ctl-size`,
     *  `--ctl-size-primary`, and that last one grown for the player screen's
     *  play/pause, which is the largest thing on the transport. */
    size?: 'sm' | 'md' | 'lg' | 'xl';
    /** `primary` wears the dark face: the play/pause key. */
    tone?: 'default' | 'primary';
    /** A mode that is engaged — shuffle on, repeat on. The only
     *  non-momentary state on the transport, so the only one that stays
     *  coloured. */
    active?: boolean;
    disabled?: boolean;
    onclick?: (event: MouseEvent) => void;
    /** The key opens a menu rather than acting directly. */
    popup?: boolean;
    expanded?: boolean;
    /** The button itself, for a caller that has to anchor a popup to it. */
    element?: HTMLButtonElement | undefined;
  }

  let {
    children,
    label,
    size = 'md',
    tone = 'default',
    active = false,
    disabled = false,
    onclick,
    popup = false,
    expanded = false,
    element = $bindable()
  }: Props = $props();
</script>

<button
  bind:this={element}
  class="key {size}"
  class:primary={tone === 'primary'}
  class:active
  {disabled}
  {onclick}
  title={label}
  aria-label={label}
  aria-haspopup={popup ? 'menu' : undefined}
  aria-expanded={popup ? expanded : undefined}
>
  {@render children()}
</button>

<style>
  .key {
    position: relative;
    display: grid;
    place-items: center;
    width: var(--ctl-size);
    height: var(--ctl-size);
    flex: none;
    border-radius: var(--ctl-radius);
    background-color: var(--skin-ctl-bg);
    background-image: var(--ctl-face);
    box-shadow: var(--ctl-rim);
    color: var(--text-muted);
    cursor: pointer;
    transition:
      background-color var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      translate var(--t-fast) var(--ease-spring),
      scale var(--t-fast) var(--ease-spring);
  }

  /* The lift. An outer `box-shadow` paints only outside the border box, so
     this never covers the glyph and needs no stacking-context games — it is a
     separate element purely so the press can fade it rather than animate it. */
  .key::before {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    box-shadow: var(--ctl-lift);
    pointer-events: none;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .key:hover:not(:disabled) {
    background-color: var(--skin-ctl-bg-active);
    color: var(--text);
  }

  /* Pressed: the key travels down by its own edge height and the edge
     disappears under it, which is what a physical key does. */
  .key:active:not(:disabled) {
    translate: 0 var(--ctl-depth);
    scale: var(--press-scale);
  }

  .key:active:not(:disabled)::before {
    opacity: 0;
  }

  .key:disabled {
    opacity: 0.35;
    cursor: default;
  }

  /* After the hover rule, so an engaged mode stays accented while the pointer
     is over it. */
  .key.active:not(:disabled) {
    color: var(--accent);
  }

  .key.sm {
    width: var(--ctl-size-sm);
    height: var(--ctl-size-sm);
  }

  .key.lg {
    width: var(--ctl-size-primary);
    height: var(--ctl-size-primary);
  }

  .key.xl {
    width: calc(var(--ctl-size-primary) + 10px);
    height: calc(var(--ctl-size-primary) + 10px);
  }

  /* The dark face. After the default hover rule, and restating the face on
     hover, so the hover tint composed from `--text` cannot land on top of it. */
  .key.primary {
    background-color: var(--ctl-primary-bg);
    background-image: var(--ctl-primary-face);
    box-shadow: var(--ctl-primary-rim);
    color: var(--ctl-primary-fg);
  }

  .key.primary:hover:not(:disabled) {
    background-color: var(--ctl-primary-bg-hover);
    color: var(--ctl-primary-fg);
  }

  /* Above the menu's dismiss scrim (80) while that menu is open.
     The scrim covers the whole window, this key included, so without this a
     click on an open key would land on the scrim, close the menu, and then
     re-open it as the click resolved onto the key underneath — the key would
     look like it did nothing. Raised, the click reaches the key directly and
     the toggle closes, which is what it looks like it should do. It does not
     overlap the panel (81), which sits clear of it. */
  .key[aria-expanded="true"] {
    z-index: 82;
    background-color: var(--skin-ctl-bg-active);
  }
</style>
