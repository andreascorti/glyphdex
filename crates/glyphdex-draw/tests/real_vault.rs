//! Real-vault verification. Skipped unless `GLYPHDEX_VAULT` points at the notes
//! directory (read-only use), so machines without the vault still pass.
//!
//! GLYPHDEX_VAULT=/path/to/notes cargo test -p glyphdex-draw --test real_vault

use std::path::PathBuf;

use glyphdex_draw::{oracle, scene::Scene, stats::ArrowStats, vault};

fn vault_dir() -> Option<PathBuf> {
    std::env::var_os("GLYPHDEX_VAULT").map(PathBuf::from)
}

#[test]
fn all_71_drawings_load_and_arrow_counts_match() {
    let Some(dir) = vault_dir() else { return };
    let files = vault::find_drawings(&dir);
    assert_eq!(
        files.len(),
        71,
        "expected 64 .excalidraw.md + 7 .excalidraw"
    );
    let mut s = ArrowStats::default();
    for f in &files {
        s.add(&Scene::new(
            vault::load(f).unwrap_or_else(|e| panic!("{}: {e}", f.display())),
        ));
    }
    assert_eq!(s.arrows + s.deleted, 716, "inventory says 716 arrows");
    assert_eq!(s.elbowed, 0);
}

#[test]
fn fidelity_oracle_pass_rate() {
    let Some(dir) = vault_dir() else { return };
    let mut report = oracle::Report::new(1.0);
    for f in vault::find_drawings(&dir) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        report.add(
            &name,
            oracle::check_scene(&Scene::new(vault::load(&f).unwrap())),
        );
    }
    println!("{}", report.summary());
    let rate = report.passed as f64 / report.total as f64;
    assert!(rate > 0.88, "overall 1px pass rate regressed: {rate}");
    let comparable = report.comparable_passed as f64 / report.comparable as f64;
    assert!(
        comparable > 0.94,
        "comparable-subset pass rate regressed: {comparable}"
    );
}
