//! Write an edited drawing back into its note: replace the value of
//! `canvases: <id>:` in the frontmatter with new one-line JSON, touching no
//! other byte of the file.
//!
//! Safety: the result is re-parsed with the core note parser and must yield
//! the same drawing for `id` and the same set of other canvases; otherwise
//! nothing is returned and the caller must not save.

use crate::{BlockKind, Note};
use serde_json::Value as Json;

fn frontmatter_yaml(text: &str) -> Option<std::ops::Range<usize>> {
    let note = Note::parse(text);
    note.blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)?;
    Some(note.frontmatter?.yaml)
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// The drawing JSON stored under `id`, if any.
pub fn read_payload(text: &str, id: &str) -> Option<Json> {
    Note::parse(text)
        .frontmatter?
        .canvases
        .into_iter()
        .find(|c| c.id == id)
        .map(|c| c.value)
}

/// Replace the payload of canvas `id` with `json` (one line, no newline).
pub fn replace_payload(text: &str, id: &str, json: &str) -> Option<String> {
    if json.contains('\n') {
        return None;
    }
    let yaml = frontmatter_yaml(text)?;
    let lines: Vec<(usize, &str)> = {
        let mut out = Vec::new();
        let mut pos = yaml.start;
        for l in text[yaml.clone()].split_inclusive('\n') {
            out.push((pos, l));
            pos += l.len();
        }
        out
    };
    let canv = lines
        .iter()
        .position(|(_, l)| indent_of(l) == 0 && l.starts_with("canvases:"))?;
    // Find `<indent>id:` among the children of `canvases:`.
    let mut i = canv + 1;
    let mut found = None;
    while i < lines.len() {
        let l = lines[i].1;
        if !l.trim().is_empty() && indent_of(l) == 0 {
            break;
        }
        let ind = indent_of(l);
        let rest = &l[ind..];
        if ind > 0
            && let Some(after) = rest.strip_prefix(id)
            && after.starts_with(':')
        {
            found = Some((i, ind));
            break;
        }
        i += 1;
    }
    let (key_line, key_indent) = found?;
    // The value continues on lines indented deeper than the key.
    let mut end = key_line + 1;
    while end < lines.len() {
        let l = lines[end].1;
        if l.trim().is_empty() || indent_of(l) <= key_indent {
            break;
        }
        end += 1;
    }
    let start_byte = lines[key_line].0;
    let end_byte = lines.get(end).map_or(yaml.end, |(p, _)| *p);
    let last = lines[end - 1].1;
    let terminator = if last.ends_with("\r\n") {
        "\r\n"
    } else if last.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let new_line = format!(
        "{}{id}: {json}{terminator}",
        &lines[key_line].1[..key_indent]
    );
    let out = format!("{}{new_line}{}", &text[..start_byte], &text[end_byte..]);

    // Verify through the real parser before handing anything back.
    let want: Json = serde_json::from_str(json).ok()?;
    let before = Note::parse(text).frontmatter?;
    let after = Note::parse(&out).frontmatter?;
    let ok = after.valid
        && after.canvases.len() == before.canvases.len()
        && after.canvases.iter().all(|c| {
            if c.id == id {
                c.value == want
            } else {
                before
                    .canvases
                    .iter()
                    .any(|b| b.id == c.id && b.value == c.value)
            }
        });
    ok.then_some(out)
}

