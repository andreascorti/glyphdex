//! OKF phase 0 over a COPY of the real dex. Read-only on the copy.
//!
//! The copy lives at `$KIROCREW_SCRATCH/dex-copy` (or `GLYPHDEX_DEX_COPY`).
//! Skips with a message when it is missing. Run with `--nocapture` for counts.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use glyphdex_core::okf::{
    IndexEntry, LogEntry, OkfFrontmatter, TypeRules, check_bundle, concept_for, render_index,
    render_log, resolver_for, translate_body,
};
use glyphdex_core::{Note, Vault};

fn dex_copy() -> Option<PathBuf> {
    let p = std::env::var_os("GLYPHDEX_DEX_COPY")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("KIROCREW_SCRATCH").map(|s| PathBuf::from(s).join("dex-copy"))
        })?;
    p.is_dir().then_some(p)
}

#[test]
fn concepts_over_the_whole_dex_copy_and_a_conformant_export() {
    let Some(root) = dex_copy() else {
        eprintln!("SKIP okf_dex: set KIROCREW_SCRATCH (dex-copy) or GLYPHDEX_DEX_COPY");
        return;
    };
    let vault = Vault::open(&root).unwrap();
    let files = vault.scan().unwrap();
    let rules = TypeRules::new(vec![("00 Archi notes".into(), "Architecture Note".into())]);
    let resolved = Cell::new(0usize);
    let unresolved = Cell::new(0usize);
    let base = resolver_for(&files);
    let counting = |t: &str| {
        let r = base(t);
        let c = if r.is_some() { &resolved } else { &unresolved };
        c.set(c.get() + 1);
        r
    };

    let before: BTreeMap<String, String> = files
        .iter()
        .map(|f| (f.rel.clone(), vault.read(&f.rel).unwrap()))
        .collect();
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let out = tempfile::tempdir().unwrap();
    let mut by_dir: BTreeMap<String, Vec<IndexEntry>> = BTreeMap::new();
    let mut assets = 0;

    for f in &files {
        let note = Note::parse(&before[&f.rel]);
        let c = concept_for(&f.rel, &note, &rules, None);
        assert!(!c.frontmatter.type_.is_empty(), "{}", f.rel);
        *types.entry(c.frontmatter.type_.clone()).or_default() += 1;
        let again = OkfFrontmatter::from_yaml(&c.frontmatter.to_yaml())
            .unwrap_or_else(|| panic!("re-parse failed: {}", f.rel));
        assert_eq!(again, c.frontmatter, "{}", f.rel);

        let (body, a) = translate_body(&c.body, &f.rel, &counting);
        assets += a.len();
        let mut exported = c.clone();
        exported.body = body;
        let dest = out.path().join(&f.rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, exported.render()).unwrap();

        let dir = f.rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        by_dir.entry(dir).or_default().push(IndexEntry {
            section: Some(c.frontmatter.type_.clone()),
            title: c.frontmatter.title.clone().unwrap_or_default(),
            url: format!("/{}", f.rel),
            description: c.frontmatter.description.clone(),
        });
    }

    // Index per folder (including parents holding only subfolders) and the log.
    let mut dirs: Vec<String> = by_dir.keys().cloned().collect();
    for d in by_dir.keys() {
        let mut p = d.as_str();
        while let Some((parent, _)) = p.rsplit_once('/') {
            dirs.push(parent.to_string());
            p = parent;
        }
    }
    dirs.push(String::new());
    dirs.sort();
    dirs.dedup();
    for d in &dirs {
        let mut entries = by_dir.get(d).cloned().unwrap_or_default();
        for sub in dirs
            .iter()
            .filter(|s| !s.is_empty() && s.rsplit_once('/').map_or("", |(p, _)| p) == d && *s != d)
        {
            entries.push(IndexEntry {
                section: Some("Folders".into()),
                title: sub.rsplit('/').next().unwrap().to_string(),
                url: format!("/{sub}/"),
                description: None,
            });
        }
        let text = render_index(d.rsplit('/').next().unwrap(), &entries, d.is_empty());
        let dest = out.path().join(d).join("index.md");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, text).unwrap();
    }
    let log = render_log(&[LogEntry {
        date: "2026-11-17".into(),
        kind: "Creation".into(),
        text: format!("Exported {} concepts.", files.len()),
    }]);
    fs::write(out.path().join("log.md"), log).unwrap();

    let violations = check_bundle(out.path());
    assert!(violations.is_empty(), "{violations:#?}");

    // Sources untouched, byte for byte; no sidecar or hidden file created.
    for f in &files {
        assert_eq!(vault.read(&f.rel).unwrap(), before[&f.rel], "{}", f.rel);
    }
    assert_eq!(vault.scan().unwrap().len(), files.len());

    eprintln!(
        "okf_dex: {} notes, types {:?}, links resolved {}, unresolved {}, asset refs {}, {} index files",
        files.len(),
        types,
        resolved.get(),
        unresolved.get(),
        assets,
        dirs.len()
    );
}
