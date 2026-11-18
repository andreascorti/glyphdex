//! Smart completion, the pure half (ADR 0010): where in the text a completion
//! applies ([`context_at`]), what accepting a candidate does to the text
//! ([`apply`]), and the candidates that need no dex ([`date_candidates`],
//! [`CALLOUT_TYPES`], [`FENCE_LANGS`]). Both editors share it; the app adds
//! the candidates that come from the dex and ranks them.
//!
//! Nothing triggers inside fenced code, inline code or an escaped `\[[`,
//! except the language after the opening fence itself.

use std::ops::Range;

use chrono::{Datelike as _, Duration, NaiveDate, Weekday};

/// What is being completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// `[[query`: a note.
    Wikilink,
    /// `[[Note#query`: a heading of `note` (empty: the current note).
    Heading { note: String },
    /// `![[query`: a file to embed.
    Embed,
    /// `[text](query`: a link or image destination.
    MdLink,
    /// `#query` in prose.
    Tag,
    /// `> [!query`: a callout type.
    Callout,
    /// ```` ```query ````: the language of a fenced block.
    FenceLang,
    /// A date after a task emoji.
    Date,
    /// `due`, `scheduled` or `start` typed on a task line: a date, inserted
    /// with its emoji (`📅 2026-11-20`), so no emoji has to be typed.
    DateKeyword { emoji: char },
    /// An item of the frontmatter `tags:` list.
    FrontmatterTag,
}

/// Where a completion applies: replace `range` (the typed query, up to the
/// caret) with a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub kind: Kind,
    pub range: Range<usize>,
    pub query: String,
}

/// The change accepting a candidate makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub replacement: String,
    /// The caret, as an offset in the new text.
    pub caret_after: usize,
}

/// The longest query that still counts (a longer `[[` is not a link).
const MAX_QUERY: usize = 120;

/// The task emoji that take a date.
pub const DATE_EMOJI: [char; 5] = ['📅', '⏳', '🛫', '✅', '➕'];

fn line_bounds(text: &str, at: usize) -> (usize, usize) {
    let s = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let e = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (s, e)
}

