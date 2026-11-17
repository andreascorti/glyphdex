//! Per-line markdown analysis for the live editor.
//!
//! [`scan`] is a cheap pass (line ranges plus the multi-line state: front
//! matter, fenced code, tables). [`paragraph`] says which lines form one
//! paragraph (a paragraph line or list item with the plain lines that
//! continue it), and [`analyze_run`] analyses such a run: what each line is,
//! which source ranges are styled, which are hidden (the markers, when the
//! caret is not on the line), which are replaced by a glyph and which are
//! links. Inline syntax is parsed over the whole paragraph, so `**bold**`
//! across a line break is hidden correctly. Only the lines that are drawn
//! need analysing, so a keystroke never re-parses the note.
//!
//! shortcut: a run is at most 63 lines around the line asked for (a longer
//! unbroken block is analysed in overlapping windows); upgrade by caching
//! per block.

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

use crate::blocks::{self, ImageRef};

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
    /// An image alone on its line (`![[a.png]]`, `![](a.png)`).
    Image(ImageRef),
    /// An embed that is not an image (`![[Note]]`): drawn as a muted line.
    Embed(String),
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

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// `[[target|alias]]`: the note title or path.
    Wiki(String),
    /// `[text](url)`, `<url>` or a bare `https://` address.
    Url(String),
}

