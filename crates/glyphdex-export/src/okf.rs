//! OKF v0.2 bundle export (docs/integrations/17-okf-plan.md section 4): the whole dex as
//! concept files plus `index.md`, `log.md` and `references/`, in a folder
//! beside the dex. Reads the dex, never writes to it.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use glyphdex_core::links::encode;
use glyphdex_core::okf::{
    AssetRef, IndexEntry, LogEntry, OKF_VERSION, Sidecar, TypeRules, Violation, check_bundle,
    concept_for, render_index, render_log, resolver_for, translate_body,
};
use glyphdex_core::{BlockKind, Note, Vault};

use crate::diagram;

/// Files this exporter wrote, one relative path per line, so a re-export can
/// remove exactly them. Hidden, so the conformance check skips it.
const MANIFEST: &str = ".glyphdex-okf-files";

#[derive(Debug, Default)]
pub struct OkfReport {
    /// The bundle folder.
    pub dir: PathBuf,
    pub notes: usize,
    /// Copied images plus rendered drawings.
    pub assets: usize,
    /// Embeds and drawings that could not be resolved or rendered.
    pub missing_assets: usize,
    /// Wikilinks that resolved to no note (left as plain text).
    pub unresolved_links: usize,
    pub violations: Vec<Violation>,
}

#[derive(Debug)]
pub enum OkfExportError {
    /// The destination is inside the dex, or the dex inside the destination.
    Overlap,
    Io(String),
}

impl std::fmt::Display for OkfExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Overlap => write!(
                f,
                "Choose a folder outside the dex: exports are copies for elsewhere"
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OkfExportError {}

impl From<io::Error> for OkfExportError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// Canonical path of `p`, also when its tail does not exist yet.
fn canon(p: &Path) -> PathBuf {
    match p.canonicalize() {
        Ok(c) => c,
        Err(_) => match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
                canon(parent).join(name)
            }
            _ => p.to_path_buf(),
        },
    }
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

fn url(path: &str) -> String {
    format!("/{}", encode(path.trim_start_matches('/')))
}

/// Finds the file behind an image embed: a path relative to the note or the
/// dex root, else the file of that name anywhere in the dex, shallowest first.
/// shortcut: mirrors the app's image resolver (glyphdex-app live_editor/images)
/// which this crate cannot depend on; unify when it moves into core.
struct Assets<'a> {
    root: &'a Path,
    by_name: Option<HashMap<String, Vec<PathBuf>>>,
}

impl<'a> Assets<'a> {
    fn walk(dir: &Path, depth: usize, out: &mut HashMap<String, Vec<PathBuf>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(t) = e.file_type() else { continue };
            if name.starts_with('.') {
                continue;
            }
            if t.is_dir() {
                if depth < 12 {
                    Self::walk(&e.path(), depth + 1, out);
                }
            } else if t.is_file() && !name.to_lowercase().ends_with(".md") {
                out.entry(name.to_lowercase()).or_default().push(e.path());
            }
        }
    }

    fn resolve(&mut self, note_dir: &Path, target: &str) -> Option<PathBuf> {
        if target.is_empty()
            || Path::new(target).is_absolute()
            || target.split('/').any(|c| c == "..")
        {
            return None;
        }
        for base in [note_dir, self.root] {
            let p = base.join(target);
            if p.is_file() {
                return Some(p);
            }
        }
        let root = self.root;
        let idx = self.by_name.get_or_insert_with(|| {
            let mut m = HashMap::new();
            Self::walk(root, 0, &mut m);
            m
        });
        let name = target.rsplit('/').next().unwrap_or(target).to_lowercase();
        let suffix = format!("/{}", target.to_lowercase());
        let mut hits: Vec<&PathBuf> = idx
            .get(&name)?
            .iter()
            .filter(|p| {
                !target.contains('/') || p.to_string_lossy().to_lowercase().ends_with(&suffix)
            })
            .collect();
        hits.sort_by_key(|p| (p.components().count(), (*p).clone()));
        hits.first().map(|p| (*p).clone())
    }
}