/// Where the front matter ends (the offset of its closing line), if the text
/// starts with one.
fn frontmatter_end(text: &str) -> Option<usize> {
    let first = text.lines().next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut at = first.len() + 1;
    for l in text[at.min(text.len())..].split_inclusive('\n') {
        if matches!(l.trim_end(), "---" | "...") {
            return Some(at);
        }
        at += l.len();
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    Prose,
    Frontmatter,
    /// Inside an open fenced block (the fence line itself is not).
    Fence,
}

/// The zone of the start of line `line_start`.
fn zone_at(text: &str, line_start: usize) -> Zone {
    if let Some(end) = frontmatter_end(text)
        && line_start < end
        && line_start > 0
    {
        return Zone::Frontmatter;
    }
    let mut open: Option<(char, usize)> = None;
    let mut at = 0;
    for l in text[..line_start].split_inclusive('\n') {
        let line = l.trim_end_matches(['\n', '\r']);
        let t = line.trim_start_matches(' ');
        if line.len() - t.len() <= 3
            && let Some(c) = t.chars().next().filter(|c| *c == '`' || *c == '~')
        {
            let n = t.chars().take_while(|x| *x == c).count();
            if n >= 3 {
                match open {
                    None => open = Some((c, n)),
                    Some((oc, on))
                        if oc == c && n >= on && t[n * c.len_utf8()..].trim().is_empty() =>
                    {
                        open = None;
                    }
                    _ => {}
                }
            }
        }
        at += l.len();
    }
    let _ = at;
    if open.is_some() {
        Zone::Fence
    } else {
        Zone::Prose
    }
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

fn in_inline_code(before: &str) -> bool {
    before.matches('`').count() % 2 == 1
}

/// The completion context at `caret`, if there is one.
pub fn context_at(text: &str, caret: usize) -> Option<Context> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let (ls, _) = line_bounds(text, caret);
    let before = text[ls..caret].trim_end_matches('\r');
    let zone = zone_at(text, ls);
    match zone {
        Zone::Fence => return None,
        Zone::Frontmatter => return frontmatter_tag(text, ls, caret),
        Zone::Prose => {}
    }
    // The language after an opening fence.
    if let Some(c) = fence_lang(before, ls) {
        return Some(c);
    }
    if in_inline_code(before) {
        return None;
    }
    if let Some(c) = wikilink(before, ls) {
        return Some(c);
    }
    if let Some(c) = md_link(before, ls) {
        return Some(c);
    }
    if let Some(c) = callout(before, ls) {
        return Some(c);
    }
    if let Some(c) = date(text, before, ls, caret) {
        return Some(c);
    }
    if let Some(c) = date_keyword(before, ls) {
        return Some(c);
    }
    tag(before, ls)
}

fn fence_lang(before: &str, ls: usize) -> Option<Context> {
    let t = before.trim_start_matches(' ');
    if before.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let q = &t[n * c.len_utf8()..];
    if !q
        .chars()
        .all(|x| x.is_alphanumeric() || matches!(x, '_' | '+' | '#' | '-'))
    {
        return None;
    }
    let start = ls + before.len() - q.len();
    Some(Context {
        kind: Kind::FenceLang,
        range: start..start + q.len(),
        query: q.to_string(),
    })
}

fn wikilink(before: &str, ls: usize) -> Option<Context> {
    let open = before.rfind("[[")?;
    let rest = &before[open + 2..];
    if before[open..].contains("]]") || rest.contains([']', '|', '[']) || rest.len() > MAX_QUERY {
        return None;
    }
    // `\[[` is escaped.
    if before[..open].ends_with('\\') {
        return None;
    }
    let embed = before[..open].ends_with('!');
    if let Some(h) = rest.find('#') {
        let note = rest[..h].trim().to_string();
        let q = &rest[h + 1..];
        if q.starts_with('^') || q.contains('#') {
            return None;
        }
        let start = ls + open + 2 + h + 1;
        return Some(Context {
            kind: Kind::Heading { note },
            range: start..start + q.len(),
            query: q.to_string(),
        });
    }
    let start = ls + open + 2;
    Some(Context {
        kind: if embed { Kind::Embed } else { Kind::Wikilink },
        range: start..start + rest.len(),
        query: rest.to_string(),
    })
}

fn md_link(before: &str, ls: usize) -> Option<Context> {
    let open = before.rfind("](")?;
    let rest = &before[open + 2..];
    if rest.contains([')', ']']) || rest.len() > MAX_QUERY {
        return None;
    }
    // A link needs its `[` earlier on the line; web addresses are not
    // completed.
    if !before[..open].contains('[') || before[..open].ends_with('\\') {
        return None;
    }
    let q = rest.strip_prefix('<').unwrap_or(rest);
    if q.contains("://") || q.starts_with("mailto:") || q.starts_with('#') {
        return None;
    }
    let start = ls + open + 2;
    Some(Context {
        kind: Kind::MdLink,
        range: start..start + rest.len(),
        query: q.to_string(),
    })
}

fn callout(before: &str, ls: usize) -> Option<Context> {
    let t = before.trim_start_matches(' ');
    if before.len() - t.len() > 3 {
        return None;
    }
    let mut p = 0;
    let mut quotes = 0;
    loop {
        let r = t[p..].trim_start_matches(' ');
        if !r.starts_with('>') {
            break;
        }
        p = t.len() - r.len() + 1;
        quotes += 1;
    }
    if quotes == 0 {
        return None;
    }
    let rest = t[p..].trim_start_matches(' ').strip_prefix("[!")?;
    if !rest.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return None;
    }
    let start = ls + before.len() - rest.len();
    Some(Context {
        kind: Kind::Callout,
        range: start..start + rest.len(),
        query: rest.to_string(),
    })
}

/// A task line: optional quote markers, a list marker, a box.
fn is_task_line(before: &str) -> bool {
    let mut t = before.trim_start();
    while let Some(r) = t.strip_prefix('>') {
        t = r.trim_start();
    }
    let t = if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        r
    } else {
        let d = t.chars().take_while(char::is_ascii_digit).count();
        match t[d..].strip_prefix(['.', ')']) {
            Some(r) if d > 0 => r,
            _ => return false,
        }
    };
    let t = t.trim_start();
    t.len() >= 3 && t.starts_with('[') && t.as_bytes()[2] == b']'
}

