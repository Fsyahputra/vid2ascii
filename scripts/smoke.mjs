#!/usr/bin/env node
/**
 * Browser smoke test.
 *
 * Loads `examples/web/index.html` in headless Chromium, checks that the demo
 * renders, that the glyph ids are plausible, and that the interactive controls
 * (mode, cols, sub, dither, gamma, invert) all work without throwing.
 *
 *   node scripts/smoke.mjs
 *
 * Requires a Chromium binary and a static server on :8901 serving the repo
 * root (the script starts both if needed).
 */

import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const PORT = 8901;
const CDP_PORT = 9399;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function findChromium() {
  // `spawnSync` reports the exit status directly; checking `status` on an
  // asynchronous spawn always reads `null`.
  for (const name of ['chromium', 'chromium-browser', 'google-chrome', 'chrome']) {
    const probe = spawnSync('sh', ['-c', `command -v ${name}`], { stdio: 'pipe' });
    if (probe.status === 0 && probe.stdout.length) return probe.stdout.toString().trim();
  }
  return null;
}

async function waitForServer(url, timeoutMs = 10000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return true;
    } catch {
      /* not up yet */
    }
    await sleep(150);
  }
  return false;
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    this.logs = [];
    ws.addEventListener('message', (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
        return;
      }
      if (msg.method === 'Runtime.exceptionThrown') {
        const d = msg.params.exceptionDetails;
        this.logs.push(`exception: ${d.exception?.description ?? d.text}`);
      }
      if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
        this.logs.push(`console.error: ${msg.params.args.map((a) => a.value ?? a.description).join(' ')}`);
      }
    });
  }

  send(method, params = {}) {
    const id = ++this.id;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }

  async eval(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (res.exceptionDetails) {
      throw new Error(res.exceptionDetails.exception?.description ?? res.exceptionDetails.text);
    }
    return res.result?.value;
  }
}

const failures = [];
function check(name, condition, detail = '') {
  if (condition) {
    console.log(`  ok   ${name}`);
  } else {
    console.log(`  FAIL ${name}${detail ? ` — ${detail}` : ''}`);
    failures.push(name);
  }
}

/**
 * Screenshot a page element and measure its mean RGB inside the page.
 *
 * Used instead of `readPixels` for pages whose renderer we do not own: the
 * WebGL drawing buffer is not preserved, so only the composited screenshot is
 * guaranteed to be current.
 */
