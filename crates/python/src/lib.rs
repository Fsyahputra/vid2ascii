//! Python bindings (thin layer on top of `vid2ascii-core`).
//!
//! Frames are accepted from any object that supports the buffer protocol with
//! 8-bit elements: `bytes`, `bytearray`, `memoryview`, `array.array`, NumPy
//! arrays, and so on. Colour conversion and resizing belong upstream.

use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyString};
use vid2ascii_core::{Config, Engine as Core, Mode};

/// Rendering mode.
///
/// Accepts the enum members, their integer values, or their names, so callers
/// can write `mode="structural"` as well as `mode=RenderMode.Structural`.
#[pyclass(module = "vid2ascii", eq, eq_int, rename_all = "SCREAMING_SNAKE_CASE")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Ramp = 0,
    HalfBlock = 1,
    Structural = 2,
}

/// Extract a `RenderMode` from a Python object.
///
/// PyO3 does not implement `FromPyObject` for `#[pyclass]` enums, so this lets
/// `mode` be passed positionally as the enum member, its integer value or its
/// name anywhere a normal argument would be accepted.
impl<'a, 'py> FromPyObject<'a, 'py> for RenderMode {
    type Error = PyErr;

    fn extract(obj: Borrowed<'a, 'py, PyAny>) -> PyResult<Self> {
        let obj = obj.to_owned();
        if obj.is_instance_of::<RenderMode>() {
            let value = obj.extract::<PyRef<'_, RenderMode>>()?;
            return Ok(*value);
        }
        if let Ok(i) = obj.extract::<i64>() {
            return match i {
                0 => Ok(RenderMode::Ramp),
                1 => Ok(RenderMode::HalfBlock),
                2 => Ok(RenderMode::Structural),
                other => Err(PyValueError::new_err(format!(
                    "mode must be 0 (ramp), 1 (halfblock) or 2 (structural), got {other}"
                ))),
            };
        }
        if let Ok(name) = obj.extract::<String>() {
            return match name.to_ascii_lowercase().as_str() {
                "ramp" => Ok(RenderMode::Ramp),
                "halfblock" | "half-block" | "half_block" => Ok(RenderMode::HalfBlock),
                "structural" => Ok(RenderMode::Structural),
                other => Err(PyValueError::new_err(format!(
                    "unknown mode {other:?} (use ramp, halfblock or structural)"
                ))),
            };
        }
        Err(PyValueError::new_err(
            "mode must be a RenderMode, an int or a string",
        ))
    }
}

/// Parse a mode argument: `RenderMode`, an int, or a name.
impl From<RenderMode> for Mode {
    fn from(m: RenderMode) -> Self {
        match m {
            RenderMode::Ramp => Mode::Ramp,
            RenderMode::HalfBlock => Mode::HalfBlock,
            RenderMode::Structural => Mode::Structural,
        }
    }
}

fn build(
    cols: usize,
    mode: RenderMode,
    sub: usize,
    aspect: f32,
    ramp: Option<String>,
    invert: bool,
    gamma: f32,
) -> PyResult<Core> {
    if sub == 0 || sub > 4 {
        return Err(PyValueError::new_err("sub must be between 1 and 4"));
    }
    if !aspect.is_finite() || aspect <= 0.0 {
        return Err(PyValueError::new_err("aspect must be a positive number"));
    }
    Ok(Core::new(Config {
        cols,
        mode: mode.into(),
        sub,
        aspect,
        ramp,
        invert,
        gamma,
        dither: 0.0,
    }))
}

/// Reusable converter. Create once, call :meth:`convert` per frame.
#[pyclass(module = "vid2ascii")]
pub struct Converter {
    inner: Core,
}

