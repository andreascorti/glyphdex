//! OKF export of the dex copy at `$KIROCREW_SCRATCH/dex-copy`: every note
//! exported, a conformant bundle, source files byte identical. Skipped when
//! the copy is absent.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::DateTime;
use glyphdex_core::{Vault, okf::TypeRules};
use glyphdex_export::okf::export_okf;

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                out.insert(p.clone(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

#[test]
fn dex_copy_exports_a_conformant_bundle_and_leaves_the_source_alone() {
    let Some(base) = std::env::var_os("KIROCREW_SCRATCH") else {
        eprintln!("skipped: KIROCREW_SCRATCH is not set");
        return;
    };
    let dex = PathBuf::from(base).join("dex-copy");
    if !dex.is_dir() {
        eprintln!("skipped: {} is absent", dex.display());
        return;
    }
    let before = snapshot(&dex);
    let expected = Vault::open(&dex).unwrap().scan().unwrap().len();
    let out = tempfile::tempdir().unwrap();
    let now = DateTime::parse_from_rfc3339("2026-11-17T14:00:00+01:00").unwrap();
    let rep = export_okf(&dex, out.path(), &TypeRules::default(), now).unwrap();
    eprintln!("{rep:?}");
    assert_eq!(rep.notes, expected);
    assert!(rep.violations.is_empty(), "{:?}", rep.violations);
    assert_eq!(snapshot(&dex), before, "source files changed");
}
