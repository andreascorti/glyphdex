//! Unlinked mentions: note A contains the exact title of note B but has no
//! wikilink to B. Deterministic, no AI. Detection works on a masked copy of
//! the note (same byte length) where everything that must not match is
//! replaced by a sentinel, so offsets in the mask are offsets in the file.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use glyphdex_core::links::resolve_link;
use glyphdex_core::vault::NoteFile;
use glyphdex_core::{BlockKind, Note, Vault};

/// One suggested link: `source` mentions the title of `target` in plain text.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention {
    /// Vault relative path of the note containing the mention.
    pub source: String,
    /// Vault relative path of the mentioned note.
    pub target: String,
    /// The surrounding sentence, a verbatim substring of the source file.
    pub evidence: String,
    /// Byte range of the mention (as written) in the source file.
    pub range: Range<usize>,
    /// Title of the target note (file name without `.md`).
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct MentionOptions {
    /// Titles shorter than this many characters are never suggested.
    pub min_title_chars: usize,
    /// Titles found in more than this fraction of notes are dropped as noise.
    pub max_doc_fraction: f32,
    /// Stricter limit for one word titles, which are the ambiguous ones.
    pub max_single_word_fraction: f32,
    /// The fraction rules only apply from this many notes (tiny vaults).
    pub fraction_min_notes: usize,
    /// Extra single-word titles to ignore (lowercase), on top of the built in list.
    pub extra_stopwords: Vec<String>,
}

impl Default for MentionOptions {
    fn default() -> Self {
        MentionOptions {
            min_title_chars: 4,
            max_doc_fraction: 0.2,
            max_single_word_fraction: 0.04,
            fraction_min_notes: 20,
            extra_stopwords: Vec::new(),
        }
    }
}

/// Very common single words that are valid note titles but useless as links.
const STOPWORDS: &[&str] = &[
    "about",
    "after",
    "again",
    "also",
    "back",
    "because",
    "before",
    "being",
    "between",
    "both",
    "come",
    "could",
    "data",
    "date",
    "done",
    "each",
    "even",
    "from",
    "give",
    "good",
    "have",
    "here",
    "idea",
    "ideas",
    "info",
    "into",
    "just",
    "keep",
    "know",
    "like",
    "list",
    "look",
    "made",
    "make",
    "meeting",
    "meetings",
    "more",
    "most",
    "much",
    "must",
    "need",
    "next",
    "note",
    "notes",
    "only",
    "other",
    "over",
    "plan",
    "same",
    "some",
    "such",
    "take",
    "task",
    "tasks",
    "test",
    "than",
    "that",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "time",
    "todo",
    "todos",
    "very",
    "want",
    "well",
    "were",
    "what",
    "when",
    "which",
    "while",
    "will",
    "with",
    "work",
    "would",
    "your",
    "avec",
    "dans",
    "pour",
    "sans",
    "sous",
    "cette",
    "cela",
    "comme",
    "donc",
    "elle",
    "elles",
    "entre",
    "faire",
    "mais",
    "nous",
    "plus",
    "tout",
    "tous",
    "tres",
    "vous",
    "reunion",
    "reunions",
    "idee",
    "idees",
    "tache",
    "taches",
    "architect",
    "architecture",
    "requirements",
    "requirement",
    "template",
    "templates",
    "config",
    "configuration",
    "workflow",
    "workflows",
    "discussion",
    "discussions",
    "article",
    "articles",
    "payment",
    "payments",
    "panel",
    "home",
    "canvas",
    "networking",
    "glossary",
    "feedback",
    "feedbacks",
    "apprentice",
    "overview",
    "summary",
    "context",
    "design",
    "review",
    "reviews",
    "process",
    "system",
    "systems",
    "service",
    "services",
    "project",
    "projects",
    "user",
    "users",
    "team",
    "teams",
    "documentation",
    "readme",
    "index",
    "draft",
    "inbox",
    "archive",
    "resources",
    "references",
    "questions",
    "decisions",
    "actions",
    "agenda",
    "goals",
    "links",
    "tools",
];

