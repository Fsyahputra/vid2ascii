//! WebAssembly bindings.
//!
//! The rendered surface is described as a grid of *glyph ids* (one byte per
//! cell) plus a static glyph atlas. The browser uploads the tiny cell grid and
//! draws the glyphs on the GPU, so a 4K canvas costs almost nothing and a frame
//! only crosses the JS/WASM boundary as `cols * rows` bytes.

use vid2ascii_core::{Config, Engine as Core, Mode, TABLE_GRID};
use wasm_bindgen::prelude::*;

/// Output mode selector.
#[wasm_bindgen]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// One character per cell from a luminance ramp.
    Ramp = 0,
    /// Unicode half blocks.
    HalfBlock = 1,
    /// Structural glyph matching (default).
    Structural = 2,
}

impl From<RenderMode> for Mode {
    fn from(m: RenderMode) -> Self {
        match m {
            RenderMode::Ramp => Mode::Ramp,
            RenderMode::HalfBlock => Mode::HalfBlock,
            RenderMode::Structural => Mode::Structural,
        }
    }
}

/// Read-only view of an engine's configuration.
///
/// Public fields become JS getters; there is no constructor, so the object is
/// only ever produced by [`Engine::config`].
#[wasm_bindgen]
pub struct ConfigView {
    pub cols: usize,
    pub sub: usize,
    pub aspect: f32,
    pub mode: u8,
    pub gamma: f32,
    pub dither: f32,
    pub invert: bool,
}

/// Conversion engine. Reuse one instance across frames.
#[wasm_bindgen]
pub struct Engine {
    inner: Core,
}

#[wasm_bindgen]
impl Engine {
    /// Create an engine.
    ///
    /// * `cols` - output columns (`0` = one column per source pixel)
    /// * `mode` - rendering mode
    /// * `sub` - subcells per cell edge for structural mode (1-4, default 2)
    /// * `aspect` - cell height/width ratio (0.5 for terminal cells, 1.0 for square)
    /// * `ramp` - optional custom ramp, dark to light
    #[wasm_bindgen(constructor)]
    pub fn new(
        cols: usize,
        mode: RenderMode,
        sub: usize,
        aspect: f32,
        ramp: Option<String>,
    ) -> Result<Engine, JsError> {
        if sub == 0 || sub > 4 {
            return Err(JsError::new("sub must be between 1 and 4"));
        }
        if !aspect.is_finite() || aspect <= 0.0 {
            return Err(JsError::new("aspect must be a positive number"));
        }
        let cfg = Config {
            cols,
            mode: mode.into(),
            sub,
            aspect,
            ramp,
            invert: false,
            gamma: 1.0,
            dither: 0.0,
        };
        Ok(Engine {
            inner: Core::new(cfg),
        })
    }

    /// Derive the cell grid from the source video size. Returns the row count.
    ///
    /// Call once before the first frame so the output surface can be sized.
    #[wasm_bindgen(js_name = setSource)]
    pub fn set_source(&mut self, src_w: usize, src_h: usize) -> usize {
        self.inner.set_source(src_w, src_h)
    }

    /// Convert a C-contiguous 8-bit grayscale frame.
    #[wasm_bindgen(js_name = frameGray)]
    pub fn frame_gray(&mut self, gray: &[u8], w: usize, h: usize, stride: usize) {
        self.inner.frame_gray(gray, stride, w, h);
    }

    /// Convert a C-contiguous RGBA8 frame.
    #[wasm_bindgen(js_name = frameRgba)]
    pub fn frame_rgba(&mut self, rgba: &[u8], w: usize, h: usize) {
        self.inner.frame_rgba(rgba, w, h);
    }

    /// Ensure the frame staging buffer holds at least `len` bytes.
    ///
    /// Call before [`Engine::frameBuffer`]: acquiring the view and then growing
    /// the buffer would leave the view pointing at freed WASM memory.
    #[wasm_bindgen(js_name = frameReserve)]
    pub fn frame_reserve(&mut self, len: usize) -> usize {
        self.inner.reserve_frame_buffer(len);
        self.inner.frame_buffer().len()
    }

    /// Zero-copy view of the frame staging buffer.
    ///
    /// Write a frame here, then call [`Engine::frameFromBuffer`]. This avoids
    /// wasm-bindgen copying the frame through the argument marshaller, which
    /// costs ~1 MB per 720p frame. A `VideoFrame.copyTo()` accepts this view
    /// directly, so a decoded frame can land in WASM memory with no copy at all.
    ///
    /// The view is invalidated if WASM memory grows; re-acquire it after
    /// `frameReserve`, `setSource` or `setCols`.
    #[wasm_bindgen(js_name = frameBuffer)]
    pub fn frame_buffer(&mut self) -> js_sys::Uint8Array {
        let len = self.inner.frame_buffer().len();
        let ptr = self.inner.frame_buffer_mut().as_mut_ptr();
        // SAFETY: `ptr` is owned by the engine, valid for `len` bytes, and not
        // reallocated between this call and the `frameFromBuffer` that consumes
        // it. JS is documented not to retain the view.
        unsafe { js_sys::Uint8Array::view_mut_raw(ptr, len) }
    }

