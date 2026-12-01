//! Formatting commands (Cmd+B, Cmd+I, headings): pure edits over the source,
//! so they are tested without a window. Each returns one [`TextEdit`], which
//! the editor applies as a single undo step.

use std::ops::Range;

use crate::lists::TextEdit;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word touching `at`, if any.
fn word_at(text: &str, at: usize) -> Option<Range<usize>> {
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = at
        + text[at..]
            .char_indices()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
    (start < end).then_some(start..end)
}

/// Length of the run of `ch` ending at `at` (going left) or starting at it.
fn run_before(text: &str, at: usize, ch: char) -> usize {
    text[..at].chars().rev().take_while(|c| *c == ch).count()
}

fn run_after(text: &str, at: usize, ch: char) -> usize {
    text[at..].chars().take_while(|c| *c == ch).count()
}

/// Is `marker` really wrapped around `s..e`? A single `*` must not match half
/// of a bold `**`.
fn wrapped_outside(text: &str, s: usize, e: usize, marker: &str) -> bool {
    let m = marker.len();
    if s < m || e + m > text.len() || !text.is_char_boundary(s - m) {
        return false;
    }
    if &text[s - m..s] != marker || &text[e..e + m] != marker {
        return false;
    }
    if marker == "*" {
        return run_before(text, s, '*') % 2 == 1 && run_after(text, e, '*') % 2 == 1;
    }
    true
}

/// Toggle `marker` (`**`, `*`, `~~`, `` ` ``) around the selection `sel`.
/// With a bare caret the word under it is wrapped, or an empty pair is
/// inserted with the caret between its halves.
pub fn toggle_wrap(text: &str, sel: Range<usize>, marker: &str) -> TextEdit {
    let m = marker.len();
    let caret_only = sel.is_empty();
    let caret = sel.start;
    let (s, e) = if caret_only {
        match word_at(text, caret) {
            Some(w) => (w.start, w.end),
            None => (caret, caret),
        }
    } else {
        (sel.start, sel.end)
    };
    // Already wrapped, markers outside the selection: take them off.
    if wrapped_outside(text, s, e, marker) && (s < e || caret_only) {
        let inner = &text[s..e];
        let at = s - m;
        let (anchor, head) = if caret_only {
            let c = caret - m;
            (c, c)
        } else {
            (at, at + inner.len())
        };
        return TextEdit {
            range: at..e + m,
            text: inner.to_string(),
            anchor,
            head,
        };
    }
    let inner = &text[s..e];
    // Already wrapped, markers inside the selection.
    let single_star_in_bold = marker == "*" && inner.starts_with("**");
    if inner.len() >= 2 * m
        && inner.starts_with(marker)
        && inner.ends_with(marker)
        && !single_star_in_bold
    {
        let core = &inner[m..inner.len() - m];
        return TextEdit {
            range: s..e,
            text: core.to_string(),
            anchor: s,
            head: s + core.len(),
        };
    }
    let wrapped = format!("{marker}{inner}{marker}");
    let (anchor, head) = if caret_only {
        let c = caret + m;
        (c, c)
    } else {
        (s + m, s + m + inner.len())
    };
    TextEdit {
        range: s..e,
        text: wrapped,
        anchor,
        head,
    }
}

/// Make the line at `caret` a heading of `level` (1 to 6), or a plain line
/// when it already is one of that level.
pub fn toggle_heading(text: &str, caret: usize, level: usize) -> TextEdit {
    let ls = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let le = text[ls..].find('\n').map_or(text.len(), |i| ls + i);
    let line = &text[ls..le];
    let hashes = line.chars().take_while(|c| *c == '#').count();
    let has_heading = hashes > 0 && hashes <= 6 && line[hashes..].starts_with(' ');
    let old_prefix = if has_heading { hashes + 1 } else { 0 };
    let new_prefix = if has_heading && hashes == level {
        String::new()
    } else {
        format!("{} ", "#".repeat(level))
    };
    let new_caret = (caret + new_prefix.len())
        .saturating_sub(old_prefix)
        .max(ls);
    TextEdit {
        range: ls..ls + old_prefix,
        text: new_prefix,
        anchor: new_caret,
        head: new_caret,
    }
}

// ----- block commands for the toolbar -------------------------------------------

/// Which kind of list a command makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Bullet,
    Ordered,
    Task,
}

/// One change inside a line: bytes `a..b` of the line become `s`.
type LineEdit = Option<(usize, usize, String)>;

/// The lines a selection touches, as `(start, text)` with the line break
/// (and any `\r`) cut off. A selection that ends right after a line break
/// does not touch the next line.
fn lines_of(text: &str, sel: &Range<usize>) -> Vec<(usize, String)> {
    let ls = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let mut end = sel.end.max(sel.start);
    if end > sel.start && text[..end].ends_with('\n') {
        end -= 1;
    }
    let le = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let mut out = Vec::new();
    let mut at = ls;
    for piece in text[ls..le].split('\n') {
        out.push((at, piece.trim_end_matches('\r').to_string()));
        at += piece.len() + 1;
    }
    out
}

