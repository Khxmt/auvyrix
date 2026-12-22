<script lang="ts">
  /** The output level, left beside right, as two rising columns of square LEDs.
   *
   *  What it shows is `player.peak`, which the engine measures on the samples
   *  it hands to the device and publishes as each is heard. Nothing here knows
   *  about volume, the equaliser or how much audio is buffered ahead.
   *
   *  What is added here is only what an eye needs. A level rises at once and
   *  falls at a fixed rate, because the raw readings of music are a flicker;
   *  and the red lamp is held for a second, because the clip that lit it may
   *  have lasted a thousandth of one.
   *
   *  The red lamp is not the top of the scale. It is lit by a sample past full
   *  scale — one the device is not given as it was made — so a loud master
   *  that only touches the top lights every lamp but that one.
   *
   *  The fall is drawn on animation frames of its own rather than on the
   *  engine's events, since those stop the moment playback does and would
   *  leave the lamps frozen part-way down. The loop ends once all are dark.
   */

  import { player } from '../stores/player.svelte';

  /** Lamps that report a level, below the one that reports clipping. */
  const STEPS = 31;
  const DB_PER_STEP = 1.5;
  /** Level the first lamp lights at; the last is then at -1.5 dB. */
  const FLOOR_DB = -STEPS * DB_PER_STEP;
  /** Where green gives way to amber. */
  const HOT_DB = -12;
  const FALL_DB_PER_SECOND = 24;
  const CLIP_HOLD_MS = 1000;

  const LAMPS = Array.from({ length: STEPS }, (_, i) => FLOOR_DB + i * DB_PER_STEP);

  interface Column {
    name: string;
    /** How many level lamps are lit. */
    lit: number;
    clip: boolean;
  }

  const columns = $state<Column[]>([
    { name: 'L', lit: 0, clip: false },
    { name: 'R', lit: 0, clip: false }
  ]);

  // Plain, not `$state`: they change on every frame, and only the lamp count
  // they round to is worth telling the page about.
  const level = [-Infinity, -Infinity];
  /** Loudest reading since the last frame, waiting to be drawn. */
  const risen = [-Infinity, -Infinity];
  const clipUntil = [0, 0];
  let frame = 0;
  let last = 0;

  function lampsAt(db: number): number {
    return Math.max(0, Math.min(STEPS, Math.floor((db - FLOOR_DB) / DB_PER_STEP) + 1));
  }

  function draw(now: number) {
    let alight = false;
    columns.forEach((column, i) => {
      column.lit = lampsAt(level[i] ?? -Infinity);
      column.clip = now < (clipUntil[i] ?? 0);
      alight ||= column.lit > 0 || column.clip;
    });
    return alight;
  }

  function tick(now: number) {
    const fallen = (Math.max(0, now - last) / 1000) * FALL_DB_PER_SECOND;
    last = now;
    level.forEach((db, i) => {
      // The fall first, then the reading: a steady tone reads as itself
      // rather than as itself less one frame of falling.
      level[i] = Math.max(db - fallen, risen[i] ?? -Infinity);
      risen[i] = -Infinity;
    });
    frame = draw(now) ? requestAnimationFrame(tick) : 0;
  }

  $effect(() => {
    const now = performance.now();
    player.peak.forEach((peak, i) => {
      risen[i] = Math.max(risen[i] ?? -Infinity, 20 * Math.log10(peak));
      if (peak > 1) clipUntil[i] = now + CLIP_HOLD_MS;
    });
    // Drawn by the loop, never from here: writing `columns` in an effect that a
    // state event runs would draw twice per frame.
    if (frame === 0 && player.peak.some((peak) => peak > 0)) {
      last = now;
      frame = requestAnimationFrame(tick);
    }
  });

  $effect(() => () => cancelAnimationFrame(frame));
</script>

<!-- A picture to assistive technology, with a name and no value: a level that
     changes many times a second is not something to have read out. -->
<div
  class="meter"
  role="img"
  aria-label="Output level, left and right"
  title="Output level. The red light means the sound is clipping."
>
  {#each columns as column (column.name)}
    <span class="name">{column.name}</span>
    <span class="lamps">
      {#each LAMPS as db, i (db)}
        <span class="lamp" class:hot={db >= HOT_DB} class:on={i < column.lit}></span>
      {/each}
      <span class="lamp clip" class:on={column.clip}></span>
    </span>
  {/each}
</div>

<style>
  /* As wide as the key it stands under, so it is centred on it. The lamps are
     sized from the height there is, which is what they have to fit in; the cap
     stops them growing with a tall window. */
  .meter {
    --gap: 3px;
    --lamps: 32;
    display: grid;
    grid-template-rows: auto auto;
    justify-content: center;
    align-content: start;
    justify-items: center;
    gap: 6px 5px;
    width: var(--ctl-size);
    height: min(100%, 440px);
    container: meter / size;
  }

  .name {
    grid-row: 2;
    font-size: 10px;
    font-weight: 700;
    line-height: 1;
    color: var(--text-faint);
  }

  .lamps {
    grid-row: 1;
    display: flex;
    flex-direction: column-reverse;
    gap: var(--gap);
  }

  /* Square in every skin, so no radius token: the shape is the meter's own.
     The unlit lens keeps a little of its colour, as the lamps in
     `dsp/Led.svelte` do, so where red is can be seen before it lights.

     18px is the letter under the column and the space over it. */
  .lamp {
    --lamp: var(--meter-ok);
    position: relative;
    width: calc((100cqh - 18px - (var(--lamps) - 1) * var(--gap)) / var(--lamps));
    aspect-ratio: 1;
    background: color-mix(in oklab, var(--lamp) 16%, var(--meter-off));
    box-shadow: inset 0 1px 1px rgb(0 0 0 / 0.35);
  }

  .lamp.hot {
    --lamp: var(--meter-hot);
  }

  .lamp.clip {
    --lamp: var(--meter-clip);
  }

  /* The lit lens and its bloom, revealed by opacity alone. No transition: the
     fall is already smooth, and a fade on top would lag the sound. */
  .lamp::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(color-mix(in oklab, var(--lamp) 72%, white), var(--lamp) 60%);
    box-shadow: 0 0 6px color-mix(in oklab, var(--lamp) 55%, transparent);
    opacity: 0;
  }

  .lamp.on::after {
    opacity: 1;
  }

  .lamp.clip::after {
    box-shadow:
      0 0 5px var(--lamp),
      0 0 12px color-mix(in oklab, var(--lamp) 70%, transparent);
  }

  /* A short window. Every other lamp goes, for steps of 3 dB, because half as
     many squares can be seen and thirty-two specks cannot. The red one is the
     thirty-second and has to stay. */
  @container meter (height < 250px) {
    .lamps {
      --gap: 2px;
      --lamps: 17;
    }

    .lamp:nth-child(even):not(.clip) {
      display: none;
    }
  }
</style>
