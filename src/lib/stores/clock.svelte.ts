/** The time where the listener is.
 *
 *  One timer for the window, on the turn of the minute, however many places
 *  show the time. The zone and the way it is written follow Settings → General;
 *  with nothing chosen there, they follow Windows. */

import { greeting, localDate } from '../greeting';
import { language, t } from '../i18n/index.svelte';
import { isZone, regionName, systemRegion, systemZone, uses12Hours, zoneName } from '../region';
import { settings } from './settings.svelte';

const MINUTE = 60_000;

class ClockState {
  now = $state.raw(new Date());

  /** Country in force, chosen or not. */
  readonly region = $derived(settings.region ?? systemRegion());

  /** Zone in force. One this webview has never heard of is as good as none. */
  readonly zone = $derived(
    settings.timeZone !== null && isZone(settings.timeZone) ? settings.timeZone : systemZone()
  );

  readonly hour12 = $derived(uses12Hours(this.region));

  /** `6:09 PM`, or `18:09`. */
  readonly time = $derived(
    this.now.toLocaleTimeString(language(), {
      hour: 'numeric',
      minute: '2-digit',
      hourCycle: this.hour12 ? 'h12' : 'h23',
      timeZone: this.zone
    })
  );

  readonly weekday = $derived(
    this.now.toLocaleDateString(language(), { weekday: 'long', timeZone: this.zone })
  );

  /** `December 23`. */
  readonly day = $derived(
    this.now.toLocaleDateString(language(), { day: 'numeric', month: 'long', timeZone: this.zone })
  );

  /** `2026-12-23`: the same string all day, so an effect can follow it. */
  readonly date = $derived(localDate(this.now, this.zone));

  readonly place = $derived(
    `${zoneName(this.zone, this.now)}, ${regionName(this.region, language())}`
  );

  /** `Good morning`, and to whom if they have said. */
  readonly greeting = $derived(this.greetingFor(settings.nickname));

  greetingFor(name: string): string {
    const words = t(greeting(this.now, this.zone));
    return name ? t('greeting.named', { greeting: words, name }) : words;
  }

  constructor() {
    if (typeof document === 'undefined') return;
    // Neither is ever removed: this instance lives as long as the document.
    const tick = () => {
      this.now = new Date();
      setTimeout(tick, MINUTE - (Date.now() % MINUTE));
    };
    tick();
    // A window hidden in the tray has its timers held back, and a computer that
    // was asleep had none.
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) this.now = new Date();
    });
  }
}

export const clock = new ClockState();
