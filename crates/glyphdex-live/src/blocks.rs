//! Block syntax of the live editor: fenced code, GFM tables, Obsidian
//! callouts and image embeds, parsed from the source as pure functions on
//! source offsets. The editor draws these blocks rendered when the caret is
//! outside them; this module only says what is in them, never how it looks.
//!
//! Nothing here changes text, except [`format_table`] and [`table_tab`]'s
//! sibling edits, which the user asks for with a key.

use std::ops::Range;

use crate::{
    lists::{TextEdit, eol},
    markdown::LineInfo,
};

// ----- fenced code -------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    /// The info string's first word (`rust`), lower-cased; empty without one.
    pub lang: String,
    /// The code, without the fence lines and the last line break.
    pub body: Range<usize>,
    /// The code lines (source ranges, without line breaks).
    pub lines: Vec<Range<usize>>,
    /// Whether a closing fence was found.
    pub closed: bool,
}

/// The fence of the unit `unit` (lines of `infos`): `None` when the unit does
/// not start with a fence line.
pub fn parse_fence(text: &str, infos: &[LineInfo], unit: Range<usize>) -> Option<Fence> {
    let open = &text[infos.get(unit.start)?.range.clone()];
    let t = open.trim_start_matches(' ');
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let info = t[n * c.len_utf8()..].trim();
    let lang = info
        .split(|c: char| c.is_whitespace() || c == '{')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let last = unit.end - 1;
    let closed = last > unit.start && {
        let l = text[infos[last].range.clone()].trim_start_matches(' ');
        let run = l.chars().take_while(|x| *x == c).count();
        run >= n && l[run * c.len_utf8()..].trim().is_empty()
    };
    let body_end = if closed { last } else { unit.end };
    let lines: Vec<Range<usize>> = (unit.start + 1..body_end)
        .map(|i| infos[i].range.clone())
        .collect();
    let body = match (lines.first(), lines.last()) {
        (Some(a), Some(b)) => a.start..b.end,
        _ => {
            let at = infos[unit.start].range.end;
            at..at
        }
    };
    Some(Fence {
        lang,
        body,
        lines,
        closed,
    })
}

// ----- tables ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// No colon in the delimiter row (drawn left).
    #[default]
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The cell text, trimmed, as a source range (empty for an empty cell:
    /// then it sits where the caret goes).
    pub text: Range<usize>,
    /// The whole cell between its pipes.
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub header: Vec<Cell>,
    pub align: Vec<Align>,
    pub rows: Vec<Vec<Cell>>,
    /// Number of columns (the header's).
    pub cols: usize,
    /// Line index (in `infos`) of the header, delimiter row and of each row.
    pub lines: Range<usize>,
}

/// The cells of one table line, as source ranges (`base` is where the line
/// starts). A pipe is a separator unless it is escaped with a backslash.
pub fn split_cells(line: &str, base: usize) -> Vec<Cell> {
    let t = line.trim_end();
    let bytes = t.as_bytes();
    let mut pipes = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'|' => pipes.push(i),
            _ => {}
        }
        i += 1;
    }
    let lead = t.len() - t.trim_start().len();
    let mut start = lead;
    let mut seps = pipes.as_slice();
    if seps.first() == Some(&lead) {
        start = lead + 1;
        seps = &seps[1..];
    }
    let mut end = t.len();
    if let Some(&last) = seps.last()
        && last + 1 == t.len()
    {
        end = last;
        seps = &seps[..seps.len() - 1];
    }
    let mut cells = Vec::new();
    let mut from = start;
    for &p in seps.iter().chain(std::iter::once(&end)) {
        let seg = &t[from..p.max(from)];
        let l = seg.len() - seg.trim_start().len();
        let r = seg.trim_end().len();
        let (a, b) = if r > l {
            (from + l, from + r)
        } else {
            // An empty cell: the caret goes after one space when there is one.
            let at = (from + 1).min(p.max(from));
            (at, at)
        };
        cells.push(Cell {
            text: base + a..base + b,
            span: base + from..base + p.max(from),
        });
        from = p + 1;
    }
    cells
}

