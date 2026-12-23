<script lang="ts">
  /** A parametric band's frequency or Q, as a horizontal fader.
   *
   *  The same control as `EqFader.svelte` laid on its side, and built from
   *  the same parts for the same reason: these two sliders sit directly under
   *  the bench of faders and place the very bands those faders lift, so a
   *  generic rail-and-dot slider there reads as a different kind of thing
   *  from the row it belongs to. Groove, ticks, lit track, moulded cap with a
   *  coloured index stripe — see `EqFader.svelte`, which documents each.
   *
   *  What differs, and why: the lit track grows from the **left**, not from
   *  the centre. A fader's zero is in the middle of its range and flat is the
   *  absence of a setting; a frequency has no zero and 20 Hz is a placement
   *  like any other, so there is nothing for a centre-lit track to mean here.
   *
   *  The cap carries the selected band's colour on its stripe, which is what
   *  ties these two rows to the chip above them and to the fader they are
   *  placing. Nothing else on the cap is coloured.
   *
   *  The value is a 0..1 ratio and the caller owns the scale: both of these
   *  are read logarithmically (see `DspPanel`'s `freqFromRatio`), and a
   *  slider that knew that would be a slider that only does frequencies.
   */

  interface Props {
    /** Normalised 0..1. */
    value: number;
    /** Live, on every pointer move and keypress. */
    onInput?: (v: number) => void;
    label: string;
    /** The real reading, for assistive technology — `1.2K hertz`, not `43%`. */
    valueText?: string;
    /** Stripe colour token, e.g. `var(--band-3)`. Defaults to the accent. */
    color?: string;
    /** Keyboard step as a fraction of the range. */
    step?: number;
    disabled?: boolean;
  }

  let {
    value,
    onInput,
    label,
    valueText,
    color = 'var(--accent)',
    step = 0.02,
    disabled = false
  }: Props = $props();

  /** The cap's width in pixels, as one number.
   *
   *  It is in the script and not only in the stylesheet because the pointer
   *  arithmetic needs it too: the cap's *centre* travels from half a cap in
   *  to half a cap from the far end, so that the cap's edges come to rest
   *  flush with the ends of the slot instead of hanging over them. A click
   *  has to map onto that same inset travel or the cap does not land under
   *  the finger. Two copies of this number is how that goes wrong. */
  const CAP_W = 18;

  let el: HTMLDivElement;
  let dragging = $state(false);
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;
  let draft = $state(0);

  const shown = $derived(dragging ? draft : Math.min(1, Math.max(0, value)));

  function ratioFrom(clientX: number): number {
    const r = el.getBoundingClientRect();
    const usable = r.width - CAP_W;
    if (usable <= 0) return 0;
    return Math.min(1, Math.max(0, (clientX - r.left - CAP_W / 2) / usable));
  }

  function onPointerDown(e: PointerEvent) {
    if (disabled || dragging || e.button !== 0) return;
    el.setPointerCapture(e.pointerId);
    pointer = e.pointerId;
    dragging = true;
    draft = ratioFrom(e.clientX);
    onInput?.(draft);
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    draft = ratioFrom(e.clientX);
    onInput?.(draft);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    el.releasePointerCapture(e.pointerId);
    dragging = false;
  }

  function onWheel(e: WheelEvent) {
    if (disabled) return;
    e.preventDefault();
    const by = step * (e.shiftKey ? 1 : 2);
    onInput?.(Math.min(1, Math.max(0, shown + (e.deltaY < 0 ? by : -by))));
  }

  function onKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    const big = e.shiftKey ? 5 : 1;
    let next: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') next = shown + step * big;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') next = shown - step * big;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = 1;
    if (next === null) return;
    e.preventDefault();
    // The player screen moves track on the arrow keys, and this control is
    // inside it — the same reason `Slider.svelte` and `EqFader.svelte` stop
    // the key here.
    e.stopPropagation();
    onInput?.(Math.min(1, Math.max(0, next)));
  }
</script>

<div
  bind:this={el}
  class="bslider"
  class:dragging
  class:disabled
  style:--p={shown}
  style:--cap-w="{CAP_W}px"
  style:--band-c={color}
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.round(shown * 100)}
  aria-valuetext={valueText}
  aria-disabled={disabled}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerUp}
  onwheel={onWheel}
  onkeydown={onKeyDown}
