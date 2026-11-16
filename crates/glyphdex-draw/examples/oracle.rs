//! Usage: cargo run -p glyphdex-draw --example oracle -- <vault-notes-dir> [tolerance_px]
use std::path::Path;

use glyphdex_draw::{oracle, scene::Scene, vault};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("vault dir");
    let tol: f64 = args.next().map_or(1.0, |t| t.parse().expect("tolerance"));
    let mut report = oracle::Report::new(tol);
    for f in vault::find_drawings(Path::new(&root)) {
        let Ok(d) = vault::load(&f) else { continue };
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        report.add(&name, oracle::check_scene(&Scene::new(d)));
    }
    println!("{}", report.summary());
    for (name, r) in report.failures.iter().take(25) {
        println!(
            "FAIL {name} {} start={} err={:.2} {:?}",
            r.arrow_id, r.start, r.err, r.tags
        );
    }
}
