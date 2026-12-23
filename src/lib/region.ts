/** Countries, their time zones and how they write the time.
 *
 *  Everything but the list of codes comes from the webview's own locale data,
 *  so there is no table of zones here to go out of date. */

/** ISO 3166-1 alpha-2, less the places nobody lives. */
const CODES =
  'AD AE AF AG AI AL AM AO AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR ' +
  'BS BT BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ ' +
  'EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GT GU GW ' +
  'GY HK HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY ' +
  'KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU ' +
  'MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT ' +
  'PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC ' +
  'TD TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG US UY UZ VA VC VE VG VI VN VU WF WS YE YT ' +
  'ZA ZM ZW';

export const REGIONS: string[] = CODES.split(' ');

/** Newer than TypeScript's own description of `Intl.Locale`. Chromium had each
 *  as a property before it had the method. */
interface RegionLocale {
  getTimeZones?(): string[] | undefined;
  timeZones?: string[];
  getHourCycles?(): string[];
  hourCycles?: string[];
}

function localeOf(region: string): RegionLocale {
  return new Intl.Locale('und', { region }) as unknown as RegionLocale;
}

/** The zones a country has, or none if the webview does not say. */
export function zonesOf(region: string): string[] {
  const locale = localeOf(region);
  return locale.getTimeZones?.() ?? locale.timeZones ?? [];
}

/** Whether a country writes 6:00 PM rather than 18:00. */
export function uses12Hours(region: string): boolean {
  const locale = localeOf(region);
  const cycle = (locale.getHourCycles?.() ?? locale.hourCycles ?? [])[0];
  return cycle === 'h12' || cycle === 'h11';
}

/** The computer's own zone. */
export function systemZone(): string {
  return new Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/** The last answer of `systemRegion`, and the zone it was for. */
let located: { zone: string; region: string } | null = null;

/** The country this computer is in, as far as it knows.
 *
 *  Asked of the clock before the display language: a computer in Manila is as
 *  often as not set to US English, and its clock is still right. A zone that
 *  several countries share goes to the one the language names, if it is there.
 *
 *  Remembered, because asking every country for its zones takes long enough to
 *  hold up the first screen. */
export function systemRegion(): string {
  const zone = systemZone();
  if (located?.zone === zone) return located.region;
  const spoken = new Intl.Locale(navigator.language).region;
  const there = (region: string) => zonesOf(region).includes(zone);
  const region = spoken && there(spoken) ? spoken : (REGIONS.find(there) ?? spoken ?? 'US');
  located = { zone, region };
  return region;
}

/** Whether the webview can tell the time there. */
export function isZone(zone: string): boolean {
  try {
    new Intl.DateTimeFormat('en-US', { timeZone: zone });
    return true;
  } catch {
    return false;
  }
}

/** One per language: making one costs far more than asking it, and a list of
 *  countries asks 250 times. */
const names = new Map<string, Intl.DisplayNames>();

/** A country's name in `language`. */
export function regionName(region: string, language: string): string {
  let known = names.get(language);
  if (!known) names.set(language, (known = new Intl.DisplayNames(language, { type: 'region' })));
  return known.of(region) ?? region;
}

/** `America/Argentina/Buenos_Aires` as `Buenos Aires (GMT-3)`. */
export function zoneName(zone: string, now: Date): string {
  const city = (zone.split('/').pop() ?? zone).replaceAll('_', ' ');
  const offset = new Intl.DateTimeFormat('en-US', { timeZone: zone, timeZoneName: 'shortOffset' })
    .formatToParts(now)
    .find((part) => part.type === 'timeZoneName')?.value;
  return offset ? `${city} (${offset})` : city;
}

/** Which zone of a country to start on: the computer's own if it is one of
 *  them, else the one where it is the same time, else the first. */
export function defaultZone(region: string, now: Date): string | null {
  const zones = zonesOf(region);
  const own = systemZone();
  if (zones.includes(own)) return own;
  const clock = (timeZone: string) => now.toLocaleString('en-US', { timeZone });
  return zones.find((zone) => clock(zone) === clock(own)) ?? zones[0] ?? null;
}
