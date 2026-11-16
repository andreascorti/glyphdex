//! Obsidian Tasks plugin (emoji format) task lines.
//!
//! `- [ ] text ⏫ 📅 2026-11-20 ⏳ 2026-11-18 ✅ 2026-11-19`

use chrono::NaiveDate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// `[ ]`
    Todo,
    /// `[x]` or `[X]`
    Done,
    /// `[/]`
    InProgress,
    /// `[-]`
    Cancelled,
    /// Any other symbol; the Tasks plugin treats unknown symbols as TODO-type.
    Other(char),
}

impl TaskState {
    pub fn from_symbol(c: char) -> Self {
        match c {
            ' ' => Self::Todo,
            'x' | 'X' => Self::Done,
            '/' => Self::InProgress,
            '-' => Self::Cancelled,
            o => Self::Other(o),
        }
    }

    /// Open means "not done" in the Tasks plugin sense: not DONE and not CANCELLED.
    pub fn is_open(self) -> bool {
        !matches!(self, Self::Done | Self::Cancelled)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Done => "done",
            Self::InProgress => "in_progress",
            Self::Cancelled => "cancelled",
            Self::Other(_) => "other",
        }
    }
}

/// Declaration order is sort order: highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// 🔺
    Highest,
    /// ⏫
    High,
    /// 🔼
    Medium,
    /// 🔽
    Low,
    /// ⏬
    Lowest,
}

