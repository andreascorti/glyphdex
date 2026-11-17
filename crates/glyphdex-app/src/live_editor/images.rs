//! Finding the file behind an image embed, the way Obsidian does: a path
//! relative to the note or to the dex root, else (and for a bare name) the
//! file with that name anywhere in the dex, shallowest first.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

use glyphdex_live::blocks::{ImageRef, is_image_name};

/// Resolves image references against one dex. The name index is built on the
/// first lookup that needs it, then reused until the resolver is dropped.
pub struct Resolver {
    root: PathBuf,
    by_name: RefCell<Option<HashMap<String, Vec<PathBuf>>>>,
}

fn walk(dir: &Path, depth: usize, out: &mut HashMap<String, Vec<PathBuf>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if depth < 12 {
                walk(&p, depth + 1, out);
            }
        } else if is_image_name(&name) {
            out.entry(name.to_lowercase()).or_default().push(p);
        }
    }
}

impl Resolver {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            by_name: RefCell::new(None),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The file for `img`, written in the note whose folder is `note_dir`.
    pub fn resolve(&self, note_dir: &Path, img: &ImageRef) -> Option<PathBuf> {
        if img.remote || img.src.is_empty() {
            return None;
        }
        let rel = Path::new(&img.src);
        // Never leave the dex through `..` or an absolute path.
        if rel.is_absolute() || img.src.split('/').any(|c| c == "..") {
            return None;
        }
        if img.src.contains('/') || !img.wiki {
            for base in [note_dir, self.root.as_path()] {
                let p = base.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        let name = img
            .src
            .rsplit('/')
            .next()
            .unwrap_or(&img.src)
            .to_lowercase();
        let mut idx = self.by_name.borrow_mut();
        let idx = idx.get_or_insert_with(|| {
            let mut m = HashMap::new();
            walk(&self.root, 0, &mut m);
            m
        });
        let suffix = img.src.to_lowercase();
        let mut hits: Vec<&PathBuf> = idx
            .get(&name)?
            .iter()
            .filter(|p| {
                !img.src.contains('/')
                    || p.to_string_lossy()
                        .to_lowercase()
                        .ends_with(&format!("/{suffix}"))
            })
            .collect();
        hits.sort_by_key(|p| (p.components().count(), (*p).clone()));
        hits.first().map(|p| (*p).clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::prelude::v1::test;

    fn img(src: &str, wiki: bool) -> ImageRef {
        ImageRef {
            src: src.into(),
            width: None,
            height: None,
            alt: String::new(),
            wiki,
            remote: false,
        }
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }

    #[test]
    fn a_bare_name_is_found_anywhere_shallowest_first() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "assets/deep/er/shot.png");
        touch(r, "assets/shot.png");
        touch(r, "other/Shot.PNG");
        touch(r, ".hidden/shot.png");
        fs::create_dir_all(r.join("notes/sub")).unwrap();
        let res = Resolver::new(r.to_path_buf());
        let got = res
            .resolve(&r.join("notes/sub"), &img("shot.png", true))
            .unwrap();
        assert!(
            got.ends_with("assets/shot.png") || got.ends_with("other/Shot.PNG"),
            "{got:?}"
        );
        assert_eq!(
            got.components().count(),
            r.join("assets/shot.png").components().count()
        );
        assert!(res.resolve(r, &img("nope.png", true)).is_none());
    }

    #[test]
    fn paths_resolve_from_the_note_then_the_dex_then_by_suffix() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        touch(r, "notes/pics/a.png");
        touch(r, "pics/b.png");
        touch(r, "elsewhere/x/pics/c.png");
        fs::create_dir_all(r.join("notes")).unwrap();
        let res = Resolver::new(r.to_path_buf());
        let notes = r.join("notes");
        assert!(
            res.resolve(&notes, &img("pics/a.png", false))
                .unwrap()
                .ends_with("notes/pics/a.png")
        );
        assert!(
            res.resolve(&notes, &img("pics/b.png", true))
                .unwrap()
                .ends_with("pics/b.png")
        );
        assert!(
            res.resolve(&notes, &img("pics/c.png", true))
                .unwrap()
                .ends_with("x/pics/c.png")
        );
        // A markdown image with a bare relative name looks next to the note first.
        touch(r, "notes/own.png");
        touch(r, "a/own.png");
        assert_eq!(
            res.resolve(&notes, &img("own.png", false)).unwrap(),
            notes.join("own.png")
        );
    }

    #[test]
    fn nothing_outside_the_dex_is_ever_returned() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join("dex");
        touch(&r, "ok.png");
        touch(d.path(), "secret.png");
        let res = Resolver::new(r.clone());
        assert!(res.resolve(&r, &img("../secret.png", false)).is_none());
        assert!(res.resolve(&r, &img("/etc/passwd.png", false)).is_none());
        let mut remote = img("https://e.com/a.png", false);
        remote.remote = true;
        assert!(res.resolve(&r, &remote).is_none());
    }
}