/// Apply per-line edits as ONE [`TextEdit`] and map the selection through them.
fn edit_lines(
    text: &str,
    sel: Range<usize>,
    lines: &[(usize, String)],
    edits: &[LineEdit],
) -> TextEdit {
    let nl = crate::lists::eol(text);
    let ls = lines[0].0;
    let (last_start, last_text) = lines.last().expect("at least one line");
    let le = last_start + last_text.len();
    let mut new_lines = Vec::new();
    let mut starts = Vec::new();
    let mut pos = 0;
    for ((_, line), e) in lines.iter().zip(edits) {
        let new = match e {
            Some((a, b, s)) => format!("{}{}{}", &line[..*a], s, &line[*b..]),
            None => line.clone(),
        };
        starts.push(pos);
        pos += new.len() + nl.len();
        new_lines.push(new);
    }
    let new_text = new_lines.join(nl);
    let new_len = new_text.len();
    let map = |off: usize| -> usize {
        if off < ls {
            return off;
        }
        if off > le {
            return off - le + ls + new_len;
        }
        let i = lines.iter().rposition(|(s, _)| *s <= off).unwrap_or(0);
        let col = off - lines[i].0;
        let new_col = match &edits[i] {
            Some((a, b, s)) => {
                if col < *a || (col == *a && a != b) {
                    col
                } else if col >= *b {
                    col - (b - a) + s.len()
                } else {
                    a + s.len()
                }
            }
            None => col,
        };
        ls + starts[i] + new_col
    };
    TextEdit {
        range: ls..le,
        text: new_text,
        anchor: map(sel.start),
        head: map(sel.end),
    }
}

/// Where the text of a line starts and what its block syntax is.
struct Split {
    /// End of quote markers and indentation: where a list marker goes.
    head_end: usize,
    /// Start of the text after any list marker and task box.
    content: usize,
    kind: Option<ListKind>,
}

fn split_line(line: &str) -> Split {
    use crate::lists::{Marker, parse_prefix};
    match parse_prefix(line) {
        Some(p) if p.marker.is_some() => Split {
            head_end: p.indent_end,
            content: p.content,
            kind: Some(match (&p.marker, p.task) {
                (_, Some(_)) => ListKind::Task,
                (Some(Marker::Ordered { .. }), _) => ListKind::Ordered,
                _ => ListKind::Bullet,
            }),
        },
        Some(p) => Split {
            head_end: p.quote_end,
            content: p.quote_end,
            kind: None,
        },
        None => {
            let ws = line.len() - line.trim_start_matches([' ', '\t']).len();
            Split {
                head_end: ws,
                content: ws,
                kind: None,
            }
        }
    }
}

/// Make the selected lines a list of `kind`, or plain lines when they all are
/// one already. Quote markers and indentation are kept.
pub fn toggle_list(text: &str, sel: Range<usize>, kind: ListKind) -> TextEdit {
    let lines = lines_of(text, &sel);
    let single = lines.len() == 1;
    let splits: Vec<Split> = lines.iter().map(|(_, l)| split_line(l)).collect();
    let counts = |i: usize| single || !lines[i].1.trim().is_empty();
    let all_same = (0..lines.len())
        .filter(|i| counts(*i))
        .all(|i| splits[i].kind == Some(kind));
    let mut n = 0;
    let edits: Vec<LineEdit> = lines
        .iter()
        .zip(&splits)
        .enumerate()
        .map(|(i, (_, sp))| {
            if !counts(i) {
                return None;
            }
            // A quote prefix only (`> `) keeps its space; a list loses it.
            let (a, b) = (sp.head_end, sp.content);
            if all_same {
                return Some((a, b, String::new()));
            }
            n += 1;
            let marker = match kind {
                ListKind::Bullet => "- ".to_string(),
                ListKind::Ordered => format!("{n}. "),
                ListKind::Task => "- [ ] ".to_string(),
            };
            // A task box already there is kept when the line stays a task.
            if kind == ListKind::Task && sp.kind == Some(ListKind::Task) {
                return None;
            }
            Some((a, b, marker))
        })
        .collect();
    edit_lines(text, sel, &lines, &edits)
}

/// Is the line (after at most 3 spaces) a quote line?
fn is_quoted(line: &str) -> bool {
    let t = line.trim_start_matches(' ');
    line.len() - t.len() <= 3 && t.starts_with('>')
}

/// Quote the selected lines, or take one level of quote off when they all are.
pub fn toggle_quote(text: &str, sel: Range<usize>) -> TextEdit {
    let lines = lines_of(text, &sel);
    let single = lines.len() == 1;
    let counts = |i: usize| single || !lines[i].1.trim().is_empty();
    let all = (0..lines.len())
        .filter(|i| counts(*i))
        .all(|i| is_quoted(&lines[i].1));
    let edits: Vec<LineEdit> = lines
        .iter()
        .enumerate()
        .map(|(i, (_, l))| {
            if !counts(i) {
                return None;
            }
            if all {
                let gt = l.find('>').unwrap_or(0);
                let end = gt + 1 + usize::from(l[gt + 1..].starts_with(' '));
                Some((gt, end, String::new()))
            } else {
                Some((0, 0, "> ".to_string()))
            }
        })
        .collect();
    edit_lines(text, sel, &lines, &edits)
}

