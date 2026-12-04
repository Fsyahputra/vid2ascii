/**
 * `@fsyahputra/vid2ascii/media-frame` — a vid2ascii plate for the
 * `MediaFrame` contract.
 *
 * The host frame owns everything outside the viewport (border, caption,
 * loading/error states, control strip, theme tokens, pause-when-hidden). This
 * module only fills the viewport:
 *
 *   video ──► luma plane ──► WASM engine ──► glyph ids ──► WebGL2 canvas
 *
 * It imports nothing from the host. The types below are structural mirrors of
 * `MountContext` / `ContentHandle`, so the returned factory can be registered
 * directly:
 *
 *   registerContent("vid2ascii", () => import("./mount"));
 *
 * and the mount module does:
 *
 *   import { createVid2AsciiContent } from "@fsyahputra/vid2ascii/media-frame";
 *   export default createVid2AsciiContent();
 *
 * Options (all optional):
 *
 *   getColors()        → `{ ink, bg }`, read at mount and on every theme change;
 *                        mapped to the renderer's `{ foreground, background }`
 *   subscribeTheme(fn) → returns an unsubscribe fn; called on every theme change
 *   initWasm           → custom initialiser, defaults to the packaged one
 *   source             → initial source ("synthetic" | "camera")
 *   camera             → getUserMedia constraints
 *
 * Deliberate behaviour, matching the contract:
 *
 *   · nothing is fetched or drawn until the factory runs;
 *   · `setReady()` fires once a frame is actually on screen, never before;
 *   · `reducedMotion` skips the loop and draws one static frame per control
 *     change instead;
 *   · `setActive(false)` stops the loop; the host's observer owns visibility;
 *   · `dispose()` is total and idempotent: rAF, camera tracks, WASM memory,
 *     GL objects, the resize observer and both nodes;
 *   · the camera is only requested when the reader picks it, so a plate never
 *     opens a permission prompt on its own.
 */

import {
  Engine,
  RenderMode,
  createFallbackRenderer,
  createFramePipe,
  createRenderer,
  initWasm,
} from "@fsyahputra/vid2ascii/engine";
import { resolveRendererColors } from "./theme.js";

const SYNTHETIC = "synthetic";

const MODES = [
  { label: "structural", value: "structural", mode: RenderMode.Structural },
  { label: "halfblock", value: "halfblock", mode: RenderMode.HalfBlock },
  { label: "ramp", value: "ramp", mode: RenderMode.Ramp },
];

const DEFAULTS = {
  source: SYNTHETIC,
  mode: "structural",
  cols: 200,
  sub: 2,
  dither: 0,
  gamma: 1,
  invert: false,
};

/** Cache the module-level init so concurrent mounts share one fetch. */
let initPromise = null;
function ensureWasm(init) {
  if (!initPromise) {
    initPromise = Promise.resolve((init ?? initWasm)()).catch((error) => {
      initPromise = null;
      throw error;
    });
  }
  return initPromise;
}

/**
 * The host speaks `{ ink, bg }`; the renderer reads `{ foreground, background }`.
 * `theme.js` owns that translation so a regression test can pin it: a renderer
 * built with the wrong keys silently keeps its dark defaults until a later
 * theme change happens to re-tint it.
 */

/** Short, human reason for a media failure. Never a stack trace. */
function mediaReason(error) {
  const name = error?.name;
  if (name === "NotAllowedError" || name === "SecurityError") {
    return "camera permission was declined";
  }
  if (name === "NotFoundError" || name === "OverconstrainedError") {
    return "no camera is available";
  }
  if (name === "NotReadableError") return "the camera is already in use";
  if (typeof window !== "undefined" && !window.isSecureContext) {
    return "camera needs https or localhost";
  }
  return error?.message ? String(error.message) : "the camera could not start";
}

