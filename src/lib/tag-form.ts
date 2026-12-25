/** What the two tag editors share: reading a number field, and working out what
 *  was changed. A save sends only that, because what a form shows is a reading
 *  of the file (a year out of a full date, several artists on one line) and
 *  sending the rest back would replace the original with the reading. */

/** What a number field can hold. Svelte writes a number into the value bound to
 *  an `<input type="number">`, or null when it is empty; the string is what the
 *  form put there before anyone typed. */
export type NumberField = string | number | null;

/** A field's whole number, or null when it is empty or not a number. */
export function numberOrNull(field: NumberField): number | null {
  if (field === null || String(field).trim() === '') return null;
  const value = Number(field);
  return Number.isFinite(value) ? Math.trunc(value) : null;
}

/** The fields of `now` that differ from `before`. */
export function changedFields<T extends object>(before: T, now: T): Partial<T> {
  const changed: Partial<T> = {};
  for (const key of Object.keys(now) as (keyof T)[]) {
    if (now[key] !== before[key]) changed[key] = now[key];
  }
  return changed;
}
