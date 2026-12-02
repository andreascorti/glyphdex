//! Create a dex from an Obsidian vault: copy every visible file into a new
//! folder, converting Obsidian Excalidraw embeds into Glyphdex inline
//! drawings on the way.
//!
//! Safety: the vault is only read (files are opened for reading, nothing is
//! created, renamed or deleted under it). The destination must be a new or
//! empty folder outside the vault. Hidden files and folders (`.obsidian`,
//! `.trash`, `.smart-env`, `.DS_Store`) and symlinks are not copied.
//!
//! What changes in the copy:
//! - a line holding only an embed of an Excalidraw drawing (`![[plan.excalidraw]]`,
//!   `![[plan.excalidraw.md|800]]`, or `![[plan]]` when `plan.excalidraw.md`
//!   exists) becomes `{canvas: id}` with the drawing stored in the note's
//!   frontmatter, so Glyphdex shows it inline and can edit it;
//! - everything else is copied byte for byte, including the original
//!   `.excalidraw.md` files and images, so nothing is lost.

use std::path::{Path, PathBuf};

use glyphdex_core::{Note, note_ops};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub notes: usize,
    pub other_files: usize,
    pub bytes: u64,
    pub drawings_converted: usize,
    /// Embeds of drawings left as written, with why (note path: reason).
    pub drawings_left: Vec<String>,
    /// Hidden entries not copied (top-level names, e.g. `.obsidian`).
    pub skipped_hidden: Vec<String>,
    /// Notes whose real creation date was kept (copying resets it).
    pub dates_kept: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} notes and {} other files copied ({:.1} MB); {} drawing{} converted",
            self.notes,
            self.other_files,
            self.bytes as f64 / 1_048_576.0,
            self.drawings_converted,
            if self.drawings_converted == 1 {
                ""
            } else {
                "s"
            }
        );
        if !self.drawings_left.is_empty() {
            s.push_str(&format!(", {} left as embeds", self.drawings_left.len()));
        }
        if !self.skipped_hidden.is_empty() {
            s.push_str(&format!("; not copied: {}", self.skipped_hidden.join(", ")));
        }
        s
    }
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// Resolve symlinks even when `p` does not exist yet: canonicalise the
/// deepest existing ancestor and re-append the missing tail. A plain
/// fallback to `p` would compare `/var/...` with `/private/var/...`.
fn canon(p: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(c) = cur.canonicalize() {
            return tail.iter().rev().fold(c, |acc, n| acc.join(n));
        }
        match (cur.file_name(), cur.parent()) {
            (Some(n), Some(parent)) => {
                tail.push(n);
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// Every visible file under `root`, relative, `/`-separated, sorted.
fn walk(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
    hidden_top: &mut Vec<String>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        if hidden(&name) {
            if dir == root {
                hidden_top.push(name.to_string_lossy().into_owned());
            }
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_symlink() {
            continue;
        } else if ft.is_dir() {
            walk(root, &e.path(), out, hidden_top)?;
        } else if ft.is_file() {
            let rel = e
                .path()
                .strip_prefix(root)
                .unwrap_or(&e.path())
                .to_path_buf();
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn is_drawing_file(f: &str) -> bool {
    let l = f.to_lowercase();
    l.ends_with(".excalidraw.md") || l.ends_with(".excalidraw")
}

/// The Excalidraw drawing an embed target names, among `files`: by path, or
/// by file name when the path does not match (as Obsidian falls back), with
/// `.md` / `.excalidraw` / `.excalidraw.md` implied.
fn resolve_drawing<'a>(files: &'a [String], target: &str) -> Option<&'a String> {
    let t = target.trim().trim_start_matches('/').to_lowercase();
    let t = t.strip_suffix(".md").unwrap_or(&t).to_string();
    let t = t.strip_suffix(".excalidraw").unwrap_or(&t).to_string();
    let wanted = [
        format!("{t}.excalidraw.md"),
        format!("{t}.excalidraw"),
        format!("{t}.md"),
    ];
    let name_of = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let wanted_names: Vec<String> = wanted.iter().map(|w| name_of(w)).collect();
    let drawings = files.iter().filter(|f| is_drawing_file(f));
    let by_path = drawings
        .clone()
        .find(|f| wanted.contains(&f.to_lowercase()));
    by_path.or_else(|| {
        let mut hits: Vec<&String> = drawings
            .filter(|f| wanted_names.contains(&name_of(&f.to_lowercase())))
            .collect();
        // Obsidian prefers the shallowest match.
        hits.sort_by_key(|f| (f.matches('/').count(), f.to_string()));
        hits.first().copied()
    })
}

/// One-line scene JSON of an Obsidian Excalidraw file, normalised through
/// the Glyphdex schema (lossless round trip).
fn drawing_json(file: &str, text: &str) -> Result<String, String> {
    let json = if file.to_lowercase().ends_with(".excalidraw") {
        text.to_string() // plain Excalidraw JSON
    } else {
        glyphdex_draw::vault::json_from_markdown(text).map_err(|e| e.to_string())?
    };
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    glyphdex_draw::schema::parse(&json).map_err(|e| format!("not an Excalidraw scene: {e}"))?;
    serde_json::to_string(&v).map_err(|e| e.to_string())
}

/// Convert the drawing embeds of one note. Returns the new text, how many
/// were converted, and the ones left with a reason.
fn convert_note(
    rel: &str,
    text: &str,
    files: &[String],
    read: &dyn Fn(&str) -> std::io::Result<String>,
) -> (String, usize, Vec<String>) {
    let mut out = text.to_string();
    let mut converted = 0;
    let mut left = Vec::new();
    // Each conversion grows the frontmatter, shifting every offset after it:
    // re-parse after each one. Embeds already left as written keep their
    // order, so the first `rejected` candidates are skipped.
    let mut rejected = 0;
    loop {
        let note = Note::parse(&out);
        let candidates: Vec<_> = note
            .links
            .iter()
            .filter(|l| l.embed)
            .filter(|l| {
                let lower = l.target.trim().to_lowercase();
                let image = lower.ends_with(".svg") || lower.ends_with(".png");
                !image
                    && (lower.contains(".excalidraw")
                        || resolve_drawing(files, l.target.trim()).is_some())
            })
            .collect();
        let Some(l) = candidates.get(rejected) else {
            break;
        };
        let target = l.target.trim().to_string();
        let mut reject = |why: String| {
            left.push(format!("{rel}: ![[{target}]] ({why})"));
        };
        let Some(file) = resolve_drawing(files, &target) else {
            reject("drawing not found".into());
            rejected += 1;
            continue;
        };
        // The embed (with its leading `!`) must be the whole line.
        let start = l.span.start.saturating_sub(1);
        let line_start = out[..start].rfind('\n').map_or(0, |i| i + 1);
        let mut line_end = out[l.span.end..]
            .find('\n')
            .map_or(out.len(), |i| l.span.end + i);
        if out[..line_end].ends_with('\r') {
            line_end -= 1;
        }
        if out[line_start..line_end].trim() != out[start..l.span.end].trim() {
            reject("not alone on its line".into());
            rejected += 1;
            continue;
        }
        let json = match read(file)
            .map_err(|e| e.to_string())
            .and_then(|md| drawing_json(file, &md))
        {
            Ok(j) => j,
            Err(e) => {
                reject(e);
                rejected += 1;
                continue;
            }
        };
        match note_ops::embed_drawing(&out, line_start..line_end, &json) {
            Some((t, _)) => {
                out = t;
                converted += 1;
            }
            None => {
                reject("frontmatter could not take the drawing".into());
                rejected += 1;
            }
        }
    }
    (out, converted, left)
}

/// Copy the vault at `src` into the new dex `dest` (see the module docs).
pub fn import_obsidian(src: &Path, dest: &Path) -> Result<Report, String> {
    if !src.is_dir() {
        return Err(format!("{} is not a folder", src.display()));
    }
    let (csrc, cdest) = (canon(src), canon(dest));
    if cdest.starts_with(&csrc) || csrc.starts_with(&cdest) {
        return Err("Choose a new dex folder outside the Obsidian vault".into());
    }
    if dest.exists() {
        let mut entries = std::fs::read_dir(dest).map_err(|e| e.to_string())?;
        if entries.any(|e| e.is_ok_and(|e| !hidden(&e.file_name()))) {
            return Err(format!(
                "{} is not empty: choose a new folder",
                dest.display()
            ));
        }
    }
    let mut report = Report::default();
    let mut files = Vec::new();
    walk(src, src, &mut files, &mut report.skipped_hidden).map_err(|e| e.to_string())?;
    let read = |rel: &str| std::fs::read_to_string(src.join(rel));
    for rel in &files {
        let from = src.join(rel);
        let to = dest.join(rel);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let is_note =
            rel.to_lowercase().ends_with(".md") && !rel.to_lowercase().ends_with(".excalidraw.md");
        let written = if is_note {
            match std::fs::read_to_string(&from) {
                Ok(text) => {
                    let (out, n, left) = convert_note(rel, &text, &files, &read);
                    report.drawings_converted += n;
                    report.drawings_left.extend(left);
                    report.notes += 1;
                    std::fs::write(&to, &out).map(|()| out.len() as u64)
                }
                // Not UTF-8: copy the bytes untouched.
                Err(_) => std::fs::copy(&from, &to),
            }
        } else {
            report.other_files += 1;
            std::fs::copy(&from, &to)
        };
        report.bytes += written.map_err(|e| format!("{rel}: {e}"))?;
    }
    // Copies get today as their creation date: keep the vault's dates.
    match glyphdex_core::Vault::open(dest)
        .and_then(|v| glyphdex_core::note_order::recover_created(&v, Some(src)))
    {
        Ok(n) => report.dates_kept = n,
        Err(e) => eprintln!("glyphdex: creation dates not kept: {e}"),
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    /// A small Obsidian Excalidraw file with a plain `json` block.
    fn excalidraw_md() -> String {
        let scene = r#"{"type":"excalidraw","version":2,"source":"obsidian","elements":[{"id":"r","type":"rectangle","x":0,"y":0,"width":40,"height":20}],"appState":{}}"#;
        format!("---\nexcalidraw-plugin: parsed\n---\n# Drawing\n```json\n{scene}\n```\n%%\n")
    }

    fn vault() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let w = |p: &str, t: &[u8]| {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w(".obsidian/app.json", b"{}");
        w(".DS_Store", b"x");
        w("Excalidraw/flow.excalidraw.md", excalidraw_md().as_bytes());
        w("Excalidraw/flow.excalidraw.light.svg", b"<svg/>");
        w(
            "assets/plain.excalidraw",
            br#"{"type":"excalidraw","version":2,"elements":[],"appState":{}}"#,
        );
        w("assets/pic.png", &[0x89, b'P', b'N', b'G']);
        w(
            "Notes/Plan.md",
            b"---\ntags: [x]\n---\n# Plan\n\n![[flow.excalidraw|800]]\n\ninline ![[flow]] here\n\n![[flow]]\n\n![[flow.excalidraw.light.svg]]\n\n![[pic.png]]\n\n![[missing.excalidraw]]\n\n![[elsewhere/plain.excalidraw]]\n",
        );
        w("Top.md", b"no embeds\n");
        d
    }

    #[test]
    fn copies_visible_files_and_converts_drawing_embeds() {
        let src = vault();
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("My dex");
        let before = std::fs::read(src.path().join("Notes/Plan.md")).unwrap();
        let r = import_obsidian(src.path(), &dest).unwrap();
        assert_eq!(r.notes, 2);
        assert_eq!(r.other_files, 4, "two drawing sources, an svg, a png");
        assert_eq!(
            r.drawings_converted, 3,
            "flow twice, and plain.excalidraw by name"
        );
        assert_eq!(r.drawings_left.len(), 2, "{:?}", r.drawings_left);
        assert!(r.drawings_left.iter().any(|w| w.contains("not alone")));
        assert!(r.drawings_left.iter().any(|w| w.contains("not found")));
        assert_eq!(r.skipped_hidden, [".DS_Store", ".obsidian"]);
        assert_eq!(
            r.dates_kept, r.notes,
            "every copied note keeps its creation date"
        );
        let created =
            glyphdex_core::note_order::Created::load(&glyphdex_core::Vault::open(&dest).unwrap());
        let born = std::fs::metadata(src.path().join("Notes/Plan.md"))
            .unwrap()
            .created()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(created.get("Notes/Plan.md"), Some(born));
        assert!(!dest.join(".obsidian").exists());
        assert!(dest.join("assets/pic.png").exists());
        assert!(
            dest.join("Excalidraw/flow.excalidraw.md").exists(),
            "originals kept"
        );

        let plan = std::fs::read_to_string(dest.join("Notes/Plan.md")).unwrap();
        assert!(plan.contains("# Plan\n\n{canvas: drawing}\n"), "{plan}");
        assert!(plan.contains("\n{canvas: drawing-2}\n"), "{plan}");
        assert!(plan.contains("inline ![[flow]] here"));
        assert!(plan.contains("![[flow.excalidraw.light.svg]]") && plan.contains("![[pic.png]]"));
        let note = Note::parse(&plan);
        let fm = note.frontmatter.expect("frontmatter");
        assert_eq!(fm.canvases.len(), 3);
        assert!(note.tags.iter().any(|t| t.name == "x"), "tags kept");
        // The vault itself is untouched.
        assert_eq!(
            std::fs::read(src.path().join("Notes/Plan.md")).unwrap(),
            before
        );
    }

    #[test]
    fn refuses_unsafe_destinations() {
        let src = vault();
        assert!(
            import_obsidian(src.path(), &src.path().join("dex")).is_err(),
            "inside the vault"
        );
        assert!(
            import_obsidian(&src.path().join("Notes"), src.path()).is_err(),
            "around the vault"
        );
        #[cfg(unix)]
        {
            // A not-yet-existing destination reached through a symlink.
            let links = tempfile::tempdir().unwrap();
            let link = links.path().join("link");
            std::os::unix::fs::symlink(src.path(), &link).unwrap();
            assert!(
                import_obsidian(src.path(), &link.join("a/b/dex")).is_err(),
                "inside the vault through a symlink"
            );
        }
        let full = tempfile::tempdir().unwrap();
        std::fs::write(full.path().join("x.md"), "x").unwrap();
        assert!(
            import_obsidian(src.path(), full.path())
                .unwrap_err()
                .contains("not empty")
        );
        let empty = tempfile::tempdir().unwrap();
        assert!(
            import_obsidian(src.path(), empty.path()).is_ok(),
            "an empty folder is fine"
        );
    }
}
