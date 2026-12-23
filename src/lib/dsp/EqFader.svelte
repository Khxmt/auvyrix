<script lang="ts">
  import { t } from '../i18n/index.svelte';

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
   *  The index stripe across the cap's centre wears its band's colour
   *  (`--band-1` … `--band-10`, low to high across the spectrum — the
   *  colour-coded index of a hardware graphic EQ), so which band a cap
   *  belongs to reads before its label does. Only the stripe: the cap itself
   *  is the neutral moulded dark of the panel's other controls, because ten
   *  caps in ten full-strength hues is a toy, and the stripe is where the
   *  value is read off the scale anyway. The stem
   *  runs from that colour towards the theme's warning as the gain
   *  approaches the ends, which is the one place a fader can say "this is a
   *  lot" without a label: ±12 dB of boost on a loud master is going to need
   *  the preamp or the limiter. The preamp stripe passes no colour and keeps
   *  the accent, being no band.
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
    /** Cap colour token, e.g. `var(--band-3)`. Defaults to the accent. */
    color?: string;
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
    color = 'var(--accent)',
    disabled = false,
    dimmed = false
  }: Props = $props();

  /** Pointer travel worth the whole range. The track's own height: a fader
   *  that does not follow the finger is a fader that feels broken. */
  const travel = $derived(height);

  let el: HTMLDivElement;
  let dragging = $state(false);
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;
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

  /** The band colour until the gain is substantial, then towards the
   *  theme's warning. Composed from tokens, so a custom accent (the preamp,
   *  which passes no colour) and both themes come out right with no second
   *  rule. */
  const tone = $derived.by(() => {
    if (extent < 0.5) return 'var(--band-c)';
    const ramp = Math.round(((extent - 0.5) / 0.5) * 100);
    return `color-mix(in oklab, var(--band-c), var(--warning) ${ramp}%)`;
  });

  const readout = $derived(
    Math.abs(shown) < 0.05 ? '0.0' : `${shown > 0 ? '+' : ''}${shown.toFixed(1)}`
  );

  function send(next: number) {
    onInput?.(clamp(Math.round(next * 10) / 10));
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
    const scale = e.shiftKey ? 0.25 : 1;
    draft = clamp(startValue + ((startY - e.clientY) / travel) * range * 2 * scale);
    send(draft);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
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
  style:--band-c={color}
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
    aria-valuetext={t('dsp.decibels', { n: readout })}
    aria-orientation="vertical"
    aria-disabled={disabled}
    title={t('dsp.faderHint', { label: description ?? label, value: readout })}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    ondblclick={onDoubleClick}
    onwheel={onWheel}
    onkeydown={onKeyDown}
  >
    <div class="groove"></div>
    <div class="ticks left" aria-hidden="true"></div>
    <div class="ticks right" aria-hidden="true"></div>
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

  /* The slot the cap runs in: a groove milled into the panel, which is the
     inverse of the raised cap — deep shadow at the top of the cut, a hair of
     light along its floor, as a real slot catches light. */
  .groove {
    position: absolute;
    left: 50%;
    top: 0;
    width: 9px;
    height: 100%;
    translate: -50% 0;
    border-radius: var(--r-full);
    background-color: var(--bg-sunken);
    background-image: linear-gradient(
      90deg,
      rgb(0 0 0 / 0.35),
      transparent 30%,
      transparent 70%,
      rgb(0 0 0 / 0.35)
    );
    box-shadow:
      inset 0 2px 4px rgb(var(--shadow-color) / calc(0.65 * var(--shadow-strength))),
      inset 0 -1px 0 rgb(255 255 255 / 0.07);
  }

  /* Scale ticks either side of the slot, a quarter of the travel apart —
     the printed scale on a hardware EQ's panel. Static background, so a
     drag over them costs no layout. */
  .ticks {
    position: absolute;
    top: 0;
    width: 6px;
    height: 100%;
    pointer-events: none;
    background-image: repeating-linear-gradient(
      180deg,
      var(--border-strong) 0 1px,
      transparent 1px 25%
    );
  }

  .ticks.left {
    left: 1px;
  }

  .ticks.right {
    right: 1px;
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
    width: 9px;
    height: 50%;
    translate: -50% 0;
    transform-origin: top center;
    scale: 1 var(--extent);
    border-radius: var(--r-full);
    background: currentColor;
    box-shadow: 0 0 6px currentColor;
  }

  .stem.up {
    top: 0;
    transform-origin: bottom center;
  }

  /* The cap: a chunky thumb of moulded plastic on a stem, lit from above —
     the hardware fader cap, not a button. Three things sell the depth and
     none of them moves: a face that lightens towards the top edge and
     darkens towards the bottom, grip ridges pressed across the face, and a
     solid darker edge cast 3px below the body (the cap's own thickness)
     over a soft shadow on the panel. The white/black mixes are shading of
     the body colour, in the same spirit as `--ctl-rim`'s literal white rim:
     a raised edge is lit from above in both themes.

     The body is `--ctl-primary-bg`, the one token that is dark in both
     themes, because the band's colour belongs to the index stripe and not
     to the whole cap — see `.cap::after`. */
  .cap {
    position: absolute;
    left: 50%;
    top: 0;
    width: 30px;
    height: 26px;
    /* `--f` is 0 at the bottom and 1 at the top; the cap's own height is
       taken off so the travel is the track and not the track plus a cap. */
    translate: -50% calc((1 - var(--f)) * (var(--h) - 26px));
    border-radius: 5px;
    background-color: var(--ctl-primary-bg);
    background-image:
      repeating-linear-gradient(
        180deg,
        transparent 0 4px,
        rgb(0 0 0 / 0.16) 4px 5px,
        rgb(255 255 255 / 0.12) 5px 6px
      ),
      linear-gradient(
        180deg,
        color-mix(in oklab, var(--ctl-primary-bg) 52%, #ffffff),
        var(--ctl-primary-bg) 48%,
        color-mix(in oklab, var(--ctl-primary-bg) 65%, #000000)
      );
    box-shadow:
      inset 0 1px 0 rgb(255 255 255 / 0.5),
      inset 0 -2px 3px rgb(var(--shadow-color) / calc(0.45 * var(--shadow-strength))),
      inset 2px 0 3px -1px rgb(0 0 0 / 0.3),
      inset -2px 0 3px -1px rgb(0 0 0 / 0.3),
      0 3px 0 color-mix(in oklab, var(--ctl-primary-bg) 55%, #000000),
      0 6px 10px rgb(var(--shadow-color) / calc(0.5 * var(--shadow-strength)));
    pointer-events: none;
  }

  /* The index stripe across the centre of the cap: the band's colour, and
     the only place it appears on the cap. This is the line the value is
     actually read off against the scale, so it is the one part of the cap
     that has to be found at a glance — and a coloured inlay in a dark cap
     is far easier to find than a dark cap in a coloured one.

     Shaded as an inlay sitting in a cut: the light it displaces caught on
     the lower edge, shadow across the top of the channel, and a little of
     its own colour thrown onto the plastic around it. */
  .cap::after {
    content: "";
    position: absolute;
    left: 50%;
    top: 50%;
    width: 17px;
    height: 3px;
    translate: -50% -50%;
    border-radius: var(--r-full);
    background: var(--band-c);
    box-shadow:
      inset 0 1px 1px rgb(0 0 0 / 0.4),
      0 1px 0 rgb(255 255 255 / 0.22),
      0 0 6px color-mix(in oklab, var(--band-c) 55%, transparent);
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
    color: var(--band-c);
  }

  .track:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
</style>
