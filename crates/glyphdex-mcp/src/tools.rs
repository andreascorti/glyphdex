//! The tools, over one vault. Each returns the text shown to the assistant,
//! or an error message it can act on (a wrong path, a missing heading...).
//!
//! Safety rules, all enforced here and tested:
//! - every path stays inside the vault: no `..`, no absolute paths, no hidden
//!   segments (`.obsidian`, `.git`), no symlink leading outside;
//! - only `.md` notes are read or written;
//! - existing text is never replaced: tools create new notes or add to
//!   existing ones (sections, tasks, drawings), and every write is atomic;
//! - `--read-only` turns every write tool into an error.

use std::path::Path;

use crate::graph_tools::GraphCache;
use crate::privacy::Privacy;
use crate::provenance;
use chrono::NaiveDate;
use glyphdex_core::okf::{self, AssetRef, IndexEntry, Sidecar, TypeRules};
use glyphdex_core::vault::NoteFile;
use glyphdex_core::{Index, Note, Vault, edit_view, note_ops};
use glyphdex_draw::layout::{self, Intent};
use serde_json::{Value, json};

/// Largest content a single call may add.
const MAX_CONTENT: usize = 512 * 1024;

/// Reads `--type-rules`: a JSON array of `{folder, type}`.
pub fn load_type_rules(path: &Path) -> Result<TypeRules, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let list = v
        .as_array()
        .ok_or("expected a JSON array of {folder, type}")?;
    let mut rules = Vec::new();
    for r in list {
        let get = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
        match (get("folder"), get("type")) {
            (Some(f), Some(t)) => rules.push((f, t)),
            _ => return Err("each rule needs string `folder` and `type`".into()),
        }
    }
    Ok(TypeRules::new(rules))
}

pub struct Tools {
    pub(crate) vault: Vault,
    index: Option<Index>,
    pub(crate) read_only: bool,
    type_rules: TypeRules,
    pub(crate) privacy: Privacy,
    pub(crate) cache: GraphCache,
}

type Out = Result<String, String>;

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{key}` (string) is required"))
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// `Area/Plan`, `Area/Plan.md` -> `Area/Plan.md`; rejects anything that is
/// not a plain, visible path inside the vault.
pub fn note_path(raw: &str) -> Result<String, String> {
    let p = raw.trim().trim_start_matches("./").replace('\\', "/");
    if p.is_empty() || p.starts_with('/') {
        return Err(format!("`{raw}` is not a dex path: use e.g. `Folder/Note`"));
    }
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.starts_with('.') {
            return Err(format!(
                "`{raw}`: path segments cannot be empty, `..` or hidden"
            ));
        }
        if seg.contains(':') || seg.chars().any(char::is_control) {
            return Err(format!(
                "`{raw}`: names cannot contain `:` or control characters"
            ));
        }
    }
    Ok(if p.ends_with(".md") {
        p
    } else {
        format!("{p}.md")
    })
}

/// A folder argument: "" (or "/") for the root, else a visible vault path.
fn folder_path(raw: &str) -> Result<String, String> {
    let f = raw.trim().trim_matches('/');
    if f.is_empty() {
        return Ok(String::new());
    }
    let as_note = note_path(f)?;
    Ok(as_note.trim_end_matches(".md").to_string())
}

fn check_content(s: &str) -> Result<(), String> {
    if s.len() > MAX_CONTENT {
        return Err(format!("content is over {} KB", MAX_CONTENT / 1024));
    }
    Ok(())
}

/// Markdown heading level and text of a line, outside code fences.
fn heading_of(line: &str) -> Option<(usize, String)> {
    let t = line.trim_end();
    let hashes = t.len() - t.trim_start_matches('#').len();
    ((1..=6).contains(&hashes) && t[hashes..].starts_with(' '))
        .then(|| (hashes, t[hashes..].trim().to_lowercase()))
}

/// Byte offset where the section under `heading` ends (before the next
/// heading of the same or a higher level, or at the end of the text), in the
/// body after any frontmatter. `heading` is `## Name` or just `Name`.
pub fn section_end(text: &str, heading: &str) -> Option<usize> {
    let want_level = heading.trim().len() - heading.trim().trim_start_matches('#').len();
    let want = heading.trim().trim_start_matches('#').trim().to_lowercase();
    let body = Note::parse(text)
        .blocks
        .iter()
        .find(|b| b.kind == glyphdex_core::BlockKind::Frontmatter)
        .map_or(0, |b| b.span.end);
    let mut pos = body;
    let mut level = None;
    let mut fence = false;
    for line in text[body..].split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        } else if !fence && let Some((l, name)) = heading_of(line) {
            match level {
                Some(open) if l <= open => return Some(pos),
                None if name == want && (want_level == 0 || want_level == l) => level = Some(l),
                _ => {}
            }
        }
        pos += line.len();
    }
    level.map(|_| text.len())
}

/// Insert `block` (lines, no surrounding blank lines) at byte `at`: as its
/// own paragraph, or glued to the list above when `glue_list` and the
/// previous line is a list item.
fn insert_block(text: &str, at: usize, block: &str, glue_list: bool) -> String {
    let (before, after) = text.split_at(at);
    let mut head = before.trim_end_matches(['\n', '\r', ' ', '\t']).to_string();
    let last = head.rsplit('\n').next().unwrap_or("").trim_start();
    let list_above = last.starts_with("- ") || last.starts_with("* ");
    if !head.is_empty() {
        head.push_str(if glue_list && list_above {
            "\n"
        } else {
            "\n\n"
        });
    }
    let rest = after.trim_start_matches(['\n', '\r']);
    let tail = if rest.is_empty() {
        "\n".to_string()
    } else {
        format!("\n\n{rest}")
    };
    format!("{head}{}{tail}", block.trim_end())
}

impl Tools {
    pub fn new(vault: Vault, read_only: bool) -> Self {
        Self {
            vault,
            index: None,
            read_only,
            type_rules: TypeRules::default(),
            privacy: Privacy::default(),
            cache: GraphCache::default(),
        }
    }

    /// Folders hidden from every tool (`agent_blocked_folders`, `--blocked-folder`).
    pub fn with_privacy(mut self, privacy: Privacy) -> Self {
        self.privacy = privacy;
        self
    }

    /// The notes agents may see: the scan without blocked folders.
    pub(crate) fn visible_files(&self) -> Result<Vec<NoteFile>, String> {
        let mut files = self.vault.scan().map_err(|e| e.to_string())?;
        files.retain(|f| !self.privacy.is_blocked(&f.rel));
        Ok(files)
    }

