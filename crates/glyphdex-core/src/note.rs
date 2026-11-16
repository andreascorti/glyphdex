//! Note model: a `.md` source string viewed as a stream of blocks.
//!
//! The parser never rewrites text. Every block carries a byte span into the
//! original source and the spans tile the source exactly, so parse followed by
//! [`Note::serialize`] with no edits returns the identical bytes (CRLF, missing
//! final newline, odd whitespace included).

use std::ops::Range;

use serde_json::Value as Json;

use crate::task::{Task, parse_task_line};

/// A text-sourced diagram language rendered by a light engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramKind {
    Mermaid,
    PlantUml,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    /// YAML frontmatter, delimiters included in the block span.
    Frontmatter,
    /// Prose lines (headings, paragraphs, lists, tables, quotes).
    Markdown,
    /// One task line. Index into [`Note::tasks`].
    Task(usize),
    /// A fenced `mermaid` or `plantuml` block.
    Diagram(DiagramKind),
    /// Any other fenced code block (including unknown or empty language).
    Code { lang: String },
    /// The `{canvas: id}` placeholder line.
    Canvas { id: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Byte range in the source, whole lines including terminators.
    pub span: Range<usize>,
    /// 1-based line number of the first line.
    pub line: usize,
    pub kind: BlockKind,
}

/// `[[target#heading|alias]]`, optionally embedded (`![[...]]`).
#[derive(Debug, Clone, PartialEq)]
pub struct WikiLink {
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    pub embed: bool,
    /// Byte range of the `[[...]]` text (without the leading `!`).
    pub span: Range<usize>,
    pub line: usize,
}

/// `#nested/tag`, from prose, task lines or frontmatter.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    /// Without the leading `#`.
    pub name: String,
    /// 1-based line, 0 for frontmatter tags.
    pub line: usize,
}

/// One drawing from the `canvases:` frontmatter key (A-prime payload).
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasPayload {
    pub id: String,
    pub value: Json,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frontmatter {
    /// Byte range of the YAML text between the delimiter lines.
    pub yaml: Range<usize>,
    /// False when the YAML could not be parsed (the block is still preserved).
    pub valid: bool,
    pub title: Option<String>,
    pub canvases: Vec<CanvasPayload>,
}

#[derive(Debug, Clone)]
pub struct Note {
    source: String,
    pub blocks: Vec<Block>,
    pub frontmatter: Option<Frontmatter>,
    pub links: Vec<WikiLink>,
    pub tags: Vec<Tag>,
    pub tasks: Vec<Task>,
}

struct Line<'a> {
    start: usize,
    end: usize,
    /// Without the `\n` or `\r\n` terminator.
    text: &'a str,
}

fn lines(src: &str, from: usize) -> impl Iterator<Item = Line<'_>> {
    let mut pos = from;
    std::iter::from_fn(move || {
        if pos >= src.len() {
            return None;
        }
        let rest = &src[pos..];
        let len = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let raw = &rest[..len];
        let text = raw.strip_suffix('\n').unwrap_or(raw);
        let text = text.strip_suffix('\r').unwrap_or(text);
        let line = Line {
            start: pos,
            end: pos + len,
            text,
        };
        pos += len;
        Some(line)
    })
}

fn strip_quote(text: &str) -> &str {
    let mut s = text;
    loop {
        let t = s.trim_start();
        match t.strip_prefix('>') {
            Some(r) => s = r,
            None => return t,
        }
    }
}

/// Returns (fence char, fence length, lowercase language) for an opening fence.
fn fence_open(text: &str) -> Option<(char, usize, String)> {
    let s = strip_quote(text);
    let c = s.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = s.chars().take_while(|x| *x == c).count();
    let info = s[n..].trim();
    if n < 3 || (c == '`' && info.contains('`')) {
        return None;
    }
    let lang = info.split_whitespace().next().unwrap_or("");
    Some((c, n, lang.to_ascii_lowercase()))
}

fn fence_close(text: &str, c: char, n: usize) -> bool {
    let s = strip_quote(text);
    let run = s.chars().take_while(|x| *x == c).count();
    run >= n && s[run..].trim().is_empty()
}

fn canvas_placeholder(text: &str) -> Option<String> {
    let inner = text
        .trim()
        .strip_prefix("{canvas:")?
        .strip_suffix('}')?
        .trim();
    let ok = !inner.is_empty()
        && inner
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    ok.then(|| inner.to_string())
}

