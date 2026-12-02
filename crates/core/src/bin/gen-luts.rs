//! Regenerates the embedded structural lookup tables.
//!
//! Run from the repository root after changing glyph candidates or the
//! matcher:
//!
//! ```text
//! cargo run -p vid2ascii-core --bin gen-luts
//! ```
//!
//! The tables live in `crates/core/luts/lut_<sub>.bin` and are embedded with
//! `include_bytes!`, which keeps engine startup in the microsecond range
//! (building `sub = 4` at runtime costs ~200 ms).

use std::fs;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("luts");
    fs::create_dir_all(&root).expect("create luts dir");
    for sub in 1..=4usize {
        let lut = vid2ascii_core::generate_lut(sub);
        let path = root.join(format!("lut_{sub}.bin"));
        fs::write(&path, &lut).expect("write lut");
        println!("wrote {} ({} bytes)", path.display(), lut.len());
    }
}
