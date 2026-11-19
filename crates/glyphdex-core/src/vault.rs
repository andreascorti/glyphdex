//! A vault is a folder of `.md` files. Files are the source of truth.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::UNIX_EPOCH;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteFile {
    /// Path relative to the vault root, always `/` separated.
    pub rel: String,
    pub mtime_ns: i64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeKind {
    Dir,
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub name: String,
    pub rel: String,
    pub kind: TreeKind,
    /// Folders first, then notes, each sorted by name (case-insensitive).
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultEvent {
    /// Created or modified (including the destination of a rename).
    Changed(String),
    /// Deleted (including the source of a rename).
    Removed(String),
}

/// Keeps the OS watcher alive; drop it to stop watching.
pub struct VaultWatcher {
    _watcher: RecommendedWatcher,
    pub events: Receiver<VaultEvent>,
}

#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// A markdown note. Obsidian Excalidraw drawing files (`*.excalidraw.md`)
/// are markdown too, but they hold drawing data, not prose: they are not
/// listed (their drawings are shown where notes embed them).
fn is_note(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        && !path.file_name().is_some_and(|n| {
            n.to_string_lossy()
                .to_lowercase()
                .ends_with(".excalidraw.md")
        })
}

fn rel_string(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

impl Vault {
    /// Opens a folder as a vault. The root is canonicalized so watcher events
    /// (which report real paths) can be made relative to it.
    pub fn open(root: impl AsRef<Path>) -> io::Result<Vault> {
        let root = fs::canonicalize(root)?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "vault root is not a directory",
            ));
        }
        Ok(Vault { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Maps a vault-relative path to an absolute one, rejecting escapes.
    pub fn resolve(&self, rel: &str) -> io::Result<PathBuf> {
        let p = Path::new(rel);
        let ok = !rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
        if !ok {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid vault path: {rel}"),
            ));
        }
        Ok(self.root.join(p))
    }

    /// All `.md` files, skipping hidden files and folders (`.obsidian`, ...).
    /// Symlinked folders are not followed. Sorted by path.
    pub fn scan(&self) -> io::Result<Vec<NoteFile>> {
        let mut out = Vec::new();
        self.walk(&self.root, &mut |path, meta| {
            if is_note(path) {
                let mtime_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as i64);
                out.push(NoteFile {
                    rel: rel_string(path.strip_prefix(&self.root).unwrap_or(path)),
                    mtime_ns,
                    size: meta.len(),
                });
            }
        })?;
        out.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(out)
    }

    /// The size and mtime of one note, without walking the vault.
    pub fn stat(&self, rel: &str) -> io::Result<NoteFile> {
        let meta = fs::metadata(self.resolve(rel)?)?;
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i64);
        Ok(NoteFile {
            rel: rel.to_string(),
            mtime_ns,
            size: meta.len(),
        })
    }

    fn walk(&self, dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata)) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if hidden(&entry.file_name()) {
                continue;
            }
            let ft = entry.file_type()?;
            if ft.is_dir() {
                self.walk(&entry.path(), f)?;
            } else if ft.is_file() {
                f(&entry.path(), &entry.metadata()?);
            }
        }
        Ok(())
    }

    /// The folder tree: folders that hold at least one note, plus folders that
    /// are completely empty (just created, so they can be filled). Folders
    /// holding only other files (attachments) stay out of the tree.
    pub fn file_tree(&self) -> io::Result<TreeNode> {
        let mut root = TreeNode {
            name: self
                .root
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            rel: String::new(),
            kind: TreeKind::Dir,
            children: Vec::new(),
        };
        let mut paths: Vec<(String, bool)> =
            self.scan()?.into_iter().map(|n| (n.rel, true)).collect();
        let mut empty = Vec::new();
        self.empty_dirs(&self.root, &mut empty)?;
        paths.extend(empty.into_iter().map(|d| (d, false)));
        for (path, is_note) in paths {
            let parts: Vec<&str> = path.split('/').collect();
            let mut cur = &mut root;
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                let rel = parts[..=i].join("/");
                let pos = cur.children.iter().position(|c| c.name == *part);
                let idx = pos.unwrap_or_else(|| {
                    cur.children.push(TreeNode {
                        name: (*part).to_string(),
                        rel,
                        kind: if last && is_note {
                            TreeKind::Note
                        } else {
                            TreeKind::Dir
                        },
                        children: Vec::new(),
                    });
                    cur.children.len() - 1
                });
                cur = &mut cur.children[idx];
            }
        }
        sort_tree(&mut root);
        Ok(root)
    }

    /// Vault paths of non-hidden folders with no visible entries at all.
    fn empty_dirs(&self, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if hidden(&entry.file_name()) || !entry.file_type()?.is_dir() {
                continue;
            }
            let path = entry.path();
            let visible = fs::read_dir(&path)?
                .filter_map(Result::ok)
                .any(|e| !hidden(&e.file_name()));
            if visible {
                self.empty_dirs(&path, out)?;
            } else {
                out.push(rel_string(path.strip_prefix(&self.root).unwrap_or(&path)));
            }
        }
        Ok(())
    }

    pub fn read(&self, rel: &str) -> io::Result<String> {
        let bytes = fs::read(self.resolve(rel)?)?;
        String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    /// Atomic save: write a temp file in the same folder, fsync, then rename
    /// over the target, so a crash never leaves a half-written note.
    pub fn write_atomic(&self, rel: &str, contents: &str) -> io::Result<()> {
        use std::io::Write;
        let path = self.resolve(rel)?;
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent"))?;
        fs::create_dir_all(dir)?;
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        let res = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(contents.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    /// Watches the vault recursively. Hidden paths (including our own `.tmp`
    /// files) and non-`.md` files are filtered out. Note that the app's own
    /// atomic writes are reported too; callers dedupe against what they wrote.
    pub fn watch(&self) -> notify::Result<VaultWatcher> {
        let (tx, rx) = channel();
        let root = self.root.clone();
        let mut watcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                if matches!(ev.kind, EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let Ok(rel) = p.strip_prefix(&root) else {
                        continue;
                    };
                    if !is_note(&p) || rel.components().any(|c| hidden(c.as_os_str())) {
                        continue;
                    }
                    let rel = rel_string(rel);
                    let msg = if p.exists() {
                        VaultEvent::Changed(rel)
                    } else {
                        VaultEvent::Removed(rel)
                    };
                    let _ = tx.send(msg);
                }
            })?;
        watcher.watch(&self.root, RecursiveMode::Recursive)?;
        Ok(VaultWatcher {
            _watcher: watcher,
            events: rx,
        })
    }
}

