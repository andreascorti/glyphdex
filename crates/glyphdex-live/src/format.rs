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
}