fn parse_frontmatter(src: &str) -> Option<(Range<usize>, Frontmatter, usize)> {
    let mut it = lines(src, 0);
    let first = it.next()?;
    if first.text.trim_end() != "---" {
        return None;
    }
    let mut nlines = 1;
    for l in it {
        nlines += 1;
        if matches!(l.text.trim_end(), "---" | "...") {
            let yaml = first.end..l.start;
            let mut fm = Frontmatter {
                yaml: yaml.clone(),
                ..Frontmatter::default()
            };
            fill_frontmatter(&mut fm, &src[yaml]);
            return Some((0..l.end, fm, nlines));
        }
    }
    None
}

fn fill_frontmatter(fm: &mut Frontmatter, yaml: &str) {
    let Ok(serde_yaml_ng::Value::Mapping(map)) = serde_yaml_ng::from_str(yaml) else {
        return;
    };
    fm.valid = true;
    if let Some(serde_yaml_ng::Value::String(t)) = map.get("title") {
        fm.title = Some(t.clone());
    }
    if let Some(serde_yaml_ng::Value::Mapping(c)) = map.get("canvases") {
        for (k, v) in c {
            let id = match k {
                serde_yaml_ng::Value::String(s) => s.clone(),
                other => serde_yaml_ng::to_string(other)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
            };
            if let Ok(value) = serde_json::to_value(v) {
                fm.canvases.push(CanvasPayload { id, value });
            }
        }
    }
}

fn frontmatter_tags(yaml: &str) -> Vec<String> {
    let Ok(serde_yaml_ng::Value::Mapping(map)) = serde_yaml_ng::from_str(yaml) else {
        return Vec::new();
    };
    let Some(v) = map.get("tags").or_else(|| map.get("tag")) else {
        return Vec::new();
    };
    let raw: Vec<String> = match v {
        serde_yaml_ng::Value::String(s) => s.split([',', ' ']).map(str::to_string).collect(),
        serde_yaml_ng::Value::Sequence(seq) => seq
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    raw.into_iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// Extracts wikilinks and tags from one line of prose, skipping inline code.
/// `base` is the byte offset of `text` in the source.
fn scan_inline(
    text: &str,
    base: usize,
    line: usize,
    links: &mut Vec<WikiLink>,
    tags: &mut Vec<Tag>,
) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'`' => {
                let n = b[i..].iter().take_while(|x| **x == b'`').count();
                let fence = &text[i..i + n];
                match text[i + n..].find(fence) {
                    Some(off) => i += n + off + n,
                    None => i += n,
                }
            }
            b'[' if b[i..].starts_with(b"[[") => match text[i + 2..].find("]]") {
                Some(off) if off > 0 => {
                    let inner = &text[i + 2..i + 2 + off];
                    let embed = i > 0 && b[i - 1] == b'!';
                    let end = i + 2 + off + 2;
                    if let Some(mut l) = parse_wikilink(inner, base + i..base + end, line) {
                        l.embed = embed;
                        links.push(l);
                    }
                    i = end;
                }
                _ => i += 2,
            },
            b'#' if i == 0 || b[i - 1].is_ascii_whitespace() => {
                let body: String = text[i + 1..]
                    .chars()
                    .take_while(|c| is_tag_char(*c))
                    .collect();
                let len = body.len();
                if body.chars().any(|c| !c.is_ascii_digit()) {
                    tags.push(Tag {
                        name: body.trim_end_matches('/').to_string(),
                        line,
                    });
                }
                i += 1 + len;
            }
            _ => i += 1,
        }
    }
}

fn parse_wikilink(inner: &str, span: Range<usize>, line: usize) -> Option<WikiLink> {
    let (left, alias) = match inner.split_once('|') {
        Some((l, a)) => (l, Some(a.trim().to_string())),
        None => (inner, None),
    };
    let left = left.trim_end_matches('\\');
    let (target, heading) = match left.split_once('#') {
        Some((t, h)) => (t, Some(h.trim().to_string())),
        None => (left, None),
    };
    let target = target.trim().to_string();
    if target.is_empty() && heading.is_none() {
        return None;
    }
    Some(WikiLink {
        target,
        heading,
        alias,
        embed: false,
        span,
        line,
    })
}

