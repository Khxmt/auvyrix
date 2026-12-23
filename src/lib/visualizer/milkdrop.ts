/** Butterchurn, held at arm's length.
 *
 *  Everything that touches the library or the canvas is here, and
 *  `Visualizer.svelte` decides when. The library and the presets are both
 *  imported on first use, so neither window pays for a visualiser that is
 *  switched off.
 *
 *  The sound comes from the engine as bytes — the waveform at the moment it is
 *  heard — and Butterchurn does its own analysis. No WebAudio: the webview has
 *  no audio to tap, since the engine plays it. */

import type { AudioBytes, Visualizer } from 'butterchurn';
import { ipc, IpcUnavailableError, type VisualizerQualityId } from '../ipc';

/** Samples per channel in a waveform; `audio/scope.rs` sends left then right. */
const SAMPLES = 1024;
const SILENCE = 128;

/** Most pixels along the longer edge. Past this a 4K window costs a laptop its
 *  battery for a picture that is soft by nature and sits behind the controls. */
const MAX_EDGE = 1920;

/** Share of the real pixels drawn, and the grid the warp is worked out on. */
const QUALITY: Record<VisualizerQualityId, { scale: number; mesh: [number, number] }> = {
  low: { scale: 0.5, mesh: [32, 24] },
  medium: { scale: 0.75, mesh: [48, 36] },
  high: { scale: 1, mesh: [64, 48] }
};

/** The context Butterchurn asks for. Asked for here first, because it does not
 *  check whether it got one, and a canvas only ever has one. */
const CONTEXT: WebGLContextAttributes = {
  alpha: false,
  antialias: false,
  depth: false,
  stencil: false,
  premultipliedAlpha: false
};

export class WebGlUnavailableError extends Error {}

export class Milkdrop {
  /** Response to the music, 1 being the preset's own. */
  sensitivity = 1;
  fps = 60;

  private frame = 0;
  private last = 0;
  private asking = false;
  private disposed = false;
  /** A preset is loaded. Before that Butterchurn draws a black frame. */
  private ready = false;
  /** The preset most recently asked for, so a slow load cannot land late. */
  private wanted = '';
  private readonly bytes: AudioBytes = {
    timeByteArray: new Uint8Array(SAMPLES).fill(SILENCE),
    timeByteArrayL: new Uint8Array(SAMPLES).fill(SILENCE),
    timeByteArrayR: new Uint8Array(SAMPLES).fill(SILENCE)
  };

  private constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly gl: WebGL2RenderingContext,
    private readonly visualizer: Visualizer,
    private readonly onFrame: () => void
  ) {
    // The levels a preset reads are relative to the track's own average, so
    // louder samples alone would leave them where they were. What sensitivity
    // stretches is how far they stray from ordinary.
    const levels = visualizer.renderer.audioLevels;
    const update = levels.updateAudioLevels.bind(levels);
    levels.updateAudioLevels = (fps, frame) => {
      update(fps, frame);
      if (this.sensitivity === 1) return;
      for (const band of [levels.val, levels.att]) {
        band.forEach((v, i) => (band[i] = Math.max(0, 1 + (v - 1) * this.sensitivity)));
      }
    };
  }

  /** `onFrame` is called after every frame drawn. */
  static async create(canvas: HTMLCanvasElement, onFrame: () => void): Promise<Milkdrop> {
    const gl = canvas.getContext('webgl2', CONTEXT);
    if (!gl) throw new WebGlUnavailableError('no WebGL 2 context');
    // A UMD bundle inside a CommonJS one: how deep the library sits depends on
    // whether Vite's dev server or its build did the unwrapping.
    const { default: module } = await import('butterchurn');
    const butterchurn = 'default' in module ? module.default : module;
    const visualizer = butterchurn.createVisualizer(null, canvas, {
      width: canvas.width,
      height: canvas.height,
      pixelRatio: 1
    });
    return new Milkdrop(canvas, gl, visualizer, onFrame);
  }

  /** Change to a preset, turning into it over `blendSeconds`. */
  async show(id: string, blendSeconds: number): Promise<void> {
    this.wanted = id;
    const { loaders } = await import('virtual:milkdrop-presets');
    const preset = await loaders[id]?.();
    if (!preset || this.disposed || this.wanted !== id) return;
    this.visualizer.loadPreset(preset.default, blendSeconds);
    this.ready = true;
  }

  /** Fit the drawing to a box in CSS pixels. */
  resize(width: number, height: number, quality: VisualizerQualityId) {
    const { scale, mesh } = QUALITY[quality];
    const [w, h] = [width, height].map((edge) => edge * window.devicePixelRatio * scale) as [
      number,
      number
    ];
    const fit = Math.min(1, MAX_EDGE / Math.max(w, h));
    this.canvas.width = Math.max(1, Math.round(w * fit));
    this.canvas.height = Math.max(1, Math.round(h * fit));
    this.visualizer.setRendererSize(this.canvas.width, this.canvas.height, {
      pixelRatio: 1,
      meshWidth: mesh[0],
      meshHeight: mesh[1]
    });
  }

  start() {
    if (this.frame !== 0 || this.disposed) return;
    this.last = performance.now();
    this.frame = requestAnimationFrame(this.tick);
  }

  /** Leave the last frame standing. */
  stop() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
  }

  dispose() {
    this.stop();
    this.disposed = true;
    // Butterchurn has no way to be put away, and a browser allows only so many
    // contexts at once before it starts taking them from whoever is oldest.
    this.gl.getExtension('WEBGL_lose_context')?.loseContext();
  }

  private readonly tick = (now: number) => {
    this.frame = requestAnimationFrame(this.tick);
    const elapsed = now - this.last;
    // A little early counts as due: at 60 fps on a 60 Hz screen the two run at
    // the same rate, and being strict would drop every other frame to jitter.
    if (!this.ready || elapsed < 1000 / this.fps - 3) return;
    this.last = now;
    this.listen();
    this.visualizer.render({
      audioLevels: this.bytes,
      elapsedTime: Math.min(0.1, elapsed / 1000)
    });
    this.onFrame();
  };

  /** Ask for the waveform being heard. One request at a time: if the bridge is
   *  slow the picture reuses what it has rather than queueing up behind it. */
  private listen() {
    if (this.asking) return;
    this.asking = true;
    ipc
      .visualizerWaveform()
      .then((buffer) => this.hear(new Uint8Array(buffer)))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('visualizer_waveform failed', e);
      })
      .finally(() => (this.asking = false));
  }

  /** Empty while nothing is playing, which is drawn as silence. */
  private hear(waveform: Uint8Array) {
    const { timeByteArray: mono, timeByteArrayL: left, timeByteArrayR: right } = this.bytes;
    for (let i = 0; i < SAMPLES; i += 1) {
      const l = this.scaled(waveform[i]);
      const r = this.scaled(waveform[SAMPLES + i]);
      left[i] = l;
      right[i] = r;
      mono[i] = (l + r) >> 1;
    }
  }

  private scaled(sample = SILENCE): number {
    const swing = (sample - SILENCE) * this.sensitivity;
    return SILENCE + Math.max(-127, Math.min(127, Math.round(swing)));
  }
}