fn align_of(cell: &str) -> Option<Align> {
    let c = cell.trim();
    let (l, r) = (c.starts_with(':'), c.ends_with(':'));
    let dashes = c.trim_matches(':');
    (!dashes.is_empty() && dashes.chars().all(|x| x == '-')).then_some(match (l, r) {
        (true, true) => Align::Center,
        (false, true) => Align::Right,
        (true, false) => Align::Left,
        (false, false) => Align::None,
    })
}

/// Parse the table of the unit `unit`.
pub fn parse_table(text: &str, infos: &[LineInfo], unit: Range<usize>) -> Option<Table> {
    if unit.len() < 2 {
        return None;
    }
    let cells_of = |i: usize| split_cells(&text[infos[i].range.clone()], infos[i].range.start);
    let header = cells_of(unit.start);
    let delim = cells_of(unit.start + 1);
    let cols = header.len();
    let mut align: Vec<Align> = delim
        .iter()
        .map(|c| align_of(&text[c.text.clone()]).unwrap_or(Align::None))
        .collect();
    align.resize(cols, Align::None);
    let rows = (unit.start + 2..unit.end)
        .map(|i| {
            let mut r = cells_of(i);
            r.truncate(cols);
            while r.len() < cols {
                let at = infos[i].range.end;
                r.push(Cell {
                    text: at..at,
                    span: at..at,
                });
            }
            r
        })
        .collect();
    Some(Table {
        header,
        align,
        rows,
        cols,
        lines: unit,
    })
}

/// Tab / Shift+Tab in a raw table: the caret offset in the next (previous)
/// cell, over the delimiter row. `None` at the first and last cell.
pub fn table_tab(
    text: &str,
    infos: &[LineInfo],
    unit: Range<usize>,
    caret: usize,
    backward: bool,
) -> Option<usize> {
    let table = parse_table(text, infos, unit.clone())?;
    // Every cell, row by row, without the delimiter row.
    let mut all: Vec<&Cell> = table.header.iter().collect();
    for r in &table.rows {
        all.extend(r.iter());
    }
    let here = all
        .iter()
        .position(|c| c.span.start <= caret && caret <= c.span.end)
        .or_else(|| all.iter().rposition(|c| c.span.start <= caret))
        .unwrap_or(0);
    let to = if backward {
        here.checked_sub(1)?
    } else {
        (here + 1 < all.len()).then_some(here + 1)?
    };
    Some(all[to].text.start)
}

