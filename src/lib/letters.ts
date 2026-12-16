/**
 * Alphabet index for the fast-scroller.
 *
 * Browse lists come back from SQLite already sorted `COLLATE NOCASE`, so the
 * first row whose key starts with a letter is also that letter's first row in
 * the rendered list — the index is one pass over the keys, not a sort.
 *
 * Anything that does not start with an ASCII letter files under `#`: digits,
 * punctuation, and every non-Latin script. That is a deliberate simplification
 * rather than a claim of correctness — an A–Z strip cannot index Cyrillic or
 * CJK, and pretending otherwise would scatter those rows under whichever Latin
 * letter they happened to transliterate to.
 */

/** Where one letter's rows begin in the list. */
export interface LetterStop {
  /** `A`–`Z`, or `#` for everything else. */
  letter: string;
  /** Index of the first row under this letter. */
  index: number;
}

/** The letter a key files under. */
export function letterOf(key: string): string {
  const first = key.trim().charAt(0).toUpperCase();
  return first >= 'A' && first <= 'Z' ? first : '#';
}

/**
 * Build the stops for a sorted list of keys.
 *
 * Only letters that actually have rows get a stop, so the strip never offers
 * to jump somewhere empty.
 */
export function letterStops(keys: string[]): LetterStop[] {
  const stops: LetterStop[] = [];
  const seen = new Set<string>();
  let previous: string | null = null;

  for (let index = 0; index < keys.length; index += 1) {
    const letter = letterOf(keys[index] ?? '');
    if (letter === previous) continue;
    previous = letter;
    // One stop per letter, enforced rather than assumed. `#` in particular
    // occurs twice in a NOCASE-sorted list: digits and punctuation sort
    // before `A`, non-Latin scripts after `Z`, and both file under `#`.
    // A second `#` stop duplicates the FastScroller's each-key and crashes
    // it (`each_key_duplicate`). The first run wins, so `#` jumps to the
    // digit-titled rows at the top; the tail run simply has no stop of its
    // own, which is the same simplification `#` already declares.
    if (seen.has(letter)) continue;
    seen.add(letter);
    stops.push({ letter, index });
  }

  return stops;
}

/**
 * The letter covering a row index — the active letter while scrolling.
 *
 * Linear from the end rather than a binary search: there are at most 27 stops,
 * and the hot path is a scroll handler where a loop over 27 entries costs less
 * than the branches of a search.
 */
export function letterAtIndex(stops: LetterStop[], index: number): string | null {
  for (let i = stops.length - 1; i >= 0; i -= 1) {
    const stop = stops[i];
    if (stop && stop.index <= index) return stop.letter;
  }
  return null;
}