impl Note {
    pub fn parse(source: &str) -> Note {
        let mut note = Note {
            source: source.to_string(),
            blocks: Vec::new(),
            frontmatter: None,
            links: Vec::new(),
            tags: Vec::new(),
            tasks: Vec::new(),
        };
        let mut start = 0;
        let mut line_no = 1;
        if let Some((span, fm, nlines)) = parse_frontmatter(source) {
            note.tags.extend(
                frontmatter_tags(&source[fm.yaml.clone()])
                    .into_iter()
                    .map(|name| Tag { name, line: 0 }),
            );
            start = span.end;
            note.blocks.push(Block {
                span,
                line: 1,
                kind: BlockKind::Frontmatter,
            });
            note.frontmatter = Some(fm);
            line_no += nlines;
        }
        note.parse_body(start, line_no);
        note
    }

    fn parse_body(&mut self, start: usize, first_line: usize) {
        let src = self.source.clone();
        let mut md: Option<(usize, usize)> = None; // (start byte, first line)
        let mut fence: Option<(char, usize, String, usize, usize)> = None; // c, n, lang, start, line
        let mut last_end = start;
        for (idx, l) in lines(&src, start).enumerate() {
            let line = first_line + idx;
            last_end = l.end;
            if let Some((c, n, _, _, _)) = &fence {
                if fence_close(l.text, *c, *n) {
                    let (_, _, lang, fs, fl) = fence.take().unwrap();
                    self.push_fence(fs..l.end, fl, lang);
                }
                continue;
            }
            if let Some((c, n, lang)) = fence_open(l.text) {
                self.flush_md(&mut md, l.start);
                fence = Some((c, n, lang, l.start, line));
            } else if let Some(id) = canvas_placeholder(l.text) {
                self.flush_md(&mut md, l.start);
                self.blocks.push(Block {
                    span: l.start..l.end,
                    line,
                    kind: BlockKind::Canvas { id },
                });
            } else if let Some(task) = parse_task_line(l.text, line, l.start) {
                self.flush_md(&mut md, l.start);
                scan_inline(l.text, l.start, line, &mut self.links, &mut self.tags);
                self.tasks.push(task);
                self.blocks.push(Block {
                    span: l.start..l.end,
                    line,
                    kind: BlockKind::Task(self.tasks.len() - 1),
                });
            } else {
                md.get_or_insert((l.start, line));
                scan_inline(l.text, l.start, line, &mut self.links, &mut self.tags);
            }
        }
        if let Some((_, _, lang, fs, fl)) = fence.take() {
            self.push_fence(fs..last_end, fl, lang);
        }
        self.flush_md(&mut md, last_end);
    }

    fn push_fence(&mut self, span: Range<usize>, line: usize, lang: String) {
        let kind = match lang.as_str() {
            "mermaid" => BlockKind::Diagram(DiagramKind::Mermaid),
            "plantuml" => BlockKind::Diagram(DiagramKind::PlantUml),
            _ => BlockKind::Code { lang },
        };
        self.blocks.push(Block { span, line, kind });
    }

    fn flush_md(&mut self, md: &mut Option<(usize, usize)>, end: usize) {
        if let Some((s, line)) = md.take() {
            self.blocks.push(Block {
                span: s..end,
                line,
                kind: BlockKind::Markdown,
            });
        }
    }

    /// The original source text.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Rebuilds the text from the block spans. With no edits this equals the
    /// source byte for byte; it is built from the spans (not cloned) so the
    /// round-trip tests actually prove the spans tile the file.
    pub fn serialize(&self) -> String {
        self.blocks
            .iter()
            .map(|b| &self.source[b.span.clone()])
            .collect()
    }

    pub fn block_text(&self, b: &Block) -> &str {
        &self.source[b.span.clone()]
    }

    /// The source line (without terminator) at a 1-based line number.
    pub fn line_text(&self, line: usize) -> &str {
        lines(&self.source, 0)
            .nth(line.saturating_sub(1))
            .map_or("", |l| l.text)
    }

    pub fn has_canvas(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| matches!(b.kind, BlockKind::Canvas { .. }))
            || self
                .frontmatter
                .as_ref()
                .is_some_and(|f| !f.canvases.is_empty())
    }

    /// Prose for full-text search: markdown and task blocks only. Frontmatter,
    /// canvas JSON and fenced code are excluded (decision S3).
    pub fn prose_text(&self) -> String {
        let mut out = String::new();
        for b in &self.blocks {
            if matches!(b.kind, BlockKind::Markdown | BlockKind::Task(_)) {
                out.push_str(self.block_text(b));
            }
        }
        out
    }

    /// Text labels of drawing elements from the canvas payloads, one per line.
    pub fn canvas_text(&self) -> String {
        let mut labels = Vec::new();
        for c in self.frontmatter.iter().flat_map(|f| &f.canvases) {
            collect_labels(&c.value, &mut labels);
        }
        labels.join("\n")
    }
}

