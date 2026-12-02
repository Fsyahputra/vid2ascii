//! Behavioural tests for the public engine API.

use vid2ascii_core::{Config, Engine, Mode};

fn engine(cols: usize, mode: Mode) -> Engine {
    Engine::new(Config {
        cols,
        mode,
        ..Default::default()
    })
}

fn ramp(len: usize, value: u8) -> Vec<u8> {
    vec![value; len]
}

#[test]
fn set_source_derives_rows_from_aspect() {
    let mut e = Engine::new(Config {
        cols: 100,
        aspect: 0.5,
        ..Default::default()
    });
    assert_eq!(e.set_source(1920, 1080), 28); // 100 * 1080/1920 * 0.5 = 28.1
    assert_eq!(e.cols(), 100);

    let mut square = Engine::new(Config {
        cols: 100,
        aspect: 1.0,
        ..Default::default()
    });
    assert_eq!(square.set_source(1920, 1080), 56);
}

#[test]
fn cols_never_exceed_source_width() {
    let mut e = engine(500, Mode::Ramp);
    e.set_source(64, 64);
    assert_eq!(e.cols(), 64);
}

#[test]
fn auto_cols_follow_source_width() {
    let mut e = Engine::new(Config {
        cols: 0,
        mode: Mode::Ramp,
        ..Default::default()
    });
    let rows = e.set_source(80, 40);
    assert_eq!(e.cols(), 80);
    assert_eq!(rows, 20);
}

#[test]
fn frame_has_the_expected_cell_count() {
    let mut e = engine(40, Mode::Structural);
    let frame = e.frame_gray(&ramp(640 * 480, 128), 640, 640, 480);
    assert_eq!(frame.cols, 40);
    assert_eq!(frame.rows, 15);
    assert_eq!(frame.cells.len(), 40 * 15);
}

#[test]
fn pure_black_and_white_hit_the_extremes() {
    let mut e = engine(16, Mode::Structural);
    let table = e.glyphs();
    let white = e.frame_gray(&ramp(64 * 64, 255), 64, 64, 64);
    assert!(
        white.cells.iter().all(|&id| table.char(id) != ' '),
        "white frame must not contain spaces"
    );
    let black = e.frame_gray(&ramp(64 * 64, 0), 64, 64, 64);
    assert!(
        black.cells.iter().all(|&id| table.char(id) == ' '),
        "black frame must be blank"
    );
}

#[test]
fn stride_is_respected() {
    let mut packed = engine(8, Mode::Ramp);
    let mut padded = engine(8, Mode::Ramp);
    let w = 64;
    let h = 32;
    let base = ramp(w * h, 200);
    let mut with_padding = Vec::new();
    for y in 0..h {
        with_padding.extend_from_slice(&base[y * w..(y + 1) * w]);
        with_padding.extend_from_slice(&[0u8; 13]); // junk padding
    }
    let a = packed.frame_gray(&base, w, w, h).cells.to_vec();
    let b = padded
        .frame_gray(&with_padding, w + 13, w, h)
        .cells
        .to_vec();
    assert_eq!(a, b);
}

#[test]
fn reuse_produces_identical_results() {
    let mut e = engine(32, Mode::Structural);
    let frame = ramp(256 * 144, 90);
    let first = e.frame_gray(&frame, 256, 256, 144).cells.to_vec();
    for _ in 0..5 {
        let again = e.frame_gray(&frame, 256, 256, 144).cells.to_vec();
        assert_eq!(first, again);
    }
}

#[test]
fn modes_are_monotone_in_brightness() {
    for mode in [Mode::Ramp, Mode::HalfBlock, Mode::Structural] {
        let mut e = engine(24, mode);
        let mut last = 0usize;
        for step in 0..=255u16 {
            let v = step as u8;
            let cells = e.frame_gray(&ramp(96 * 96, v), 96, 96, 96).cells.to_vec();
            let table = e.glyphs();
            let ink: usize = cells
                .iter()
                .map(|&id| {
                    table
                        .bitmap(id)
                        .iter()
                        .map(|b| b.count_ones() as usize)
                        .sum::<usize>()
                })
                .sum();
            assert!(
                ink + 64 >= last,
                "{mode:?} ink dropped at {v}: {ink} < {last}"
            );
            last = ink;
        }
    }
}

#[test]
fn gradient_produces_multiple_glyphs() {
    // A horizontal tone ramp must resolve into several glyphs, not two.
    let (w, h) = (512, 64);
    let mut frame = vec![0u8; w * h];
    for (i, px) in frame.iter_mut().enumerate() {
        *px = (i % w) as u8;
    }
    let distinct = |sub: usize| -> usize {
        let mut e = Engine::new(Config {
            cols: 64,
            mode: Mode::Structural,
            sub,
            ..Default::default()
        });
        let cells = e.frame_gray(&frame, w, w, h).cells.to_vec();
        cells
            .iter()
            .copied()
            .collect::<std::collections::HashSet<u8>>()
            .len()
    };
    assert!(distinct(2) >= 4, "sub=2 should resolve several glyphs");
    assert!(distinct(1) >= 3, "sub=1 should still fade smoothly");

    // Ramp mode must produce many levels.
    let mut ramp_engine = Engine::new(Config {
        cols: 64,
        mode: Mode::Ramp,
        ..Default::default()
    });
    let cells = ramp_engine.frame_gray(&frame, w, w, h).cells.to_vec();
    let levels = cells
        .iter()
        .copied()
        .collect::<std::collections::HashSet<u8>>()
        .len();
    assert!(levels >= 8, "ramp should use many levels, got {levels}");
}

