//! Markdown + SVG backend (ADR 0003, decision A2). One way: the exported note
//! is standard markdown, each `{canvas: id}` becomes an image of an SVG written
//! beside it, and the frontmatter `canvases:` payload is dropped. Everything
//! else is copied byte for byte.

use glyphdex_core::{BlockKind, Note};

use crate::{Backend, Export, ExportError, OutFile, Warning, diagram};

pub struct SvgMarkdown;

impl Backend for SvgMarkdown {
    fn export(&self, note: &Note, stem: &str) -> Result<Export, ExportError> {
        let mut out = Export::default();
        let mut text = String::new();
        let mut used = Vec::new();
        for b in &note.blocks {
            let raw = note.block_text(b);
            match &b.kind {
                BlockKind::Frontmatter => text.push_str(&strip_canvases(raw)?),
                BlockKind::Canvas { id } => {
                    match canvas_file(note, stem, id) {
                        Ok(file) => {
                            let indent = &raw[..raw.len() - raw.trim_start().len()];
                            let eol = &raw[raw.trim_end().len()..];
                            text.push_str(&format!(
                                "{indent}![{id}]({}){eol}",
                                url_encode(&file.name)
                            ));
                            used.push(id.clone());
                            out.files.push(file);
                        }
                        Err(why) => {
                            text.push_str(raw);
                            out.warnings.push(Warning {
                                line: b.line,
                                code: "canvas-unrendered",
                                message: format!("{{canvas: {id}}} left as written: {why}"),
                            });
                        }
                    };
                }
                _ => text.push_str(raw),
            }
        }
        for c in note.frontmatter.iter().flat_map(|f| &f.canvases) {
            if !used.contains(&c.id) && !out.warnings.iter().any(|w| w.message.contains(&c.id)) {
                out.warnings.push(Warning {
                    line: 1,
                    code: "canvas-unreferenced",
                    message: format!(
                        "canvas {} has a payload but no placeholder; not exported",
                        c.id
                    ),
                });
            }
        }
        out.files.insert(
            0,
            OutFile {
                name: format!("{stem}.md"),
                bytes: text.into_bytes(),
            },
        );
        Ok(out)
    }
}

/// Renders the canvas `id` to `<stem>-<id>.svg`. `Err` carries a human reason.
fn canvas_file(note: &Note, stem: &str, id: &str) -> Result<OutFile, String> {
    let payload = note
        .frontmatter
        .iter()
        .flat_map(|f| &f.canvases)
        .find(|c| c.id == id)
        .ok_or("no payload under `canvases:`")?;
    let svg = diagram::canvas_svg(id, &payload.value).map_err(|e| e.to_string())?;
    Ok(OutFile {
        name: format!("{stem}-{id}.svg"),
        bytes: svg.into_bytes(),
    })
}

/// Percent-encodes everything but unreserved characters, so any file name is a
/// valid markdown link destination.
fn url_encode(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Removes the `canvases:` key (and its value lines) from a frontmatter block,
/// leaving every other line untouched. A frontmatter left empty is dropped.
fn strip_canvases(fm: &str) -> Result<String, ExportError> {
    let lines: Vec<&str> = fm.split_inclusive('\n').collect();
    let Some(start) = lines.iter().position(|l| l.starts_with("canvases:")) else {
        return Ok(fm.to_string());
    };
    let last = lines.len() - 1; // closing delimiter
    let is_key = |l: &str| {
        l.chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
            && l.contains(':')
    };
    let end = (start + 1..last)
        .find(|&i| is_key(lines[i]))
        .unwrap_or(last);
    let kept: Vec<&str> = lines[..start]
        .iter()
        .chain(&lines[end..])
        .copied()
        .collect();
    let empty = kept.len() == 2 || kept[1..kept.len() - 1].iter().all(|l| l.trim().is_empty());
    let out = if empty { String::new() } else { kept.concat() };
    let check = Note::parse(&out);
    match &check.frontmatter {
        Some(f) if !f.valid || !f.canvases.is_empty() => Err(ExportError::Frontmatter(
            "could not remove `canvases:` cleanly".into(),
        )),
        _ => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = r#"{"type":"excalidraw","version":2,"elements":[{"id":"r","type":"rectangle","x":0,"y":0,"width":10,"height":10}],"appState":{}}"#;

    fn note(body: &str) -> String {
        format!("---\ntitle: T\ncanvases:\n  diag1: {SCENE}\ntags: [a]\n---\n{body}")
    }

    #[test]
    fn placeholder_becomes_image_and_prose_is_identical() {
        let src = note(
            "# H\r\n\r\ntext [[w]] #t\r\n\r\n{canvas: diag1}\r\nafter\r\n\r\n```mermaid\ngraph TD\n```\n",
        );
        let out = SvgMarkdown.export(&Note::parse(&src), "My note").unwrap();
        let md = String::from_utf8(out.file("My note.md").unwrap().bytes.clone()).unwrap();
        assert_eq!(
            md,
            "---\ntitle: T\ntags: [a]\n---\n# H\r\n\r\ntext [[w]] #t\r\n\r\n![diag1](My%20note-diag1.svg)\r\nafter\r\n\r\n```mermaid\ngraph TD\n```\n"
        );
        assert!(out.file("My note-diag1.svg").is_some());
        assert!(out.warnings.is_empty());
    }

    #[test]
    fn frontmatter_with_only_canvases_is_dropped() {
        let src = format!("---\ncanvases:\n  d: {SCENE}\n---\n{{canvas: d}}\n");
        let out = SvgMarkdown.export(&Note::parse(&src), "n").unwrap();
        assert_eq!(out.file("n.md").unwrap().bytes, b"![d](n-d.svg)\n");
    }

    #[test]
    fn missing_payload_keeps_placeholder_and_warns() {
        let out = SvgMarkdown
            .export(&Note::parse("{canvas: nope}\n"), "n")
            .unwrap();
        assert_eq!(out.file("n.md").unwrap().bytes, b"{canvas: nope}\n");
        assert_eq!(out.warnings[0].code, "canvas-unrendered");
    }

    #[test]
    fn note_without_canvas_is_byte_identical() {
        let src = "---\ntitle: x\n---\n# a\n\n- [ ] t\n[[l]]";
        let out = SvgMarkdown.export(&Note::parse(src), "n").unwrap();
        assert_eq!(out.file("n.md").unwrap().bytes, src.as_bytes());
        assert_eq!(out.files.len(), 1);
    }
}
