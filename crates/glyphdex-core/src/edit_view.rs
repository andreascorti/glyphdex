//! What the source editor shows: the note with the `canvases:` drawing payload
//! taken out of the frontmatter (users edit drawings on the canvas, never as
//! JSON), and how to put the payload back on save.
//!
//! Safety property, tested on every real note: `join(split(x)) == x`, so an
//! unedited note round trips byte for byte and the save path never rewrites
//! a file it did not change.

use crate::{BlockKind, Note};

/// The removed `canvases:` block and where it sat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hidden {
    /// The exact source lines of the `canvases:` key and its value.
    block: String,
    /// Index of the first hidden line among the frontmatter YAML lines.
    at_line: usize,
    /// Opening and closing delimiter lines, kept for notes whose frontmatter
    /// held only the payload (so the view has no frontmatter at all).
    open: String,
    close: String,
    /// True when the view dropped the frontmatter because nothing else was in it.
    frontmatter_removed: bool,
}

/// Split full text lines keeping terminators.
fn lines_keep(s: &str) -> Vec<&str> {
    s.split_inclusive('\n').collect()
}

fn is_top_level_key(line: &str, key: &str) -> bool {
    let l = line.trim_end_matches(['\n', '\r']);
    l.strip_prefix(key)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// Locate the frontmatter: (block span, yaml span) in `text`.
fn frontmatter_spans(text: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let note = Note::parse(text);
    let fm = note.frontmatter.as_ref()?;
    let block = note
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)?;
    Some((block.span.clone(), fm.yaml.clone()))
}

/// Split `full` into the editor view and the hidden payload (if any).
pub fn split(full: &str) -> (String, Option<Hidden>) {
    let Some((block, yaml)) = frontmatter_spans(full) else {
        return (full.to_string(), None);
    };
    let yaml_lines = lines_keep(&full[yaml.clone()]);
    let Some(first) = yaml_lines
        .iter()
        .position(|l| is_top_level_key(l, "canvases"))
    else {
        return (full.to_string(), None);
    };
    // The value continues over indented or blank lines.
    let mut last = first + 1;
    while last < yaml_lines.len() {
        let l = yaml_lines[last];
        let is_cont = l.starts_with([' ', '\t']) || l.trim().is_empty();
        if !is_cont {
            break;
        }
        last += 1;
    }
    let hidden_block: String = yaml_lines[first..last].concat();
    let kept: String = yaml_lines[..first]
        .iter()
        .chain(&yaml_lines[last..])
        .copied()
        .collect();
    let open = full[block.start..yaml.start].to_string();
    let close = full[yaml.end..block.end].to_string();
    let rest = &full[block.end..];
    let frontmatter_removed = kept.trim().is_empty();
    let view = if frontmatter_removed {
        rest.to_string()
    } else {
        format!("{}{open}{kept}{close}{rest}", &full[..block.start])
    };
    (
        view,
        Some(Hidden {
            block: hidden_block,
            at_line: first,
            open,
            close,
            frontmatter_removed,
        }),
    )
}

