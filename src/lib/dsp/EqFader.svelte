<script lang="ts">
  /** One band of the equaliser, as a fader.
   *
   *  Ten of these side by side are the point of a *graphic* EQ: the row of
   *  caps is the curve, read at a glance, which is something ten knobs can
   *  never be. So the control that has to be read as a shape is a fader, and
   *  the two controls that have to be read as a position — balance, tone —
   *  are knobs. See `Knob.svelte`.
   *
   *  The stem is lit from the **centre**, not from the bottom. Zero is the
   *  middle of the range here, and a stem growing from the floor would draw a
   *  flat EQ as ten half-full bars, which reads as a setting rather than as
   *  the absence of one. Growing out of the centre, flat is ten dark tracks
   *  and every lit pixel is something somebody asked for.
   *
   *  The colour runs from the accent to the theme's warning as the gain
   *  approaches the ends, which is the one place a fader can say "this is a
   *  lot" without a label: ±12 dB of boost on a loud master is going to need
   *  the preamp or the limiter.
   *
   *  Motion: the cap is placed with `translate` and the stem is scaled, so
   *  dragging never relayouts. Nothing here transitions — the hand supplies
   *  the motion, and a transition would lag behind it.
   */

  interface Props {
    /** Gain in decibels. */
    value: number;
    onInput?: (db: number) => void;
    /** Range either way, in decibels. */
    range?: number;
    /** Track height in pixels. */
    height?: number;
    /** What the band is called: a frequency, or `Preamp`. */
    label: string;
    /** Longer name for assistive technology, where `31` means nothing. */
    description?: string;
    step?: number;
    disabled?: boolean;
    /** Draw it in the muted colour of a stage that is switched off. */
    dimmed?: boolean;
  }

  let {
    value,
    onInput,
    range = 12,
    height = 150,
    label,
    description,
    step = 0.5,
    disabled = false,
    dimmed = false
  }: Props = $props();

  /** Pointer travel worth the whole range. The track's own height: a fader
   *  that does not follow the finger is a fader that feels broken. */
  const travel = $derived(height);

  let el: HTMLDivElement;
  let dragging = $state(false);
  let draft = $state(0);
  let startY = 0;
  let startValue = 0;

  function clamp(db: number): number {
    return Math.min(range, Math.max(-range, db));
  }

  const shown = $derived(dragging ? draft : clamp(value));
  /** Where the cap sits, 0 at the bottom and 1 at the top. */
  const fraction = $derived((shown + range) / (range * 2));
  /** How far from flat, 0..1 — what the colour is drawn from. */
  const extent = $derived(Math.abs(shown) / range);
  const positive = $derived(shown >= 0);

  /** The accent until the gain is substantial, then towards the theme's
   *  warning. Composed from tokens, so a custom accent and both themes come
   *  out right with no second rule. */
  const tone = $derived.by(() => {
    if (extent < 0.5) return 'var(--accent)';
    const ramp = Math.round(((extent - 0.5) / 0.5) * 100);
    return `color-mix(in oklab, var(--accent), var(--warning) ${ramp}%)`;
  });

  const readout = $derived(
    Math.abs(shown) < 0.05 ? '0.0' : `${shown > 0 ? '+' : ''}${shown.toFixed(1)}`
  );

  function send(next: number) {
    onInput?.(clamp(Math.round(next * 10) / 10));
  }

  function onPointerDown(e: PointerEvent) {
    if (disabled || e.button !== 0) return;
    el.setPointerCapture(e.pointerId);
    dragging = true;
    draft = clamp(value);
    startValue = draft;
    startY = e.clientY;
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    const scale = e.shiftKey ? 0.25 : 1;
    draft = clamp(startValue + ((startY - e.clientY) / travel) * range * 2 * scale);
    send(draft);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    el.releasePointerCapture(e.pointerId);
    dragging = false;
  }

  function onWheel(e: WheelEvent) {
    if (disabled) return;
    e.preventDefault();
    send(shown + (e.deltaY < 0 ? 1 : -1) * step * (e.shiftKey ? 1 : 2));
  }

  function onDoubleClick() {
    if (disabled) return;
    send(0);
  }

  function onKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    const big = e.shiftKey ? 6 : 1;
    let next: number | null = null;
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') next = shown + step * big;
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') next = shown - step * big;
    else if (e.key === 'Home') next = range;
    else if (e.key === 'End') next = -range;
    else if (e.key === 'Delete' || e.key === 'Backspace') next = 0;
    if (next === null) return;
    e.preventDefault();
    // The player screen moves track on the arrow keys.
    e.stopPropagation();
    send(next);
  }
