<script lang="ts">
  /** The chain's response, drawn.
   *
   *  What the faders cannot show: ten bells at one octave spacing do not add
   *  up to the shape their caps trace, and the tone shelves are not on the
   *  fader row at all. The curve is the shape of what is actually being done
   *  to the music, and it is drawn from the same cookbook formulae the engine
   *  builds its coefficients from — see `stores/dsp.svelte.ts`, where that
   *  one duplication is argued for.
   *
   *  Draggable, when the caller passes `onBandGain`. A drag sets the gain of
   *  the band nearest the pointer — there is only one writer (`setBand` in the
   *  store, shared with the faders), so the two controls cannot disagree about
   *  the numbers; they differ only in how a hand reaches them. The faders stay
   *  the keyboard path and the precise path. What a drag cannot do is set the
   *  *combined* response at the pointer exactly, because ten bells at one
   *  octave spacing sum — setting the nearest band to the pointer's height is
   *  the direct-manipulation convention every graphic EQ curve uses, and the
   *  redrawn curve shows the summed result immediately.
   */

  import { t } from '../i18n/index.svelte';
  import type { CurvePoint } from '../stores/dsp.svelte';

  interface Props {
    points: CurvePoint[];
    /** Half the vertical span, in decibels. */
    range?: number;
    /** Drawn height in pixels. */
    height?: number;
    /** Dim it when the stage it describes is switched off. */
    dimmed?: boolean;
    /** Band centres in hertz, low to high, that a drag resolves against —
     *  the effective ones (placed in parametric mode, ISO in graphic). */
    bandFreqs?: number[];
    /** Dragging here sets this band's gain. Omit for a plain readout. */
    onBandGain?: (index: number, db: number) => void;
  }

  let {
    points,
    range = 15,
    height = 92,
    dimmed = false,
    bandFreqs = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
    onBandGain
  }: Props = $props();

  /** The drawing grid. Fixed, with `preserveAspectRatio="none"` and
   *  non-scaling strokes, so the box can be any width without the line
   *  thickness or the type stretching with it. */
  const W = 1000;
  const H = 400;

  const LOW_HZ = 20;
  const HIGH_HZ = 20000;
  const SPAN = Math.log(HIGH_HZ / LOW_HZ);

  function x(hz: number): number {
    return (Math.log(hz / LOW_HZ) / SPAN) * W;
  }

  function y(db: number): number {
    const clamped = Math.max(-range, Math.min(range, db));
    return H / 2 - (clamped / range) * (H / 2);
  }

  /** The curve as a path, and the same path closed along the centre line so
   *  it can be filled. Filled to the centre rather than to the floor: this
   *  is a chart of gain and cut, and the thing being shown is the distance
   *  from flat. */
  const line = $derived(
    points.map((point, i) => `${i === 0 ? 'M' : 'L'}${x(point.hz).toFixed(1)} ${y(point.db).toFixed(1)}`).join(' ')
  );

  const area = $derived(points.length === 0 ? '' : `${line} L${W} ${H / 2} L0 ${H / 2} Z`);

  /** Gridlines, in decibels. The ends of the fader range and half way. */
  const GRID = [12, 6, -6, -12];

  /** Frequency marks, at the decade boundaries people name. */
  const MARKS: { hz: number; label: string }[] = [
    { hz: 100, label: '100' },
    { hz: 1000, label: '1K' },
    { hz: 10000, label: '10K' }
  ];

  // --- dragging ----------------------------------------------------------

  let dragging = false;
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;

  function applyDrag(e: PointerEvent) {
    if (!onBandGain) return;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return;
    const rx = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const ry = Math.min(1, Math.max(0, (e.clientY - rect.top) / rect.height));
    const hz = Math.exp(Math.log(LOW_HZ) + rx * SPAN);
    const db = (0.5 - ry) * 2 * range;

    // The band nearest in log frequency — the same spacing the drawing and
    // the faders use, so the hand lands on the band it is over.
    let nearest = 0;
    let best = Infinity;
    for (let i = 0; i < bandFreqs.length; i += 1) {
      const d = Math.abs(Math.log(hz / (bandFreqs[i] ?? hz)));
      if (d < best) {
        best = d;
        nearest = i;
      }
    }
    onBandGain(nearest, db);
  }

  function onPointerDown(e: PointerEvent) {
    if (!onBandGain || dragging || e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = true;
    pointer = e.pointerId;
    applyDrag(e);
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (dragging && e.pointerId === pointer) applyDrag(e);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    dragging = false;
    try {
      (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    } catch {
      // Already released (pointercancel after capture loss); nothing to undo.
    }
  }
</script>

<div
  class="curve"
  class:dimmed
  class:draggable={!!onBandGain}
  style:--h="{height}px"
  role="group"
  aria-label={t('dsp.curve')}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerUp}
>
  <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" aria-hidden="true">
    {#each GRID as db (db)}
      <line class="grid" x1="0" y1={y(db)} x2={W} y2={y(db)} vector-effect="non-scaling-stroke" />
    {/each}
    {#each MARKS as mark (mark.hz)}
      <line
        class="grid vertical"
        x1={x(mark.hz)}
        y1="0"
        x2={x(mark.hz)}
        y2={H}
        vector-effect="non-scaling-stroke"
      />
    {/each}
    <line
      class="zero"
      x1="0"
      y1={H / 2}
      x2={W}
      y2={H / 2}
      vector-effect="non-scaling-stroke"
    />

    {#if points.length > 1}
      <path class="area" d={area} />
      <path class="line" d={line} vector-effect="non-scaling-stroke" />
    {/if}
  </svg>

  <!-- Labels outside the SVG: inside a `preserveAspectRatio="none"` box the
       type would stretch with the width. -->
  <div class="marks" aria-hidden="true">
    {#each MARKS as mark (mark.hz)}
      <span style:left="{(x(mark.hz) / W) * 100}%">{mark.label}</span>
    {/each}
  </div>
</div>

<style>
  .curve {
    position: relative;
    height: var(--h);
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-sunken);
    /* Sunken, like the fader grooves: a readout cut into the panel rather
       than a card sitting on it. */
    box-shadow: inset 0 1px 3px rgb(var(--shadow-color) / calc(0.5 * var(--shadow-strength)));
    overflow: hidden;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .curve.dimmed {
    opacity: 0.5;
  }

  .curve.draggable {
    cursor: grab;
    /* The drag is the gesture; without this a touch drag scrolls the page
     * instead of moving a band. */
    touch-action: none;
  }

  .curve.draggable:active {
    cursor: grabbing;
  }

  svg {
    display: block;
    width: 100%;
    height: 100%;
  }

  .grid {
    stroke: var(--border);
    stroke-width: 1;
  }

  .grid.vertical {
    stroke-dasharray: 3 5;
  }

  .zero {
    stroke: var(--border-strong);
    stroke-width: 1;
  }

  .line {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2;
    stroke-linejoin: round;
    /* Static, like every other glow in the app. */
    filter: drop-shadow(0 0 4px var(--accent-glow));
  }

  .area {
    fill: var(--accent-soft);
    stroke: none;
  }

  .marks {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .marks span {
    position: absolute;
    bottom: 3px;
    translate: -50% 0;
    font-size: 9.5px;
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
  }
</style>
