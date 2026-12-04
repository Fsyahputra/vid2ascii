/**
 * WebGL2 glyph renderer for vid2ascii.
 *
 * The converter only produces one byte per cell (a glyph id). This renderer
 * uploads that tiny grid as an `R8` texture plus the static glyph atlas, then
 * draws the entire frame with a single fullscreen triangle. Canvas resolution is
 * therefore free: a 4K surface costs the same as a 480p one.
 */

const VERTEX_SHADER = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  // Fullscreen triangle: uv is flipped so row 0 is the top of the screen.
  v_uv = vec2((a_pos.x + 1.0) * 0.5, 1.0 - (a_pos.y + 1.0) * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const FRAGMENT_SHADER = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_cells;
uniform sampler2D u_atlas;
uniform vec2 u_grid;       // cols, rows
uniform float u_atlasGrid; // glyph tiles per atlas axis
uniform vec3 u_fg;
uniform vec3 u_bg;
in vec2 v_uv;
out vec4 outColor;
void main() {
  vec2 cell = v_uv * u_grid;
  ivec2 ij = ivec2(floor(cell));
  vec2 local = fract(cell);
  int id = int(texelFetch(u_cells, ij, 0).r * 255.0 + 0.5);
  vec2 tile = vec2(float(id % int(u_atlasGrid)), float(id / int(u_atlasGrid)));
  vec2 auv = (tile + local) / u_atlasGrid;
  float ink = texture(u_atlas, auv).r;
  outColor = vec4(mix(u_bg, u_fg, ink), 1.0);
}`;

function compile(gl, type, source) {
  const shader = gl.createShader(type);
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const log = gl.getShaderInfoLog(shader);
    gl.deleteShader(shader);
    throw new Error(`vid2ascii: shader compile failed: ${log}`);
  }
  return shader;
}

function parseColor(value, fallback) {
  if (value == null) return fallback;
  if (Array.isArray(value)) return value.slice(0, 3).map((v) => (v > 1 ? v / 255 : v));
  const hex = String(value).replace('#', '');
  const full = hex.length === 3 ? hex.split('').map((c) => c + c).join('') : hex;
  const n = parseInt(full, 16);
  if (Number.isNaN(n)) return fallback;
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** Channels (0–255 or 0–1) or a CSS colour → `rgb(r, g, b)` for the 2D canvas. */
function cssColor(value, fallback) {
  const [r, g, b] = parseColor(value, fallback).map((c) =>
    Math.round(c <= 1 ? c * 255 : c),
  );
  return `rgb(${r}, ${g}, ${b})`;
}

/**
 * Create a renderer bound to `canvas` and an `Engine` instance.
 *
 * @param {HTMLCanvasElement} canvas
 * @param {import('./pkg/vid2ascii_wasm.js').Engine} engine
 * @param {{ foreground?: string|number[], background?: string|number[] }} [options]
 */
export function createRenderer(canvas, initialEngine, options = {}) {
  // The engine can be replaced when the grid changes (e.g. the `cols` slider
  // builds a new one). Keep it in a mutable binding instead of closing over the
  // argument, so a stale reference cannot draw a wrong-sized frame.
  let engine = initialEngine;
  const gl = canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    depth: false,
    stencil: false,
    premultipliedAlpha: false,
    preserveDrawingBuffer: false,
  });
  if (!gl) throw new Error('vid2ascii: WebGL2 is required');

  const program = gl.createProgram();
  gl.attachShader(program, compile(gl, gl.VERTEX_SHADER, VERTEX_SHADER));
  gl.attachShader(program, compile(gl, gl.FRAGMENT_SHADER, FRAGMENT_SHADER));
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    throw new Error(`vid2ascii: link failed: ${gl.getProgramInfoLog(program)}`);
  }
  gl.useProgram(program);

  const buffer = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const posLoc = gl.getAttribLocation(program, 'a_pos');
  gl.enableVertexAttribArray(posLoc);
  gl.vertexAttribPointer(posLoc, 2, gl.FLOAT, false, 0, 0);

  // Static glyph atlas, uploaded once.
  const atlasCanvas = document.createElement('canvas');
  const atlasGrid = engine.atlasGrid();
  const atlasSize = engine.atlasSize();
  atlasCanvas.width = atlasSize;
  atlasCanvas.height = atlasSize;
  {
    const bytes = engine.atlas();
    const image = new ImageData(atlasSize, atlasSize);
    for (let i = 0; i < bytes.length; i++) {
      const v = bytes[i];
      image.data[i * 4] = v;
      image.data[i * 4 + 1] = v;
      image.data[i * 4 + 2] = v;
      image.data[i * 4 + 3] = 255;
    }
    atlasCanvas.getContext('2d').putImageData(image, 0, 0);
  }
  const atlasTex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE1);
  gl.bindTexture(gl.TEXTURE_2D, atlasTex);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, atlasCanvas);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

  const cellTex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, cellTex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

  gl.uniform1i(gl.getUniformLocation(program, 'u_cells'), 0);
  gl.uniform1i(gl.getUniformLocation(program, 'u_atlas'), 1);
  gl.uniform1f(gl.getUniformLocation(program, 'u_atlasGrid'), atlasGrid);

  let grid = { cols: 0, rows: 0 };
  let disposed = false;

  function resize(cols, rows) {
    if (grid.cols === cols && grid.rows === rows) return;
    grid = { cols, rows };
    canvas.width = cols * 8;
    canvas.height = rows * 8;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, cellTex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, cols, rows, 0, gl.RED, gl.UNSIGNED_BYTE, null);
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2f(gl.getUniformLocation(program, 'u_grid'), cols, rows);
  }

  const fgLoc = gl.getUniformLocation(program, 'u_fg');
  const bgLoc = gl.getUniformLocation(program, 'u_bg');
  const toRgb = (value, fallback) => parseColor(value, fallback);
  let fg = toRgb(options.foreground, [0.91, 0.91, 0.91]);
  let bg = toRgb(options.background, [0.05, 0.05, 0.07]);
  gl.uniform3f(fgLoc, fg[0], fg[1], fg[2]);
  gl.uniform3f(bgLoc, bg[0], bg[1], bg[2]);

  /**
   * Draw a frame.
   *
   * `cells` must be a view straight from `engine.cells()`. Pass `cols`/`rows`
   * explicitly when drawing a frame from an engine this renderer has not been
   * told about yet; otherwise they are read from the bound engine.
   */
  function draw(cells, cols = engine.cols(), rows = engine.rows()) {
    if (disposed) return;
    if (!cols || !rows) return;
    // A rebuilt engine has no frame yet, so `cells()` is empty. Uploading a
    // short buffer to a `cols x rows` texture is an INVALID_OPERATION, so skip
    // until there is a complete frame.
    if (!cells || cells.length < cols * rows) return;
    resize(cols, rows);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, cellTex);
    // Rows of an R8 texture must be 4-byte aligned by default, and `cols` is
    // rarely a multiple of 4. Without this the upload fails for most grids.
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, cols, rows, gl.RED, gl.UNSIGNED_BYTE, cells);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, atlasTex);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  return {
    gl,
    draw,
    resize,
    canvas,
    /** Point the renderer at a new engine (after rebuilding it). */
    setEngine(next) {
      engine = next;
    },
    /**
     * Re-tint without rebuilding the atlas or the cell texture.
     * `foreground` / `background` accept `#rgb`, `#rrggbb`, `rgb(…)`, or
     * `[r, g, b]` channels (0–255 or already 0–1).
     */
    setColors(next = {}) {
      if (disposed) return;
      if (next.foreground != null) fg = toRgb(next.foreground, fg);
      if (next.background != null) bg = toRgb(next.background, bg);
      gl.useProgram(program);
      gl.uniform3f(fgLoc, fg[0], fg[1], fg[2]);
      gl.uniform3f(bgLoc, bg[0], bg[1], bg[2]);
    },
    /**
     * Release every GL object. Idempotent, and `draw()` becomes a no-op.
     * Losing the context explicitly lets the browser reclaim the surface
     * immediately instead of waiting for GC.
     */
    dispose() {
      if (disposed) return;
      disposed = true;
      gl.deleteTexture(atlasTex);
      gl.deleteTexture(cellTex);
      gl.deleteBuffer(buffer);
      gl.deleteProgram(program);
      const lose = gl.getExtension('WEBGL_lose_context');
      lose?.loseContext();
    },
    get engine() {
      return engine;
    },
    get grid() {
      return { ...grid };
    },
  };
}

