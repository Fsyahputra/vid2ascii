//! Pure-Rust video-to-ASCII conversion engine.
//!
//! No bindings live here: the same code powers the WebAssembly and Python
//! layers. Everything is allocation-light and designed for a per-frame loop.
//!
//! ```no_run
//! use vid2ascii_core::{Config, Engine, Mode};
//!
//! let mut engine = Engine::new(Config { cols: 120, mode: Mode::Structural, ..Default::default() });
//! engine.set_source(1920, 1080);
//! let frame = engine.frame_gray(&[128u8; 1920 * 1080], 1920, 1920, 1080);
//! println!("{} cells", frame.cells.len());
//! ```

mod dither;
mod glyph;
mod gray;

pub use glyph::{ConfigError, GlyphTable, DEFAULT_RAMP, TABLE_GRID};

use dither::bayer4;
use glyph::{build_lut, structural_candidates, RampIds};
use std::sync::{Arc, OnceLock};

/// Rendering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// One character per cell, picked from a luminance ramp.
    Ramp,
    /// Unicode half blocks (`▀▄█`), two vertical subcells per cell.
    HalfBlock,
    /// Subcell bitmap matched against a glyph table (default).
    #[default]
    Structural,
}

/// Engine configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Number of columns. `0` means "one column per source pixel".
    pub cols: usize,
    /// Rendering mode.
    pub mode: Mode,
    /// Subcells per cell edge for [`Mode::Structural`] (1-4). Default `2`.
    pub sub: usize,
    /// Cell height / width ratio of the output grid. `0.5` matches terminal
    /// cells (roughly twice as tall as wide); use `1.0` for square glyphs.
    pub aspect: f32,
    /// Optional custom ramp, dark to light. Unknown characters are ignored.
    pub ramp: Option<String>,
    /// Invert luminance.
    pub invert: bool,
    /// Luminance gamma. `1.0` is linear, `> 1` brightens midtones.
    pub gamma: f32,
    /// Structural dither strength, `0.0` (off, default) to `1.0`.
    ///
    /// Ordered dithering removes banding in smooth gradients but adds visible
    /// texture to flat areas, so it is opt-in.
    pub dither: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cols: 120,
            mode: Mode::Structural,
            sub: 2,
            aspect: 0.5,
            ramp: None,
            invert: false,
            gamma: 1.0,
            dither: 0.0,
        }
    }
}

impl Config {
    fn sanitized(mut self) -> Self {
        if self.cols > u16::MAX as usize {
            self.cols = u16::MAX as usize;
        }
        self.aspect = if self.aspect.is_finite() && self.aspect > 0.0 {
            self.aspect.clamp(0.05, 4.0)
        } else {
            0.5
        };
        self.sub = self.sub.clamp(1, 4);
        self.gamma = if self.gamma.is_finite() && self.gamma > 0.0 {
            self.gamma.clamp(0.1, 4.0)
        } else {
            1.0
        };
        self.dither = if self.dither.is_finite() {
            self.dither.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }
}

/// Borrowed view of one converted frame.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    /// Output columns.
    pub cols: usize,
    /// Output rows.
    pub rows: usize,
    /// One glyph id per cell, row major, `cols * rows` bytes.
    pub cells: &'a [u8],
}

/// Reusable conversion engine.
pub struct Engine {
    cfg: Config,
    table: &'static GlyphTable,
    lut: Arc<Vec<u8>>,
    halfblock: [u8; 4],
    ramp: RampIds,
    gamma: [u8; 256],
    grid: Vec<u8>,
    bits: Vec<u8>,
    cells: Vec<u8>,
    text: String,
    text_dirty: bool,
    cols: usize,
    rows: usize,
    /// True once `set_source` was called explicitly: the grid is then derived
    /// from the video size, not from the (already downscaled) input frame.
    source_locked: bool,
    /// Source size the box cache was built for, `(w, h)`.
    box_src: (usize, usize),
    /// Per-grid-column source spans `[start, end)` for the current source width.
    box_x: Vec<(u32, u32)>,
    /// Per-grid-row source spans `[start, end)` for the current source height.
    box_y: Vec<(u32, u32)>,
    /// Reusable staging buffer for callers that write frames into engine memory
    /// (`frame_buffer` / `frame_gray_in_place`).
    frame_buf: Vec<u8>,
}

