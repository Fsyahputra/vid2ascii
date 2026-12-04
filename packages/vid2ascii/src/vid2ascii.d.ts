/**
 * Types for `@fsyahputra/vid2ascii`.
 *
 * The wasm classes are re-exported from the generated declarations; the rest is
 * the shape of the JS pipeline (`js/index.js`, `js/renderer.js`).
 */

export { Engine, RenderMode, ConfigView } from "./vid2ascii_wasm.js";
export { default as initWasm, default as init } from "./vid2ascii_wasm.js";
export type { InitInput } from "./vid2ascii_wasm.js";

import type { Engine, RenderMode } from "./vid2ascii_wasm.js";

/** URL of the wasm binary shipped with this package. */
export const wasmUrl: URL;

export type ModeName = "ramp" | "halfblock" | "structural";

/** Resolve a mode name (or pass a numeric `RenderMode`) to its enum value. */
export function resolveMode(mode: ModeName | number): RenderMode;

/** Cell grid the engine will produce for a source size. */
export function gridSize(
  cols: number,
  srcWidth: number,
  srcHeight: number,
  aspect?: number,
): { cols: number; rows: number };

export interface FramePipeOptions {
  smoothing?: "low" | "medium" | "high";
  preferVideoFrame?: boolean;
  onFastPathError?: (error: unknown, source: unknown) => void;
}

/** Everything that can be handed to `convert`: a video, canvas, bitmap… */
export type FrameSource = CanvasImageSource & { videoWidth?: number; width?: number };

export interface FramePipe {
  /** Per-stage timings (exponential moving average, ms). Off until set. */
  timing: Record<string, number> | null;
  readonly cols: number;
  readonly rows: number;
  readonly targetWidth: number;
  readonly targetHeight: number;
  readonly canvas: OffscreenCanvas | HTMLCanvasElement | null;
  /** The last decoder-path error, or null. */
  fastPathError: unknown;
  canUseFastPath(source: FrameSource | null): boolean;
  /** Prime the grid from the original source size. */
  declare(width: number, height: number): void;
  /** Canvas-only path, for a strict synchronous loop. */
  convertSync(source: FrameSource): Uint8Array;
  /** Convert one frame; uses the decoder fast path when available. */
  convert(source: FrameSource): Promise<Uint8Array>;
}

export function createFramePipe(engine: Engine, options?: FramePipeOptions): FramePipe;

export interface RendererColors {
  foreground?: string | number[] | null;
  background?: string | number[] | null;
}

export interface GlyphRenderer {
  gl?: WebGL2RenderingContext;
  canvas: HTMLCanvasElement;
  draw(cells: Uint8Array, cols?: number, rows?: number): void;
  resize(cols: number, rows: number): void;
  setEngine(engine: Engine): void;
  /** Re-tint without rebuilding the atlas. */
  setColors(colors: RendererColors): void;
  /** Release GL/canvas resources. Idempotent; `draw()` becomes a no-op. */
  dispose(): void;
  readonly engine: Engine;
  readonly grid?: { cols: number; rows: number };
}

export function createRenderer(
  canvas: HTMLCanvasElement,
  engine: Engine,
  options?: RendererColors,
): GlyphRenderer;

export function createFallbackRenderer(
  canvas: HTMLCanvasElement,
  engine: Engine,
  options?: RendererColors,
): GlyphRenderer;

export interface VideoPipeStats {
  fps: number;
  convertMs: number;
  drawMs: number;
  cells: number;
  dropped: number;
}

export interface VideoPipeOptions extends FramePipeOptions, RendererColors {
  webgl?: boolean;
  srcWidth?: number;
  srcHeight?: number;
  onStats?: (stats: VideoPipeStats) => void;
}

export function createVideoPipe(
  canvas: HTMLCanvasElement,
  engine: Engine,
  video: HTMLVideoElement,
  options?: VideoPipeOptions,
): {
  renderer: GlyphRenderer;
  pipe: FramePipe;
  stats: VideoPipeStats;
  start(): void;
  stop(): void;
  once(): Promise<void>;
};