fn sort_tree(n: &mut TreeNode) {
    n.children.sort_by(|a, b| {
        let dir = |x: &TreeNode| x.kind == TreeKind::Note;
        dir(a)
            .cmp(&dir(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    n.children.iter_mut().for_each(sort_tree);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("b folder/sub")).unwrap();
        fs::create_dir_all(root.join(".obsidian")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        for f in [
            "z.md",
            "A.md",
            "b folder/n.md",
            "b folder/sub/d.md",
            ".obsidian/h.md",
            "pic.png",
            "b folder/drawing.excalidraw.md",
        ] {
            fs::write(root.join(f), "x").unwrap();
        }
        let v = Vault::open(root).unwrap();
        (dir, v)
    }

    #[test]
    fn scan_skips_hidden_and_non_md() {
        let (_d, v) = vault();
        let rels: Vec<_> = v.scan().unwrap().into_iter().map(|n| n.rel).collect();
        assert_eq!(rels, ["A.md", "b folder/n.md", "b folder/sub/d.md", "z.md"]);
    }

    #[test]
    fn tree_orders_folders_first() {
        let (_d, v) = vault();
        let t = v.file_tree().unwrap();
        let names: Vec<_> = t.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["b folder", "empty", "A.md", "z.md"]);
        assert_eq!(t.children[0].children[0].name, "sub");
        assert_eq!(t.children[0].children[1].rel, "b folder/n.md");
        assert_eq!(t.children[1].kind, TreeKind::Dir);
    }

    #[test]
    fn tree_shows_empty_folders_but_not_attachment_folders() {
        let (d, v) = vault();
        fs::create_dir_all(d.path().join("assets")).unwrap();
        fs::write(d.path().join("assets/pic.png"), "x").unwrap();
        fs::create_dir_all(d.path().join("b folder/new one")).unwrap();
        fs::create_dir_all(d.path().join("only hidden/.git")).unwrap();
        let t = v.file_tree().unwrap();
        let names: Vec<_> = t.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["b folder", "empty", "only hidden", "A.md", "z.md"]);
        let sub: Vec<_> = t.children[0]
            .children
            .iter()
            .map(|c| c.rel.as_str())
            .collect();
        assert_eq!(sub, ["b folder/new one", "b folder/sub", "b folder/n.md"]);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let (d, v) = vault();
        v.write_atomic("A.md", "new").unwrap();
        v.write_atomic("fresh/x.md", "made").unwrap();
        assert_eq!(v.read("A.md").unwrap(), "new");
        assert_eq!(v.read("fresh/x.md").unwrap(), "made");
        let leftovers = fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn resolve_rejects_escapes() {
        let (_d, v) = vault();
        for bad in ["", "../x.md", "/etc/passwd", "a/../../x.md"] {
            assert!(v.resolve(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn watcher_reports_external_changes() {
        let (d, v) = vault();
        let w = v.watch().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        fs::write(d.path().join("A.md"), "changed externally").unwrap();
        fs::write(d.path().join(".obsidian/h.md"), "ignored").unwrap();
        let mut got = Vec::new();
        while let Ok(e) = w.events.recv_timeout(Duration::from_secs(5)) {
            got.push(e.clone());
            if e == VaultEvent::Changed("A.md".into()) {
                break;
            }
        }
        assert!(got.contains(&VaultEvent::Changed("A.md".into())), "{got:?}");
        assert!(
            !got.iter()
                .any(|e| matches!(e, VaultEvent::Changed(p) if p.contains(".obsidian")))
        );
        fs::remove_file(d.path().join("z.md")).unwrap();
        let mut removed = false;
        while let Ok(e) = w.events.recv_timeout(Duration::from_secs(5)) {
            if e == VaultEvent::Removed("z.md".into()) {
                removed = true;
                break;
            }
        }
        assert!(removed);
    }
}
