//! Wikilink handling for the preview (LN1, LN3): resolve `[[title]]` to a
//! vault file and rewrite wikilinks into clickable markdown links.
//! Pure functions, unit tested.

use glyphdex_core::{note::WikiLink, vault::NoteFile};

/// URL scheme of rewritten wikilinks.
pub const SCHEME: &str = "glyphdex-note:";

/// Percent-encode everything except unreserved characters and `/`.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// Resolve a wikilink target to an index into `files`. Matches by note title
/// (file name without `.md`), or by path when the target contains a `/`,
/// case-insensitively. Several matches: the shallowest path wins, then
/// alphabetical (links resolve by title, LN6).
pub fn resolve_link(files: &[NoteFile], target: &str) -> Option<usize> {
    let want = target
        .trim()
        .strip_suffix(".md")
        .unwrap_or(target.trim())
        .to_lowercase();
    if want.is_empty() {
        return None;
    }
    let mut best: Option<(usize, usize, &str)> = None;
    for (i, f) in files.iter().enumerate() {
        let rel_lc = f.rel.to_lowercase();
        let rel_no_ext = rel_lc.strip_suffix(".md").unwrap_or(&rel_lc);
        let hit = if want.contains('/') {
            rel_no_ext == want || rel_no_ext.ends_with(&format!("/{want}"))
        } else {
            stem(&f.rel).to_lowercase() == want
        };
        if hit {
            let depth = f.rel.matches('/').count();
            let better = best.is_none_or(|(_, d, r)| (depth, f.rel.as_str()) < (d, r));
            if better {
                best = Some((i, depth, f.rel.as_str()));
            }
        }
    }
    best.map(|(i, _, _)| i)
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// Rewrite non-embed wikilinks inside `body` into markdown links to
/// `glyphdex-note:<encoded target>`. `links` carry byte spans into the FULL
/// source; `body_start` is where `body` begins in it (frontmatter removed).
/// Links before `body_start` or outside the body are ignored.
pub fn rewrite_wikilinks(body: &str, body_start: usize, links: &[WikiLink]) -> String {
    let mut spans: Vec<&WikiLink> = links
        .iter()
        .filter(|l| !l.embed && l.span.start >= body_start && l.span.end - body_start <= body.len())
        .collect();
    spans.sort_by_key(|l| l.span.start);
    let mut out = String::with_capacity(body.len() + 32);
    let mut cursor = 0;
    for l in spans {
        let (s, e) = (l.span.start - body_start, l.span.end - body_start);
        if s < cursor || !body.is_char_boundary(s) || !body.is_char_boundary(e) {
            continue;
        }
        out.push_str(&body[cursor..s]);
        let label = l.alias.clone().unwrap_or_else(|| match &l.heading {
            Some(h) => format!("{}#{h}", l.target),
            None => l.target.clone(),
        });
        out.push_str(&format!(
            "[{}]({SCHEME}{})",
            escape_label(&label),
            encode(&l.target)
        ));
        cursor = e;
    }
    out.push_str(&body[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_core::Note;
    use std::prelude::v1::test;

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
    fn encode_decode_round_trip() {
        for s in ["PI 25.3", "Telemetry CLI - [MCP]", "été/naïve note", "a%b"] {
            assert_eq!(decode(&encode(s)), s);
        }
        assert_eq!(encode("a b"), "a%20b");
    }

    #[test]
    fn resolves_by_title_case_insensitively_shallowest_first() {
        let f = files(&["x/deep/Note.md", "Note.md", "other/note.md", "Alpha.md"]);
        assert_eq!(resolve_link(&f, "note"), Some(1), "root level wins");
        assert_eq!(resolve_link(&f, "ALPHA"), Some(3));
        assert_eq!(resolve_link(&f, "alpha.md"), Some(3));
        assert_eq!(resolve_link(&f, "missing"), None);
        assert_eq!(resolve_link(&f, ""), None);
    }

    #[test]
    fn path_style_targets_match_by_path_suffix() {
        let f = files(&["a/Note.md", "b/Note.md"]);
        assert_eq!(resolve_link(&f, "b/Note"), Some(1));
        assert_eq!(resolve_link(&f, "a/note.md"), Some(0));
    }

    #[test]
    fn rewrites_links_but_not_embeds_or_frontmatter_links() {
        let src = "---\ntitle: [[InFront]]\n---\nsee [[Target Note|the note]] and [[Other#Part]] but ![[img.png]] stays.\n";
        let note = Note::parse(src);
        let start = src.find("see").unwrap();
        let out = rewrite_wikilinks(&src[start..], start, &note.links);
        assert_eq!(
            out,
            "see [the note](glyphdex-note:Target%20Note) and [Other#Part](glyphdex-note:Other) but ![[img.png]] stays.\n"
        );
    }

    #[test]
    fn labels_with_brackets_are_escaped() {
        let src = "[[Telemetry CLI - [MCP]]]\n";
        let note = Note::parse(src);
        let out = rewrite_wikilinks(src, 0, &note.links);
        assert!(out.starts_with('['), "{out}");
    }
}
