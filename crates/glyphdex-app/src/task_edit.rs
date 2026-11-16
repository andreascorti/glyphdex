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
