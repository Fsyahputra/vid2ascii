/**
 * High-level helpers for vid2ascii in the browser.
 *
 * The frame pipeline decides whether this runs at 15 fps or 120 fps, and the
 * naive version is the slow one:
 *
 *   video --drawImage(scaled)--> canvas --getImageData--> JS luma loop--> WASM
 *
 * `drawImage` with a scale factor over a hardware-decoded video forces a GPU
 * readback and costs ~70 ms at 720p, while the WASM conversion itself is ~2 ms.
 * The fast path asks the decoder for the frame's own planes instead:
 *
 *   video --VideoFrame.copyTo--> NV12 Y plane (already luminance!) --WASM-->
 *     glyph ids --texSubImage2D--> WebGL glyph atlas (one draw call)
 *
 * The Y plane *is* the grayscale image, so nothing converts colour, nothing
 * touches a canvas and nothing calls `getImageData`. Sources with no decoder
 * (a `<canvas>`, synthetic animation) use the canvas path, which is cheap for
 * them because they already live in CPU-visible memory.
 */

export { createRenderer, createFallbackRenderer } from './renderer.js';

/** Default options shared by the helpers. */
const DEFAULTS = {
  cols: 200,
  aspect: 0.5,
};

const MODES = { ramp: 0, halfblock: 1, structural: 2 };

/** Resolve a mode name to the numeric id used by the WASM `RenderMode`. */
export function resolveMode(mode) {
  if (typeof mode === 'number') return mode;
  const id = MODES[String(mode).toLowerCase()];
  if (id === undefined) {
    throw new Error(`vid2ascii: unknown mode ${mode} (use ramp, halfblock or structural)`);
  }
  return id;
}

/**
 * Convert a source size to the cell grid the engine will produce.
 * Useful for sizing buffers before the first frame.
 */
export function gridSize(cols, srcWidth, srcHeight, aspect = DEFAULTS.aspect) {
  const rows = Math.max(1, Math.round(((cols * srcHeight) / srcWidth) * aspect));
  return { cols, rows };
}

/** YUV formats whose first plane is a full-resolution luma plane. */
function isYuvLuma(format) {
  return (
    format === 'I420' ||
    format === 'I420A' ||
    format === 'I422' ||
    format === 'I444' ||
    format === 'NV12' ||
    format === 'NV21'
  );
}

const hasVideoFrame = () => typeof globalThis.VideoFrame === 'function';

/**
 * Create the frame converter for one engine configuration.
 *
 * The object is reusable across frames and re-declares itself when the source
 * size changes.
 *
 * - `convert(src)` is async and uses the decoder fast path when it can.
 * - `convertSync(src)` is the canvas-only path, for callers inside a strict
 *   synchronous loop.
 *
 * @param {import('../crates/wasm/pkg/vid2ascii_wasm.js').Engine} engine
 * @param {{ smoothing?: 'low'|'medium'|'high', preferVideoFrame?: boolean }} [options]
 */