/// Turn the selected lines into a callout `[!kind]`, switch the type of the
/// callout the caret is in, or take the callout off when it already has this
/// type. `kind` is the lower case name (`note`, `tip`, `warning`).
pub fn toggle_callout(text: &str, sel: Range<usize>, kind: &str) -> TextEdit {
    let nl = crate::lists::eol(text);
    let infos = crate::markdown::scan(text);
    let li = crate::markdown::line_at(&infos, sel.start);
    if infos[li].state == crate::markdown::State::Callout {
        let unit = infos[li].unit.clone();
        let first = &infos[unit.start].range;
        let start = first.start;
        let end = infos[unit.end - 1].range.end;
        let head_line = &text[first.clone()];
        if let Some((name, _, _)) = crate::blocks::callout_header(head_line) {
            let name_at = head_line.find("[!").map_or(0, |i| i + 2);
            if name.eq_ignore_ascii_case(kind) {
                // Take the callout off: drop the header, unquote the body.
                let mut out = Vec::new();
                for i in unit.start + 1..unit.end {
                    let l = &text[infos[i].range.clone()];
                    let gt = l.find('>').unwrap_or(0);
                    let e = gt + 1 + usize::from(l[gt + 1..].starts_with(' '));
                    out.push(format!("{}{}", &l[..gt], &l[e..]));
                }
                let body = out.join(nl);
                let caret = start + body.len();
                return TextEdit {
                    range: start..end,
                    text: body,
                    anchor: caret,
                    head: caret,
                };
            }
            // Switch the type: only the name changes.
            let at = start + name_at;
            let caret = if sel.start >= at + name.len() {
                sel.start + kind.len() - name.len()
            } else {
                sel.start
            };
            return TextEdit {
                range: at..at + name.len(),
                text: kind.to_string(),
                anchor: caret,
                head: caret,
            };
        }
    }
    let lines = lines_of(text, &sel);
    let single = lines.len() == 1;
    let counts = |i: usize| single || !lines[i].1.trim().is_empty();
    let quoted = (0..lines.len())
        .filter(|i| counts(*i))
        .all(|i| is_quoted(&lines[i].1) && !lines[i].1.trim().is_empty());
    let edits: Vec<LineEdit> = lines
        .iter()
        .enumerate()
        .map(|(i, _)| (counts(i) && !quoted).then(|| (0, 0, "> ".to_string())))
        .collect();
    let mut e = edit_lines(text, sel, &lines, &edits);
    let header = format!("> [!{kind}]{nl}");
    e.text.insert_str(0, &header);
    e.anchor += header.len();
    e.head += header.len();
    e
}

/// The language of an open fence line (```` ```rust ````), if it is one.
fn fence_lang(line: &str) -> Option<String> {
    let t = line.trim_start_matches(' ');
    let n = t.chars().take_while(|c| *c == '`').count();
    (n >= 3).then(|| t[n..].trim().to_string())
}

/// Wrap the selected lines in a fenced block (`lang` may be empty), or take
/// the fence off when the caret is in a block of that language. In a block of
/// another language only the language changes.
pub fn code_block(text: &str, sel: Range<usize>, lang: &str) -> TextEdit {
    use crate::markdown::State;
    let nl = crate::lists::eol(text);
    let infos = crate::markdown::scan(text);
    let li = crate::markdown::line_at(&infos, sel.start);
    if matches!(
        infos[li].state,
        State::FenceOpen | State::FenceBody | State::FenceClose
    ) {
        let unit = infos[li].unit.clone();
        let open = infos[unit.start].range.clone();
        let close = infos[unit.end - 1].range.clone();
        let open_line = &text[open.clone()];
        let current = fence_lang(open_line).unwrap_or_default();
        if current.eq_ignore_ascii_case(lang) || lang.is_empty() {
            let body_start = infos
                .get(unit.start + 1)
                .map_or(open.end, |i| i.range.start);
            let closed =
                unit.end - 1 > unit.start && infos[unit.end - 1].state == State::FenceClose;
            let body_end = if closed {
                infos[unit.end - 2].range.end.max(body_start)
            } else {
                infos[unit.end - 1].range.end
            };
            let body_end = if unit.end - 1 == unit.start {
                body_start
            } else {
                body_end
            };
            let body = if unit.end - unit.start <= 2 && closed {
                String::new()
            } else {
                text[body_start.min(body_end)..body_end].to_string()
            };
            let end = if closed {
                close.end
            } else {
                infos[unit.end - 1].range.end
            };
            let caret = open.start + body.len();
            return TextEdit {
                range: open.start..end,
                text: body,
                anchor: caret,
                head: caret,
            };
        }
        let at = open.start + (open_line.len() - open_line.trim_start_matches(' ').len());
        let n = open_line
            .trim_start_matches(' ')
            .chars()
            .take_while(|c| *c == '`')
            .count();
        let old = at + n..open.end;
        let caret = sel.start;
        let shift = lang.len() as isize - (old.end - old.start) as isize;
        let c = if caret >= old.end {
            (caret as isize + shift) as usize
        } else {
            caret
        };
        return TextEdit {
            range: old,
            text: lang.to_string(),
            anchor: c,
            head: c,
        };
    }
    let lines = lines_of(text, &sel);
    let ls = lines[0].0;
    let (lst, ltext) = lines.last().expect("a line");
    let le = lst + ltext.len();
    let body: Vec<&str> = lines.iter().map(|(_, l)| l.as_str()).collect();
    let body = body.join(nl);
    let open = format!("```{lang}{nl}");
    let wrapped = format!("{open}{body}{nl}```");
    let inner = ls + open.len();
    let (anchor, head) = if body.trim().is_empty() {
        (inner, inner)
    } else {
        (inner, inner + body.len())
    };
    // A selection inside one line keeps its place in the text.
    let (anchor, head) = if sel.start >= ls && sel.end <= le && !sel.is_empty() && lines.len() == 1
    {
        (inner + (sel.start - ls), inner + (sel.end - ls))
    } else {
        (anchor, head)
    };
    TextEdit {
        range: ls..le,
        text: wrapped,
        anchor,
        head,
    }
}

