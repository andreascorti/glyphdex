//! Pure note operations behind "New note" and "Insert drawing": naming a new
//! note file, and adding an empty drawing (frontmatter payload plus a
//! `{canvas: id}` line) to a note. Unit tested; the workspace only wires them.

use glyphdex_core::{BlockKind, Note};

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

/// Initial text of a new note.
pub fn new_note_text(name: &str) -> String {
    let name = name.trim();
    let name = name.strip_suffix(".md").unwrap_or(name).trim();
    format!("# {name}\n\n")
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
    let trail = if after.is_empty() {
        nl.to_string()
    } else {
        format!("{nl}{nl}")
    };
    format!("{before}{lead}{{canvas: {id}}}{trail}{after}")
}

/// Add an empty drawing to the full note `text`: the payload in the
/// frontmatter and its placeholder in the body. `view_cursor` is a byte
/// offset in the editor view (`edit_view::split`), `None` to append. Returns
/// the new full text and the canvas id, verified by re-parsing.
pub fn insert_drawing(text: &str, view_cursor: Option<usize>) -> Option<(String, String)> {
    let id = unique_canvas_id(text);
    let (view, hidden) = crate::edit_view::split(text);
    let view2 = insert_placeholder(&view, view_cursor, &id);
    let with_placeholder = crate::edit_view::join(&view2, hidden.as_ref());
    let out = add_payload(&with_placeholder, &id, EMPTY_DRAWING)?;

    // Verify: the new drawing is there, every other drawing is unchanged.
    let want: serde_json::Value = serde_json::from_str(EMPTY_DRAWING).ok()?;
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
        assert_eq!(new_note_text("Ideas.md"), "# Ideas\n\n");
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
}
