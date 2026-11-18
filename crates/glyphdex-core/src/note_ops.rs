//! Pure note operations behind "New note" and "Insert drawing": naming a new
//! note file, and adding an empty drawing (frontmatter payload plus a
//! `{canvas: id}` line) to a note. Unit tested; the workspace only wires them.

use crate::{BlockKind, Note, vault::NoteFile};

/// Payload of a freshly inserted, empty drawing.
pub const EMPTY_DRAWING: &str =
    r#"{"type":"excalidraw","version":2,"source":"glyphdex","elements":[],"appState":{}}"#;

/// Folder part of a vault-relative note path ("" for the root).
pub fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Vault-relative path for a new note called `name` in `folder`, not clashing
/// with `existing` (compared case-insensitively, as on macOS). Rejects names
/// that are empty, hidden, or would escape the folder.
pub fn new_note_rel<'a>(
    existing: impl IntoIterator<Item = &'a str>,
    folder: &str,
    name: &str,
) -> Result<String, String> {
    let name = name.trim();
    let name = name.strip_suffix(".md").unwrap_or(name).trim();
    if name.is_empty() {
        return Err("Give the note a name".into());
    }
    if name.starts_with('.') {
        return Err("A note name cannot start with a dot".into());
    }
    if name.contains(['/', '\\', ':']) || name.chars().any(char::is_control) {
        return Err("A note name cannot contain / \\ : or control characters".into());
    }
    let taken: std::collections::HashSet<String> =
        existing.into_iter().map(str::to_lowercase).collect();
    let path = |n: &str| {
        if folder.is_empty() {
            format!("{n}.md")
        } else {
            format!("{folder}/{n}.md")
        }
    };
    let mut candidate = path(name);
    let mut i = 2;
    while taken.contains(&candidate.to_lowercase()) {
        candidate = path(&format!("{name} {i}"));
        i += 1;
    }
    Ok(candidate)
}

/// Name of a fresh note before the user types its title.
pub const UNTITLED: &str = "Untitled";

/// The editable title of a note: its file name without `.md`.
pub fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// Check a user-typed note name; returns it without `.md` and surrounding
/// spaces.
fn clean_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    let name = name.strip_suffix(".md").unwrap_or(name).trim();
    if name.is_empty() {
        return Err("Give the note a name".into());
    }
    if name.starts_with('.') {
        return Err("A note name cannot start with a dot".into());
    }
    if name.contains(['/', '\\', ':']) || name.chars().any(char::is_control) {
        return Err("A note name cannot contain / \\ : or control characters".into());
    }
    Ok(name)
}

fn taken_except<'a>(existing: impl IntoIterator<Item = &'a str>, except: &str) -> Vec<String> {
    let except = except.to_lowercase();
    existing
        .into_iter()
        .map(str::to_lowercase)
        .filter(|e| *e != except)
        .collect()
}

fn join_folder(folder: &str, file: &str) -> String {
    if folder.is_empty() {
        file.to_string()
    } else {
        format!("{folder}/{file}")
    }
}

/// New path for renaming `old_rel` to `name` in the same folder. `Ok(old)`
/// when nothing changes; an error when another note already has that name.
pub fn rename_rel<'a>(
    existing: impl IntoIterator<Item = &'a str>,
    old_rel: &str,
    name: &str,
) -> Result<String, String> {
    let name = clean_name(name)?;
    let new = join_folder(folder_of(old_rel), &format!("{name}.md"));
    if new == old_rel {
        return Ok(new);
    }
    // A case-only rename (plan -> Plan) is fine; another note is not.
    if taken_except(existing, old_rel).contains(&new.to_lowercase()) {
        return Err(format!(
            "A note named \u{201c}{name}\u{201d} already exists here"
        ));
    }
    Ok(new)
}

/// New path for moving `old_rel` into `folder` ("" for the vault root).
pub fn move_rel<'a>(
    existing: impl IntoIterator<Item = &'a str>,
    old_rel: &str,
    folder: &str,
) -> Result<String, String> {
    let file = old_rel.rsplit('/').next().unwrap_or(old_rel);
    let new = join_folder(folder, file);
    if new == old_rel {
        return Ok(new);
    }
    if taken_except(existing, old_rel).contains(&new.to_lowercase()) {
        let place = if folder.is_empty() {
            "the vault root"
        } else {
            folder
        };
        return Err(format!(
            "{place} already has a note named \u{201c}{}\u{201d}",
            stem(old_rel)
        ));
    }
    Ok(new)
}