    /// Folder to OKF type rules (`--type-rules`), used by the okf tools.
    pub fn with_type_rules(mut self, rules: TypeRules) -> Self {
        self.type_rules = rules;
        self
    }

    /// Records an event in the note's sidecar. A failure never fails the
    /// tool call: it comes back as a sentence to append to the result.
    fn record_event(&self, rel: &str, agent: &str, kind: &str, summary: &str) -> String {
        let go = || -> std::io::Result<()> {
            let mut sc = Sidecar::load(&self.vault, rel)?;
            sc.record_event(&provenance::now(), agent, kind, summary);
            sc.save(&self.vault, rel)
        };
        match go() {
            Ok(()) => String::new(),
            Err(e) => format!(" (note: the OKF sidecar event was not recorded: {e})"),
        }
    }

    /// Sidecar event for an edit of an existing note, unless the note carries
    /// its own `generated` block (then the frontmatter already says who).
    fn record_edit(
        &self,
        rel: &str,
        before: &str,
        agent: &str,
        kind: &str,
        summary: &str,
    ) -> String {
        if provenance::has_generated(before) {
            String::new()
        } else {
            self.record_event(rel, agent, kind, summary)
        }
    }

    pub(crate) fn writable(&self) -> Result<(), String> {
        if self.read_only {
            Err("the glyphdex server runs read-only (--read-only)".into())
        } else {
            Ok(())
        }
    }

    /// Absolute path of `rel`, refusing symlinks that lead out of the vault.
    pub(crate) fn inside(&self, rel: &str) -> Result<std::path::PathBuf, String> {
        self.privacy.check(rel)?;
        let abs = self.vault.resolve(rel).map_err(|e| e.to_string())?;
        let root = self
            .vault
            .root()
            .canonicalize()
            .map_err(|e| e.to_string())?;
        // The deepest existing ancestor must resolve inside the vault.
        let mut probe: &Path = &abs;
        while !probe.exists() {
            probe = probe.parent().ok_or("invalid path")?;
        }
        let real = probe.canonicalize().map_err(|e| e.to_string())?;
        if !real.starts_with(&root) {
            return Err(format!("`{rel}` leads outside the dex"));
        }
        // A symlink inside the vault, or a different letter case on a case
        // insensitive disk, must not reach a blocked folder either.
        if let Ok(inner) = real.strip_prefix(&root)
            && self
                .privacy
                .is_blocked(&inner.to_string_lossy().replace('\\', "/"))
        {
            return Err(self.privacy.refusal(rel));
        }
        Ok(abs)
    }