#[test]
fn invert_flips_luminance() {
    let config = |invert: bool| Config {
        cols: 12,
        mode: Mode::Ramp,
        invert,
        ..Default::default()
    };
    let mut normal = Engine::new(config(false));
    let mut inverted = Engine::new(config(true));
    let table = normal.glyphs();

    // Bright input minus inversion must look like dark input, and vice versa.
    let white = ramp(64 * 64, 255);
    let black = ramp(64 * 64, 0);
    let bright_inverted = inverted.frame_gray(&white, 64, 64, 64).cells.to_vec();
    let dark_normal = normal.frame_gray(&black, 64, 64, 64).cells.to_vec();
    assert_eq!(bright_inverted, dark_normal);

    let dark_inverted = inverted.frame_gray(&black, 64, 64, 64).cells.to_vec();
    let bright_normal = normal.frame_gray(&white, 64, 64, 64).cells.to_vec();
    assert_eq!(dark_inverted, bright_normal);

    // Mid grey must not produce the same glyphs either way.
    let grey = ramp(64 * 64, 200);
    let a = normal.frame_gray(&grey, 64, 64, 64).cells.to_vec();
    let b = inverted.frame_gray(&grey, 64, 64, 64).cells.to_vec();
    assert_ne!(a, b);
    let ink = |ids: &[u8]| -> usize {
        ids.iter()
            .map(|&id| {
                table
                    .bitmap(id)
                    .iter()
                    .map(|x| x.count_ones() as usize)
                    .sum::<usize>()
            })
            .sum()
    };
    assert!(ink(&b) < ink(&a) * 2, "inverted grey should not be lighter");
}

#[test]
fn set_config_rebuilds_grid() {
    let mut e = engine(20, Mode::Ramp);
    e.frame_gray(&ramp(160 * 90, 120), 160, 160, 90);
    assert_eq!(e.cols(), 20);
    e.set_config(|c| c.cols = 40);
    let frame = e.frame_gray(&ramp(160 * 90, 120), 160, 160, 90);
    assert_eq!(frame.cols, 40);
    assert_eq!(frame.rows, 11);
}

#[test]
fn glyph_table_is_shared_and_has_core_glyphs() {
    let a = engine(10, Mode::Ramp);
    let b = engine(20, Mode::Ramp);
    for c in [' ', 'A', '#', '\u{2588}', '\u{2580}', '\u{2592}'] {
        assert!(a.glyph_id(c).is_some(), "missing glyph {c:?}");
        assert_eq!(a.glyph_id(c), b.glyph_id(c));
    }
}

#[test]
fn atlas_dimensions_match_table() {
    let e = engine(10, Mode::Ramp);
    let grid = vid2ascii_core::TABLE_GRID;
    assert_eq!(e.atlas().len(), grid * 8 * grid * 8);
}

#[test]
fn tiny_frames_do_not_panic() {
    for (w, h) in [(1, 1), (1, 3), (3, 1), (2, 2)] {
        for mode in [Mode::Ramp, Mode::HalfBlock, Mode::Structural] {
            let mut e = engine(1, mode);
            let frame = e.frame_gray(&vec![64u8; w * h], w, w, h);
            assert!(!frame.cells.is_empty());
        }
    }
}

#[test]
fn extreme_configs_are_clamped() {
    let e = Engine::new(Config {
        cols: 999_999,
        sub: 99,
        aspect: -3.0,
        gamma: 0.0,
        ..Default::default()
    });
    assert_eq!(e.config().sub, 4);
    assert_eq!(e.config().aspect, 0.5);
    assert_eq!(e.config().gamma, 1.0);
}

#[test]
fn embedded_luts_are_in_sync_with_the_matcher() {
    for sub in 1..=4usize {
        let expected_len = match sub {
            1 => 4,
            2 => 256,
            3 => 512,
            _ => 65536,
        };
        let embedded = vid2ascii_core::lut(sub);
        assert_eq!(embedded.len(), expected_len, "sub={sub} length");
        assert_eq!(
            embedded,
            vid2ascii_core::generate_lut(sub).as_slice(),
            "embedded LUT for sub={sub} is stale; run `cargo run -p vid2ascii-core --bin gen-luts`"
        );
    }
}

#[test]
fn engine_construction_is_fast() {
    let start = std::time::Instant::now();
    for _ in 0..10 {
        let _ = Engine::new(Config {
            cols: 200,
            sub: 4,
            ..Default::default()
        });
    }
    assert!(
        start.elapsed() < std::time::Duration::from_millis(500),
        "engine construction should not rebuild lookup tables ({:?})",
        start.elapsed()
    );
}

#[test]
fn declared_source_keeps_grid_for_downscaled_frames() {
    // The browser declares the video size, then feeds frames that were already
    // GPU-downscaled. Rows must not be derived again from those frames.
    let mut e = Engine::new(Config {
        cols: 200,
        aspect: 0.5,
        ..Default::default()
    });
    let rows = e.set_source(1920, 1080);
    assert_eq!(rows, 56);
    let frame = e.frame_gray(&vec![128u8; 400 * 112], 400, 400, 112);
    assert_eq!(frame.cols, 200);
    assert_eq!(frame.rows, 56);
    assert_eq!(frame.cells.len(), 200 * 56);
}

#[test]
fn unsized_source_adapts_to_each_frame() {
    let mut e = Engine::new(Config {
        cols: 0,
        mode: Mode::Ramp,
        ..Default::default()
    });
    let a = e.frame_gray(&vec![128u8; 64 * 32], 64, 64, 32);
    assert_eq!((a.cols, a.rows), (64, 16));
    let b = e.frame_gray(&vec![128u8; 32 * 32], 32, 32, 32);
    assert_eq!((b.cols, b.rows), (32, 16));
}
