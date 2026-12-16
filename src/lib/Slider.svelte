<script lang="ts">
  /** Direct-manipulation slider used for seeking and volume.
   *  Scrubbing is local until pointerup so the value doesn't fight engine
   *  position updates mid-drag. */

  interface Props {
    /** Normalised 0..1. */
    value: number;
    /** Live during drag. */
    onInput?: (v: number) => void;
    /** Once on release / keypress. */
    onCommit?: (v: number) => void;
    disabled?: boolean;
    label?: string;
    /** Keyboard step as a fraction of the range. */
    step?: number;
    size?: 'sm' | 'md';
  }

  let {
    value,
    onInput,
    onCommit,
    disabled = false,
    label = 'Slider',
    step = 0.02,
    size = 'md'
  }: Props = $props();

  let el: HTMLDivElement;
  let dragging = $state(false);
  let draft = $state(0);

  const shown = $derived(dragging ? draft : value);

  function ratioFrom(clientX: number): number {
    const r = el.getBoundingClientRect();
    if (r.width === 0) return 0;
    return Math.min(1, Math.max(0, (clientX - r.left) / r.width));
  }

  function onPointerDown(e: PointerEvent) {
    if (disabled || e.button !== 0) return;
    el.setPointerCapture(e.pointerId);
    dragging = true;
    draft = ratioFrom(e.clientX);
    onInput?.(draft);
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    draft = ratioFrom(e.clientX);
    onInput?.(draft);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    el.releasePointerCapture(e.pointerId);
    dragging = false;
    onCommit?.(draft);
  }

  function onKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    const big = e.shiftKey ? 5 : 1;
    let next: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') next = value + step * big;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') next = value - step * big;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = 1;
    if (next === null) return;
    e.preventDefault();
    onCommit?.(Math.min(1, Math.max(0, next)));
  }
</script>

<div
  bind:this={el}
  class="slider {size}"
  class:dragging
  class:disabled
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.round(shown * 100)}
  aria-disabled={disabled}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerUp}
  onkeydown={onKeyDown}
>
  <div class="track">
    <div class="fill" style:width="{shown * 100}%"></div>
    <div class="thumb" style:left="{shown * 100}%"></div>
  </div>
</div>

<style>
  .slider {
    /* Geometry comes from the skin; see docs/ui-skins.md. */
    --h: var(--slider-h);
    --thumb: var(--slider-thumb);
    position: relative;
    display: flex;
    align-items: center;
    height: 18px;
    cursor: pointer;
    touch-action: none;
    flex: 1;
    min-width: 0;
  }

  /* The compact variant stays proportional to whatever the skin set, rather
     than pinning its own pixels and ignoring the skin. */
  .slider.sm {
    --h: max(2px, calc(var(--slider-h) - 1px));
    --thumb: max(8px, calc(var(--slider-thumb) - 2px));
    height: 14px;
  }

  .slider.disabled {
    cursor: default;
    opacity: 0.45;
  }

  .track {
    position: relative;
    width: 100%;
    height: var(--h);
    border-radius: var(--r-full);
    background: var(--border-strong);
    transition: height var(--t-fast) var(--ease-out);
  }

  .slider:hover .track,
  .slider.dragging .track {
    height: calc(var(--h) + 2px);
  }

  .fill {
    position: absolute;
    inset-block: 0;
    left: 0;
    border-radius: inherit;
    background: var(--accent-gradient);
  }

  .thumb {
    position: absolute;
    top: 50%;
    width: var(--thumb);
    height: var(--thumb);
    translate: -50% -50%;
    border-radius: 50%;
    background: var(--text);
    box-shadow: var(--shadow-1);
    opacity: 0;
    scale: 0.4;
    transition: opacity var(--t-fast) var(--ease-out), scale var(--t-fast) var(--ease-spring);
  }

  .slider:hover .thumb,
  .slider:focus-visible .thumb,
  .slider.dragging .thumb {
    opacity: 1;
    scale: 1;
  }

  .slider.dragging .thumb {
    scale: 1.15;
  }

  .slider.disabled .thumb {
    display: none;
  }
</style>
