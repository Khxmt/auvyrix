/**
 * Reading design tokens from script.
 *
 * Almost nothing needs this: a token belongs in CSS, where the cascade applies
 * it and the four appearance axes compose without any of it reaching script.
 * Two places genuinely cannot stay in CSS:
 *
 * * The Web Animations API takes a number of milliseconds, not
 *   `var(--t-slow)`, so the shared-element transition has to read its duration
 *   — and reading it rather than hard-coding it is what makes the
 *   reduced-motion collapse in `reduced-motion.css` apply to it too.
 * * A virtualized grid computes its own row height in order to know which rows
 *   are visible, so the tile size has to be a number before layout rather than
 *   after it.
 *
 * Anything else that reaches for these functions probably wants a CSS rule.
 */

/** Read a token declared in milliseconds or seconds. */
export function tokenMs(name: string, fallback: number): number {
  const raw = readToken(name);
  if (raw === null) return fallback;
  if (raw.endsWith('ms')) return Number.parseFloat(raw) || fallback;
  if (raw.endsWith('s')) return (Number.parseFloat(raw) || fallback / 1000) * 1000;
  return fallback;
}

/** Read a token declared in pixels. */
export function tokenPx(name: string, fallback: number): number {
  const raw = readToken(name);
  if (raw === null || !raw.endsWith('px')) return fallback;
  const value = Number.parseFloat(raw);
  return Number.isFinite(value) && value > 0 ? value : fallback;
}

/** The resolved value of a custom property on `<html>`, where every token is
 *  declared, or null outside a document. */
function readToken(name: string): string | null {
  if (typeof document === 'undefined') return null;
  const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return raw === '' ? null : raw;
}
