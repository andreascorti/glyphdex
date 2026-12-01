//! Enter, Backspace and Tab in lists, tasks and quotes, as pure edits on the
//! source text. The editor applies the returned [`TextEdit`] as ONE buffer
//! edit, so it is one undo step.
//!
//! A line "has a prefix" when it starts with quote markers (`> `) and/or a
//! list marker (`-`, `*`, `+`, `1.`, `1)`, optionally followed by a task box
//! `[ ]`). Lines in fenced code, front matter and tables have none.

use std::ops::Range;

use crate::markdown::{LineInfo, State, is_rule, line_at};

/// Replace `range` of the text with `text`, then select `anchor..head`
/// (offsets in the NEW text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
    pub anchor: usize,
    pub head: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Marker {
    Bullet,
    Ordered { num: u64, delim: char },
}

/// The syntax at the start of a line, as offsets in the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prefix {
    /// End of the quote markers (`> > `), 0 without any.
    pub(crate) quote_end: usize,
    /// End of the indentation after the quote markers.
    pub(crate) indent_end: usize,
    pub(crate) marker: Option<Marker>,
    /// End of the marker (`-`, `3.`) and the spaces after it, before any box.
    pub(crate) gap_end: usize,
    /// End of the marker itself (`-`, `3.`), or of the task box when there is
    /// one: where the caret sits right after the glyph.
    pub(crate) marker_end: usize,
    /// Start of the text: after the marker, the box and their spaces.
    pub(crate) content: usize,
    /// `Some(checked)` for a task.
    pub(crate) task: Option<bool>,
}

pub(crate) fn parse_prefix(line: &str) -> Option<Prefix> {
    let mut p = 0;
    loop {
        let rest = &line[p..];
        let t = rest.trim_start_matches(' ');
        if !t.starts_with('>') {
            break;
        }
        p += rest.len() - t.len() + 1;
        if line[p..].starts_with(' ') {
            p += 1;
        }
    }
    let quote_end = p;
    let rest = &line[p..];
    let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let indent_end = p + ws;
    let body = &line[indent_end..];
    let is_space = |s: &str| s.is_empty() || s.starts_with([' ', '\t']);
    let (marker, mlen) = if is_rule(body) {
        (None, 0)
    } else if body.starts_with(['-', '*', '+']) && is_space(&body[1..]) {
        (Some(Marker::Bullet), 1)
    } else {
        let digits = body.chars().take_while(char::is_ascii_digit).count();
        match body[digits..].chars().next() {
            Some(d @ ('.' | ')')) if (1..=9).contains(&digits) && is_space(&body[digits + 1..]) => {
                let num = body[..digits].parse().unwrap_or(0);
                (Some(Marker::Ordered { num, delim: d }), digits + 1)
            }
            _ => (None, 0),
        }
    };
    if marker.is_none() {
        return (quote_end > 0).then_some(Prefix {
            quote_end,
            indent_end: quote_end,
            marker: None,
            gap_end: quote_end,
            marker_end: quote_end,
            content: quote_end,
            task: None,
        });
    }
    let mut marker_end = indent_end + mlen;
    let sp = |from: usize| line[from..].len() - line[from..].trim_start_matches([' ', '\t']).len();
    let mut content = marker_end + sp(marker_end);
    let gap_end = content;
    let mut task = None;
    let b = &line.as_bytes()[content..];
    if content > marker_end
        && b.len() >= 3
        && b[0] == b'['
        && matches!(b[1], b' ' | b'x' | b'X')
        && b[2] == b']'
        && (b.len() == 3 || b[3] == b' ' || b[3] == b'\t')
    {
        task = Some(b[1] != b' ');
        marker_end = content + 3;
        content = marker_end + sp(marker_end);
    }
    Some(Prefix {
        quote_end,
        indent_end,
        marker,
        gap_end,
        marker_end,
        content,
        task,
    })
}

/// The line break the file uses (CRLF when it has any).
pub fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn prefix_of(text: &str, infos: &[LineInfo], li: usize) -> Option<Prefix> {
    let info = &infos[li];
    matches!(info.state, State::Normal | State::Callout)
        .then(|| parse_prefix(&text[info.range.clone()]))
        .flatten()
}

