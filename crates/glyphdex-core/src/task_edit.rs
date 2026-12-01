//! Toggle a task checkbox in a note's source, the way the Obsidian Tasks
//! plugin does with the user's settings (`setDoneDate: true`): checking a task
//! sets `[x]` and appends ` ✅ YYYY-MM-DD`; unchecking sets `[ ]` and removes
//! that done date. Pure functions, unit tested.

use chrono::NaiveDate;

/// Byte range of the line containing `offset` (without its terminator).
fn line_bounds(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    (start, end)
}

/// Zero-based line index of `offset` in `text`.
pub fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count()
}

/// Byte offset where zero-based line `line` starts, if it exists.
pub fn line_start(text: &str, line: usize) -> Option<usize> {
    if line == 0 {
        return Some(0);
    }
    text.match_indices('\n').nth(line - 1).map(|(i, _)| i + 1)
}

/// Byte offset of the `[` of a list-item checkbox on `line`, if it is one:
/// optional blockquote/callout prefixes (`> `, as the core task parser
/// accepts), indentation, a marker (`-`, `*`, `+` or `1.` / `1)`), one or
/// more spaces, then `[c]` with a single character inside.
fn checkbox_at(line: &str) -> Option<usize> {
    let mut quoted = line;
    loop {
        let t = quoted.trim_start();
        match t.strip_prefix('>') {
            Some(r) => quoted = r,
            None => break,
        }
    }
    let prefix = line.len() - quoted.len();
    let line = quoted;
    let rest = line.trim_start();
    let indent = prefix + (line.len() - rest.len());
    let after_marker = if let Some(r) = rest.strip_prefix(['-', '*', '+']) {
        r
    } else {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            return None;
        }
        rest[digits..].strip_prefix(['.', ')'])?
    };
    let spaced = after_marker.trim_start_matches([' ', '\t']);
    if spaced.len() == after_marker.len() {
        return None;
    }
    let open = indent + (rest.len() - spaced.len());
    let mut chars = spaced.chars();
    (chars.next() == Some('[') && chars.next().is_some() && chars.next() == Some(']'))
        .then_some(open)
}

/// Remove a ` ✅ YYYY-MM-DD` done date from a task line.
fn strip_done_date(line: &str) -> String {
    let Some(pos) = line.find('✅') else {
        return line.to_string();
    };
    let after = &line[pos + '✅'.len_utf8()..];
    let date_len = after
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .map(char::len_utf8)
        .sum::<usize>();
    let skipped_ws = after.len() - after.trim_start().len();
    let end = pos + '✅'.len_utf8() + skipped_ws + date_len;
    let start = line[..pos].trim_end().len();
    format!("{}{}", &line[..start], &line[end..])
}

/// Set the checkbox on zero-based `line` of `source` to `checked`.
/// Returns the new source, or `None` when that line is not a task item.
pub fn toggle_task(source: &str, line: usize, checked: bool, today: NaiveDate) -> Option<String> {
    let start = line_start(source, line)?;
    let (s, mut e) = line_bounds(source, start);
    // Keep a CRLF terminator intact.
    if source[s..e].ends_with('\r') {
        e -= 1;
    }
    let text = &source[s..e];
    let open = checkbox_at(text)?;
    let inner_len = text[open + 1..].chars().next().map_or(1, char::len_utf8);
    let mark = if checked { "x" } else { " " };
    let mut new_line = format!("{}[{mark}]{}", &text[..open], &text[open + 2 + inner_len..]);
    new_line = strip_done_date(&new_line);
    if checked {
        new_line = format!("{} ✅ {today}", new_line.trim_end());
    }
    Some(format!("{}{}{}", &source[..s], new_line, &source[e..]))
}

/// The symbols the Tasks plugin gives a meaning (the core parser's set).
fn is_marker(c: char) -> bool {
    matches!(
        c,
        '\u{1f4c5}'
            | '\u{23f3}'
            | '\u{1f6eb}'
            | '\u{2705}'
            | '\u{274c}'
            | '\u{2795}'
            | '\u{1f501}'
            | '\u{1f53a}'
            | '\u{23eb}'
            | '\u{1f53c}'
            | '\u{1f53d}'
            | '\u{23ec}'
    )
}

