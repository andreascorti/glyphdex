//! Usage: cargo run -p glyphdex-draw --example measure -- <vault-notes-dir>
use std::path::Path;

use glyphdex_draw::{scene::Scene, stats::ArrowStats, vault};

fn main() {
    let root = std::env::args().nth(1).expect("vault dir");
    let files = vault::find_drawings(Path::new(&root));
    let mut s = ArrowStats::default();
    let (mut md, mut plain) = (0, 0);
    for f in &files {
        match vault::load(f) {
            Ok(d) => {
                if f.extension().is_some_and(|e| e == "md") {
                    md += 1
                } else {
                    plain += 1
                }
                s.add(&Scene::new(d));
            }
            Err(e) => println!("LOAD FAIL {}: {e}", f.display()),
        }
    }
    println!(
        "files {} (md {md}, plain {plain}) loaded drawings {}",
        files.len(),
        s.drawings
    );
    println!("{}", s.report());
}