/// Enter with the selection `sel`: a new line, continuing the list, task or
/// quote the caret is in; on an empty item it ends the list instead.
pub fn enter(text: &str, infos: &[LineInfo], sel: Range<usize>) -> TextEdit {
    let nl = eol(text);
    let plain = |at: Range<usize>| TextEdit {
        text: nl.to_string(),
        anchor: at.start + nl.len(),
        head: at.start + nl.len(),
        range: at,
    };
    if !sel.is_empty() {
        return plain(sel);
    }
    let caret = sel.start;
    let li = line_at(infos, caret);
    let start = infos[li].range.start;
    let line = &text[infos[li].range.clone()];
    let Some(p) = prefix_of(text, infos, li) else {
        return plain(sel);
    };
    let col = caret - start;
    if col < p.content {
        return plain(sel);
    }
    if line[p.content..].trim().is_empty() && line[col..].trim().is_empty() {
        // An empty item: remove its marker (keeping an outer quote).
        let keep = if p.marker.is_some() { p.quote_end } else { 0 };
        return TextEdit {
            range: infos[li].range.clone(),
            text: line[..keep].to_string(),
            anchor: start + keep,
            head: start + keep,
        };
    }
    let mut cont = String::from(nl);
    cont.push_str(&line[..p.quote_end]);
    match &p.marker {
        None => {}
        Some(m) => {
            cont.push_str(&line[p.quote_end..p.indent_end]);
            match m {
                Marker::Bullet => cont.push_str(&line[p.indent_end..p.indent_end + 1]),
                Marker::Ordered { num, delim } => cont.push_str(&format!("{}{delim}", num + 1)),
            }
            // The spaces between the marker and what follows, as written.
            let mend = p.indent_end
                + if matches!(m, Marker::Bullet) {
                    1
                } else {
                    line[p.indent_end..].find(['.', ')']).map_or(1, |i| i + 1)
                };
            let gap = &line[mend..p.gap_end];
            cont.push_str(if gap.is_empty() { " " } else { gap });
            if p.task.is_some() {
                cont.push_str("[ ] ");
            }
        }
    }
    let end = caret + cont.len();
    TextEdit {
        range: caret..caret,
        text: cont,
        anchor: end,
        head: end,
    }
}

/// Backspace with the caret (no selection) right after a marker removes the
/// marker; `None` when it is anywhere else (the editor deletes a character).
pub fn backspace(text: &str, infos: &[LineInfo], caret: usize) -> Option<TextEdit> {
    let li = line_at(infos, caret);
    let start = infos[li].range.start;
    let p = prefix_of(text, infos, li)?;
    let col = caret - start;
    let (from, to) = if p.marker.is_some() {
        (p.quote_end, p.content)
    } else {
        (0, p.quote_end)
    };
    let lo = if p.marker.is_some() {
        p.marker_end
    } else {
        p.quote_end
    };
    if col < lo || col > to {
        return None;
    }
    Some(TextEdit {
        range: start + from..start + to,
        text: String::new(),
        anchor: start + from,
        head: start + from,
    })
}

/// The indentation unit of the note: a tab if its nested list items use tabs,
/// else the smallest indentation they use when all of them are multiples of
/// it, else two spaces.
pub fn indent_unit(text: &str, infos: &[LineInfo]) -> String {
    let mut widths = Vec::new();
    let mut tabs = 0;
    for (li, info) in infos.iter().enumerate() {
        if let Some(p) = prefix_of(text, infos, li)
            && p.marker.is_some()
            && p.indent_end > p.quote_end
        {
            let ws = &text[info.range.start + p.quote_end..info.range.start + p.indent_end];
            if ws.contains('\t') {
                tabs += 1;
            } else {
                widths.push(ws.len());
            }
        }
    }
    if tabs > 0 && widths.is_empty() {
        return "\t".into();
    }
    let min = widths.iter().copied().min().unwrap_or(0);
    if min > 0 && tabs == 0 && widths.iter().all(|w| w % min == 0) {
        " ".repeat(min)
    } else {
        "  ".into()
    }
}

