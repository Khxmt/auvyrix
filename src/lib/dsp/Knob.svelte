<script lang="ts">
  import { t } from '../i18n/index.svelte';

  /** A knob: a turned control with a gauge around it.
   *
   *  The DSP panel's general-purpose control, where `VolumeKnob` is the
   *  player's one. The differences are what this one has to do that the
   *  other does not: an arbitrary range rather than 0..1, a **bipolar** mode
   *  where the gauge grows out of the centre in whichever direction the value
   *  went, a caller-supplied readout, and a default to snap back to.
   *
   *  It is not a slider wearing a circle. A knob reads as a position at a
   *  glance — the pointer's angle — where a row of sliders reads as a shape,
   *  which is why the band faders are faders and the two controls that have
   *  a *centre* (balance, tone) are knobs: the centre is a place you can see
   *  the pointer standing straight up in.
   *
   *  **Dragging is vertical.** Tracing a circle with a mouse is a knob nobody
   *  can use; up is more and down is less, the same gesture as every fader on
   *  the screen, and the circle is only how the value is shown.
   *
   *  The depth is three static layers — a bevel, a lit face, and a specular
   *  highlight — and none of them moves. A knob turns in place; it does not
   *  travel into the panel like a key, so there is nothing here to animate on
   *  press, which is also what keeps it to `transform` and `opacity`.
   */

  interface Props {
    value: number;
    /** Live while turning. There is no separate commit: the chain applies
     *  what it is given, and nothing downstream can disagree about where the
     *  control is. */
    onInput?: (v: number) => void;
    min?: number;
    max?: number;
    /** Where a double-click (or Delete) puts it back to. */
    center?: number;
    /** Draw the gauge out of the centre rather than from the start. */
    bipolar?: boolean;
    /** Keyboard and wheel step, in the value's own units. */
    step?: number;
    /** Edge length in pixels; everything inside is a fraction of it. */
    size?: number;
    label: string;
    /** The readout under the label. */
    format?: (v: number) => string;
    /** Gauge colour. A token, so themes and a custom accent follow. */
    tone?: string;
    disabled?: boolean;
  }

  let {
    value,
    onInput,
    min = 0,
    max = 1,
    center = 0,
    bipolar = false,
    step = 0.01,
    size = 62,
    label,
    format = (v: number) => v.toFixed(2),
    tone = 'var(--accent)',
    disabled = false
  }: Props = $props();

  /** Degrees between one end and the other. 270 leaves the bottom quarter
   *  open, which is what gives the gauge a beginning and an end rather than a
   *  ring with no way to tell one from the other. */
  const SWEEP = 270;

  /** Pointer travel worth the whole range, in pixels. Long enough that the
   *  fine end of a 24 dB range is reachable without the wheel. */
  const THROW = 170;

  /** Gauge radius in the 0..100 viewBox, and the circumference that turns a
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

  const span = $derived(max - min || 1);

  function clamp(v: number): number {
    return Math.min(max, Math.max(min, v));
  }

  /** Local while turning, so a value echoing back cannot fight the hand
   *  that is moving it. */
  const shown = $derived(dragging ? draft : clamp(value));
  /** Where the value sits in the range, 0..1. */
  const fraction = $derived((shown - min) / span);
  const centerFraction = $derived((center - min) / span);

  /** The gauge, as a dash: where it starts along the arc and how long it is.
   *  Bipolar, it grows either side of the centre; otherwise from the start. */
  const gauge = $derived.by(() => {
    if (!bipolar) return { offset: 0, length: fraction * ARC };
    const from = Math.min(fraction, centerFraction);
    const to = Math.max(fraction, centerFraction);
    return { offset: from * ARC, length: (to - from) * ARC };
  });

  const angle = $derived(-SWEEP / 2 + fraction * SWEEP);
  const readout = $derived(format(shown));
  /** A gauge of zero length still paints a round cap, which reads as a lit
   *  dot sitting at the centre of a control that is doing nothing. */
  const lit = $derived(gauge.length > 0.5);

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
    // Up is more. Shift is the fine pass — a quarter of the travel per pixel,
    // which is what makes 0.1 dB reachable on a 24 dB range.
    const scale = e.shiftKey ? 0.25 : 1;
    draft = clamp(startValue + ((startY - e.clientY) / THROW) * span * scale);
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
    send(shown + (e.deltaY < 0 ? 1 : -1) * step * (e.shiftKey ? 1 : 5));
  }

  function onDoubleClick() {
    if (disabled) return;
    send(center);
  }

  function onKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    const big = e.shiftKey ? 10 : 1;
    let next: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') next = shown + step * big;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') next = shown - step * big;
    else if (e.key === 'Home') next = min;
    else if (e.key === 'End') next = max;
    else if (e.key === 'Delete' || e.key === 'Backspace') next = center;
    if (next === null) return;
    e.preventDefault();
    // The player screen moves track on the arrow keys, and a control inside
    // it that let them through would skip the track as well as turn.
    e.stopPropagation();
    send(next);
  }