/// Rewrites image embeds and `{canvas: id}` lines of an already link
/// translated body. `image` and `drawing` return the replacement text, or
/// `None` to leave the source as is.
fn rewrite(
    body: &str,
    image: &mut dyn FnMut(&str) -> Option<String>,
    drawing: &mut dyn FnMut(&str) -> Option<String>,
) -> String {
    let note = Note::parse(&format!("\n{body}"));
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for l in note.links.iter().filter(|l| l.embed) {
        let (s, e) = (l.span.start - 1, l.span.end - 1);
        if s == 0 || body.as_bytes().get(s - 1) != Some(&b'!') {
            continue;
        }
        if let Some(r) = image(&l.target) {
            edits.push((s - 1, e, r));
        }
    }
    for b in &note.blocks {
        if let BlockKind::Canvas { id } = &b.kind
            && let Some(r) = drawing(id)
        {
            let raw = &note.source()[b.span.clone()];
            let indent = &raw[..raw.len() - raw.trim_start().len()];
            let eol = &raw[raw.trim_end().len()..];
            edits.push((
                b.span.start - 1,
                b.span.end - 1,
                format!("{indent}{r}{eol}"),
            ));
        }
    }
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0;
    for (s, e, r) in edits {
        if s < cursor || !body.is_char_boundary(s) || !body.is_char_boundary(e) {
            continue;
        }
        out.push_str(&body[cursor..s]);
        out.push_str(&r);
        cursor = e;
    }
    out.push_str(&body[cursor..]);
    out
}

fn remove_previous(out: &Path) -> io::Result<()> {
    let Ok(text) = fs::read_to_string(out.join(MANIFEST)) else {
        return Ok(());
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for rel in text.lines().filter(|l| !l.is_empty() && !l.contains("..")) {
        let p = out.join(rel);
        match fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let mut d = p.parent();
        while let Some(dir) = d.filter(|d| *d != out) {
            if !dirs.contains(&dir.to_path_buf()) {
                dirs.push(dir.to_path_buf());
            }
            d = dir.parent();
        }
    }
    // Deepest first; only empty folders go (remove_dir refuses the others).
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(d);
    }
    fs::remove_file(out.join(MANIFEST))
}

