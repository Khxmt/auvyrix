<script lang="ts">
  /** Direct-manipulation slider used for seeking.
   *  Scrubbing is local until pointerup so the value doesn't fight engine
   *  position updates mid-drag.
   *
   *  The position is published to the styles as `--p`, a 0..1 number, and
   *  everything below places itself from it with `scale` and `translate`.
   *  Nothing animates `width`, `left` or `height`: this is the one control in
   *  the app that moves on every engine event, roughly 60 times a second, and
   *  a layout property at that rate is what made a drag stutter.
   *
   *  `variant` is presentation and nothing else. The three are one control
   *  with the same drag, the same keyboard and the same ARIA; they differ in
   *  what is drawn along the rail and in what marks the position. */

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
    /** How it is drawn: a round handle, a thin marker, or an ECG trace over
     *  the part already played. */
    variant?: 'default' | 'line' | 'pulse';
    /** Whether a `pulse` trace is scrolling. The caller decides what playing
     *  means to it; a trace frozen on a paused track is the point. */
    animated?: boolean;
  }

  let {
    value,
    onInput,
    onCommit,
    disabled = false,
    label = 'Slider',
    step = 0.02,
    size = 'md',
    variant = 'default',
    animated = false
  }: Props = $props();

  /** One heartbeat occupies 60 units of a 20-unit staff, and every beat is a
   *  different one: a real trace is not a tiling.
   *
   *  What has to stay regular is the loop. The scroll works by translating
   *  the whole path by a whole number of beats, and for that to be invisible
   *  the pattern has to repeat over exactly that distance — so `PERIOD`
   *  beats are drawn once, then drawn again, and the animation travels one
   *  `PERIOD`. The half that is left is what covers the bar while the first
   *  half scrolls away, which is why the period is wider than any seek bar
   *  the layout allows (14 beats is 42 times the bar's height; the widest
   *  bar is 560px against a 16px height). */
  const TILE = 60;
  const PERIOD = 14;

  /** mulberry32, seeded and fixed. Deterministic on purpose: the trace is
   *  meant to look irregular, not to *be* different every time it mounts,
   *  which would make it impossible to say what anyone was looking at. */
  function rng(seed: number): () => number {
    let a = seed;
    return () => {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  /** One beat, as relative commands from the baseline back to it.
   *
   *  Each is exactly `TILE` wide however its innards fall — the flat run
   *  after the T wave takes up whatever the rest did not — so the beats vary
   *  in shape and in where they sit without the period drifting. Amplitudes
   *  are bounded to keep the stroke inside the staff. */
  function beat(rnd: () => number): string {
    const to1 = (n: number) => Math.round(n * 10) / 10;
    const lead = to1(5 + rnd() * 11);
    const p = to1(0.8 + rnd() * 1.6);
    const r = to1(5.5 + rnd() * 3.5);
    const s = to1(4 + rnd() * 4);
    const t = to1(1 + rnd() * 2.2);
    const tail = to1(TILE - lead - 20.5);
    return (
      `h${lead} l2 -${p} l2 ${p} h2 l1.5 1 l1.5 -${to1(r + 1)} ` +
      `l2 ${to1(r + s)} l1.5 -${s} h4 l2 -${t} l2 ${t} h${tail}`
    );
  }

  const ECG = (() => {
    const rnd = rng(0x9e3779b9);
    const beats = Array.from({ length: PERIOD }, () => beat(rnd));
    return [...beats, ...beats].map((d, i) => `M${i * TILE} 10 ${d}`).join(' ');
  })();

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
    // The player screen is a dialog that moves track on the arrow keys, and
    // this slider is inside it: without stopping the key here, nudging the
    // seek bar from the keyboard also skipped to the next track.
    e.stopPropagation();
    onCommit?.(Math.min(1, Math.max(0, next)));
  }
</script>

<div
  bind:this={el}
  class="slider {size} {variant}"
  class:dragging
  class:disabled
  style:--p={shown}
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
  {#if variant === 'pulse'}
    <!-- The trace stands in for the solid fill: it exists only as far as the
         playhead, so it reads as progress the way a filled bar does. -->
    <div class="ecg" class:running={animated}>
      <svg viewBox="0 0 {TILE * PERIOD * 2} 20" preserveAspectRatio="none" aria-hidden="true">
        <path d={ECG} />
      </svg>
    </div>
  {/if}

  <div class="track">
    <div class="bed">
      <div class="rail"></div>
      {#if variant !== 'pulse'}
        <div class="fill"></div>
      {/if}
    </div>
    <div class="head">
      <div class="thumb"></div>
    </div>
  </div>
</div>

<style>
  .slider {
    /* Geometry comes from the skin; see docs/ui-skins.md. */
    --h: var(--slider-h);
    --thumb-w: var(--slider-thumb);
    --thumb-h: var(--slider-thumb);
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
    --thumb-w: max(8px, calc(var(--slider-thumb) - 2px));
    --thumb-h: max(8px, calc(var(--slider-thumb) - 2px));
    height: 14px;
  }

  .slider.disabled {
    cursor: default;
    opacity: 0.45;
  }

  /* The geometry box, and the only thing here with a size. Its height never
     changes: the hover thickening is a vertical scale on `.bed` inside it. */
  .track {
    position: relative;
    width: 100%;
    height: var(--h);
  }

  /* Rail and fill together, so one scale thickens both and the thumb — which
     is outside it — is left alone. */
  .bed {
    position: absolute;
    inset: 0;
    border-radius: var(--r-full);
    transition: scale var(--t-fast) var(--ease-out);
  }

  .slider:hover .bed,
  .slider.dragging .bed {
    scale: 1 1.5;
  }

  .rail {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--border-strong);
  }

  /* Scaled rather than resized. The cost is the fill's right-hand cap, which
     squashes towards square at low values — a sub-pixel difference on a 3-6px
     track, with the thumb sitting over exactly that end, and the right price
     for keeping a 60Hz control off the layout path. */
  .fill {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--accent-gradient);
    transform-origin: left center;
    scale: var(--p, 0) 1;
  }

  /* Spans the track, so a percentage translate is a fraction of the track's
     own width and the thumb can be placed without measuring anything. */
  .head {
    position: absolute;
    inset-block: 0;
    inset-inline: 0;
    translate: calc(var(--p, 0) * 100%);
    pointer-events: none;
  }

  .thumb {
    position: absolute;
    top: 50%;
    left: 0;
    width: var(--thumb-w);
    height: var(--thumb-h);
    margin-top: calc(var(--thumb-h) * -0.5);
    margin-left: calc(var(--thumb-w) * -0.5);
    border-radius: 50%;
    background: var(--text);
    box-shadow: var(--shadow-1);
    opacity: 0;
    scale: 0.4;
    transition:
      opacity var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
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

  /* --- line, and the marker both it and pulse use --- */

  /* A marker rather than a handle: a thin bar standing across the rail,
     taller than it is wide and no wider than it has to be to be aimed at. It
     keeps the handle's manners — nothing is drawn until the pointer is over
     the bar or the bar is being dragged. */
  .slider.line,
  .slider.pulse {
    --thumb-w: 3px;
    --thumb-h: max(12px, calc(var(--h) * 3.2));
  }

  .slider.line .thumb,
  .slider.pulse .thumb {
    border-radius: var(--r-full);
    background: var(--accent);
  }

  /* --- pulse --- */

  /* Taller than the other two, because a trace needs somewhere to spike. The
     rail stays exactly where it was, down the middle of it. */
  .slider.pulse {
    --ecg-h: 20px;
    height: var(--ecg-h);
  }

  .slider.pulse.sm {
    --ecg-h: 16px;
  }

  /* Clipped at the playhead, which is what makes the trace the progress.
     `clip-path` rather than a width: an inset from the right repaints a 20px
     strip, where a width would relayout the row around it on every engine
     event. */
  .ecg {
    position: absolute;
    inset: 0;
    clip-path: inset(0 calc(100% - var(--p, 0) * 100%) 0 0);
    pointer-events: none;
  }

  /* The staff is 20 units tall in a box of `--ecg-h`, so a unit is
     `--ecg-h / 20`; a beat is 60 units, which is three times the height, and
     the path is two periods of fourteen — 84 times the height. That
     arithmetic is what keeps `preserveAspectRatio: none` honest: the
     horizontal and vertical scales come out equal, so the trace is drawn in
     proportion rather than stretched flat. */
  .ecg svg {
    position: absolute;
    left: 0;
    top: 0;
    height: 100%;
    width: calc(var(--ecg-h) * 84);
    fill: none;
    stroke: var(--accent);
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    /* One period per cycle at 1.6s a beat, so the restart lands exactly where
       the pattern repeats itself and nothing jumps. A transform, so the
       scroll stays on the compositor. */
    animation: ecg-scroll 22.4s linear infinite;
    animation-play-state: paused;
  }

  .ecg.running svg {
    animation-play-state: running;
  }

  @keyframes ecg-scroll {
    from {
      translate: 0;
    }
    to {
      translate: calc(var(--ecg-h) * -42);
    }
  }

  /* This duration is hand-written rather than a motion token, because a token
     collapsed to 1ms would spin the trace rather than stop it — so reduced
     motion is honoured here by hand instead, in both its halves: the OS
     setting, and the one in Settings that may force it on regardless. */
  @media (prefers-reduced-motion: reduce) {
    .ecg svg {
      animation: none;
    }
  }

  :global([data-motion="reduced"]) .ecg svg {
    animation: none;
  }
</style>