/// Resolve frame dimensions from an explicit size or the buffer shape.
fn resolve_dims(
    buf: &PyBuffer<u8>,
    width: Option<usize>,
    height: Option<usize>,
    stride: Option<usize>,
) -> PyResult<(usize, usize, usize)> {
    let (w, h) = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        _ => match buf.shape() {
            [h, w] => (*w, *h),
            _ => {
                return Err(PyValueError::new_err(
                    "expected a 2D buffer, or pass width= and height=",
                ))
            }
        },
    };
    if w == 0 || h == 0 {
        return Err(PyValueError::new_err("width and height must be positive"));
    }
    let stride = stride.unwrap_or(w).max(w);
    if buf.item_count() < stride * h {
        return Err(PyValueError::new_err(format!(
            "buffer too small: got {} bytes, need at least {}",
            buf.item_count(),
            stride * h
        )));
    }
    Ok((w, h, stride))
}

/// Run conversion on a raw slice.
fn convert_slice(engine: &mut Core, gray: &[u8], w: usize, h: usize, stride: usize) -> String {
    let _ = engine.frame_gray(gray, stride, w, h);
    engine.text().to_owned()
}

#[pymethods]
impl Converter {
    #[new]
    #[pyo3(signature = (cols=120, mode=None, sub=2, aspect=0.5, ramp=None, invert=false, gamma=1.0))]
    fn new(
        cols: usize,
        mode: Option<&Bound<'_, PyAny>>,
        sub: usize,
        aspect: f32,
        ramp: Option<String>,
        invert: bool,
        gamma: f32,
    ) -> PyResult<Self> {
        let mode = match mode {
            Some(m) => m.extract::<RenderMode>()?,
            None => RenderMode::Structural,
        };
        Ok(Self {
            inner: build(cols, mode, sub, aspect, ramp, invert, gamma)?,
        })
    }

    /// Declare the source size and return the resulting row count.
    fn set_source(&mut self, src_w: usize, src_h: usize) -> usize {
        self.inner.set_source(src_w, src_h)
    }