>
  <div class="ticks top" aria-hidden="true"></div>
  <div class="ticks bottom" aria-hidden="true"></div>
  <div class="groove"></div>
  <div class="fill"></div>
  <div class="head">
    <div class="cap"></div>
  </div>
</div>

<style>
  .bslider {
    --cap-h: 20px;
    position: relative;
    flex: 1;
    min-width: 0;
    height: 28px;
    cursor: grab;
    touch-action: none;
  }

  .bslider.dragging {
    cursor: grabbing;
  }

  .bslider.disabled {
    cursor: default;
    opacity: 0.45;
  }

  /* The slot, milled across the panel: deep shadow under the top lip of the
     cut and a hair of light along its floor, as in `EqFader`. */
  .groove {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 10px;
    translate: 0 -50%;
    border-radius: var(--r-full);
    background-color: var(--bg-sunken);
    background-image: linear-gradient(
      180deg,
      rgb(0 0 0 / 0.35),
      transparent 32%,
      transparent 70%,
      rgb(0 0 0 / 0.2)
    );
    box-shadow:
      inset 0 2px 4px rgb(var(--shadow-color) / calc(0.65 * var(--shadow-strength))),
      inset 0 -1px 0 rgb(255 255 255 / 0.07);
  }

  /* The printed scale, a quarter of the travel apart, above and below the
     slot where the cap cannot cover it. Static background: dragging over
     them costs no layout. */
  .ticks {
    position: absolute;
    left: 0;
    right: 0;
    height: 4px;
    pointer-events: none;
    background-image: repeating-linear-gradient(
      90deg,
      var(--border-strong) 0 1px,
      transparent 1px 25%
    );
  }

  .ticks.top {
    top: 0;
  }

  .ticks.bottom {
    bottom: 0;
  }

  /* The lit part of the slot, from the left end to under the cap's stripe.
     Inset by half a cap at each end so it spans exactly the cap's travel,
     which is what keeps its leading edge under the stripe at every position.
     Scaled, never resized. */
  .fill {
    position: absolute;
    left: calc(var(--cap-w) / 2);
    right: calc(var(--cap-w) / 2);
    top: 50%;
    height: 10px;
    translate: 0 -50%;
    border-radius: var(--r-full);
    transform-origin: left center;
    scale: var(--p, 0) 1;
    background-image: linear-gradient(
      180deg,
      color-mix(in oklab, var(--band-c) 70%, #ffffff),
      var(--band-c) 55%,
      color-mix(in oklab, var(--band-c) 75%, #000000)
    );
    box-shadow: 0 0 6px color-mix(in oklab, var(--band-c) 60%, transparent);
  }

  /* Spans the cap's travel, so a percentage translate is a fraction of that
     travel and the cap is placed without measuring anything — the same trick
     `Slider.svelte` uses, inset here so the cap stays inside its slot. */
  .head {
    position: absolute;
    inset-block: 0;
    left: calc(var(--cap-w) / 2);
    right: calc(var(--cap-w) / 2);
    translate: calc(var(--p, 0) * 100%);
    pointer-events: none;
  }

  /* The cap: the same moulded plastic thumb as the faders', turned to run
     across instead of up. Neutral body in `--ctl-primary-bg` — the one token
     dark in both themes — because the band's colour belongs to the stripe. */
  .cap {
    position: absolute;
    left: 0;
    top: 50%;
    width: var(--cap-w);
    height: var(--cap-h);
    margin-left: calc(var(--cap-w) / -2);
    translate: 0 -50%;
    border-radius: 5px;
    background-color: var(--ctl-primary-bg);
    background-image:
      /* grip ridges, running with the cap's long axis */
      repeating-linear-gradient(
        90deg,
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
      0 5px 9px rgb(var(--shadow-color) / calc(0.5 * var(--shadow-strength)));
  }

  /* The index stripe, standing across the cap rather than lying along it —
     a horizontal fader is read against the scale by a vertical mark. The
     band's colour, and the only coloured thing on the cap. */
  .cap::after {
    content: "";
    position: absolute;
    left: 50%;
    top: 50%;
    width: 3px;
    height: 12px;
    translate: -50% -50%;
    border-radius: var(--r-full);
    background: var(--band-c);
    box-shadow:
      inset 1px 0 1px rgb(0 0 0 / 0.4),
      1px 0 0 rgb(255 255 255 / 0.22),
      0 0 6px color-mix(in oklab, var(--band-c) 55%, transparent);
  }

  .bslider:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
    border-radius: var(--r-sm);
  }
</style>