/// Byte range of the `📅 date` marker in `tail` (emoji, optional variation
/// selector, spaces, ten date characters), if there is one.
fn due_span(tail: &str) -> Option<std::ops::Range<usize>> {
    let start = tail.find('\u{1f4c5}')?;
    let mut end = start + '\u{1f4c5}'.len_utf8();
    if tail[end..].starts_with('\u{fe0f}') {
        end += '\u{fe0f}'.len_utf8();
    }
    let after = &tail[end..];
    let trimmed = after.trim_start();
    let date = trimmed
        .get(..10)
        .filter(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())?;
    let _ = date;
    Some(start..end + (after.len() - trimmed.len()) + 10)
}

/// Every `📅 date` marker in `tail`, in order. A line can carry more than one
/// (typed by hand, or a date typed into Home's field plus a chip); the parser
/// keeps the last, so an edit must change that one and drop the others.
fn due_spans(tail: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(i) = tail[from..].find('\u{1f4c5}') {
        let at = from + i;
        match due_span(&tail[at..]) {
            Some(r) => {
                spans.push(at + r.start..at + r.end);
                from = at + r.end;
            }
            None => from = at + '\u{1f4c5}'.len_utf8(),
        }
    }
    spans
}

/// Whether `text` already carries a `📅 date` marker the parser reads.
pub fn has_due_marker(text: &str) -> bool {
    !due_spans(text).is_empty()
}

