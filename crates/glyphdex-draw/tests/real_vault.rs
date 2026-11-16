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

#[test]
fn all_71_drawings_round_trip_through_json() {
    let Some(dir) = vault_dir() else { return };
    let mut failures = Vec::new();
    for f in vault::find_drawings(&dir) {
        let text = std::fs::read_to_string(&f).unwrap();
        let src = if f.extension().is_some_and(|e| e == "md") {
            vault::json_from_markdown(&text).unwrap()
        } else {
            text
        };
        let orig: serde_json::Value = serde_json::from_str(&src).unwrap();
        let json = Scene::new(glyphdex_draw::schema::parse(&src).unwrap())
            .to_json()
            .unwrap();
        let back: serde_json::Value = serde_json::from_str(&json).unwrap();
        if let Some(d) =
            glyphdex_draw::schema::first_diff(&orig["elements"], &back["elements"], "elements")
        {
            failures.push(format!("{}: {d}", f.display()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn arrow_label_oracle_pass_rate() {
    let Some(dir) = vault_dir() else { return };
    for (reroute, min) in [(false, 0.78), (true, 0.72)] {
        let (mut total, mut pass) = (0, 0);
        for f in vault::find_drawings(&dir) {
            for r in
                glyphdex_draw::label::check_scene(&Scene::new(vault::load(&f).unwrap()), reroute)
            {
                total += 1;
                pass += usize::from(r.err <= 1.0);
            }
        }
        assert_eq!(total, 279, "inventory says 279 arrow labels");
        let rate = pass as f64 / total as f64;
        println!(
            "arrow labels reroute={reroute}: {pass}/{total} ({:.1}%)",
            rate * 100.0
        );
        assert!(rate > min, "label pass rate regressed: {rate}");
    }
}

/// Move every shape of every drawing by an offset and undo: exact restore.
#[test]
fn move_undo_is_exact_on_real_drawings() {
    use glyphdex_draw::edit::Editor;
    let Some(dir) = vault_dir() else { return };
    let mut moved = 0;
    for f in vault::find_drawings(&dir) {
        let mut ed = Editor::new(vault::load(&f).unwrap());
        let before = ed.scene.drawing.elements.clone();
        let ids: Vec<String> = ed
            .scene
            .live()
            .filter(|e| e.is_bindable() && e.container_id.is_none())
            .map(|e| e.id.clone())
            .collect();
        for id in ids {
            ed.selection = vec![id];
            if ed.move_selection(17.0, -9.0).unwrap().is_some() {
                moved += 1;
            }
            ed.end_gesture();
        }
        while ed.undo().is_some() {}
        assert_eq!(ed.scene.drawing.elements, before, "{}", f.display());
    }
    assert!(moved > 500, "{moved}");
}