/// Rewrite the wikilinks in `text` that point at `old_rel` (resolved against
/// the vault `files` as they were before the rename) so they point at
/// `new_rel`. Title links (`[[Plan]]`) get the new title; path links
/// (`[[Area/Plan]]`) get the new path. Headings and aliases are kept.
/// Returns `None` when nothing changed.
pub fn relink(text: &str, files: &[NoteFile], old_rel: &str, new_rel: &str) -> Option<String> {
    let old_idx = files.iter().position(|f| f.rel == old_rel)?;
    let note = Note::parse(text);
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for l in &note.links {
        if crate::links::resolve_link(files, &l.target) != Some(old_idx) {
            continue;
        }
        let raw = &text[l.span.clone()];
        let Some(inner) = raw.strip_prefix("[[") else {
            continue;
        };
        let end = inner.find(['#', '|', ']']).unwrap_or(inner.len());
        let written = &inner[..end];
        let target = written.trim();
        let new_target = if target.contains('/') {
            let p = new_rel.strip_suffix(".md").unwrap_or(new_rel);
            if target.ends_with(".md") {
                format!("{p}.md")
            } else {
                p.to_string()
            }
        } else if target.ends_with(".md") {
            format!("{}.md", stem(new_rel))
        } else {
            stem(new_rel).to_string()
        };
        if new_target == target {
            continue;
        }
        let start = l.span.start + 2;
        edits.push((start..start + written.len(), new_target));
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, t) in edits {
        out.replace_range(r, &t);
    }
    Some(out)
}

// ----- folders ---------------------------------------------------------------

/// Name of a freshly created folder before the user types its name.
pub const NEW_FOLDER: &str = "New folder";

/// Check a user-typed folder name (same rules as note names, no `.md`).
fn clean_folder_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the folder a name".into());
    }
    if name.starts_with('.') {
        return Err("A folder name cannot start with a dot".into());
    }
    if name.contains(['/', '\\', ':']) || name.chars().any(char::is_control) {
        return Err("A folder name cannot contain / \\ : or control characters".into());
    }
    Ok(name)
}

/// Last path segment of a vault path.
pub fn base_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Vault path for a new folder `name` inside `parent` ("" for the root),
/// numbered (`New folder 2`, ...) while `exists` says the path is taken.
pub fn new_folder_rel(
    parent: &str,
    name: &str,
    exists: impl Fn(&str) -> bool,
) -> Result<String, String> {
    let name = clean_folder_name(name)?;
    let mut candidate = join_folder(parent, name);
    let mut i = 2;
    while exists(&candidate) {
        candidate = join_folder(parent, &format!("{name} {i}"));
        i += 1;
    }
    Ok(candidate)
}

/// New path for renaming folder `old` to `name` in the same parent. `Ok(old)`
/// when nothing changes; an error when that name is taken (`exists`), except
/// a case-only rename of the same folder.
pub fn rename_folder_rel(
    old: &str,
    name: &str,
    exists: impl Fn(&str) -> bool,
) -> Result<String, String> {
    let name = clean_folder_name(name)?;
    let new = join_folder(folder_of(old), name);
    if new == old {
        return Ok(new);
    }
    if new.to_lowercase() != old.to_lowercase() && exists(&new) {
        return Err(format!(
            "A folder named \u{201c}{name}\u{201d} already exists here"
        ));
    }
    Ok(new)
}

/// `rel` moved along with its folder `old_dir` renamed to `new_dir`; `None`
/// when `rel` is not inside `old_dir`.
pub fn rebase(rel: &str, old_dir: &str, new_dir: &str) -> Option<String> {
    let rest = rel.strip_prefix(old_dir)?.strip_prefix('/')?;
    Some(join_folder(new_dir, rest))
}