/// Rebuild the full note text from the editor view and the hidden payload.
pub fn join(view: &str, hidden: Option<&Hidden>) -> String {
    let Some(h) = hidden else {
        return view.to_string();
    };
    match frontmatter_spans(view) {
        Some((block, yaml)) if !h.frontmatter_removed || view[..block.start].trim().is_empty() => {
            let lines = lines_keep(&view[yaml.clone()]);
            let at = h.at_line.min(lines.len());
            let mut yaml_new: String = lines[..at].concat();
            // Never glue the block onto a line that lost its terminator.
            if !yaml_new.is_empty() && !yaml_new.ends_with('\n') {
                yaml_new.push('\n');
            }
            yaml_new.push_str(&h.block);
            yaml_new.push_str(&lines[at..].concat());
            format!("{}{yaml_new}{}", &view[..yaml.start], &view[yaml.end..])
        }
        _ => {
            // The view has no frontmatter (it held only the payload, or the
            // user deleted it): put a frontmatter with the payload back on top.
            let open = if h.open.is_empty() {
                "---\n"
            } else {
                h.open.as_str()
            };
            let close = if h.close.is_empty() {
                "---\n"
            } else {
                h.close.as_str()
            };
            format!("{open}{}{close}{view}", h.block)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const DEMO: &str = include_str!("../../glyphdex-app/assets/demo-note.md");

    fn roundtrip(s: &str) {
        let (view, hidden) = split(s);
        assert_eq!(
            join(&view, hidden.as_ref()),
            s,
            "round trip failed for:\n{s}"
        );
    }

    #[test]
    fn demo_note_hides_the_json_but_keeps_the_title() {
        let (view, hidden) = split(DEMO);
        assert!(hidden.is_some());
        assert!(
            !view.contains("\"elements\""),
            "no drawing JSON in the editor"
        );
        assert!(
            view.starts_with("---\ntitle: Welcome to glyphdex\n---\n"),
            "{view}"
        );
        assert!(
            view.contains("{canvas: arch}"),
            "the placeholder stays visible"
        );
        roundtrip(DEMO);
    }

    #[test]
    fn payload_only_frontmatter_disappears_from_the_view() {
        let s = "---\ncanvases:\n  a: {\"elements\":[]}\n---\n# Title\n";
        let (view, hidden) = split(s);
        assert_eq!(view, "# Title\n");
        assert_eq!(join(&view, hidden.as_ref()), s);
    }

    #[test]
    fn payload_keeps_its_position_between_other_keys() {
        let s = "---\ntitle: T\ncanvases:\n  a: {}\n  b: {}\ntags: [x]\n---\nbody\n";
        let (view, hidden) = split(s);
        assert_eq!(view, "---\ntitle: T\ntags: [x]\n---\nbody\n");
        roundtrip(s);
        // Editing the body or other keys keeps the payload where it was.
        let edited = view
            .replace("body", "new body")
            .replace("title: T", "title: T2");
        assert_eq!(
            join(&edited, hidden.as_ref()),
            "---\ntitle: T2\ncanvases:\n  a: {}\n  b: {}\ntags: [x]\n---\nnew body\n"
        );
    }

    #[test]
    fn deleting_the_frontmatter_in_the_editor_never_loses_the_drawing() {
        let s = "---\ntitle: T\ncanvases:\n  a: {}\n---\nbody\n";
        let (_, hidden) = split(s);
        let out = join("body only\n", hidden.as_ref());
        assert!(out.contains("canvases:\n  a: {}\n"), "{out}");
        assert!(out.ends_with("body only\n"));
    }

    #[test]
    fn notes_without_a_payload_are_untouched() {
        for s in [
            "",
            "plain\n",
            "---\ntitle: x\n---\nbody",
            "a\r\nb\r\n",
            "---\nbroken: [\n---\n",
        ] {
            let (view, hidden) = split(s);
            assert!(hidden.is_none());
            assert_eq!(view, s);
        }
    }

    #[test]
    fn crlf_notes_round_trip() {
        roundtrip("---\r\ntitle: T\r\ncanvases:\r\n  a: {}\r\n---\r\nbody\r\n");
    }

    /// Every real note must round trip byte for byte (read-only on the vault).
    /// Run: GLYPHDEX_VAULT=/path/to/notes cargo test -p glyphdex-app -- --ignored
    #[test]
    #[ignore]
    fn every_real_note_round_trips() {
        let Some(root) = std::env::var_os("GLYPHDEX_VAULT") else {
            return;
        };
        let vault = crate::Vault::open(&root).expect("open vault");
        let files = vault.scan().expect("scan");
        assert!(!files.is_empty());
        for f in &files {
            let text = vault.read(&f.rel).expect("read");
            let (view, hidden) = split(&text);
            assert_eq!(join(&view, hidden.as_ref()), text, "{}", f.rel);
        }
        eprintln!("edit view round trip ok on {} notes", files.len());
    }
}