    /// Convert a grayscale frame.
    ///
    /// ``frame`` must expose an 8-bit buffer. For a 2D buffer the shape is used
    /// directly; for a flat buffer pass ``width`` and ``height``.
    #[pyo3(signature = (frame, width=None, height=None, stride=None))]
    fn convert<'py>(
        &mut self,
        py: Python<'py>,
        frame: &Bound<'py, PyAny>,
        width: Option<usize>,
        height: Option<usize>,
        stride: Option<usize>,
    ) -> PyResult<Bound<'py, PyAny>> {
        // Plain Python sequences (a list of rows of ints) are not buffers, but
        // they are a natural way to hand over a frame, so accept them too.
        if PyBuffer::<u8>::get(frame).is_err() {
            if let Ok(flat) = frame.extract::<Vec<u8>>() {
                let (w, h) = match (width, height) {
                    (Some(w), Some(h)) => (w, h),
                    _ => {
                        return Err(PyValueError::new_err(
                            "a flat sequence needs width= and height=",
                        ))
                    }
                };
                let stride = stride.unwrap_or(w).max(w);
                if flat.len() < stride * h {
                    return Err(PyValueError::new_err(format!(
                        "sequence too short: got {} bytes, need at least {}",
                        flat.len(),
                        stride * h
                    )));
                }
                // The caller's buffer is a private copy here, and the engine is
                // borrowed mutably, so the GIL can be released for the whole
                // conversion: other Python threads keep running.
                let text = py.detach(|| convert_slice(&mut self.inner, &flat, w, h, stride));
                return Ok(PyString::new(py, &text).into_any());
            }
            // Nested rows: flatten to bytes.
            if let Ok(rows) = frame.extract::<Vec<Vec<u8>>>() {
                let h = rows.len();
                let w = rows.iter().map(|r| r.len()).min().unwrap_or(0);
                if w == 0 || h == 0 {
                    return Err(PyValueError::new_err("frame cannot be empty"));
                }
                if rows.iter().any(|r| r.len() != w) {
                    return Err(PyValueError::new_err(
                        "all rows of a 2-D frame must have the same length",
                    ));
                }
                // Respect an explicit size (rows may be padded), else the shape.
                let (w, h) = match (width, height) {
                    (Some(w2), Some(h2)) if w2 <= w && h2 <= h => (w2, h2),
                    _ => (w, h),
                };
                let flat: Vec<u8> = rows
                    .iter()
                    .take(h)
                    .flat_map(|r| r[..w].iter().copied())
                    .collect();
                let text = py.detach(|| convert_slice(&mut self.inner, &flat, w, h, w));
                return Ok(PyString::new(py, &text).into_any());
            }
            return Err(PyValueError::new_err(
                "frame must expose an 8-bit buffer (bytes, bytearray, memoryview, \
                 array.array, NumPy array) or be a sequence of rows",
            ));
        }
        let buf = PyBuffer::<u8>::get(frame)?;
        if buf.item_size() != 1 {
            return Err(PyValueError::new_err(
                "frame must have 1-byte elements (8-bit grayscale)",
            ));
        }
        let (w, h, stride) = resolve_dims(&buf, width, height, stride)?;
        let ptr = buf
            .as_slice_ptr()
            .ok_or_else(|| PyValueError::new_err("frame must be C-contiguous; copy it first"))?;
        // SAFETY: the buffer is held alive by `buf` for the whole call and the
        // slice never outlives it.
        let gray =
            unsafe { std::slice::from_raw_parts(ptr.as_ptr() as *const u8, buf.item_count()) };
        // `gray` points into a Python object, which stays alive because `buf`
        // borrows it for this call, so releasing the GIL is safe.
        let text = py.detach(|| convert_slice(&mut self.inner, gray, w, h, stride));
        Ok(PyString::new(py, &text).into_any())
    }

    /// Convert an RGB/RGBA frame. Colour conversion happens in Rust.
    ///
    /// ``channels`` must be 3 or 4.
    #[pyo3(signature = (frame, channels, width=None, height=None))]
    fn convert_rgb<'py>(
        &mut self,
        py: Python<'py>,
        frame: &Bound<'py, PyAny>,
        channels: usize,
        width: Option<usize>,
        height: Option<usize>,
    ) -> PyResult<Bound<'py, PyAny>> {
        if channels != 3 && channels != 4 {
            return Err(PyValueError::new_err("channels must be 3 or 4"));
        }
        let buf = PyBuffer::<u8>::get(frame)?;
        if buf.item_size() != 1 {
            return Err(PyValueError::new_err("frame must have 1-byte elements"));
        }
        let (w, h) = match (width, height) {
            (Some(w), Some(h)) => (w, h),
            _ => match buf.shape() {
                [h, w, c] if *c == channels => (*w, *h),
                [h, w] if channels == 3 => (*w, *h),
                _ => {
                    return Err(PyValueError::new_err(
                        "expected a (h, w, channels) buffer, or pass width= and height=",
                    ))
                }
            },
        };
        if buf.item_count() < w * h * channels {
            return Err(PyValueError::new_err("buffer too small for the given size"));
        }
        let ptr = buf
            .as_slice_ptr()
            .ok_or_else(|| PyValueError::new_err("frame must be C-contiguous; copy it first"))?;
        // SAFETY: as above; buffer stays alive for the call.
        let raw =
            unsafe { std::slice::from_raw_parts(ptr.as_ptr() as *const u8, buf.item_count()) };
        let text = if channels == 4 {
            py.detach(|| {
                let _ = self.inner.frame_rgba(raw, w, h);
                self.inner.text().to_owned()
            })
        } else {
            let mut rgba = Vec::with_capacity(w * h * 4);
            for px in raw[..w * h * 3].chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            py.detach(|| {
                let _ = self.inner.frame_rgba(&rgba, w, h);
                self.inner.text().to_owned()
            })
        };
        Ok(PyString::new(py, &text).into_any())
    }

    /// Glyph ids of the last frame as `bytes` (`cols * rows` bytes).
    fn cells<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.inner.cells())
    }

    /// Text of the last frame.
    fn text(&mut self) -> String {
        self.inner.text().to_owned()
    }

    /// Current output column count.
    #[getter]
    fn cols(&self) -> usize {
        self.inner.cols()
    }

    /// Current output row count.
    #[getter]
    fn rows(&self) -> usize {
        self.inner.rows()
    }

    /// Number of columns requested (0 means auto).
    #[getter]
    fn requested_cols(&self) -> usize {
        self.inner.config().cols
    }

    /// Subcells per cell edge (structural mode).
    #[getter]
    fn sub(&self) -> usize {
        self.inner.config().sub
    }

    #[setter]
    fn set_sub(&mut self, sub: usize) {
        if (1..=4).contains(&sub) {
            self.inner.set_config(|c| c.sub = sub);
        }
    }

    /// Render mode.
    #[getter]
    fn mode(&self) -> RenderMode {
        match self.inner.config().mode {
            Mode::Ramp => RenderMode::Ramp,
            Mode::HalfBlock => RenderMode::HalfBlock,
            Mode::Structural => RenderMode::Structural,
        }
    }

    #[setter]
    fn set_mode(&mut self, mode: RenderMode) {
        self.inner.set_config(|c| c.mode = mode.into());
    }

    #[setter]
    fn set_cols(&mut self, cols: usize) {
        self.inner.set_config(|c| c.cols = cols);
    }

    #[getter]
    fn aspect(&self) -> f32 {
        self.inner.config().aspect
    }

    #[setter]
    fn set_aspect(&mut self, aspect: f32) {
        self.inner.set_config(|c| c.aspect = aspect);
    }

    #[getter]
    fn invert(&self) -> bool {
        self.inner.config().invert
    }

    #[setter]
    fn set_invert(&mut self, invert: bool) {
        self.inner.set_config(|c| c.invert = invert);
    }

    #[getter]
    fn dither(&self) -> f32 {
        self.inner.config().dither
    }

    #[setter]
    fn set_dither(&mut self, dither: f32) {
        self.inner.set_config(|c| c.dither = dither);
    }

    #[getter]
    fn gamma(&self) -> f32 {
        self.inner.config().gamma
    }

    #[setter]
    fn set_gamma(&mut self, gamma: f32) {
        if gamma.is_finite() && gamma > 0.0 {
            self.inner.set_config(|c| c.gamma = gamma);
        }
    }

    /// Static glyph atlas (256 tiles of 8x8, one byte per pixel).
    fn atlas<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.inner.atlas())
    }

    /// Atlas tiles per axis.
    #[getter]
    fn atlas_grid(&self) -> usize {
        vid2ascii_core::TABLE_GRID
    }

    /// The character for a glyph id.
    fn glyph_char(&self, id: u8) -> String {
        self.inner.glyphs().char(id).to_string()
    }

    /// Glyph id for a character, or ``-1``.
    fn glyph_id(&self, c: &str) -> i32 {
        c.chars()
            .next()
            .and_then(|c| self.inner.glyph_id(c))
            .map(|id| id as i32)
            .unwrap_or(-1)
    }

    fn __repr__(&self) -> String {
        format!(
            "Converter(cols={}, rows={}, mode={:?})",
            self.inner.cols(),
            self.inner.rows(),
            self.inner.config().mode
        )
    }
}

/// One-shot conversion helper.
#[pyfunction]
#[pyo3(signature = (frame, cols=120, mode=None, sub=2, aspect=0.5, ramp=None, width=None, height=None, stride=None))]
#[allow(clippy::too_many_arguments)]
fn to_ascii(
    py: Python<'_>,
    frame: &Bound<'_, PyAny>,
    cols: usize,
    mode: Option<&Bound<'_, PyAny>>,
    sub: usize,
    aspect: f32,
    ramp: Option<String>,
    width: Option<usize>,
    height: Option<usize>,
    stride: Option<usize>,
) -> PyResult<String> {
    let mut conv = Converter::new(cols, mode, sub, aspect, ramp, false, 1.0)?;
    conv.convert(py, frame, width, height, stride)?
        .extract::<String>()
}

#[pymodule]
fn _vid2ascii(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Converter>()?;
    m.add_class::<RenderMode>()?;
    m.add_function(wrap_pyfunction!(to_ascii, m)?)?;
    m.add("ATLAS_GRID", vid2ascii_core::TABLE_GRID)?;
    m.add("DEFAULT_RAMP", vid2ascii_core::DEFAULT_RAMP)?;
    Ok(())
}
