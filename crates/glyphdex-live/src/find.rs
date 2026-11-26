//! Find and replace over a text, pure (ADR 0014): the match list, the
//! current-match stepping and the replacement, with no UI types.
//!
//! Matches are byte ranges of the text searched. The Preview searches the
//! rendered text (no markdown markers), the editors the note source; the app
//! drops source matches that sit in hidden syntax (`visible_in_line`).

use std::ops::Range;

use regex::{Regex, RegexBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

/// A compiled query. An empty query matches nothing; an invalid regular
/// expression is an `Err` with the message to show, never a panic.
#[derive(Debug, Clone)]
pub struct Query {
    re: Option<Regex>,
    /// `$1` / `${name}` in the replacement expand only in regex mode.
    groups: bool,
}

/// Cap, so a pattern like `.` on a huge note cannot freeze the UI.
pub const MAX_MATCHES: usize = 20_000;

impl Query {
    pub fn new(pattern: &str, opts: Options) -> Result<Query, String> {
        if pattern.is_empty() {
            return Ok(Query {
                re: None,
                groups: false,
            });
        }
        let mut p = if opts.regex {
            pattern.to_string()
        } else {
            regex::escape(pattern)
        };
        if opts.whole_word {
            p = format!(r"\b(?:{p})\b");
        }
        RegexBuilder::new(&p)
            .case_insensitive(!opts.case_sensitive)
            .multi_line(true)
            .build()
            .map(|re| Query {
                re: Some(re),
                groups: opts.regex,
            })
            .map_err(|e| {
                // The last line of the regex crate's message is the reason.
                let s = e.to_string();
                s.lines()
                    .last()
                    .unwrap_or("invalid pattern")
                    .trim()
                    .to_string()
            })
    }

    /// Non-empty matches in order, at most [`MAX_MATCHES`].
    pub fn find_all(&self, text: &str) -> Vec<Range<usize>> {
        let Some(re) = &self.re else {
            return Vec::new();
        };
        re.find_iter(text)
            .filter(|m| !m.is_empty())
            .take(MAX_MATCHES)
            .map(|m| m.range())
            .collect()
    }

    /// `replacement` expanded for the match at `range` (`$1`, `${name}` when
    /// the query is a regex; with a plain query the replacement is literal).
    pub fn expand(&self, text: &str, range: &Range<usize>, replacement: &str) -> String {
        let Some(re) = self.re.as_ref().filter(|_| self.groups) else {
            return replacement.to_string();
        };
        // Anchor on the match start so the groups are those of this match.
        match re.captures_at(text, range.start) {
            Some(c) if c.get(0).is_some_and(|m| m.range() == *range) => {
                let mut out = String::new();
                c.expand(replacement, &mut out);
                out
            }
            _ => replacement.to_string(),
        }
    }

    /// The edits (range, new text) replacing every match.
    pub fn replace_all_edits(&self, text: &str, replacement: &str) -> Vec<(Range<usize>, String)> {
        self.find_all(text)
            .into_iter()
            .map(|r| {
                let s = self.expand(text, &r, replacement);
                (r, s)
            })
            .collect()
    }
}

/// Apply non-overlapping, sorted edits to `text`.
pub fn apply(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, s) in edits {
        out.push_str(&text[at..r.start]);
        out.push_str(s);
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The edits as one replacement: the span from the first edit's start to the
/// last edit's end, and the text that takes its place. One replacement is one
/// undo step and leaves the text around the span (and the scroll) alone.
///
/// `None` when there is nothing to do or the ranges are stale (out of bounds,
/// not on char boundaries, unsorted or overlapping): the text is left alone.
pub fn splice(text: &str, edits: &[(Range<usize>, String)]) -> Option<(Range<usize>, String)> {
    let lo = edits.first()?.0.start;
    let hi = edits.last()?.0.end;
    let mut at = lo;
    for (r, _) in edits {
        if r.start < at
            || r.end < r.start
            || r.end > text.len()
            || !text.is_char_boundary(r.start)
            || !text.is_char_boundary(r.end)
        {
            return None;
        }
        at = r.end;
    }
    let shifted: Vec<(Range<usize>, String)> = edits
        .iter()
        .map(|(r, s)| (r.start - lo..r.end - lo, s.clone()))
        .collect();
    Some((lo..hi, apply(&text[lo..hi], &shifted)))
}

/// Index of the match to show first: the first one ending after `from`,
/// wrapping to the first. `None` without matches.
pub fn first_from(matches: &[Range<usize>], from: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().position(|m| m.end > from).unwrap_or(0))
}

/// Step `cur` by `dir` (+1 / -1) with wrap-around.
pub fn step(len: usize, cur: Option<usize>, dir: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let n = len as isize;
    Some(match cur {
        Some(c) => (c as isize + dir).rem_euclid(n) as usize,
        None if dir < 0 => len - 1,
        None => 0,
    })
}

/// The label of the counter: "n of m" or "No results".
pub fn counter(cur: Option<usize>, len: usize) -> String {
    match (cur, len) {
        (_, 0) => "No results".to_string(),
        (Some(c), m) => format!("{} of {m}", c + 1),
        (None, m) => format!("{m} results"),
    }
}

/// Whether the part of `m` on a line is visible in the live editor: the
/// display offsets of its two ends differ. `disp` maps a source offset to the
/// display offset (the line's `DisplayLine::src_to_disp`), `line` is the
/// line's source range.
pub fn visible_in_line(
    m: &Range<usize>,
    line: &Range<usize>,
    disp: impl Fn(usize) -> usize,
) -> bool {
    let (a, b) = (m.start.max(line.start), m.end.min(line.end));
    a < b && disp(a) < disp(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(p: &str, o: Options) -> Query {
        Query::new(p, o).unwrap()
    }

    #[test]
    fn plain_is_case_insensitive_by_default() {
        let m = q("foo", Options::default()).find_all("Foo foo FOO");
        assert_eq!(m, vec![0..3, 4..7, 8..11]);
        let o = Options {
            case_sensitive: true,
            ..Default::default()
        };
        assert_eq!(q("foo", o).find_all("Foo foo FOO"), vec![4..7]);
    }

    #[test]
    fn plain_text_is_not_a_pattern() {
        assert_eq!(q("a.c", Options::default()).find_all("abc a.c"), vec![4..7]);
    }

    #[test]
    fn whole_word() {
        let o = Options {
            whole_word: true,
            ..Default::default()
        };
        assert_eq!(q("cat", o).find_all("cat concat cat."), vec![0..3, 11..14]);
    }

    #[test]
    fn invalid_regex_is_an_error_not_a_panic() {
        let o = Options {
            regex: true,
            ..Default::default()
        };
        assert!(Query::new("(", o).is_err());
        assert!(Query::new("[a-", o).is_err());
    }

    #[test]
    fn empty_query_and_empty_matches() {
        assert!(q("", Options::default()).find_all("abc").is_empty());
        let o = Options {
            regex: true,
            ..Default::default()
        };
        assert!(q("x*", o).find_all("abc").is_empty());
    }

    #[test]
    fn multibyte_ranges_are_char_boundaries() {
        let t = "caffè è";
        for r in q("è", Options::default()).find_all(t) {
            assert!(t.is_char_boundary(r.start) && t.is_char_boundary(r.end));
        }
    }

    #[test]
    fn replace_all_with_groups() {
        let o = Options {
            regex: true,
            case_sensitive: true,
            ..Default::default()
        };
        let query = q(r"(\w+)@(\w+)", o);
        let t = "a@b and cc@dd";
        let e = query.replace_all_edits(t, "$2:$1");
        assert_eq!(apply(t, &e), "b:a and dd:cc");
    }

    #[test]
    fn plain_replacement_is_literal() {
        let query = q("a", Options::default());
        assert_eq!(query.expand("a", &(0..1), "x$1"), "x$1");
    }

    #[test]
    fn expand_uses_the_groups_of_that_match() {
        let o = Options {
            regex: true,
            ..Default::default()
        };
        let query = q(r"(\d)x", o);
        let t = "1x 2x";
        assert_eq!(query.expand(t, &(3..5), "[$1]"), "[2]");
    }

    #[test]
    fn splice_keeps_the_text_between_edits() {
        let t = "x a y a z";
        let e = vec![(2..3, "bb".to_string()), (6..7, "c".to_string())];
        let (r, new) = splice(t, &e).unwrap();
        assert_eq!(r, 2..7);
        assert_eq!(new, "bb y c");
        assert!(splice(t, &[]).is_none());
    }

    #[test]
    fn splice_refuses_stale_ranges() {
        let t = "a\u{e8}b";
        let e = |r: Range<usize>| vec![(r, "x".to_string())];
        assert!(splice(t, &e(0..9)).is_none(), "out of bounds");
        assert!(splice(t, &e(2..3)).is_none(), "inside a char");
        let two = vec![(2..4, "x".to_string()), (0..1, "y".to_string())];
        assert!(splice(t, &two).is_none(), "unsorted");
        let overlap = vec![(0..3, "x".to_string()), (2..4, "y".to_string())];
        assert!(splice(t, &overlap).is_none(), "overlapping");
        assert!(splice(t, &e(1..3)).is_some());
    }

    #[test]
    fn emoji_and_multibyte_find_and_replace_all() {
        let t = "\u{1F600} caff\u{e8} \u{1F600} \u{e8}";
        let o = Options::default();
        let m = q("\u{1F600}", o).find_all(t);
        assert_eq!(m.len(), 2);
        let e = q("\u{e8}", o).replace_all_edits(t, "e\u{1F680}");
        assert_eq!(
            apply(t, &e),
            "\u{1F600} caffe\u{1F680} \u{1F600} e\u{1F680}"
        );
        let (span, new) = splice(t, &e).unwrap();
        let mut out = t.to_string();
        out.replace_range(span, &new);
        assert_eq!(out, apply(t, &e));
    }

    #[test]
    fn empty_match_regexes_change_nothing() {
        let o = Options {
            regex: true,
            ..Default::default()
        };
        for p in ["a*", "^", "$", "\\b"] {
            let query = q(p, o);
            let t = "bbb\n\u{e8}\n";
            assert!(query.find_all(t).is_empty(), "{p}");
            assert!(splice(t, &query.replace_all_edits(t, "X")).is_none(), "{p}");
        }
        // Non-empty matches of a pattern that can also match empty are kept.
        let query = q("a*", o);
        assert_eq!(query.find_all("baab"), vec![1..3]);
    }

    #[test]
    fn dollar_name_follows_the_regex_crate() {
        let o = Options {
            regex: true,
            ..Default::default()
        };
        let query = q("(a)", o);
        // `$1b` is the group named "1b", which does not exist: empty.
        assert_eq!(query.expand("a", &(0..1), "$1b"), "");
        assert_eq!(query.expand("a", &(0..1), "${1}b"), "ab");
        assert_eq!(query.expand("a", &(0..1), "$$"), "$");
    }

    #[test]
    fn stepping_wraps() {
        assert_eq!(step(3, Some(2), 1), Some(0));
        assert_eq!(step(3, Some(0), -1), Some(2));
        assert_eq!(step(3, None, -1), Some(2));
        assert_eq!(step(0, None, 1), None);
    }

    #[test]
    fn first_from_caret_wraps() {
        let m = vec![0..2, 5..7];
        assert_eq!(first_from(&m, 3), Some(1));
        assert_eq!(first_from(&m, 9), Some(0));
        assert_eq!(first_from(&[], 0), None);
    }

    #[test]
    fn counter_labels() {
        assert_eq!(counter(Some(1), 4), "2 of 4");
        assert_eq!(counter(None, 0), "No results");
    }

    #[test]
    fn hidden_marker_is_not_visible() {
        // "**a**": markers 0..2 and 3..5 hidden, display "a".
        let disp = |o: usize| match o {
            0..=2 => 0,
            3 => 1,
            _ => 1,
        };
        assert!(!visible_in_line(&(0..2), &(0..5), disp));
        assert!(visible_in_line(&(0..4), &(0..5), disp));
    }
}