</script>

<div class="knob" class:disabled style:--d="{size}px" style:--tone={tone}>
  <div
    bind:this={el}
    class="dial"
    class:turning={dragging}
    role="slider"
    tabindex={disabled ? -1 : 0}
    aria-label={label}
    aria-valuemin={min}
    aria-valuemax={max}
    aria-valuenow={shown}
    aria-valuetext={readout}
    aria-disabled={disabled}
    title={t('dsp.knobHint', { label, value: readout })}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    ondblclick={onDoubleClick}
    onwheel={onWheel}
    onkeydown={onKeyDown}
  >
    <div class="face">
      <div class="shine"></div>
      <div class="pointer" style:rotate="{angle}deg"></div>
    </div>

    <svg class="gauge" viewBox="0 0 100 100" aria-hidden="true">
      <!-- Rotated so the arc starts at the bottom left and runs clockwise:
           empty at seven o'clock, full at five. -->
      <circle
        class="track"
        cx="50"
        cy="50"
        r={R}
        transform="rotate(135 50 50)"
        stroke-dasharray="{ARC} {CIRCUMFERENCE}"
      />
      {#if lit}
        <circle
          class="arc"
          cx="50"
          cy="50"
          r={R}
          transform="rotate(135 50 50)"
          stroke-dasharray="{gauge.length} {CIRCUMFERENCE}"
          stroke-dashoffset={-gauge.offset}
        />
      {/if}
    </svg>
  </div>

  <span class="label">{label}</span>
  <span class="value" class:lit>{readout}</span>
</div>

<style>
  .knob {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    color: var(--tone);
  }

  .knob.disabled {
    opacity: 0.45;
  }

  .dial {
    position: relative;
    width: var(--d);
    height: var(--d);
    flex: none;
    cursor: grab;
    touch-action: none;
    border-radius: 50%;
    /* The bevel the face sits in: a ring of surface catching light at the
       top, which is what makes the face read as inset into a panel rather
       than drawn on it. */
    background: var(--ctl-face);
    box-shadow: var(--ctl-rim), var(--ctl-lift);
  }

  .dial.turning {
    cursor: grabbing;
  }

  .knob.disabled .dial {
    cursor: default;
  }

  /* The same dark raised face as the transport's primary key, for the same
     reason: these are the controls you reach for without looking at them. */
  .face {
    position: absolute;
    inset: 13%;
    border-radius: 50%;
    overflow: hidden;
    background-color: var(--ctl-primary-bg);
    background-image: var(--ctl-primary-face);
    box-shadow: var(--ctl-primary-rim);
  }

  /* The specular highlight: one light source, up and to the left, the same
     direction every other raised surface in the app is lit from. Static —
     a knob turns under the light, the light does not turn with it. */
  .shine {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: radial-gradient(
      70% 70% at 30% 18%,
      rgb(255 255 255 / 0.17),
      transparent 70%
    );
    pointer-events: none;
  }

  /* The index mark. Rotated by `rotate` alone, which is a transform and
     therefore free to animate — though nothing animates it: it follows the
     hand, and the hand is already smooth. */
  .pointer {
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }

  .pointer::before {
    content: "";
    position: absolute;
    left: 50%;
    top: 9%;
    width: 11%;
    height: 27%;
    translate: -50% 0;
    border-radius: var(--r-full);
    background: var(--ctl-primary-fg);
    box-shadow: 0 0 6px rgb(0 0 0 / 0.55);
    opacity: 0.92;
  }

  /* Overflow visible so the arc's glow is not clipped at the box. */
  .gauge {
    position: absolute;
    inset: -6%;
    width: 112%;
    height: 112%;
    overflow: visible;
    pointer-events: none;
  }

  .track,
  .arc {
    fill: none;
    stroke-width: 6;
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
    filter: drop-shadow(0 0 5px currentColor);
  }

  .label {
    margin-top: 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--text);
    text-align: center;
  }

  .value {
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
    transition: color var(--t-fast) var(--ease-out);
  }

  .value.lit {
    color: var(--text-muted);
  }

  .dial:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
</style>