/// What becomes of the links to a deleted note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlink {
    /// `[[Plan|the plan]]` becomes `the plan`, `[[Plan]]` becomes `Plan`.
    PlainText,
    /// The link is taken out of the text.
    Remove,
}

/// Indexes (in `files`) of the notes `targets` (vault paths).
fn target_indexes(files: &[NoteFile], targets: &[String]) -> Vec<usize> {
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| targets.contains(&f.rel))
        .map(|(i, _)| i)
        .collect()
}

/// The links of `text` that resolve (against `files`) to one of `targets`.
fn links_to<'a>(
    note: &'a Note,
    files: &[NoteFile],
    targets: &[String],
) -> Vec<&'a crate::note::WikiLink> {
    let idx = target_indexes(files, targets);
    note.links
        .iter()
        .filter(|l| {
            !l.target.trim().is_empty()
                && crate::links::resolve_link(files, &l.target).is_some_and(|i| idx.contains(&i))
        })
        .collect()
}

/// How many links in `text` point at one of the notes `targets`.
pub fn count_links_to(text: &str, files: &[NoteFile], targets: &[String]) -> usize {
    links_to(&Note::parse(text), files, targets).len()
}

/// Rewrite every link of `text` that points at one of `targets` (notes about
/// to be deleted, resolved against `files` as they are before), `how` says
/// into what. Every other byte is kept. `None` when nothing changed.
pub fn unlink_many(
    text: &str,
    files: &[NoteFile],
    targets: &[String],
    how: Unlink,
) -> Option<String> {
    let note = Note::parse(text);
    let links = links_to(&note, files, targets);
    if links.is_empty() {
        return None;
    }
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for l in links {
        // An embed `![[x]]` goes with its `!`.
        let start = if l.embed && text[..l.span.start].ends_with('!') {
            l.span.start - 1
        } else {
            l.span.start
        };
        let mut range = start..l.span.end;
        let replacement = match how {
            Unlink::PlainText => {
                let shown = l.alias.as_deref().map(str::trim).filter(|a| !a.is_empty());
                let written = l.target.trim();
                shown
                    .unwrap_or_else(|| written.strip_suffix(".md").unwrap_or(written))
                    .to_string()
            }
            Unlink::Remove => {
                // Take one space with it, so no double space or space before
                // punctuation is left behind.
                let before_space = text[..range.start].ends_with(' ');
                let next = text[range.end..].chars().next();
                if before_space
                    && next
                        .is_none_or(|c| c == ' ' || c == '\n' || c == '\r' || ".,;:!?)".contains(c))
                {
                    range.start -= 1;
                } else if next == Some(' ')
                    && (range.start == 0 || text[..range.start].ends_with('\n'))
                {
                    range.end += 1;
                }
                String::new()
            }
        };
        edits.push((range, replacement));
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, t) in edits {
        out.replace_range(r, &t);
    }
    Some(out)
}

/// [`relink`] for several moves at once (a renamed folder moves every note
/// inside it). Each link resolves against `files` as they were before.
pub fn relink_many(text: &str, files: &[NoteFile], moves: &[(String, String)]) -> Option<String> {
    let mut out: Option<String> = None;
    for (old, new) in moves {
        let cur = out.as_deref().unwrap_or(text);
        if let Some(t) = relink(cur, files, old, new) {
            out = Some(t);
        }
    }
    out
}

/// A canvas id not used in `text` yet: `drawing`, `drawing-2`, ...
pub fn unique_canvas_id(text: &str) -> String {
    let used: Vec<String> = Note::parse(text)
        .frontmatter
        .map(|f| f.canvases.into_iter().map(|c| c.id).collect())
        .unwrap_or_default();
    let mut id = "drawing".to_string();
    let mut i = 2;
    while used.contains(&id) {
        id = format!("drawing-{i}");
        i += 1;
    }
    id
}

fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Add `id: json` to the frontmatter's `canvases:` map, creating the map or
/// the frontmatter when missing. Other bytes are left untouched.
fn add_payload(text: &str, id: &str, json: &str) -> Option<String> {
    let nl = line_ending(text);
    let note = Note::parse(text);
    let Some(fm) = note.frontmatter.as_ref() else {
        return Some(format!(
            "---{nl}canvases:{nl}  {id}: {json}{nl}---{nl}{text}"
        ));
    };
    if !fm.valid {
        return None;
    }
    let yaml = fm.yaml.clone();
    let lines: Vec<(usize, &str)> = {
        let mut out = Vec::new();
        let mut pos = yaml.start;
        for l in text[yaml.clone()].split_inclusive('\n') {
            out.push((pos, l));
            pos += l.len();
        }
        out
    };
    let indent = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    match lines.iter().position(|(_, l)| l.starts_with("canvases:")) {
        None => {
            // Append a new top-level key at the end of the YAML.
            let at = yaml.end;
            let sep = if at > 0 && !text[..at].ends_with('\n') {
                nl
            } else {
                ""
            };
            Some(format!(
                "{}{sep}canvases:{nl}  {id}: {json}{nl}{}",
                &text[..at],
                &text[at..]
            ))
        }
        Some(k) => {
            // After the last line belonging to `canvases:` (indented or blank).
            let mut end = k + 1;
            let mut child_indent = 2;
            let mut seen_child = false;
            while end < lines.len() {
                let l = lines[end].1;
                if !l.trim().is_empty() && indent(l) == 0 {
                    break;
                }
                if !seen_child && !l.trim().is_empty() {
                    child_indent = indent(l);
                    seen_child = true;
                }
                end += 1;
            }
            let at = lines.get(end).map_or(yaml.end, |(p, _)| *p);
            let sep = if !text[..at].ends_with('\n') { nl } else { "" };
            let pad = " ".repeat(child_indent.max(1));
            Some(format!(
                "{}{sep}{pad}{id}: {json}{nl}{}",
                &text[..at],
                &text[at..]
            ))
        }
    }
}

/// Insert the `{canvas: id}` paragraph into the editor view of a note, after
/// the line holding `cursor` (or at the end when `None`), never inside the
/// view's frontmatter.
fn insert_placeholder(view: &str, cursor: Option<usize>, id: &str) -> String {
    let nl = line_ending(view);
    let fm_end = Note::parse(view)
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)
        .map_or(0, |b| b.span.end);
    let at = match cursor {
        Some(c) => {
            let c = c.min(view.len());
            let c = (0..=c)
                .rev()
                .find(|&i| view.is_char_boundary(i))
                .unwrap_or(0);
            let eol = view[c..].find('\n').map_or(view.len(), |i| c + i + 1);
            eol.max(fm_end)
        }
        None => view.len(),
    };
    let (before, after) = view.split_at(at);
    // A paragraph of its own: blank line before (unless at the start of the
    // body) and after.
    let mut lead = String::new();
    if !before.is_empty() && at > fm_end {
        if !before.ends_with('\n') {
            lead.push_str(nl);
        }
        if !before.ends_with(&format!("{nl}{nl}")) {
            lead.push_str(nl);
        }
    }
    let trail = if after.is_empty() || after.starts_with(nl) {
        // At the end, or a blank line already follows: one newline is enough.
        nl.to_string()
    } else {
        format!("{nl}{nl}")
    };
    format!("{before}{lead}{{canvas: {id}}}{trail}{after}")
}

/// Replace the line at byte range `line` of the full note `text` (an
/// embed such as `![[plan.excalidraw]]`, without its line break) with a
/// `{canvas: id}` placeholder and store `json` (one-line Excalidraw scene) in
/// the frontmatter. Used when importing an Obsidian vault. `None` when the
/// line is inside the frontmatter, the frontmatter is invalid, or the
/// result does not verify.
pub fn embed_drawing(
    text: &str,
    line: std::ops::Range<usize>,
    json: &str,
) -> Option<(String, String)> {
    if json.contains('\n') || line.end > text.len() || text[line.clone()].contains('\n') {
        return None;
    }
    let fm_end = Note::parse(text)
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)
        .map_or(0, |b| b.span.end);
    if line.start < fm_end {
        return None;
    }
    let id = unique_canvas_id(text);
    let indent =
        &text[line.clone()][..text[line.clone()].len() - text[line.clone()].trim_start().len()];
    let replaced = format!(
        "{}{indent}{{canvas: {id}}}{}",
        &text[..line.start],
        &text[line.end..]
    );
    let out = add_payload(&replaced, &id, json)?;
    let want: serde_json::Value = serde_json::from_str(json).ok()?;
    (crate::canvas_payload::read_payload(&out, &id) == Some(want)).then_some((out, id))
}