async function elementMeanRgb(cdp, selector) {
  const box = await cdp.eval(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) };
  })()`);
  if (!box || !box.w || !box.h) return null;
  const shot = await cdp.send('Page.captureScreenshot', {
    format: 'png',
    clip: { x: box.x, y: box.y, width: box.w, height: box.h, scale: 1 },
  });
  return cdp.eval(`(async () => {
    const img = new Image();
    img.src = "data:image/png;base64,${shot.data}";
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.width; c.height = img.height;
    const g = c.getContext("2d", { willReadFrequently: true });
    g.drawImage(img, 0, 0);
    const d = g.getImageData(0, 0, c.width, c.height).data;
    let r = 0, gg = 0, b = 0;
    for (let i = 0; i < d.length; i += 4) { r += d[i]; gg += d[i + 1]; b += d[i + 2]; }
    const n = d.length / 4;
    return { r: r / n, g: gg / n, b: b / n };
  })()`);
}

async function main() {
  if (!existsSync(join(root, 'crates/wasm/pkg/vid2ascii_wasm.js'))) {
    console.error('crates/wasm/pkg is missing; run:');
    console.error('  cd crates/wasm && wasm-pack build --target web --release --out-dir pkg');
    process.exit(1);
  }

  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--bind', '127.0.0.1'], {
    cwd: root,
    stdio: 'ignore',
  });

  const browserName = findChromium();
  if (!browserName) {
    console.error('no Chromium/Chrome binary found');
    server.kill();
    process.exit(1);
  }

  const chrome = spawn(
    browserName,
    [
      '--headless=new',
      '--no-sandbox',
      '--disable-dev-shm-usage',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
      '--remote-debugging-port=' + CDP_PORT,
      '--window-size=1280,720',
      'about:blank',
    ],
    { stdio: 'ignore' },
  );

  const cleanup = () => {
    chrome.kill();
    server.kill();
  };

  try {
    const ready = await waitForServer(`http://127.0.0.1:${PORT}/examples/web/index.html`);
    if (!ready) throw new Error('static server did not start');
    await sleep(2500);

    const targets = await (await fetch(`http://127.0.0.1:${CDP_PORT}/json/list`)).json();
    const page = targets.find((t) => t.type === 'page');
    if (!page) throw new Error('no page target');

    const ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = reject;
    });
    const cdp = new Cdp(ws);
    await cdp.send('Runtime.enable');
    await cdp.send('Page.enable');
    await cdp.send('Page.navigate', { url: `http://127.0.0.1:${PORT}/examples/web/index.html` });
    await sleep(3500);

    console.log('engine');
    const state = await cdp.eval(`(() => {
      const { state, stats } = window.__vid2ascii;
      return {
        ready: !!state.engine,
        cols: state.engine.cols(),
        rows: state.engine.rows(),
        sub: state.engine.sub(),
        grid: state.engine.atlasGrid(),
        atlas: state.engine.atlasSize(),
        cells: stats.cells ?? 0,
        fps: stats.fps ?? 0,
        canvas: [state.renderer.canvas.width, state.renderer.canvas.height],
      };
    })()`);
    check('engine constructed', state.ready);
    check('220 cols by default', state.cols === 220, `got ${state.cols}`);
    check('rows match 16:9 with aspect 0.5', state.rows === 62, `got ${state.rows}`);
    check('atlas is 16x16 tiles of 8px', state.grid === 16 && state.atlas === 128, `${state.grid}/${state.atlas}`);
    check('canvas scaled to 8px glyphs', state.canvas[0] === state.cols * 8 && state.canvas[1] === state.rows * 8,
      state.canvas.join('x'));
    check('rendering frames', state.fps > 0, `${state.fps} fps`);

    console.log('glyph output');
    const glyphs = await cdp.eval(`(() => {
      const { state } = window.__vid2ascii;
      const cells = state.engine.cells();
      const seen = new Set();
      let nonZero = 0;
      for (let i = 0; i < cells.length; i++) {
        seen.add(cells[i]);
        if (cells[i] !== 0) nonZero++;
      }
      return { count: cells.length, distinct: seen.size, nonZero, chars: [...seen].slice(0, 6).map((id) => state.engine.glyphChar(id)) };
    })()`);
    check('cell grid matches cols*rows', glyphs.count === state.cols * state.rows, `${glyphs.count}`);
    check('several distinct glyphs', glyphs.distinct >= 4, `got ${glyphs.distinct}`);
    check('mostly non-empty cells', glyphs.nonZero > glyphs.count * 0.25, `${glyphs.nonZero}/${glyphs.count}`);

    console.log('controls');
    const controls = await cdp.eval(`(async () => {
      const { state } = window.__vid2ascii;
      const out = {};
      const id = (el, type = 'input') => el.dispatchEvent(new Event(type, { bubbles: true }));

      const modeSel = document.getElementById('mode');
      modeSel.value = 'ramp';
      id(modeSel, 'change');
      await new Promise((r) => setTimeout(r, 300));
      out.ramp = state.mode === 'ramp' && state.engine.config().mode === 0;

      modeSel.value = 'halfblock';
      id(modeSel, 'change');
      await new Promise((r) => setTimeout(r, 300));
      out.half = state.mode === 'halfblock';

      modeSel.value = 'structural';
      id(modeSel, 'change');
      await new Promise((r) => setTimeout(r, 300));

      const subSel = document.getElementById('sub');
      subSel.value = '3';
      id(subSel, 'change');
      await new Promise((r) => setTimeout(r, 300));
      out.sub3 = state.engine.sub() === 3;
      subSel.value = '2';
      id(subSel, 'change');
      await new Promise((r) => setTimeout(r, 300));

      const cols = document.getElementById('cols');
      cols.value = '120';
      id(cols);
      await new Promise((r) => setTimeout(r, 300));
      out.cols = state.engine.cols() === 120;

      const dither = document.getElementById('dither');
      dither.value = '0.5';
      id(dither);
      out.dither = Math.abs(state.engine.config().dither - 0.5) < 1e-6;

      const gamma = document.getElementById('gamma');
      gamma.value = '1.4';
      id(gamma);
      out.gamma = Math.abs(state.engine.config().gamma - 1.4) < 1e-6;

      const invert = document.getElementById('invert');
      invert.checked = true;
      id(invert, 'change');
      out.invert = state.engine.config().invert === true;

      // Leave the page in a sane state for the screenshot.
      invert.checked = false;
      id(invert, 'change');
      dither.value = '0';
      id(dither);
      gamma.value = '1';
      id(gamma);
      cols.value = '220';
      id(cols);
      await new Promise((r) => setTimeout(r, 400));
      return out;
    })()`);
    for (const [name, ok] of Object.entries(controls)) {
      check(name, ok === true, String(ok));
    }

    console.log('grid rebuild');
    // Regression: dragging `cols` rebuilds the engine, and the renderer must
    // follow it. A stale engine reference drew a 220-col texture into a
    // 460-col grid, which came out as garbage rows.
    const rebuild = await cdp.eval(`(async () => {
      const { state } = window.__vid2ascii;
      const slider = document.getElementById('cols');
      const bad = [];
      for (const v of [300, 460, 120, 220]) {
        slider.value = String(v);
        slider.dispatchEvent(new Event('input', { bubbles: true }));
        await new Promise((r) => setTimeout(r, 250));
        const e = state.engine, r = state.renderer;
        const expect = e.cols() * e.rows();
        if (e.cells().length !== expect) bad.push('v=' + v + ' cells');
        if (r.canvas.width !== e.cols() * 8) bad.push('v=' + v + ' canvas w');
        if (r.grid.cols !== e.cols()) bad.push('v=' + v + ' grid cols=' + r.grid.cols + ' engine=' + e.cols());
      }
      // sub rebuilds the engine as well
      const sub = document.getElementById('sub');
      for (const s of ['3', '2']) {
        sub.value = s;
        sub.dispatchEvent(new Event('change', { bubbles: true }));
        await new Promise((r) => setTimeout(r, 250));
        if (state.renderer.grid.cols !== state.engine.cols()) bad.push('sub=' + s + ' grid');
      }
      return { bad, cols: state.engine.cols(), rows: state.engine.rows() };
    })()`);
    check('slider rebuild keeps renderer in sync', rebuild.bad.length === 0, rebuild.bad.join(', '));

    console.log('render');
    // The control changes rebuild the engine, so wait for the loop to produce
    // a frame before reading the framebuffer.
    await sleep(800);
    const render = await cdp.eval(`(() => {
      const { state } = window.__vid2ascii;
      const gl = state.renderer.gl;
      const cells = state.engine.cells();
      state.renderer.draw(cells);
      return {
        error: gl.getError(),
        w: gl.drawingBufferWidth,
        h: gl.drawingBufferHeight,
        cells: cells.length,
        expected: state.engine.cols() * state.engine.rows(),
      };
    })()`);
    check('no WebGL error', render.error === 0, `gl.getError()=${render.error}`);
    check('drawing buffer sized', render.w > 0 && render.h > 0, `${render.w}x${render.h}`);
    check('frame available after rebuild', render.cells === render.expected, `${render.cells}/${render.expected}`);

    // Draw and read back in the same task (no preserveDrawingBuffer, so the
    // buffer is only valid before the compositor takes it).
    const pixels = await cdp.eval(`(() => {
      const { state } = window.__vid2ascii;
      const gl = state.renderer.gl;
      state.renderer.draw(state.engine.cells());
      const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
      const buf = new Uint8Array(w * h * 4);
      gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, buf);
      let lit = 0, min = 255, max = 0;
      for (let i = 0; i < buf.length; i += 4) {
        const v = buf[i];
        if (v > 60) lit++;
        if (v < min) min = v;
        if (v > max) max = v;
      }
      return { lit, total: w * h, min, max };
    })()`);
    check('shader drew glyphs', pixels.lit > pixels.total * 0.01,
      `${pixels.lit}/${pixels.total} lit, range ${pixels.min}..${pixels.max}`);

    console.log('media-frame wrapper');
    // Regression: the wrapper handed `{ ink, bg }` to `createRenderer`, which
    // reads `{ foreground, background }`. The plate painted its dark defaults
    // on the first frame and only a later theme change fixed the tint. The
    // fixture uses a red-on-green palette and never subscribes to theme
    // changes, so a wrong hand-off cannot be masked by anything else.
    await cdp.send('Page.navigate', {
      url: `http://127.0.0.1:${PORT}/examples/web/wrapper-test.html`,
    });
    await sleep(4000);
    const wrapper = await cdp.eval(`(() => ({
      ready: window.__wrapper?.ready ?? false,
      error: window.__wrapper?.error ?? null,
      canvas: !!document.querySelector("#viewport canvas"),
      controls: window.__wrapper?.controls ?? 0,
    }))()`);
    check('wrapper reported first paint', wrapper.ready, wrapper.error ?? '');
    check('wrapper created a canvas', wrapper.canvas);
    check('wrapper published its controls', wrapper.controls >= 6, `${wrapper.controls}`);

    const mean = await elementMeanRgb(cdp, '#viewport');
    check('first paint uses the host background', !!mean && mean.g > 90,
      mean ? `mean rgb ${mean.r.toFixed(0)}/${mean.g.toFixed(0)}/${mean.b.toFixed(0)}` : 'no screenshot');
    check('first paint is not the dark default', !!mean && mean.g > mean.r + 40 && mean.g > mean.b + 40,
      mean ? `mean rgb ${mean.r.toFixed(0)}/${mean.g.toFixed(0)}/${mean.b.toFixed(0)}` : 'no screenshot');

    if (cdp.logs.length) {
      console.log('page errors');
      for (const line of cdp.logs) console.log(`  ! ${line}`);
      failures.push('page errors');
    }

    ws.close();
  } finally {
    cleanup();
  }

  if (failures.length) {
    console.error(`\n${failures.length} check(s) failed: ${failures.join(', ')}`);
    process.exit(1);
  }
  console.log('\nall checks passed');
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