/// Insert `block` as its own paragraph after the line holding the caret (on
/// the line itself when that is blank), with a blank line around it. `select`
/// is the part of the block to select; `None` puts the caret after the block.
pub fn insert_block(
    text: &str,
    sel: Range<usize>,
    block: &str,
    select: Option<Range<usize>>,
) -> TextEdit {
    let nl = crate::lists::eol(text);
    let at = sel.end.min(text.len());
    let ls = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let le_raw = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let le = if text[..le_raw].ends_with('\r') && le_raw > ls {
        le_raw - 1
    } else {
        le_raw
    };
    let blank = text[ls..le].trim().is_empty();
    let (range, prefix) = if blank {
        let prev_text = ls > 0
            && !text[..ls - 1]
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .trim()
                .is_empty();
        (
            (ls..le),
            if prev_text {
                nl.to_string()
            } else {
                String::new()
            },
        )
    } else {
        ((le..le), format!("{nl}{nl}"))
    };
    let after = &text[range.end..];
    let next_line = after
        .strip_prefix("\r\n")
        .or_else(|| after.strip_prefix('\n'))
        .map(|r| r.split('\n').next().unwrap_or("").trim_end_matches('\r'));
    let suffix = match next_line {
        None => nl.to_string(),
        Some(l) if !l.trim().is_empty() => nl.to_string(),
        Some(_) => String::new(),
    };
    let block = block.replace('\n', nl);
    let start = range.start + prefix.len();
    let (anchor, head) = match select {
        Some(r) => (start + r.start, start + r.end),
        None => {
            let end = start + block.len() + suffix.len() + nl.len();
            // Past the break after the block, onto the blank line.
            let end = if suffix.is_empty() && after.is_empty() {
                end - nl.len()
            } else {
                end
            };
            (end, end)
        }
    };
    TextEdit {
        range,
        text: format!("{prefix}{block}{suffix}"),
        anchor,
        head,
    }
}

/// A table of `rows` body rows and `cols` columns, header cell selected.
pub fn insert_table(text: &str, sel: Range<usize>, rows: usize, cols: usize) -> TextEdit {
    let (rows, cols) = (rows.clamp(1, 50), cols.clamp(1, 20));
    let cells = |f: &dyn Fn(usize) -> String| {
        let c: Vec<String> = (1..=cols).map(f).collect();
        format!("| {} |", c.join(" | "))
    };
    let mut block = vec![
        cells(&|i| format!("Column {i}")),
        cells(&|_| "---".to_string()),
    ];
    for _ in 0..rows {
        block.push(cells(&|_| " ".to_string()));
    }
    let first = "| ".len()..("| ".len() + "Column 1".len());
    insert_block(text, sel, &block.join("\n"), Some(first))
}

/// A horizontal rule on its own line.
pub fn insert_rule(text: &str, sel: Range<usize>) -> TextEdit {
    insert_block(text, sel, "---", None)
}

/// A fenced mermaid diagram with a small starting example selected.
pub fn insert_mermaid(text: &str, sel: Range<usize>) -> TextEdit {
    let body = "graph TD\n    A[Start] --> B[Next]";
    let open = "```mermaid\n".len();
    let block = format!("```mermaid\n{body}\n```");
    insert_block(text, sel, &block, Some(open..open + body.len()))
}

