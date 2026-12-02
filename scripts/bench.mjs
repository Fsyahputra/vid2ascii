#!/usr/bin/env node
/**
 * Benchmarks the browser pipeline on whatever GPU Chromium picks.
 *
 *   node scripts/bench.mjs            # default ANGLE/GL backend
 *   node scripts/bench.mjs synthetic  # no video needed
 *
 * Prints conversion time per column count, split into decoder/copy and core.
 * Compare with `--use-angle=swiftshader` to see the software-rasteriser
 * numbers the tests use.
 */

import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const PORT = 8901;
const CDP = 9398;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function chromium() {
  for (const name of ['chromium', 'chromium-browser', 'google-chrome', 'chrome']) {
    const p = spawnSync('sh', ['-c', `command -v ${name}`], { stdio: 'pipe' });
    if (p.status === 0 && p.stdout.length) return p.stdout.toString().trim();
  }
  return null;
}

const bin = chromium();
if (!bin) {
  console.error('no Chromium/Chrome found');
  process.exit(1);
}
if (!existsSync(join(root, 'crates/wasm/pkg/vid2ascii_wasm.js'))) {
  console.error('run: cd crates/wasm && wasm-pack build --target web --release --out-dir pkg');
  process.exit(1);
}

const server = spawn('python3', ['-m', 'http.server', String(PORT), '--bind', '127.0.0.1'], {
  cwd: root,
  stdio: 'ignore',
});
const chrome = spawn(
  bin,
  [
    '--headless=new',
    '--no-sandbox',
    '--disable-dev-shm-usage',
    '--use-angle=gl',
    '--enable-gpu',
    '--ignore-gpu-blocklist',
    '--enable-gpu-rasterization',
    '--autoplay-policy=no-user-gesture-required',
    `--remote-debugging-port=${CDP}`,
    '--window-size=1920,1080',
    'about:blank',
  ],
  { stdio: 'ignore' },
);

const cleanup = () => {
  chrome.kill();
  server.kill();
};

try {
  for (let i = 0; i < 60; i++) {
    try {
      if ((await fetch(`http://127.0.0.1:${PORT}/examples/web/index.html`)).ok) break;
    } catch {
      /* retry */
    }
    await sleep(150);
  }
  await sleep(2500);

  const targets = await (await fetch(`http://127.0.0.1:${CDP}/json/list`)).json();
  const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = rej;
  });
  let id = 0;
  const send = (method, params = {}) => {
    const i = ++id;
    ws.send(JSON.stringify({ id: i, method, params }));
    return new Promise((res) => {
      const h = (e) => {
        const m = JSON.parse(e.data);
        if (m.id === i) {
          ws.removeEventListener('message', h);
          res(m.result);
        }
      };
      ws.addEventListener('message', h);
    });
  };

  await send('Page.navigate', { url: `http://127.0.0.1:${PORT}/examples/web/index.html` });
  await sleep(2500);

  const result = await send('Runtime.evaluate', {
    expression: `(async () => {
      const out = [];
      const { state } = window.__vid2ascii;
      window.__vid2ascii.pause();
      const gl = document.createElement('canvas').getContext('webgl2');
      const dbg = gl.getExtension('WEBGL_debug_renderer_info');
      out.push('gpu: ' + gl.getParameter(dbg ? dbg.UNMASKED_RENDERER_WEBGL : gl.RENDERER));

      // Try the bundled clip; fall back to the synthetic demo canvas.
      const v = document.getElementById('video');
      v.srcObject = null;
      v.src = '/v.webm';
      let src = null;
      try {
        await v.play();
        await new Promise((r, j) => {
          if (v.readyState >= 2) r();
          else { v.onloadeddata = r; v.onerror = j; }
        });
        src = v;
        out.push('source: /v.webm ' + v.videoWidth + 'x' + v.videoHeight);
      } catch {
        const demo = document.createElement('canvas');
        demo.width = 1280; demo.height = 720;
        const d = demo.getContext('2d', { willReadFrequently: true });
        d.fillStyle = '#888'; d.fillRect(0, 0, 1280, 720);
        src = demo;
        out.push('source: synthetic 1280x720');
      }
      const w = src.videoWidth || src.width;
      const h = src.videoHeight || src.height;

      const mod = await import('/js/index.js');
      for (const cols of [120, 220, 320, 400]) {
        state.engine.setCols(cols);
        state.engine.setSource(w, h);
        const pipe = mod.createFramePipe(state.engine, { smoothing: 'high' });
        pipe.declare(w, h);
        for (let i = 0; i < 4; i++) await pipe.convert(src);
        const n = 25;
        const t = performance.now();
        for (let i = 0; i < n; i++) await pipe.convert(src);
        const per = (performance.now() - t) / n;
        out.push(
          String(cols).padStart(4) + ' cols -> ' +
          state.engine.cols() + 'x' + state.engine.rows() +
          ': ' + per.toFixed(2) + ' ms/frame (' + (1000 / per).toFixed(0) + ' fps max)'
        );
      }
      window.__vid2ascii.resume();
      return out.join('\\n');
    })()`,
    returnByValue: true,
    awaitPromise: true,
  });

  console.log(result.result?.value ?? JSON.stringify(result.exceptionDetails).slice(0, 1500));
  ws.close();
} finally {
  cleanup();
}
