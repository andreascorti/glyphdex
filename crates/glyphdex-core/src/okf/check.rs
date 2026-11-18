//! OKF v0.2 conformance (section 11): frontmatter parses, `type` is non empty,
//! reserved files are well formed. Broken links and unknown keys are never
//! violations.

use std::fs;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViolationKind {
    /// Unreadable file (I/O or not UTF-8).
    Unreadable,
    /// Concept without a parseable YAML frontmatter mapping.
    Frontmatter,
    /// Concept whose `type` is missing or empty.
    MissingType,
    /// `index.md` or `log.md` breaking sections 8 or 9.
    Reserved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Path relative to the bundle root.
    pub path: String,
    pub kind: ViolationKind,
    pub message: String,
}

/// Checks every `.md` file under `dir` (hidden entries skipped). The root
/// `index.md` may carry `okf_version`; no other frontmatter in index/log files.
pub fn check_bundle(dir: &Path) -> Vec<Violation> {
    let mut files = Vec::new();
    collect(dir, &mut files);
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let rel = f
            .strip_prefix(dir)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut push = |kind, message: String| {
            out.push(Violation {
                path: rel.clone(),
                kind,
                message,
            });
        };
        let text = match fs::read(&f).map(String::from_utf8) {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                push(ViolationKind::Unreadable, e.to_string());
                continue;
            }
            Err(e) => {
                push(ViolationKind::Unreadable, e.to_string());
                continue;
            }
        };
        let root = !rel.contains('/');
        match name.as_str() {
            "index.md" => {
                for m in check_index(&text, root) {
                    push(ViolationKind::Reserved, m);
                }
            }
            "log.md" => {
                for m in check_log(&text) {
                    push(ViolationKind::Reserved, m);
                }
            }
            _ => match split_frontmatter(&text) {
                None => push(ViolationKind::Frontmatter, "no frontmatter block".into()),
                Some((yaml, _)) => match serde_yaml_ng::from_str::<Value>(yaml) {
                    Ok(Value::Mapping(m)) => {
                        let ok = match m.get("type") {
                            Some(Value::String(s)) => !s.trim().is_empty(),
                            Some(Value::Number(_) | Value::Bool(_)) => true,
                            _ => false,
                        };
                        if !ok {
                            push(ViolationKind::MissingType, "`type` missing or empty".into());
                        }
                    }
                    Ok(_) => push(
                        ViolationKind::Frontmatter,
                        "frontmatter is not a mapping".into(),
                    ),
                    Err(e) => push(ViolationKind::Frontmatter, format!("invalid YAML: {e}")),
                },
            },
        }
    }
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => collect(&p, out),
            Ok(t) if t.is_file() && p.extension().is_some_and(|x| x == "md") => out.push(p),
            _ => {}
        }
    }
}

/// `(yaml, rest)` for a text starting with a `---` line, closed by `---`/`...`.
fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            return Some((&rest[..pos], &rest[pos + line.len()..]));
        }
        pos += line.len();
    }
    None
}

fn is_link_bullet(line: &str) -> bool {
    let t = line.trim_start();
    (t.starts_with("* [") || t.starts_with("- [")) && t.contains("](")
}

fn check_index(text: &str, root: bool) -> Vec<String> {
    let mut errs = Vec::new();
    let mut body = text;
    if text.starts_with("---") {
        match split_frontmatter(text) {
            Some((yaml, rest)) => {
                body = rest;
                let keys_ok = matches!(
                    serde_yaml_ng::from_str::<Value>(yaml),
                    Ok(Value::Mapping(m)) if m.keys().all(|k| k.as_str() == Some("okf_version"))
                );
                if !root || !keys_ok {
                    errs.push("index.md may only carry `okf_version`, and only at the root".into());
                }
            }
            None => errs.push("unterminated frontmatter".into()),
        }
    }
    let mut in_section = false;
    for (i, line) in body.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with('#') {
            in_section = true;
        } else if !in_section {
            errs.push(format!("line {}: entry before the first heading", i + 1));
        } else if !is_link_bullet(t) {
            errs.push(format!("line {}: expected `* [Title](url)`", i + 1));
        }
    }
    if !in_section {
        errs.push("no section heading".into());
    }
    errs
}