/// "Format table": pad every cell so the pipes line up. Only on request.
pub fn format_table(
    text: &str,
    infos: &[LineInfo],
    unit: Range<usize>,
    caret: usize,
) -> Option<TextEdit> {
    let t = parse_table(text, infos, unit.clone())?;
    let widths: Vec<usize> = (0..t.cols)
        .map(|c| {
            let w = std::iter::once(&t.header)
                .chain(t.rows.iter())
                .map(|r| text[r[c].text.clone()].chars().count())
                .max()
                .unwrap_or(0);
            w.max(3)
        })
        .collect();
    let pad = |s: &str, w: usize, a: Align| {
        let n = w - s.chars().count();
        match a {
            Align::Left | Align::None => format!("{s}{}", " ".repeat(n)),
            Align::Right => format!("{}{s}", " ".repeat(n)),
            Align::Center => format!("{}{s}{}", " ".repeat(n / 2), " ".repeat(n - n / 2)),
        }
    };
    let mut out_lines: Vec<String> = Vec::new();
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let head: Vec<String> = (0..t.cols)
        .map(|c| pad(&text[t.header[c].text.clone()], widths[c], t.align[c]))
        .collect();
    out_lines.push(line(head));
    out_lines.push(line(
        (0..t.cols)
            .map(|c| {
                let w = widths[c];
                match t.align[c] {
                    Align::None => "-".repeat(w),
                    Align::Left => format!(":{}", "-".repeat(w - 1)),
                    Align::Right => format!("{}:", "-".repeat(w - 1)),
                    Align::Center => format!(":{}:", "-".repeat(w - 2)),
                }
            })
            .collect(),
    ));
    for r in &t.rows {
        out_lines.push(line(
            (0..t.cols)
                .map(|c| pad(&text[r[c].text.clone()], widths[c], t.align[c]))
                .collect(),
        ));
    }
    let nl = eol(text);
    let new = out_lines.join(nl);
    let range = infos[unit.start].range.start..infos[unit.end - 1].range.end;
    // The caret keeps its row and column.
    let line_ix = (unit.start..unit.end)
        .rposition(|i| infos[i].range.start <= caret)
        .unwrap_or(0);
    let li = unit.start + line_ix;
    let row_cells = split_cells(&text[infos[li].range.clone()], infos[li].range.start);
    let col = row_cells
        .iter()
        .position(|c| c.span.end >= caret)
        .unwrap_or(t.cols - 1)
        .min(t.cols - 1);
    let mut pos = range.start;
    for l in out_lines.iter().take(line_ix) {
        pos += l.len() + nl.len();
    }
    let mut x = 2;
    for w in widths.iter().take(col) {
        x += w + 3;
    }
    let caret_new = pos + x;
    Some(TextEdit {
        range,
        text: new,
        anchor: caret_new,
        head: caret_new,
    })
}

// ----- callouts ----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Info,
    Tip,
    Warning,
    Danger,
    Success,
    Question,
    Quote,
    Abstract,
    Example,
    Bug,
    Todo,
}

impl CalloutKind {
    /// Obsidian's names and aliases; anything else is a note.
    pub fn from_name(name: &str) -> Self {
        match name.to_lowercase().as_str() {
            "info" => Self::Info,
            "tip" | "hint" | "important" => Self::Tip,
            "warning" | "caution" | "attention" => Self::Warning,
            "danger" | "error" | "failure" | "fail" | "missing" => Self::Danger,
            "success" | "check" | "done" => Self::Success,
            "question" | "help" | "faq" => Self::Question,
            "quote" | "cite" => Self::Quote,
            "abstract" | "summary" | "tldr" => Self::Abstract,
            "example" => Self::Example,
            "bug" => Self::Bug,
            "todo" => Self::Todo,
            _ => Self::Note,
        }
    }

    pub fn default_title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Info => "Info",
            Self::Tip => "Tip",
            Self::Warning => "Warning",
            Self::Danger => "Danger",
            Self::Success => "Success",
            Self::Question => "Question",
            Self::Quote => "Quote",
            Self::Abstract => "Abstract",
            Self::Example => "Example",
            Self::Bug => "Bug",
            Self::Todo => "Todo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callout {
    pub kind: CalloutKind,
    /// `Some(true)` for `[!x]+` (open), `Some(false)` for `[!x]-` (folded).
    pub fold: Option<bool>,
    /// The title text (source range); empty without one.
    pub title: Range<usize>,
    /// The body lines: source ranges after the quote marker.
    pub body: Vec<Range<usize>>,
}

/// `> [!type]+ title` on a line: the type name, fold marker and title range
/// (relative to the line).
pub fn callout_header(line: &str) -> Option<(String, Option<bool>, Range<usize>)> {
    let mut p = 0;
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 || !t.starts_with('>') {
        return None;
    }
    p += line.len() - t.len() + 1;
    if line[p..].starts_with(' ') {
        p += 1;
    }
    let rest = line[p..].strip_prefix("[!")?;
    let close = rest.find(']')?;
    let name = &rest[..close];
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return None;
    }
    let mut q = p + 2 + close + 1;
    let fold = match line[q..].chars().next() {
        Some('+') => {
            q += 1;
            Some(true)
        }
        Some('-') => {
            q += 1;
            Some(false)
        }
        _ => None,
    };
    let title = &line[q..];
    let l = title.len() - title.trim_start().len();
    let r = title.trim_end().len();
    let range = if r > l { q + l..q + r } else { q..q };
    Some((name.to_string(), fold, range))
}

