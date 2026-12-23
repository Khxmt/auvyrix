/** Flags, as pictures.
 *
 *  Windows has no flag emoji: it draws the two letters instead. These are files
 *  in the bundle, from `country-flag-icons` (THIRD_PARTY_NOTICES.md), and each
 *  is read when it is first on screen. */

const files = import.meta.glob<string>('/node_modules/country-flag-icons/3x2/??.svg', {
  eager: true,
  import: 'default',
  // Left to itself Vite would write the small ones into the script, which is
  // nearly all of them.
  query: '?url&no-inline'
});

/** Where the flag of a country is, or null if there is no picture of it. */
export function flagUrl(region: string): string | null {
  return files[`/node_modules/country-flag-icons/3x2/${region}.svg`] ?? null;
}
