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

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const DEMO: &str = include_str!("../../glyphdex-app/assets/demo-note.md");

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