/// Where a quote line's text starts (after `>` markers and one space).
fn quote_content(line: &str) -> usize {
    let mut p = 0;
    loop {
        let rest = &line[p..];
        let t = rest.trim_start_matches(' ');
        if !t.starts_with('>') {
            return p;
        }
        p += rest.len() - t.len() + 1;
        if line[p..].starts_with(' ') {
            p += 1;
        }
    }
}

pub fn parse_callout(text: &str, infos: &[LineInfo], unit: Range<usize>) -> Option<Callout> {
    let first = &infos[unit.start].range;
    let (name, fold, title) = callout_header(&text[first.clone()])?;
    let base = first.start;
    let body = (unit.start + 1..unit.end)
        .map(|i| {
            let r = &infos[i].range;
            let c = quote_content(&text[r.clone()]);
            r.start + c..r.end
        })
        .collect();
    Some(Callout {
        kind: CalloutKind::from_name(&name),
        fold,
        title: base + title.start..base + title.end,
        body,
    })
}

// ----- images ------------------------------------------------------------------

/// An image or embed alone on its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    /// The path or name as written (percent-decoded, without `#anchor`).
    pub src: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub alt: String,
    /// `![[x]]` rather than `![alt](x)`.
    pub wiki: bool,
    /// An `http(s)` address: shown as a link, never fetched.
    pub remote: bool,
}

const IMAGE_EXT: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"];

pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| IMAGE_EXT.contains(&e.to_lowercase().as_str()))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `300` or `300x200`.
fn size_of(s: &str) -> Option<(u32, Option<u32>)> {
    let (w, h) = match s.split_once('x') {
        Some((w, h)) => (w, Some(h)),
        None => (s, None),
    };
    let w = w.parse().ok()?;
    let h = match h {
        Some(h) => Some(h.parse().ok()?),
        None => None,
    };
    Some((w, h))
}