/// Tab / Shift+Tab: indent or outdent the lines of the selection (the caret
/// line without one). A caret on a line that is not a list item gets the
/// indentation inserted at the caret on Tab.
pub fn tab(
    text: &str,
    infos: &[LineInfo],
    sel: Range<usize>,
    outdent: bool,
    unit: &str,
) -> Option<TextEdit> {
    let la = line_at(infos, sel.start);
    let mut lb = line_at(infos, sel.end);
    if !sel.is_empty() && lb > la && sel.end == infos[lb].range.start {
        lb -= 1;
    }
    if sel.is_empty() && !outdent && prefix_of(text, infos, la).is_none_or(|p| p.marker.is_none()) {
        let at = sel.start;
        return Some(TextEdit {
            range: at..at,
            text: unit.to_string(),
            anchor: at + unit.len(),
            head: at + unit.len(),
        });
    }
    // (position, bytes removed, bytes inserted)
    let mut edits: Vec<(usize, usize, usize)> = Vec::new();
    let region = infos[la].range.start..infos[lb].range.end;
    let mut out = String::new();
    let mut at = region.start;
    for info in &infos[la..=lb] {
        let line = &text[info.range.clone()];
        if line.trim().is_empty() {
            continue;
        }
        let q = if matches!(info.state, State::Normal | State::Callout) {
            parse_prefix(line).map_or(0, |p| p.quote_end)
        } else {
            0
        };
        let pos = info.range.start + q;
        let rest = &line[q..];
        if outdent {
            let rm = if rest.starts_with(unit) {
                unit.len()
            } else if rest.starts_with('\t') {
                1
            } else {
                rest.len() - rest.trim_start_matches(' ').len()
            }
            .min(unit.len().max(1));
            if rm == 0 {
                continue;
            }
            out.push_str(&text[at..pos]);
            at = pos + rm;
            edits.push((pos, rm, 0));
        } else {
            out.push_str(&text[at..pos]);
            out.push_str(unit);
            at = pos;
            edits.push((pos, 0, unit.len()));
        }
    }
    if edits.is_empty() {
        return None;
    }
    out.push_str(&text[at..region.end]);
    // The start of a selection stays before text inserted at it (the
    // selection grows to cover the new indentation); a caret moves after it.
    let map = |o: usize, stay: bool| -> usize {
        let mut shift: isize = 0;
        for &(pos, rm, ins) in &edits {
            if stay && o == pos && rm == 0 {
                continue;
            }
            if o >= pos + rm {
                shift += ins as isize - rm as isize;
            } else if o > pos {
                shift += pos as isize - o as isize;
            }
        }
        (o as isize + shift) as usize
    };
    Some(TextEdit {
        anchor: map(sel.start, !sel.is_empty()),
        head: map(sel.end, false),
        range: region,
        text: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::scan;

    /// `a|b` marks the caret; `[a|b]`-style selections are written `<a|b>`.
    fn split_caret(s: &str) -> (String, Range<usize>) {
        if let (Some(a), Some(b)) = (s.find('<'), s.find('>')) {
            let inner = &s[a + 1..b];
            let mid = inner.find('|').expect("selection needs |");
            let text = format!("{}{}{}", &s[..a], inner.replace('|', ""), &s[b + 1..]);
            let anchor = a;
            let _ = mid;
            return (text, anchor..a + inner.len() - 1);
        }
        let at = s.find('|').expect("caret");
        (s.replacen('|', "", 1), at..at)
    }

    fn apply(text: &str, e: &TextEdit) -> String {
        let mut s = text.to_string();
        s.replace_range(e.range.clone(), &e.text);
        let mut shown = s;
        if e.anchor == e.head {
            shown.insert(e.head, '|');
        } else {
            shown.insert(e.head, '>');
            shown.insert(e.anchor, '<');
        }
        shown
    }

    fn run_enter(case: &str) -> String {
        let (t, sel) = split_caret(case);
        let infos = scan(&t);
        apply(&t, &enter(&t, &infos, sel))
    }

    #[test]
    fn enter_continues_and_ends_lists() {
        let cases: &[(&str, &str)] = &[
            ("- one|", "- one\n- |"),
            ("* one|", "* one\n* |"),
            ("+ one|", "+ one\n+ |"),
            ("- on|e", "- on\n- |e"),
            ("  - nested|", "  - nested\n  - |"),
            ("\t- tab|", "\t- tab\n\t- |"),
            ("1. a|", "1. a\n2. |"),
            ("9. a|", "9. a\n10. |"),
            ("3) a|", "3) a\n4) |"),
            ("  2. a|", "  2. a\n  3. |"),
            ("- [ ] t|", "- [ ] t\n- [ ] |"),
            ("- [x] t|", "- [x] t\n- [ ] |"),
            ("1. [x] t|", "1. [x] t\n2. [ ] |"),
            ("> q|", "> q\n> |"),
            ("> > q|", "> > q\n> > |"),
            ("> - a|", "> - a\n> - |"),
            ("-   wide|", "-   wide\n-   |"),
            // Empty items end the list.
            ("- |", "|"),
            ("1. |", "|"),
            ("- [ ] |", "|"),
            ("  - |", "|"),
            ("> |", "|"),
            ("> - |", "> |"),
            ("-|", "|"),
            // Not a list: a plain new line.
            ("plain|", "plain\n|"),
            ("# head|", "# head\n|"),
            ("|- item", "\n|- item"),
            ("-|item", "-\n|item"),
            ("---|", "---\n|"),
            ("* * *|", "* * *\n|"),
            ("1.5 apples|", "1.5 apples\n|"),
            ("```\n- code|\n```", "```\n- code\n|\n```"),
        ];
        for (input, want) in cases {
            assert_eq!(&run_enter(input), want, "enter on {input:?}");
        }
    }

    #[test]
    fn enter_replaces_a_selection_with_a_plain_break() {
        assert_eq!(run_enter("- a<b|c>d"), "- a\n|d");
    }

    #[test]
    fn enter_in_the_middle_of_a_list_item_moves_the_rest() {
        assert_eq!(run_enter("- ab|cd\n- x"), "- ab\n- |cd\n- x");
    }

    #[test]
    fn enter_keeps_crlf_files_crlf() {
        let (t, sel) = split_caret("- one|\r\n- two\r\n");
        let infos = scan(&t);
        let e = enter(&t, &infos, sel);
        assert_eq!(e.text, "\r\n- ");
        let (t, sel) = split_caret("plain|\r\nx\r\n");
        let e = enter(&t, &scan(&t), sel);
        assert_eq!(e.text, "\r\n");
        // An empty item at the end of a CRLF line keeps the terminator.
        let (t, sel) = split_caret("- a\r\n- |\r\nb");
        let e = enter(&t, &scan(&t), sel);
        let mut out = t.clone();
        out.replace_range(e.range.clone(), &e.text);
        assert_eq!(out, "- a\r\n\r\nb");
    }

    fn run_backspace(case: &str) -> Option<String> {
        let (t, sel) = split_caret(case);
        backspace(&t, &scan(&t), sel.start).map(|e| apply(&t, &e))
    }

    #[test]
    fn backspace_after_a_marker_removes_it() {
        let cases: &[(&str, Option<&str>)] = &[
            ("- |a", Some("|a")),
            ("-| a", Some("|a")),
            ("  - |a", Some("|a")),
            ("1. |a", Some("|a")),
            ("- [ ] |a", Some("|a")),
            ("- [x]| a", Some("|a")),
            ("> |a", Some("|a")),
            ("> - |a", Some("> |a")),
            ("> > |a", Some("|a")),
            ("- a|", None),
            ("-  |a", Some("|a")),
            ("|- a", None),
            ("plain|", None),
            ("- [ |] a", None),
        ];
        for (input, want) in cases {
            assert_eq!(
                run_backspace(input).as_deref(),
                *want,
                "backspace on {input:?}"
            );
        }
    }

    fn run_tab(case: &str, outdent: bool, unit: &str) -> Option<String> {
        let (t, sel) = split_caret(case);
        tab(&t, &scan(&t), sel, outdent, unit).map(|e| apply(&t, &e))
    }

    #[test]
    fn tab_indents_and_outdents_items_and_selected_lines() {
        let u = "  ";
        let cases: &[(&str, bool, Option<&str>)] = &[
            ("- a|", false, Some("  - a|")),
            ("- |a", false, Some("  - |a")),
            ("  - a|", true, Some("- a|")),
            ("    - a|", true, Some("  - a|")),
            ("- a|", true, None),
            (" - a|", true, Some("- a|")),
            ("\t- a|", true, Some("- a|")),
            ("1. a|", false, Some("  1. a|")),
            ("> - a|", false, Some(">   - a|")),
            (">   - a|", true, Some("> - a|")),
            // Plain lines: Tab inserts the unit at the caret.
            ("pl|ain", false, Some("pl  |ain")),
            ("plain|", true, None),
            // Selections cover whole lines, skip blank ones.
            ("<- a|\n\n- b>", false, Some("<  - a\n\n  - b>")),
            ("- <a|\n- b>", false, Some("  - <a\n  - b>")),
            ("<  - a|\n  - b>", true, Some("<- a\n- b>")),
            // A selection ending at the start of a line leaves that line.
            ("<- a|\n>- b", false, Some("<  - a\n>- b")),
        ];
        for (input, outdent, want) in cases {
            assert_eq!(
                run_tab(input, *outdent, u).as_deref(),
                *want,
                "tab (outdent={outdent}) on {input:?}"
            );
        }
        assert_eq!(run_tab("- a|", false, "\t").as_deref(), Some("\t- a|"));
        assert_eq!(run_tab("    - a|", true, "    ").as_deref(), Some("- a|"));
    }

    #[test]
    fn the_indent_unit_follows_the_note() {
        let unit = |t: &str| indent_unit(t, &scan(t));
        assert_eq!(unit("- a\n- b\n"), "  ", "no nesting: the default");
        assert_eq!(unit("- a\n  - b\n    - c\n"), "  ");
        assert_eq!(unit("- a\n    - b\n        - c\n"), "    ");
        assert_eq!(unit("- a\n\t- b\n\t\t- c\n"), "\t");
        assert_eq!(
            unit("- a\n   - b\n     - c\n"),
            "  ",
            "inconsistent: the default"
        );
        assert_eq!(unit("- a\n\t- b\n  - c\n"), "  ", "mixed: the default");
        assert_eq!(unit("```\n    - code\n```\n"), "  ", "code is not a list");
    }
}
