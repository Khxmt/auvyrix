/** Whether the visualiser is actually on, for every surface that has to know.
 *
 *  What was asked for is `settings.visualizer`. What can be given depends on
 *  the graphics driver and on whether motion is welcome, and the surfaces that
 *  give way to it — the cover, the player's own background, the mini player's
 *  artwork — have to give way to the second and not to the first, or a machine
 *  that cannot draw it is left with nothing behind the controls. */

import { settings } from './settings.svelte';

/** Why it stopped: no WebGL 2, the context was taken away, or it would not
 *  load. */
export type VisualizerProblem = 'unsupported' | 'lost' | 'failed';

class VisualizerState {
  /** What went wrong this session, or null. */
  problem = $state<VisualizerProblem | null>(null);

  /** The visualiser on screen has faded all the way in, so whatever is
   *  underneath it can go. */
  settled = $state(false);

  /** Reduced motion wins over the switches, as it does over the brand mark:
   *  this is nothing but motion. */
  readonly allowed = $derived(!settings.reducedMotion && this.problem === null);
  readonly player = $derived(this.allowed && settings.visualizer.player);
  readonly mini = $derived(this.allowed && settings.visualizer.mini);
}

export const visualizer = new VisualizerState();