impl Engine {
    /// Build an engine. Structural candidate sets and lookup tables are shared
    /// process-wide, so constructing many engines is cheap.
    pub fn new(cfg: Config) -> Self {
        let cfg = cfg.sanitized();
        let table = table();
        let lut = lut_for(cfg.sub);
        let halfblock = [
            table.id(' ').unwrap_or(0),
            table.id('\u{2580}').unwrap_or(0),
            table.id('\u{2584}').unwrap_or(0),
            table.id('\u{2588}').unwrap_or(0),
        ];
        let ramp = match cfg.ramp.as_deref() {
            Some(custom) => RampIds::new(table, &custom.chars().collect::<Vec<_>>()),
            None => RampIds::sorted_by_ink(table),
        };
        let mut gamma = [0u8; 256];
        for (i, slot) in gamma.iter_mut().enumerate() {
            *slot = gamma_lookup(i, cfg.gamma);
        }

        Self {
            cfg,
            table,
            lut,
            halfblock,
            ramp,
            gamma,
            grid: Vec::new(),
            bits: Vec::new(),
            cells: Vec::new(),
            text: String::new(),
            text_dirty: true,
            cols: 0,
            rows: 0,
            source_locked: false,
            box_src: (0, 0),
            box_x: Vec::new(),
            box_y: Vec::new(),
            frame_buf: Vec::new(),
        }
    }

    /// Configuration in use (with clamped values).
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Replace the configuration, keeping the current grid dimensions.
    pub fn set_config(&mut self, f: impl FnOnce(&mut Config)) {
        let mut cfg = self.cfg.clone();
        f(&mut cfg);
        let cfg = cfg.sanitized();
        self.lut = lut_for(cfg.sub);
        self.ramp = match cfg.ramp.as_deref() {
            Some(custom) => RampIds::new(self.table, &custom.chars().collect::<Vec<_>>()),
            None => RampIds::sorted_by_ink(self.table),
        };
        for (i, slot) in self.gamma.iter_mut().enumerate() {
            *slot = gamma_lookup(i, cfg.gamma);
        }
        let recolumn = cfg.cols != self.cfg.cols || cfg.aspect != self.cfg.aspect;
        self.cfg = cfg;
        if recolumn {
            self.cols = 0;
            self.rows = 0;
            self.source_locked = false;
            self.box_src = (0, 0);
        }
        self.text_dirty = true;
    }