/// Make the line at `caret` a heading of exactly `level` (1 to 6), or a plain
/// paragraph for 0. Unlike [`toggle_heading`] the same level stays as it is.
pub fn set_heading(text: &str, caret: usize, level: usize) -> TextEdit {
    let ls = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let le = text[ls..].find('\n').map_or(text.len(), |i| ls + i);
    let line = &text[ls..le];
    let hashes = line.chars().take_while(|c| *c == '#').count();
    let has_heading = hashes > 0 && hashes <= 6 && line[hashes..].starts_with(' ');
    let old_prefix = if has_heading { hashes + 1 } else { 0 };
    let new_prefix = if level == 0 {
        String::new()
    } else {
        format!("{} ", "#".repeat(level.min(6)))
    };
    let new_caret = (caret + new_prefix.len())
        .saturating_sub(old_prefix)
        .max(ls);
    TextEdit {
        range: ls..ls + old_prefix,
        text: new_prefix,
        anchor: new_caret,
        head: new_caret,
    }
}

/// A Markdown link `[label](url)` in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRef {
    /// The whole link, brackets included.
    pub range: Range<usize>,
    pub label: String,
    pub url: String,
}

/// The `[label](url)` link on the caret's line that holds `at`, if any.
pub fn link_at(text: &str, at: usize) -> Option<LinkRef> {
    let ls = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let le = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let line = &text[ls..le];
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'['
            && (i == 0 || (bytes[i - 1] != b'!' && bytes[i - 1] != b'['))
            && bytes.get(i + 1) != Some(&b'[')
            && let Some(close) = line[i + 1..].find("](")
        {
            let label_end = i + 1 + close;
            let url_start = label_end + 2;
            if let Some(end) = line[url_start..].find(')') {
                let range = ls + i..ls + url_start + end + 1;
                if range.contains(&at) || range.end == at {
                    let url = line[url_start..url_start + end].trim();
                    let url = url
                        .strip_prefix('<')
                        .and_then(|u| u.strip_suffix('>'))
                        .unwrap_or(url);
                    return Some(LinkRef {
                        range,
                        label: line[i + 1..label_end].to_string(),
                        url: url.to_string(),
                    });
                }
                i = url_start + end;
            }
        }
        i += 1;
    }
    None
}

/// Make the selection a link to `url` with the text `label` (the selected
/// text when `label` is empty, else the address). When the caret is in a link
/// already, that link is replaced; an empty `url` takes the link off and
/// keeps its text.
pub fn insert_link(text: &str, sel: Range<usize>, label: &str, url: &str) -> TextEdit {
    let existing = link_at(text, sel.start);
    let (range, current) = match &existing {
        Some(l) => (l.range.clone(), l.label.clone()),
        None => (sel.clone(), text[sel.clone()].to_string()),
    };
    let label = if label.is_empty() {
        current
    } else {
        label.to_string()
    };
    let url = url.trim();
    let out = if url.is_empty() {
        label
    } else {
        let label = if label.is_empty() {
            url.to_string()
        } else {
            label
        };
        let url = if url.contains([' ', '(', ')']) {
            format!("<{url}>")
        } else {
            url.to_string()
        };
        format!("[{label}]({url})")
    };
    let end = range.start + out.len();
    TextEdit {
        range,
        text: out,
        anchor: end,
        head: end,
    }
}

/// `[[selection]]`, or an empty `[[]]` with the caret inside, ready for the
/// note completion.
pub fn insert_wikilink(text: &str, sel: Range<usize>) -> TextEdit {
    let inner = &text[sel.clone()];
    let start = sel.start;
    TextEdit {
        range: sel.clone(),
        text: format!("[[{inner}]]"),
        anchor: start + 2 + inner.len(),
        head: start + 2 + inner.len(),
    }
}

/// What the text at the caret is, for the toolbar buttons.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Active {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    pub wikilink: bool,
    /// Heading level of the line, `None` for a paragraph.
    pub heading: Option<u8>,
    pub bullet: bool,
    pub ordered: bool,
    pub task: bool,
    pub quote: bool,
    /// Lower case callout type, when the caret is in a callout.
    pub callout: Option<String>,
    /// Language of the fenced block the caret is in (may be empty).
    pub code_block: Option<String>,
    pub table: bool,
}