fn date(text: &str, before: &str, ls: usize, caret: usize) -> Option<Context> {
    if !is_task_line(before) {
        return None;
    }
    // `<emoji> <digits and dashes>` up to the caret.
    let q_start = before
        .rfind(|c: char| !(c.is_ascii_digit() || c == '-'))
        .map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
    let typed = &before[q_start..];
    let head = before[..q_start]
        .strip_suffix(' ')
        .unwrap_or(&before[..q_start]);
    let emoji = head.chars().next_back()?;
    // The emoji may be followed by a variation selector.
    let emoji = if emoji == '\u{fe0f}' {
        head[..head.len() - emoji.len_utf8()].chars().next_back()?
    } else {
        emoji
    };
    if !DATE_EMOJI.contains(&emoji) {
        return None;
    }
    // The range covers the space after the emoji (if any), the typed date and
    // the date characters right after the caret.
    let after: usize = text[caret..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .map(char::len_utf8)
        .sum();
    let start = ls
        + if before[..q_start].ends_with(' ') {
            q_start - 1
        } else {
            q_start
        };
    Some(Context {
        kind: Kind::Date,
        range: start..caret + after,
        query: typed.to_string(),
    })
}

/// The words that ask for a date on a task line, and the emoji they become.
pub const DATE_KEYWORDS: [(&str, char); 3] = [("due", '📅'), ("scheduled", '⏳'), ("start", '🛫')];

/// `due` (or the start of `scheduled`, `start`: three letters at least) typed
/// as a word after the task's checkbox.
fn date_keyword(before: &str, ls: usize) -> Option<Context> {
    if !is_task_line(before) {
        return None;
    }
    let word_start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphabetic())
        .last()
        .map(|(i, _)| i)?;
    // A word of its own: `overdue` is not `due`.
    if !before[..word_start].ends_with(' ') {
        return None;
    }
    let word = before[word_start..].to_ascii_lowercase();
    if word.len() < 3 {
        return None;
    }
    let (_, emoji) = DATE_KEYWORDS.iter().find(|(k, _)| k.starts_with(&word))?;
    Some(Context {
        kind: Kind::DateKeyword { emoji: *emoji },
        range: ls + word_start..ls + before.len(),
        query: String::new(),
    })
}

fn tag(before: &str, ls: usize) -> Option<Context> {
    let word_start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_tag_char(*c))
        .last()
        .map_or(before.len(), |(i, _)| i);
    let hash = word_start.checked_sub(1)?;
    if before.as_bytes()[hash] != b'#' {
        return None;
    }
    if before[..hash].ends_with("](") {
        return None;
    }
    let prev = before[..hash].chars().next_back();
    if prev.is_some_and(|c| !(c.is_whitespace() || c == '(' || c == '"')) {
        return None;
    }
    let q = &before[word_start..];
    // A letter first: `#1` is an issue number, `# ` a heading.
    if !q.chars().next().is_some_and(char::is_alphabetic) {
        return None;
    }
    Some(Context {
        kind: Kind::Tag,
        range: ls + word_start..ls + before.len(),
        query: q.to_string(),
    })
}

/// The item being typed in the front matter `tags:` list.
fn frontmatter_tag(text: &str, ls: usize, caret: usize) -> Option<Context> {
    let before = text[ls..caret].trim_end_matches('\r');
    let item_of = |s: &str| -> (usize, String) {
        let t = s.trim_start_matches(' ');
        // A typed `#` is replaced too: the front matter lists tags without it.
        let t2 = t.strip_prefix('#').unwrap_or(t);
        (s.len() - t.len(), t2.to_string())
    };
    // `tags: [a, b` and `tags: a, b`.
    if let Some(rest) = before.strip_prefix("tags:") {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('[').unwrap_or(rest);
        let off = before.len() - rest.len();
        let (start_in_rest, item) = match rest.rfind(',') {
            Some(i) => {
                let (o, it) = item_of(&rest[i + 1..]);
                (i + 1 + o, it)
            }
            None => item_of(rest),
        };
        if item.contains(['"', '\'', ']', ':']) {
            return None;
        }
        let start = ls + off + start_in_rest;
        return Some(Context {
            kind: Kind::FrontmatterTag,
            range: start..ls + before.len(),
            query: item,
        });
    }
    // `  - item` under `tags:`.
    let t = before.trim_start_matches(' ');
    let rest = t.strip_prefix("- ")?;
    let prev_key = text[..ls]
        .lines()
        .rev()
        .find(|l| !l.trim_start().starts_with("- ") && !l.trim().is_empty())?;
    if prev_key.trim_end() != "tags:" {
        return None;
    }
    let (o, item) = item_of(rest);
    if item.contains(['"', '\'', ':']) {
        return None;
    }
    let start = ls + (before.len() - rest.len()) + o;
    Some(Context {
        kind: Kind::FrontmatterTag,
        range: start..ls + before.len(),
        query: item,
    })
}