impl Priority {
    /// Sort rank where a task with no priority sits between Medium and Low
    /// (the Tasks plugin's "normal"): 0 highest .. 5 lowest, 3 none.
    pub fn rank(p: Option<Priority>) -> i64 {
        match p {
            Some(Priority::Highest) => 0,
            Some(Priority::High) => 1,
            Some(Priority::Medium) => 2,
            None => 3,
            Some(Priority::Low) => 4,
            Some(Priority::Lowest) => 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub state: TaskState,
    /// The checkbox character as written.
    pub symbol: char,
    /// Text with the recognised date, priority and recurrence markers removed.
    pub description: String,
    pub due: Option<NaiveDate>,
    pub scheduled: Option<NaiveDate>,
    pub start: Option<NaiveDate>,
    pub done: Option<NaiveDate>,
    pub cancelled: Option<NaiveDate>,
    pub created: Option<NaiveDate>,
    pub priority: Option<Priority>,
    /// Text after the 🔁 marker, if any.
    pub recurrence: Option<String>,
    /// 1-based source line.
    pub line: usize,
    /// Byte offset of the line start in the source.
    pub offset: usize,
}

/// Parses one line as a task. Accepts list markers `-`, `*`, `+`, `1.`, `1)`,
/// indentation and blockquote/callout prefixes.
pub fn parse_task_line(text: &str, line: usize, offset: usize) -> Option<Task> {
    let mut s = text.trim_start();
    while let Some(r) = s.strip_prefix('>') {
        s = r.trim_start();
    }
    let s = match s.as_bytes().first()? {
        b'-' | b'*' | b'+' => &s[1..],
        b'0'..=b'9' => {
            let digits = s.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &s[digits..];
            rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?
        }
        _ => return None,
    };
    let s = s.strip_prefix(' ')?.trim_start_matches(' ');
    let s = s.strip_prefix('[')?;
    let mut ch = s.chars();
    let symbol = ch.next()?;
    let s = ch.as_str().strip_prefix(']')?;
    if !s.is_empty() && !s.starts_with(' ') {
        return None;
    }
    let mut t = Task {
        state: TaskState::from_symbol(symbol),
        symbol,
        description: String::new(),
        due: None,
        scheduled: None,
        start: None,
        done: None,
        cancelled: None,
        created: None,
        priority: None,
        recurrence: None,
        line,
        offset,
    };
    parse_body(s.trim(), &mut t);
    Some(t)
}

fn marker_priority(c: char) -> Option<Priority> {
    match c {
        '🔺' => Some(Priority::Highest),
        '⏫' => Some(Priority::High),
        '🔼' => Some(Priority::Medium),
        '🔽' => Some(Priority::Low),
        '⏬' => Some(Priority::Lowest),
        _ => None,
    }
}

fn is_marker(c: char) -> bool {
    matches!(c, '📅' | '⏳' | '🛫' | '✅' | '❌' | '➕' | '🔁') || marker_priority(c).is_some()
}

const VS16: char = '\u{FE0F}';

fn parse_body(body: &str, t: &mut Task) {
    let mut desc = String::new();
    let mut it = body.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !is_marker(c) {
            desc.push(c);
            continue;
        }
        let mut rest = &body[i + c.len_utf8()..];
        rest = rest.strip_prefix(VS16).unwrap_or(rest);
        if let Some(p) = marker_priority(c) {
            t.priority = Some(p);
            skip_to(&mut it, body, body.len() - rest.len());
            continue;
        }
        if c == '🔁' {
            let end = rest
                .char_indices()
                .find(|(_, x)| is_marker(*x))
                .map_or(rest.len(), |(j, _)| j);
            t.recurrence = Some(rest[..end].trim().to_string());
            skip_to(&mut it, body, body.len() - rest.len() + end);
            continue;
        }
        let trimmed = rest.trim_start();
        let date = trimmed.get(..10).and_then(parse_date);
        match date {
            Some(d) => {
                let slot = match c {
                    '📅' => &mut t.due,
                    '⏳' => &mut t.scheduled,
                    '🛫' => &mut t.start,
                    '✅' => &mut t.done,
                    '❌' => &mut t.cancelled,
                    _ => &mut t.created,
                };
                *slot = Some(d);
                skip_to(&mut it, body, body.len() - trimmed.len() + 10);
            }
            None => desc.push(c),
        }
    }
    t.description = desc.split_whitespace().collect::<Vec<_>>().join(" ");
}

fn skip_to(it: &mut std::iter::Peekable<std::str::CharIndices<'_>>, _body: &str, to: usize) {
    while it.peek().is_some_and(|(j, _)| *j < to) {
        it.next();
    }
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    let shape = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if shape {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Option<NaiveDate> {
        parse_date(s)
    }

    #[test]
    fn full_line() {
        let t = parse_task_line(
            "  - [x] Review authz ⏫ 📅 2025-02-07 ⏳ 2025-02-01 ✅ 2025-02-06 #sec",
            7,
            0,
        )
        .unwrap();
        assert_eq!(t.state, TaskState::Done);
        assert_eq!(t.priority, Some(Priority::High));
        assert_eq!(t.due, d("2025-02-07"));
        assert_eq!(t.scheduled, d("2025-02-01"));
        assert_eq!(t.done, d("2025-02-06"));
        assert_eq!(t.description, "Review authz #sec");
        assert_eq!(t.line, 7);
    }

    #[test]
    fn states_and_prefixes() {
        for (l, s) in [
            ("- [ ] a", TaskState::Todo),
            ("* [/] a", TaskState::InProgress),
            ("1. [-] a", TaskState::Cancelled),
            ("> - [X] a", TaskState::Done),
            ("- [?] a", TaskState::Other('?')),
        ] {
            assert_eq!(parse_task_line(l, 1, 0).unwrap().state, s, "{l}");
        }
        for l in ["- [] a", "- [xx] a", "-[ ] a", "text [ ] a", "- [ ]a"] {
            assert!(parse_task_line(l, 1, 0).is_none(), "{l}");
        }
        assert!(TaskState::Other('?').is_open());
        assert!(!TaskState::Cancelled.is_open());
    }

    #[test]
    fn bad_dates_stay_in_text_and_variation_selector_works() {
        let t = parse_task_line("- [ ] a 📅 2026-13-40 b", 1, 0).unwrap();
        assert_eq!(t.due, None);
        assert!(t.description.contains("2026-13-40"));
        let t = parse_task_line("- [ ] a 📅\u{FE0F} 2026-01-02 🔁 every week 🔽", 1, 0).unwrap();
        assert_eq!(t.due, d("2026-01-02"));
        assert_eq!(t.recurrence.as_deref(), Some("every week"));
        assert_eq!(t.priority, Some(Priority::Low));
    }
}
