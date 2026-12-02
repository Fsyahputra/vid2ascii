//! Ordering dithering.
//!
//! A 4x4 Bayer matrix is used instead of error diffusion: the pattern is
//! frame-independent, so video does not shimmer or "boil" between frames, and
//! it costs a single table lookup per subcell.

/// Sparse Bayer threshold for coordinate `(x, y)` in `0..=15`.
#[inline]
pub const fn bayer4(x: usize, y: usize) -> u8 {
    const M: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    M[y & 3][x & 3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_full_range() {
        let mut seen = [false; 16];
        for y in 0..4 {
            for x in 0..4 {
                seen[bayer4(x, y) as usize] = true;
            }
        }
        assert!(seen.iter().all(|&s| s));
    }
}
