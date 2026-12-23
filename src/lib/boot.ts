/** The loading screen's exit.
 *
 *  The screen itself is markup in `index.html`, so that it is the first thing
 *  painted and does not wait for this bundle. */

import { ui } from './stores/ui.svelte';
import { tokenMs } from './tokens';

/** The least it is up for, counted from the window's first moment. The app is
 *  often ready sooner, and a logo that only flickers looks like a fault. */
const SHOWN_MS = 1200;

/** Take the loading screen away. Called once, when there is an app under it. */
export function finishBoot() {
  setTimeout(
    () => {
      ui.booted = true;
      const screen = document.getElementById('boot');
      if (!screen) return;
      screen.classList.add('gone');
      setTimeout(() => screen.remove(), tokenMs('--t-slow', 380));
    },
    Math.max(0, SHOWN_MS - performance.now())
  );
}