/// The visible text of a link, as a source range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub target: LinkTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSpec {
    /// Source range, without the line break.
    pub range: Range<usize>,
    pub kind: LineKind,
    /// Where the line's own text starts, after its list or quote marker (the
    /// hanging indent of a wrapped line is the width of what precedes it).
    pub content: usize,
    pub links: Vec<LinkSpan>,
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
    /// A line of an Obsidian callout (`> [!note]` and the quote lines after it).
    Callout,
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
            if j - i >= 2 && is_table_sep(src(i + 1)) {
                for k in i..j {
                    states[k] = State::Table;
                    units[k] = i..j;
                }
            }
            i = j;
        } else if blocks::callout_header(src(i)).is_some() {
            let mut j = i + 1;
            while j < n && src(j).trim_start_matches(' ').starts_with('>') {
                j += 1;
            }
            for k in i..j {
                states[k] = State::Callout;
                units[k] = i..j;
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
/// selection touches, and the whole unit of a fenced block or table. The
/// active lines are always contiguous.
pub fn active_range(infos: &[LineInfo], sel: Range<usize>) -> Range<usize> {
    let (a, b) = (line_at(infos, sel.start), line_at(infos, sel.end));
    infos[a].unit.start.min(infos[b].unit.start)..infos[a].unit.end.max(infos[b].unit.end)
}

/// [`active_range`] as one flag per line.
pub fn active_lines(infos: &[LineInfo], sel: Range<usize>) -> Vec<bool> {
    let r = active_range(infos, sel);
    (0..infos.len()).map(|i| r.contains(&i)).collect()
}

// ----- one line ----------------------------------------------------------------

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

pub(crate) struct Block {
    pub kind: LineKind,
    /// Where inline content starts, relative to the line.
    pub content: usize,
    pub hidden: Vec<Range<usize>>,
    pub glyphs: Vec<Glyph>,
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

pub(crate) fn is_rule(rest: &str) -> bool {
    let Some(c) = rest.chars().next().filter(|c| "-*_".contains(*c)) else {
        return false;
    };
    let t: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && t.chars().all(|x| x == c)
}

pub(crate) fn classify(line: &str, base: usize) -> Block {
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
    if width < 4 && rest.starts_with("![") {
        match blocks::parse_embed_line(line) {
            Some(Ok(img)) => return plain(LineKind::Image(img), line.len()),
            Some(Err(name)) => return plain(LineKind::Embed(name), line.len()),
            None => {}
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
        // Disc, circle, square by nesting level (a tab is one level, four
        // spaces are one level, two spaces too).
        let (tabs, spaces) = (
            line[..ws].matches('\t').count(),
            line[..ws].matches(' ').count(),
        );
        let level = tabs
            + match spaces {
                0 => 0,
                1..=4 => 1,
                5..=8 => 2,
                _ => 3,
            };
        let glyph = ["•", "◦", "▪"][level.min(2)];
        return Block {
            kind: LineKind::Bullet { depth },
            content: ws + 1 + sp_after.min(1),
            hidden: Vec::new(),
            glyphs: vec![Glyph {
                range: base + ws..base + ws + 1,
                text: glyph.into(),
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

// ----- paragraphs and inline syntax ------------------------------------------

fn count_run(s: &str, c: char) -> usize {
    s.chars().take_while(|x| *x == c).count()
}

/// Inline results in the coordinates of the joined paragraph text.
#[derive(Default)]
struct Inline {
    spans: Vec<(Range<usize>, Style)>,
    hidden: Vec<Range<usize>>,
    links: Vec<(Range<usize>, LinkTarget)>,
}

fn inline(j: &str) -> Inline {
    let mut out = Inline::default();
    let mut code: Vec<Range<usize>> = Vec::new();
    // Every markdown link in full (`[t](u)`, `<u>`): bare URLs inside are not
    // links of their own.
    let mut link_full: Vec<Range<usize>> = Vec::new();
    // Open links: whole range, end of the last child, destination.
    let mut open: Vec<(Range<usize>, usize, String, bool)> = Vec::new();
    let pair = |out: &mut Inline, r: &Range<usize>, n: usize, style: Style| {
        out.spans.push((r.clone(), style));
        if r.len() > 2 * n {
            out.hidden.push(r.start..r.start + n);
            out.hidden.push(r.end - n..r.end);
        }
    };
    for (ev, r) in Parser::new_ext(j, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        match ev {
            Event::Start(Tag::Strong) => {
                let s = &j[r.clone()];
                let ok = s.starts_with("**") || s.starts_with("__");
                pair(&mut out, &r, if ok { 2 } else { 0 }, sty(|s| s.bold = true));
            }
            Event::Start(Tag::Emphasis) => {
                let ok = j[r.clone()].starts_with(['*', '_']);
                pair(&mut out, &r, ok as usize, sty(|s| s.italic = true));
            }
            Event::Start(Tag::Strikethrough) => {
                let n = count_run(&j[r.clone()], '~');
                pair(&mut out, &r, n, sty(|s| s.strike = true));
            }
            Event::Code(_) => {
                let n = count_run(&j[r.clone()], '`');
                pair(&mut out, &r, n, sty(|s| s.code = true));
                code.push(r);
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                let auto = matches!(link_type, LinkType::Autolink | LinkType::Email);
                open.push((r.clone(), r.start + 1, dest_url.to_string(), auto));
                if auto {
                    out.hidden.push(r.start..r.start + 1);
                    out.hidden.push(r.end - 1..r.end);
                } else if j[r.clone()].starts_with('[') {
                    out.hidden.push(r.start..r.start + 1);
                }
                out.spans.push((r.clone(), sty(|s| s.link = true)));
                link_full.push(r);
            }
            Event::End(TagEnd::Link) => {
                if let Some((lr, last, url, auto)) = open.pop() {
                    let shown = if auto {
                        lr.start + 1..lr.end - 1
                    } else if j[lr.clone()].starts_with('[') {
                        if last < lr.end {
                            out.hidden.push(last..lr.end);
                        }
                        lr.start + 1..last
                    } else {
                        lr.clone()
                    };
                    if shown.start < shown.end {
                        out.links.push((shown, LinkTarget::Url(url)));
                    }
                }
            }
            _ => {
                if let Some(top) = open.last_mut() {
                    top.1 = top.1.max(r.end);
                }
            }
        }
    }
    let in_code = |at: usize| code.iter().any(|c| c.contains(&at));
    // Wikilinks `[[target|alias]]`, on one line.
    let mut i = 0;
    while let Some(p) = j[i..].find("[[") {
        let s = i + p;
        let Some(q) = j[s + 2..].find("]]") else {
            break;
        };
        let e = s + 2 + q;
        let inner = &j[s + 2..e];
        i = e + 2;
        if inner.is_empty()
            || inner.contains('\n')
            || in_code(s)
            || (s > 0 && j.as_bytes()[s - 1] == b'!')
        {
            continue;
        }
        let shown_start = inner.find('|').map_or(s + 2, |b| s + 2 + b + 1);
        out.hidden.push(s..shown_start);
        out.hidden.push(e..e + 2);
        out.spans.push((shown_start..e, sty(|x| x.wikilink = true)));
        let target = inner.split(['|', '#']).next().unwrap_or("").trim();
        if !target.is_empty() && shown_start < e {
            out.links
                .push((shown_start..e, LinkTarget::Wiki(target.to_string())));
        }
    }
    // Highlights `==text==`, on one line.
    let mut i = 0;
    while let Some(p) = j[i..].find("==") {
        let s = i + p;
        let Some(q) = j[s + 2..].find("==") else {
            break;
        };
        let e = s + 2 + q;
        i = e + 2;
        let inner = &j[s + 2..e];
        if inner.is_empty()
            || inner.contains('\n')
            || inner.starts_with(' ')
            || inner.ends_with(' ')
            || in_code(s)
        {
            continue;
        }
        out.hidden.push(s..s + 2);
        out.hidden.push(e..e + 2);
        out.spans.push((s + 2..e, sty(|x| x.highlight = true)));
    }
    // Tags `#tag`.
    for (s, _) in j.match_indices('#') {
        let prev_ok = s == 0
            || j[..s]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace() || c == '(');
        if !prev_ok || in_code(s) {
            continue;
        }
        let body: String = j[s + 1..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | '-'))
            .collect();
        if body.is_empty() || body.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        out.spans
            .push((s..s + 1 + body.len(), sty(|x| x.tag = true)));
    }
    // Bare addresses.
    for (s, _) in j.match_indices("http") {
        let rest = &j[s..];
        if !(rest.starts_with("http://") || rest.starts_with("https://"))
            || in_code(s)
            || link_full.iter().any(|l| l.contains(&s))
            || out.links.iter().any(|(l, _)| l.contains(&s))
            || j[..s]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let len = rest
            .find(|c: char| c.is_whitespace() || "<>)]\"'".contains(c))
            .unwrap_or(rest.len());
        let url = rest[..len].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if url.len() > "https://".len() {
            out.spans.push((s..s + url.len(), sty(|x| x.link = true)));
            out.links
                .push((s..s + url.len(), LinkTarget::Url(url.to_string())));
        }
    }
    out
}

/// Which line a piece of a paragraph came from and where.
struct Seg {
    /// Start in the joined text.
    joined: usize,
    /// Start in the source.
    src: usize,
    len: usize,
    line: usize,
}

/// Split a joined-text range into per-line source ranges.
fn to_source(segs: &[Seg], r: &Range<usize>) -> Vec<(usize, Range<usize>)> {
    segs.iter()
        .filter_map(|g| {
            let (a, b) = (r.start.max(g.joined), r.end.min(g.joined + g.len));
            (a < b).then(|| (g.line, g.src + (a - g.joined)..g.src + (b - g.joined)))
        })
        .collect()
}

fn is_inline_kind(k: &LineKind) -> bool {
    matches!(
        k,
        LineKind::Heading(_)
            | LineKind::Bullet { .. }
            | LineKind::Ordered { .. }
            | LineKind::Task { .. }
            | LineKind::Quote { .. }
            | LineKind::Paragraph
    )
}

/// Lines whose text is inline markdown (a callout's lines are quotes).
fn inline_state(s: State) -> bool {
    matches!(s, State::Normal | State::Callout)
}

/// What a line is, without analysing its inline syntax.
pub fn line_kind(text: &str, info: &LineInfo) -> LineKind {
    kind_of(text, info)
}

fn kind_of(text: &str, info: &LineInfo) -> LineKind {
    classify(&text[info.range.clone()], 0).kind
}

/// The lines (indices into `infos`) that form the paragraph holding line `i`.
pub fn paragraph(text: &str, infos: &[LineInfo], i: usize) -> Range<usize> {
    const REACH: usize = 31;
    let single = i..i + 1;
    if !inline_state(infos[i].state) || !is_inline_kind(&kind_of(text, &infos[i])) {
        return single;
    }
    let continues = |k: usize| -> bool {
        use LineKind::*;
        k > 0
            && inline_state(infos[k].state)
            && inline_state(infos[k - 1].state)
            && matches!(
                (kind_of(text, &infos[k - 1]), kind_of(text, &infos[k])),
                (
                    Paragraph | Bullet { .. } | Ordered { .. } | Task { .. },
                    Paragraph
                ) | (Quote { .. }, Quote { .. })
            )
    };
    let mut a = i;
    while a > 0 && i - a < REACH && continues(a) {
        a -= 1;
    }
    let mut b = i + 1;
    while b < infos.len() && b - i <= REACH && continues(b) {
        b += 1;
    }
    a..b
}

fn single(info: &LineInfo) -> LineSpec {
    let r = info.range.clone();
    let mut spans = Vec::new();
    let mut hidden = Vec::new();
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
        State::Normal | State::Callout => unreachable!("analysed as a run"),
    };
    LineSpec {
        content: r.start,
        range: r,
        kind,
        links: Vec::new(),
        spans,
        hidden: merge(hidden),
        glyphs: Vec::new(),
    }
}

/// Analyse the lines `run` of `infos` (see [`paragraph`]); one spec per line.
pub fn analyze_run(text: &str, infos: &[LineInfo], run: Range<usize>) -> Vec<LineSpec> {
    let lines = &infos[run];
    if lines.iter().any(|l| !inline_state(l.state)) {
        return lines
            .iter()
            .map(|l| {
                if inline_state(l.state) {
                    analyze_run(text, std::slice::from_ref(l), 0..1).remove(0)
                } else {
                    single(l)
                }
            })
            .collect();
    }
    let mut specs: Vec<LineSpec> = Vec::new();
    let mut segs: Vec<Seg> = Vec::new();
    let mut joined = String::new();
    for (k, info) in lines.iter().enumerate() {
        let r = info.range.clone();
        let line = &text[r.clone()];
        let b = classify(line, r.start);
        let (hidden, glyphs) = (b.hidden, b.glyphs);
        let mut hidden = hidden;
        if b.kind == LineKind::Rule {
            hidden.push(r.clone());
        }
        if is_inline_kind(&b.kind) {
            if !joined.is_empty() {
                joined.push('\n');
            }
            segs.push(Seg {
                joined: joined.len(),
                src: r.start + b.content,
                len: line.len() - b.content,
                line: k,
            });
            joined.push_str(&line[b.content..]);
        }
        specs.push(LineSpec {
            content: r.start + b.content,
            range: r,
            kind: b.kind,
            links: Vec::new(),
            spans: Vec::new(),
            hidden,
            glyphs,
        });
    }
    let inl = inline(&joined);
    for (r, st) in &inl.spans {
        for (k, sr) in to_source(&segs, r) {
            specs[k].spans.push(Span {
                range: sr,
                style: *st,
            });
        }
    }
    for r in &inl.hidden {
        for (k, sr) in to_source(&segs, r) {
            specs[k].hidden.push(sr);
        }
    }
    for (r, t) in &inl.links {
        for (k, sr) in to_source(&segs, r) {
            specs[k].links.push(LinkSpan {
                range: sr,
                target: t.clone(),
            });
        }
    }
    for s in &mut specs {
        s.hidden = merge(std::mem::take(&mut s.hidden));
        s.links.sort_by_key(|l| l.range.start);
    }
    specs
}

impl LineSpec {
    /// The same spec with every offset made relative to `origin` (the start
    /// of the line when it was analysed inside a paragraph text), so equal
    /// lines at different places have equal specs.
    pub fn rebase(mut self, origin: usize) -> LineSpec {
        let sh = |r: &Range<usize>| r.start - origin..r.end - origin;
        self.range = sh(&self.range);
        self.content -= origin;
        for l in &mut self.links {
            l.range = sh(&l.range);
        }
        for s in &mut self.spans {
            s.range = sh(&s.range);
        }
        for h in &mut self.hidden {
            *h = sh(h);
        }
        for g in &mut self.glyphs {
            g.range = sh(&g.range);
        }
        self
    }
}

/// A line of inline text with no block syntax at all (a table cell, a
/// callout title): `# x` and `- x` are text here, `**x**` is still bold.
pub fn spec_inline(line: &str) -> LineSpec {
    let mut inl = inline(line);
    let mut spec = LineSpec {
        range: 0..line.len(),
        kind: LineKind::Paragraph,
        content: 0,
        links: Vec::new(),
        spans: Vec::new(),
        hidden: Vec::new(),
        glyphs: Vec::new(),
    };
    for (r, st) in inl.spans.drain(..) {
        spec.spans.push(Span {
            range: r,
            style: st,
        });
    }
    spec.hidden = merge(std::mem::take(&mut inl.hidden));
    spec.links = inl
        .links
        .into_iter()
        .map(|(range, target)| LinkSpan { range, target })
        .collect();
    spec.links.sort_by_key(|l| l.range.start);
    spec
}

/// One line analysed on its own (it is its own paragraph).
pub fn spec(text: &str, info: &LineInfo) -> LineSpec {
    analyze_run(text, std::slice::from_ref(info), 0..1).remove(0)
}

/// Every line analysed (tests and small texts; the editor analyses only the
/// paragraphs it draws).
pub fn analyze(text: &str) -> Vec<LineSpec> {
    let infos = scan(text);
    let mut out = Vec::with_capacity(infos.len());
    let mut i = 0;
    while i < infos.len() {
        let p = paragraph(text, &infos, i);
        // A window may start before `i`: only take from `i` on.
        let specs = analyze_run(text, &infos, p.clone());
        out.extend(specs.into_iter().skip(i - p.start));
        i = p.end;
    }
    out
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
        assert_eq!(s.glyphs[0].text, "◦");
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
    fn bullets_differ_by_depth() {
        let g = |l: &str| one(l).glyphs[0].text.clone();
        assert_eq!(g("- a"), "•");
        assert_eq!(g("  - a"), "◦");
        assert_eq!(g("    - a"), "◦");
        assert_eq!(g("\t- a"), "◦");
        assert_eq!(g("        - a"), "▪");
        assert_eq!(g("\t\t- a"), "▪");
        assert_eq!(g("\t\t\t- a"), "▪");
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

    fn shown_all(doc: &str) -> String {
        let specs = analyze(doc);
        let mut out = String::new();
        for (i, c) in doc.char_indices() {
            if !specs
                .iter()
                .any(|s| s.hidden.iter().any(|h| h.contains(&i)))
            {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn inline_syntax_spans_the_lines_of_a_paragraph() {
        assert_eq!(
            shown_all("a **bold\nstill** b\n\nnext"),
            "a bold\nstill b\n\nnext"
        );
        assert_eq!(shown_all("some `code\nacross` x"), "some code\nacross x");
        assert_eq!(shown_all("*a\nb*"), "a\nb");
        // A blank line ends the paragraph: the markers stay.
        assert_eq!(shown_all("**a\n\nb**"), "**a\n\nb**");
        // A list item continues over its plain lines, not over the next item.
        assert_eq!(
            shown_all("- one **two\n  three** four\n- x"),
            "- one two\n  three four\n- x"
        );
        assert_eq!(shown_all("- **a\n- b**"), "- **a\n- b**");
        assert_eq!(shown_all("> *a\n> b*"), "a\nb");
        // A heading is its own block.
        assert_eq!(shown_all("# **a\nb**"), "**a\nb**");
    }

    #[test]
    fn paragraph_bounds() {
        let t = "intro\ncont\n\n- item\n  more\n- next\n# H\ntext";
        let i = scan(t);
        assert_eq!(paragraph(t, &i, 0), 0..2);
        assert_eq!(paragraph(t, &i, 1), 0..2);
        assert_eq!(paragraph(t, &i, 2), 2..3);
        assert_eq!(paragraph(t, &i, 3), 3..5);
        assert_eq!(paragraph(t, &i, 4), 3..5);
        assert_eq!(paragraph(t, &i, 5), 5..6);
        assert_eq!(paragraph(t, &i, 6), 6..7);
        assert_eq!(paragraph(t, &i, 7), 7..8);
    }

    #[test]
    fn a_very_long_paragraph_is_analysed_in_bounded_windows() {
        let t = "word\n".repeat(500);
        let i = scan(&t);
        let p = paragraph(&t, &i, 250);
        assert!(p.len() <= 63 && p.contains(&250), "{p:?}");
        assert_eq!(analyze(&t).len(), i.len());
    }

    #[test]
    fn content_starts_after_the_marker() {
        let content = |l: &str| {
            let s = one(l);
            s.content - s.range.start
        };
        assert_eq!(content("plain"), 0);
        assert_eq!(content("  - item"), 4);
        assert_eq!(content("- [ ] task"), 6);
        assert_eq!(content("10. ten"), 4);
        assert_eq!(content("> quote"), 2);
        assert_eq!(content("## Head"), 3);
    }

    #[test]
    fn links_are_found_with_their_visible_text() {
        let t = "see [[Note#Sec|the note]] and [x](https://a.b/c) or https://d.e/f. <https://g.h>";
        let s = one(t);
        let got: Vec<(String, LinkTarget)> = s
            .links
            .iter()
            .map(|l| (t[l.range.clone()].to_string(), l.target.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("the note".into(), LinkTarget::Wiki("Note".into())),
                ("x".into(), LinkTarget::Url("https://a.b/c".into())),
                (
                    "https://d.e/f".into(),
                    LinkTarget::Url("https://d.e/f".into())
                ),
                ("https://g.h".into(), LinkTarget::Url("https://g.h".into())),
            ]
        );
        assert!(one("`https://code.x`").links.is_empty());
        assert!(one("[[a]] `[[b]]`").links.len() == 1);
    }

    #[test]
    fn crlf_lines_exclude_the_cr() {
        let i = scan("a\r\nb");
        assert_eq!(i[0].range, 0..1);
        assert_eq!(i[1].range, 3..4);
    }
}