/// What accepting `candidate` for `ctx` does to `text` (the context was
/// computed on this text, caret at `ctx.range.end` or before the date
/// characters it also replaces).
pub fn apply(text: &str, ctx: &Context, candidate: &str) -> Edit {
    let caret = ctx.range.end.min(text.len());
    let after = &text[caret..];
    let mut range = ctx.range.clone();
    let mut rep = candidate.to_string();
    match &ctx.kind {
        Kind::Wikilink | Kind::Embed | Kind::Heading { .. } => {
            if after.starts_with("]]") {
                range.end = caret + 2;
                rep.push_str("]]");
            } else if after.starts_with(['|', '#']) {
                // The alias or heading that follows stays.
            } else {
                rep.push_str("]]");
            }
        }
        Kind::MdLink => {
            // The query may start with `<`: that bracket is re-written.
            let wrapped = candidate.contains(' ') || text[ctx.range.clone()].starts_with('<');
            if wrapped && candidate.contains(' ') {
                rep = format!("<{candidate}>");
            }
            if after.starts_with('>') && wrapped {
                range.end = caret + 1;
            }
            if after.starts_with(')') {
                range.end = range.end.max(caret);
            } else {
                rep.push(')');
            }
        }
        Kind::Callout => {
            if after.starts_with(']') {
                range.end = caret + 1;
            }
            rep.push(']');
        }
        Kind::Date => {
            rep = format!(" {candidate}");
        }
        Kind::DateKeyword { emoji } => {
            rep = format!("{emoji} {candidate}");
        }
        Kind::Tag | Kind::FenceLang | Kind::FrontmatterTag => {}
    }
    let caret_after = range.start + rep.len();
    // After `]]` or `)` that were already there, the caret goes past them.
    let caret_after = match &ctx.kind {
        Kind::MdLink if after.starts_with(')') && range.end == caret => caret_after + 1,
        _ => caret_after,
    };
    Edit {
        range,
        replacement: rep,
        caret_after,
    }
}

