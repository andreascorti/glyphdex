//! Canvas export through both backends, plus golden files.
//! Refresh goldens with `UPDATE_GOLDEN=1 cargo test -p glyphdex-export`.

mod common;

use std::path::PathBuf;

use glyphdex_core::Note;
use glyphdex_export::{Backend, adf::Adf, svgmd::SvgMarkdown};
use serde_json::Value;

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn check(name: &str, actual: &str) {
    let path = golden(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {name}"));
    assert_eq!(
        actual, want,
        "golden {name} differs (UPDATE_GOLDEN=1 to refresh)"
    );
}

fn sample() -> Note {
    Note::parse(&std::fs::read_to_string(golden("sample.md")).unwrap())
}

#[test]
fn svg_markdown_golden() {
    let out = SvgMarkdown.export(&sample(), "sample").unwrap();
    check(
        "sample.out.md",
        std::str::from_utf8(&out.file("sample.md").unwrap().bytes).unwrap(),
    );
    // The embedded font (~116 KB of base64) would bloat the golden; it has its
    // own tests in glyphdex-draw, so only its presence is pinned here.
    let svg = std::str::from_utf8(&out.file("sample-diag1.svg").unwrap().bytes).unwrap();
    let (head, rest) = svg.split_once("base64,").expect("embedded font");
    let (_, tail) = rest.split_once(')').unwrap();
    check("sample-diag1.svg", &format!("{head}base64,<font>){tail}"));
    assert!(out.warnings.is_empty());
    assert_eq!(out.files.len(), 2, "one md and one svg, no other sidecars");
}

#[test]
fn adf_golden_validates_and_manifest_matches() {
    let out = Adf.export(&sample(), "sample").unwrap();
    let doc: Value = serde_json::from_slice(&out.file("sample.adf.json").unwrap().bytes).unwrap();
    common::assert_valid(&doc);
    check(
        "sample.adf.json",
        std::str::from_utf8(&out.file("sample.adf.json").unwrap().bytes).unwrap(),
    );

    let manifest: Value =
        serde_json::from_slice(&out.file("manifest.json").unwrap().bytes).unwrap();
    let img = &manifest["images"][0];
    assert_eq!(img["file"], "sample-diag1.png");
    let png = &out.file("sample-diag1.png").unwrap().bytes;
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let id = img["mediaId"].as_str().unwrap();
    assert!(String::from_utf8_lossy(&out.file("sample.adf.json").unwrap().bytes).contains(id));

    let codes: Vec<_> = out.warnings.iter().map(|w| w.code).collect();
    assert_eq!(codes, ["wikilink", "diagram-unrendered", "mention"]);
    assert_eq!(manifest["warnings"].as_array().unwrap().len(), 3);
}

#[test]
fn unparseable_canvas_payload_warns_in_both_backends() {
    let src = "---\ncanvases:\n  d: {\"elements\": 5}\n---\n{canvas: d}\n";
    let note = Note::parse(src);
    let a = Adf.export(&note, "n").unwrap();
    assert_eq!(a.warnings[0].code, "canvas-unrendered");
    common::assert_valid(&serde_json::from_slice(&a.file("n.adf.json").unwrap().bytes).unwrap());
    let s = SvgMarkdown.export(&note, "n").unwrap();
    assert_eq!(s.warnings[0].code, "canvas-unrendered");
}

#[test]
fn write_to_creates_the_directory_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = Adf.export(&sample(), "sample").unwrap();
    out.write_to(&dir.path().join("deep/out")).unwrap();
    assert!(dir.path().join("deep/out/sample-diag1.png").exists());
    assert!(dir.path().join("deep/out/manifest.json").exists());
}
