/** What time of day it is for the listener, in the zone they gave. */

import type { MessageKey } from './i18n/index.svelte';

/** The key of the greeting for this time of day. */
export function greeting(now: Date, timeZone: string): MessageKey {
  const hour = Number(
    now.toLocaleTimeString('en-US', { hour: '2-digit', hourCycle: 'h23', timeZone })
  );
  if (hour >= 5 && hour < 12) return 'greeting.morning';
  if (hour >= 12 && hour < 18) return 'greeting.afternoon';
  // Through the night as well: "Good night" is how one says goodbye.
  return 'greeting.evening';
}

/** `2026-12-22` where the listener is. `toISOString` would give the date in
 *  Greenwich, which is another day for part of every day. */
export function localDate(now: Date, timeZone: string): string {
  const parts = new Intl.DateTimeFormat('en-US', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    timeZone
  }).formatToParts(now);
  const of = (type: string) => parts.find((part) => part.type === type)?.value ?? '';
  return `${of('year')}-${of('month')}-${of('day')}`;
}
