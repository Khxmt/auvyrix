/** What the Credits page lists.
 *
 *  `libraries.json` is made by `tools/gen_credits.mjs` and is the whole truth
 *  about what ships: names, versions, licences and their texts. The tables here
 *  only say what the main ones are *for*, which no registry knows. */

import type { MessageKey } from '../i18n/index.svelte';
import type { Credit } from '../ipc';

export interface Library {
  from: Credit['from'];
  name: string;
  title: string;
  /** Empty for what comes with the compiler or without a version of its own. */
  version: string;
  /** As the package declares it, an SPDX expression where it is one. */
  license: string;
  /** Positions in `Credits.texts`. */
  texts: number[];
}

export interface Credits {
  libraries: Library[];
  texts: string[];
}

/** The list, 280 KB of mostly licences, fetched when the page is opened. */
export async function loadCredits(): Promise<Credits> {
  return (await import('./libraries.json')).default as Credits;
}

/** The GPL, which Auvyrix itself is under. */
export async function loadOwnLicense(): Promise<string> {
  return (await import('../../../LICENSE?raw')).default;
}

/** The libraries a listener would notice the absence of, by name in the list. */
export const FEATURED: readonly { name: string; use: MessageKey }[] = [
  { name: 'symphonia', use: 'credits.use.symphonia' },
  { name: 'wasapi', use: 'credits.use.wasapi' },
  { name: 'cpal', use: 'credits.use.cpal' },
  { name: 'windows', use: 'credits.use.windows' },
  { name: 'lofty', use: 'credits.use.lofty' },
  { name: 'sqlite', use: 'credits.use.sqlite' },
  { name: 'notify', use: 'credits.use.notify' },
  { name: 'image', use: 'credits.use.image' },
  { name: 'ureq', use: 'credits.use.ureq' },
  { name: 'butterchurn', use: 'credits.use.butterchurn' },
  { name: 'country-flag-icons', use: 'credits.use.flags' },
  { name: 'tauri', use: 'credits.use.tauri' },
  { name: 'webview2', use: 'credits.use.webview2' },
  { name: 'svelte', use: 'credits.use.svelte' },
  { name: 'rust', use: 'credits.use.rust' }
];

/** The services Auvyrix asks. Each `id` is one `credits.rs` has a page for. */
export const SERVICES: readonly { id: string; title: string; use: MessageKey }[] = [
  { id: 'archive', title: 'Internet Archive', use: 'credits.service.archive' },
  { id: 'jamendo', title: 'Jamendo', use: 'credits.service.jamendo' },
  { id: 'lrclib', title: 'LRCLIB', use: 'credits.service.lrclib' },
  { id: 'commons', title: 'Wikimedia Commons', use: 'credits.service.commons' },
  { id: 'wikidata', title: 'Wikidata', use: 'credits.service.wikidata' },
  { id: 'itunes', title: 'iTunes Search', use: 'credits.service.itunes' },
  { id: 'musicbrainz', title: 'MusicBrainz', use: 'credits.service.musicbrainz' },
  { id: 'coverart', title: 'Cover Art Archive', use: 'credits.service.coverart' }
];
