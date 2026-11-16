//! Real-vault export checks. Ignored by default and skipped without
//! `GLYPHDEX_VAULT`, so machines without the vault pass. The vault is read
//! only; every output goes under `$KIROCREW_SCRATCH/export-out/` (or the
//! system temp dir when the variable is unset).
//!
//! GLYPHDEX_VAULT=/path/to/notes cargo test -p glyphdex-export --test real_vault -- --ignored --nocapture

mod common;

use std::path::{Path, PathBuf};

use glyphdex_core::Note;
use glyphdex_draw::vault;
use glyphdex_export::{Backend, adf::Adf, svgmd::SvgMarkdown};
use serde_json::{Value, json};

const SAMPLE: usize = 25;

fn vault_dir() -> Option<PathBuf> {
    std::env::var_os("GLYPHDEX_VAULT").map(PathBuf::from)
}

fn out_root() -> PathBuf {
    let base = std::env::var_os("KIROCREW_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("export-out")
}

fn markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if name.ends_with(".md") && !name.ends_with(".excalidraw.md") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap().to_string_lossy().into_owned()
}

#[test]
#[ignore = "needs GLYPHDEX_VAULT"]
fn export_25_real_notes_and_validate_every_adf() {
    let Some(vault) = vault_dir() else { return };
    let out = out_root();
    assert!(
        !out.starts_with(&vault),
        "output must not be inside the vault"
    );
    let all = markdown_files(&vault);
    assert!(all.len() >= SAMPLE, "vault has only {} notes", all.len());
    let step = all.len() / SAMPLE;
    let picked: Vec<_> = (0..SAMPLE).map(|i| all[i * step].clone()).collect();

    let (mut validated, mut warnings, mut by_code) = (0, 0, std::collections::BTreeMap::new());
    for path in &picked {
        let src = std::fs::read_to_string(path).unwrap();
        let note = Note::parse(&src);
        let name = stem(path);

        let adf = Adf.export(&note, &name).unwrap();
        let doc: Value =
            serde_json::from_slice(&adf.file(&format!("{name}.adf.json")).unwrap().bytes).unwrap();
        if let Err(e) = common::validate(&doc) {
            panic!(
                "{}: ADF rejected by schema {}:\n{e}",
                path.display(),
                common::SCHEMA_VERSION
            );
        }
        validated += 1;
        for w in &adf.warnings {
            warnings += 1;
            *by_code.entry(w.code).or_insert(0usize) += 1;
        }
        adf.write_to(&out.join("adf").join(&name)).unwrap();

        let md = SvgMarkdown.export(&note, &name).unwrap();
        if !note.has_canvas() {
            assert_eq!(
                md.file(&format!("{name}.md")).unwrap().bytes,
                src.as_bytes(),
                "{}: note without canvases must export byte-identical",
                path.display()
            );
        }
        md.write_to(&out.join("svg-md").join(&name)).unwrap();
    }
    println!(
        "ADF schema {}: {validated}/{} real notes validated, {warnings} warnings {by_code:?}, output {}",
        common::SCHEMA_VERSION,
        picked.len(),
        out.display()
    );
    assert_eq!(validated, SAMPLE);
}

/// The vault stores drawings as Obsidian `.excalidraw.md`, not `canvases:`.
/// Load a real drawing, put its scene in a glyphdex `canvases:` payload and
/// export that note through both backends.
#[test]
#[ignore = "needs GLYPHDEX_VAULT"]
fn synthetic_note_from_a_real_drawing_exports_through_both_backends() {
    let Some(vault_root) = vault_dir() else {
        return;
    };
    let (path, drawing) = vault::find_drawings(&vault_root)
        .into_iter()
        .filter_map(|p| vault::load(&p).ok().map(|d| (p, d)))
        .filter(|(_, d)| {
            let live = d.elements.iter().filter(|e| !e.is_deleted);
            live.clone().any(|e| e.is_arrow()) && live.filter(|e| e.kind == "text").count() >= 6
        })
        .max_by_key(|(_, d)| d.elements.len().min(60))
        .expect("a drawing with arrows and labels");
    let scene = serde_json::to_value(&drawing).unwrap();
    let mut scene = scene;
    scene["type"] = json!("excalidraw");
    scene["version"] = json!(2);
    let src = format!(
        "---\ntitle: Synthetic note from {}\ncanvases:\n  real: {}\n---\n# Synthetic\n\nBefore the drawing, with a [[wikilink]].\n\n{{canvas: real}}\n\nAfter the drawing.\n",
        stem(&path).replace(':', " "),
        serde_json::to_string(&scene).unwrap()
    );
    let note = Note::parse(&src);
    assert_eq!(note.frontmatter.as_ref().unwrap().canvases.len(), 1);
    let out = out_root().join("synthetic");

    let md = SvgMarkdown.export(&note, "synthetic").unwrap();
    md.write_to(&out.join("svg-md")).unwrap();
    let svg = md.file("synthetic-real.svg").unwrap();
    assert!(svg.bytes.len() > 2000);

    let adf = Adf.export(&note, "synthetic").unwrap();
    adf.write_to(&out.join("adf")).unwrap();
    let doc: Value =
        serde_json::from_slice(&adf.file("synthetic.adf.json").unwrap().bytes).unwrap();
    common::assert_valid(&doc);
    let png = adf.file("synthetic-real.png").unwrap();
    assert!(
        png.bytes.len() > 5000,
        "png suspiciously small: {}",
        png.bytes.len()
    );
    println!(
        "drawing {} ({} elements): svg {} bytes, png {} bytes -> {}",
        path.display(),
        drawing.elements.len(),
        svg.bytes.len(),
        png.bytes.len(),
        out.display()
    );
}