    /// Glyph table shared by all engines.
    pub fn glyphs(&self) -> &'static GlyphTable {
        self.table
    }

    /// Resolve a character to its glyph id, if the table has it.
    pub fn glyph_id(&self, c: char) -> Option<u8> {
        self.table.id(c)
    }

    /// Derive the cell grid from the source frame size.
    ///
    /// Call this once when the video size is known so the caller can size its
    /// output surface before the first frame arrives. Returns the row count.
    pub fn set_source(&mut self, src_w: usize, src_h: usize) -> usize {
        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        let cols = if self.cfg.cols == 0 {
            src_w
        } else {
            self.cfg.cols.min(src_w)
        };
        let rows = ((cols as f32) * (src_h as f32 / src_w as f32) * self.cfg.aspect)
            .round()
            .max(1.0) as usize;
        if cols != self.cols || rows != self.rows {
            self.cols = cols;
            self.rows = rows;
            self.text_dirty = true;
        }
        self.source_locked = true;
        rows
    }

    /// Convert one C-contiguous 8-bit grayscale frame.
    ///
    /// `stride` is the row length in bytes and must be at least `w`.
    pub fn frame_gray(&mut self, gray: &[u8], stride: usize, w: usize, h: usize) -> Frame<'_> {
        self.prepare(w, h);
        let stride = stride.max(w);
        self.downsample_gray(gray, stride, w, h);
        self.finish()
    }

    /// Convert one C-contiguous RGBA8 frame (alpha ignored).
    pub fn frame_rgba(&mut self, rgba: &[u8], w: usize, h: usize) -> Frame<'_> {
        self.prepare(w, h);
        self.downsample_rgba(rgba, w, h);
        self.finish()
    }

    /// Staging buffer a caller can fill directly, then pass to
    /// [`Engine::frame_gray_in_place`].
    ///
    /// Sized for the current grid: `w * h` bytes where `w`/`h` are the source
    /// dimensions of the last declared source.
    pub fn frame_buffer(&self) -> &[u8] {
        &self.frame_buf
    }

    /// Mutable staging buffer for [`Engine::frame_gray_in_place`].
    pub fn frame_buffer_mut(&mut self) -> &mut [u8] {
        &mut self.frame_buf
    }

    /// Grow the staging buffer so it can hold `len` bytes.
    ///
    /// Called by bindings before handing out a mutable view; growing the buffer
    /// may reallocate it, which is why the view must be re-acquired afterwards.
    pub fn reserve_frame_buffer(&mut self, len: usize) {
        if self.frame_buf.len() < len {
            self.frame_buf.resize(len, 0);
        }
    }

    /// Convert a grayscale frame already living in the staging buffer.
    ///
    /// Equivalent to [`Engine::frame_gray`], but the frame never leaves engine
    /// memory: the staging buffer is moved out of `self` for the duration of
    /// the downscale and moved back afterwards, so no copy is involved.
    pub fn frame_gray_from_staging(&mut self, stride: usize, w: usize, h: usize) -> Frame<'_> {
        self.prepare(w, h);
        let stride = stride.max(w);
        let buf = std::mem::take(&mut self.frame_buf);
        self.downsample_gray(&buf, stride, w, h);
        self.frame_buf = buf;
        self.finish()
    }

    /// Output text for the last frame, rows separated by `\n`.
    ///
    /// Built lazily: only call it when a text surface is actually needed.
    pub fn text(&mut self) -> &str {
        if self.text_dirty || self.text.is_empty() {
            let cols = self.cols.max(1);
            self.text.clear();
            self.text.reserve(self.cells.len() + self.rows);
            for row in self.cells.chunks(cols) {
                for &id in row {
                    self.text.push(self.table.char(id));
                }
                self.text.push('\n');
            }
            self.text_dirty = false;
        }
        &self.text
    }

    /// Glyph ids of the last frame.
    pub fn cells(&self) -> &[u8] {
        &self.cells
    }

    /// One glyph bitmap row (`u8`, least significant bit is the leftmost pixel).
    pub fn bitmap(&self, id: u8) -> [u8; 8] {
        self.table.bitmap(id)
    }

    /// Atlas of every glyph: `TABLE_GRID * TABLE_GRID` tiles of 8x8 pixels,
    /// one byte per pixel, row major.
    pub fn atlas(&self) -> &'static [u8] {
        self.table.atlas()
    }

    /// Current output columns.
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Current output rows.
    pub fn rows(&self) -> usize {
        self.rows
    }

    fn prepare(&mut self, w: usize, h: usize) {
        // When the video size was declared up front, keep that grid: `w`/`h`
        // here are the already-downscaled frame dimensions and re-deriving rows
        // from them would apply the aspect correction twice.
        let rows = if self.source_locked && self.rows > 0 && self.cfg.cols != 0 {
            self.rows
        } else {
            self.set_source(w, h)
        };
        let cols = self.cols.max(1);
        let (sh, sv) = self.subcells();
        let gw = (cols * sh).max(1);
        let gh = (rows * sv).max(1);
        // `resize` only allocates when the size changes; every element is
        // overwritten below, so clearing first would just be a wasted memset.
        if self.grid.len() != gw * gh {
            self.grid.resize(gw * gh, 0);
        }
        if self.bits.len() != gw * gh {
            self.bits.resize(gw * gh, 0);
        }
        if self.cells.len() != cols * rows {
            self.cells.resize(cols * rows, 0);
        }
        self.text_dirty = true;
    }

    /// Horizontal and vertical subcells per output cell.
    fn subcells(&self) -> (usize, usize) {
        match self.cfg.mode {
            Mode::Structural => (self.cfg.sub, self.cfg.sub),
            Mode::HalfBlock => (1, 2),
            Mode::Ramp => (1, 1),
        }
    }

    /// Build the per-cell source spans for `w x h`.
    ///
    /// Precomputing these matters: the naive version recomputes two integer
    /// divisions per cell, which dominates the loop for large frames and
    /// prevents the sum over each box from vectorising.
    fn build_boxes(&mut self, w: usize, h: usize) {
        let gw = self.grid_width();
        let gh = self.grid.len() / gw;
        self.box_src = (w, h);
        self.box_x.clear();
        self.box_x.reserve(gw);
        self.box_y.clear();
        self.box_y.reserve(gh);
        for gx in 0..gw {
            let x0 = gx * w / gw;
            let x1 = (((gx + 1) * w / gw).max(x0 + 1)).min(w);
            self.box_x.push((x0 as u32, x1 as u32));
        }
        for gy in 0..gh {
            let y0 = gy * h / gh;
            let y1 = (((gy + 1) * h / gh).max(y0 + 1)).min(h);
            self.box_y.push((y0 as u32, y1 as u32));
        }
    }

    fn downsample_gray(&mut self, gray: &[u8], stride: usize, w: usize, h: usize) {
        let gw = self.grid_width();
        let gh = self.grid.len() / gw;
        if self.box_src != (w, h) || self.box_x.len() != gw || self.box_y.len() != gh {
            self.build_boxes(w, h);
        }
        let xs = &self.box_x;
        let ys = &self.box_y;
        let gamma = &self.gamma;
        let invert = self.cfg.invert;
        let grid = &mut self.grid;
        for (gy, &(y0, y1)) in ys.iter().enumerate() {
            let y0 = y0 as usize;
            let y1 = y1 as usize;
            let out = &mut grid[gy * gw..gy * gw + gw];
            for (gx, out) in out.iter_mut().enumerate() {
                let (x0, x1) = xs[gx];
                let (x0, x1) = (x0 as usize, x1 as usize);
                let mut sum = 0u32;
                for y in y0..y1 {
                    let row = &gray[y * stride + x0..y * stride + x1];
                    // The inner loop is a plain byte sum, which LLVM turns into
                    // SIMD when the target supports it.
                    sum += row.iter().map(|&p| p as u32).sum::<u32>();
                }
                let n = ((x1 - x0) * (y1 - y0)).max(1) as u32;
                let avg = (sum / n) as usize;
                let v = gamma[avg.min(255)];
                *out = if invert { 255 - v } else { v };
            }
        }
    }

    fn downsample_rgba(&mut self, rgba: &[u8], w: usize, h: usize) {
        let gw = self.grid_width();
        let gh = self.grid.len() / gw;
        if self.box_src != (w, h) || self.box_x.len() != gw || self.box_y.len() != gh {
            self.build_boxes(w, h);
        }
        let xs = &self.box_x;
        let ys = &self.box_y;
        let gamma = &self.gamma;
        let invert = self.cfg.invert;
        let grid = &mut self.grid;
        for (gy, &(y0, y1)) in ys.iter().enumerate() {
            let y0 = y0 as usize;
            let y1 = y1 as usize;
            let out = &mut grid[gy * gw..gy * gw + gw];
            for (gx, out) in out.iter_mut().enumerate() {
                let (x0, x1) = xs[gx];
                let (x0, x1) = (x0 as usize, x1 as usize);
                let mut sum = 0u32;
                for y in y0..y1 {
                    let base = (y * w + x0) * 4;
                    let row = &rgba[base..base + (x1 - x0) * 4];
                    for px in row.chunks_exact(4) {
                        sum += gray::luma(px[0], px[1], px[2]) as u32;
                    }
                }
                let n = ((x1 - x0) * (y1 - y0)).max(1) as u32;
                let avg = (sum / n) as usize;
                let v = gamma[avg.min(255)];
                *out = if invert { 255 - v } else { v };
            }
        }
    }

    fn grid_width(&self) -> usize {
        (self.cols.max(1) * self.subcells().0).max(1)
    }

    fn finish(&mut self) -> Frame<'_> {
        let cols = self.cols.max(1);
        let rows = self.rows.max(1);
        match self.cfg.mode {
            Mode::Structural => self.write_structural(cols, rows),
            Mode::HalfBlock => self.write_halfblock(cols, rows),
            Mode::Ramp => self.write_ramp(cols, rows),
        }
        Frame {
            cols,
            rows,
            cells: &self.cells,
        }
    }

    fn write_structural(&mut self, cols: usize, rows: usize) {
        let sub = self.cfg.sub.clamp(1, 4);
        let levels = glyph::levels_for(sub) as u32;
        let step = 255 / (levels - 1);
        let gw = cols * sub;
        let grid = &self.grid;
        let bits = &mut self.bits;
        // Optional ordered dithering: shifts the quantisation threshold per cell
        // by at most one level, which removes banding without destroying shape.
        let spread = (step as f32 * self.cfg.dither).round() as i32;
        for cy in 0..rows {
            for cx in 0..cols {
                let t = bayer4(cx & 3, cy & 3) as i32;
                let offset = ((t * 2 - 15) * spread) / 15;
                for y in 0..sub {
                    let row = (cy * sub + y) * gw + cx * sub;
                    for x in 0..sub {
                        let v = grid[row + x] as i32 + offset;
                        let level = (v.clamp(0, 255) * (levels as i32 - 1) + 127) / 255;
                        bits[row + x] = level as u8;
                    }
                }
            }
        }
        let lut = &*self.lut;
        let cells = &mut self.cells;
        for cy in 0..rows {
            for cx in 0..cols {
                let mut index = 0usize;
                for yy in 0..sub {
                    let base = (cy * sub + yy) * gw + cx * sub;
                    for xx in 0..sub {
                        let k = yy * sub + xx;
                        index += (bits[base + xx] as usize) * (levels as usize).pow(k as u32);
                    }
                }
                cells[cy * cols + cx] = lut[index];
            }
        }
    }

    fn write_halfblock(&mut self, cols: usize, rows: usize) {
        let gw = cols;
        let grid = &self.grid;
        let [space, upper, lower, full] = self.halfblock;
        let cells = &mut self.cells;
        for cy in 0..rows {
            let top = cy * 2 * gw;
            let bottom = (cy * 2 + 1) * gw;
            for cx in 0..cols {
                let t = grid[top + cx] >= 128;
                let b = grid[bottom + cx] >= 128;
                cells[cy * cols + cx] = match (t, b) {
                    (false, false) => space,
                    (true, false) => upper,
                    (false, true) => lower,
                    (true, true) => full,
                };
            }
        }
    }

    fn write_ramp(&mut self, cols: usize, rows: usize) {
        let grid = &self.grid;
        let ids = self.ramp.ids();
        let last = ids.len().saturating_sub(1).max(1);
        let cells = &mut self.cells;
        for i in 0..cols * rows {
            let idx = (grid[i] as usize * last) / 255;
            cells[i] = ids[idx.min(last)];
        }
    }
}