/// Byte offset of the start of the line in the editor view of `text`
/// (`edit_view::split`) holding the heading `heading` (`## Data flow`, or
/// just `Data flow` for any level), compared case-insensitively.
pub fn heading_view_offset(text: &str, heading: &str) -> Option<usize> {
    let want = heading.trim().trim_start_matches('#').trim().to_lowercase();
    let level = heading.trim().len() - heading.trim().trim_start_matches('#').len();
    let (view, _) = crate::edit_view::split(text);
    let mut pos = 0;
    let mut in_fence = false;
    for line in view.split_inclusive('\n') {
        let t = line.trim_end();
        if t.trim_start().starts_with("```") || t.trim_start().starts_with("~~~") {
            in_fence = !in_fence;
        }
        let hashes = t.len() - t.trim_start_matches('#').len();
        if !in_fence
            && (1..=6).contains(&hashes)
            && t[hashes..].starts_with(' ')
            && (level == 0 || level == hashes)
            && t[hashes..].trim().to_lowercase() == want
        {
            return Some(pos);
        }
        pos += line.len();
    }
    None
}

/// Add an empty drawing to the full note `text`: the payload in the
/// frontmatter and its placeholder in the body. `view_cursor` is a byte
/// offset in the editor view (`edit_view::split`), `None` to append. Returns
/// the new full text and the canvas id, verified by re-parsing.
pub fn insert_drawing(text: &str, view_cursor: Option<usize>) -> Option<(String, String)> {
    insert_drawing_with(text, view_cursor, EMPTY_DRAWING)
}

