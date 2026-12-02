//! Luminance math and downsampling helpers.

/// BT.601 luma weights in 8.8 fixed point.
pub const LUMA_R: u32 = 77;
pub const LUMA_G: u32 = 150;
pub const LUMA_B: u32 = 29;

/// Perceptual luminance of an 8-bit RGB triplet.
#[inline]
pub fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * LUMA_R + g as u32 * LUMA_G + b as u32 * LUMA_B) >> 8) as u8
}
