/** The curated preset pack, as a list. The presets themselves are loaded one
 *  at a time — see `milkdrop.ts` — so naming them all costs a few kilobytes. */

import type { VisualizerCycleId } from '../ipc';
import manifest from './presets.json';

export interface PresetInfo {
  id: string;
  title: string;
  authors: string;
}

export const presets: readonly PresetInfo[] = manifest;

/** The preset called `id`, or the first for none and for one that has gone. */
export function presetOr(id: string | null): PresetInfo {
  const found = presets.find((p) => p.id === id) ?? presets[0];
  if (!found) throw new Error('the preset pack is empty');
  return found;
}

/** The id `step` places along from `id`, going round at either end. */
export function neighbour(id: string, step: 1 | -1): string {
  const at = presets.findIndex((p) => p.id === id);
  return presets[(at + step + presets.length) % presets.length]?.id ?? id;
}

/** What follows `id` when cycling. Random never repeats the one showing. */
export function following(id: string, cycle: VisualizerCycleId): string {
  if (cycle === 'off') return id;
  if (cycle === 'order') return neighbour(id, 1);
  const others = presets.filter((p) => p.id !== id);
  return others[Math.floor(Math.random() * others.length)]?.id ?? id;
}