/// Collects `text` of non-deleted `{"type": "text"}` elements, anywhere in the payload.
pub fn collect_labels(v: &Json, out: &mut Vec<String>) {
    match v {
        Json::Object(m) => {
            let is_text = m.get("type").and_then(Json::as_str) == Some("text");
            let deleted = m.get("isDeleted").and_then(Json::as_bool) == Some(true);
            if let (true, false, Some(t)) = (is_text, deleted, m.get("text").and_then(Json::as_str))
                && !t.trim().is_empty()
            {
                out.push(t.to_string());
            }
            m.values().for_each(|x| collect_labels(x, out));
        }
        Json::Array(a) => a.iter().for_each(|x| collect_labels(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "---\ntitle: My architecture\ntags: [arch, \"#x/y\"]\ncanvases:\n  diag1: {\"elements\": [{\"type\": \"text\", \"text\": \"Gateway\"}, {\"type\": \"rectangle\", \"text\": \"no\"}, {\"type\": \"text\", \"text\": \"gone\", \"isDeleted\": true}]}\n---\n\n## Data flow #flow\n\nSee [[Other note|alias]] and [[A#Head]] and `[[code]] #nope`.\n\n{canvas: diag1}\n\n- [ ] task one 📅 2026-11-20 #todo\n```mermaid\ngraph TD\n```\n```rust\n#[derive] [[no]]\n```\nend";

    #[test]
    fn round_trip_is_identical_including_crlf_and_no_final_newline() {
        for s in [
            SAMPLE,
            "",
            "\n",
            "a\r\nb\r\n- [x] t\r\n",
            "---\nunclosed\nfront",
            "```\nunclosed fence",
            "---\na: 1\n---",
            "no newline",
        ] {
            let n = Note::parse(s);
            assert_eq!(n.serialize(), s);
            let mut pos = 0;
            for b in &n.blocks {
                assert_eq!(b.span.start, pos, "spans must tile");
                pos = b.span.end;
            }
            assert_eq!(pos, s.len());
        }
    }

    #[test]
    fn blocks_and_inline_items() {
        let n = Note::parse(SAMPLE);
        let kinds: Vec<_> = n.blocks.iter().map(|b| b.kind.clone()).collect();
        assert_eq!(kinds[0], BlockKind::Frontmatter);
        assert!(kinds.contains(&BlockKind::Canvas { id: "diag1".into() }));
        assert!(kinds.contains(&BlockKind::Diagram(DiagramKind::Mermaid)));
        assert!(kinds.contains(&BlockKind::Code {
            lang: "rust".into()
        }));
        assert!(kinds.contains(&BlockKind::Task(0)));

        let targets: Vec<_> = n.links.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, ["Other note", "A"]);
        assert_eq!(n.links[0].alias.as_deref(), Some("alias"));
        assert_eq!(n.links[1].heading.as_deref(), Some("Head"));
        assert_eq!(&n.source()[n.links[0].span.clone()], "[[Other note|alias]]");

        let tags: Vec<_> = n.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, ["arch", "x/y", "flow", "todo"]);
    }

    #[test]
    fn canvas_payload_and_labels() {
        let n = Note::parse(SAMPLE);
        let fm = n.frontmatter.as_ref().unwrap();
        assert!(fm.valid);
        assert_eq!(fm.title.as_deref(), Some("My architecture"));
        assert_eq!(fm.canvases[0].id, "diag1");
        assert_eq!(n.canvas_text(), "Gateway");
        assert!(n.has_canvas());
        let prose = n.prose_text();
        assert!(prose.contains("Data flow") && !prose.contains("Gateway"));
        assert!(!prose.contains("graph TD"));
    }

    #[test]
    fn tag_rules() {
        let n = Note::parse("# Heading\n#123 not a tag, a#b neither, ok #a/b-c_d and ##\n");
        let tags: Vec<_> = n.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, ["a/b-c_d"]);
    }

    #[test]
    fn invalid_yaml_is_preserved() {
        let s = "---\n: : [\n---\nbody\n";
        let n = Note::parse(s);
        assert!(!n.frontmatter.as_ref().unwrap().valid);
        assert_eq!(n.serialize(), s);
    }
}