pub(crate) fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// Reads every note of the vault as `(rel path, text)`. Unreadable or non UTF-8
/// files are skipped. Read only.
pub(crate) fn load_texts(vault: &Vault) -> Vec<(String, String)> {
    let Ok(files) = vault.scan() else {
        return Vec::new();
    };
    files
        .into_iter()
        .filter_map(|f| vault.read(&f.rel).ok().map(|t| (f.rel, t)))
        .collect()
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Bytes masked out of the text. Never a letter, digit or space.
const MASK: u8 = 1;

/// Same length copy of `text` where only prose is visible: frontmatter, code,
/// diagrams, canvas lines, inline code, links, URLs and HTML are masked.
pub(crate) fn masked(text: &str, note: &Note) -> String {
    let mut m = vec![MASK; text.len()];
    for b in &note.blocks {
        if matches!(b.kind, BlockKind::Markdown | BlockKind::Task(_)) {
            m[b.span.clone()].copy_from_slice(&text.as_bytes()[b.span.clone()]);
        }
    }
    for l in &note.links {
        let start = if text[..l.span.start].ends_with('!') {
            l.span.start - 1
        } else {
            l.span.start
        };
        m[start..l.span.end].fill(MASK);
    }
    for b in &note.blocks {
        if matches!(b.kind, BlockKind::Markdown | BlockKind::Task(_)) {
            mask_inline(text, b.span.clone(), &mut m);
        }
    }
    // Every masked range starts and ends on ASCII delimiters or block edges.
    String::from_utf8(m).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn mask_inline(text: &str, span: Range<usize>, m: &mut [u8]) {
    let t = &text[span.clone()];
    let bytes = t.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &t[i..];
        let mut end = None;
        match bytes[i] {
            b'`' => {
                let n = rest.bytes().take_while(|&b| b == b'`').count();
                let fence = "`".repeat(n);
                end = match rest[n..].find(&fence) {
                    Some(p) => Some(i + n + p + n),
                    None => Some(i + n),
                };
            }
            b'[' if !rest.starts_with("[[") => {
                let line = rest.split('\n').next().unwrap_or(rest);
                if let Some(close) = line.find(']')
                    && line[close + 1..].starts_with('(')
                    && let Some(p) = line[close + 2..].find(')')
                {
                    end = Some(i + close + 2 + p + 1);
                }
            }
            b'<' => {
                let line = rest.split('\n').next().unwrap_or(rest);
                if let Some(p) = line.find('>')
                    && p < 300
                    && line[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/')
                {
                    end = Some(i + p + 1);
                }
            }
            b'h' | b'w' => {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                if prev_ok
                    && (rest.starts_with("http://")
                        || rest.starts_with("https://")
                        || rest.starts_with("www."))
                {
                    let p = rest
                        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | ')' | ']'))
                        .unwrap_or(rest.len());
                    end = Some(i + p);
                }
            }
            _ => {}
        }
        // A path or domain token (`docs.site.com/x`, `scripts/a.py`) is not prose.
        if end.is_none() && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(') {
            let p = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let tok = &rest[..p];
            let dotted = tok.as_bytes().windows(3).any(|w| {
                w[0].is_ascii_alphanumeric() && w[1] == b'.' && w[2].is_ascii_alphanumeric()
            });
            if p > 0 && tok.contains('/') && dotted {
                end = Some(i + p);
            }
        }
        match end {
            Some(e) if e > i => {
                m[span.start + i..span.start + e].fill(MASK);
                i = e;
            }
            _ => i += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
}

/// Lowercased copy of `s` plus, for each byte of the copy, the byte offset of
/// the source char it came from (one extra entry for the end).
fn lowered(s: &str) -> (String, Vec<usize>) {
    let mut low = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.char_indices() {
        for lc in c.to_lowercase() {
            let before = low.len();
            low.push(lc);
            map.extend(std::iter::repeat_n(i, low.len() - before));
        }
    }
    map.push(s.len());
    (low, map)
}

/// A title that can be searched for.
#[derive(Debug, Clone)]
pub(crate) struct Title {
    pub path: String,
    pub title: String,
    lower: String,
}

#[derive(Debug, Clone)]
pub(crate) struct RawMatch {
    pub title: usize,
    pub range: Range<usize>,
}

pub(crate) struct TitleSet {
    pub titles: Vec<Title>,
    by_first: HashMap<char, Vec<usize>>,
}

impl TitleSet {
    pub(crate) fn new(titles: Vec<(String, String)>) -> TitleSet {
        let titles: Vec<Title> = titles
            .into_iter()
            .map(|(path, title)| Title {
                lower: title.to_lowercase(),
                path,
                title,
            })
            .collect();
        let mut by_first: HashMap<char, Vec<usize>> = HashMap::new();
        for (i, t) in titles.iter().enumerate() {
            if let Some(c) = t.lower.chars().next() {
                by_first.entry(c).or_default().push(i);
            }
        }
        TitleSet { titles, by_first }
    }

    /// Every occurrence of every title in the prose of `text`, in file order.
    pub(crate) fn scan(&self, text: &str, note: &Note) -> Vec<RawMatch> {
        let mask = masked(text, note);
        let (low, map) = lowered(&mask);
        let mut out = Vec::new();
        let mut prev: Option<char> = None;
        for (pos, c) in low.char_indices() {
            let before = prev.replace(c);
            // Titles of spaced scripts only start at a word start.
            if !is_cjk(c) && is_word(c) && before.is_some_and(is_word) {
                continue;
            }
            let Some(cands) = self.by_first.get(&c) else {
                continue;
            };
            for &ti in cands {
                let t = &self.titles[ti];
                if !low[pos..].starts_with(&t.lower) {
                    continue;
                }
                let mut end = pos + t.lower.len();
                let first = t.lower.chars().next().unwrap_or(' ');
                let last = t.lower.chars().next_back().unwrap_or(' ');
                if !is_cjk(first) && is_word(first) && before.is_some_and(is_word) {
                    continue;
                }
                // A plural "s" is part of the mention ("Cockpits").
                if last.is_alphabetic()
                    && !is_cjk(last)
                    && low[end..].starts_with('s')
                    && !low[end + 1..].chars().next().is_some_and(is_word)
                {
                    end += 1;
                } else if !is_cjk(last)
                    && is_word(last)
                    && low[end..].chars().next().is_some_and(is_word)
                {
                    continue;
                }
                let range = map[pos]..map[end];
                if range.start >= range.end || text[range.clone()].to_lowercase() != low[pos..end] {
                    continue;
                }
                out.push(RawMatch { title: ti, range });
            }
        }
        out.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(b.range.end.cmp(&a.range.end))
        });
        out
    }
}