/// The headings of a note, as the text a `[[Note#` link takes: no `#`
/// markers, no trailing `#`s, none of the characters a link cannot hold.
/// Front matter and fenced code are skipped.
pub fn headings(text: &str) -> Vec<String> {
    let fm_end = frontmatter_end(text).unwrap_or(0);
    let mut out = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        let start = at;
        at += l.len();
        if start < fm_end {
            continue;
        }
        let line = l.trim_end_matches(['\n', '\r']);
        let t = line.trim_start_matches(' ');
        if line.len() - t.len() <= 3
            && let Some(c) = t.chars().next().filter(|c| *c == '`' || *c == '~')
        {
            let n = t.chars().take_while(|x| *x == c).count();
            if n >= 3 {
                match open {
                    None => open = Some((c, n)),
                    Some((oc, on)) if oc == c && n >= on => open = None,
                    _ => {}
                }
                continue;
            }
        }
        if open.is_some() || line.len() - t.len() > 3 {
            continue;
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let rest = &t[hashes..];
        if !rest.starts_with([' ', '\t']) {
            continue;
        }
        let h = rest.trim().trim_end_matches('#').trim_end();
        let h: String = h
            .chars()
            .map(|c| {
                if matches!(c, '[' | ']' | '|' | '#' | '^') {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !h.is_empty() {
            out.push(h);
        }
    }
    out
}

// ----- candidates that need no dex -------------------------------------------

/// Callout types with the aliases Obsidian knows: (type, what it is).
pub const CALLOUT_TYPES: [(&str, &str); 24] = [
    ("note", "Note"),
    ("abstract", "Abstract"),
    ("summary", "alias of abstract"),
    ("tldr", "alias of abstract"),
    ("info", "Info"),
    ("todo", "Todo"),
    ("tip", "Tip"),
    ("hint", "alias of tip"),
    ("important", "alias of tip"),
    ("success", "Success"),
    ("check", "alias of success"),
    ("done", "alias of success"),
    ("question", "Question"),
    ("help", "alias of question"),
    ("faq", "alias of question"),
    ("warning", "Warning"),
    ("caution", "alias of warning"),
    ("attention", "alias of warning"),
    ("failure", "Failure"),
    ("danger", "Danger"),
    ("error", "alias of danger"),
    ("bug", "Bug"),
    ("example", "Example"),
    ("quote", "Quote"),
];

/// Languages of fenced code: the ones the highlighter knows, then common ones.
pub const FENCE_LANGS: [&str; 30] = [
    "rust",
    "ts",
    "typescript",
    "js",
    "javascript",
    "json",
    "yaml",
    "toml",
    "bash",
    "sh",
    "python",
    "html",
    "css",
    "sql",
    "md",
    "mermaid",
    "text",
    "diff",
    "tsx",
    "jsx",
    "kotlin",
    "swift",
    "go",
    "java",
    "c",
    "cpp",
    "xml",
    "scss",
    "ini",
    "dockerfile",
];

/// One date offered after a task emoji.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateCandidate {
    pub label: &'static str,
    pub iso: String,
    pub weekday: &'static str,
}

fn weekday_name(d: NaiveDate) -> &'static str {
    match d.weekday() {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

/// Today, Tomorrow, Next Monday, In a week, In a month, filtered by the digits
/// typed (`20`, `2026-1`, `1118`).
pub fn date_candidates(today: NaiveDate, query: &str) -> Vec<DateCandidate> {
    let days_to_monday = (8 - today.weekday().number_from_monday()) as i64;
    let next_month = {
        let (y, m) = if today.month() == 12 {
            (today.year() + 1, 1)
        } else {
            (today.year(), today.month() + 1)
        };
        // Same day next month, clamped to its length.
        (1..=today.day())
            .rev()
            .find_map(|d| NaiveDate::from_ymd_opt(y, m, d))
            .unwrap_or(today + Duration::days(30))
    };
    let all = [
        ("Today", today),
        ("Tomorrow", today + Duration::days(1)),
        ("Next Monday", today + Duration::days(days_to_monday)),
        ("In a week", today + Duration::days(7)),
        ("In a month", next_month),
    ];
    let digits: String = query.chars().filter(char::is_ascii_digit).collect();
    all.into_iter()
        .map(|(label, d)| DateCandidate {
            label,
            iso: d.format("%Y-%m-%d").to_string(),
            weekday: weekday_name(d),
        })
        .filter(|c| {
            digits.is_empty()
                || c.iso.starts_with(query)
                || c.iso.replace('-', "").starts_with(&digits)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// `|` marks the caret.
    fn ctx(s: &str) -> Option<Context> {
        let at = s.find('|').expect("caret");
        let text = s.replacen('|', "", 1);
        context_at(&text, at)
    }

    fn show(s: &str) -> String {
        match ctx(s) {
            None => "none".into(),
            Some(c) => {
                let mut k = format!("{:?}", c.kind);
                write!(k, " q={:?}", c.query).unwrap();
                k
            }
        }
    }

    #[test]
    fn triggers() {
        let cases: &[(&str, &str)] = &[
            ("[[|", r#"Wikilink q="""#),
            ("see [[proj|", r#"Wikilink q="proj""#),
            ("see [[my pro|", r#"Wikilink q="my pro""#),
            ("[[a/b c|", r#"Wikilink q="a/b c""#),
            ("![[|", r#"Embed q="""#),
            ("![[im|", r#"Embed q="im""#),
            ("[[Note#|", r#"Heading { note: "Note" } q="""#),
            ("[[Note#Hea|", r#"Heading { note: "Note" } q="Hea""#),
            ("[[#Sec|", r#"Heading { note: "" } q="Sec""#),
            ("[[A b#x|", r#"Heading { note: "A b" } q="x""#),
            ("![[x.png|", r#"Embed q="x.png""#),
            ("[text](|", r#"MdLink q="""#),
            ("[text](notes/a|", r#"MdLink q="notes/a""#),
            ("![alt](img|", r#"MdLink q="img""#),
            ("[t](<with sp|", r#"MdLink q="with sp""#),
            ("#ta|", r#"Tag q="ta""#),
            ("some #proj/su|", r#"Tag q="proj/su""#),
            ("(#tag|", r#"Tag q="tag""#),
            ("- [ ] task #wo|", r#"Tag q="wo""#),
            ("> [!|", r#"Callout q="""#),
            ("> [!wa|", r#"Callout q="wa""#),
            (">> [!tip|", r#"Callout q="tip""#),
            ("```|", r#"FenceLang q="""#),
            ("```ru|", r#"FenceLang q="ru""#),
            ("~~~py|", r#"FenceLang q="py""#),
            ("  ```ts|", r#"FenceLang q="ts""#),
            ("- [ ] t 📅|", r#"Date q="""#),
            ("- [ ] t 📅 |", r#"Date q="""#),
            ("- [ ] t 📅 20|", r#"Date q="20""#),
            ("- [ ] t ⏳ 2026-1|", r#"Date q="2026-1""#),
            ("* [x] t ✅|", r#"Date q="""#),
            ("1. [ ] t 🛫 |", r#"Date q="""#),
            ("> - [ ] t ➕|", r#"Date q="""#),
            ("---\ntags:\n  - pr|\n---\nbody", r#"FrontmatterTag q="pr""#),
            ("---\ntags:\n  - |\n---\n", r#"FrontmatterTag q="""#),
            ("---\ntags: [a, b|\n---\n", r#"FrontmatterTag q="b""#),
            ("---\ntags: [a, |\n---\n", r#"FrontmatterTag q="""#),
            ("---\ntags: x|\n---\n", r#"FrontmatterTag q="x""#),
            (
                "---\ntitle: T\ntags:\n  - a\n  - b|\n---\n",
                r#"FrontmatterTag q="b""#,
            ),
        ];
        for (input, want) in cases {
            assert_eq!(&show(input), want, "{input:?}");
        }
    }

    #[test]
    fn non_triggers() {
        let none = [
            // Already closed, aliases, escaped.
            "[[a]]|",
            "[[a]] and |",
            "[[a]b|",
            "\\[[a|",
            "[[a#^blk|",
            "[[a#b#c|",
            // Code.
            "`[[a|",
            "text `x` and `[[a|",
            "```\n[[a|\n```",
            "```rust\n#ta|\n```",
            "~~~\n> [!no|\n~~~",
            "```\ncode\n```|",
            // Not tags.
            "# Heading|",
            "## Head|",
            "#|",
            "# |",
            "http://x.y/#frag|",
            "word#tag|",
            "#123|",
            "see #1|",
            // Not links.
            "[a](https://exa|",
            "[a](mailto:x|",
            "(no bracket](x|",
            "[a](#head|",
            "[a](b)|",
            // Not callouts.
            "> quote|",
            "> [ ] box|",
            "[!note|",
            "    > [!note|",
            // Dates only on tasks, only after the emoji.
            "plain 📅|",
            "- not task 📅 |",
            "- [ ] task |",
            "- [ ] t 🔥 |",
            "- [ ] t 📅 x|",
            // Fences: closing line, deeper indent, text before.
            "text ```|",
            "    ```py|",
            // Front matter is not prose.
            "---\ntitle: [[a|\n---\n",
            "---\ntitle: #ta|\n---\n",
            "---\nkey:\n  - x|\n---\n",
        ];
        for s in none {
            assert_eq!(show(s), "none", "{s:?}");
        }
    }

    #[test]
    fn a_hash_in_a_link_destination_is_not_a_tag() {
        let t = "[a](b#tag";
        let c = context_at(t, t.len()).unwrap();
        assert_eq!(c.kind, Kind::MdLink);
    }

    #[test]
    fn the_alias_zone_of_a_link_is_free_text() {
        let t = "[[a|b";
        assert!(context_at(t, t.len()).is_none());
        let t = "[[a|";
        assert!(context_at(t, t.len()).is_none());
        // The caret before the pipe still completes the note part.
        assert!(context_at("[[a|b]]", 3).is_some());
    }

    #[test]
    fn date_words_on_a_task_line_offer_a_date_with_its_emoji() {
        let k = |s: &str| ctx(s).map(|c| c.kind);
        assert_eq!(
            k("- [ ] call Anna due|"),
            Some(Kind::DateKeyword { emoji: '📅' })
        );
        assert_eq!(
            k("- [ ] call Anna Due|"),
            Some(Kind::DateKeyword { emoji: '📅' })
        );
        assert_eq!(
            k("- [ ] call Anna sch|"),
            Some(Kind::DateKeyword { emoji: '⏳' })
        );
        assert_eq!(
            k("- [ ] call Anna sta|"),
            Some(Kind::DateKeyword { emoji: '🛫' })
        );
        assert_eq!(
            k("  - [x] nested due|"),
            Some(Kind::DateKeyword { emoji: '📅' })
        );
        // Not on a plain line, not mid word, not too short, not another word.
        assert_eq!(k("call Anna due|"), None);
        assert_eq!(k("- [ ] call Anna du|"), None);
        assert_eq!(k("- [ ] overdue|"), None);
        assert_eq!(k("- [ ] call Anna dues|"), None);
        assert_eq!(k("- [ ] call stats|"), None);
        assert_eq!(
            accept("- [ ] call Anna due|", "2026-11-20"),
            "- [ ] call Anna 📅 2026-11-20|"
        );
        assert_eq!(
            accept("- [ ] report sched| ⏫", "2026-11-21"),
            "- [ ] report ⏳ 2026-11-21| ⏫"
        );
    }

    #[test]
    fn multibyte_text_before_the_caret_and_crlf() {
        // `é` and emoji before the query: offsets are bytes, ranges stay on boundaries.
        let t = "é 👍 [[pro";
        let c = context_at(t, t.len()).unwrap();
        assert_eq!(&t[c.range.clone()], "pro");
        let t = "line one\r\n[[né";
        let c = context_at(t, t.len()).unwrap();
        assert_eq!((&c.kind, c.query.as_str()), (&Kind::Wikilink, "né"));
        let t = "- [ ] ünï 📅 20\r\nnext";
        let at = t.find("20").unwrap() + 2;
        let c = context_at(t, at).unwrap();
        assert_eq!(c.kind, Kind::Date);
        // A caret inside a character is never a context.
        assert!(context_at("[[é", 3).is_none());
        // CRLF: the carriage return is not part of the query.
        let t = "[[a\r\n";
        let c = context_at(t, 3).unwrap();
        assert_eq!(c.query, "a");
    }

    fn accept(s: &str, cand: &str) -> String {
        let at = s.find('|').unwrap();
        let text = s.replacen('|', "", 1);
        let c = context_at(&text, at).unwrap_or_else(|| panic!("context in {s:?}"));
        let e = apply(&text, &c, cand);
        let mut out = text.clone();
        out.replace_range(e.range.clone(), &e.replacement);
        out.insert(e.caret_after, '|');
        out
    }

    #[test]
    fn apply_closes_links_and_dedupes_existing_brackets() {
        let cases: &[(&str, &str, &str)] = &[
            ("[[pro|", "Project plan", "[[Project plan]]|"),
            ("a [[pro| b", "Project plan", "a [[Project plan]]| b"),
            // Already closed: do not double the brackets.
            ("[[pro|]]", "Project plan", "[[Project plan]]|"),
            ("[[pro|]] tail", "Project plan", "[[Project plan]]| tail"),
            // Alias or heading after the caret stays.
            ("[[pro|]]x", "Plan", "[[Plan]]|x"),
            // Folder path for ambiguous titles.
            ("[[pl|", "Work/Plan", "[[Work/Plan]]|"),
            // Headings.
            ("[[Note#he|", "Heading one", "[[Note#Heading one]]|"),
            ("[[Note#|]]", "H", "[[Note#H]]|"),
            ("[[#he|", "Top", "[[#Top]]|"),
            // Embeds.
            ("![[im|", "shot.png", "![[shot.png]]|"),
            ("![[im|]]", "shot.png", "![[shot.png]]|"),
            // Markdown links.
            ("[t](no|", "notes/a.md", "[t](notes/a.md)|"),
            ("[t](no|)", "notes/a.md", "[t](notes/a.md)|"),
            ("[t](no|", "with space.md", "[t](<with space.md>)|"),
            ("[t](<wi|", "with space.md", "[t](<with space.md>)|"),
            ("[t](<wi|>", "with space.md", "[t](<with space.md>)|"),
            ("![i](im|", "a b.png", "![i](<a b.png>)|"),
            // Tags, callouts, fences.
            ("x #pr|", "project/alpha", "x #project/alpha|"),
            ("x #pr| y", "project", "x #project| y"),
            ("> [!wa|", "warning", "> [!warning]|"),
            ("> [!wa|]", "warning", "> [!warning]|"),
            ("> [!wa|] Title", "warning", "> [!warning]| Title"),
            ("```ru|", "rust", "```rust|"),
            // Dates.
            ("- [ ] t 📅|", "2026-11-18", "- [ ] t 📅 2026-11-18|"),
            ("- [ ] t 📅 |", "2026-11-18", "- [ ] t 📅 2026-11-18|"),
            ("- [ ] t 📅 20|", "2026-11-18", "- [ ] t 📅 2026-11-18|"),
            (
                "- [ ] t 📅 2026-|11-01 x",
                "2026-11-18",
                "- [ ] t 📅 2026-11-18| x",
            ),
            // Front matter.
            (
                "---\ntags:\n  - pr|\n---\n",
                "project",
                "---\ntags:\n  - project|\n---\n",
            ),
            (
                "---\ntags: [a, b|\n---\n",
                "beta",
                "---\ntags: [a, beta|\n---\n",
            ),
            (
                "---\ntags:\n  - #pr|\n---\n",
                "project",
                "---\ntags:\n  - project|\n---\n",
            ),
        ];
        for (input, cand, want) in cases {
            assert_eq!(accept(input, cand), *want, "{input:?} <- {cand}");
        }
    }

    #[test]
    fn apply_with_an_alias_after_the_caret_keeps_it() {
        let text = "[[pro|alias]]";
        let c = context_at(text, 5).unwrap();
        let e = apply(text, &c, "Plan");
        let mut out = text.to_string();
        out.replace_range(e.range.clone(), &e.replacement);
        assert_eq!(out, "[[Plan|alias]]");
        assert_eq!(e.caret_after, "[[Plan".len());
        let text = "[[pro#Head]]";
        let c = context_at(text, 5).unwrap();
        let e = apply(text, &c, "Plan");
        let mut out = text.to_string();
        out.replace_range(e.range.clone(), &e.replacement);
        assert_eq!(out, "[[Plan#Head]]");
    }

    #[test]
    fn apply_in_multibyte_text_keeps_the_caret_on_a_boundary() {
        let text = "é👍 [[pé";
        let c = context_at(text, text.len()).unwrap();
        let e = apply(text, &c, "Pé 👍");
        let mut out = text.to_string();
        out.replace_range(e.range.clone(), &e.replacement);
        assert_eq!(out, "é👍 [[Pé 👍]]");
        assert!(out.is_char_boundary(e.caret_after));
        assert_eq!(e.caret_after, out.len());
    }

    #[test]
    fn dates_with_an_injected_today() {
        // Tuesday 2026-11-17.
        let today = NaiveDate::from_ymd_opt(2026, 11, 17).unwrap();
        let all = date_candidates(today, "");
        let v: Vec<(&str, &str, &str)> = all
            .iter()
            .map(|c| (c.label, c.iso.as_str(), c.weekday))
            .collect();
        assert_eq!(
            v,
            [
                ("Today", "2026-11-17", "Tuesday"),
                ("Tomorrow", "2026-11-18", "Wednesday"),
                ("Next Monday", "2026-11-23", "Monday"),
                ("In a week", "2026-11-24", "Tuesday"),
                ("In a month", "2026-12-17", "Thursday"),
            ]
        );
        // Typing digits filters, with or without dashes.
        let f = |q: &str| -> Vec<&'static str> {
            date_candidates(today, q)
                .into_iter()
                .map(|c| c.label)
                .collect()
        };
        assert_eq!(f("2026-11-1"), ["Today", "Tomorrow"]);
        assert_eq!(f("20261124"), ["In a week"]);
        assert_eq!(f("2026-12"), ["In a month"]);
        assert_eq!(f("1999"), Vec::<&str>::new());
        // On a Monday, "next Monday" is a week away; at the end of a month and a year.
        let mon = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        assert_eq!(date_candidates(mon, "")[2].iso, "2026-11-23");
        let end = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        assert_eq!(
            date_candidates(end, "")[4].iso,
            "2026-02-28",
            "clamped to the month"
        );
        let dec = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        assert_eq!(date_candidates(dec, "")[4].iso, "2027-01-15");
        let sun = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        assert_eq!(date_candidates(sun, "")[2].iso, "2026-11-23");
    }

    #[test]
    fn the_lists_have_what_the_highlighter_and_callouts_know() {
        for l in [
            "rust", "ts", "json", "yaml", "bash", "python", "html", "css", "sql", "md",
        ] {
            assert!(FENCE_LANGS.contains(&l), "{l}");
        }
        for l in [
            "mermaid", "text", "diff", "tsx", "jsx", "kotlin", "swift", "go", "java", "c", "cpp",
        ] {
            assert!(FENCE_LANGS.contains(&l), "{l}");
        }
        // Every callout type maps to a kind that is not the default Note,
        // except note itself and the unknown ones.
        for (name, _) in CALLOUT_TYPES {
            let k = crate::blocks::CalloutKind::from_name(name);
            assert!(
                k != crate::blocks::CalloutKind::Note || name == "note",
                "{name} is not a known callout type"
            );
        }
        assert_eq!(CALLOUT_TYPES.len(), 24);
    }

    #[test]
    fn headings_skip_code_frontmatter_and_unlinkable_characters() {
        let t = "---\n# not a heading\n---\n# One\ntext\n## Two ##\n```\n# code\n```\n### Three [x] | #y ^z\n#nospace\n    # indented code\n####### seven\n#\n";
        assert_eq!(headings(t), ["One", "Two", "Three x y z"]);
        assert!(headings("").is_empty());
    }

    /// The context search is linear in the text before the caret.
    #[test]
    fn a_big_note_is_fast_to_analyse() {
        let big = "word [[x]] and `c` #t\n".repeat(3000) + "[[pro";
        let t = std::time::Instant::now();
        for _ in 0..20 {
            assert!(context_at(&big, big.len()).is_some());
        }
        assert!(t.elapsed().as_millis() < 2000, "{:?}", t.elapsed());
    }
}
