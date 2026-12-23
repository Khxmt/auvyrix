/** What the places music is streamed from are called on screen. */

import type { MessageKey } from './i18n/index.svelte';
import type { SourceId } from './ipc';

interface SourceNames {
  /** On a switch between sources. */
  label: string;
  /** Inside a sentence. */
  name: MessageKey;
  /** The button that opens a page there. */
  open: MessageKey;
  /** What its search looks through. */
  searchesBy: MessageKey;
}

export const SOURCES: Record<SourceId, SourceNames> = {
  archive: {
    label: 'Internet Archive',
    name: 'source.archive.name',
    open: 'source.archive.open',
    searchesBy: 'source.archive.searchesBy'
  },
  jamendo: {
    label: 'Jamendo',
    name: 'source.jamendo.name',
    open: 'source.jamendo.open',
    searchesBy: 'source.jamendo.searchesBy'
  }
};

/** Where a queue item's `path` is streamed from, or null for a file. */
export function sourceOf(path: string): SourceId | null {
  const name = /^stream:([a-z]+)\//.exec(path)?.[1];
  return name === 'archive' || name === 'jamendo' ? name : null;
}