fn is_iso_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn check_log(text: &str) -> Vec<String> {
    let mut errs = Vec::new();
    if text.starts_with("---") {
        errs.push("log.md has no frontmatter".into());
    }
    let mut prev: Option<&str> = None;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || (t.starts_with("# ") && !t.starts_with("## ")) {
            continue;
        }
        if let Some(d) = t.strip_prefix("## ") {
            let d = d.trim();
            if !is_iso_date(d) {
                errs.push(format!("line {}: `{d}` is not a YYYY-MM-DD date", i + 1));
            } else if prev.is_some_and(|p| d >= p) {
                errs.push(format!("line {}: dates must be newest first", i + 1));
            }
            prev = Some(d);
        } else if prev.is_none() {
            errs.push(format!(
                "line {}: entry before the first date heading",
                i + 1
            ));
        } else if !(t.starts_with("* ") || t.starts_with("- ")) {
            errs.push(format!("line {}: expected a `* ` entry", i + 1));
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn bundle(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, c) in files {
            let path = d.path().join(p);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, c).unwrap();
        }
        d
    }

    fn kinds(d: &tempfile::TempDir) -> Vec<(String, ViolationKind)> {
        check_bundle(d.path())
            .into_iter()
            .map(|v| (v.path, v.kind))
            .collect()
    }

    #[test]
    fn a_conformant_bundle_has_no_violations() {
        let d = bundle(&[
            (
                "index.md",
                "---\nokf_version: \"0.2\"\n---\n\n# Index\n\n* [A](/a.md) - x\n",
            ),
            (
                "log.md",
                "# Directory Update Log\n\n## 2026-05-22\n* **Update**: x\n\n## 2026-05-15\n* **Init**: y\n",
            ),
            (
                "a.md",
                "---\ntype: Note\nunknown: 1\n---\nBroken [link](/nope.md)\n",
            ),
            ("sub/index.md", "# Sub\n\n* [B](/sub/b.md)\n"),
            ("sub/b.md", "---\ntype: Decision\n---\n"),
            (".hidden/x.md", "no frontmatter but hidden"),
            ("references/img.png", "bin"),
        ]);
        assert_eq!(check_bundle(d.path()), vec![]);
    }

    #[test]
    fn concept_violations() {
        let d = bundle(&[
            ("none.md", "just text\n"),
            ("empty.md", "---\ntype: ''\n---\n"),
            ("missing.md", "---\ntitle: x\n---\n"),
            ("bad.md", "---\nkey: [oops\n---\n"),
            ("list.md", "---\n- a\n---\n"),
            ("open.md", "---\ntype: Note\n"),
        ]);
        let mut k = kinds(&d);
        k.sort();
        use ViolationKind::*;
        let want = vec![
            ("bad.md", Frontmatter),
            ("empty.md", MissingType),
            ("list.md", Frontmatter),
            ("missing.md", MissingType),
            ("none.md", Frontmatter),
            ("open.md", Frontmatter),
        ];
        let mut want: Vec<_> = want.into_iter().map(|(p, k)| (p.to_string(), k)).collect();
        want.sort();
        assert_eq!(k, want);
    }

    #[test]
    fn reserved_file_violations() {
        let d = bundle(&[
            ("index.md", "---\ntype: Note\n---\n# I\n* [a](/a.md)\n"),
            (
                "sub/index.md",
                "---\nokf_version: \"0.2\"\n---\n# S\n* [a](/a.md)\n",
            ),
            ("other/index.md", "* [a](/a.md)\n"),
            (
                "log.md",
                "# L\n\n## 2026-05-15\n* a\n\n## 2026-05-22\n* b\n\n## May\n",
            ),
            ("a.md", "---\ntype: A\n---\n"),
        ]);
        let v = check_bundle(d.path());
        assert!(v.iter().all(|v| v.kind == ViolationKind::Reserved));
        let paths: Vec<&str> = v.iter().map(|v| v.path.as_str()).collect();
        for p in ["index.md", "sub/index.md", "other/index.md", "log.md"] {
            assert!(paths.contains(&p), "{p} in {paths:?}");
        }
        let log: Vec<_> = v.iter().filter(|v| v.path == "log.md").collect();
        assert_eq!(log.len(), 2, "{log:?}");
    }
}
