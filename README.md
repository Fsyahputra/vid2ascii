# vid2ascii

Realtime video → ASCII, with one Rust core and three thin layers on top of it:
**Web (WebAssembly + WebGL2)**, **Python**, and a **terminal CLI**.

The core knows nothing about `<video>`, Python or ffmpeg. It takes raw bytes and
gives back glyph ids, so the same code drives a 4K canvas, a NumPy frame and a
pipe from `ffmpeg`.

```
crates/core    pure Rust, no bindings        ~1.2 ms per 720p frame
crates/wasm    wasm-bindgen          → web
crates/python  PyO3 (abi3-py311)     → Python
crates/cli     image / pipe / demo   → terminal
js/            WebGL2 glyph renderer + frame pipeline
examples/web/  interactive demo (webcam, video file, synthetic)
```

## Three rendering modes

| mode | output | use |
| --- | --- | --- |
| `structural` (default) | subcell bitmaps matched against an 8×8 glyph table (`▀▄█▌▐░▒▓─│╱╲` + ramp) | the crisp, high-detail look |
| `halfblock` | `▀▄█` per cell | smoothest tone for a given cell count |
| `ramp` | one character from a luminance ramp | classic ASCII art, copy-pasteable text |

`structural` quantises each subcell to 4 levels (sub ≤ 2) or 2 levels (sub > 2)
and looks the resulting pattern up in a precomputed table, so glyph *shape* and
tonal accuracy are both preserved. The tables are generated once by
`cargo run -p vid2ascii-core --bin gen-luts` and embedded (`crates/core/luts/`),
which keeps engine startup in microseconds instead of ~200 ms.

## Output is glyph ids, not pixels

The core emits **one byte per cell** (a glyph id) plus a static 256-tile atlas.
The browser uploads that tiny grid as an `R8` texture and draws the whole frame
with one WebGL2 draw call. A 1760×496 canvas costs the same as a 440×124 one,
and a 220×62 frame crosses the JS/WASM boundary as 13 KB — not 3 MB.

## The browser frame pipeline matters more than the converter

The naive path is the slow one:

```
video --drawImage(scaled)--> canvas --getImageData--> JS luma loop--> WASM
```

Measured in headless Chromium at 720p, that path spends **~70 ms** in
`drawImage` alone, because scaling a hardware-decoded video forces a GPU
readback. The converter is only ~2 ms of it.

So `js/index.js` asks the decoder for the frame's own planes instead:

```
video --VideoFrame.copyTo--> NV12 Y plane (already luminance!) --> WASM
```

The **Y plane is the grayscale image**, so nothing converts colour, nothing
touches a canvas and nothing calls `getImageData`. `copyTo` also writes straight
into WASM memory (`Engine.frameBuffer()` + `Engine.frameFromBuffer()`), so the
frame never crosses the boundary at all.

Sources with no decoder (a `<canvas>`, ImageBitmap) use the canvas path, which
is cheap for them because they already live in CPU-visible memory.

If the decoder path is unavailable the pipe falls back automatically and reports
why (`pipe.fastPathError`). A transient `InvalidStateError` (no frame decoded
yet) does not disable it; only an unsupported format does.

## Performance

Measured on this machine (AMD Ryzen, release builds unless stated):

| layer | workload | time |
| --- | --- | --- |
| core (native) | 720p → 440×124 structural | **1.2 ms** |
| core (native) | 720p → 440×124 ramp | 0.09 ms |
| core (WASM, SIMD128) | 720p → 440×124 structural | 2.3 ms |
| core (WASM, SIMD128) | 440×124 → 440×124 structural | 0.9 ms |
| Python (PyO3) | 720p → 220×62 structural | 1.18 ms (848 fps) |
| browser, decoder path | 720p → 220×62 (Iris Xe) | **8.4 ms** |
| browser, decoder path | 720p → 400×113 (Iris Xe) | 11.0 ms |
| browser, canvas path | 960×540 → 440×124 | ~3.9 ms |

The WASM build enables `simd128` (`.cargo/config.toml`) and `opt-level = 3`;
`opt-level = "s"` silently disables the vectorised box filter and roughly
doubles conversion time. `wasm-opt` is told about the feature flags in
`crates/wasm/Cargo.toml`, otherwise it rejects the module.

### About browser fps measurements

On a real GPU (Intel Iris Xe, `--use-angle=gl`) the demo holds a vsync-locked
**60 fps** with `draw` at 0.05 ms — the WebGL pass is free, and the bottleneck
is `VideoFrame.copyTo`, i.e. getting the decoded frame out of the decoder.
Conversion headroom is large: 220 columns costs 8.4 ms/frame, 400 columns
11 ms/frame, so 60 fps is comfortable even at 400 columns.

In headless Chromium with SwiftShader (software rasterisation) *canvas
presentation* dominates instead: a 1760×496 WebGL surface costs ~44 ms/frame to
composite and even 440×124 costs ~23 ms. Those numbers say nothing about real
hardware, which is why the table above uses the GPU backend.

## Web

```js
import init, { Engine, RenderMode } from './crates/wasm/pkg/vid2ascii_wasm.js';
import { createRenderer, createFramePipe } from './js/index.js';

await init();
const engine = new Engine(220, RenderMode.Structural, 2, 0.5, null);
const renderer = createRenderer(canvas, engine);
const pipe = createFramePipe(engine);
pipe.declare(video.videoWidth, video.videoHeight);

// In your rAF loop — `convert` is async because the decoder path is:
const cells = await pipe.convert(video);
renderer.draw(cells);
```

Build the bindings:

```sh
cd crates/wasm && wasm-pack build --target web --release --out-dir pkg
```

Then serve the repository root (the demo imports from `crates/wasm/pkg` and
`js/`) and open `examples/web/index.html`:

```sh
python3 -m http.server 8901
```

The demo has a synthetic animated source (no permissions needed), webcam, and
video-file input, plus live controls for mode, columns, subcells, dither and
gamma, with a HUD showing fps and per-stage timings.

### Dithering

Ordered (Bayer 4×4) dithering is **off by default**. It removes banding in
smooth gradients by shifting each cell's quantisation threshold by at most one
step, but adds visible texture to flat areas. Turn it on with
`engine.setDither(0.5)` when you have gradients and no flat walls.

## Python

```sh
uv venv && source .venv/bin/activate
maturin develop --release
```

```python
import vid2ascii

conv = vid2ascii.Converter(cols=120, mode="structural", sub=2)
conv.set_source(1280, 720)

# bytes / bytearray / memoryview / array.array / NumPy / list of rows
text = conv.convert(frame_bytes, width=1280, height=720)
print(text)

# colour in, ASCII out (conversion happens in Rust)
text = conv.convert_rgb(rgba_bytes, channels=4, width=1280, height=720)
```

`mode` accepts a name, an int or `RenderMode`. The GIL is released for the whole
conversion, so worker threads keep running (measured: ~2.5M loop iterations in
another thread during 108 ms of conversion).

## CLI

```sh
# one frame
vid2ascii image frame.png --cols 160 --sub 2

# a video, redrawn in place
ffmpeg -i in.mp4 -vf fps=30,scale=480:-1 -f rawvideo -pix_fmt gray - \
  | vid2ascii pipe --width 480 --height 270 --cols 120 --clear

# built-in animation
vid2ascii demo --cols 100
```

Animated output redraws in place when stdout is a terminal, and prints every
frame when piped. `--append` / `--clear` override that.

## Configuration

| field | default | meaning |
| --- | --- | --- |
| `cols` | `120` | output width; `0` = one column per source pixel |
| `mode` | `structural` | see above |
| `sub` | `2` | subcells per cell edge (1–4) for structural |
| `aspect` | `0.5` | cell height/width; `0.5` for terminal cells |
| `dither` | `0.0` | ordered dither strength (0–1) |
| `gamma` | `1.0` | luminance gamma, `> 1` brightens midtones |
| `invert` | `false` | invert luminance |
| `ramp` | auto | custom ramp for `ramp` mode, dark to light |

`Engine::set_source(w, h)` must be called once with the *original* frame size
before the first frame. Rows are derived from it, so feeding an already
downscaled frame afterwards does not apply the aspect correction twice.

## Layout

```
crates/core/src/lib.rs      Engine, Config, Mode, Frame, all render modes
crates/core/src/glyph.rs    256-glyph table, atlas, lookup-table builder
crates/core/src/dither.rs   Bayer 4×4
crates/core/src/gray.rs     BT.601 luma (8.8 fixed point)
crates/core/src/bin/        gen-luts (regenerates the embedded tables)
crates/core/tests/          behaviour tests
crates/wasm/src/lib.rs      Engine class, glyph ids, staging buffer
crates/python/src/lib.rs    Converter, RenderMode, to_ascii
crates/cli/src/main.rs      image / pipe / demo
js/index.js                 frame pipeline (decoder + canvas paths)
js/renderer.js              WebGL2 glyph atlas renderer (+ 2D fallback)
examples/web/index.html     interactive demo
examples/web/wrapper-test.html  first-paint harness for the MediaFrame wrapper
```

## Package

`packages/vid2ascii` is the publishable `@fsyahputra/vid2ascii`:
`engine/` (wasm glue + pipeline + renderer) and `media-frame/` (the
`MediaFrame` content factory). Sources of truth stay in `crates/wasm/pkg`,
`js/` and `packages/vid2ascii/src`, so edit those and rebuild:

```sh
node scripts/build-package.mjs        # wasm-pack + assemble
node --test packages/vid2ascii/test/*.test.mjs   # host-theme mapping
npm pack ./packages/vid2ascii
```

`packages/vid2ascii/src/theme.js` maps the host's `{ ink, bg }` onto the
renderer's `{ foreground, background }`. The renderer reads only the latter, so
this mapping is what gives the very first frame the host palette instead of the
dark defaults.

## Tests

```sh
cargo test -p vid2ascii-core          # 27 tests (debug)
cargo test --release -p vid2ascii-core
node --test packages/vid2ascii/test/*.test.mjs   # host-theme mapping
node scripts/smoke.mjs                           # browser + wrapper first paint
```

The core suite includes a drift test asserting the embedded lookup tables match
what the matcher would generate — if you change glyph candidates, run `gen-luts`
or that test fails with the exact command to fix it. `scripts/smoke.mjs` also
mounts the real `MediaFrame` wrapper in a loud palette and fails if the first
frame uses the renderer's dark defaults.

## License

MIT

## Reproducing the numbers

```sh
cargo test --release -p vid2ascii-core     # 27 tests
cd crates/wasm && wasm-pack build --target web --release --out-dir pkg
node scripts/smoke.mjs                     # 26 browser assertions
node scripts/bench.mjs                     # per-column-count timing
```

`scripts/smoke.mjs` starts its own static server and headless Chromium, checks
the glyph ids are plausible, exercises every control, and asserts the glyph
shader actually lit pixels. `scripts/bench.mjs` measures on whatever GPU
Chromium picks; pass `--use-angle=swiftshader` in the flags to compare against
the software rasteriser.