    /// Convert a grayscale frame previously written into [`Engine::frameBuffer`].
    ///
    /// `stride` may exceed `w` when the source pads rows for alignment; the
    /// buffer must then hold `stride * h` bytes.
    #[wasm_bindgen(js_name = frameFromBuffer)]
    pub fn frame_from_buffer(&mut self, w: usize, h: usize, stride: usize) {
        self.inner.frame_gray_from_staging(stride, w, h);
    }

    /// Glyph ids of the last frame, `cols * rows` bytes.
    ///
    /// Zero-copy view into WASM memory: valid until the next call on this
    /// engine, and invalidated if WASM memory grows.
    #[wasm_bindgen(js_name = cells)]
    pub fn cells(&self) -> js_sys::Uint8Array {
        // SAFETY: the slice points at storage owned by the engine, which cannot
        // be resized while this view is alive. JS must not retain it.
        let slice = unsafe {
            std::slice::from_raw_parts(self.inner.cells().as_ptr(), self.inner.cells().len())
        };
        unsafe { js_sys::Uint8Array::view(slice) }
    }

    /// Static glyph atlas: `atlasSize()^2` pixels, one byte per pixel.
    #[wasm_bindgen(js_name = atlas)]
    pub fn atlas(&self) -> js_sys::Uint8Array {
        unsafe { js_sys::Uint8Array::view(self.inner.atlas()) }
    }

    /// Atlas pixels per side.
    #[wasm_bindgen(js_name = atlasSize)]
    pub fn atlas_size(&self) -> usize {
        TABLE_GRID * 8
    }

    /// Glyph tiles per atlas axis.
    #[wasm_bindgen(js_name = atlasGrid)]
    pub fn atlas_grid(&self) -> usize {
        TABLE_GRID
    }

    /// Text representation of the last frame (rows separated by `\n`).
    pub fn text(&mut self) -> String {
        self.inner.text().to_owned()
    }

    /// Subcells per cell edge (structural mode).
    pub fn sub(&self) -> usize {
        self.inner.config().sub
    }

    /// Output columns.
    pub fn cols(&self) -> usize {
        self.inner.cols()
    }

    /// Output rows.
    pub fn rows(&self) -> usize {
        self.inner.rows()
    }

    /// A snapshot of the current configuration, for UI synchronisation.
    #[wasm_bindgen(js_name = config)]
    pub fn config(&self) -> ConfigView {
        let cfg = self.inner.config();
        ConfigView {
            cols: cfg.cols,
            sub: cfg.sub,
            aspect: cfg.aspect,
            mode: cfg.mode as u8,
            gamma: cfg.gamma,
            dither: cfg.dither,
            invert: cfg.invert,
        }
    }

    /// The character for a glyph id.
    #[wasm_bindgen(js_name = glyphChar)]
    pub fn glyph_char(&self, id: u8) -> String {
        self.inner.glyphs().char(id).to_string()
    }

    /// Glyph id for a character, or `-1`.
    #[wasm_bindgen(js_name = glyphId)]
    pub fn glyph_id(&self, c: &str) -> i32 {
        c.chars()
            .next()
            .and_then(|c| self.inner.glyph_id(c))
            .map(|id| id as i32)
            .unwrap_or(-1)
    }

    /// Invert luminance on subsequent frames.
    #[wasm_bindgen(js_name = setInvert)]
    pub fn set_invert(&mut self, invert: bool) {
        self.inner.set_config(|c| c.invert = invert);
    }

    /// Set luminance gamma on subsequent frames (> 1 brightens midtones).
    #[wasm_bindgen(js_name = setGamma)]
    pub fn set_gamma(&mut self, gamma: f32) {
        if gamma.is_finite() && gamma > 0.0 {
            self.inner.set_config(|c| c.gamma = gamma);
        }
    }

    /// Set structural dither strength (`0.0` off, `1.0` full ordered dither).
    #[wasm_bindgen(js_name = setDither)]
    pub fn set_dither(&mut self, dither: f32) {
        if dither.is_finite() {
            self.inner.set_config(|c| c.dither = dither);
        }
    }

    /// Change the column count at runtime (grid is rebuilt on the next frame).
    #[wasm_bindgen(js_name = setCols)]
    pub fn set_cols(&mut self, cols: usize) {
        self.inner.set_config(|c| c.cols = cols);
    }

    /// Change the cell aspect ratio at runtime.
    #[wasm_bindgen(js_name = setAspect)]
    pub fn set_aspect(&mut self, aspect: f32) {
        if aspect.is_finite() && aspect > 0.0 {
            self.inner.set_config(|c| c.aspect = aspect);
        }
    }
}
