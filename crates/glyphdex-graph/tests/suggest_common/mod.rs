#![allow(dead_code)]
use std::fs;
use std::path::Path;

use glyphdex_core::Vault;
use tempfile::TempDir;

/// A temp vault with the given `(path, text)` notes.
pub fn vault(notes: &[(&str, &str)]) -> (TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in notes {
        write(dir.path(), rel, text);
    }
    let v = Vault::open(dir.path()).unwrap();
    (dir, v)
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
