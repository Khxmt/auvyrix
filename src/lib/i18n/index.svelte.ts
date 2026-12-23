/** The interface in the listener's language.
 *
 *  One JSON file per language, flat, with `en-US.json` as the base: its keys
 *  are the type of a key, so a word missing from another language is an error
 *  in `npm run check` rather than English in the middle of a sentence. To add
 *  a language, see CONTRIBUTING.md.
 *
 *  `t` reads reactive state, so text in markup or in a `$derived` changes with
 *  the language. Text worked out once, when a module loads, does not: a table
 *  up there holds a key, and whoever draws it calls `t`.
 *
 *  Imports no store, because the stores import this. */

import type { LanguageId } from '../ipc';
import enUS from './en-US.json';
import fil from './fil.json';

export type MessageKey = keyof typeof enUS;

/** The keys that have a form for one and a form for many, without the ending. */
export type CountKey = CountOf<MessageKey>;
type CountOf<K> = K extends `${infer Base}_other` ? Base : never;

type Params = Record<string, string | number>;

const messages: Record<LanguageId, Record<MessageKey, string>> = { 'en-US': enUS, fil };

/** What the pickers offer, in order. Each is named in its own language, so that
 *  it can be found by someone who cannot read the one that is on. */
export const LANGUAGES: { id: LanguageId; name: string; flag: string }[] = [
  { id: 'en-US', name: 'English (US)', flag: 'US' },
  { id: 'fil', name: 'Tagalog', flag: 'PH' }
];

let current = $state<LanguageId>('en-US');

const plurals = $derived(new Intl.PluralRules(current));
const numbers = $derived(new Intl.NumberFormat(current));

/** The language that is on, as a tag `Intl` takes. */
export function language(): LanguageId {
  return current;
}

/** Called by the settings store and nothing else: the choice is stored there. */
export function setLanguage(id: LanguageId) {
  // A backend newer than this build may know a language that this one lacks.
  current = id in messages ? id : 'en-US';
}

/** The text for a key, with `{name}` replaced from `params`. */
export function t(key: MessageKey, params?: Params): string {
  const text = messages[current][key];
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => String(params[name] ?? whole));
}

/** The text for a number of things. `{n}` is the number, grouped as the
 *  language groups it.
 *
 *  Tagalog does not change a noun for number, so its two forms say the same;
 *  both are there because the rules may ask for either. */
export function tn(key: CountKey, count: number, params?: Params): string {
  const form = plurals.select(count) === 'one' ? 'one' : 'other';
  return t(`${key}_${form}` as MessageKey, { n: numbers.format(count), ...params });
}

export function formatNumber(value: number): string {
  return numbers.format(value);
}

/** A date from seconds since the epoch, as `9 Dec 2026` is written here. */
export function formatDate(seconds: number, options: Intl.DateTimeFormatOptions): string {
  return new Date(seconds * 1000).toLocaleDateString(current, options);
}