fn gamma_lookup(i: usize, gamma: f32) -> u8 {
    ((i as f32 / 255.0).powf(gamma) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn table() -> &'static GlyphTable {
    static TABLE: OnceLock<GlyphTable> = OnceLock::new();
    TABLE.get_or_init(GlyphTable::build)
}

/// Lookup tables generated by `cargo run -p vid2ascii-core --bin gen-luts`.
///
/// Generated once and embedded so engine startup costs microseconds instead of
/// hundreds of milliseconds (the exhaustive `sub = 4` matcher is expensive).
mod embedded {
    pub static LUT1: &[u8] = include_bytes!("../luts/lut_1.bin");
    pub static LUT2: &[u8] = include_bytes!("../luts/lut_2.bin");
    pub static LUT3: &[u8] = include_bytes!("../luts/lut_3.bin");
    pub static LUT4: &[u8] = include_bytes!("../luts/lut_4.bin");
}

/// The embedded structural lookup table for `sub` subcells per cell edge.
pub fn lut(sub: usize) -> &'static [u8] {
    match sub.clamp(1, 4) {
        1 => embedded::LUT1,
        2 => embedded::LUT2,
        3 => embedded::LUT3,
        _ => embedded::LUT4,
    }
}

fn lut_for(sub: usize) -> Arc<Vec<u8>> {
    let raw: &'static [u8] = match sub {
        1 => embedded::LUT1,
        2 => embedded::LUT2,
        3 => embedded::LUT3,
        _ => embedded::LUT4,
    };
    Arc::new(raw.to_vec())
}

/// Build the structural lookup table for `sub` subcells per cell edge.
///
/// Exposed for the table generator and for tests that verify the embedded
/// tables are in sync with the matcher.
pub fn generate_lut(sub: usize) -> Vec<u8> {
    build_lut(table(), sub.clamp(1, 4))
}

/// Candidate glyph ids used by the structural matcher (block, box, ramp mix).
pub fn structural_glyph_ids() -> &'static [u8] {
    structural_candidates()
}
