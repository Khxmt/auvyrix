/** Who is in the banner over the Artists and Genres lists.
 *
 *  Rust picks a few at random and they stay for as long as the app runs, so
 *  that going into one and back does not deal a new hand. A photo is looked up
 *  for the one on screen and the one that slides in next, one question at a
 *  time: Wikimedia asks for a pause after a handful. */

import { untrack } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import { ipc, IpcUnavailableError, type Feature, type GroupKind, type NamedGroup } from '../ipc';
import { settings } from './settings.svelte';

/** A photo on screen, with the credit its licence asks for. */
export interface HeroPhoto {
  url: string;
  title: string;
  author: string;
  license: string;
}

/** Pauses before asking again when nobody answered, in ms. Wikimedia's own are
 *  ten to thirty seconds. */
const RETRIES = [15_000, 30_000, 60_000];

/** How many Rust picks when there are that many. */
const FEATURES = 5;

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

class HeroesState {
  private readonly picks = $state<Record<GroupKind, Feature[]>>({ artist: [], genre: [] });
  private readonly shown = $state<Record<GroupKind, number>>({ artist: 0, genre: 0 });

  /** The listener stopped the slides. Until the app closes, on both pages. */
  paused = $state(false);

  /** By kind and name; null for one that is known to have none. A photo in here
   *  is loaded, so it can slide in whole. */
  private readonly photos = new SvelteMap<string, HeroPhoto | null>();

  /** The question under way. */
  private turn: Promise<unknown> | null = null;

  featuresOf(kind: GroupKind): Feature[] {
    return this.picks[kind];
  }

  indexOf(kind: GroupKind): number {
    return Math.min(this.shown[kind], Math.max(0, this.picks[kind].length - 1));
  }

  show(kind: GroupKind, index: number) {
    this.shown[kind] = index;
  }

  photoOf(kind: GroupKind, name: string): HeroPhoto | null {
    return settings.heroes.online ? (this.photos.get(`${kind}/${name}`) ?? null) : null;
  }

  /** Have picks out of `groups`, the list the banner stands over. Those a
   *  rescan took away are replaced and the others stay where they are. */
  async settle(kind: GroupKind, groups: NamedGroup[]) {
    const now = this.picks[kind];
    const kept = now.flatMap((pick) => {
      const group = groups.find((g) => same(g.name, pick.name));
      return group ? [{ ...pick, ...group }] : [];
    });
    if (kept.length < Math.min(FEATURES, groups.length)) {
      try {
        const fresh = await ipc.libraryFeatures(kind);
        kept.push(...fresh.filter((f) => !kept.some((k) => same(k.name, f.name))));
      } catch (e) {
        if (!(e instanceof IpcUnavailableError)) console.error('library_features failed', e);
      }
      // Another list was settled meanwhile, and that answer is the newer one.
      if (this.picks[kind] !== now) return;
    }
    this.picks[kind] = kept.slice(0, FEATURES);
  }

  /** Find a pick's photo for as long as it is wanted. For an `$effect` in the
   *  banner; returns its cleanup. */
  watch(kind: GroupKind, name: string): (() => void) | undefined {
    if (!settings.loaded || !settings.heroes.show || !settings.heroes.online) return;
    let gone = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const find = async (attempt = 0) => {
      // Rust goes by the settings it has, so they have to be there first.
      await settings.heroesWritten;
      while (this.turn) await this.turn;
      if (gone || this.photos.has(`${kind}/${name}`)) return;
      this.turn = this.ask(kind, name);
      const answered = await this.turn;
      const pause = RETRIES[attempt];
      if (answered || gone || pause === undefined) return;
      timer = setTimeout(() => void find(attempt + 1), pause);
    };
    untrack(() => void find());
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }

  /** Whether there was an answer, which "there is none" is too. */
  private async ask(kind: GroupKind, name: string): Promise<boolean> {
    try {
      const found = await ipc.heroPhoto(kind, name);
      if (found) {
        const { convertFileSrc } = await import('@tauri-apps/api/core');
        const { path, ...credit } = found;
        const url = convertFileSrc(path);
        const image = new Image();
        image.src = url;
        // One whose file is gone is as good as none.
        const loaded = await image.decode().then(
          () => true,
          () => false
        );
        this.photos.set(`${kind}/${name}`, loaded ? { url, ...credit } : null);
      } else {
        this.photos.set(`${kind}/${name}`, null);
      }
      return true;
    } catch (e) {
      // The covers are there instead, so there is nothing to tell the listener.
      if (!(e instanceof IpcUnavailableError)) console.debug('no banner photo', e);
      return e instanceof IpcUnavailableError;
    } finally {
      this.turn = null;
    }
  }
}

export const heroes = new HeroesState();