/// What a line holds when it is only an embed: `Ok(image)`, or `Err(name)`
/// for an embed that is not an image (a note, a PDF: shown as a muted line).
pub fn parse_embed_line(line: &str) -> Option<Result<ImageRef, String>> {
    let s = line.trim();
    if let Some(inner) = s.strip_prefix("![[").and_then(|r| r.strip_suffix("]]")) {
        if inner.is_empty() || inner.contains("[[") || inner.contains("]]") {
            return None;
        }
        let mut parts = inner.split('|');
        let target = parts.next().unwrap_or("");
        let name = target.split('#').next().unwrap_or("").trim();
        if name.is_empty() {
            return None;
        }
        let (mut width, mut height, mut alt) = (None, None, String::new());
        for o in parts {
            match size_of(o.trim()) {
                Some((w, h)) => (width, height) = (Some(w), h),
                None => alt = o.trim().to_string(),
            }
        }
        return Some(if is_image_name(name) {
            Ok(ImageRef {
                src: name.to_string(),
                width,
                height,
                alt,
                wiki: true,
                remote: false,
            })
        } else {
            Err(name.to_string())
        });
    }
    let inner = s.strip_prefix("![")?;
    let close = inner.find("](")?;
    let alt_raw = &inner[..close];
    if alt_raw.contains(']') || alt_raw.contains('[') {
        return None;
    }
    let dest_part = inner[close + 2..].strip_suffix(')')?;
    let dest = if let Some(r) = dest_part.strip_prefix('<') {
        r.split_once('>')?.0.to_string()
    } else {
        if dest_part.contains(')') {
            return None;
        }
        dest_part.split_whitespace().next()?.to_string()
    };
    let (mut alt, mut width, mut height) = (alt_raw.to_string(), None, None);
    if let Some((a, sz)) = alt_raw.rsplit_once('|')
        && let Some((w, h)) = size_of(sz.trim())
    {
        alt = a.to_string();
        (width, height) = (Some(w), h);
    }
    let remote = dest.starts_with("http://") || dest.starts_with("https://");
    let path = dest.split(['#', '?']).next().unwrap_or("");
    if !remote && !is_image_name(path) {
        return None;
    }
    Some(Ok(ImageRef {
        src: if remote { dest } else { percent_decode(path) },
        width,
        height,
        alt,
        wiki: false,
        remote,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::scan;

    fn unit_of(text: &str, at: usize) -> (Vec<LineInfo>, Range<usize>) {
        let infos = scan(text);
        let u = infos[at].unit.clone();
        (infos, u)
    }

    #[test]
    fn fences_have_language_body_and_state() {
        let cases: &[(&str, &str, &str, bool)] = &[
            ("```rust\nfn a() {}\n```\n", "rust", "fn a() {}", true),
            ("```\nplain\n```", "", "plain", true),
            ("```TS title=\"x\"\na\nb\n```", "ts", "a\nb", true),
            ("~~~python\nx = 1\n~~~", "python", "x = 1", true),
            (
                "```js\nunterminated\nstill",
                "js",
                "unterminated\nstill",
                false,
            ),
            (
                "````md\n```rust\ninner\n```\n````",
                "md",
                "```rust\ninner\n```",
                true,
            ),
            ("```\n```", "", "", true),
            ("  ```sh\n  ls\n  ```", "sh", "  ls", true),
        ];
        for (t, lang, body, closed) in cases {
            let (i, u) = unit_of(t, 0);
            let f = parse_fence(t, &i, u).unwrap_or_else(|| panic!("fence in {t:?}"));
            assert_eq!(f.lang, *lang, "{t:?}");
            assert_eq!(&t[f.body.clone()], *body, "{t:?}");
            assert_eq!(f.closed, *closed, "{t:?}");
        }
        let t = "text\n";
        let i = scan(t);
        assert!(parse_fence(t, &i, 0..1).is_none());
    }

    #[test]
    fn fence_lines_are_the_code_lines() {
        let t = "```\na\n\n  b\n```";
        let (i, u) = unit_of(t, 0);
        let f = parse_fence(t, &i, u).unwrap();
        let lines: Vec<&str> = f.lines.iter().map(|r| &t[r.clone()]).collect();
        assert_eq!(lines, ["a", "", "  b"]);
    }

    fn cells(t: &str, cells: &[Cell]) -> Vec<String> {
        cells
            .iter()
            .map(|c| t[c.text.clone()].to_string())
            .collect()
    }

    #[test]
    fn tables_parse_alignment_ragged_rows_and_escaped_pipes() {
        let t = "| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 |\n| x \\| y | `z` | 3 | extra |\nafter";
        let (i, u) = unit_of(t, 0);
        let tb = parse_table(t, &i, u).unwrap();
        assert_eq!(cells(t, &tb.header), ["a", "b", "c"]);
        assert_eq!(tb.align, [Align::Left, Align::Center, Align::Right]);
        assert_eq!(tb.cols, 3);
        assert_eq!(cells(t, &tb.rows[0]), ["1", "2", ""]);
        assert_eq!(cells(t, &tb.rows[1]), ["x \\| y", "`z`", "3"]);
    }

    #[test]
    fn tables_without_outer_pipes_or_with_spaces_split_the_same() {
        let c = |l: &str| cells(l, &split_cells(l, 0));
        assert_eq!(c("a | b"), ["a", "b"]);
        assert_eq!(c("|a|b|"), ["a", "b"]);
        assert_eq!(c("  | a |  b  |  "), ["a", "b"]);
        assert_eq!(c("| |  | x |"), ["", "", "x"]);
        assert_eq!(c("| a \\| b |"), ["a \\| b"]);
        // Offsets are absolute.
        let cs = split_cells("| ab |", 10);
        assert_eq!(cs[0].text, 12..14);
    }

    #[test]
    fn a_table_needs_its_delimiter_row_second() {
        let t = "| a | b |\n| 1 | 2 |\n|---|---|\n";
        let i = scan(t);
        assert!(i.iter().all(|l| l.state != crate::markdown::State::Table));
        let t = "| a | b |\n|---|---|\n";
        let i = scan(t);
        assert_eq!(i[0].state, crate::markdown::State::Table);
        assert_eq!(i[0].unit, 0..2);
    }

    #[test]
    fn tab_moves_between_cells_over_the_delimiter_row() {
        let t = "| a | b |\n|---|---|\n| c |   |\n";
        let (i, u) = unit_of(t, 0);
        let nxt = |caret, back| table_tab(t, &i, u.clone(), caret, back);
        assert_eq!(nxt(2, false), Some(6), "a -> b");
        assert_eq!(
            nxt(6, false),
            Some(t.find("c").unwrap()),
            "b -> row 2, cell c"
        );
        let c = t.find('c').unwrap();
        assert_eq!(
            nxt(c, false),
            Some(c + 4),
            "c -> the empty cell, after one space"
        );
        assert_eq!(nxt(c + 4, false), None, "the last cell");
        assert_eq!(nxt(c, true), Some(6), "back over the delimiter row");
        assert_eq!(nxt(2, true), None, "the first cell");
        assert_eq!(
            nxt(0, false),
            Some(6),
            "a caret before the first pipe is in the first cell"
        );
    }

    #[test]
    fn format_table_pads_and_keeps_alignment_and_the_caret_cell() {
        let t = "|a|bb|\n|:-|-:|\n|longer|x|\nafter\n";
        let (i, u) = unit_of(t, 0);
        let caret = t.find("x|").unwrap();
        let e = format_table(t, &i, u, caret).unwrap();
        let mut out = t.to_string();
        out.replace_range(e.range.clone(), &e.text);
        assert_eq!(
            out,
            "| a      |  bb |\n| :----- | --: |\n| longer |   x |\nafter\n"
        );
        assert_eq!(
            &out[e.head..e.head + 1],
            " ",
            "the caret is in the second cell"
        );
        assert!(
            out[..e.head].ends_with("| longer | "),
            "{:?}",
            &out[..e.head]
        );
        // A second format changes nothing.
        let i2 = scan(&out);
        let e2 = format_table(&out, &i2, i2[0].unit.clone(), e.head).unwrap();
        let mut again = out.clone();
        again.replace_range(e2.range.clone(), &e2.text);
        assert_eq!(again, out);
    }

    #[test]
    fn callout_headers() {
        let h = |l: &str| callout_header(l).map(|(n, f, t)| (n, f, l[t].to_string()));
        assert_eq!(h("> [!note]"), Some(("note".into(), None, "".into())));
        assert_eq!(
            h("> [!WARNING]- Careful now"),
            Some(("WARNING".into(), Some(false), "Careful now".into()))
        );
        assert_eq!(
            h(">[!tip]+ Open"),
            Some(("tip".into(), Some(true), "Open".into()))
        );
        assert_eq!(h("> plain quote"), None);
        assert_eq!(h("> [ ] task"), None);
        assert_eq!(h("> [!]"), None);
        assert_eq!(h("[!note]"), None);
    }

    #[test]
    fn every_callout_type_and_alias_maps() {
        use CalloutKind::*;
        let cases = [
            ("note", Note),
            ("info", Info),
            ("tip", Tip),
            ("hint", Tip),
            ("important", Tip),
            ("warning", Warning),
            ("caution", Warning),
            ("danger", Danger),
            ("error", Danger),
            ("failure", Danger),
            ("success", Success),
            ("check", Success),
            ("question", Question),
            ("faq", Question),
            ("quote", Quote),
            ("cite", Quote),
            ("abstract", Abstract),
            ("summary", Abstract),
            ("tldr", Abstract),
            ("example", Example),
            ("bug", Bug),
            ("todo", Todo),
            ("custom-thing", Note),
        ];
        for (n, k) in cases {
            assert_eq!(CalloutKind::from_name(n), k, "{n}");
        }
    }

    #[test]
    fn callouts_span_their_quote_lines_only() {
        let t = "> [!info] Title\n> body one\n>\n> - item\nnot quoted\n> [!tip]\n> two\n";
        let infos = scan(t);
        use crate::markdown::State;
        let st: Vec<State> = infos.iter().map(|l| l.state).collect();
        assert_eq!(
            st[..7],
            [
                State::Callout,
                State::Callout,
                State::Callout,
                State::Callout,
                State::Normal,
                State::Callout,
                State::Callout
            ]
        );
        assert_eq!(infos[2].unit, 0..4);
        let c = parse_callout(t, &infos, 0..4).unwrap();
        assert_eq!(c.kind, CalloutKind::Info);
        assert_eq!(&t[c.title.clone()], "Title");
        let body: Vec<&str> = c.body.iter().map(|r| &t[r.clone()]).collect();
        assert_eq!(body, ["body one", "", "- item"]);
        let c2 = parse_callout(t, &infos, 5..7).unwrap();
        assert_eq!(c2.kind, CalloutKind::Tip);
        assert_eq!(c2.title.len(), 0);
        // A plain quote is not a callout.
        assert_eq!(scan("> just a quote\n> more")[0].state, State::Normal);
    }

    #[test]
    fn images_in_both_syntaxes() {
        let img = |l: &str| match parse_embed_line(l) {
            Some(Ok(i)) => Some(i),
            _ => None,
        };
        let a = img("![[shot.png]]").unwrap();
        assert_eq!((a.src.as_str(), a.width, a.wiki), ("shot.png", None, true));
        let a = img("![[dir/My Shot.PNG|300]]").unwrap();
        assert_eq!((a.src.as_str(), a.width), ("dir/My Shot.PNG", Some(300)));
        let a = img("![[a.jpg|300x200]]").unwrap();
        assert_eq!((a.width, a.height), (Some(300), Some(200)));
        let a = img("![[a.gif|a caption|120]]").unwrap();
        assert_eq!((a.alt.as_str(), a.width), ("a caption", Some(120)));
        let a = img("![[a.webp#anchor]]").unwrap();
        assert_eq!(a.src, "a.webp");
        let a = img("![alt text](assets/my%20pic.svg \"title\")").unwrap();
        assert_eq!(
            (a.src.as_str(), a.alt.as_str(), a.wiki),
            ("assets/my pic.svg", "alt text", false)
        );
        let a = img("![alt|250](<with space.png>)").unwrap();
        assert_eq!(
            (a.src.as_str(), a.alt.as_str(), a.width),
            ("with space.png", "alt", Some(250))
        );
        let a = img("  ![](p.jpeg)  ").unwrap();
        assert_eq!(a.src, "p.jpeg");
        let a = img("![x](https://e.com/a.png)").unwrap();
        assert!(a.remote && a.src == "https://e.com/a.png");
        // Not images alone on a line, or not images at all.
        for l in [
            "text ![[a.png]]",
            "![[a.png]] text",
            "![[a.png]] ![[b.png]]",
            "![](notes.md)",
            "![[]]",
            "![alt]()",
            "[[a.png]]",
        ] {
            assert!(img(l).is_none(), "{l}");
        }
    }

    #[test]
    fn embeds_that_are_not_images_are_named() {
        assert_eq!(
            parse_embed_line("![[Some Note]]"),
            Some(Err("Some Note".into()))
        );
        assert_eq!(
            parse_embed_line("![[Note#Heading]]"),
            Some(Err("Note".into()))
        );
        assert_eq!(
            parse_embed_line("![[paper.pdf]]"),
            Some(Err("paper.pdf".into()))
        );
    }
}
