//! Caret movement over the source text: graphemes, words, source lines.
//! Display-line moves under wrapping live in the UI layer, which has layout.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

/// The grapheme boundary before `at` (0 at the start).
pub fn prev_boundary(text: &str, at: usize) -> usize {
    text.grapheme_indices(true)
        .rev()
        .find_map(|(i, _)| (i < at).then_some(i))
        .unwrap_or(0)
}

/// The grapheme boundary after `at` (the length at the end).
pub fn next_boundary(text: &str, at: usize) -> usize {
    text.grapheme_indices(true)
        .find_map(|(i, _)| (i > at).then_some(i))
        .unwrap_or(text.len())
}

fn is_word(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

/// Start of the word before `at` (Alt+Left).
pub fn prev_word(text: &str, at: usize) -> usize {
    text[..at.min(text.len())]
        .split_word_bound_indices()
        .rev()
        .find(|(_, s)| is_word(s))
        .map_or(0, |(i, _)| i)
}

/// End of the word after `at` (Alt+Right).
pub fn next_word(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    text[at..]
        .split_word_bound_indices()
        .find(|(_, s)| is_word(s))
        .map_or(text.len(), |(i, s)| at + i + s.len())
}

/// Start of the source line holding `at`.
pub fn line_start(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].rfind('\n').map_or(0, |i| i + 1)
}

/// End of the source line holding `at`, before its line break.
pub fn line_end(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    if end > at && text.as_bytes()[end - 1] == b'\r' && end < text.len() {
        end - 1
    } else {
        end
    }
}

/// The word (or the run of spaces / punctuation) around `at` (double click).
pub fn select_word(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len());
    let mut best = at..at;
    for (i, s) in text.split_word_bound_indices() {
        let r = i..i + s.len();
        if r.start <= at && at <= r.end {
            // At a boundary prefer the word on the right of the caret.
            let done = at < r.end || at == text.len();
            best = r;
            if done {
                break;
            }
        } else if r.start > at {
            break;
        }
    }
    best
}

/// The whole source line holding `at`, with its line break (triple click).
pub fn select_line(text: &str, at: usize) -> Range<usize> {
    let s = line_start(text, at);
    let e = text[at.min(text.len())..]
        .find('\n')
        .map_or(text.len(), |i| at + i + 1);
    s..e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes_move_over_whole_clusters() {
        let t = "a\u{301}b👍🏽c";
        assert_eq!(next_boundary(t, 0), 3);
        assert_eq!(prev_boundary(t, 3), 0);
        let after_emoji = t.len() - 1;
        assert_eq!(prev_boundary(t, after_emoji), 4);
        assert_eq!(next_boundary(t, t.len()), t.len());
        assert_eq!(prev_boundary(t, 0), 0);
    }

    #[test]
    fn words_skip_punctuation_and_space() {
        let t = "hello, wörld  foo";
        assert_eq!(next_word(t, 0), 5);
        assert_eq!(next_word(t, 5), 13);
        assert_eq!(next_word(t, 13), 18);
        assert_eq!(prev_word(t, 18), 15);
        assert_eq!(prev_word(t, 15), 7);
        assert_eq!(prev_word(t, 7), 0);
        assert_eq!(prev_word(t, 0), 0);
    }

    #[test]
    fn lines() {
        let t = "ab\ncd\r\nef";
        assert_eq!(line_start(t, 4), 3);
        assert_eq!(line_end(t, 3), 5, "before the CR");
        assert_eq!(line_end(t, 0), 2);
        assert_eq!(line_end(t, 8), 9);
        assert_eq!(line_start(t, 0), 0);
        assert_eq!(select_line(t, 3), 3..7);
        assert_eq!(select_line(t, 8), 7..9);
    }

    #[test]
    fn double_click_picks_the_word() {
        let t = "foo bar";
        assert_eq!(select_word(t, 1), 0..3);
        assert_eq!(select_word(t, 5), 4..7);
        assert_eq!(select_word(t, 7), 4..7);
        assert_eq!(select_word(t, 3), 3..4, "the space after foo");
    }
}