/// Exports the dex at `dex` as an OKF bundle into `<dest>/<dex name> (okf)`.
pub fn export_okf(
    dex: &Path,
    dest: &Path,
    rules: &TypeRules,
    now: DateTime<FixedOffset>,
) -> Result<OkfReport, OkfExportError> {
    let vault = Vault::open(dex)?;
    let root = vault.root().to_path_buf();
    let dest_c = canon(dest);
    if dest_c.starts_with(&root) || root.starts_with(&dest_c) {
        return Err(OkfExportError::Overlap);
    }
    let name = root
        .file_name()
        .map_or_else(|| "dex".into(), |n| n.to_string_lossy().into_owned());
    let out = dest_c.join(format!("{name} (okf)"));
    fs::create_dir_all(&out)?;
    remove_previous(&out)?;

    let files = vault.scan()?;
    let resolve = resolver_for(&files);
    let unresolved = Cell::new(0usize);
    let counting = |t: &str| {
        let r = resolve(t);
        if r.is_none() {
            unresolved.set(unresolved.get() + 1);
        }
        r
    };

    let mut written: Vec<String> = Vec::new();
    let mut report = OkfReport {
        dir: out.clone(),
        ..Default::default()
    };
    let mut assets = Assets {
        root: &root,
        by_name: None,
    };
    let mut copied: HashMap<PathBuf, String> = HashMap::new();
    let mut drawing_names: HashSet<String> = HashSet::new();
    let mut index: BTreeMap<String, Vec<IndexEntry>> = BTreeMap::new();
    let mut events: Vec<(String, LogEntry)> = Vec::new();

    let put = |rel: &str, bytes: &[u8], written: &mut Vec<String>| -> io::Result<()> {
        let p = out.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, bytes)?;
        written.push(rel.to_string());
        Ok(())
    };

    for f in &files {
        let rel = f.rel.as_str();
        let text = fs::read_to_string(root.join(rel))?;
        let note = Note::parse(&text);
        let sidecar = Sidecar::load(&vault, rel).unwrap_or_default();
        let concept = concept_for(rel, &note, rules, Some(&sidecar));
        let (body, refs) = translate_body(&concept.body, rel, &counting);
        let note_dir = root
            .join(rel)
            .parent()
            .map_or(root.clone(), Path::to_path_buf);

        // Resolve and copy every referenced image first (fallible I/O), then
        // rewrite the text in one pass.
        let mut image_urls: HashMap<String, Option<String>> = HashMap::new();
        for r in &refs {
            let AssetRef::Image { target, .. } = r else {
                continue;
            };
            if image_urls.contains_key(target) {
                continue;
            }
            let found = assets.resolve(&note_dir, target);
            let link = match found {
                Some(src) => {
                    let dest_rel = match copied.get(&src) {
                        Some(d) => d.clone(),
                        None => {
                            let d = format!(
                                "references/{}",
                                src.strip_prefix(&root)
                                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                                    .unwrap_or_else(|_| {
                                        src.file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned()
                                    })
                            );
                            put(&d, &fs::read(&src)?, &mut written)?;
                            report.assets += 1;
                            copied.insert(src, d.clone());
                            d
                        }
                    };
                    Some(format!("![{}]({})", stem(target), url(&dest_rel)))
                }
                None => None,
            };
            image_urls.insert(target.clone(), link);
        }
        let mut missing = 0usize;
        let stem_ = stem(rel).to_string();
        let mut drawing_links: HashMap<String, Option<String>> = HashMap::new();
        for r in &refs {
            let AssetRef::Drawing(id) = r else { continue };
            let payload = note
                .frontmatter
                .iter()
                .flat_map(|f| &f.canvases)
                .find(|c| &c.id == id);
            let svg = payload.and_then(|c| diagram::canvas_svg(id, &c.value).ok());
            let link = match svg {
                Some(svg) => {
                    let mut file = format!("{stem_}-{id}.svg");
                    if !drawing_names.insert(file.clone()) {
                        file =
                            format!("{}-{id}.svg", rel.trim_end_matches(".md").replace('/', "-"));
                        drawing_names.insert(file.clone());
                    }
                    let d = format!("references/drawings/{file}");
                    put(&d, svg.as_bytes(), &mut written)?;
                    report.assets += 1;
                    Some(format!("![{id}]({})", url(&d)))
                }
                None => {
                    missing += 1;
                    None
                }
            };
            drawing_links.insert(id.clone(), link);
        }
        let body = rewrite(
            &body,
            &mut |t| match image_urls.get(t) {
                Some(Some(link)) => Some(link.clone()),
                Some(None) => {
                    missing += 1;
                    Some(t.to_string())
                }
                None => None,
            },
            &mut |id| drawing_links.get(id).cloned().flatten(),
        );
        report.missing_assets += missing;

        put(
            rel,
            format!("{}{}", concept.frontmatter.to_block(), body).as_bytes(),
            &mut written,
        )?;
        report.notes += 1;

        let folder = rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        index.entry(folder).or_default().push(IndexEntry {
            section: None,
            title: stem_.clone(),
            url: url(rel),
            description: concept.frontmatter.description.clone(),
        });
        for e in &sidecar.events {
            if let Some(date) = e.at.get(..10).filter(|d| {
                d.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
            }) {
                events.push((
                    e.at.clone(),
                    LogEntry {
                        date: date.to_string(),
                        kind: e.kind.clone(),
                        text: format!("{}: {} ([{stem_}]({}))", e.by, e.summary, url(rel)),
                    },
                ));
            }
        }
    }

    // A folder lists its notes and its subfolders (every ancestor of a note).
    let folders: Vec<String> = index.keys().cloned().collect();
    for f in folders {
        let mut p = f.as_str();
        while let Some((parent, child)) = p.rsplit_once('/') {
            let list = index.entry(parent.to_string()).or_default();
            let u = format!("{}/", url(p));
            if !list.iter().any(|e| e.url == u) {
                list.push(IndexEntry {
                    section: None,
                    title: child.to_string(),
                    url: u,
                    description: None,
                });
            }
            p = parent;
        }
        if !p.is_empty() {
            let list = index.entry(String::new()).or_default();
            let u = format!("{}/", url(p));
            if !list.iter().any(|e| e.url == u) {
                list.push(IndexEntry {
                    section: None,
                    title: p.to_string(),
                    url: u,
                    description: None,
                });
            }
        }
    }
    index.entry(String::new()).or_default();
    for (folder, mut entries) in index {
        entries.sort_by_key(|e| e.title.to_lowercase());
        let rel = if folder.is_empty() {
            "index.md".to_string()
        } else {
            format!("{folder}/index.md")
        };
        let label = folder.rsplit('/').next().unwrap_or("");
        put(
            &rel,
            render_index(label, &entries, folder.is_empty()).as_bytes(),
            &mut written,
        )?;
    }

    events.sort_by(|a, b| a.0.cmp(&b.0));
    let mut log: Vec<LogEntry> = vec![LogEntry {
        date: now.format("%Y-%m-%d").to_string(),
        kind: "Update".into(),
        text: format!(
            "Exported {} notes from {name} as OKF {OKF_VERSION}",
            report.notes
        ),
    }];
    log.extend(events.into_iter().map(|(_, e)| e));
    put("log.md", render_log(&log).as_bytes(), &mut written)?;

    report.unresolved_links = unresolved.get();
    fs::write(out.join(MANIFEST), written.join("\n"))?;
    report.violations = check_bundle(&out);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const DRAWING: &str = "---\ncanvases:\n  d: {\"type\":\"excalidraw\",\"version\":2,\"elements\":[{\"id\":\"r\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":40,\"height\":20}],\"appState\":{}}\n---\n# Plan\n\nIntro text.\n\n{canvas: d}\n";

    fn now() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-17T14:00:00+01:00").unwrap()
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn dex() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(
            r,
            "Alpha.md",
            "Alpha links [[Beta]] and [[Nope]].\n\n```\n[[Beta]]\n```\n\n![[pic.png]] ![[gone.png]]\n",
        );
        write(r, "Area/Beta.md", "---\ntype: Decision\n---\nBeta body.\n");
        write(r, "Area/Plan.md", DRAWING);
        write(r, "Area/Plan.excalidraw.md", "drawing data");
        write(r, ".hidden/Secret.md", "secret");
        fs::write(r.join("pic.png"), b"\x89PNG fake").unwrap();
        write(
            r,
            ".glyphdex/okf/Alpha.md.json",
            r#"{"events":[{"at":"2026-11-10T09:00:00+01:00","by":"claude/1","kind":"Update","summary":"added section"}]}"#,
        );
        d
    }

    fn run(d: &Path, dest: &Path) -> OkfReport {
        export_okf(d, dest, &TypeRules::default(), now()).unwrap()
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn exports_concepts_assets_index_and_log() {
        let d = dex();
        let out = tempfile::tempdir().unwrap();
        let rep = run(d.path(), out.path());
        let name = d.path().file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(rep.dir, canon(out.path()).join(format!("{name} (okf)")));
        let b = &rep.dir;
        assert_eq!(rep.notes, 3);
        assert_eq!(rep.unresolved_links, 1);
        assert_eq!(rep.missing_assets, 1);
        assert_eq!(rep.assets, 2, "pic.png and the drawing");
        assert!(rep.violations.is_empty(), "{:?}", rep.violations);

        let alpha = read(&b.join("Alpha.md"));
        assert!(
            alpha.starts_with("---\n") && alpha.contains("type: Note"),
            "{alpha}"
        );
        // Links translated, unresolved left as text, code fence untouched.
        assert!(alpha.contains("[Beta](/Area/Beta.md)"), "{alpha}");
        assert!(alpha.contains("and Nope."), "{alpha}");
        assert!(alpha.contains("```\n[[Beta]]\n```"), "{alpha}");
        // Image copied and linked, missing image left as plain text.
        assert!(alpha.contains("![pic.png](/references/pic.png)"), "{alpha}");
        assert!(alpha.contains(" gone.png"), "{alpha}");
        assert!(!alpha.contains("![[gone.png]]"), "{alpha}");
        assert_eq!(
            fs::read(b.join("references/pic.png")).unwrap(),
            b"\x89PNG fake"
        );

        // Drawing rendered, canvases key absent, line replaced.
        let plan = read(&b.join("Area/Plan.md"));
        assert!(!plan.contains("canvases"), "{plan}");
        assert!(
            plan.contains("![d](/references/drawings/Plan-d.svg)"),
            "{plan}"
        );
        assert!(!plan.contains("{canvas:"), "{plan}");
        assert!(read(&b.join("references/drawings/Plan-d.svg")).contains("<svg"));
        assert!(read(&b.join("Area/Beta.md")).contains("type: Decision"));

        // Hidden folders and excalidraw wrappers skipped.
        assert!(!b.join(".hidden").exists());
        assert!(!b.join("Area/Plan.excalidraw.md").exists());

        let root_index = read(&b.join("index.md"));
        assert!(root_index.contains("okf_version: \"0.2\""), "{root_index}");
        assert!(root_index.contains("* [Alpha](/Alpha.md)"), "{root_index}");
        assert!(root_index.contains("* [Area](/Area/)"), "{root_index}");
        let area = read(&b.join("Area/index.md"));
        assert!(
            area.find("[Beta]").unwrap() < area.find("[Plan]").unwrap(),
            "{area}"
        );
        assert!(area.contains("Beta body."), "{area}");

        let log = read(&b.join("log.md"));
        assert!(log.contains("## 2026-11-17"), "{log}");
        assert!(log.contains("Exported 3 notes"), "{log}");
        assert!(log.contains("## 2026-11-10"), "{log}");
        assert!(
            log.contains("claude/1: added section ([Alpha](/Alpha.md))"),
            "{log}"
        );
    }

    #[test]
    fn re_export_replaces_only_its_own_files() {
        let d = dex();
        let out = tempfile::tempdir().unwrap();
        let rep = run(d.path(), out.path());
        fs::write(rep.dir.join("mine.txt"), "keep").unwrap();
        fs::remove_file(d.path().join("Area/Plan.md")).unwrap();
        write(
            d.path(),
            "Area/Beta.md",
            "---\ntype: Decision\n---\nBeta v2.\n",
        );
        let again = run(d.path(), out.path());
        assert_eq!(again.dir, rep.dir);
        assert_eq!(read(&rep.dir.join("mine.txt")), "keep");
        assert!(!rep.dir.join("Area/Plan.md").exists());
        assert!(!rep.dir.join("references/drawings").exists());
        assert!(read(&rep.dir.join("Area/Beta.md")).contains("Beta v2."));
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
        assert!(again.violations.is_empty());
    }

    #[test]
    fn refuses_overlapping_destinations() {
        let d = dex();
        let inside = d.path().join("Area");
        assert!(matches!(
            export_okf(d.path(), &inside, &TypeRules::default(), now()),
            Err(OkfExportError::Overlap)
        ));
        assert!(matches!(
            export_okf(d.path(), d.path(), &TypeRules::default(), now()),
            Err(OkfExportError::Overlap)
        ));
        let parent = d.path().parent().unwrap();
        assert!(matches!(
            export_okf(d.path(), parent, &TypeRules::default(), now()),
            Err(OkfExportError::Overlap)
        ));
        assert!(!d.path().join("Area/dex (okf)").exists());
    }

    #[test]
    fn source_notes_are_untouched() {
        let d = dex();
        let before = read(&d.path().join("Area/Plan.md"));
        run(d.path(), tempfile::tempdir().unwrap().path());
        assert_eq!(read(&d.path().join("Area/Plan.md")), before);
    }
}