/// Replace the text and the due date of the task on zero-based `line`, keeping
/// everything else on the line (checkbox state, priority, scheduled and start
/// dates, recurrence, done date) as it is. `due: None` removes the date.
///
/// Safe by construction: the result is parsed again and must be exactly the
/// old task with the new text and date. Lines that do not edit cleanly (text
/// after a date, a leading symbol) are refused with a message, never mangled.
pub fn edit_task(
    source: &str,
    line: usize,
    text: &str,
    due: Option<NaiveDate>,
) -> Result<String, String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("The task needs some text".into());
    }
    if text.chars().any(is_marker) {
        return Err(
            "The text contains a Tasks symbol (a date or priority emoji): use the date field"
                .into(),
        );
    }
    let moved = || "That task is no longer there: reopen Home".to_string();
    let start = line_start(source, line).ok_or_else(moved)?;
    let (s, mut e) = line_bounds(source, start);
    if source[s..e].ends_with('\r') {
        e -= 1;
    }
    let old_line = &source[s..e];
    let open = checkbox_at(old_line).ok_or_else(moved)?;
    let mark_len = old_line[open + 1..]
        .chars()
        .next()
        .map_or(1, char::len_utf8);
    let after_box = open + 2 + mark_len;
    let body_start =
        after_box + (old_line[after_box..].len() - old_line[after_box..].trim_start().len());
    let head = &old_line[..body_start];
    let body = &old_line[body_start..];
    let first_marker = body.find(is_marker).unwrap_or(body.len());
    if first_marker == 0 {
        return Err("This task starts with a symbol: edit it in its note".into());
    }
    let mut tail = body[first_marker..].trim_end().to_string();
    let spans = due_spans(&tail);
    match (spans.is_empty(), due) {
        (false, due) => {
            // Back to front, so earlier ranges stay valid: the last marker
            // (the one the parser reads) takes the new date, the rest go.
            let n = spans.len();
            for (i, r) in spans.into_iter().enumerate().rev() {
                match due {
                    Some(d) if i + 1 == n => tail.replace_range(r, &format!("\u{1f4c5} {d}")),
                    _ => {
                        let from = tail[..r.start].trim_end().len();
                        tail.replace_range(from..r.end, "");
                    }
                }
            }
        }
        (true, Some(d)) => {
            let at = tail.find(['\u{2705}', '\u{274c}']).unwrap_or(tail.len());
            let (a, b) = tail.split_at(at);
            tail = if b.is_empty() {
                format!("{} \u{1f4c5} {d}", a.trim_end())
                    .trim_start()
                    .to_string()
            } else {
                let lead = a.trim_end();
                let sep = if lead.is_empty() { "" } else { " " };
                format!("{lead}{sep}\u{1f4c5} {d} {b}")
            };
        }
        (true, None) => {}
    }
    let new_line = if tail.trim().is_empty() {
        format!("{head}{text}")
    } else {
        format!("{head}{text} {}", tail.trim())
    };
    let out = format!("{}{}{}", &source[..s], new_line, &source[e..]);

    // Verify: exactly the old task, with the new text and date.
    let old = crate::Note::parse(source);
    let new = crate::Note::parse(&out);
    let old_task = old
        .tasks
        .iter()
        .find(|t| t.line == line + 1)
        .ok_or_else(moved)?;
    let mut expected = old_task.clone();
    expected.description = text;
    expected.due = due;
    match new.tasks.iter().find(|t| t.line == line + 1) {
        Some(t) if *t == expected && new.tasks.len() == old.tasks.len() => Ok(out),
        _ => Err("This task line is too unusual to edit here: edit it in its note".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 16).expect("valid date")
    }

    #[test]
    fn checking_sets_x_and_appends_the_done_date() {
        let src = "intro\n- [ ] ship it 📅 2026-11-20\nafter\n";
        assert_eq!(
            toggle_task(src, 1, true, today()).as_deref(),
            Some("intro\n- [x] ship it 📅 2026-11-20 ✅ 2026-11-16\nafter\n")
        );
    }

    #[test]
    fn unchecking_clears_x_and_removes_the_done_date() {
        let src = "- [x] Work on .ai DF before 📅 2026-06-30 ✅ 2026-06-30\n";
        assert_eq!(
            toggle_task(src, 0, false, today()).as_deref(),
            Some("- [ ] Work on .ai DF before 📅 2026-06-30\n")
        );
    }

    #[test]
    fn rechecking_replaces_an_old_done_date_instead_of_adding_a_second() {
        let src = "- [x] a ✅ 2025-01-01\n";
        let out = toggle_task(src, 0, true, today()).expect("task");
        assert_eq!(out, "- [x] a ✅ 2026-11-16\n");
        assert_eq!(out.matches('✅').count(), 1);
    }

    #[test]
    fn handles_indent_other_markers_extra_spaces_and_crlf() {
        assert_eq!(
            toggle_task("  * [ ] nested\r\nx\r\n", 0, true, today()).as_deref(),
            Some("  * [x] nested ✅ 2026-11-16\r\nx\r\n")
        );
        assert_eq!(
            toggle_task("-   [ ] spaced\n", 0, true, today()).as_deref(),
            Some("-   [x] spaced ✅ 2026-11-16\n")
        );
        assert_eq!(
            toggle_task("3. [ ] numbered", 0, true, today()).as_deref(),
            Some("3. [x] numbered ✅ 2026-11-16")
        );
    }

    #[test]
    fn tasks_inside_callouts_and_quotes_toggle() {
        assert_eq!(
            toggle_task("> [!todo]\n> - [ ] in a callout\n", 1, true, today()).as_deref(),
            Some("> [!todo]\n> - [x] in a callout ✅ 2026-11-16\n")
        );
        assert_eq!(
            toggle_task(">> - [x] nested quote ✅ 2026-01-01\n", 0, false, today()).as_deref(),
            Some(">> - [ ] nested quote\n")
        );
        assert_eq!(toggle_task("> just a quote\n", 0, true, today()), None);
    }

    fn d(s: &str) -> Option<NaiveDate> {
        s.parse().ok()
    }

    #[test]
    fn editing_changes_text_and_date_and_keeps_the_rest() {
        let src = "intro\n- [ ] ship it \u{23eb} \u{1f501} every week \u{23f3} 2026-11-18 \u{1f4c5} 2026-11-20\n";
        let out = edit_task(src, 1, "ship the release  today", d("2026-11-25")).unwrap();
        assert_eq!(
            out,
            "intro\n- [ ] ship the release today \u{23eb} \u{1f501} every week \u{23f3} 2026-11-18 \u{1f4c5} 2026-11-25\n"
        );
        // Text only: the date stays.
        assert_eq!(
            edit_task("- [ ] a \u{1f4c5} 2026-11-20\n", 0, "b", d("2026-11-20")).unwrap(),
            "- [ ] b \u{1f4c5} 2026-11-20\n"
        );
    }

    #[test]
    fn dates_can_be_added_removed_and_placed_before_a_done_date() {
        assert_eq!(
            edit_task("- [ ] a\n", 0, "a", d("2026-11-20")).unwrap(),
            "- [ ] a \u{1f4c5} 2026-11-20\n"
        );
        assert_eq!(
            edit_task("- [ ] a \u{23eb}\n", 0, "a", d("2026-11-20")).unwrap(),
            "- [ ] a \u{23eb} \u{1f4c5} 2026-11-20\n"
        );
        assert_eq!(
            edit_task("- [ ] a \u{1f4c5} 2026-11-20\n", 0, "a", None).unwrap(),
            "- [ ] a\n"
        );
        assert_eq!(
            edit_task(
                "- [x] a \u{1f4c5} 2026-11-20 \u{2705} 2026-11-19\n",
                0,
                "a",
                None
            )
            .unwrap(),
            "- [x] a \u{2705} 2026-11-19\n"
        );
        assert_eq!(
            edit_task("- [x] a \u{2705} 2026-11-19\n", 0, "a", d("2026-11-18")).unwrap(),
            "- [x] a \u{1f4c5} 2026-11-18 \u{2705} 2026-11-19\n"
        );
        assert_eq!(
            edit_task("  * [ ] n\r\nx\r\n", 0, "m", None).unwrap(),
            "  * [ ] m\r\nx\r\n"
        );
        assert_eq!(
            edit_task("> - [ ] q \u{1f4c5} 2026-01-01\n", 0, "r", d("2026-01-02")).unwrap(),
            "> - [ ] r \u{1f4c5} 2026-01-02\n"
        );
    }

    #[test]
    fn unusual_or_wrong_edits_are_refused_not_mangled() {
        let line = "- [ ] a \u{1f4c5} 2026-11-20 and more text\n";
        assert!(
            edit_task(line, 0, "b", d("2026-11-21")).is_err(),
            "text after a date"
        );
        assert!(edit_task("- [ ] \u{23eb} starts with a symbol\n", 0, "x", None).is_err());
        assert!(
            edit_task("- [ ] a\n", 0, "  ", None)
                .unwrap_err()
                .contains("needs some text")
        );
        assert!(
            edit_task("- [ ] a\n", 0, "see \u{1f4c5} 2026-01-01", None)
                .unwrap_err()
                .contains("symbol")
        );
        assert!(edit_task("plain\n", 0, "x", None).is_err());
        assert!(edit_task("- [ ] a\n", 4, "x", None).is_err());
        // Nothing else in the note moves.
        let src = "- [ ] a\n- [ ] b\n";
        assert_eq!(edit_task(src, 1, "c", None).unwrap(), "- [ ] a\n- [ ] c\n");
    }

    #[test]
    fn a_line_with_two_due_dates_edits_into_one() {
        // The parser reads the last date; the edit sets that one and drops the
        // other, instead of refusing the line as too unusual.
        let src = "- [ ] Self-assessment \u{1f4c5} 2027-01-04 \u{1f4c5} 2026-12-01\n";
        assert_eq!(
            edit_task(src, 0, "Self-assessment", d("2027-01-04")).unwrap(),
            "- [ ] Self-assessment \u{1f4c5} 2027-01-04\n"
        );
        assert_eq!(
            edit_task(src, 0, "Self-assessment", None).unwrap(),
            "- [ ] Self-assessment\n"
        );
        let done =
            "- [x] a \u{1f4c5}2026-01-01 \u{23eb} \u{1f4c5} 2026-02-02 \u{2705} 2026-02-03\n";
        assert_eq!(
            edit_task(done, 0, "b", d("2026-03-03")).unwrap(),
            "- [x] b \u{23eb} \u{1f4c5} 2026-03-03 \u{2705} 2026-02-03\n"
        );
    }

    #[test]
    fn non_task_lines_are_left_alone() {
        assert_eq!(toggle_task("just text\n", 0, true, today()), None);
        assert_eq!(toggle_task("- [link](x)\n", 0, true, today()), None);
        assert_eq!(toggle_task("[ ] no marker\n", 0, true, today()), None);
        assert_eq!(toggle_task("one line\n", 5, true, today()), None);
    }

    #[test]
    fn line_helpers_agree() {
        let t = "a\nbb\nccc";
        assert_eq!(line_of(t, 0), 0);
        assert_eq!(line_of(t, 3), 1);
        assert_eq!(line_start(t, 2), Some(5));
        assert_eq!(line_start(t, 3), None);
    }
}
