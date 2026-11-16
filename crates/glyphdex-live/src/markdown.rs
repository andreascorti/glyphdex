//! Per-line markdown analysis for the live editor.
//!
//! [`scan`] is a cheap pass (line ranges plus the multi-line state: front
//! matter, fenced code, tables). [`spec`] then analyses ONE line: what it is,
//! which source ranges are styled, which are hidden (the markers, when the
//! caret is not on the line) and which are replaced by a glyph. Only lines
//! that are drawn need a [`spec`], so a keystroke never re-parses the note.
//!
//! shortcut: inline syntax is parsed per line, so bold or italics that span
//! a line break stay raw; upgrade by parsing whole paragraphs.

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

/// What a source range looks like. Several spans can cover one byte; the
/// styles add up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
    pub wikilink: bool,
    pub tag: bool,
    pub highlight: bool,
    /// Syntax shown on the caret line (dimmed).
    pub marker: bool,
    /// Raw text that is not note content (the remaining frontmatter).
    pub dim: bool,
}

impl Style {
    fn or(self, o: Style) -> Style {
        Style {
            bold: self.bold || o.bold,
            italic: self.italic || o.italic,
            code: self.code || o.code,
            strike: self.strike || o.strike,
            link: self.link || o.link,
            wikilink: self.wikilink || o.wikilink,
            tag: self.tag || o.tag,
            highlight: self.highlight || o.highlight,
            marker: self.marker || o.marker,
            dim: self.dim || o.dim,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    Paragraph,
    Heading(u8),
    Bullet {
        depth: usize,
    },
    Ordered {
        depth: usize,
    },
    Task {
        depth: usize,
        checked: bool,
    },
    Quote {
        depth: usize,
    },
    /// A fence line (hidden when the caret is outside the block).
    Fence,
    Code,
    Rule,
    Blank,
    /// `{canvas: id}`.
    Canvas {
        id: String,
    },
    Frontmatter,
    Table,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

/// A source range shown as `text` while the line is not active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSpec {
    /// Source range, without the line break.
    pub range: Range<usize>,
    pub kind: LineKind,
    pub spans: Vec<Span>,
    /// Sorted, disjoint, never adjacent.
    pub hidden: Vec<Range<usize>>,
    pub glyphs: Vec<Glyph>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Normal,
    Frontmatter,
    FenceOpen,
    FenceBody,
    FenceClose,
    Table,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineInfo {
    pub range: Range<usize>,
    pub state: State,
    /// Line indices of the unit this line belongs to (itself, or a whole
    /// fenced block, table or frontmatter): all of it is active together.
    pub unit: Range<usize>,
}

fn is_fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

fn closes_fence(line: &str, (c, n): (char, usize)) -> bool {
    let t = line.trim_start_matches(' ');
    let run = t.chars().take_while(|x| *x == c).count();
    run >= n && t[run * c.len_utf8()..].trim().is_empty()
}

fn is_table_row(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

fn is_table_sep(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| "|-: \t".contains(c))
}

/// The lines of `text` with their multi-line state. There is always at least
/// one line; a text ending in a line break ends with an empty line.
pub fn scan(text: &str) -> Vec<LineInfo> {
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for piece in text.split('\n') {
        let mut end = start + piece.len();
        let has_break = end < text.len();
        if has_break && piece.ends_with('\r') {
            end -= 1;
        }
        lines.push(start..end);
        start += piece.len() + 1;
    }
    let src = |i: usize| &text[lines[i].clone()];
    let n = lines.len();
    let mut states = vec![State::Normal; n];
    let mut units: Vec<Range<usize>> = (0..n).map(|i| i..i + 1).collect();
    let mut i = 0;
    if n > 1
        && src(0).trim_end() == "---"
        && let Some(j) = (1..n).find(|&j| matches!(src(j).trim_end(), "---" | "..."))
    {
        for k in 0..=j {
            states[k] = State::Frontmatter;
            units[k] = 0..j + 1;
        }
        i = j + 1;
    }
    while i < n {
        if let Some(f) = is_fence(src(i)) {
            let close = (i + 1..n).find(|&j| closes_fence(src(j), f));
            let last = close.unwrap_or(n - 1);
            for k in i..=last {
                states[k] = State::FenceBody;
                units[k] = i..last + 1;
            }
            states[i] = State::FenceOpen;
            if close.is_some() {
                states[last] = State::FenceClose;
            }
            i = last + 1;
        } else if is_table_row(src(i)) {
            let mut j = i;
            while j < n && is_table_row(src(j)) {
                j += 1;
            }
            if j - i >= 2 && (i..j).any(|k| is_table_sep(src(k))) {
                for k in i..j {
                    states[k] = State::Table;
                    units[k] = i..j;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    lines
        .into_iter()
        .zip(states)
        .zip(units)
        .map(|((range, state), unit)| LineInfo { range, state, unit })
        .collect()
}

/// The index of the line holding source offset `at`.
pub fn line_at(infos: &[LineInfo], at: usize) -> usize {
    infos
        .partition_point(|l| l.range.start <= at)
        .saturating_sub(1)
}

/// Which lines are active (shown raw) for a selection `sel`: every line the
/// selection touches, and the whole unit of a fenced block or table.
pub fn active_lines(infos: &[LineInfo], sel: Range<usize>) -> Vec<bool> {
    let mut on = vec![false; infos.len()];
    let (a, b) = (line_at(infos, sel.start), line_at(infos, sel.end));
    for info in &infos[a..=b] {
        for k in info.unit.clone() {
            on[k] = true;
        }
    }
    on
}

// ----- one line ------------------------------------------------------------

fn merge(mut v: Vec<Range<usize>>) -> Vec<Range<usize>> {
    v.retain(|r| r.start < r.end);
    v.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in v {
        match out.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

fn sty(f: impl FnOnce(&mut Style)) -> Style {
    let mut s = Style::default();
    f(&mut s);
    s
}

struct Block {
    kind: LineKind,
    /// Where inline content starts, relative to the line.
    content: usize,
    hidden: Vec<Range<usize>>,
    glyphs: Vec<Glyph>,
}

fn indent_width(s: &str) -> (usize, usize) {
    let mut w = 0;
    let mut bytes = 0;
    for c in s.chars() {
        match c {
            ' ' => w += 1,
            '\t' => w += 4,
            _ => break,
        }
        bytes += 1;
    }
    (bytes, w)
}

fn is_rule(rest: &str) -> bool {
    let Some(c) = rest.chars().next().filter(|c| "-*_".contains(*c)) else {
        return false;
    };
    let t: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && t.chars().all(|x| x == c)
}

fn classify(line: &str, base: usize) -> Block {
    let plain = |kind, content| Block {
        kind,
        content,
        hidden: Vec::new(),
        glyphs: Vec::new(),
    };
    if line.trim().is_empty() {
        return plain(LineKind::Blank, line.len());
    }
    let (ws, width) = indent_width(line);
    let rest = &line[ws..];
    let depth = width / 2;
    if let Some(inner) = rest
        .trim_end()
        .strip_prefix("{canvas:")
        .and_then(|r| r.strip_suffix('}'))
    {
        let id = inner.trim().to_string();
        if !id.is_empty() && !id.contains(char::is_whitespace) {
            return plain(LineKind::Canvas { id }, line.len());
        }
    }
    if width < 4 && is_rule(rest) {
        return plain(LineKind::Rule, line.len());
    }
    if width < 4 {
        let hashes = rest.chars().take_while(|c| *c == '#').count();
        let after = &rest[hashes..];
        if (1..=6).contains(&hashes) && (after.is_empty() || after.starts_with([' ', '\t'])) {
            let sp = after.len() - after.trim_start_matches([' ', '\t']).len();
            let end = ws + hashes + sp;
            return Block {
                kind: LineKind::Heading(hashes as u8),
                content: end,
                hidden: std::iter::once(base..base + end).collect(),
                glyphs: Vec::new(),
            };
        }
    }
    if rest.starts_with('>') {
        let mut p = ws;
        let mut d = 0;
        loop {
            let r = &line[p..];
            let t = r.trim_start_matches(' ');
            if !t.starts_with('>') {
                break;
            }
            p += r.len() - t.len() + 1;
            if line[p..].starts_with(' ') {
                p += 1;
            }
            d += 1;
        }
        return Block {
            kind: LineKind::Quote { depth: d },
            content: p,
            hidden: std::iter::once(base..base + p).collect(),
            glyphs: Vec::new(),
        };
    }
    let first = rest.chars().next().unwrap_or(' ');
    if "-*+".contains(first) && (rest.len() == 1 || rest[1..].starts_with([' ', '\t'])) {
        let after = &rest[1..];
        let sp_after = after.len() - after.trim_start_matches([' ', '\t']).len();
        // `- [ ] ` and `- [x] `
        let t = after.trim_start_matches([' ', '\t']);
        let b = t.as_bytes();
        if sp_after > 0
            && b.len() >= 3
            && b[0] == b'['
            && matches!(b[1], b' ' | b'x' | b'X')
            && b[2] == b']'
            && (b.len() == 3 || b[3] == b' ' || b[3] == b'\t')
        {
            let checked = b[1] != b' ';
            let close = ws + 1 + sp_after + 3;
            let after_close =
                line[close..].len() - line[close..].trim_start_matches([' ', '\t']).len();
            return Block {
                kind: LineKind::Task { depth, checked },
                content: close + after_close,
                hidden: Vec::new(),
                glyphs: vec![Glyph {
                    range: base + ws..base + close,
                    text: if checked { "☑" } else { "☐" }.into(),
                }],
            };
        }
        return Block {
            kind: LineKind::Bullet { depth },
            content: ws + 1 + sp_after.min(1),
            hidden: Vec::new(),
            glyphs: vec![Glyph {
                range: base + ws..base + ws + 1,
                text: "•".into(),
            }],
        };
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &rest[digits..];
        if after.starts_with(['.', ')'])
            && (after.len() == 1 || after[1..].starts_with([' ', '\t']))
        {
            let sp = (after.len() > 1) as usize;
            return plain(LineKind::Ordered { depth }, ws + digits + 1 + sp);
        }
    }
    plain(LineKind::Paragraph, ws)
}

fn count_run(s: &str, c: char) -> usize {
    s.chars().take_while(|x| *x == c).count()
}

/// Inline syntax of `content` (absolute offset `base`): spans and hidden ranges.
fn inline(content: &str, base: usize, spans: &mut Vec<Span>, hidden: &mut Vec<Range<usize>>) {
    let abs = |r: Range<usize>| base + r.start..base + r.end;
    let mut code: Vec<Range<usize>> = Vec::new();
    let mut links: Vec<(Range<usize>, usize)> = Vec::new();
    let hide_pair = |r: &Range<usize>,
                     n: usize,
                     spans: &mut Vec<Span>,
                     hidden: &mut Vec<Range<usize>>,
                     style: Style| {
        spans.push(Span {
            range: abs(r.clone()),
            style,
        });
        if r.len() > 2 * n {
            for h in [r.start..r.start + n, r.end - n..r.end] {
                hidden.push(abs(h));
            }
        }
    };
    for (ev, r) in Parser::new_ext(content, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        match ev {
            Event::Start(Tag::Strong) => {
                let s = &content[r.clone()];
                let ok = s.starts_with("**") || s.starts_with("__");
                hide_pair(
                    &r,
                    if ok { 2 } else { 0 },
                    spans,
                    hidden,
                    sty(|s| s.bold = true),
                );
            }
            Event::Start(Tag::Emphasis) => {
                let s = &content[r.clone()];
                let ok = s.starts_with(['*', '_']);
                hide_pair(&r, ok as usize, spans, hidden, sty(|s| s.italic = true));
            }
            Event::Start(Tag::Strikethrough) => {
                let n = count_run(&content[r.clone()], '~');
                hide_pair(&r, n, spans, hidden, sty(|s| s.strike = true));
            }
            Event::Code(_) => {
                let n = count_run(&content[r.clone()], '`');
                hide_pair(&r, n, spans, hidden, sty(|s| s.code = true));
                code.push(r);
            }
            Event::Start(Tag::Link { link_type, .. }) => {
                links.push((r.clone(), r.start + 1));
                let s = &content[r.clone()];
                if matches!(link_type, LinkType::Autolink | LinkType::Email) {
                    hidden.push(abs(r.start..r.start + 1));
                    hidden.push(abs(r.end - 1..r.end));
                } else if s.starts_with('[') {
                    hidden.push(abs(r.start..r.start + 1));
                }
                spans.push(Span {
                    range: abs(r.clone()),
                    style: sty(|s| s.link = true),
                });
            }
            Event::End(TagEnd::Link) => {
                if let Some((lr, last)) = links.pop()
                    && content[lr.clone()].starts_with('[')
                    && last < lr.end
                {
                    hidden.push(abs(last..lr.end));
                }
            }
            _ => {
                if let Some(top) = links.last_mut() {
                    top.1 = top.1.max(r.end);
                }
            }
        }
    }
    let in_code = |at: usize| code.iter().any(|c| c.contains(&at));
    // Wikilinks `[[target|alias]]`.
    let mut i = 0;
    while let Some(p) = content[i..].find("[[") {
        let s = i + p;
        let Some(q) = content[s + 2..].find("]]") else {
            break;
        };
        let e = s + 2 + q;
        let inner = &content[s + 2..e];
        i = e + 2;
        if inner.is_empty() || in_code(s) || (s > 0 && content.as_bytes()[s - 1] == b'!') {
            continue;
        }
        let shown_start = inner.find('|').map_or(s + 2, |b| s + 2 + b + 1);
        hidden.push(abs(s..shown_start));
        hidden.push(abs(e..e + 2));
        spans.push(Span {
            range: abs(shown_start..e),
            style: sty(|x| x.wikilink = true),
        });
    }
    // Highlights `==text==`.
    let mut i = 0;
    while let Some(p) = content[i..].find("==") {
        let s = i + p;
        let Some(q) = content[s + 2..].find("==") else {
            break;
        };
        let e = s + 2 + q;
        i = e + 2;
        let inner = &content[s + 2..e];
        if inner.is_empty() || inner.starts_with(' ') || inner.ends_with(' ') || in_code(s) {
            continue;
        }
        hidden.push(abs(s..s + 2));
        hidden.push(abs(e..e + 2));
        spans.push(Span {
            range: abs(s + 2..e),
            style: sty(|x| x.highlight = true),
        });
    }
    // Tags `#tag`.
    for (s, _) in content.match_indices('#') {
        let prev_ok = s == 0
            || content[..s]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace() || c == '(');
        if !prev_ok || in_code(s) {
            continue;
        }
        let body: String = content[s + 1..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | '-'))
            .collect();
        if body.is_empty() || body.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        spans.push(Span {
            range: abs(s..s + 1 + body.len()),
            style: sty(|x| x.tag = true),
        });
    }
}

/// Analyse one line.
pub fn spec(text: &str, info: &LineInfo) -> LineSpec {
    let r = info.range.clone();
    let line = &text[r.clone()];
    let mut spans = Vec::new();
    let mut hidden = Vec::new();
    let mut glyphs = Vec::new();
    let kind = match info.state {
        State::Frontmatter => {
            spans.push(Span {
                range: r.clone(),
                style: sty(|s| s.dim = true),
            });
            LineKind::Frontmatter
        }
        State::FenceOpen | State::FenceClose => {
            hidden.push(r.clone());
            LineKind::Fence
        }
        State::FenceBody => LineKind::Code,
        State::Table => LineKind::Table,
        State::Normal => {
            let b = classify(line, r.start);
            hidden = b.hidden;
            glyphs = b.glyphs;
            if matches!(
                b.kind,
                LineKind::Heading(_)
                    | LineKind::Bullet { .. }
                    | LineKind::Ordered { .. }
                    | LineKind::Task { .. }
                    | LineKind::Quote { .. }
                    | LineKind::Paragraph
            ) {
                inline(
                    &line[b.content..],
                    r.start + b.content,
                    &mut spans,
                    &mut hidden,
                );
            }
            if matches!(b.kind, LineKind::Rule) {
                hidden.push(r.clone());
            }
            b.kind
        }
    };
    LineSpec {
        range: r,
        kind,
        spans,
        hidden: merge(hidden),
        glyphs,
    }
}

/// Every line analysed (tests and small texts; the editor calls [`spec`]
/// only for the lines it draws).
pub fn analyze(text: &str) -> Vec<LineSpec> {
    scan(text).iter().map(|i| spec(text, i)).collect()
}

/// The combined style of the spans covering source byte `at`.
pub fn style_at(spec: &LineSpec, at: usize) -> Style {
    spec.spans
        .iter()
        .filter(|s| s.range.start <= at && at < s.range.end)
        .fold(Style::default(), |a, s| a.or(s.style))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> LineSpec {
        analyze(line).remove(0)
    }

    fn shown(line: &str) -> String {
        let s = one(line);
        let mut out = String::new();
        for (i, c) in line.char_indices() {
            if !s.hidden.iter().any(|h| h.contains(&i)) {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn lines_and_units() {
        let t =
            "---\ntitle: x\n---\n# H\n```rs\nlet a;\n```\n| a | b |\n|---|---|\n| 1 | 2 |\nend\n";
        let i = scan(t);
        let states: Vec<_> = i.iter().map(|l| l.state).collect();
        use State::*;
        assert_eq!(
            states,
            [
                Frontmatter,
                Frontmatter,
                Frontmatter,
                Normal,
                FenceOpen,
                FenceBody,
                FenceClose,
                Table,
                Table,
                Table,
                Normal,
                Normal
            ]
        );
        assert_eq!(i[5].unit, 4..7);
        assert_eq!(i[8].unit, 7..10);
        assert_eq!(i.last().unwrap().range, t.len()..t.len(), "empty last line");
        assert_eq!(scan("").len(), 1);
    }

    #[test]
    fn unterminated_fence_runs_to_the_end() {
        let i = scan("```\na\nb");
        assert!(i.iter().all(|l| l.unit == (0..3)));
        assert_eq!(i[2].state, State::FenceBody);
    }

    #[test]
    fn headings_hide_the_hashes() {
        let s = one("## Two words");
        assert_eq!(s.kind, LineKind::Heading(2));
        assert_eq!(shown("## Two words"), "Two words");
        assert_eq!(one("#hashtag").kind, LineKind::Paragraph);
        assert_eq!(one("####### seven").kind, LineKind::Paragraph);
        assert_eq!(one("#").kind, LineKind::Heading(1));
    }

    #[test]
    fn inline_markers_are_hidden() {
        assert_eq!(shown("a **b** *c* ~~d~~ `e`"), "a b c d e");
        assert_eq!(shown("a __b__ _c_"), "a b c");
        assert_eq!(shown("[text](http://x.y/z) end"), "text end");
        assert_eq!(
            shown("see [[Note|alias]] and [[Other]]"),
            "see alias and Other"
        );
        assert_eq!(shown("==hi== there"), "hi there");
        assert_eq!(shown("<https://a.b>"), "https://a.b");
    }

    #[test]
    fn unmatched_markers_stay() {
        assert_eq!(shown("2 * 3 * 4"), "2 * 3 * 4");
        assert_eq!(shown("a ** b"), "a ** b");
        assert_eq!(shown("[[open"), "[[open");
        assert_eq!(shown("a == b"), "a == b");
    }

    #[test]
    fn code_spans_are_literal() {
        assert_eq!(shown("`**x**` and [[a]]"), "**x** and a");
        let s = one("`#tag`");
        assert!(s.spans.iter().all(|sp| !sp.style.tag));
    }

    #[test]
    fn bold_italic_triple_hides_all_stars() {
        assert_eq!(shown("***x***"), "x");
    }

    #[test]
    fn lists_tasks_quotes() {
        let s = one("  - item");
        assert_eq!(s.kind, LineKind::Bullet { depth: 1 });
        assert_eq!(s.glyphs[0].text, "•");
        assert_eq!(s.glyphs[0].range, 2..3);
        let t = one("- [x] done **b**");
        assert_eq!(
            t.kind,
            LineKind::Task {
                depth: 0,
                checked: true
            }
        );
        assert_eq!(t.glyphs[0].range, 0..5);
        assert_eq!(t.glyphs[0].text, "☑");
        assert_eq!(
            one("- [ ]").kind,
            LineKind::Task {
                depth: 0,
                checked: false
            }
        );
        assert_eq!(one("-notalist").kind, LineKind::Paragraph);
        assert_eq!(one("3. third").kind, LineKind::Ordered { depth: 0 });
        assert_eq!(one("1)x").kind, LineKind::Paragraph);
        let q = one("> > nested");
        assert_eq!(q.kind, LineKind::Quote { depth: 2 });
        assert_eq!(shown("> > nested"), "nested");
    }

    #[test]
    fn rules_canvas_blank_tags() {
        assert_eq!(one("---x").kind, LineKind::Paragraph);
        assert_eq!(one("* * *").kind, LineKind::Rule);
        assert_eq!(one("***").kind, LineKind::Rule);
        assert_eq!(
            one("{canvas: arch}").kind,
            LineKind::Canvas { id: "arch".into() }
        );
        assert_eq!(one("   ").kind, LineKind::Blank);
        let s = one("x #todo/now and #2024");
        let tags: Vec<_> = s.spans.iter().filter(|s| s.style.tag).collect();
        assert_eq!(tags.len(), 1);
        assert_eq!(&"x #todo/now and #2024"[tags[0].range.clone()], "#todo/now");
    }

    #[test]
    fn fences_hide_only_the_fence_lines() {
        let a = analyze("```rs\ncode **x**\n```");
        assert_eq!(a[0].kind, LineKind::Fence);
        assert_eq!(a[0].hidden, vec![0..5]);
        assert_eq!(a[1].kind, LineKind::Code);
        assert!(a[1].hidden.is_empty() && a[1].spans.is_empty());
    }

    #[test]
    fn active_lines_cover_selection_and_units() {
        let t = "a\n```\nx\n```\nb";
        let i = scan(t);
        assert_eq!(active_lines(&i, 0..0), [true, false, false, false, false]);
        assert_eq!(active_lines(&i, 6..6), [false, true, true, true, false]);
        assert_eq!(active_lines(&i, 0..t.len()), [true; 5]);
        assert_eq!(line_at(&i, 2), 1);
        assert_eq!(line_at(&i, t.len()), 4);
    }

    #[test]
    fn crlf_lines_exclude_the_cr() {
        let i = scan("a\r\nb");
        assert_eq!(i[0].range, 0..1);
        assert_eq!(i[1].range, 3..4);
    }
}