/** A synthetic source that exercises every glyph class without a file. */
function createSynthetic(width, height) {
  const canvas =
    typeof OffscreenCanvas === "function"
      ? new OffscreenCanvas(width, height)
      : Object.assign(document.createElement("canvas"), { width, height });
  const ctx = canvas.getContext("2d", { willReadFrequently: true });

  function paint(time) {
    const w = canvas.width;
    const h = canvas.height;
    ctx.fillStyle = "#05050a";
    ctx.fillRect(0, 0, w, h);

    const cx = w / 2 + Math.sin(time / 1400) * w * 0.3;
    const glow = ctx.createRadialGradient(cx, h / 2, 10, cx, h / 2, h * 0.68);
    glow.addColorStop(0, "#ffffff");
    glow.addColorStop(0.45, "#8a8a9a");
    glow.addColorStop(1, "#000000");
    ctx.fillStyle = glow;
    ctx.fillRect(0, 0, w, h);

    ctx.save();
    ctx.translate(cx, h / 2);
    ctx.rotate(time / 2600);
    ctx.strokeStyle = "#e8e8f0";
    ctx.lineWidth = 7;
    ctx.beginPath();
    ctx.ellipse(0, 0, h * 0.34, h * 0.2, 0, 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();

    ctx.fillStyle = "#c8c8d4";
    for (let i = 0; i < 12; i++) {
      const x = ((time / 9 + i * 140) % (w + 240)) - 240;
      ctx.fillRect(x, 48 + i * 50, 150, 26);
    }

    ctx.fillStyle = "#ffffff";
    ctx.font = "bold 78px ui-monospace, monospace";
    ctx.fillText("vid2ascii", 48, h - 34);
  }

  return { canvas, paint };
}

/**
 * Build a `ContentFactory` for the MediaFrame contract.
 *
 * @param {object} [options]
 * @param {() => { ink: string, bg: string } | null} [options.getColors]
 * @param {(fn: () => void) => () => void} [options.subscribeTheme]
 * @param {() => Promise<unknown>} [options.initWasm]
 * @param {"synthetic" | "camera"} [options.source]
 * @param {MediaStreamConstraints["video"]} [options.camera]
 */
export function createVid2AsciiContent(options = {}) {
  const config = { ...DEFAULTS };
  if (options.source === "camera") config.source = "camera";
  if (options.cols) config.cols = options.cols;

  return function vid2asciiContent(ctx) {
    const { viewport } = ctx;

    const video = document.createElement("video");
    video.muted = true;
    video.loop = true;
    video.playsInline = true;
    video.setAttribute("aria-hidden", "true");
    video.style.cssText = "display:none";
    viewport.append(video);

    const canvas = document.createElement("canvas");
    canvas.setAttribute("role", "img");
    canvas.setAttribute("aria-label", "ASCII rendering of the video source");
    canvas.style.cssText =
      "display:block;width:100%;height:100%;object-fit:contain;background:#09090b";
    viewport.append(canvas);

    /* visible feedback for media failures, inside the viewport only */
    const overlay = document.createElement("div");
    overlay.setAttribute("aria-hidden", "true");
    overlay.style.cssText = [
      "position:absolute",
      "top:auto",
      "left:10px",
      "right:10px",
      "bottom:10px",
      "height:auto",
      "font:10px/1.5 ui-monospace,monospace",
      "letter-spacing:.12em",
      "text-transform:uppercase",
      "color:var(--media-ink,#121212)",
      "opacity:0",
      "transition:opacity 200ms",
      "pointer-events:none",
    ].join(";");
    viewport.append(overlay);

    let noteTimer = 0;
    const note = (message) => {
      overlay.textContent = message ?? "";
      overlay.style.opacity = message ? "0.75" : "0";
      if (noteTimer) {
        clearTimeout(noteTimer);
        noteTimer = 0;
      }
      if (message) noteTimer = setTimeout(() => (overlay.style.opacity = "0"), 4200);
    };

    const synthetic = createSynthetic(960, 540);
    let stream = null;
    let engine = null;
    let pipe = null;
    let renderer = null;
    let colors = resolveRendererColors(options.getColors);
    let sourceWidth = synthetic.canvas.width;
    let sourceHeight = synthetic.canvas.height;
    let lastCells = null;
    let lastTime = 0;
    let active = false;
    let disposed = false;
    let busy = false;
    let frameHandle = 0;

    const media = () => (config.source === "camera" ? video : synthetic.canvas);

    /* ---------------- engine ---------------- */

    function buildEngine() {
      engine?.free();
      engine = new Engine(
        config.cols,
        MODES.find((entry) => entry.value === config.mode)?.mode ?? RenderMode.Structural,
        config.sub,
        0.5,
        null,
      );
      engine.setDither(config.dither);
      engine.setGamma(config.gamma);
      engine.setInvert(config.invert);
      engine.setSource(sourceWidth, sourceHeight);

      pipe = createFramePipe(engine, { smoothing: "high" });
      pipe.declare(sourceWidth, sourceHeight);

      if (renderer) {
        renderer.setEngine(engine);
      } else {
        try {
          renderer = createRenderer(canvas, engine, colors);
        } catch {
          renderer = createFallbackRenderer(canvas, engine, colors);
        }
      }
      fitAspect();
      lastCells = null;
    }

    /**
     * Cell aspect = source aspect / viewport aspect. The glyph is drawn square,
     * so this keeps a 16:9 picture on a 16:9 plate and a 4:3 one on a 4:3.
     */
    function fitAspect() {
      if (!engine) return;
      const width = viewport.clientWidth || 0;
      const height = viewport.clientHeight || 0;
      if (!width || !height) return;
      const sourceAspect = sourceWidth / sourceHeight;
      const viewportAspect = width / height;
      const aspect = Math.max(0.05, Math.min(4, sourceAspect / viewportAspect));
      if (Math.abs(engine.config().aspect - aspect) > 0.01) {
        engine.setAspect(aspect);
        pipe.declare(sourceWidth, sourceHeight);
      }
    }

    /* ---------------- sources ---------------- */

    function stopCamera() {
      if (stream) {
        for (const track of stream.getTracks()) track.stop();
        stream = null;
      }
      video.srcObject = null;
    }

    async function openCamera() {
      if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) {
        throw Object.assign(new Error("this browser has no camera API"), {
          name: "NotSupportedError",
        });
      }
      stream = await navigator.mediaDevices.getUserMedia({
        audio: false,
        video: options.camera ?? {
          width: { ideal: 1280 },
          height: { ideal: 720 },
        },
      });
      video.srcObject = stream;
      await video.play();
      sourceWidth = video.videoWidth || 1280;
      sourceHeight = video.videoHeight || 720;
      buildEngine();
      note(null);
    }

    async function chooseSource(next) {
      if (next === "camera") {
        try {
          await openCamera();
        } catch (error) {
          stopCamera();
          config.source = SYNTHETIC;
          note(mediaReason(error));
          paintControls();
          drawOnce(performance.now());
          return;
        }
        config.source = "camera";
        start();
        return;
      }
      stopCamera();
      config.source = SYNTHETIC;
      sourceWidth = synthetic.canvas.width;
      sourceHeight = synthetic.canvas.height;
      buildEngine();
      drawOnce(performance.now());
      start();
    }

    /* ---------------- paint ---------------- */

    function present(now) {
      if (disposed || !engine || !renderer) return;
      if (config.source === SYNTHETIC) synthetic.paint(now);
      const cells = pipe.convertSync(media());
      renderer.draw(cells, engine.cols(), engine.rows());
      lastCells = cells;
      lastTime = now;
      ctx.setReady();
    }

    async function presentAsync() {
      if (disposed || !engine || !renderer) return;
      if (config.source === SYNTHETIC) synthetic.paint(performance.now());
      let cells;
      try {
        cells = await pipe.convert(media());
      } catch {
        cells = pipe.convertSync(media());
      }
      if (disposed) return;
      renderer.draw(cells, engine.cols(), engine.rows());
      lastCells = cells;
      ctx.setReady();
    }

    function drawOnce(now = performance.now()) {
      if (disposed) return;
      if (config.reducedMotion) {
        present(now);
        return;
      }
      void presentAsync().catch(() => {});
    }

    /* ---------------- loop ---------------- */

    function tick(now) {
      frameHandle = 0;
      if (disposed || !active) return;
      if (config.reducedMotion) return;
      if (busy) {
        frameHandle = requestAnimationFrame(tick);
        return;
      }
      busy = true;
      frameHandle = requestAnimationFrame(tick);
      void presentAsync()
        .catch(() => {})
        .finally(() => {
          busy = false;
        });
    }

    function start() {
      if (disposed || !active || config.reducedMotion || frameHandle) return;
      frameHandle = requestAnimationFrame(tick);
    }

    function stop() {
      if (frameHandle) {
        cancelAnimationFrame(frameHandle);
        frameHandle = 0;
      }
    }

    /* ---------------- control strip ---------------- */

    function paintControls() {
      ctx.controls((c) => {
        c.select({
          label: "SOURCE",
          value: config.source,
          options: [
            { label: "synthetic", value: SYNTHETIC },
            { label: "camera", value: "camera" },
          ],
          onChange: (value) => void chooseSource(value),
        });
        c.select({
          label: "MODE",
          value: config.mode,
          options: MODES.map(({ label, value }) => ({ label, value })),
          onChange: (value) => {
            config.mode = value;
            buildEngine();
            drawOnce();
          },
        });
        c.slider({
          label: "COLS",
          value: config.cols,
          min: 40,
          max: 480,
          step: 4,
          onChange: (value) => {
            config.cols = value;
            engine.setCols(value);
            pipe.declare(sourceWidth, sourceHeight);
            drawOnce();
          },
        });
        c.select({
          label: "SUB",
          value: String(config.sub),
          options: [1, 2, 3, 4].map((n) => ({ label: `${n}×${n}`, value: String(n) })),
          onChange: (value) => {
            config.sub = Number(value);
            buildEngine();
            drawOnce();
          },
        });
        c.slider({
          label: "DITHER",
          value: config.dither,
          min: 0,
          max: 1,
          step: 0.05,
          onChange: (value) => {
            config.dither = value;
            engine.setDither(value);
            drawOnce();
          },
        });
        c.slider({
          label: "GAMMA",
          value: config.gamma,
          min: 0.4,
          max: 2.4,
          step: 0.05,
          onChange: (value) => {
            config.gamma = value;
            engine.setGamma(value);
            drawOnce();
          },
        });
        c.toggle({
          label: "INVERT",
          checked: config.invert,
          onChange: (value) => {
            config.invert = value;
            engine.setInvert(value);
            drawOnce();
          },
        });
      });
    }

    /* ---------------- lifecycle ---------------- */

    /** @type {ReturnType<typeof createVid2AsciiContent>} */
    const handle = {
      setActive(next) {
        if (disposed) return;
        active = next;
        if (next) start();
        else stop();
      },
      dispose() {
        if (disposed) return;
        disposed = true;
        stop();
        if (noteTimer) clearTimeout(noteTimer);
        offTheme?.();
        observer?.disconnect();
        canvas.removeEventListener("webglcontextlost", onLost);
        stopCamera();
        renderer?.dispose();
        engine?.free();
        engine = null;
        pipe = null;
        renderer = null;
        lastCells = null;
        canvas.remove();
        video.remove();
        overlay.remove();
      },
    };

    const offTheme = options.subscribeTheme?.(() => {
      colors = resolveRendererColors(options.getColors);
      renderer?.setColors(colors);
      drawOnce(lastTime);
    });

    const observer =
      typeof ResizeObserver === "function"
        ? new ResizeObserver(() => {
            fitAspect();
            drawOnce();
          })
        : null;
    observer?.observe(viewport);

    const onLost = (event) => {
      event.preventDefault();
      stop();
      ctx.setError("the graphics context was lost");
    };
    canvas.addEventListener("webglcontextlost", onLost);

    /* first paint, then announce readiness — never the other way round */
    void (async () => {
      try {
        await ensureWasm(options.initWasm);
        if (disposed) return;
        if (config.source === "camera") {
          try {
            await openCamera();
          } catch (error) {
            config.source = SYNTHETIC;
            note(mediaReason(error));
          }
        }
        if (!engine) buildEngine();
        if (disposed) return;

        config.reducedMotion = ctx.reducedMotion;
        paintControls();
        active = true;
        if (config.reducedMotion) {
          present(performance.now());
        } else {
          start();
        }
      } catch (error) {
        if (disposed) return;
        ctx.setError(
          error?.message?.includes("WebGL2")
            ? "this browser cannot draw the plate (WebGL2 is off)"
            : "the ASCII engine failed to start",
        );
      }
    })();

    return handle;
  };
}

export default createVid2AsciiContent;