export function createFramePipe(engine, options = {}) {
  const sub = Math.max(1, Math.min(4, engine.sub ? engine.sub() : 2));
  const preferVideoFrame = options.preferVideoFrame !== false && hasVideoFrame();

  let cols = 0;
  let rows = 0;
  let targetW = 0;
  let targetH = 0;
  let srcW = 0;
  let srcH = 0;

  // Canvas path state.
  let small = null;
  let smallCtx = null;
  let frame = null;

  /** Sources whose decoder path is permanently unusable. */
  const noFastPath = new WeakSet();
  /** Consecutive transient failures per source, to stop retrying a broken one. */
  const strikes = new WeakMap();

  /**
   * Decide whether a decoder-path failure is permanent.
   *
   * `InvalidStateError` means the element had no decodable frame *yet* (out of
   * data, seek in progress, detached frame); it is transient and must not
   * disable the fast path for the rest of the session. A format we cannot read
   * is permanent.
   */
  const isPermanent = (err) =>
    err?.name === 'NotSupportedError' ||
    err?.name === 'NotReadableError' ||
    err?.name === 'TypeError';

  function ensureTargets() {
    if (!small || small.width !== targetW || small.height !== targetH) {
      small =
        typeof OffscreenCanvas === 'function'
          ? new OffscreenCanvas(targetW, targetH)
          : Object.assign(document.createElement('canvas'), {
              width: targetW,
              height: targetH,
            });
      smallCtx = small.getContext('2d', { willReadFrequently: true, alpha: false });
      smallCtx.imageSmoothingEnabled = true;
      smallCtx.imageSmoothingQuality = options.smoothing ?? 'high';
    }
    if (!frame || frame.length !== targetW * targetH) {
      frame = new Uint8Array(targetW * targetH);
    }
  }

  /**
   * Prime the grid from the *original* source size.
   *
   * `engine.setSource` keeps rows derived from the video dimensions, so it has
   * to run before the first (already downscaled) frame arrives.
   */
  function declare(width, height) {
    srcW = Math.max(1, Math.round(width));
    srcH = Math.max(1, Math.round(height));
    engine.setSource(srcW, srcH);
    cols = engine.cols() || 1;
    rows = engine.rows() || 1;
    targetW = cols * sub;
    targetH = rows * sub;
    ensureTargets();
  }

  /** Pick up grid changes made through `setCols` / `setAspect`. */
  function refreshGrid() {
    const c = engine.cols() || 1;
    const r = engine.rows() || 1;
    if (c === cols && r === rows) return;
    cols = c;
    rows = r;
    targetW = cols * sub;
    targetH = rows * sub;
    ensureTargets();
  }

  function syncFor(src) {
    const width = src.videoWidth || src.width || srcW;
    const height = src.videoHeight || src.height || srcH;
    if (width !== srcW || height !== srcH || cols === 0) {
      declare(width, height);
    } else if (engine.cols() !== cols) {
      refreshGrid();
    }
    return { width, height };
  }

  /** Canvas path: one scaled `drawImage` plus a tiny readback. */
  function convertSync(src) {
    syncFor(src);
    const tm = self.timing;
    const t0 = tm ? performance.now() : 0;
    const ctx = smallCtx;
    // `drawImage` with both source and destination rectangles lets the browser
    // do the filtering in one pass; the destination is only `targetW x targetH`.
    ctx.drawImage(src, 0, 0, srcW, srcH, 0, 0, targetW, targetH);
    const t1 = tm ? performance.now() : 0;
    const data = ctx.getImageData(0, 0, targetW, targetH).data;
    const t2 = tm ? performance.now() : 0;
    const f = frame;
    for (let i = 0, j = 0; i < data.length; i += 4, j++) {
      // BT.601 luma in 8.8 fixed point, matching the Rust core.
      f[j] = (data[i] * 77 + data[i + 1] * 150 + data[i + 2] * 29) >> 8;
    }
    engine.frameGray(f, targetW, targetH, targetW);
    const out = engine.cells();
    if (tm) {
      const t3 = performance.now();
      tm.drawImage = (tm.drawImage ?? 0) * 0.9 + (t1 - t0) * 0.1;
      tm.readback = (tm.readback ?? 0) * 0.9 + (t2 - t1) * 0.1;
      tm.packAndCore = (tm.packAndCore ?? 0) * 0.9 + (t3 - t2) * 0.1;
    }
    return out;
  }

  /** Decoder path: hand the luma plane straight to WASM. */
  async function convertVideoFrame(src) {
    const vf = new VideoFrame(src);
    try {
      const format = vf.format;
      const width = vf.codedWidth;
      const height = vf.codedHeight;
      if (!isYuvLuma(format) && format !== 'RGBA' && format !== 'RGBX') return null;

      const tA = this.timing ? performance.now() : 0;
      const need = vf.allocationSize();
      // Reserve *before* taking the view: growing WASM memory invalidates it.
      // This is the whole point of the staging buffer: `copyTo` writes the
      // decoder's luma plane directly into WASM memory, with no intermediate
      // ArrayBuffer and no cross-boundary frame copy.
      engine.frameReserve(need);
      let dst = engine.frameBuffer();
      if (dst.byteLength < need) {
        return null; // pathological format; fall back to the canvas path
      }
      const layout = await vf.copyTo(dst);
      const tB = this.timing ? performance.now() : 0;

      if (isYuvLuma(format)) {
        const y = layout[0];
        const stride = y.stride || width;
        if (y.offset !== 0 || stride !== width) {
          // Padded rows: repack tightly, still inside WASM memory.
          engine.frameReserve(width * height);
          dst = engine.frameBuffer();
          for (let row = 0; row < height; row++) {
            dst.set(
              dst.subarray(y.offset + row * stride, y.offset + row * stride + width),
              row * width,
            );
          }
        }
        engine.frameFromBuffer(width, height, width);
        const out = engine.cells();
        if (this.timing) {
          const tC = performance.now();
          const tm = this.timing;
          tm.copy = (tm.copy ?? 0) * 0.9 + (tB - tA) * 0.1;
          tm.core = (tm.core ?? 0) * 0.9 + (tC - tB) * 0.1;
        }
        return out;
      }

      // RGBA/BGRX fallback: hand the pixels to core's colour path.
      const plane = layout[0];
      const stride = plane.stride || width * 4;
      const src8 = dst.subarray(plane.offset, plane.offset + stride * height);
      engine.frameRgba(src8, width, height);
      return engine.cells();
    } finally {
      vf.close();
    }
  }

  const self = {
    /** Optional per-stage timings (exponential moving average, in ms). */
    timing: null,
    get cols() {
      return cols;
    },
    get rows() {
      return rows;
    },
    get targetWidth() {
      return targetW;
    },
    get targetHeight() {
      return targetH;
    },
    get canvas() {
      return small;
    },
    /** The last decoder-path error, or null. */
    fastPathError: null,
    /** True when this pipe can use the decoder fast path for `src`. */
    canUseFastPath(src) {
      if (!src) return false;
      return (
        preferVideoFrame &&
        typeof src.videoWidth === 'number' &&
        src.videoWidth > 0 &&
        !noFastPath.has(src)
      );
    },
    declare,
    convertSync,
    /**
     * Convert one frame. Await it inside an animation frame; the decoder path
     * resolves in ~6 ms at 720p and the canvas path is synchronous anyway.
     */
    async convert(src) {
      if (this.canUseFastPath(src)) {
        try {
          const out = await convertVideoFrame.call(this, src);
          if (out) return out;
        } catch (err) {
          const count = (strikes.get(src) ?? 0) + 1;
          strikes.set(src, count);
          // A single transient miss is normal; a long run of them means this
          // source will not cooperate and the canvas path should take over.
          if (isPermanent(err) || count >= 30) {
            noFastPath.add(src);
            self.fastPathError = err;
            options.onFastPathError?.(err, src);
          }
        }
      }
      return convertSync(src);
    },
  };
  return self;
}

