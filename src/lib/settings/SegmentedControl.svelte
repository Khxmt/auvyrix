<script lang="ts" generics="T extends string | number">
  /** A single-choice control for a small, fixed set of options.
   *
   *  Implemented as a radio group rather than a row of buttons so that screen
   *  readers announce it as one choice with n options. Roving tabindex: the
   *  group is one tab stop, and arrow keys move between options the way a
   *  native radio group does.
   *
   *  Two looks. The plain one sizes each option to its label, which is what a
   *  Settings row has room for. `glide` gives every option the same width and
   *  draws the selection as one raised tile that slides between them: the
   *  equal widths are what let it be placed by its index alone, with a
   *  `translate` in its own widths, so nothing is measured and nothing but a
   *  transform moves. */

  interface Option {
    value: T;
    label: string;
  }

  interface Props {
    value: T;
    options: Option[];
    onChange: (value: T) => void;
    /** Names the group for assistive technology. */
    label: string;
    /** The sliding look; see above. */
    glide?: boolean;
    /** With `glide`: take the full width on offer rather than the least the
     *  labels need. */
    fill?: boolean;
    /** Shows the choice without offering it, for one that something else has
     *  made for now. */
    disabled?: boolean;
  }

  let {
    value,
    options,
    onChange,
    label,
    glide = false,
    fill = false,
    disabled = false
  }: Props = $props();

  let group: HTMLDivElement;

  const index = $derived(options.findIndex((o) => o.value === value));

  /** Move the selection by `delta`, wrapping, and keep focus on the new option.
   *  Selection follows focus, which is the expected behaviour for a radio group
   *  whose options are all cheap to apply. */
  function move(delta: number) {
    if (options.length === 0) return;
    const next = options[(index + delta + options.length) % options.length];
    if (!next) return;
    onChange(next.value);
    // The newly checked option is the only one in the tab order, so focus it.
    queueMicrotask(() => group?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') move(-1);
    else return;
    e.preventDefault();
  }
</script>

<!-- The keyboard handler sits on the radios, not the group. A radiogroup is a
     composite widget: the roving tabindex makes one radio focusable and the
     group itself is never a tab stop, so a handler up here would never fire. -->
<div
  bind:this={group}
  class="segmented"
  class:glide
  class:fill
  role="radiogroup"
  aria-label={label}
  aria-disabled={disabled}
  style:--n={options.length}
  style:--i={index}
>
  {#if glide && index >= 0}
    <span class="tile" aria-hidden="true"></span>
  {/if}
  {#each options as option, i (option.value)}
    <button
      type="button"
      role="radio"
      class="segment"
      class:on={option.value === value}
      aria-checked={option.value === value}
      {disabled}
      tabindex={option.value === value || (index < 0 && i === 0) ? 0 : -1}
      onclick={() => onChange(option.value)}
      onkeydown={onKeyDown}
    >
      {option.label}
    </button>
  {/each}
</div>

<style>
  /* Wraps onto a second line only when the row it is in is narrower than all
     of its options, which a six-way choice is at the smallest window. */
  .segmented {
    display: inline-flex;
    flex-wrap: wrap;
    flex: none;
    max-width: 100%;
    padding: 2px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
  }

  .segment {
    padding: 0 12px;
    height: calc(var(--ctl-size) - 8px);
    border-radius: calc(var(--r-sm) - 2px);
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .segment:disabled {
    opacity: 0.5;
    pointer-events: none;
  }

  .segment:hover:not(.on) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .segment:active {
    scale: var(--press-scale);
  }

  .segment.on {
    background: var(--bg-selected);
    color: var(--accent);
  }

  /* --- glide --- */

  .segmented.glide {
    position: relative;
    display: inline-grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: 0;
    padding: 3px;
    border: 0;
    border-radius: calc(var(--r-sm) + 3px);
    background: color-mix(in oklab, var(--bg-sunken) 72%, transparent);
    box-shadow:
      inset 0 1px 3px rgb(var(--shadow-color) / calc(0.5 * var(--shadow-strength))),
      inset 0 0 0 1px var(--border);
  }

  .segmented.glide.fill {
    display: grid;
  }

  .tile {
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 3px;
    width: calc((100% - 6px) / var(--n));
    translate: calc(var(--i) * 100%) 0;
    border-radius: var(--r-sm);
    background-color: color-mix(in oklab, var(--text) 9%, var(--bg-elevated));
    background-image: var(--ctl-face);
    box-shadow: var(--ctl-rim), var(--shadow-1);
    transition: translate var(--t-med) var(--ease-out);
  }

  .glide .segment {
    /* Over the tile, which is positioned and would otherwise paint on top. */
    position: relative;
    height: 24px;
    padding: 0 12px;
    border-radius: var(--r-sm);
    font-size: 11.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .glide.fill .segment {
    padding: 0 2px;
  }

  .glide .segment.on {
    background: none;
    color: var(--text);
  }

  .glide .segment:hover:not(.on) {
    background: none;
  }
</style>
