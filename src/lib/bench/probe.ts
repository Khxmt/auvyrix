/**
 * Frame-time measurement for a scrolling list.
 *
 * Phase 4's "done when" is "a 50k-track library scrolls at 60 fps". That is a
 * claim about frames, so it needs frames counted rather than an impression of
 * smoothness. This drives a scroll container at a fixed velocity and records
 * the interval between every animation frame while it moves.
 *
 * **What this measures, and what it does not.** `requestAnimationFrame`
 * intervals measure when the *main thread* is handed a frame. That is the
 * right thing to measure here, because the thing at risk is main-thread work:
 * Svelte re-rendering the window of rows, `getBoundingClientRect` in a scroll
 * handler, artwork resolving through the bridge. It is not a compositor
 * measurement — a scroll that the compositor is driving alone can stay smooth
 * on screen while rAF is starved, and a dropped *composited* frame would not
 * appear here at all. Treat a clean result as "the main thread kept up", which
 * is the failure mode this code can actually have, and not as proof that no
 * frame was ever late anywhere.
 *
 * The scroll is driven by assigning `scrollTop` once per frame rather than by
 * `scrollBy({ behavior: 'smooth' })`, because smooth scrolling is implemented
 * by the engine at its own cadence and would make the velocity — and therefore
 * how much work each frame has to do — something the measurement cannot state.
 */

/** A frame budget. 60 fps is the claim; this is the interval it implies. */
export const FRAME_BUDGET_MS = 1000 / 60;

/**
 * How late a frame has to be before it counts as dropped.
 *
 * 1.5x the budget, not 1.0x: a frame delivered at 17.2ms on a 60Hz display has
 * not dropped anything, it has merely been timestamped a little late, and
 * counting those would report dropped frames on an idle page. At 1.5x a frame
 * can only be counted once at least one refresh has genuinely been missed.
 */
const DROPPED_AT_MS = FRAME_BUDGET_MS * 1.5;

export interface ProbeOptions {
  /** Scroll speed in pixels per second. */
  velocity: number;
  /** Give up after this long even if the end was never reached. */
  maxSeconds: number;
}

export interface ProbeResult {
  /** Frames observed while scrolling. */
  frames: number;
  /** Wall-clock seconds the scroll ran for. */
  seconds: number;
  /** Pixels actually travelled. Short of the request if the list ended. */
  pixels: number;
  /** Mean frames per second over the run: `frames / seconds`. */
  fps: number;
  /** Frame intervals in milliseconds, sorted. The frame graph, as numbers. */
  p50: number;
  p95: number;
  p99: number;
  worst: number;
  /** Frames later than {@link DROPPED_AT_MS}. */
  dropped: number;
  /** `dropped / frames`, as a percentage. */
  droppedPercent: number;
  /** Every interval, in order, for a caller that wants to draw the graph. */
  intervals: number[];
}

/**
 * The element a measurement should drive.
 *
 * Found by size rather than by class or a marker attribute, so the shipped
 * components carry nothing that exists only for the bench: the list being
 * measured is, by construction, the one with the most to scroll.
 */
export function findScrollable(root: ParentNode = document): HTMLElement | null {
  const candidates = root.querySelectorAll<HTMLElement>('*');
  let best: HTMLElement | null = null;
  let bestOverflow = 0;

  for (const element of candidates) {
    const overflow = element.scrollHeight - element.clientHeight;
    // A few pixels of overflow is a rounding artefact on a non-scrolling box,
    // not a list. Require something a scroll could meaningfully travel.
    if (overflow < 200) continue;
    const style = getComputedStyle(element);
    if (style.overflowY !== 'auto' && style.overflowY !== 'scroll') continue;
    if (overflow > bestOverflow) {
      best = element;
      bestOverflow = overflow;
    }
  }
  return best;
}

/** Wait for `count` animation frames. Used to let a list settle before and
 *  after a run, so mount work is not counted as scroll cost. */
export function settle(count = 10): Promise<void> {
  return new Promise((resolve) => {
    let left = count;
    const step = () => (left-- > 0 ? requestAnimationFrame(step) : resolve());
    requestAnimationFrame(step);
  });
}

/**
 * Scroll `target` at a fixed velocity and record every frame interval.
 *
 * Resolves once the list has reached its end or `maxSeconds` has elapsed.
 * Returns `null` if the element cannot scroll far enough to say anything.
 */
export async function measureScroll(
  target: HTMLElement,
  { velocity, maxSeconds }: ProbeOptions
): Promise<ProbeResult | null> {
  const travel = target.scrollHeight - target.clientHeight;
  if (travel < 200) return null;

  target.scrollTop = 0;
  // Let the first window of rows render before the clock starts. Without this
  // the initial mount lands in the first interval and shows as a 200ms frame
  // that has nothing to do with scrolling.
  await settle(12);

  const intervals: number[] = [];

  const started = performance.now();
  let previous = started;
  let position = 0;

  await new Promise<void>((resolve) => {
    const step = (now: number) => {
      const delta = now - previous;
      previous = now;

      // The first callback's interval is measured from before the settle and
      // is not a scroll frame, so it is recorded only once the list has
      // actually begun to move.
      if (position > 0) intervals.push(delta);

      position = Math.min(travel, position + (velocity * delta) / 1000);
      target.scrollTop = position;

      const elapsed = now - started;
      if (position >= travel || elapsed >= maxSeconds * 1000) {
        resolve();
        return;
      }
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });

  const seconds = (performance.now() - started) / 1000;
  if (intervals.length === 0) return null;

  const sorted = [...intervals].sort((a, b) => a - b);
  const dropped = intervals.filter((ms) => ms > DROPPED_AT_MS).length;

  return {
    frames: intervals.length,
    seconds,
    pixels: position,
    fps: intervals.length / seconds,
    p50: percentile(sorted, 0.5),
    p95: percentile(sorted, 0.95),
    p99: percentile(sorted, 0.99),
    worst: sorted[sorted.length - 1] ?? 0,
    dropped,
    droppedPercent: (dropped / intervals.length) * 100,
    intervals
  };
}

/** Nearest-rank percentile over an already-sorted array. */
function percentile(sorted: number[], fraction: number): number {
  if (sorted.length === 0) return 0;
  const rank = Math.ceil(fraction * sorted.length) - 1;
  return sorted[Math.min(Math.max(rank, 0), sorted.length - 1)] ?? 0;
}

/** Whether a result clears the phase's bar. Stated as a function rather than
 *  read off `fps`, because a mean of 60 with a 400ms stall in it is not a list
 *  that scrolls at 60 fps. */
export function meetsBar(result: ProbeResult): boolean {
  return result.p95 <= FRAME_BUDGET_MS * 1.5 && result.droppedPercent < 1;
}
