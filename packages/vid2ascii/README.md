# @fsyahputra/vid2ascii

Realtime video → ASCII in the browser. One Rust/WASM core emits a glyph id per
cell; a WebGL2 renderer uploads that tiny grid as an `R8` texture and draws the
whole frame in one call. A second entry point mounts the whole thing inside a
UI-only `MediaFrame` plate.

```
video ──VideoFrame.copyTo──► NV12 Y plane (already luminance) ──► WASM
      ──► glyph ids ──► one WebGL2 draw call
```

## Install

GitHub Packages, scoped to `@fsyahputra` (private by default):

```sh
# ~/.npmrc:  //npm.pkg.github.com/:_authToken=<classic token with read:packages>
# project:   @fsyahputra:registry=https://npm.pkg.github.com
npm install @fsyahputra/vid2ascii
```

Or pin an exact tarball straight from the registry:

```sh
npm install https://npm.pkg.github.com/download/@fsyahputra/vid2ascii/0.1.0/<shasum>
```

See `PUBLISHING.md` for the publish flow.

## Engine

```js
import init, { Engine, RenderMode, createRenderer, createFramePipe }
  from "@fsyahputra/vid2ascii/engine";

await init(); // or init({ module_or_path: wasmUrl }) to control the fetch
const engine = new Engine(220, RenderMode.Structural, 2, 0.5, null);
const renderer = createRenderer(canvas, engine);
const pipe = createFramePipe(engine);
pipe.declare(video.videoWidth, video.videoHeight);

// inside rAF
const cells = await pipe.convert(video);
renderer.draw(cells);
```

`wasmUrl` is exported if a bundler refuses to emit the sibling `.wasm`; pass it
to `init` and serve the file from anywhere. `renderer.setColors({ foreground,
background })` re-tints without rebuilding the atlas, and `renderer.dispose()`
releases every GL object.

## MediaFrame

```js
import { createVid2AsciiContent } from "@fsyahputra/vid2ascii/media-frame";

const factory = createVid2AsciiContent({
  getColors: () => ({ ink, bg }),
  subscribeTheme: (fn) => /* returns unsubscribe */,
});
```

`getColors` returns the host's own vocabulary — `ink` for glyphs, `bg` for the
paper behind them — and the wrapper maps it to the renderer's `foreground` /
`background` before the renderer is built. That mapping is what makes the very
first frame use the host palette instead of the built-in dark defaults; a
regression test in the source repo pins it.

The factory:

- fills `ctx.viewport` with a canvas and publishes `ctx.controls`
  (`SOURCE`, `MODE`, `COLS`, `SUB`, `DITHER`, `GAMMA`, `INVERT`);
- calls `ctx.setReady()` only after a frame is on screen;
- draws exactly one static frame when `reducedMotion` is true — no loop;
- pauses on `setActive(false)` and on `dispose()`;
- requests the camera **only** when the reader picks `camera`; a refusal falls
  back to the synthetic source, reverts the control and keeps the plate alive;
- disposes everything: rAF, camera tracks, WASM memory, GL objects, the resize
  observer and both nodes. Idempotent, so remounting works.

The module imports nothing from the host. The `MountContext` / `ContentHandle`
types it declares are structural mirrors of the contract, so the factory can be
registered as any other content type.

## License

MIT
