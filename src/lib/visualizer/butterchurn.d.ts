/** The parts of Butterchurn 2.6.7 that are used here. It ships no types. */
declare module 'butterchurn' {
  /** A compiled preset. Opaque to us: built by `tools/milkdrop-presets.mjs`. */
  export type Preset = object;

  export interface AudioBytes {
    timeByteArray: Uint8Array;
    timeByteArrayL: Uint8Array;
    timeByteArrayR: Uint8Array;
  }

  export interface RendererSize {
    pixelRatio?: number;
    meshWidth?: number;
    meshHeight?: number;
  }

  export interface Visualizer {
    loadPreset(preset: Preset, blendSeconds?: number): void;
    setRendererSize(width: number, height: number, options?: RendererSize): void;
    render(options: { audioLevels: AudioBytes; elapsedTime?: number }): void;
    /** Not public. Read by `milkdrop.ts` to apply the sensitivity setting,
     *  which is one reason the version is pinned exactly. */
    renderer: {
      audioLevels: {
        /** Bass, middle and treble against their own running average; 1 is
         *  ordinary. Worked out afresh on every frame. */
        val: Float32Array;
        att: Float32Array;
        updateAudioLevels(fps: number, frame: number): void;
      };
    };
  }

  interface Butterchurn {
    createVisualizer(
      context: null,
      canvas: HTMLCanvasElement,
      options: RendererSize & { width: number; height: number }
    ): Visualizer;
  }
  const butterchurn: Butterchurn | { default: Butterchurn };
  export default butterchurn;
}

declare module 'virtual:milkdrop-presets' {
  import type { Preset } from 'butterchurn';
  /** One lazy import per preset in `presets.json`, by id. */
  export const loaders: Record<string, () => Promise<{ default: Preset }>>;
}