/// Remove drawing `id` from the note: its payload under `canvases:` and its
/// `{canvas: id}` line in the body (with one blank line around it, so no gap
/// is left). An emptied `canvases:` key, and then an emptied frontmatter, go
/// too. Verified: every other drawing and the rest of the text are kept.
pub fn remove_drawing(text: &str, id: &str) -> Option<String> {
    let before = Note::parse(text);
    let fm = before.frontmatter.as_ref()?;
    if !fm.valid || !fm.canvases.iter().any(|c| c.id == id) {
        return None;
    }
    let yaml = frontmatter_yaml(text)?;
    let lines: Vec<(usize, &str)> = {
        let mut out = Vec::new();
        let mut pos = yaml.start;
        for l in text[yaml.clone()].split_inclusive('\n') {
            out.push((pos, l));
            pos += l.len();
        }
        out
    };
    let canv = lines
        .iter()
        .position(|(_, l)| indent_of(l) == 0 && l.starts_with("canvases:"))?;
    let mut block_end = canv + 1;
    while block_end < lines.len() {
        let l = lines[block_end].1;
        if !l.trim().is_empty() && indent_of(l) == 0 {
            break;
        }
        block_end += 1;
    }
    let key = (canv + 1..block_end).find(|&i| {
        let l = lines[i].1;
        let ind = indent_of(l);
        ind > 0
            && l[ind..]
                .strip_prefix(id)
                .is_some_and(|a| a.starts_with(':'))
    })?;
    let key_indent = indent_of(lines[key].1);
    let mut key_end = key + 1;
    while key_end < block_end {
        let l = lines[key_end].1;
        if l.trim().is_empty() || indent_of(l) <= key_indent {
            break;
        }
        key_end += 1;
    }
    let byte = |i: usize| lines.get(i).map_or(yaml.end, |(p, _)| *p);
    let others = (canv + 1..block_end)
        .filter(|&i| i < key || i >= key_end)
        .any(|i| !lines[i].1.trim().is_empty());
    // Remove the key, or the whole `canvases:` block when it was the last one.
    let (cut_start, cut_end) = if others {
        (byte(key), byte(key_end))
    } else {
        (byte(canv), byte(block_end))
    };
    let mut out = format!("{}{}", &text[..cut_start], &text[cut_end..]);

    // A frontmatter left with nothing in it goes as well.
    if let Some(y) = frontmatter_yaml(&out)
        && out[y.clone()].trim().is_empty()
        && let Some(b) = Note::parse(&out)
            .blocks
            .iter()
            .find(|b| b.kind == BlockKind::Frontmatter)
    {
        out = out[b.span.end..].to_string();
    }

    // The placeholder line(s) in the body.
    let body_start = Note::parse(&out)
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)
        .map_or(0, |b| b.span.end);
    let placeholder = format!("{{canvas: {id}}}");
    let mut body = String::new();
    let mut skip_blank = false;
    for line in out[body_start..].split_inclusive('\n') {
        if line.trim() == placeholder {
            // Drop one blank line after it if the line before was blank too.
            skip_blank = body.is_empty() || body.ends_with("\n\n") || body.ends_with("\r\n\r\n");
            continue;
        }
        if skip_blank && line.trim().is_empty() {
            skip_blank = false;
            continue;
        }
        skip_blank = false;
        body.push_str(line);
    }
    // Removed at the very end: do not leave a trailing blank line.
    if body.ends_with("\n\n")
        && !out[body_start..]
            .trim_end()
            .ends_with(&body.trim_end().to_string())
    {
        let t = body.trim_end_matches(['\n', '\r']).len();
        body.truncate(t);
        body.push('\n');
    }
    let out = format!("{}{body}", &out[..body_start]);

    // Verify.
    let after = Note::parse(&out);
    let kept = after
        .frontmatter
        .as_ref()
        .map_or_else(Vec::new, |f| f.canvases.clone());
    let others_ok = fm
        .canvases
        .iter()
        .filter(|c| c.id != id)
        .all(|b| kept.iter().any(|a| a.id == b.id && a.value == b.value))
        && kept.len() + 1 == fm.canvases.len();
    (others_ok && !out.contains(&placeholder)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const DEMO: &str = include_str!("../../glyphdex-app/assets/demo-note.md");

    #[test]
    fn removing_a_drawing_takes_its_payload_and_placeholder() {
        let s = "---\ntitle: T\ncanvases:\n  a: {\"elements\":[]}\n  b: {\"elements\":[1]}\n---\n# N\n\n{canvas: a}\n\ntext\n\n{canvas: b}\n";
        let out = remove_drawing(s, "a").expect("removed");
        assert_eq!(
            out,
            "---\ntitle: T\ncanvases:\n  b: {\"elements\":[1]}\n---\n# N\n\ntext\n\n{canvas: b}\n"
        );
        // The last drawing takes `canvases:` with it; other keys stay.
        let out = remove_drawing(&out, "b").expect("removed");
        assert_eq!(out, "---\ntitle: T\n---\n# N\n\ntext\n");
        assert!(remove_drawing(&out, "b").is_none(), "already gone");
    }

    #[test]
    fn a_frontmatter_holding_only_the_drawing_goes_too() {
        let s = "---\ncanvases:\n  d: {\"elements\":[]}\n---\n{canvas: d}\n\nbody\n";
        assert_eq!(remove_drawing(s, "d").unwrap(), "body\n");
    }

    #[test]
    fn replaces_only_that_canvas_line() {
        let s = "---\ntitle: T\ncanvases:\n  a: {\"elements\":[]}\n  b: {\"elements\":[1]}\ntags: [x]\n---\nbody\n";
        let out = replace_payload(s, "a", r#"{"elements":[{"id":"n"}]}"#).expect("valid");
        assert_eq!(
            out,
            "---\ntitle: T\ncanvases:\n  a: {\"elements\":[{\"id\":\"n\"}]}\n  b: {\"elements\":[1]}\ntags: [x]\n---\nbody\n"
        );
    }

    #[test]
    fn demo_note_round_trips_its_own_payload() {
        let v = read_payload(DEMO, "arch").expect("demo drawing");
        let json = serde_json::to_string(&v).unwrap();
        let out = replace_payload(DEMO, "arch", &json).expect("valid");
        assert_eq!(read_payload(&out, "arch"), Some(v));
        // Everything outside the frontmatter payload line is untouched.
        let tail = |t: &str| t[t.find("\n---\n").unwrap()..].to_string();
        assert_eq!(tail(&out), tail(DEMO));
    }

    #[test]
    fn multi_line_values_are_replaced_whole_and_crlf_kept() {
        let s = "---\r\ncanvases:\r\n  a:\r\n    elements: []\r\ntitle: x\r\n---\r\nb\r\n";
        let out = replace_payload(s, "a", r#"{"elements":[]}"#).expect("valid");
        assert_eq!(
            out,
            "---\r\ncanvases:\r\n  a: {\"elements\":[]}\r\ntitle: x\r\n---\r\nb\r\n"
        );
    }

    #[test]
    fn refuses_unknown_ids_bad_json_and_multiline_json() {
        let s = "---\ncanvases:\n  a: {}\n---\n";
        assert_eq!(replace_payload(s, "zz", "{}"), None);
        assert_eq!(replace_payload(s, "a", "{not json"), None);
        assert_eq!(replace_payload(s, "a", "{\n}"), None);
        assert_eq!(replace_payload("no frontmatter\n", "a", "{}"), None);
        // `ab` must not match `a`.
        let t = "---\ncanvases:\n  ab: {}\n  a: {}\n---\n";
        let out = replace_payload(t, "a", r#"{"x":1}"#).expect("valid");
        assert!(out.contains("  ab: {}\n  a: {\"x\":1}\n"), "{out}");
    }
}