/**
 * All-in-one video driver.
 *
 * ```js
 * const pipe = createVideoPipe(canvas, engine, video);
 * pipe.start();   // renders every animation frame, dropping frames if busy
 * pipe.stop();
 * ```
 */
export function createVideoPipe(canvas, engine, video, options = {}) {
  const srcWidth = options.srcWidth ?? video.videoWidth ?? DEFAULTS.cols * 16;
  const srcHeight = options.srcHeight ?? video.videoHeight ?? DEFAULTS.cols * 9;
  engine.setSource(srcWidth, srcHeight);

  const renderer =
    options.webgl === false
      ? createFallbackRenderer(canvas, engine)
      : createRenderer(canvas, engine, options);
  const pipe = createFramePipe(engine, { smoothing: options.smoothing });
  pipe.declare(srcWidth, srcHeight);

  let running = false;
  let busy = false;
  let frames = 0;
  let since = 0;
  const stats = { fps: 0, convertMs: 0, drawMs: 0, cells: 0, dropped: 0 };

  async function renderOnce() {
    const t0 = performance.now();
    const cells = await pipe.convert(video);
    const t1 = performance.now();
    renderer.draw(cells);
    const t2 = performance.now();
    stats.convertMs = stats.convertMs * 0.9 + (t1 - t0) * 0.1;
    stats.drawMs = stats.drawMs * 0.9 + (t2 - t1) * 0.1;
    stats.cells = cells.length;
  }

  async function tick(now) {
    if (!running) return;
    requestAnimationFrame(tick);
    if (busy) {
      stats.dropped++;
      return;
    }
    if (video.readyState < 2) return;
    busy = true;
    try {
      await renderOnce();
    } finally {
      busy = false;
    }
    frames++;
    if (now - since > 1000) {
      stats.fps = (frames * 1000) / (now - since);
      frames = 0;
      since = now;
      stats.dropped = 0;
      options.onStats?.(stats);
    }
  }

  return {
    renderer,
    pipe,
    stats,
    start() {
      if (running) return;
      running = true;
      since = performance.now();
      requestAnimationFrame(tick);
    },
    stop() {
      running = false;
    },
    /** Render a single frame. */
    once: renderOnce,
  };
}
