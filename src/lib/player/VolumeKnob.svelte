<script lang="ts">
  import { t } from '../i18n/index.svelte';

  /** The volume control, as a knob.
   *
   *  A gauge around a key: the ring reads as a level at a glance, and the
   *  face is the same dark, raised surface the transport's play key wears
   *  (`TransportButton.svelte`). It does not press, though — a key travels
   *  into its panel when you push it, and a knob turns in place.
   *
   *  The gauge changes colour where loud stops being a level and starts being
   *  a warning. Below `HOT` it is the accent; from there to full it ramps
   *  through the theme's amber into its red, so full output announces itself
   *  without needing a label to do it.
   *
   *  Only the ring's geometry changes as it turns — a dash length and a
   *  rotation — and the glow is a static filter on the arc, never animated.
   */

  interface Props {
    /** Normalised 0..1. */
    value: number;
    /** Live while turning. There is no separate commit: the level applies as
     *  it moves, and nothing in the engine can disagree about where it is. */
    onInput?: (v: number) => void;
    /** Edge length in pixels; everything inside is a fraction of it. */
    size?: number;
    label?: string;
    /** Keyboard step as a fraction of the range. */
    step?: number;
    disabled?: boolean;
  }

  let {
    value,
    onInput,
    size = 40,
    label = t('player.volume'),
    step = 0.02,
    disabled = false
  }: Props = $props();

  /** Degrees between silence and full. 270 leaves the bottom quarter open,
   *  which is what gives the gauge a beginning and an end rather than a ring
   *  with no way to tell one from the other. */
  const SWEEP = 270;

  /** Pointer travel, in pixels, worth the whole range. Vertical: a knob you
   *  turn by tracing a circle is a knob nobody can use with a mouse. */
  const THROW = 150;

  /** Where the gauge stops being a level and becomes a warning. */
  const HOT = 0.9;

  /** Ring radius in the 0..100 viewBox, with the circumference that turns a
   *  fraction of the range into a dash length. */
  const R = 43;
  const CIRCUMFERENCE = 2 * Math.PI * R;
  const ARC = (CIRCUMFERENCE * SWEEP) / 360;

  let el: HTMLDivElement;
  let dragging = $state(false);
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;
  let draft = $state(0);
  let startY = 0;
  let startValue = 0;

  function clamp(v: number): number {
    return Math.min(1, Math.max(0, v));
  }

  /** Local while turning, so the level echoing back from the engine cannot
   *  fight the hand that is moving it. */
  const shown = $derived(dragging ? draft : clamp(value));
  const percent = $derived(Math.round(shown * 100));

  /** The accent until it is loud, then amber into red, red being full.
   *  Composed from theme tokens, so an accent the user picked and both themes
   *  come out right without a second rule. */
  const tone = $derived.by(() => {
    if (shown < HOT) return 'var(--accent)';
    const ramp = Math.round(((shown - HOT) / (1 - HOT)) * 100);
    return `color-mix(in oklab, var(--warning), var(--danger) ${ramp}%)`;
  });

  function send(next: number) {
    onInput?.(clamp(next));
  }

  function onPointerDown(e: PointerEvent) {
    if (disabled || dragging || e.button !== 0) return;
    el.setPointerCapture(e.pointerId);
    pointer = e.pointerId;
    dragging = true;
    draft = clamp(value);
    startValue = draft;
    startY = e.clientY;
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    // Up is louder, which is the one direction everybody already expects.
    draft = clamp(startValue + (startY - e.clientY) / THROW);
    send(draft);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    el.releasePointerCapture(e.pointerId);
    dragging = false;
  }

  function onWheel(e: WheelEvent) {
    if (disabled) return;
    // A knob under the pointer owns the wheel; nothing around it scrolls.
    e.preventDefault();
    send(shown + (e.deltaY < 0 ? 1 : -1) * step * 2);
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
    // The player screen moves track on the arrow keys, and a knob inside it
    // that let them through would skip the track as well as set the level.
    e.stopPropagation();
    send(next);
  }
</script>

<div
  bind:this={el}
  class="knob"
  class:disabled
  style:--d="{size}px"
  style:--tone={tone}
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={percent}
  aria-valuetext="{percent}%"
  aria-disabled={disabled}
  title="{label}: {percent}%"
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerUp}
  onwheel={onWheel}
  onkeydown={onKeyDown}
>
  <div class="face"></div>
  <svg class="gauge" viewBox="0 0 100 100" aria-hidden="true">
    <!-- Rotated so the dash starts at the bottom left and runs clockwise:
         empty at seven o'clock, full at five. -->
    <circle
      class="track"
      cx="50"
      cy="50"
      r={R}
      transform="rotate(135 50 50)"
      stroke-dasharray="{ARC} {CIRCUMFERENCE}"
    />
    <circle
      class="arc"
      cx="50"
      cy="50"
      r={R}
      transform="rotate(135 50 50)"
      stroke-dasharray="{shown * ARC} {CIRCUMFERENCE}"
    />
    <line
      class="pointer"
      x1="50"
      y1="22"
      x2="50"
      y2="31"
      transform="rotate({-135 + shown * SWEEP} 50 50)"
    />
  </svg>
</div>

<style>
  .knob {
    position: relative;
    width: var(--d);
    height: var(--d);
    flex: none;
    cursor: pointer;
    touch-action: none;
    /* The one place the gauge's colour is set: the arc strokes it, and the
       glow is drawn from the same value. */
    color: var(--tone);
  }

  .knob.disabled {
    cursor: default;
    opacity: 0.45;
  }

  /* The same dark raised face as the play key, for the same reason: this is
     the other control you reach for without looking at it. */
  .face {
    position: absolute;
    inset: 14%;
    border-radius: 50%;
    background-color: var(--ctl-primary-bg);
    background-image: var(--ctl-primary-face);
    box-shadow: var(--ctl-primary-rim);
  }

  /* The lift that stands it off the surface. Static, and it stays static:
     a knob does not travel into its panel when you turn it, so unlike the
     transport keys there is nothing here to animate on press. */
  .face::before {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    box-shadow: var(--ctl-lift);
  }

  /* Overflow left visible so the arc's glow is not clipped at the box. */
  .gauge {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  .track,
  .arc {
    fill: none;
    stroke-width: 7;
    stroke-linecap: round;
  }

  .track {
    stroke: var(--border-strong);
  }

  .arc {
    stroke: currentColor;
    /* Static, never animated: the glow is what makes the gauge read as lit
       rather than printed, and it follows the colour because it is drawn
       from the same `currentColor`. */
    filter: drop-shadow(0 0 4px currentColor);
  }

  .pointer {
    stroke: var(--ctl-primary-fg);
    stroke-width: 6;
    stroke-linecap: round;
    opacity: 0.85;
  }
</style>
