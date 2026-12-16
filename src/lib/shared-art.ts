/**
 * The shared-element transition from a list row into the player.
 *
 * A FLIP: the tile the user clicked is measured before the player opens, the
 * player's hero artwork is measured after it mounts, and the hero is animated
 * from the first rect to its own. Nothing moves between the two — one element
 * is replaced by another, and the animation makes that read as the same cover
 * growing out of the list.
 *
 * Only `transform` is animated, and `transform-origin` is pinned to the top
 * left so a single translate-and-scale covers both the move and the resize.
 * Animating `width`, `height`, `top` or `left` would relayout the player on
 * every frame, which in WebView2 drops the transition to single digits of fps.
 *
 * The duration is read from `--t-slow` at run time rather than hard-coded, so
 * the reduced-motion collapse in `reduced-motion.css` applies here too: a
 * hand-written duration would keep animating for someone who asked it not to.
 */
import { tokenMs } from './tokens';

/** Where a cover was on screen when it was clicked. */
export interface ArtOrigin {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Measure an element's position, for use as a transition origin. */
export function captureOrigin(element: Element | null | undefined): ArtOrigin | null {
  if (!element) return null;
  const rect = element.getBoundingClientRect();
  if (rect.width === 0 || rect.height === 0) return null;
  return { x: rect.x, y: rect.y, width: rect.width, height: rect.height };
}

/**
 * Animate `target` from `origin` to where it already is.
 *
 * Call once the target is laid out at its final size. A missing origin — the
 * player opened from the now-playing bar, or from a keyboard shortcut with
 * nothing on screen to grow from — simply does nothing, and the player's own
 * entrance animation stands in.
 */
export function playSharedArt(target: HTMLElement | undefined, origin: ArtOrigin | null) {
  if (!target || !origin) return;
  if (typeof target.animate !== 'function') return;

  const rect = target.getBoundingClientRect();
  if (rect.width === 0 || rect.height === 0) return;

  const dx = origin.x - rect.x;
  const dy = origin.y - rect.y;
  const sx = origin.width / rect.width;
  const sy = origin.height / rect.height;

  // A delta of a pixel or two is a layout rounding difference, not a move
  // worth animating — playing it anyway shows as a flicker on open.
  if (Math.abs(dx) < 2 && Math.abs(dy) < 2 && Math.abs(sx - 1) < 0.02) return;

  const duration = tokenMs('--t-slow', 380);
  if (duration <= 1) return;

  target.animate(
    [
      {
        // Pinned here, per animation, rather than in CSS on each target:
        // the math above assumes a top-left origin, and a stylesheet rule
        // is one forgotten class away from silently breaking it (an earlier
        // version documented the pin and never applied it — the default
        // centre origin displaced every FLIP by half the size difference).
        transformOrigin: '0 0',
        transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`,
        opacity: 0.85
      },
      { transformOrigin: '0 0', transform: 'none', opacity: 1 }
    ],
    {
      duration,
      // Symmetric ease-in-out, not `--ease-out`: ease-out starts at maximum
      // velocity, so a growing cover lurched away from the tile it came
      // from and then crawled into place. Restated here because the Web
      // Animations API takes no CSS variable.
      easing: 'cubic-bezier(0.4, 0, 0.2, 1)',
      composite: 'replace'
    }
  );
}