/**
 * Fallback renderer on a 2D canvas, for browsers without WebGL2.
 * Slower and capped to a smaller surface, but keeps the demo usable.
 */
export function createFallbackRenderer(canvas, initialEngine, options = {}) {
  let engine = initialEngine;
  let disposed = false;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('vid2ascii: canvas 2d unavailable');
  const atlas = document.createElement('canvas');
  const atlasSize = engine.atlasSize();
  atlas.width = atlasSize;
  atlas.height = atlasSize;
  {
    const bytes = engine.atlas();
    const image = new ImageData(atlasSize, atlasSize);
    for (let i = 0; i < bytes.length; i++) {
      const v = bytes[i];
      image.data[i * 4] = v;
      image.data[i * 4 + 1] = v;
      image.data[i * 4 + 2] = v;
      image.data[i * 4 + 3] = 255;
    }
    atlas.getContext('2d').putImageData(image, 0, 0);
  }
  let BG = cssColor(options.background, [13, 13, 18]);
  let FG = cssColor(options.foreground, [232, 232, 232]);
  // Scratch surface holding the glyphs before they are tinted.
  const mask = document.createElement('canvas');
  const maskCtx = mask.getContext('2d', { willReadFrequently: false });
  function renderGlyphs(cells, cols, rows) {
    if (mask.width !== cols * 8 || mask.height !== rows * 8) {
      mask.width = cols * 8;
      mask.height = rows * 8;
    }
    maskCtx.clearRect(0, 0, mask.width, mask.height);
    for (let i = 0; i < cells.length; i++) {
      const id = cells[i];
      if (id === 0) continue;
      const sx = (id % 16) * 8;
      const sy = ((id / 16) | 0) * 8;
      maskCtx.drawImage(atlas, sx, sy, 8, 8, (i % cols) * 8, ((i / cols) | 0) * 8, 8, 8);
    }
    return mask;
  }
  return {
    canvas,
    draw(cells, cols = engine.cols(), rows = engine.rows()) {
      if (disposed) return;
      if (!cols || !rows) return;
      if (canvas.width !== cols * 8 || canvas.height !== rows * 8) {
        canvas.width = cols * 8;
        canvas.height = rows * 8;
      }
      if (!cells || cells.length < cols * rows) return;
      ctx.fillStyle = BG;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      // The atlas is a white-alpha coverage mask; tint it via `source-in` so
      // the fallback matches the WebGL renderer's foreground colour.
      const glyphs = renderGlyphs(cells, cols, rows);
      maskCtx.globalCompositeOperation = 'source-in';
      maskCtx.fillStyle = FG;
      maskCtx.fillRect(0, 0, mask.width, mask.height);
      maskCtx.globalCompositeOperation = 'source-over';
      ctx.drawImage(glyphs, 0, 0);
    },
    setEngine(next) {
      engine = next;
    },
    /** Same contract as the WebGL renderer. */
    setColors(next = {}) {
      if (next.background != null) BG = cssColor(next.background, [13, 13, 18]);
      if (next.foreground != null) FG = cssColor(next.foreground, [232, 232, 232]);
    },
    /** Release the surfaces; `draw()` becomes a no-op. Idempotent. */
    dispose() {
      if (disposed) return;
      disposed = true;
      atlas.width = 0;
      atlas.height = 0;
      mask.width = 0;
      mask.height = 0;
      canvas.width = 0;
      canvas.height = 0;
    },
    get engine() {
      return engine;
    },
  };
}
