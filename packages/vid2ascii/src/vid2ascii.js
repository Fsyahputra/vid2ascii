/**
 * Public entry of `@fsyahputra/vid2ascii`.
 *
 * Thin facade over the generated wasm glue and the frame pipeline. The wasm
 * binary lives next to this file and is resolved through `import.meta.url`, so
 * the package works both behind a bundler and on a plain static host.
 */

export { default as initWasm, default as init } from "./vid2ascii_wasm.js";
export { Engine, RenderMode, ConfigView } from "./vid2ascii_wasm.js";
export {
  createFramePipe,
  createVideoPipe,
  createRenderer,
  createFallbackRenderer,
  resolveMode,
  gridSize,
} from "./index.js";

/** URL of the wasm binary shipped with this package. */
export const wasmUrl = new URL("./vid2ascii_wasm_bg.wasm", import.meta.url);
