<script lang="ts">
  /** The MilkDrop picture, filling whatever positioned box it is put in.
   *
   *  Decides when `Milkdrop` runs. Never while paused, which leaves the last
   *  frame standing, and never while the window is out of sight: Tauri hides a
   *  window without telling the page, so a player in the tray would go on
   *  drawing for nobody.
   *
   *  Inert to the pointer. In the mini player it lies over the drag region. */

  import { untrack } from 'svelte';
  import { player } from '../stores/player.svelte';
  import { settings } from '../stores/settings.svelte';
  import { visualizer } from '../stores/visualizer.svelte';
  import { inTauri } from '../tauri';
  import { tokenMs } from '../tokens';
  import { Milkdrop, WebGlUnavailableError } from './milkdrop';
  import { following, presetOr } from './presets';

  interface Props {
    /** On its way out with the player it backs. */
    closing?: boolean;
    /** The settings preview: runs with nothing playing, and stays on the
     *  chosen preset so that choosing one shows it. */
    preview?: boolean;
  }

  let { closing = false, preview = false }: Props = $props();

  /** How often to ask whether the window can be seen. */
  const VISIBILITY_POLL_MS = 1000;

  /** Frames drawn even when nothing is playing, so that opening the player on
   *  a paused track leaves a picture there. A preset builds its picture up from
   *  the frames before, so the first few are nearly empty. */
  const OPENING_FRAMES = 90;

  let canvas = $state<HTMLCanvasElement | undefined>();
  let width = $state(0);
  let height = $state(0);
  let milkdrop = $state.raw<Milkdrop | null>(null);
  let hidden = $state(false);
  let drawn = $state(false);
  let opened = $state(false);

  const chosen = $derived(presetOr(settings.visualizer.preset).id);
  let current = $state(untrack(() => chosen));

  const running = $derived(!hidden && (preview || player.isPlaying || !opened));
  const cycling = $derived(!preview && settings.visualizer.cycle !== 'off');

  $effect(() => {
    const target = canvas;
    if (!target) return;
    let disposed = false;
    let made: Milkdrop | null = null;
    let frames = 0;

    const lost = (event: Event) => {
      event.preventDefault();
      visualizer.problem = 'lost';
    };
    target.addEventListener('webglcontextlost', lost);

    const onFrame = () => {
      frames += 1;
      if (frames === 1) drawn = true;
      if (frames === OPENING_FRAMES) opened = true;
    };

    Milkdrop.create(target, onFrame)
      .then((instance) => {
        if (disposed) instance.dispose();
        else milkdrop = made = instance;
      })
      .catch((e) => {
        if (disposed) return;
        console.error('the visualizer could not start', e);
        visualizer.problem = e instanceof WebGlUnavailableError ? 'unsupported' : 'failed';
      });

    return () => {
      disposed = true;
      // First, because putting it away loses the context on purpose.
      target.removeEventListener('webglcontextlost', lost);
      milkdrop = null;
      made?.dispose();
    };
  });

  // The cover underneath may go once this has faded in over it, not before.
  $effect(() => {
    if (!drawn || preview) return;
    const timer = setTimeout(() => (visualizer.settled = true), tokenMs('--t-slow', 380));
    return () => {
      clearTimeout(timer);
      visualizer.settled = false;
    };
  });

  $effect(() => {
    if (!milkdrop) return;
    milkdrop.sensitivity = settings.visualizer.sensitivity_pct / 100;
    milkdrop.fps = settings.visualizer.fps;
  });

  // Held back a moment: a window being dragged larger changes size on every
  // frame, and each change reallocates every texture. The canvas is stretched
  // to fit until then. The first size is not made to wait.
  let sized = false;
  $effect(() => {
    const instance = milkdrop;
    const { quality } = settings.visualizer;
    const [w, h] = [width, height];
    if (!instance || w === 0 || h === 0) return;
    const timer = setTimeout(() => instance.resize(w, h, quality), sized ? 150 : 0);
    sized = true;
    return () => clearTimeout(timer);
  });

  // Choosing a preset in Settings shows it, whatever the cycle had got to.
  $effect(() => {
    current = chosen;
  });

  let first = true;
  $effect(() => {
    const instance = milkdrop;
    const id = current;
    if (!instance) return;
    const blend = first ? 0 : untrack(() => settings.visualizer.blend_seconds);
    first = false;
    instance.show(id, blend).catch((e) => {
      console.error(`preset ${id} could not be shown`, e);
      // The one before it is still showing. With nothing before it, there is
      // nothing to show.
      if (!drawn) visualizer.problem = 'failed';
    });
  });

  $effect(() => {
    if (!milkdrop || !running) return;
    const instance = milkdrop;
    instance.start();
    return () => instance.stop();
  });

  function advance() {
    current = following(current, settings.visualizer.cycle);
  }

  // Restarted by every change of preset, so one that a new track brought in
  // gets its full time.
  $effect(() => {
    if (!cycling || !running) return;
    void current;
    const timer = setTimeout(advance, settings.visualizer.cycle_seconds * 1000);
    return () => clearTimeout(timer);
  });

  let lastPath: string | null = untrack(() => player.track?.path ?? null);
  const path = $derived(player.track?.path ?? null);
  $effect(() => {
    if (path === null || path === lastPath) return;
    const opening = lastPath === null;
    lastPath = path;
    untrack(() => {
      if (!opening && cycling && settings.visualizer.change_on_track) advance();
    });
  });

  $effect(() => {
    let disposed = false;
    const check = async () => {
      let unseen = document.visibilityState === 'hidden';
      if (inTauri && !unseen) {
        const { getCurrentWindow } = await import('@tauri-apps/api/window');
        const w = getCurrentWindow();
        const [visible, minimized] = await Promise.all([w.isVisible(), w.isMinimized()]);
        unseen = !visible || minimized;
      }
      if (!disposed) hidden = unseen;
    };
    // A question that fails leaves the answer as it was.
    const ask = () => void check().catch((e) => console.error('window visibility failed', e));
    ask();
    const timer = setInterval(ask, VISIBILITY_POLL_MS);
    document.addEventListener('visibilitychange', ask);
    return () => {
      disposed = true;
      clearInterval(timer);
      document.removeEventListener('visibilitychange', ask);
    };
  });
</script>

<div
  class="visualizer"
  class:shown={drawn && !closing}
  class:closing
  aria-hidden="true"
  bind:clientWidth={width}
  bind:clientHeight={height}
>
  <canvas bind:this={canvas}></canvas>
  <div class="dim" style:opacity={settings.visualizer.dim_pct / 100}></div>
</div>

<style>
  .visualizer {
    position: absolute;
    inset: 0;
    overflow: hidden;
    pointer-events: none;
    opacity: 0;
    transition: opacity var(--t-slow) var(--ease-out);
  }

  .visualizer.shown {
    opacity: 1;
  }

  /* Leaving goes at the player's pace: the shell unmounts both when that is
     done. */
  .visualizer.closing {
    transition-duration: var(--t-med);
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
  }

  /* The base colour rather than black, so in the light theme it is a wash and
     the dark text over it is the text that gains. */
  .dim {
    position: absolute;
    inset: 0;
    background: var(--bg-base);
  }
</style>