/// The sentence around `range`, verbatim, at most about 400 bytes.
pub(crate) fn sentence_around(text: &str, range: &Range<usize>) -> String {
    let ls = text[..range.start].rfind('\n').map_or(0, |p| p + 1);
    let le = text[range.end..]
        .find('\n')
        .map_or(text.len(), |p| range.end + p);
    let line = &text[ls..le];
    let (s, e) = (range.start - ls, range.end - ls);
    let ends = |c: char| matches!(c, '.' | '!' | '?' | '。');
    let mut a = 0;
    for (i, c) in line[..s].char_indices() {
        if ends(c) && line[i + c.len_utf8()..].starts_with(char::is_whitespace) {
            a = i + c.len_utf8();
        }
    }
    let mut b = line.len();
    for (i, c) in line[e..].char_indices() {
        if ends(c)
            && line[e + i + c.len_utf8()..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
        {
            b = e + i + c.len_utf8();
            break;
        }
    }
    while a < s && !line.is_char_boundary(a) {
        a += 1;
    }
    let (mut a, mut b) = (a.max(s.saturating_sub(200)), b.min(e + 200));
    while !line.is_char_boundary(a) {
        a += 1;
    }
    while !line.is_char_boundary(b) {
        b -= 1;
    }
    line[a..b].trim().trim_end_matches('\r').to_string()
}

struct Doc {
    rel: String,
    text: String,
    note: Note,
}

/// Mention detection over a whole vault. Build once, query many times.
pub struct MentionFinder {
    mentions: Vec<Mention>,
}

impl MentionFinder {
    pub fn build(vault: &Vault, opts: &MentionOptions) -> MentionFinder {
        let docs: Vec<Doc> = load_texts(vault)
            .into_iter()
            .map(|(rel, text)| Doc {
                note: Note::parse(&text),
                rel,
                text,
            })
            .collect();
        MentionFinder {
            mentions: find(&docs, opts),
        }
    }

    pub fn all(&self) -> &[Mention] {
        &self.mentions
    }

    pub fn for_note(&self, source: &str) -> Vec<&Mention> {
        self.mentions
            .iter()
            .filter(|m| m.source == source)
            .collect()
    }
}

/// All unlinked mentions in the vault, ordered by source path then position.
pub fn find_unlinked_mentions(vault: &Vault, opts: &MentionOptions) -> Vec<Mention> {
    MentionFinder::build(vault, opts).mentions
}

fn eligible(title: &str, opts: &MentionOptions, stop: &HashSet<String>) -> bool {
    let lower = title.to_lowercase();
    let alnum: Vec<char> = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    if alnum.is_empty() || title.chars().count() < opts.min_title_chars {
        return false;
    }
    if alnum.iter().all(|c| c.is_numeric()) {
        return false;
    }
    !(lower.split_whitespace().count() == 1 && stop.contains(&lower))
}

fn find(docs: &[Doc], opts: &MentionOptions) -> Vec<Mention> {
    let stop: HashSet<String> = STOPWORDS
        .iter()
        .map(|s| s.to_string())
        .chain(opts.extra_stopwords.iter().map(|s| s.to_lowercase()))
        .collect();
    // Titles shared by several notes are ambiguous: never suggested.
    let mut by_title: HashMap<String, Vec<&Doc>> = HashMap::new();
    for d in docs {
        by_title
            .entry(stem(&d.rel).trim().to_lowercase())
            .or_default()
            .push(d);
    }
    let mut cands: Vec<(String, String)> = by_title
        .values()
        .filter(|v| v.len() == 1)
        .map(|v| (v[0].rel.clone(), stem(&v[0].rel).trim().to_string()))
        .filter(|(_, t)| eligible(t, opts, &stop))
        .collect();
    cands.sort();
    let set = TitleSet::new(cands);
    let files: Vec<NoteFile> = docs
        .iter()
        .map(|d| NoteFile {
            rel: d.rel.clone(),
            mtime_ns: 0,
            size: 0,
        })
        .collect();
    let raw: Vec<Vec<RawMatch>> = docs.iter().map(|d| set.scan(&d.text, &d.note)).collect();

    // Document frequency per title, own note excluded.
    let mut df = vec![0usize; set.titles.len()];
    for (d, ms) in docs.iter().zip(&raw) {
        let hit: HashSet<usize> = ms
            .iter()
            .filter(|m| set.titles[m.title].path != d.rel)
            .map(|m| m.title)
            .collect();
        for t in hit {
            df[t] += 1;
        }
    }
    let too_common = |t: usize| {
        let single = !set.titles[t].title.trim().contains(char::is_whitespace);
        let limit = if single {
            opts.max_single_word_fraction
        } else {
            opts.max_doc_fraction
        };
        docs.len() >= opts.fraction_min_notes && df[t] as f32 > limit * docs.len() as f32
    };

    let mut out = Vec::new();
    for (d, ms) in docs.iter().zip(raw) {
        let linked: HashSet<usize> = d
            .note
            .links
            .iter()
            .filter_map(|l| resolve_link(&files, &l.target))
            .collect();
        // Longest title wins among overlapping matches.
        let mut ms: Vec<RawMatch> = ms.into_iter().filter(|m| !too_common(m.title)).collect();
        ms.sort_by(|a, b| {
            (b.range.len(), a.range.start, a.title).cmp(&(a.range.len(), b.range.start, b.title))
        });
        let mut kept: Vec<RawMatch> = Vec::new();
        for m in ms {
            if !kept
                .iter()
                .any(|k| k.range.start < m.range.end && m.range.start < k.range.end)
            {
                kept.push(m);
            }
        }
        kept.sort_by_key(|m| m.range.start);
        let mut seen = HashSet::new();
        for m in kept {
            let t = &set.titles[m.title];
            if t.path == d.rel || !seen.insert(m.title) {
                continue;
            }
            if resolve_link(&files, &t.path).is_some_and(|i| linked.contains(&i)) {
                continue;
            }
            out.push(Mention {
                source: d.rel.clone(),
                target: t.path.clone(),
                evidence: sentence_around(&d.text, &m.range),
                range: m.range,
                title: t.title.clone(),
            });
        }
    }
    out
}

/// Occurrences of one `title` in `text`, with their sentences, for accepting a
/// proposal against the file as it is now. Not filtered by link state.
pub(crate) fn occurrences_of(text: &str, target: &str, title: &str) -> Vec<Mention> {
    let note = Note::parse(text);
    let set = TitleSet::new(vec![(target.to_string(), title.to_string())]);
    set.scan(text, &note)
        .into_iter()
        .map(|m| Mention {
            source: String::new(),
            target: target.to_string(),
            evidence: sentence_around(text, &m.range),
            range: m.range,
            title: title.to_string(),
        })
        .collect()
}