</script>

<div
  class="fader"
  class:disabled
  class:dimmed
  style:--h="{height}px"
  style:--f={fraction}
  style:--tone={tone}
>
  <div
    bind:this={el}
    class="track"
    class:dragging
    role="slider"
    tabindex={disabled ? -1 : 0}
    aria-label={description ?? label}
    aria-valuemin={-range}
    aria-valuemax={range}
    aria-valuenow={shown}
    aria-valuetext="{readout} decibels"
    aria-orientation="vertical"
    aria-disabled={disabled}
    title="{description ?? label}: {readout} dB — drag, or double-click to flatten"
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    ondblclick={onDoubleClick}
    onwheel={onWheel}
    onkeydown={onKeyDown}
  >
    <div class="groove"></div>
    <div class="midline"></div>
    <div class="stem" class:up={positive} style:--extent={extent}></div>
    <div class="cap"></div>
  </div>

  <span class="label">{label}</span>
  <span class="value" class:lit={extent > 0}>{readout}</span>
</div>

<style>
  .fader {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    color: var(--tone);
  }

  .fader.disabled {
    opacity: 0.4;
  }

  /* Switched off rather than unavailable: the control still works and still
     shows its value, it is simply not in the signal path. */
  .fader.dimmed {
    opacity: 0.62;
  }

  .track {
    position: relative;
    width: 34px;
    height: var(--h);
    cursor: grab;
    touch-action: none;
    border-radius: var(--r-full);
  }

  .track.dragging {
    cursor: grabbing;
  }

  .fader.disabled .track {
    cursor: default;
  }

  /* The slot the cap runs in: a groove cut into the panel, which is the
     inverse of the raised face the cap wears. */
  .groove {
    position: absolute;
    left: 50%;
    top: 0;
    width: 7px;
    height: 100%;
    translate: -50% 0;
    border-radius: var(--r-full);
    background: var(--bg-sunken);
    box-shadow:
      inset 0 1px 2px rgb(var(--shadow-color) / calc(0.6 * var(--shadow-strength))),
      inset 0 -1px 0 rgb(255 255 255 / 0.06);
  }

  /* Where flat is. The one reference mark a graphic EQ needs: every cap
     level with it means the EQ is doing nothing. */
  .midline {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 19px;
    height: 1px;
    translate: -50% -50%;
    background: var(--border-strong);
  }

  /* The lit part: anchored at the centre and scaled towards whichever end
     the gain went. `scale` and not `height`, so a drag never relayouts. */
  .stem {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 7px;
    height: 50%;
    translate: -50% 0;
    transform-origin: top center;
    scale: 1 var(--extent);
    border-radius: var(--r-full);
    background: currentColor;
    box-shadow: 0 0 7px currentColor;
  }

  .stem.up {
    top: 0;
    transform-origin: bottom center;
  }

  /* The cap: a raised key, lit from above, standing proud of the groove. */
  .cap {
    position: absolute;
    left: 50%;
    top: 0;
    width: 28px;
    height: 34px;
    /* `--f` is 0 at the bottom and 1 at the top; the cap's own height is
       taken off so the travel is the track and not the track plus a cap. */
    translate: -50% calc((1 - var(--f)) * (var(--h) - 34px));
    border-radius: 11px;
    background-color: var(--ctl-primary-bg);
    background-image: var(--ctl-primary-face);
    box-shadow: var(--ctl-primary-rim), var(--ctl-lift);
    pointer-events: none;
  }

  /* The index line across the cap, the same white mark the knobs carry. */
  .cap::after {
    content: "";
    position: absolute;
    left: 50%;
    top: 50%;
    width: 13px;
    height: 2.5px;
    translate: -50% -50%;
    border-radius: var(--r-full);
    background: var(--ctl-primary-fg);
    opacity: 0.9;
  }

  .label {
    margin-top: 2px;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.01em;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .value {
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }

  .value.lit {
    color: var(--text-muted);
  }

  .track:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
</style>