/// The formatting at the selection start `sel`.
pub fn active_formats(text: &str, sel: Range<usize>) -> Active {
    use crate::markdown::{LineKind, State};
    let infos = crate::markdown::scan(text);
    let li = crate::markdown::line_at(&infos, sel.start);
    let info = &infos[li];
    let mut a = Active::default();
    match info.state {
        State::FenceOpen | State::FenceBody | State::FenceClose => {
            a.code_block =
                Some(fence_lang(&text[infos[info.unit.start].range.clone()]).unwrap_or_default());
            return a;
        }
        State::Table => {
            a.table = true;
            return a;
        }
        State::Frontmatter => return a,
        State::Callout => {
            a.quote = true;
            if let Some((name, _, _)) =
                crate::blocks::callout_header(&text[infos[info.unit.start].range.clone()])
            {
                a.callout = Some(name.to_lowercase());
            }
        }
        State::Normal => {}
    }
    let spec = crate::markdown::spec(text, info);
    match spec.kind {
        LineKind::Heading(n) => a.heading = Some(n),
        LineKind::Bullet { .. } => a.bullet = true,
        LineKind::Ordered { .. } => a.ordered = true,
        LineKind::Task { .. } => a.task = true,
        LineKind::Quote { .. } => a.quote = true,
        _ => {}
    }
    let at = sel.start;
    let mut st = crate::markdown::style_at(&spec, at);
    if at > info.range.start {
        let before = crate::markdown::style_at(&spec, at - 1);
        // At the end of a styled word the caret still counts as inside it.
        if sel.is_empty() {
            st.bold |= before.bold;
            st.italic |= before.italic;
            st.strike |= before.strike;
            st.code |= before.code;
            st.link |= before.link;
            st.wikilink |= before.wikilink;
        }
    }
    a.bold = st.bold;
    a.italic = st.italic;
    a.strike = st.strike;
    a.code = st.code;
    a.link = st.link;
    a.wikilink = st.wikilink;
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, e: &TextEdit) -> (String, Range<usize>) {
        let mut t = text.to_string();
        t.replace_range(e.range.clone(), &e.text);
        (t, e.anchor.min(e.head)..e.anchor.max(e.head))
    }

    #[test]
    fn bold_wraps_the_selection_and_keeps_it_selected() {
        let e = toggle_wrap("a word here", 2..6, "**");
        let (t, sel) = apply("a word here", &e);
        assert_eq!(t, "a **word** here");
        assert_eq!(&t[sel], "word");
    }

    #[test]
    fn bold_again_takes_the_markers_off_from_outside_or_inside() {
        let src = "a **word** here";
        let (t, sel) = apply(src, &toggle_wrap(src, 4..8, "**"));
        assert_eq!((t.as_str(), &t[sel]), ("a word here", "word"));
        let (t, sel) = apply(src, &toggle_wrap(src, 2..10, "**"));
        assert_eq!((t.as_str(), &t[sel]), ("a word here", "word"));
    }

    #[test]
    fn a_caret_in_a_word_wraps_the_word_and_stays_put() {
        let (t, sel) = apply("a word here", &toggle_wrap("a word here", 4..4, "*"));
        assert_eq!(t, "a *word* here");
        assert_eq!(sel, 5..5);
        let (t, sel) = apply(&t, &toggle_wrap(&t, 5..5, "*"));
        assert_eq!((t.as_str(), sel), ("a word here", 4..4));
    }

    #[test]
    fn a_caret_between_words_inserts_an_empty_pair() {
        let (t, sel) = apply("a  b", &toggle_wrap("a  b", 2..2, "**"));
        assert_eq!(t, "a **** b");
        assert_eq!(sel, 4..4);
    }

    #[test]
    fn italic_does_not_mistake_half_of_bold_for_italic() {
        let src = "**word**";
        let (t, _) = apply(src, &toggle_wrap(src, 2..6, "*"));
        assert_eq!(t, "***word***", "italic on bold adds, never strips");
    }

    #[test]
    fn code_and_strike_toggle() {
        let (t, _) = apply("run it", &toggle_wrap("run it", 0..3, "`"));
        assert_eq!(t, "`run` it");
        let (t, _) = apply("old", &toggle_wrap("old", 0..3, "~~"));
        assert_eq!(t, "~~old~~");
    }

    #[test]
    fn works_with_multibyte_text() {
        let src = "é à";
        let (t, _) = apply(src, &toggle_wrap(src, 0..src.len(), "**"));
        assert_eq!(t, "**é à**");
    }

    #[test]
    fn headings_set_switch_and_clear() {
        let src = "one\ntwo";
        let (t, _) = apply(src, &toggle_heading(src, 5, 2));
        assert_eq!(t, "one\n## two");
        let (t, _) = apply(&t, &toggle_heading(&t, 6, 1));
        assert_eq!(t, "one\n# two");
        let (t, _) = apply(&t, &toggle_heading(&t, 6, 1));
        assert_eq!(t, "one\ntwo");
    }

    #[test]
    fn a_hash_without_space_is_not_a_heading() {
        let (t, _) = apply("#tag", &toggle_heading("#tag", 2, 1));
        assert_eq!(t, "# #tag");
    }

    #[test]
    fn heading_caret_follows_the_text() {
        let e = toggle_heading("word", 2, 3);
        assert_eq!(e.head, 6);
    }

    fn run(text: &str, e: TextEdit) -> (String, String) {
        let (t, sel) = apply(text, &e);
        let picked = t[sel].to_string();
        (t, picked)
    }

    #[test]
    fn bullet_list_on_one_line_and_off_again() {
        let (t, _) = run("hello", toggle_list("hello", 5..5, ListKind::Bullet));
        assert_eq!(t, "- hello");
        let e = toggle_list(&t, 7..7, ListKind::Bullet);
        assert_eq!(e.head, 5, "caret follows the text");
        assert_eq!(run(&t, e).0, "hello");
    }

    #[test]
    fn numbered_list_counts_and_skips_blank_lines() {
        let src = "a\n\nb\nc";
        let (t, _) = run(src, toggle_list(src, 0..src.len(), ListKind::Ordered));
        assert_eq!(t, "1. a\n\n2. b\n3. c");
        let (t, _) = run(&t, toggle_list(&t, 0..t.len(), ListKind::Ordered));
        assert_eq!(t, src);
    }

    #[test]
    fn switching_between_list_kinds_replaces_the_marker() {
        let (t, _) = run("- a\n- b", toggle_list("- a\n- b", 0..7, ListKind::Ordered));
        assert_eq!(t, "1. a\n2. b");
        let (t, _) = run(&t, toggle_list(&t, 0..t.len(), ListKind::Task));
        assert_eq!(t, "- [ ] a\n- [ ] b");
        let (t, _) = run(&t, toggle_list(&t, 0..t.len(), ListKind::Bullet));
        assert_eq!(t, "- a\n- b");
    }

    #[test]
    fn task_list_keeps_a_checked_box_and_indentation() {
        let src = "  - [x] done\n  plain";
        let (t, _) = run(src, toggle_list(src, 0..src.len(), ListKind::Task));
        assert_eq!(t, "  - [x] done\n  - [ ] plain");
        let (t, _) = run(&t, toggle_list(&t, 0..t.len(), ListKind::Task));
        assert_eq!(t, "  done\n  plain");
    }

    #[test]
    fn a_list_inside_a_quote_keeps_the_quote() {
        let (t, _) = run("> hi", toggle_list("> hi", 4..4, ListKind::Bullet));
        assert_eq!(t, "> - hi");
        assert_eq!(
            run(&t, toggle_list(&t, 0..t.len(), ListKind::Bullet)).0,
            "> hi"
        );
    }

    #[test]
    fn an_empty_line_becomes_an_empty_item_with_the_caret_after_the_marker() {
        let e = toggle_list("a\n\nb", 2..2, ListKind::Task);
        let (t, sel) = apply("a\n\nb", &e);
        assert_eq!(t, "a\n- [ ] \nb");
        assert_eq!(sel, 8..8);
    }

    #[test]
    fn list_edit_keeps_a_selection_inside_the_text_and_crlf() {
        let src = "one\r\ntwo";
        let e = toggle_list(src, 1..8, ListKind::Bullet);
        let (t, sel) = apply(src, &e);
        assert_eq!(t, "- one\r\n- two");
        assert_eq!(&t[sel], "ne\r\n- two");
    }

    #[test]
    fn quote_toggles_on_all_selected_lines() {
        let src = "a\nb";
        let (t, _) = run(src, toggle_quote(src, 0..3));
        assert_eq!(t, "> a\n> b");
        let (t, _) = run(&t, toggle_quote(&t, 0..t.len()));
        assert_eq!(t, src);
        let (t, _) = run("> > deep", toggle_quote("> > deep", 8..8));
        assert_eq!(t, "> deep");
    }

    #[test]
    fn selection_ending_after_a_line_break_does_not_touch_the_next_line() {
        let (t, _) = run("a\nb", toggle_quote("a\nb", 0..2));
        assert_eq!(t, "> a\nb");
    }

    #[test]
    fn callout_wraps_switches_and_unwraps() {
        let src = "text";
        let (t, _) = run(src, toggle_callout(src, 0..4, "note"));
        assert_eq!(t, "> [!note]\n> text");
        let (t2, _) = run(&t, toggle_callout(&t, 12..12, "warning"));
        assert_eq!(t2, "> [!warning]\n> text");
        let (t3, _) = run(&t2, toggle_callout(&t2, 16..16, "warning"));
        assert_eq!(t3, "text");
    }

    #[test]
    fn callout_over_a_quote_only_adds_the_header() {
        let (t, _) = run("> q", toggle_callout("> q", 0..3, "tip"));
        assert_eq!(t, "> [!tip]\n> q");
    }

    #[test]
    fn callout_on_an_empty_line_leaves_the_caret_in_the_body() {
        let e = toggle_callout("", 0..0, "note");
        let (t, sel) = apply("", &e);
        assert_eq!(t, "> [!note]\n> ");
        assert_eq!(sel, 12..12);
    }

    #[test]
    fn code_block_wraps_lines_and_unwraps() {
        let src = "let a = 1;\nlet b = 2;";
        let (t, sel) = run(src, toggle_code(src, 0..src.len()));
        assert_eq!(t, "```\nlet a = 1;\nlet b = 2;\n```");
        assert_eq!(sel, src);
        let (t, _) = run(&t, toggle_code(&t, 6..6));
        assert_eq!(t, src);
    }

    fn toggle_code(text: &str, sel: Range<usize>) -> TextEdit {
        code_block(text, sel, "")
    }

    #[test]
    fn code_block_on_an_empty_line_puts_the_caret_inside() {
        let (t, sel) = apply("", &code_block("", 0..0, ""));
        assert_eq!(t, "```\n\n```");
        assert_eq!(sel, 4..4);
    }

    #[test]
    fn code_block_in_another_language_only_switches_it() {
        let src = "```rust\nx\n```";
        let (t, _) = run(src, code_block(src, 9..9, "mermaid"));
        assert_eq!(t, "```mermaid\nx\n```");
        let (t, _) = run(&t, code_block(&t, 12..12, "mermaid"));
        assert_eq!(t, "x");
    }

    #[test]
    fn link_wraps_the_selection_and_replaces_an_existing_link() {
        let src = "see the docs now";
        let e = insert_link(src, 8..12, "", "https://a.b/c");
        let (t, _) = apply(src, &e);
        assert_eq!(t, "see the [docs](https://a.b/c) now");
        let at = t.find("docs").unwrap() + 1;
        let l = link_at(&t, at).unwrap();
        assert_eq!(
            (l.label.as_str(), l.url.as_str()),
            ("docs", "https://a.b/c")
        );
        let (t2, _) = apply(&t, &insert_link(&t, at..at, "manual", "https://x.y"));
        assert_eq!(t2, "see the [manual](https://x.y) now");
        let (t3, _) = apply(&t2, &insert_link(&t2, at..at, "", ""));
        assert_eq!(
            t3, "see the manual now",
            "an empty address removes the link"
        );
    }

    #[test]
    fn link_with_no_text_uses_the_address_and_spaces_are_wrapped() {
        let (t, _) = apply("", &insert_link("", 0..0, "", "https://a.b"));
        assert_eq!(t, "[https://a.b](https://a.b)");
        let (t, _) = apply("", &insert_link("", 0..0, "x", "my file.md"));
        assert_eq!(t, "[x](<my file.md>)");
    }

    #[test]
    fn wikilink_wraps_or_opens_empty() {
        let (t, sel) = apply("", &insert_wikilink("", 0..0));
        assert_eq!((t.as_str(), sel), ("[[]]", 2..2));
        let (t, sel) = apply("a Note b", &insert_wikilink("a Note b", 2..6));
        assert_eq!((t.as_str(), sel), ("a [[Note]] b", 8..8));
    }

    #[test]
    fn table_is_inserted_as_its_own_block() {
        let (t, sel) = run("intro", insert_table("intro", 5..5, 2, 3));
        assert_eq!(
            t,
            "intro\n\n| Column 1 | Column 2 | Column 3 |\n| --- | --- | --- |\n|   |   |   |\n|   |   |   |\n"
        );
        assert_eq!(sel, "Column 1");
    }

    #[test]
    fn table_on_a_blank_line_replaces_it() {
        let src = "intro\n\nafter";
        let (t, _) = run(src, insert_table(src, 6..6, 1, 1));
        assert_eq!(t, "intro\n\n| Column 1 |\n| --- |\n|   |\n\nafter");
    }

    #[test]
    fn rule_leaves_the_caret_on_a_fresh_line_after_it() {
        let e = insert_rule("one", 3..3);
        let (t, sel) = apply("one", &e);
        assert_eq!(t, "one\n\n---\n");
        assert_eq!(sel, 10..10);
    }

    #[test]
    fn mermaid_block_selects_the_example() {
        let (t, sel) = run("", insert_mermaid("", 0..0));
        assert!(t.starts_with("```mermaid\ngraph TD"));
        assert!(t.trim_end().ends_with("```"));
        assert!(sel.starts_with("graph TD"));
    }

    #[test]
    fn set_heading_is_exact() {
        let (t, _) = run("two", set_heading("two", 1, 4));
        assert_eq!(t, "#### two");
        let (t, _) = run(&t, set_heading(&t, 6, 4));
        assert_eq!(t, "#### two", "same level stays");
        let (t, _) = run(&t, set_heading(&t, 6, 0));
        assert_eq!(t, "two");
    }

    #[test]
    fn active_formats_reads_inline_and_block_state() {
        let a = active_formats("a **bold** b", 5..5);
        assert!(a.bold && !a.italic);
        let a = active_formats("a **bold** b", 0..0);
        assert!(!a.bold);
        let a = active_formats("## Title", 4..4);
        assert_eq!(a.heading, Some(2));
        let a = active_formats("- [ ] todo", 8..8);
        assert!(a.task && !a.bullet);
        let a = active_formats("1. one", 5..5);
        assert!(a.ordered);
        let a = active_formats("> [!tip]\n> body", 14..14);
        assert_eq!(a.callout.as_deref(), Some("tip"));
        let a = active_formats("```rust\nx\n```", 9..9);
        assert_eq!(a.code_block.as_deref(), Some("rust"));
        let a = active_formats("| a |\n| - |", 2..2);
        assert!(a.table);
        let a = active_formats("see [x](https://a.b) ok", 6..6);
        assert!(a.link);
        let a = active_formats("use `code` here", 7..7);
        assert!(a.code);
    }
}
