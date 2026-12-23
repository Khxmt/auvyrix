<script lang="ts">
  /** Alphabet strip for jumping through a long browse list.
   *
   *  Direct manipulation, following `Slider.svelte`: pointer capture on down,
   *  so a drag that leaves the strip keeps selecting instead of stopping on
   *  the first row it passes over. Dragging down the strip scrubs through the
   *  alphabet; a tap jumps once.
   *
   *  Only letters that have rows are offered — see `letters.ts`. A strip that
   *  lets you press `Q` on a library with no Q is a strip that lies. */

  import { t } from './i18n/index.svelte';
  import type { LetterStop } from './letters';

  interface Props {
    stops: LetterStop[];
    /** Letter the list is currently showing, from `letterAtIndex`. */
    active?: string | null;
    /** Jump to this row index. */
    onPick: (index: number) => void;
  }

  let { stops, active = null, onPick }: Props = $props();

  let strip = $state<HTMLDivElement | undefined>();
  let dragging = $state(false);
  /** The pointer that started the drag. A second finger is not part of it. */
  let pointer = -1;
  /** The letter the pointer is over mid-drag, which leads the list by a frame
   *  and is what the enlarged label shows. */
  let hovered = $state<string | null>(null);

  /** The stop under a pointer position, by proportion of the strip's height.
   *  Clamped at both ends so a drag past either edge picks the first or last
   *  letter rather than nothing. */
  function stopAt(clientY: number): LetterStop | null {
    if (!strip || stops.length === 0) return null;
    const rect = strip.getBoundingClientRect();
    if (rect.height === 0) return null;
    const ratio = Math.min(1, Math.max(0, (clientY - rect.top) / rect.height));
    const index = Math.min(stops.length - 1, Math.floor(ratio * stops.length));
    return stops[index] ?? null;
  }

  function pick(clientY: number) {
    const stop = stopAt(clientY);
    if (!stop) return;
    hovered = stop.letter;
    onPick(stop.index);
  }

  function onPointerDown(e: PointerEvent) {
    if (dragging || e.button !== 0 || stops.length === 0) return;
    strip?.setPointerCapture(e.pointerId);
    pointer = e.pointerId;
    dragging = true;
    pick(e.clientY);
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    pick(e.clientY);
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== pointer) return;
    strip?.releasePointerCapture(e.pointerId);
    dragging = false;
    hovered = null;
  }

  /** Where the list currently is, as a position along the strip. Never -1:
   *  a list scrolled above its first stop still reads as that stop. */
  const activeIndex = $derived(
    Math.max(
      0,
      stops.findIndex((s) => s.letter === (hovered ?? active))
    )
  );

  function onKeyDown(e: KeyboardEvent) {
    const delta =
      e.key === 'ArrowDown' || e.key === 'ArrowRight'
        ? 1
        : e.key === 'ArrowUp' || e.key === 'ArrowLeft'
          ? -1
          : e.key === 'Home'
            ? -stops.length
            : e.key === 'End'
              ? stops.length
              : 0;
    if (delta === 0) return;
    e.preventDefault();

    const next = stops[Math.min(stops.length - 1, Math.max(0, activeIndex + delta))];
    if (next) onPick(next.index);
  }
</script>

{#if stops.length > 1}
  <!-- One control, not 27. The strip owns the pointer capture, so a letter
       that was its own button could never receive a click anyway, and 27 tab
       stops between the list and everything after it would be worse than
       useless. A slider is what this actually is: one value along an axis. -->
  <div
    class="strip"
    class:dragging
    bind:this={strip}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onkeydown={onKeyDown}
    role="slider"
    aria-orientation="vertical"
    aria-label={t('list.jumpToLetter')}
    aria-valuemin={0}
    aria-valuemax={stops.length - 1}
    aria-valuenow={activeIndex}
    aria-valuetext={stops[activeIndex]?.letter ?? ''}
    tabindex="0"
  >
    {#each stops as stop (stop.letter)}
      <span class="letter" class:active={stop.letter === (hovered ?? active)} aria-hidden="true">
        {stop.letter}
      </span>
    {/each}
  </div>
{/if}

<style>
  .strip {
    flex: none;
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: center;
    gap: 1px;
    width: max(22px, min(32px, var(--hit-min)));
    padding-block: 6px;
    border-radius: var(--r-full);
    /* The strip is a pointer target over its whole height, so a drag anywhere
       on it scrubs rather than landing between two letters. */
    touch-action: none;
    user-select: none;
    color: var(--text-faint);
    transition: background var(--t-fast) var(--ease-out);
  }

  .strip:hover,
  .strip.dragging,
  .strip:focus-visible {
    background: var(--bg-surface);
  }

  .letter {
    display: block;
    width: 100%;
    padding: 0;
    text-align: center;
    font-size: 9.5px;
    font-weight: 700;
    line-height: 1.5;
    letter-spacing: 0.02em;
    color: inherit;
    /* Pointer events belong to the strip, which owns the capture; a letter
       that swallowed them would break a drag the moment it crossed one. */
    pointer-events: none;
    transition:
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .letter.active {
    color: var(--accent);
    /* Scale, not font-size: a size change would reflow the whole strip on
       every letter the drag passes. */
    scale: 1.45;
  }
</style>
