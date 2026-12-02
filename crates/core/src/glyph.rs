//! Glyph table, candidate selection and the structural lookup table.

use font8x8::{UnicodeFonts, BASIC_FONTS, BLOCK_FONTS, BOX_FONTS};
use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// Glyph tiles per atlas axis. The atlas holds 256 glyphs.
pub const TABLE_GRID: usize = 16;

/// Default dark-to-light ramp (invalid characters are dropped automatically).
pub const DEFAULT_RAMP: &str =
    " .'`^\",:;Il!i~+_-?][}{1)(|\\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$";

/// Error returned when a configuration cannot produce a usable table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The ramp contained no usable glyph.
    EmptyRamp,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRamp => write!(f, "ramp has no usable glyph for the font"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Immutable glyph table: characters, 8x8 bitmaps and a packed atlas.
pub struct GlyphTable {
    chars: Vec<char>,
    bitmaps: Vec<[u8; 8]>,
    index: HashMap<char, u8>,
    atlas: Vec<u8>,
}

/// Characters offered to the structural matcher, in preference order.
const STRUCTURAL_CHARS: &str = concat!(
    " \u{2580}\u{2584}\u{2588}",
    "\u{2596}\u{2597}\u{2598}\u{2599}\u{259A}\u{259B}\u{259C}\u{259D}\u{259E}\u{259F}",
    "\u{2591}\u{2592}\u{2593}",
    "\u{2500}\u{2502}\u{2571}\u{2572}\u{2573}",
    ".:-=+*#%@/\\|()[]{}<>'`,;!?\"_~^$&",
);

impl GlyphTable {
    pub(crate) fn build() -> Self {
        let mut chars = Vec::with_capacity(256);
        let mut bitmaps = Vec::with_capacity(256);
        let mut index = HashMap::with_capacity(256);

        let mut push = |c: char| {
            if chars.len() >= 256 || index.contains_key(&c) {
                return;
            }
            if let Some(bits) = lookup(c) {
                index.insert(c, chars.len() as u8);
                chars.push(c);
                bitmaps.push(bits);
            }
        };

        for c in ' '..='~' {
            push(c);
        }
        for cp in 0x2500u32..=0x257F {
            if let Some(c) = char::from_u32(cp) {
                push(c);
            }
        }
        for cp in 0x2580u32..=0x259F {
            if let Some(c) = char::from_u32(cp) {
                push(c);
            }
        }

        let mut atlas = vec![0u8; TABLE_GRID * 8 * TABLE_GRID * 8];
        let stride = TABLE_GRID * 8;
        for (i, bits) in bitmaps.iter().enumerate() {
            let ox = (i % TABLE_GRID) * 8;
            let oy = (i / TABLE_GRID) * 8;
            for row in 0..8 {
                for col in 0..8 {
                    if (bits[row] >> col) & 1 == 1 {
                        atlas[(oy + row) * stride + ox + col] = 255;
                    }
                }
            }
        }

        Self {
            chars,
            bitmaps,
            index,
            atlas,
        }
    }

    /// Number of glyphs in the table.
    pub fn len(&self) -> usize {
        self.chars.len()
    }

    /// True when the table is empty (never happens with the built-in font).
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// Character for a glyph id. Unknown ids render as a space.
    pub fn char(&self, id: u8) -> char {
        self.chars.get(id as usize).copied().unwrap_or(' ')
    }

    /// Glyph id for a character, if present.
    pub fn id(&self, c: char) -> Option<u8> {
        self.index.get(&c).copied()
    }

    /// 8x8 bitmap, least significant bit is the leftmost pixel.
    pub fn bitmap(&self, id: u8) -> [u8; 8] {
        self.bitmaps.get(id as usize).copied().unwrap_or([0u8; 8])
    }

    /// All characters, indexed by glyph id.
    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    /// Packed atlas: 256 tiles of 8x8, one byte per pixel, `TABLE_GRID * 8`
    /// pixels per side.
    pub fn atlas(&self) -> &[u8] {
        &self.atlas
    }
}

fn lookup(c: char) -> Option<[u8; 8]> {
    BLOCK_FONTS
        .get(c)
        .or_else(|| BOX_FONTS.get(c))
        .or_else(|| BASIC_FONTS.get(c))
}

/// Candidate glyph ids for the structural matcher (block/box/ramp mix).
pub(crate) fn structural_candidates() -> &'static [u8] {
    static IDS: OnceLock<Vec<u8>> = OnceLock::new();
    IDS.get_or_init(|| {
        let table = super::table();
        let mut ids = Vec::new();
        for c in STRUCTURAL_CHARS.chars() {
            if let Some(id) = table.id(c) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    })
}

/// Levels per subcell: 4 for coarse grids (16 bit index space), 2 for fine
/// grids (keeps the lookup table at 64 KiB).
pub(crate) const fn levels_for(sub: usize) -> usize {
    if sub <= 2 {
        4
    } else {
        2
    }
}

/// Ink coverage of each subcell of a glyph, `0..=255`.
fn coverage(bits: &[u8; 8], sub: usize) -> Vec<u8> {
    let step = 8 / sub.max(1);
    let mut out = Vec::with_capacity(sub * sub);
    for sy in 0..sub {
        for sx in 0..sub {
            let mut ink = 0u32;
            let mut total = 0u32;
            for row in &bits[sy * step..(sy + 1) * step] {
                for x in (sx * step)..((sx + 1) * step) {
                    ink += ((row >> x) & 1) as u32;
                    total += 1;
                }
            }
            out.push((ink * 255 / total.max(1)) as u8);
        }
    }
    out
}

struct Leveled {
    id: u8,
    cov: Vec<u8>,
    ink: u32,
}

/// Build the quantised-coverage -> glyph lookup table.
///
/// Each subcell is quantised to [`levels_for`] levels; the resulting index is
/// matched against every candidate's per-subcell ink coverage (L1 distance), so
/// glyph shape *and* tone are preserved. Ties fall back to higher ink, which
/// keeps flat bright areas from turning into sparse textures.
pub(crate) fn build_lut(table: &GlyphTable, sub: usize) -> Vec<u8> {
    let sub = sub.clamp(1, 4);
    let levels = levels_for(sub);
    let n = sub * sub;
    let entries = levels.pow(n as u32);
    let step = (255 / (levels - 1)) as u32;

    let mut candidates: Vec<Leveled> = Vec::new();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for &id in structural_candidates() {
        let bits = table.bitmap(id);
        let cov = coverage(&bits, sub);
        if seen.contains(&cov) {
            continue;
        }
        seen.push(cov.clone());
        let ink: u32 = bits.iter().map(|b| b.count_ones()).sum();
        candidates.push(Leveled { id, cov, ink });
    }

    // Guarantee the tonal extremes: blank and solid.
    for (primary, fallback) in [(' ', ' '), ('\u{2588}', '#')] {
        let id = match table.id(primary).or_else(|| table.id(fallback)) {
            Some(id) => id,
            None => continue,
        };
        let cov = coverage(&table.bitmap(id), sub);
        if !candidates.iter().any(|c| c.cov == cov) {
            let ink: u32 = table.bitmap(id).iter().map(|b| b.count_ones()).sum();
            candidates.push(Leveled { id, cov, ink });
        }
    }

    let mut lut = vec![0u8; entries];
    for index in 0..entries {
        let mut best = 0usize;
        let mut best_key = (u32::MAX, u32::MAX);
        for (i, cand) in candidates.iter().enumerate() {
            let mut dist = 0u32;
            for (k, &cov) in cand.cov.iter().enumerate() {
                let level = ((index / levels.pow(k as u32)) % levels) as u32;
                let target = level * step;
                dist += target.abs_diff(cov as u32);
            }
            // Prefer a smaller distance; among equals prefer more ink.
            let key = (dist, u32::MAX - cand.ink);
            if key < best_key {
                best_key = key;
                best = i;
            }
        }
        lut[index] = candidates[best].id;
    }
    lut
}

/// Glyph ids for the luminance ramp, precomputed once per engine.
pub(crate) struct RampIds {
    ids: Vec<u8>,
}

impl RampIds {
    /// Default ramp: printable ASCII ordered by ink coverage, so apparent
    /// brightness grows monotonically with the input tone.
    pub(crate) fn sorted_by_ink(table: &GlyphTable) -> Self {
        Self {
            ids: default_ramp(table),
        }
    }

    pub(crate) fn new(table: &GlyphTable, chars: &[char]) -> Self {
        let mut ids: Vec<u8> = Vec::with_capacity(chars.len());
        for &c in chars {
            if let Some(id) = table.id(c) {
                if ids.last() != Some(&id) {
                    ids.push(id);
                }
            }
        }
        if ids.is_empty() {
            ids = default_ramp(table);
        }
        Self { ids }
    }

    pub(crate) fn ids(&self) -> &[u8] {
        &self.ids
    }
}

fn default_ramp(table: &GlyphTable) -> Vec<u8> {
    // Sort printable ASCII by ink coverage; that is monotone in apparent tone.
    let mut scored: Vec<(u32, u8)> = (' '..='~')
        .filter_map(|c| {
            table.id(c).map(|id| {
                let ink: u32 = table.bitmap(id).iter().map(|b| b.count_ones()).sum();
                (ink, id)
            })
        })
        .collect();
    scored.sort_by_key(|&(ink, id)| (ink, id));

    let mut ramp = Vec::with_capacity(scored.len());
    for &(_, id) in &scored {
        if ramp.last() != Some(&id) {
            ramp.push(id);
        }
    }

    // Resample evenly so the darkest and lightest glyphs are always present.
    const TARGET: usize = 70;
    if ramp.len() > TARGET {
        let step = (ramp.len() - 1) as f32 / (TARGET - 1) as f32;
        let mut out = Vec::with_capacity(TARGET);
        for i in 0..TARGET {
            let idx = (i as f32 * step).round() as usize;
            let id = ramp[idx.min(ramp.len() - 1)];
            if out.last() != Some(&id) {
                out.push(id);
            }
        }
        ramp = out;
    }
    ramp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_extremes() {
        let t = super::super::table();
        assert!(t.id(' ').is_some());
        assert!(t.id('\u{2588}').is_some());
        assert!(t.id('\u{2580}').is_some());
        assert!(t.len() > 200);
    }

    #[test]
    fn atlas_matches_bitmaps() {
        let t = super::super::table();
        let stride = TABLE_GRID * 8;
        for id in 0..t.len() as u8 {
            let bits = t.bitmap(id);
            let ox = (id as usize % TABLE_GRID) * 8;
            let oy = (id as usize / TABLE_GRID) * 8;
            for row in 0..8 {
                for col in 0..8 {
                    let expected = if (bits[row] >> col) & 1 == 1 { 255 } else { 0 };
                    assert_eq!(t.atlas()[(oy + row) * stride + ox + col], expected);
                }
            }
        }
    }

    #[test]
    fn tonal_extremes_are_exact() {
        let t = super::super::table();
        for sub in [1usize, 2, 3, 4] {
            let lut = build_lut(t, sub);
            assert_eq!(t.char(lut[0]), ' ', "sub={sub} darkest entry");
            assert_eq!(
                t.char(lut[lut.len() - 1]),
                '\u{2588}',
                "sub={sub} brightest entry"
            );
        }
    }

    #[test]
    fn ink_grows_with_quantised_brightness() {
        let t = super::super::table();
        let ink = |id: u8| -> u32 { t.bitmap(id).iter().map(|b| b.count_ones()).sum() };
        for sub in [2usize, 4] {
            let levels = levels_for(sub);
            let n = (sub * sub) as u32;
            let lut = build_lut(t, sub);
            // Compare the lowest and highest uniform-tone entries.
            let low = lut[0];
            let high = lut[levels.pow(n) - 1];
            assert!(
                ink(high) > ink(low) + 8,
                "sub={sub}: brightest entry must carry far more ink than the darkest"
            );
        }
    }

    #[test]
    fn every_level_produces_a_glyph() {
        let t = super::super::table();
        for sub in [1usize, 2, 3, 4] {
            let levels = levels_for(sub);
            let n = sub * sub;
            let lut = build_lut(t, sub);
            assert_eq!(lut.len(), levels.pow(n as u32));
        }
    }

    #[test]
    fn ramp_is_dark_to_light() {
        let t = super::super::table();
        let ramp = default_ramp(t);
        assert!(ramp.len() > 30);
        let ink = |id: u8| -> u32 { t.bitmap(id).iter().map(|b| b.count_ones()).sum() };
        assert!(ink(ramp[0]) <= ink(ramp[1]));
        assert!(ink(ramp[ramp.len() - 1]) > 20);
    }
}
