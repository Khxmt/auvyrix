/** What is behind the library pages, and the photo when it is one.
 *
 *  The choice is `settings.background`. The photo is Rust's: it decides when a
 *  new one is due, fetches it and keeps the file, and the webview only asks.
 *  Until there is a photo to show the gradient stands in, so a wallpaper with
 *  no connection is a background and not a hole. */

import { untrack } from 'svelte';
import { ipc, IpcUnavailableError } from '../ipc';
import { isLibraryView } from '../nav';
import { settings } from './settings.svelte';
import { ui } from './ui.svelte';

/** A photo on screen, with the credit its licence asks for. */
export interface Photo {
  url: string;
  title: string;
  author: string;
  license: string;
}

/** How often Rust is asked whether a photo has had its time. Mostly the answer
 *  is the photo already shown, which costs a round trip and no request. */
const ASK_EVERY_MS = 5 * 60 * 1000;

class BackgroundState {
  photo = $state<Photo | null>(null);

  /** A new photo is on its way. */
  busy = $state(false);

  /** Why there is no new photo, as Rust put it, or null. */
  problem = $state<string | null>(null);

  /** Whether the page on screen has a background at all. */
  readonly shown = $derived(
    settings.loaded && settings.background.mode !== 'off' && isLibraryView(ui.view)
  );

  /** Keep the photo current for as long as the wallpaper is chosen. For one
   *  `$effect` in the shell; returns its cleanup. */
  watch(): (() => void) | undefined {
    if (!settings.loaded || settings.background.mode !== 'wallpaper') return;
    const change = settings.background.change;
    untrack(() => void this.ask());
    if (change !== 'hour' && change !== 'day') return;
    const timer = setInterval(() => void this.ask(), ASK_EVERY_MS);
    return () => clearInterval(timer);
  }

  /** Ask for the photo to show, or with `next` for a different one. */
  async ask(next = false) {
    if (this.busy) return;
    this.busy = true;
    this.problem = null;
    try {
      // Rust goes by the settings it has, so they have to be there first.
      await settings.backgroundWritten;
      const found = await ipc.wallpaper(next);
      const { convertFileSrc } = await import('@tauri-apps/api/core');
      const url = convertFileSrc(found.path);
      // The same file is the same photo: replacing it would fade it in again.
      if (this.photo?.url !== url) {
        this.photo = { url, title: found.title, author: found.author, license: found.license };
      }
    } catch (e) {
      if (e instanceof IpcUnavailableError) return;
      // Switched off while the question was on its way: not a problem to show.
      if (settings.background.mode === 'wallpaper') this.problem = String(e);
    } finally {
      this.busy = false;
    }
  }
}

export const background = new BackgroundState();