    fn read(&self, rel: &str) -> Result<String, String> {
        let abs = self.inside(rel)?;
        if !abs.is_file() {
            return Err(format!(
                "no note at `{rel}` (use list_notes or search_notes to find it)"
            ));
        }
        self.vault
            .read(rel)
            .map_err(|e| format!("cannot read `{rel}`: {e}"))
    }

    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        self.writable()?;
        self.inside(rel)?;
        self.vault
            .write_atomic(rel, text)
            .map_err(|e| format!("cannot write `{rel}`: {e}"))
    }

    // ----- read tools ----------------------------------------------------

    pub fn list_notes(&self, args: &Value) -> Out {
        let folder = folder_path(opt_str(args, "folder").unwrap_or(""))?;
        self.privacy.check(&folder)?;
        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
        let mut files = self.visible_files()?;
        files.retain(|f| folder.is_empty() || f.rel.starts_with(&format!("{folder}/")));
        files.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns));
        let total = files.len();
        let mut out: Vec<String> = files.iter().take(limit).map(|f| f.rel.clone()).collect();
        if total > out.len() {
            out.push(format!(
                "... {} more (raise `limit` or pass `folder`)",
                total - out.len()
            ));
        }
        Ok(format!(
            "{total} notes{}, most recently changed first:\n{}",
            if folder.is_empty() {
                String::new()
            } else {
                format!(" in {folder}")
            },
            out.join("\n")
        ))
    }

    /// The note as the user edits it: drawing payloads are left out (listed
    /// by id instead), so the text stays readable.
    pub fn read_note(&self, args: &Value) -> Out {
        let rel = note_path(str_arg(args, "path")?)?;
        let text = self.read(&rel)?;
        let (view, _) = edit_view::split(&text);
        let drawings: Vec<String> = Note::parse(&text)
            .frontmatter
            .map(|f| f.canvases.into_iter().map(|c| c.id).collect())
            .unwrap_or_default();
        let mut out = format!("# path: {rel}\n");
        if !drawings.is_empty() {
            out.push_str(&format!(
                "# drawings (shown as {{canvas: id}} lines): {}\n",
                drawings.join(", ")
            ));
        }
        out.push('\n');
        out.push_str(&view);
        Ok(out)
    }

    /// The index, created on first use and brought up to date with the dex.
    pub(crate) fn synced_index(&mut self) -> Result<&Index, String> {
        if self.index.is_none() {
            self.index = Some(Index::open_in_memory().map_err(|e| e.to_string())?);
        }
        let ix = self.index.as_mut().expect("just set");
        ix.sync(&self.vault)
            .map_err(|e| format!("indexing failed: {e}"))?;
        Ok(ix)
    }

    pub fn search_notes(&mut self, args: &Value) -> Out {
        let query = str_arg(args, "query")?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .min(100) as usize;
        if self.index.is_none() {
            self.index = Some(Index::open_in_memory().map_err(|e| e.to_string())?);
        }
        let ix = self.index.as_mut().expect("just set");
        ix.sync(&self.vault)
            .map_err(|e| format!("indexing failed: {e}"))?;
        // Blocked notes are dropped after the search, so ask for more first.
        let ask = if self.privacy.is_empty() { limit } else { 500 };
        let mut hits = ix
            .search(query, ask)
            .map_err(|e| format!("bad query `{query}` ({e}); try plain words"))?;
        hits.retain(|h| !self.privacy.is_blocked(&h.path));
        hits.truncate(limit);
        if hits.is_empty() {
            return Ok(format!("no notes match `{query}`"));
        }
        Ok(hits
            .iter()
            .map(|h| format!("{} ({})\n  {}", h.path, h.title, h.snippet))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// The generated `index.md` of a folder: its notes (by title) and its
    /// subfolders, from the OKF concepts.
    pub fn okf_index(&self, args: &Value) -> Out {
        let folder = folder_path(opt_str(args, "folder").unwrap_or(""))?;
        if !folder.is_empty() {
            self.inside(&folder)?;
        }
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let files = self.visible_files()?;
        let mut notes: Vec<IndexEntry> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        for f in files.iter().filter(|f| f.rel.starts_with(&prefix)) {
            let rest = &f.rel[prefix.len()..];
            if let Some((dir, _)) = rest.split_once('/') {
                if !dirs.iter().any(|d| d == dir) {
                    dirs.push(dir.to_string());
                }
                continue;
            }
            let Ok(text) = self.vault.read(&f.rel) else {
                continue;
            };
            let c = self.concept(&f.rel, &text);
            notes.push(IndexEntry {
                section: None,
                title: c.frontmatter.title.clone().unwrap_or_default(),
                url: format!("/{}", f.rel).replace('#', "%23"),
                description: c.frontmatter.description.clone(),
            });
        }
        if notes.is_empty() && dirs.is_empty() {
            return Err(format!(
                "no notes in `{folder}` (use list_notes to find folders)"
            ));
        }
        notes.sort_by_key(|e| e.title.to_lowercase());
        dirs.sort_by_key(|d| d.to_lowercase());
        let mut entries: Vec<IndexEntry> = dirs
            .into_iter()
            .map(|d| IndexEntry {
                section: Some("Folders".into()),
                url: format!("/{prefix}{d}/"),
                title: d,
                description: None,
            })
            .collect();
        for mut n in notes {
            n.section = Some("Notes".into());
            entries.push(n);
        }
        let name = folder.rsplit('/').next().unwrap_or("");
        Ok(okf::render_index(name, &entries, folder.is_empty()))
    }

    fn concept(&self, rel: &str, text: &str) -> okf::OkfConcept {
        let note = Note::parse(text);
        let sc = Sidecar::load(&self.vault, rel).ok();
        okf::concept_for(rel, &note, &self.type_rules, sc.as_ref())
    }

    /// The note as an OKF concept: derived frontmatter, body with wikilinks
    /// translated to markdown links, then the assets it references.
    pub fn okf_read(&self, args: &Value) -> Out {
        let rel = note_path(str_arg(args, "path")?)?;
        let text = self.read(&rel)?;
        let c = self.concept(&rel, &text);
        let files = self.visible_files()?;
        let resolver = okf::resolver_for(&files);
        let (body, assets) = okf::translate_body(&c.body, &rel, &resolver);
        let mut out = format!("{}{body}", c.frontmatter.to_block());
        if !assets.is_empty() {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("\nReferenced assets:\n");
            for a in &assets {
                match a {
                    AssetRef::Image { target, .. } => {
                        out.push_str(&format!("- image: {target}\n"));
                    }
                    AssetRef::Drawing(id) => out.push_str(&format!("- drawing: {id}\n")),
                }
            }
        }
        Ok(out)
    }

    // ----- write tools ---------------------------------------------------

    pub fn create_note(&self, args: &Value) -> Out {
        self.writable()?;
        let agent = provenance::agent(args)?;
        let sources = provenance::sources(args)?;
        let rel = note_path(str_arg(args, "path")?)?;
        let content = opt_str(args, "content").unwrap_or("");
        check_content(content)?;
        if self.inside(&rel)?.exists() {
            return Err(format!(
                "`{rel}` already exists; use append_section to add to it, or pick another name"
            ));
        }
        let tags: Vec<String> = match args.get("tags") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|t| {
                    let t = t
                        .as_str()
                        .ok_or("tags must be strings")?
                        .trim()
                        .trim_start_matches('#');
                    if t.is_empty()
                        || t.contains(char::is_whitespace)
                        || t.contains([',', '[', ']'])
                    {
                        Err(format!("tag `{t}`: no spaces, commas or brackets"))
                    } else {
                        Ok(t.to_string())
                    }
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err("`tags` must be a list of strings".into()),
        };
        if !tags.is_empty() && content.starts_with("---") {
            return Err(
                "pass tags either in `tags` or in the content's frontmatter, not both".into(),
            );
        }
        let text = provenance::new_note(content, &tags, &agent, &provenance::now(), &sources);
        self.write(&rel, &text)?;
        let note = self.record_event(&rel, &agent, "created", "note created");
        Ok(format!("created {rel}{note}"))
    }

    pub fn append_section(&self, args: &Value) -> Out {
        self.writable()?;
        let agent = provenance::agent(args)?;
        let rel = note_path(str_arg(args, "path")?)?;
        let content = str_arg(args, "content")?;
        check_content(content)?;
        if content.trim().is_empty() {
            return Err("`content` is empty".into());
        }
        let text = self.read(&rel)?;
        let (out, where_) = match opt_str(args, "heading") {
            Some(h) => match section_end(&text, h) {
                Some(at) => (
                    insert_block(&text, at, content, false),
                    format!("at the end of \u{201c}{h}\u{201d}"),
                ),
                None => {
                    let h = if h.trim_start().starts_with('#') {
                        h.trim().to_string()
                    } else {
                        format!("## {}", h.trim())
                    };
                    (
                        insert_block(
                            &text,
                            text.len(),
                            &format!("{h}\n\n{}", content.trim()),
                            false,
                        ),
                        format!("as a new section {h}"),
                    )
                }
            },
            None => (
                insert_block(&text, text.len(), content, false),
                "at the end".to_string(),
            ),
        };
        let out = provenance::refresh_generated(&out, &agent, &provenance::now());
        self.write(&rel, &out)?;
        let note = self.record_edit(
            &rel,
            &text,
            &agent,
            "append_section",
            &format!("added {where_}"),
        );
        Ok(format!("added to {rel} {where_}{note}"))
    }

    pub fn add_task(&self, args: &Value) -> Out {
        self.writable()?;
        let agent = provenance::agent(args)?;
        // No `path`: a generic task for the Inbox shown on Home (hidden file).
        let to_inbox = opt_str(args, "path").is_none();
        let rel = if to_inbox {
            glyphdex_core::inbox::INBOX_REL.to_string()
        } else {
            note_path(str_arg(args, "path")?)?
        };
        let desc = str_arg(args, "text")?.trim();
        if desc.is_empty() || desc.contains('\n') {
            return Err("`text` must be one non-empty line".into());
        }
        let date = |k: &str| -> Result<Option<NaiveDate>, String> {
            opt_str(args, k)
                .map(|d| {
                    NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d")
                        .map_err(|_| format!("`{k}` must be YYYY-MM-DD, got `{d}`"))
                })
                .transpose()
        };
        let (due, scheduled) = (date("due")?, date("scheduled")?);
        let prio = match opt_str(args, "priority") {
            None => "",
            Some("highest") => " 🔺",
            Some("high") => " ⏫",
            Some("medium") => " 🔼",
            Some("low") => " 🔽",
            Some("lowest") => " ⏬",
            Some(p) => {
                return Err(format!(
                    "priority `{p}`: use highest, high, medium, low or lowest"
                ));
            }
        };
        let mut line = format!("- [ ] {desc}{prio}");
        if let Some(d) = scheduled {
            line.push_str(&format!(" ⏳ {d}"));
        }
        if let Some(d) = due {
            line.push_str(&format!(" 📅 {d}"));
        }
        let text = if to_inbox {
            self.vault.read(&rel).unwrap_or_default()
        } else {
            self.read(&rel)?
        };
        let out = match opt_str(args, "heading") {
            _ if to_inbox => glyphdex_core::inbox::with_task(&text, &line),
            Some(h) => match section_end(&text, h) {
                Some(at) => insert_block(&text, at, &line, true),
                None => {
                    let h = if h.trim_start().starts_with('#') {
                        h.trim().to_string()
                    } else {
                        format!("## {}", h.trim())
                    };
                    insert_block(&text, text.len(), &format!("{h}\n\n{line}"), false)
                }
            },
            None => insert_block(&text, text.len(), &line, true),
        };
        // Verify the Tasks parser sees exactly one more task with this text.
        let before = Note::parse(&text).tasks.len();
        let after = Note::parse(&out);
        let found = after
            .tasks
            .iter()
            .any(|t| t.description.trim() == desc && t.due == due);
        if after.tasks.len() != before + 1 || !found {
            return Err("the task line would not parse as a task; nothing written".into());
        }
        let out = provenance::refresh_generated(&out, &agent, &provenance::now());
        self.write(&rel, &out)?;
        if to_inbox {
            return Ok(format!("added task to the Inbox (shown on Home): {line}"));
        }
        let note = self.record_edit(
            &rel,
            &text,
            &agent,
            "add_task",
            &format!("added task: {desc}"),
        );
        Ok(format!("added task to {rel}: {line}{note}"))
    }

    pub fn insert_drawing(&self, args: &Value) -> Out {
        self.writable()?;
        let agent = provenance::agent(args)?;
        let rel = note_path(str_arg(args, "path")?)?;
        let intent: Intent =
            serde_json::from_value(args.get("intent").cloned().ok_or("`intent` is required")?)
                .map_err(|e| format!("invalid `intent`: {e}"))?;
        let scene =
            layout::layout(&intent).map_err(|e| format!("cannot lay out the drawing: {e}"))?;
        let json = serde_json::to_string(&scene).map_err(|e| e.to_string())?;
        check_content(&json)?;
        let text = self.read(&rel)?;
        let cursor = match opt_str(args, "heading") {
            Some(h) => Some(note_ops::heading_view_offset(&text, h).ok_or_else(|| {
                format!("no heading \u{201c}{h}\u{201d} in {rel}; omit `heading` to add the drawing at the end")
            })?),
            None => None,
        };
        let (out, id) = note_ops::insert_drawing_with(&text, cursor, &json)
            .ok_or("could not add the drawing (is the note's frontmatter valid YAML?)")?;
        let out = provenance::refresh_generated(&out, &agent, &provenance::now());
        self.write(&rel, &out)?;
        let note = self.record_edit(
            &rel,
            &text,
            &agent,
            "insert_drawing",
            &format!("added drawing {id}"),
        );
        Ok(format!(
            "added drawing `{id}` to {rel} ({} boxes, {} arrows); the user can open and edit it in Glyphdex{note}",
            intent.nodes.len(),
            intent.edges.len()
        ))
    }

    /// Dispatch by tool name.
    pub fn call(&mut self, name: &str, args: &Value) -> Out {
        match name {
            "list_notes" => self.list_notes(args),
            "read_note" => self.read_note(args),
            "search_notes" => self.search_notes(args),
            "okf_index" => self.okf_index(args),
            "okf_read" => self.okf_read(args),
            "create_note" => self.create_note(args),
            "append_section" => self.append_section(args),
            "add_task" => self.add_task(args),
            "insert_drawing" => self.insert_drawing(args),
            "graph_overview" => self.graph_overview(args),
            "graph_neighbors" => self.graph_neighbors(args),
            "graph_unlinked_mentions" => self.graph_unlinked_mentions(args),
            "graph_similar" => self.graph_similar(args),
            "graph_propose" => self.graph_propose(args),
            "graph_mapping_plan" => self.graph_mapping_plan(args),
            "graph_mapping_mark" => self.graph_mapping_mark(args),
            "weekly_digest" => self.weekly_digest(args),
            other => Err(format!("unknown tool `{other}`")),
        }
    }
}

/// The `tools/list` entries.
pub fn definitions() -> Value {
    let path = json!({"type": "string", "description": "Dex path of the note, e.g. `Projects/Plan` (`.md` optional)"});
    let agent = json!({"type": "string", "description": "Who is writing, as `<producer>/<version>`, e.g. `kiro-crew/claude`. No spaces; never `human:` or `process:`. Defaults to `agent/unknown`. Recorded as OKF provenance (`generated.by`)."});
    let heading = |what: &str| json!({"type": "string", "description": format!("Heading such as `## Data flow` (or just `Data flow`). {what}")});
    let mut defs = json!([
        {
            "name": "list_notes",
            "description": "List notes in the Glyphdex dex, most recently changed first.",
            "inputSchema": {"type": "object", "properties": {
                "folder": {"type": "string", "description": "Only notes in this folder (dex path); omit for all"},
                "limit": {"type": "integer", "minimum": 1, "description": "Default 200"}
            }},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "read_note",
            "description": "Read a note's markdown. Drawings appear as `{canvas: id}` lines; their data is left out.",
            "inputSchema": {"type": "object", "properties": {"path": path}, "required": ["path"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "search_notes",
            "description": "Full-text search across the dex (SQLite FTS5: plain words, \"exact phrase\", prefix*).",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20"}
            }, "required": ["query"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "okf_index",
            "description": "The OKF `index.md` of a folder (root when `folder` is omitted): its subfolders and notes with titles and descriptions. Use it to browse the dex before reading notes.",
            "inputSchema": {"type": "object", "properties": {
                "folder": {"type": "string", "description": "Dex folder; omit for the root"}
            }},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "okf_read",
            "description": "A note as an OKF concept: derived frontmatter (type, title, description, tags, provenance), the body with [[wikilinks]] turned into markdown links, and a final list of referenced images and drawings.",
            "inputSchema": {"type": "object", "properties": {"path": path}, "required": ["path"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "create_note",
            "description": "Create a new markdown note. Fails if the note exists. Folders are created as needed. Use [[Note title]] for links and #tags inline. The note gets OKF frontmatter (`type: Note`, `generated`, `status: draft`): always pass `agent`, and pass `sources` when the note summarises other notes or web pages.",
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "content": {"type": "string", "description": "Markdown body. Do not repeat the title as a heading: Glyphdex shows the file name as the title"},
                "tags": {"type": "array", "items": {"type": "string"}, "description": "Frontmatter tags, without #"},
                "sources": {"type": "array", "description": "What the note is based on: dex note paths (e.g. `Projects/Plan`) or http(s) URLs. Each is a string or {resource, title?}; ids s1, s2... are assigned.", "items": {"anyOf": [
                    {"type": "string"},
                    {"type": "object", "properties": {"resource": {"type": "string"}, "title": {"type": "string"}}, "required": ["resource"]}
                ]}},
                "agent": agent.clone()
            }, "required": ["path"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false}
        },
        {
            "name": "append_section",
            "description": "Add markdown to an existing note without changing what is there: at the end, at the end of a section, or as a new section.",
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "content": {"type": "string", "description": "Markdown to add"},
                "heading": heading("Append to the end of that section; it is created at the end of the note if missing."),
                "agent": agent.clone()
            }, "required": ["path", "content"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false}
        },
        {
            "name": "add_task",
            "description": "Add a task (Obsidian Tasks format). With `path` it goes into that note; WITHOUT `path` it is a generic task for the Inbox, a hidden list that is not a note. Tasks with dates show on the Glyphdex Home and in the menu bar counts.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Note to add the task to. Omit for a generic Inbox task."},
                "text": {"type": "string", "description": "One line, e.g. `Send the review to Marine`"},
                "due": {"type": "string", "description": "YYYY-MM-DD"},
                "scheduled": {"type": "string", "description": "YYYY-MM-DD"},
                "priority": {"type": "string", "enum": ["highest", "high", "medium", "low", "lowest"]},
                "heading": heading("Add it under that section (created if missing); default: end of the note."),
                "agent": agent.clone()
            }, "required": ["text"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false}
        },
        {
            "name": "insert_drawing",
            "description": "Add an editable drawing (boxes and arrows) to a note. Describe nodes and edges; Glyphdex lays them out. Prefer this over ASCII art or mermaid when the user wants a diagram they can edit.",
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "intent": layout::intent_schema(),
                "heading": heading("Put the drawing right under that heading; default: end of the note."),
                "agent": agent
            }, "required": ["path", "intent"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false}
        }
    ]);
    if let Some(list) = defs.as_array_mut() {
        list.extend(
            crate::graph_tools::definitions()
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
        list.extend(
            crate::report_tools::definitions()
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
    }
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(files: &[(&str, &str)]) -> (tempfile::TempDir, Tools) {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        let v = Vault::open(d.path()).unwrap();
        (d, Tools::new(v, false))
    }

    fn read(d: &tempfile::TempDir, p: &str) -> String {
        std::fs::read_to_string(d.path().join(p)).unwrap()
    }

    #[test]
    fn paths_stay_inside_the_vault() {
        assert_eq!(note_path("Area/Plan").unwrap(), "Area/Plan.md");
        assert_eq!(note_path("./Plan.md").unwrap(), "Plan.md");
        for bad in [
            "",
            "/etc/x",
            "../x",
            "a/../b",
            ".obsidian/x",
            "a/.git/x",
            "a//b",
            "c:x",
        ] {
            assert!(note_path(bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_the_vault_are_refused() {
        let (d, t) = tools(&[("a.md", "a\n")]);
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("out")).unwrap();
        let r = t.create_note(&json!({"path": "out/evil", "content": "x"}));
        assert!(r.unwrap_err().contains("outside"));
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn create_note_writes_tags_and_never_overwrites() {
        let (d, t) = tools(&[("Old.md", "keep\n")]);
        let r = t.create_note(&json!({"path": "Ideas/New idea", "content": "# New idea\n\nbody", "tags": ["#ai", "glyph"]}));
        assert_eq!(r.unwrap(), "created Ideas/New idea.md");
        let text = read(&d, "Ideas/New idea.md");
        assert!(
            text.starts_with(
                "---\ntype: Note\ntags:\n  - ai\n  - glyph\ngenerated: { by: agent/unknown, at: "
            ),
            "{text}"
        );
        assert!(text.ends_with("---\n# New idea\n\nbody\n"), "{text}");
        let tags: Vec<String> = Note::parse(&read(&d, "Ideas/New idea.md"))
            .tags
            .iter()
            .map(|t| t.name.clone())
            .collect();
        assert!(tags.contains(&"ai".to_string()), "{tags:?}");
        assert!(
            t.create_note(&json!({"path": "Old", "content": "x"}))
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(read(&d, "Old.md"), "keep\n");
        assert!(
            t.create_note(&json!({"path": "T", "tags": ["two words"]}))
                .is_err()
        );
    }

    #[test]
    fn append_goes_to_the_end_of_the_named_section() {
        let (d, t) = tools(&[(
            "n.md",
            "# N\n\n## A\n\none\n\n### A.1\n\ndeep\n\n## B\n\nbee\n",
        )]);
        t.append_section(&json!({"path": "n", "heading": "## A", "content": "two"}))
            .unwrap();
        assert_eq!(
            read(&d, "n.md"),
            "# N\n\n## A\n\none\n\n### A.1\n\ndeep\n\ntwo\n\n## B\n\nbee\n"
        );
        t.append_section(&json!({"path": "n", "heading": "C", "content": "sea"}))
            .unwrap();
        assert!(read(&d, "n.md").ends_with("bee\n\n## C\n\nsea\n"));
        t.append_section(&json!({"path": "n", "content": "end"}))
            .unwrap();
        assert!(read(&d, "n.md").ends_with("sea\n\nend\n"));
        assert!(
            t.append_section(&json!({"path": "missing", "content": "x"}))
                .unwrap_err()
                .contains("no note")
        );
    }

    #[test]
    fn tasks_are_written_in_tasks_format_and_join_the_list() {
        let (d, t) = tools(&[("n.md", "# N\n\n## Todo\n\n- [ ] first\n\n## Later\n")]);
        let r = t.add_task(&json!({"path": "n", "text": "Ship it", "due": "2026-11-20", "priority": "high", "heading": "Todo"}));
        assert!(r.unwrap().contains("- [ ] Ship it ⏫ 📅 2026-11-20"));
        assert_eq!(
            read(&d, "n.md"),
            "# N\n\n## Todo\n\n- [ ] first\n- [ ] Ship it ⏫ 📅 2026-11-20\n\n## Later\n"
        );
        let task = Note::parse(&read(&d, "n.md"))
            .tasks
            .into_iter()
            .find(|t| t.description == "Ship it")
            .unwrap();
        assert_eq!(task.due, NaiveDate::from_ymd_opt(2026, 11, 20));
        assert!(
            t.add_task(&json!({"path": "n", "text": "x", "due": "20/11/2026"}))
                .is_err()
        );
        assert!(t.add_task(&json!({"path": "n", "text": "a\nb"})).is_err());
    }

    #[test]
    fn a_task_without_a_path_goes_to_the_hidden_inbox() {
        let (d, t) = tools(&[("n.md", "# N\n")]);
        let r = t
            .add_task(&json!({"text": "Renew the badge", "due": "2026-11-20", "priority": "high"}))
            .unwrap();
        assert!(r.contains("Inbox"), "{r}");
        let inbox = read(&d, ".glyphdex/inbox.md");
        assert!(
            inbox.ends_with("- [ ] Renew the badge ⏫ 📅 2026-11-20\n"),
            "{inbox}"
        );
        t.add_task(&json!({"text": "Second"})).unwrap();
        assert_eq!(Note::parse(&read(&d, ".glyphdex/inbox.md")).tasks.len(), 2);
        assert_eq!(read(&d, "n.md"), "# N\n", "no note touched");
        // It is not a note: the tools never list it.
        let l = t.list_notes(&json!({})).unwrap();
        assert!(l.starts_with("1 notes") && !l.contains(".glyphdex"), "{l}");
        // Still refused when the server is read-only, and a bad date is refused.
        assert!(
            t.add_task(&json!({"text": "x", "due": "tomorrow"}))
                .is_err()
        );
        let mut ro = Tools::new(Vault::open(d.path()).unwrap(), true);
        assert!(
            ro.call("add_task", &json!({"text": "x"}))
                .unwrap_err()
                .contains("read-only")
        );
    }

    #[test]
    fn drawings_are_laid_out_and_placed_under_the_heading() {
        let (d, t) = tools(&[("n.md", "# N\n\n## Flow\n\ntext\n")]);
        let intent = json!({
            "nodes": [{"id": "gw", "label": "Gateway"}, {"id": "w", "label": "Worker", "color": "green"}],
            "edges": [{"from": "gw", "to": "w", "label": "dispatch"}]
        });
        let r = t
            .insert_drawing(&json!({"path": "n", "intent": intent, "heading": "Flow"}))
            .unwrap();
        assert!(r.contains("2 boxes, 1 arrows"), "{r}");
        let text = read(&d, "n.md");
        assert!(
            text.contains("## Flow\n\n{canvas: drawing}\n\ntext"),
            "{text}"
        );
        let payload = glyphdex_core::canvas_payload::read_payload(&text, "drawing").unwrap();
        glyphdex_draw::schema::parse(&payload.to_string()).expect("a valid Excalidraw scene");
        // Bad intents come back as messages the assistant can fix.
        let bad =
            json!({"nodes": [{"id": "a", "label": "A"}], "edges": [{"from": "a", "to": "zz"}]});
        assert!(
            t.insert_drawing(&json!({"path": "n", "intent": bad}))
                .is_err()
        );
        assert!(
            t.insert_drawing(&json!({"path": "n", "intent": intent, "heading": "Nope"}))
                .is_err()
        );
    }

    #[test]
    fn read_note_hides_drawing_data() {
        let (_d, t) = tools(&[(
            "n.md",
            "---\ncanvases:\n  d: {\"type\":\"excalidraw\",\"elements\":[]}\n---\n# N\n\n{canvas: d}\n",
        )]);
        let r = t.read_note(&json!({"path": "n"})).unwrap();
        assert!(r.contains("drawings (shown as {canvas: id} lines): d"));
        assert!(!r.contains("excalidraw"), "{r}");
    }

    #[test]
    fn search_and_list_find_notes() {
        let (_d, mut t) = tools(&[
            ("a.md", "# Alpha\n\nrunes and glyphs\n"),
            ("Sub/b.md", "# Beta\n\nother\n"),
        ]);
        assert!(
            t.search_notes(&json!({"query": "glyphs"}))
                .unwrap()
                .contains("a.md")
        );
        assert!(
            t.search_notes(&json!({"query": "zebra"}))
                .unwrap()
                .contains("no notes match")
        );
        let l = t.list_notes(&json!({"folder": "Sub"})).unwrap();
        assert!(
            l.starts_with("1 notes in Sub") && l.contains("Sub/b.md"),
            "{l}"
        );
    }

    #[test]
    fn read_only_refuses_every_write() {
        let (d, _) = tools(&[("n.md", "n\n")]);
        let mut t = Tools::new(Vault::open(d.path()).unwrap(), true);
        for (name, args) in [
            ("create_note", json!({"path": "x"})),
            ("append_section", json!({"path": "n", "content": "x"})),
            ("add_task", json!({"path": "n", "text": "x"})),
            (
                "insert_drawing",
                json!({"path": "n", "intent": {"nodes": [{"id": "a", "label": "A"}]}}),
            ),
        ] {
            assert!(
                t.call(name, &args).unwrap_err().contains("read-only"),
                "{name}"
            );
        }
        assert!(t.call("read_note", &json!({"path": "n"})).is_ok());
        assert_eq!(read(&d, "n.md"), "n\n");
    }

    fn frontmatter_of(text: &str) -> serde_json::Value {
        let inner = text
            .strip_prefix("---\n")
            .unwrap()
            .split("\n---\n")
            .next()
            .unwrap();
        serde_yaml_ng::from_str(inner).expect("frontmatter parses as YAML")
    }

    #[test]
    fn an_agent_note_carries_okf_provenance() {
        let (d, t) = tools(&[("Plan.md", "# Plan\n")]);
        t.create_note(&json!({"path": "Sum", "content": "# S\n\ntext", "tags": ["ai"], "agent": "kiro-crew/claude",
            "sources": ["Plan", {"resource": "https://example.com/a#b", "title": "A: \"page\""}]}))
            .unwrap();
        let text = read(&d, "Sum.md");
        let fm = frontmatter_of(&text);
        assert_eq!(fm["type"], "Note");
        assert_eq!(fm["status"], "draft");
        assert_eq!(fm["tags"][0], "ai");
        assert_eq!(fm["generated"]["by"], "kiro-crew/claude");
        assert!(fm.get("verified").is_none());
        let at = fm["generated"]["at"].as_str().unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(at).is_ok(), "{at}");
        assert_eq!(fm["sources"][0]["id"], "s1");
        assert_eq!(fm["sources"][0]["resource"], "/Plan.md");
        assert_eq!(fm["sources"][1]["id"], "s2");
        assert_eq!(fm["sources"][1]["resource"], "https://example.com/a#b");
        assert_eq!(fm["sources"][1]["title"], "A: \"page\"");
        let keys: Vec<&str> = text
            .lines()
            .skip(1)
            .take_while(|l| *l != "---")
            .filter(|l| !l.starts_with([' ', '\t']))
            .map(|l| l.split(':').next().unwrap())
            .collect();
        assert_eq!(keys, ["type", "tags", "generated", "status", "sources"]);
        // Content that brings its own frontmatter gets the missing keys.
        t.create_note(
            &json!({"path": "Own", "content": "---\ntype: Decision\nowner: me\n---\nbody"}),
        )
        .unwrap();
        let fm = frontmatter_of(&read(&d, "Own.md"));
        assert_eq!(
            (
                fm["type"].as_str(),
                fm["owner"].as_str(),
                fm["status"].as_str()
            ),
            (Some("Decision"), Some("me"), Some("draft"))
        );
        assert!(read(&d, "Own.md").ends_with("---\nbody\n"));
    }

    #[test]
    fn agent_and_sources_are_validated() {
        let (d, t) = tools(&[]);
        for bad in [
            "human:andrea",
            "process:cron",
            "has space",
            "new\nline",
            "",
            &"x".repeat(81),
        ] {
            for tool in [
                "create_note",
                "append_section",
                "add_task",
                "insert_drawing",
            ] {
                let mut t2 = Tools::new(Vault::open(d.path()).unwrap(), false);
                let r = t2.call(
                    tool,
                    &json!({"path": "n", "agent": bad, "content": "x", "text": "x"}),
                );
                assert!(r.unwrap_err().contains("`agent`"), "{tool} {bad:?}");
            }
        }
        assert!(t.create_note(&json!({"path": "n", "agent": 3})).is_err());
        for bad in [
            "../x",
            "/abs/x",
            ".hidden/x",
            "ftp://h/x",
            "file:///etc/passwd",
            "http://",
            "a/../b",
            "javascript:1",
        ] {
            let r = t.create_note(&json!({"path": "n", "sources": [bad]}));
            assert!(r.is_err(), "{bad}");
        }
        assert!(
            t.create_note(&json!({"path": "n", "sources": "Plan"}))
                .is_err()
        );
        assert!(
            t.create_note(&json!({"path": "n", "sources": [{"title": "t"}]}))
                .is_err()
        );
        assert!(
            !d.path().join("n.md").exists(),
            "nothing written on a bad call"
        );
        t.create_note(&json!({"path": "ok", "agent": "kiro-crew/claude-4.5"}))
            .unwrap();
    }

    #[test]
    fn a_human_note_is_untouched_outside_the_added_text() {
        let human = "---\ntags:\n  - mine\n---\n# H\n\n## A\n\none\n";
        let (d, t) = tools(&[("h.md", human), ("plain.md", "# P\n")]);
        t.append_section(
            &json!({"path": "h", "heading": "A", "content": "two", "agent": "kiro-crew/x"}),
        )
        .unwrap();
        assert_eq!(
            read(&d, "h.md"),
            "---\ntags:\n  - mine\n---\n# H\n\n## A\n\none\n\ntwo\n"
        );
        t.add_task(&json!({"path": "plain", "text": "Do it", "agent": "kiro-crew/x"}))
            .unwrap();
        assert_eq!(read(&d, "plain.md"), "# P\n\n- [ ] Do it\n");
        t.insert_drawing(&json!({"path": "plain", "intent": {"nodes": [{"id": "a", "label": "A"}]}, "agent": "kiro-crew/x"})).unwrap();
        assert!(!read(&d, "plain.md").contains("generated"));
    }

    #[test]
    fn an_existing_generated_block_is_refreshed_and_nothing_else() {
        let flow = "---\ntype: Note\ngenerated: { by: old/1, at: 2020-01-01T00:00:00+00:00 }\nstatus: draft\n---\n# G\n";
        let block = "---\ntype: Note\ngenerated:\n  by: old/1\n  at: 2020-01-01T00:00:00+00:00\nverified:\n  - by: human:a\n    at: 2020-02-01T00:00:00+00:00\n---\n# G\n";
        let (d, _t) = tools(&[("f.md", flow), ("b.md", block)]);
        for tool in ["append_section", "add_task"] {
            let mut t2 = Tools::new(Vault::open(d.path()).unwrap(), false);
            for n in ["f", "b"] {
                t2.call(
                    tool,
                    &json!({"path": n, "content": "more", "text": "more", "agent": "new/2"}),
                )
                .unwrap();
            }
        }
        for (n, orig) in [("f.md", flow), ("b.md", block)] {
            let text = read(&d, n);
            let fm = frontmatter_of(&text);
            assert_eq!(fm["generated"]["by"], "new/2", "{n}");
            let at = fm["generated"]["at"].as_str().unwrap();
            assert!(
                chrono::DateTime::parse_from_rfc3339(at).is_ok() && !at.starts_with("2020"),
                "{at}"
            );
            let strip = |s: &str| {
                s.lines()
                    .filter(|l| {
                        !l.contains("by: old")
                            && !l.contains("by: new")
                            && !l.contains("at: 2")
                            && !l.contains("generated: {")
                    })
                    .take_while(|l| *l != "# G")
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            assert_eq!(strip(&text), strip(orig), "{n}");
            assert!(text.contains("more"));
        }
        assert!(
            read(&d, "b.md").contains("  - by: human:a\n    at: 2020-02-01"),
            "verified kept"
        );
        assert!(!read(&d, "f.md").contains("verified"));
    }

    #[test]
    fn okf_read_translates_links_and_lists_assets() {
        let (_d, t) = tools(&[
            (
                "Arch/Alpha.md",
                "# Alpha\n\nSee [[Beta]] and [[Nope]] and `[[Beta]]`.\n\n![[pic.png]]\n",
            ),
            ("Arch/Beta.md", "---\ntype: Decision\n---\nBeta text\n"),
        ]);
        let t = t.with_type_rules(TypeRules::new(vec![(
            "Arch".into(),
            "Architecture Note".into(),
        )]));
        let a = t.okf_read(&json!({"path": "Arch/Alpha"})).unwrap();
        assert!(
            a.starts_with("---\ntype: Architecture Note\ntitle: Alpha\n"),
            "{a}"
        );
        assert!(a.contains("[Beta](/Arch/Beta.md)"), "{a}");
        assert!(a.contains("Nope") && !a.contains("[[Nope]]"), "{a}");
        assert!(a.contains("`[[Beta]]`"), "code is not translated: {a}");
        assert!(a.ends_with("Referenced assets:\n- image: pic.png\n"), "{a}");
        let b = t.okf_read(&json!({"path": "Arch/Beta"})).unwrap();
        assert!(b.starts_with("---\ntype: Decision\n"), "own type wins: {b}");
        assert!(!b.contains("Referenced assets"));
    }

    #[test]
    fn okf_index_lists_folders_and_notes_sorted() {
        let (_d, t) = tools(&[
            ("Zed.md", "Last note\n"),
            ("Arch/Beta.md", "Beta text\n"),
            ("Arch/alpha.md", "Alpha text\n"),
            ("Arch/Deep/C.md", "c\n"),
            (".hidden/H.md", "h\n"),
        ]);
        let root = t.okf_index(&json!({})).unwrap();
        assert_eq!(
            root,
            "---\nokf_version: \"0.2\"\n---\n\n# Folders\n\n* [Arch](/Arch/)\n\n# Notes\n\n* [Zed](/Zed.md) - Last note\n"
        );
        let arch = t.okf_index(&json!({"folder": "Arch"})).unwrap();
        assert_eq!(
            arch,
            "# Folders\n\n* [Deep](/Arch/Deep/)\n\n# Notes\n\n* [alpha](/Arch/alpha.md) - Alpha text\n* [Beta](/Arch/Beta.md) - Beta text\n"
        );
        assert!(t.okf_index(&json!({"folder": ".hidden"})).is_err());
        assert!(t.okf_index(&json!({"folder": "../x"})).is_err());
        assert!(t.okf_index(&json!({"folder": "Missing"})).is_err());
        assert!(t.okf_read(&json!({"path": "../x"})).is_err());
        assert!(t.okf_read(&json!({"path": ".hidden/H"})).is_err());
    }

    #[test]
    fn okf_tools_work_read_only() {
        let (d, _) = tools(&[("a.md", "x\n")]);
        let t = Tools::new(Vault::open(d.path()).unwrap(), true);
        assert!(t.okf_index(&json!({})).is_ok());
        assert!(t.okf_read(&json!({"path": "a"})).is_ok());
    }

    fn events(d: &tempfile::TempDir, rel: &str) -> Vec<String> {
        let v: Value =
            serde_json::from_str(&read(d, &format!(".glyphdex/okf/{rel}.json"))).unwrap();
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                format!(
                    "{}:{}",
                    e["by"].as_str().unwrap(),
                    e["kind"].as_str().unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn writes_record_sidecar_events_and_leave_the_note_alone() {
        let human = "---\ntags: [a]\n---\n# H\n\n- [ ] one\n";
        let (d, t) = tools(&[("h.md", human)]);
        t.append_section(&json!({"path": "h", "content": "more", "agent": "kiro-crew/x"}))
            .unwrap();
        t.add_task(&json!({"path": "h", "text": "two", "agent": "kiro-crew/x"}))
            .unwrap();
        t.insert_drawing(&json!({"path": "h", "agent": "kiro-crew/y", "intent": {"nodes": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}], "edges": [{"from": "a", "to": "b"}]}})).unwrap();
        assert_eq!(
            events(&d, "h.md"),
            [
                "kiro-crew/x:append_section",
                "kiro-crew/x:add_task",
                "kiro-crew/y:insert_drawing"
            ]
        );
        let after = read(&d, "h.md");
        assert!(after.starts_with("---\ntags: [a]\ncanvases:\n"), "{after}");
        assert!(!after.contains("generated"));
        t.create_note(&json!({"path": "n", "agent": "kiro-crew/x"}))
            .unwrap();
        assert_eq!(events(&d, "n.md"), ["kiro-crew/x:created"]);
        // The Inbox is not a note: no sidecar for it.
        t.add_task(&json!({"text": "inbox"})).unwrap();
        assert!(!d.path().join(".glyphdex/okf/.glyphdex").exists());
    }

    #[test]
    fn a_note_with_generated_gets_no_sidecar_event() {
        let (d, t) = tools(&[(
            "g.md",
            "---\ntype: Note\ngenerated: { by: a/1, at: 2026-01-01T00:00:00+00:00 }\n---\nx\n",
        )]);
        t.append_section(&json!({"path": "g", "content": "y"}))
            .unwrap();
        assert!(!d.path().join(".glyphdex").exists());
    }

    #[test]
    fn a_sidecar_failure_does_not_fail_the_call() {
        let (d, t) = tools(&[("h.md", "# H\n")]);
        // A file where the sidecar folder should be: every sidecar write fails.
        std::fs::write(d.path().join(".glyphdex"), "not a dir").unwrap();
        let r = t
            .append_section(&json!({"path": "h", "content": "more"}))
            .unwrap();
        assert!(
            r.starts_with("added to h.md at the end")
                && r.contains("sidecar event was not recorded"),
            "{r}"
        );
        assert_eq!(read(&d, "h.md"), "# H\n\nmore\n");
        let r = t.create_note(&json!({"path": "c"})).unwrap();
        assert!(
            r.starts_with("created c.md") && r.contains("not recorded"),
            "{r}"
        );
    }

    #[test]
    fn every_tool_has_a_schema() {
        let defs = definitions();
        let names: Vec<&str> = defs
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), 17);
        for n in names {
            let mut t = tools(&[]).1;
            if let Err(e) = t.call(n, &json!({})) {
                assert!(!e.contains("unknown tool"), "{n}: {e}");
            }
        }
    }
}