/// [`insert_drawing`] with a given scene: `json` is an Excalidraw scene,
/// written as one line (it must not contain a newline).
pub fn insert_drawing_with(
    text: &str,
    view_cursor: Option<usize>,
    json: &str,
) -> Option<(String, String)> {
    if json.contains('\n') {
        return None;
    }
    let id = unique_canvas_id(text);
    let (view, hidden) = crate::edit_view::split(text);
    let view2 = insert_placeholder(&view, view_cursor, &id);
    let with_placeholder = crate::edit_view::join(&view2, hidden.as_ref());
    let out = add_payload(&with_placeholder, &id, json)?;

    // Verify: the new drawing is there, every other drawing is unchanged.
    let want: serde_json::Value = serde_json::from_str(json).ok()?;
    if crate::canvas_payload::read_payload(&out, &id) != Some(want) {
        return None;
    }
    let before = Note::parse(text)
        .frontmatter
        .map(|f| f.canvases)
        .unwrap_or_default();
    let after = Note::parse(&out).frontmatter?.canvases;
    let others_kept = before
        .iter()
        .all(|b| after.iter().any(|a| a.id == b.id && a.value == b.value));
    let placeholder = format!("{{canvas: {id}}}");
    (others_kept && after.len() == before.len() + 1 && out.contains(&placeholder))
        .then_some((out, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn an_embed_line_becomes_an_inline_drawing() {
        let text = "---\ntags: [a]\n---\n# T\n\n![[plan.excalidraw|800]]\n\nafter\n";
        let start = text.find("![[").unwrap();
        let end = start + text[start..].find('\n').unwrap();
        let json = r#"{"type":"excalidraw","version":2,"elements":[],"appState":{}}"#;
        let (out, id) = embed_drawing(text, start..end, json).expect("embedded");
        assert!(
            out.contains(&format!("# T\n\n{{canvas: {id}}}\n\nafter")),
            "{out}"
        );
        assert!(out.contains("tags: [a]"), "other frontmatter kept: {out}");
        assert!(
            embed_drawing(text, 4..10, json).is_none(),
            "never inside the frontmatter"
        );
    }

    #[test]
    fn a_given_drawing_goes_under_its_heading() {
        let text = "# T\n\n## Data flow\n\nprose\n\n## Next\n";
        let at = heading_view_offset(text, "## data FLOW").expect("found");
        assert_eq!(heading_view_offset(text, "Data flow"), Some(at));
        assert_eq!(
            heading_view_offset(text, "### Data flow"),
            None,
            "level must match"
        );
        assert_eq!(
            heading_view_offset("```\n## Data flow\n```\n", "Data flow"),
            None
        );
        let json = r#"{"type":"excalidraw","version":2,"elements":[],"appState":{}}"#;
        let (out, id) = insert_drawing_with(text, Some(at), json).expect("inserted");
        assert!(
            out.contains(&format!("## Data flow\n\n{{canvas: {id}}}\n\nprose")),
            "{out}"
        );
        assert!(
            insert_drawing_with(text, None, "{\n}").is_none(),
            "multi-line payload refused"
        );
    }

    #[test]
    fn new_note_names_are_safe_and_unique() {
        let existing = ["Plan.md", "Area/Plan.md", "Area/Plan 2.md"];
        assert_eq!(new_note_rel(existing, "", "Ideas").unwrap(), "Ideas.md");
        assert_eq!(
            new_note_rel(existing, "", "plan").unwrap(),
            "plan 2.md",
            "case-insensitive clash"
        );
        assert_eq!(
            new_note_rel(existing, "Area", "Plan").unwrap(),
            "Area/Plan 3.md"
        );
        assert_eq!(
            new_note_rel(existing, "Area", "  Notes.md ").unwrap(),
            "Area/Notes.md"
        );
        for bad in ["", "   ", ".hidden", "a/b", "..\\x", "a:b"] {
            assert!(
                new_note_rel(existing, "", bad).is_err(),
                "{bad:?} must be rejected"
            );
        }
        assert_eq!(folder_of("Area/Sub/x.md"), "Area/Sub");
        assert_eq!(folder_of("x.md"), "");
    }

    fn files(rels: &[&str]) -> Vec<NoteFile> {
        rels.iter()
            .map(|r| NoteFile {
                rel: (*r).to_string(),
                mtime_ns: 0,
                size: 0,
            })
            .collect()
    }

    #[test]
    fn rename_and_move_paths() {
        let ex = ["Area/Plan.md", "Area/Other.md", "Top.md"];
        assert_eq!(
            rename_rel(ex, "Area/Plan.md", "Roadmap").unwrap(),
            "Area/Roadmap.md"
        );
        assert_eq!(
            rename_rel(ex, "Area/Plan.md", " Plan ").unwrap(),
            "Area/Plan.md",
            "no-op"
        );
        assert_eq!(
            rename_rel(ex, "Area/Plan.md", "plan").unwrap(),
            "Area/plan.md",
            "case-only rename"
        );
        assert!(
            rename_rel(ex, "Area/Plan.md", "other").is_err(),
            "clash with a sibling"
        );
        assert!(rename_rel(ex, "Area/Plan.md", "a/b").is_err());
        assert_eq!(move_rel(ex, "Area/Plan.md", "").unwrap(), "Plan.md");
        assert_eq!(move_rel(ex, "Top.md", "Area").unwrap(), "Area/Top.md");
        assert!(
            move_rel(ex, "Top.md", "").is_ok_and(|p| p == "Top.md"),
            "same place"
        );
        assert!(
            move_rel(["A/x.md", "B/x.md"], "A/x.md", "B").is_err(),
            "clash in the target"
        );
        assert_eq!(stem("Area/Plan.md"), "Plan");
    }

    #[test]
    fn new_folders_are_numbered_past_existing_paths() {
        let taken = ["Area/New folder", "Area/New folder 2", "assets"];
        let exists = |p: &str| taken.contains(&p);
        assert_eq!(
            new_folder_rel("Area", NEW_FOLDER, exists).unwrap(),
            "Area/New folder 3"
        );
        assert_eq!(
            new_folder_rel("", NEW_FOLDER, exists).unwrap(),
            "New folder"
        );
        // A folder holding only attachments is not in the tree but still taken.
        assert_eq!(new_folder_rel("", "assets", exists).unwrap(), "assets 2");
        for bad in ["", "  ", ".hidden", "a/b", "a:b"] {
            assert!(new_folder_rel("", bad, exists).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn folder_rename_keeps_the_parent_and_refuses_taken_names() {
        let exists = |p: &str| p == "Area/Taken";
        assert_eq!(
            rename_folder_rel("Area/Old", " New ", exists).unwrap(),
            "Area/New"
        );
        assert_eq!(
            rename_folder_rel("Area/Old", "Old", exists).unwrap(),
            "Area/Old"
        );
        assert!(rename_folder_rel("Area/Old", "Taken", exists).is_err());
        // Case-only rename of the same folder (macOS sees it as existing).
        let same = |p: &str| p.eq_ignore_ascii_case("Area/Old");
        assert_eq!(
            rename_folder_rel("Area/Old", "old", same).unwrap(),
            "Area/old"
        );
    }

    #[test]
    fn rebase_moves_only_paths_inside_the_folder() {
        assert_eq!(rebase("A/x.md", "A", "B").as_deref(), Some("B/x.md"));
        assert_eq!(
            rebase("A/s/y.md", "A", "Z/B").as_deref(),
            Some("Z/B/s/y.md")
        );
        assert_eq!(
            rebase("AB/x.md", "A", "B"),
            None,
            "sibling with a shared prefix"
        );
        assert_eq!(rebase("A", "A", "B"), None);
    }

    #[test]
    fn relink_many_rewrites_path_links_for_every_moved_note() {
        let f = files(&["Old/a.md", "Old/sub/b.md", "Top.md"]);
        let text = "[[a]] [[Old/a]] [[Old/sub/b|bee]] [[Top]]\n";
        let moves = vec![
            ("Old/a.md".to_string(), "New/a.md".to_string()),
            ("Old/sub/b.md".to_string(), "New/sub/b.md".to_string()),
        ];
        let out = relink_many(text, &f, &moves).expect("changed");
        assert_eq!(out, "[[a]] [[New/a]] [[New/sub/b|bee]] [[Top]]\n");
        assert_eq!(relink_many("[[Top]]\n", &f, &moves), None);
    }

    #[test]
    fn relink_rewrites_only_links_to_the_renamed_note() {
        let f = files(&["Area/Plan.md", "Other/Plan.md", "Top.md"]);
        // `[[Plan]]` resolves to the shallowest/alphabetical one: Area/Plan.md.
        let text = "see [[Plan]], [[Plan#Goals|our plan]], ![[Plan]], [[Other/Plan]] and [[Top]]\n";
        let out = relink(text, &f, "Area/Plan.md", "Area/Roadmap.md").expect("changed");
        assert_eq!(
            out,
            "see [[Roadmap]], [[Roadmap#Goals|our plan]], ![[Roadmap]], [[Other/Plan]] and [[Top]]\n"
        );
        assert_eq!(
            relink("no links\n", &f, "Area/Plan.md", "Area/Roadmap.md"),
            None
        );
    }

    #[test]
    fn relink_updates_path_links_on_move_and_keeps_title_links() {
        let f = files(&["Area/Plan.md", "Top.md"]);
        let text = "[[Plan]] and [[Area/Plan]] and [[Area/Plan.md|x]]\n";
        let out = relink(text, &f, "Area/Plan.md", "Archive/Plan.md").expect("changed");
        assert_eq!(
            out,
            "[[Plan]] and [[Archive/Plan]] and [[Archive/Plan.md|x]]\n"
        );
    }

    fn payload_ids(text: &str) -> Vec<String> {
        Note::parse(text)
            .frontmatter
            .map(|f| f.canvases.into_iter().map(|c| c.id).collect())
            .unwrap_or_default()
    }

    #[test]
    fn inserts_into_a_note_without_frontmatter() {
        let (out, id) = insert_drawing("# Title\n\nSome text.\n", None).expect("inserted");
        assert_eq!(id, "drawing");
        assert_eq!(
            out,
            format!(
                "---\ncanvases:\n  drawing: {EMPTY_DRAWING}\n---\n# Title\n\nSome text.\n\n{{canvas: drawing}}\n"
            )
        );
    }

    #[test]
    fn adds_a_canvases_key_to_existing_frontmatter() {
        let src = "---\ntitle: T\n---\nbody\n";
        let (out, _) = insert_drawing(src, None).expect("inserted");
        assert!(
            out.starts_with(&format!(
                "---\ntitle: T\ncanvases:\n  drawing: {EMPTY_DRAWING}\n---\n"
            )),
            "{out}"
        );
        assert!(out.ends_with("body\n\n{canvas: drawing}\n"));
    }

    #[test]
    fn a_second_drawing_gets_a_new_id_and_keeps_the_first() {
        let src = "---\ntitle: T\ncanvases:\n  drawing: {\"elements\":[{\"id\":\"a\"}]}\ntags: [x]\n---\n{canvas: drawing}\n\nend\n";
        let (out, id) = insert_drawing(src, None).expect("inserted");
        assert_eq!(id, "drawing-2");
        assert_eq!(payload_ids(&out), ["drawing", "drawing-2"]);
        assert!(
            out.contains("  drawing: {\"elements\":[{\"id\":\"a\"}]}\n  drawing-2: "),
            "{out}"
        );
        assert!(
            out.contains("tags: [x]\n---\n"),
            "keys after canvases kept: {out}"
        );
    }

    #[test]
    fn inserts_after_the_cursor_line_not_inside_frontmatter() {
        let src = "---\ntitle: T\n---\nline one\nline two\n";
        let (view, _) = crate::edit_view::split(src);
        let cursor = view.find("one").unwrap();
        let (out, _) = insert_drawing(src, Some(cursor)).expect("inserted");
        assert!(
            out.contains("line one\n\n{canvas: drawing}\n\nline two\n"),
            "{out}"
        );
        // A cursor inside the frontmatter lands right after it.
        let (out, _) = insert_drawing(src, Some(2)).expect("inserted");
        assert!(out.contains("---\n{canvas: drawing}\n\nline one"), "{out}");
    }

    #[test]
    fn works_with_crlf_and_round_trips_through_the_edit_view() {
        let src = "---\r\ntitle: T\r\n---\r\nbody\r\n";
        let (out, _) = insert_drawing(src, None).expect("inserted");
        assert!(
            !out.replace("\r\n", "").contains('\n'),
            "only CRLF line endings: {out:?}"
        );
        let (view, hidden) = crate::edit_view::split(&out);
        assert!(!view.contains("elements"), "payload hidden from the editor");
        assert_eq!(crate::edit_view::join(&view, hidden.as_ref()), out);
    }

    #[test]
    fn invalid_frontmatter_is_refused() {
        assert_eq!(insert_drawing("---\nbroken: [\n---\nx\n", None), None);
    }

    #[test]
    fn links_to_a_deleted_note_become_plain_text_or_go() {
        let files: Vec<NoteFile> = ["Plan.md", "Area/Other.md", "Keep.md"]
            .iter()
            .map(|r| NoteFile {
                rel: r.to_string(),
                mtime_ns: 0,
                size: 0,
            })
            .collect();
        let gone = vec!["Plan.md".to_string(), "Area/Other.md".to_string()];
        let text = "See [[Plan]], [[Plan|the plan]] and [[Area/Other#Top]].\n![[Plan]]\nAlso [[Keep]] and [[Missing]].\n- [ ] read [[Plan]]\n";
        assert_eq!(count_links_to(text, &files, &gone), 5);
        assert_eq!(
            unlink_many(text, &files, &gone, Unlink::PlainText).unwrap(),
            "See Plan, the plan and Area/Other.\nPlan\nAlso [[Keep]] and [[Missing]].\n- [ ] read Plan\n"
        );
        assert_eq!(
            unlink_many(text, &files, &gone, Unlink::Remove).unwrap(),
            "See, and.\n\nAlso [[Keep]] and [[Missing]].\n- [ ] read\n"
        );
        // A note without such links is not touched.
        assert_eq!(
            unlink_many("only [[Keep]]\n", &files, &gone, Unlink::Remove),
            None
        );
        assert_eq!(count_links_to("only [[Keep]]\n", &files, &gone), 0);
    }
}
