//! The candidates behind smart completion (ADR 0010) and how they are ranked.
//!
//! [`DexIndex`] is an in-memory snapshot of the dex: note paths and titles,
//! tags with counts, attachment files and, lazily, the headings of notes.
//! Lookups never touch the disk or the SQLite index on the typing path; the
//! one slow thing, reading a note's headings, runs on a thread the first time
//! a `[[Note#` asks for them and the answer shows up on the next lookup.
//!
//! The pure half (where a completion applies, what accepting does) is
//! `glyphdex_live::complete`; both editors share both halves.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

use chrono::NaiveDate;
use glyphdex_core::{links, vault::NoteFile};
use glyphdex_live::{
    blocks::is_image_name,
    complete::{self, CALLOUT_TYPES, Context, FENCE_LANGS, Kind},
};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{CaseMatching, Normalization, Pattern},
};

/// Most candidates shown.
pub const MAX_RESULTS: usize = 8;

/// What a candidate is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Note,
    Heading,
    Image,
    Drawing,
    File,
    Tag,
    Callout,
    Code,
    Date,
}

impl Icon {
    pub fn glyph(self) -> &'static str {
        match self {
            Icon::Note => "▤",
            Icon::Heading => "§",
            Icon::Image => "▣",
            Icon::Drawing => "✎",
            Icon::File => "▫",
            Icon::Tag => "#",
            Icon::Callout => "❝",
            Icon::Code => "‹›",
            Icon::Date => "▦",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The main text.
    pub label: String,
    /// Dimmed text on the right: the folder, a count, a weekday.
    pub detail: String,
    /// What accepting inserts (see `complete::apply`).
    pub insert: String,
    pub icon: Icon,
    /// Char indices of `label` the query matched, for highlighting.
    pub matches: Vec<usize>,
    /// Image file (for a thumbnail), as a path in the dex.
    pub file: Option<String>,
}

#[derive(Debug, Default)]
pub struct Lookup {
    pub items: Vec<Candidate>,
    /// Something is still being read (a note's headings): ask again soon.
    pub loading: bool,
}

#[derive(Debug, Clone)]
struct Note {
    rel: String,
    title: String,
    folder: String,
    mtime: i64,
    stem_key: String,
    /// The lower-cased title and path (no extension), for matching.
    lower_title: String,
    lower_path: String,
}

#[derive(Debug, Clone)]
struct Attach {
    rel: String,
    name: String,
    mtime: i64,
    image: bool,
}

type Headings = Arc<Mutex<HashMap<String, (i64, Vec<String>)>>>;

pub struct DexIndex {
    root: Option<PathBuf>,
    files: Vec<NoteFile>,
    notes: Vec<Note>,
    tags: Vec<(String, usize)>,
    attachments: RefCell<Option<Rc<Vec<Attach>>>>,
    headings: Headings,
    asked: RefCell<HashSet<(String, i64)>>,
}

fn title_of(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

fn folder_of(rel: &str) -> String {
    rel.rsplit_once('/')
        .map_or(String::new(), |(f, _)| f.replace('/', " / "))
}

fn pattern(q: &str) -> Pattern {
    Pattern::parse(q, CaseMatching::Smart, Normalization::Smart)
}

/// How a query matched a text: prefix (best) or fuzzy, and how well.
struct Hit {
    tier: u8,
    score: u32,
    chars: Vec<usize>,
}

/// Score `hay` against the query without collecting the matched letters
/// (that is done for the few candidates that are shown, see [`fill_matches`]).
/// `ql` is the lower-cased query, `hay_lower` the lower-cased `hay`.
fn match_text(
    p: &Pattern,
    matcher: &mut Matcher,
    ql: &str,
    hay: &str,
    hay_lower: &str,
) -> Option<Hit> {
    if hay_lower.starts_with(ql) {
        return Some(Hit {
            tier: 0,
            score: 10_000u32.saturating_sub(hay.len() as u32),
            chars: Vec::new(),
        });
    }
    let mut buf = Vec::new();
    let score = p.score(Utf32Str::new(hay, &mut buf), matcher)?;
    Some(Hit {
        tier: 1,
        score,
        chars: Vec::new(),
    })
}

/// The matched letters of the candidates that are shown, for highlighting.
fn fill_matches(q: &str, items: &mut [Candidate]) {
    let q = q.trim().trim_start_matches('#');
    if q.is_empty() {
        return;
    }
    let ql = q.to_lowercase();
    let p = pattern(q);
    let mut matcher = Matcher::new(Config::DEFAULT);
    for c in items {
        if c.label.to_lowercase().starts_with(&ql) {
            c.matches = (0..q.chars().count()).collect();
            continue;
        }
        let mut buf = Vec::new();
        let mut idx = Vec::new();
        if p.indices(Utf32Str::new(&c.label, &mut buf), &mut matcher, &mut idx)
            .is_some()
        {
            idx.sort_unstable();
            idx.dedup();
            c.matches = idx.into_iter().map(|i| i as usize).collect();
        }
    }
}

fn walk(dir: &Path, root: &Path, depth: usize, out: &mut Vec<Attach>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if depth < 12 {
                walk(&p, root, depth + 1, out);
            }
        } else {
            let lower = name.to_lowercase();
            let image = is_image_name(&name);
            if image || lower.ends_with(".excalidraw") || lower.ends_with(".pdf") {
                let mtime = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as i64);
                if let Ok(rel) = p.strip_prefix(root) {
                    out.push(Attach {
                        rel: rel.to_string_lossy().replace('\\', "/"),
                        name,
                        mtime,
                        image,
                    });
                }
            }
        }
    }
}

/// The shortest path suffix of `rel` that no other of `all` ends with.
fn shortest_unique(rel: &str, all: &[&str]) -> String {
    let parts: Vec<&str> = rel.split('/').collect();
    for n in 1..=parts.len() {
        let suffix = parts[parts.len() - n..].join("/").to_lowercase();
        let clashes = all
            .iter()
            .filter(|o| {
                let o = o.to_lowercase();
                o == suffix || o.ends_with(&format!("/{suffix}"))
            })
            .count();
        if clashes <= 1 {
            return parts[parts.len() - n..].join("/");
        }
    }
    rel.to_string()
}

/// `target` (a dex path) as a link from the note in `from_dir`.
pub fn relative_path(from_dir: &str, target: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = target.split('/').collect();
    let common = from
        .iter()
        .zip(to.iter())
        .take_while(|(a, b)| a == b)
        .count()
        .min(to.len().saturating_sub(1));
    let mut out: Vec<&str> = std::iter::repeat_n("..", from.len() - common).collect();
    out.extend(&to[common..]);
    out.join("/")
}

impl DexIndex {
    pub fn new() -> Self {
        Self {
            root: None,
            files: Vec::new(),
            notes: Vec::new(),
            tags: Vec::new(),
            attachments: RefCell::new(None),
            headings: Arc::default(),
            asked: RefCell::default(),
        }
    }

    /// The dex changed (opened, scanned again after an edit on disk).
    pub fn set_dex(
        &mut self,
        root: Option<PathBuf>,
        files: &[NoteFile],
        tags: Vec<(String, usize)>,
    ) {
        let root_changed = self.root != root;
        self.root = root;
        self.files = files.to_vec();
        let mut notes: Vec<Note> = files
            .iter()
            .map(|f| {
                let title = title_of(&f.rel).to_string();
                Note {
                    lower_title: title.to_lowercase(),
                    lower_path: f.rel.strip_suffix(".md").unwrap_or(&f.rel).to_lowercase(),
                    stem_key: title.to_lowercase(),
                    folder: folder_of(&f.rel),
                    title,
                    rel: f.rel.clone(),
                    mtime: f.mtime_ns,
                }
            })
            .collect();
        notes.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.rel.cmp(&b.rel)));
        self.notes = notes;
        self.tags = tags;
        if root_changed {
            *self.attachments.borrow_mut() = None;
        }
    }

    /// Files other than notes may have changed on disk.
    pub fn invalidate_attachments(&self) {
        *self.attachments.borrow_mut() = None;
    }

    fn attachments(&self) -> Rc<Vec<Attach>> {
        if let Some(a) = self.attachments.borrow().as_ref() {
            return a.clone();
        }
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            walk(root, root, 0, &mut out);
        }
        out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.rel.cmp(&b.rel)));
        let a = Rc::new(out);
        *self.attachments.borrow_mut() = Some(a.clone());
        a
    }

    /// The text to write in `[[ ]]` for `n`: the title, or its path when two
    /// notes share the title.
    fn link_text(&self, n: &Note) -> String {
        let dup = self
            .notes
            .iter()
            .filter(|o| o.stem_key == n.stem_key)
            .count()
            > 1;
        if dup {
            n.rel.strip_suffix(".md").unwrap_or(&n.rel).to_string()
        } else {
            n.title.clone()
        }
    }

    fn note_candidates(&self, q: &str) -> Vec<Candidate> {
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut path_matcher = Matcher::new({
            let mut c = Config::DEFAULT;
            c.set_match_paths();
            c
        });
        let q = q.trim();
        let ql = q.to_lowercase();
        let p = pattern(q);
        let mut scored: Vec<(u8, u32, &Note, Vec<usize>)> = Vec::new();
        for n in &self.notes {
            if q.is_empty() {
                scored.push((0, 0, n, Vec::new()));
            } else if let Some(h) = match_text(&p, &mut matcher, &ql, &n.title, &n.lower_title) {
                scored.push((h.tier, h.score, n, h.chars));
            } else {
                let path = n.rel.strip_suffix(".md").unwrap_or(&n.rel);
                if let Some(h) = match_text(&p, &mut path_matcher, &ql, path, &n.lower_path) {
                    scored.push((2, h.score, n, Vec::new()));
                }
            }
        }
        scored.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(b.1.cmp(&a.1))
                .then(b.2.mtime.cmp(&a.2.mtime))
                .then_with(|| a.2.title.cmp(&b.2.title))
        });
        let mut out: Vec<Candidate> = scored
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, _, n, chars)| Candidate {
                label: n.title.clone(),
                detail: n.folder.clone(),
                insert: self.link_text(n),
                icon: if n.rel.ends_with(".excalidraw.md") {
                    Icon::Drawing
                } else {
                    Icon::Note
                },
                matches: chars,
                file: None,
            })
            .collect();
        fill_matches(q, &mut out);
        out
    }

    fn embed_candidates(&self, q: &str) -> Vec<Candidate> {
        let atts = self.attachments();
        let all_names: Vec<&str> = atts
            .iter()
            .map(|a| a.rel.as_str())
            .chain(self.notes.iter().map(|n| n.rel.as_str()))
            .collect();
        // (kind rank, hit, candidate, mtime)
        struct Row {
            tier: u8,
            score: u32,
            rank: u8,
            mtime: i64,
            c: Candidate,
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut matcher = Matcher::new(Config::DEFAULT);
        let q = q.trim();
        let ql = q.to_lowercase();
        let p = pattern(q);
        let hit =
            |matcher: &mut Matcher, label: &str, lower: &str| -> Option<(u8, u32, Vec<usize>)> {
                if q.is_empty() {
                    return Some((0, 0, Vec::new()));
                }
                match_text(&p, matcher, &ql, label, lower).map(|h| (h.tier, h.score, h.chars))
            };
        for a in atts.iter() {
            let Some((tier, score, chars)) = hit(&mut matcher, &a.name, &a.name.to_lowercase())
            else {
                continue;
            };
            rows.push(Row {
                tier,
                score,
                rank: if a.image { 0 } else { 1 },
                mtime: a.mtime,
                c: Candidate {
                    label: a.name.clone(),
                    detail: folder_of(&a.rel),
                    insert: shortest_unique(&a.rel, &all_names),
                    icon: if a.image {
                        Icon::Image
                    } else if a.name.to_lowercase().ends_with(".excalidraw") {
                        Icon::Drawing
                    } else {
                        Icon::File
                    },
                    matches: chars,
                    file: a.image.then(|| a.rel.clone()),
                },
            });
        }
        for n in &self.notes {
            let Some((tier, score, chars)) = hit(&mut matcher, &n.title, &n.lower_title) else {
                continue;
            };
            let drawing = n.rel.ends_with(".excalidraw.md");
            rows.push(Row {
                tier,
                score,
                rank: if drawing { 1 } else { 2 },
                mtime: n.mtime,
                c: Candidate {
                    label: n.title.clone(),
                    detail: n.folder.clone(),
                    insert: self.link_text(n),
                    icon: if drawing { Icon::Drawing } else { Icon::Note },
                    matches: chars,
                    file: None,
                },
            });
        }
        rows.sort_by(|a, b| {
            a.tier
                .cmp(&b.tier)
                .then(a.rank.cmp(&b.rank))
                .then(b.score.cmp(&a.score))
                .then(b.mtime.cmp(&a.mtime))
                .then_with(|| a.c.label.cmp(&b.c.label))
        });
        let mut out: Vec<Candidate> = rows.into_iter().take(MAX_RESULTS).map(|r| r.c).collect();
        fill_matches(q, &mut out);
        out
    }

    fn md_link_candidates(&self, q: &str, current: Option<&str>) -> Vec<Candidate> {
        let dir = current
            .and_then(|c| c.rsplit_once('/'))
            .map_or("", |(d, _)| d);
        let q = q.trim();
        let ql = q.to_lowercase();
        let mut matcher = Matcher::new(Config::DEFAULT);
        let p = pattern(q);
        let atts = self.attachments();
        let mut rows: Vec<(u8, u32, i64, Candidate)> = Vec::new();
        let paths = self
            .notes
            .iter()
            .map(|n| {
                (
                    n.rel.as_str(),
                    n.mtime,
                    if n.rel.ends_with(".md") {
                        Icon::Note
                    } else {
                        Icon::File
                    },
                )
            })
            .chain(atts.iter().map(|a| {
                (
                    a.rel.as_str(),
                    a.mtime,
                    if a.image { Icon::Image } else { Icon::File },
                )
            }));
        for (rel, mtime, icon) in paths {
            let link = relative_path(dir, rel);
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let (tier, score, chars) = if q.is_empty() {
                (0, 0, Vec::new())
            } else {
                // The typed text may be a path start: match it against the
                // link text, then the name.
                match match_text(&p, &mut matcher, &ql, &link, &link.to_lowercase()) {
                    Some(h) if h.tier == 0 => (0, h.score, Vec::new()),
                    _ => match match_text(&p, &mut matcher, &ql, name, &name.to_lowercase()) {
                        Some(h) => (h.tier.max(1), h.score, Vec::new()),
                        None => continue,
                    },
                }
            };
            rows.push((
                tier,
                score,
                mtime,
                Candidate {
                    label: name.to_string(),
                    detail: folder_of(&link),
                    insert: link,
                    icon,
                    matches: chars,
                    file: (icon == Icon::Image).then(|| rel.to_string()),
                },
            ));
        }
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(b.1.cmp(&a.1))
                .then(b.2.cmp(&a.2))
                .then_with(|| a.3.insert.cmp(&b.3.insert))
        });
        let mut out: Vec<Candidate> = rows.into_iter().take(MAX_RESULTS).map(|r| r.3).collect();
        fill_matches(q, &mut out);
        out
    }

    fn tag_candidates(&self, q: &str) -> Vec<Candidate> {
        let q = q.trim().trim_start_matches('#');
        let ql = q.to_lowercase();
        let mut matcher = Matcher::new(Config::DEFAULT);
        let p = pattern(q);
        type Row<'a> = (u8, usize, u32, &'a (String, usize), Vec<usize>);
        let mut rows: Vec<Row> = Vec::new();
        for t in &self.tags {
            if q.is_empty() {
                rows.push((0, t.1, 0, t, Vec::new()));
            } else if let Some(h) = match_text(&p, &mut matcher, &ql, &t.0, &t.0.to_lowercase()) {
                // A nested tag also matches by its last part.
                rows.push((h.tier, t.1, h.score, t, h.chars));
            }
        }
        // An exact copy of what was typed is not worth offering.
        rows.retain(|r| r.3.0 != q);
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(b.1.cmp(&a.1))
                .then(b.2.cmp(&a.2))
                .then_with(|| a.3.0.cmp(&b.3.0))
        });
        let mut out: Vec<Candidate> = rows
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, _, _, t, chars)| Candidate {
                label: t.0.clone(),
                detail: format!("{} note{}", t.1, if t.1 == 1 { "" } else { "s" }),
                insert: t.0.clone(),
                icon: Icon::Tag,
                matches: chars,
                file: None,
            })
            .collect();
        fill_matches(q, &mut out);
        out
    }

    /// The headings of `rel`, from the cache; asks a thread to read them on a
    /// miss and says so.
    fn note_headings(&self, rel: &str) -> (Vec<String>, bool) {
        let mtime = self
            .files
            .iter()
            .find(|f| f.rel == rel)
            .map_or(0, |f| f.mtime_ns);
        if let Some((m, h)) = self.headings.lock().ok().and_then(|g| g.get(rel).cloned())
            && m == mtime
        {
            return (h, false);
        }
        let Some(root) = self.root.clone() else {
            return (Vec::new(), false);
        };
        if self.asked.borrow_mut().insert((rel.to_string(), mtime)) {
            let cache = self.headings.clone();
            let rel = rel.to_string();
            std::thread::spawn(move || {
                let text = std::fs::read_to_string(root.join(&rel)).unwrap_or_default();
                let h = complete::headings(&text);
                if let Ok(mut g) = cache.lock() {
                    g.insert(rel, (mtime, h));
                }
            });
        }
        (Vec::new(), true)
    }

    fn heading_candidates(
        &self,
        note: &str,
        q: &str,
        current_text: &str,
    ) -> (Vec<Candidate>, bool) {
        let (list, loading) = if note.is_empty() {
            (complete::headings(current_text), false)
        } else {
            match links::resolve_link(&self.files, note) {
                Some(i) => self.note_headings(&self.files[i].rel.clone()),
                None => (Vec::new(), false),
            }
        };
        let q = q.trim();
        let ql = q.to_lowercase();
        let mut matcher = Matcher::new(Config::DEFAULT);
        let p = pattern(q);
        let mut rows: Vec<(u8, u32, usize, String, Vec<usize>)> = Vec::new();
        for (i, h) in list.into_iter().enumerate() {
            if q.is_empty() {
                rows.push((0, 0, i, h, Vec::new()));
            } else if let Some(hit) = match_text(&p, &mut matcher, &ql, &h, &h.to_lowercase()) {
                rows.push((hit.tier, hit.score, i, h, hit.chars));
            }
        }
        // Document order for ties and for an empty query.
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        let mut out: Vec<Candidate> = rows
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, _, _, h, chars)| Candidate {
                insert: h.clone(),
                label: h,
                detail: String::new(),
                icon: Icon::Heading,
                matches: chars,
                file: None,
            })
            .collect();
        fill_matches(q, &mut out);
        (out, loading)
    }
}

impl Default for DexIndex {
    fn default() -> Self {
        Self::new()
    }
}

/// Rank a fixed list of (name, detail) by a query.
fn rank_list(q: &str, items: &[(&str, &str)], icon: Icon) -> Vec<Candidate> {
    let q = q.trim();
    let ql = q.to_lowercase();
    let mut matcher = Matcher::new(Config::DEFAULT);
    let p = pattern(q);
    let mut rows: Vec<(u8, u32, usize, Candidate)> = Vec::new();
    for (i, (name, detail)) in items.iter().enumerate() {
        let (tier, score, chars) = if q.is_empty() {
            (0, 0, Vec::new())
        } else if let Some(h) = match_text(&p, &mut matcher, &ql, name, &name.to_lowercase()) {
            (h.tier, h.score, h.chars)
        } else {
            continue;
        };
        rows.push((
            tier,
            score,
            i,
            Candidate {
                label: (*name).to_string(),
                detail: (*detail).to_string(),
                insert: (*name).to_string(),
                icon,
                matches: chars,
                file: None,
            },
        ));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut out: Vec<Candidate> = rows.into_iter().take(MAX_RESULTS).map(|r| r.3).collect();
    fill_matches(q, &mut out);
    out
}

/// What the two editors share: the dex snapshot, whether completion is on,
/// and which note is open.
pub struct Shared {
    pub index: RefCell<DexIndex>,
    enabled: Cell<bool>,
    current: RefCell<Option<String>>,
}

impl Shared {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            index: RefCell::new(DexIndex::new()),
            enabled: Cell::new(true),
            current: RefCell::new(None),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled.get()
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }

    /// The absolute path of a dex path (for thumbnails).
    pub fn abs(&self, rel: &str) -> Option<PathBuf> {
        self.index.borrow().root.as_ref().map(|r| r.join(rel))
    }

    pub fn set_current(&self, rel: Option<String>) {
        *self.current.borrow_mut() = rel;
    }

    /// The candidates for `ctx`, computed on `text` (the note being edited).
    pub fn lookup(&self, ctx: &Context, text: &str, today: NaiveDate) -> Lookup {
        if !self.enabled.get() {
            return Lookup::default();
        }
        let ix = self.index.borrow();
        let q = ctx.query.as_str();
        let items = |items| Lookup {
            items,
            loading: false,
        };
        match &ctx.kind {
            Kind::Wikilink => items(ix.note_candidates(q)),
            Kind::Embed => items(ix.embed_candidates(q)),
            Kind::MdLink => items(ix.md_link_candidates(q, self.current.borrow().as_deref())),
            Kind::Tag | Kind::FrontmatterTag => items(ix.tag_candidates(q)),
            Kind::Heading { note } => {
                let (items, loading) = ix.heading_candidates(note, q, text);
                Lookup { items, loading }
            }
            Kind::Callout => items(rank_list(q, &CALLOUT_TYPES, Icon::Callout)),
            Kind::FenceLang => {
                let langs: Vec<(&str, &str)> = FENCE_LANGS.iter().map(|l| (*l, "")).collect();
                items(rank_list(q, &langs, Icon::Code))
            }
            Kind::Date | Kind::DateKeyword { .. } => items(
                complete::date_candidates(today, q)
                    .into_iter()
                    .map(|d| Candidate {
                        label: match &ctx.kind {
                            Kind::DateKeyword { emoji } => format!("{emoji} {}", d.label),
                            _ => d.label.to_string(),
                        },
                        detail: format!("{} · {}", d.iso, d.weekday),
                        insert: d.iso,
                        icon: Icon::Date,
                        matches: Vec::new(),
                        file: None,
                    })
                    .collect(),
            ),
        }
    }
}

// ----- the Source editor ---------------------------------------------------------

/// The Source editor's completion: the same contexts and candidates as the
/// Live editor, through gpui-component's `CompletionProvider`. The popup and
/// its keys (Up, Down, Enter, Esc) are the component's.
pub struct SourceProvider {
    pub shared: Rc<Shared>,
}

fn icon_kind(i: Icon) -> lsp_types::CompletionItemKind {
    use lsp_types::CompletionItemKind as K;
    match i {
        Icon::Note | Icon::Heading => K::REFERENCE,
        Icon::Image | Icon::Drawing | Icon::File => K::FILE,
        Icon::Tag => K::VALUE,
        Icon::Callout => K::ENUM_MEMBER,
        Icon::Code => K::KEYWORD,
        Icon::Date => K::EVENT,
    }
}

impl gpui_kit::component::input::CompletionProvider for SourceProvider {
    fn completions(
        &self,
        text: &gpui_kit::component::Rope,
        offset: usize,
        _trigger: lsp_types::CompletionContext,
        _window: &mut gpui_kit::Window,
        _cx: &mut gpui_kit::App,
    ) -> gpui_kit::Task<gpui_kit::Result<lsp_types::CompletionResponse>> {
        use gpui_kit::component::RopeExt as _;
        let none = || gpui_kit::Task::ready(Ok(lsp_types::CompletionResponse::Array(Vec::new())));
        if !self.shared.enabled() {
            return none();
        }
        let s = text.to_string();
        let Some(ctx) = complete::context_at(&s, offset) else {
            return none();
        };
        let look = self
            .shared
            .lookup(&ctx, &s, chrono::Local::now().date_naive());
        let items = look
            .items
            .into_iter()
            .map(|c| {
                let e = complete::apply(&s, &ctx, &c.insert);
                lsp_types::CompletionItem {
                    label: c.label.clone(),
                    detail: (!c.detail.is_empty()).then(|| c.detail.clone()),
                    kind: Some(icon_kind(c.icon)),
                    filter_text: None,
                    text_edit: Some(lsp_types::CompletionTextEdit::Edit(lsp_types::TextEdit {
                        range: lsp_types::Range {
                            start: text.offset_to_position(e.range.start),
                            end: text.offset_to_position(e.range.end),
                        },
                        new_text: e.replacement,
                    })),
                    ..lsp_types::CompletionItem::default()
                }
            })
            .collect();
        gpui_kit::Task::ready(Ok(lsp_types::CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(
        &self,
        _offset: usize,
        new_text: &str,
        _cx: &mut gpui_kit::App,
    ) -> bool {
        // Cheap: the text is not at hand here, so every typed character asks
        // `completions`, which answers nothing outside a context.
        self.shared.enabled() && !new_text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn nf(rel: &str, mtime: i64) -> NoteFile {
        NoteFile {
            rel: rel.into(),
            mtime_ns: mtime,
            size: 1,
        }
    }

    fn dex(files: &[(&str, i64)], tags: &[(&str, usize)]) -> Rc<Shared> {
        let s = Shared::new();
        let files: Vec<NoteFile> = files.iter().map(|(r, m)| nf(r, *m)).collect();
        s.index.borrow_mut().set_dex(
            None,
            &files,
            tags.iter().map(|(t, c)| (t.to_string(), *c)).collect(),
        );
        s
    }

    fn ctx(kind: Kind, q: &str) -> Context {
        Context {
            kind,
            range: 0..0,
            query: q.into(),
        }
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 17).unwrap()
    }

    fn labels(l: &Lookup) -> Vec<&str> {
        l.items.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn an_empty_query_lists_recent_notes_first() {
        let s = dex(
            &[
                ("old.md", 1),
                ("Area/new.md", 30),
                ("mid.md", 20),
                ("x/z.md", 5),
            ],
            &[],
        );
        let l = s.lookup(&ctx(Kind::Wikilink, ""), "", day());
        assert_eq!(labels(&l), ["new", "mid", "z", "old"]);
        assert_eq!(
            l.items[0].detail, "Area",
            "the folder is dimmed on the right"
        );
    }

    #[test]
    fn a_title_prefix_beats_a_fuzzy_title_beats_a_path_match() {
        let s = dex(
            &[
                ("Plans/Roadmap.md", 5),
                ("Project plan.md", 1),
                ("My great project.md", 9),
                ("Pr o j.md", 8),
                ("Programs/Notes.md", 7),
            ],
            &[],
        );
        let l = s.lookup(&ctx(Kind::Wikilink, "proj"), "", day());
        let got = labels(&l);
        assert_eq!(got[0], "Project plan", "prefix first: {got:?}");
        assert!(got.contains(&"My great project"), "{got:?}");
        // Fuzzy title matches come before path-only matches.
        let l = s.lookup(&ctx(Kind::Wikilink, "prog notes"), "", day());
        assert_eq!(labels(&l), ["Notes"], "the folder counts through the path");
        // The matched letters are reported for highlighting.
        let l = s.lookup(&ctx(Kind::Wikilink, "proj"), "", day());
        assert_eq!(l.items[0].matches, vec![0, 1, 2, 3]);
        // Case does not matter.
        assert_eq!(
            labels(&s.lookup(&ctx(Kind::Wikilink, "PROJECT P"), "", day()))[0],
            "Project plan"
        );
    }

    #[test]
    fn ties_go_to_the_recent_note_then_alphabetical() {
        let s = dex(&[("b.md", 5), ("a.md", 5), ("c.md", 9)], &[]);
        let l = s.lookup(&ctx(Kind::Wikilink, ""), "", day());
        assert_eq!(labels(&l), ["c", "a", "b"]);
    }

    #[test]
    fn two_notes_with_one_title_insert_their_paths() {
        let s = dex(
            &[("Work/Plan.md", 2), ("Home/Plan.md", 1), ("Solo.md", 3)],
            &[],
        );
        let l = s.lookup(&ctx(Kind::Wikilink, "pl"), "", day());
        let ins: Vec<&str> = l.items.iter().map(|c| c.insert.as_str()).collect();
        assert_eq!(ins, ["Work/Plan", "Home/Plan"]);
        let l = s.lookup(&ctx(Kind::Wikilink, "solo"), "", day());
        assert_eq!(
            l.items[0].insert, "Solo",
            "a unique title is just the title"
        );
        // Titles differing only by case are the same title.
        let s = dex(&[("a/Plan.md", 2), ("b/plan.md", 1)], &[]);
        let l = s.lookup(&ctx(Kind::Wikilink, "plan"), "", day());
        assert!(l.items.iter().all(|c| c.insert.contains('/')));
    }

    #[test]
    fn at_most_eight_results() {
        let files: Vec<(String, i64)> = (0..50).map(|i| (format!("note {i}.md"), i)).collect();
        let refs: Vec<(&str, i64)> = files.iter().map(|(r, m)| (r.as_str(), *m)).collect();
        let s = dex(&refs, &[]);
        assert_eq!(
            s.lookup(&ctx(Kind::Wikilink, ""), "", day()).items.len(),
            MAX_RESULTS
        );
        assert_eq!(
            s.lookup(&ctx(Kind::Wikilink, "note"), "", day())
                .items
                .len(),
            MAX_RESULTS
        );
    }

    #[test]
    fn lookups_are_fast_on_a_big_dex() {
        let files: Vec<(String, i64)> = (0..700)
            .map(|i| {
                (
                    format!("Folder {}/Some longer note title {i}.md", i % 30),
                    i,
                )
            })
            .collect();
        let refs: Vec<(&str, i64)> = files.iter().map(|(r, m)| (r.as_str(), *m)).collect();
        let s = dex(&refs, &[]);
        let t = std::time::Instant::now();
        for q in ["", "s", "som", "longer 12", "folder 3 title", "zzz"] {
            for _ in 0..10 {
                let _ = s.lookup(&ctx(Kind::Wikilink, q), "", day());
            }
        }
        let per = t.elapsed().as_secs_f64() * 1000.0 / 60.0;
        // Debug build: the budget is generous, release is far below 1 ms.
        assert!(per < 25.0, "{per:.2} ms per lookup");
    }

    #[test]
    fn tags_rank_by_count_within_the_same_match_quality() {
        let s = dex(
            &[],
            &[
                ("project/alpha", 3),
                ("projects", 9),
                ("tasks", 5),
                ("proto", 1),
                ("misc/project", 7),
            ],
        );
        let l = s.lookup(&ctx(Kind::Tag, "proj"), "", day());
        assert_eq!(labels(&l), ["projects", "project/alpha", "misc/project"]);
        assert_eq!(l.items[0].detail, "9 notes");
        let l = s.lookup(&ctx(Kind::Tag, ""), "", day());
        assert_eq!(labels(&l)[0], "projects");
        // The tag exactly as typed is not offered again.
        let l = s.lookup(&ctx(Kind::Tag, "tasks"), "", day());
        assert!(l.items.is_empty());
        // The front matter list takes the same tags.
        let l = s.lookup(&ctx(Kind::FrontmatterTag, "pro"), "", day());
        assert_eq!(l.items[0].label, "projects");
    }

    #[test]
    fn callouts_languages_and_dates() {
        let s = dex(&[], &[]);
        let l = s.lookup(&ctx(Kind::Callout, "wa"), "", day());
        assert_eq!(l.items[0].label, "warning");
        let l = s.lookup(&ctx(Kind::Callout, ""), "", day());
        assert_eq!(l.items.len(), MAX_RESULTS);
        assert_eq!(l.items[0].label, "note");
        let l = s.lookup(&ctx(Kind::FenceLang, "ru"), "", day());
        assert_eq!(l.items[0].insert, "rust");
        let l = s.lookup(&ctx(Kind::FenceLang, "mer"), "", day());
        assert_eq!(l.items[0].insert, "mermaid");
        let l = s.lookup(&ctx(Kind::Date, ""), "", day());
        let v: Vec<(&str, &str)> = l
            .items
            .iter()
            .map(|c| (c.label.as_str(), c.insert.as_str()))
            .collect();
        assert_eq!(v[0], ("Today", "2026-11-17"));
        assert_eq!(v[1], ("Tomorrow", "2026-11-18"));
        assert_eq!(l.items[0].detail, "2026-11-17 · Tuesday");
        let l = s.lookup(&ctx(Kind::Date, "2026-11-2"), "", day());
        assert_eq!(labels(&l), ["Next Monday", "In a week"]);
    }

    #[test]
    fn headings_of_the_current_note_come_from_its_text_in_order() {
        let s = dex(&[("a.md", 1)], &[]);
        let text = "# One\n## Two\n```\n# no\n```\n## Three\n";
        let l = s.lookup(
            &ctx(
                Kind::Heading {
                    note: String::new(),
                },
                "",
            ),
            text,
            day(),
        );
        assert_eq!(labels(&l), ["One", "Two", "Three"]);
        let l = s.lookup(
            &ctx(
                Kind::Heading {
                    note: String::new(),
                },
                "thr",
            ),
            text,
            day(),
        );
        assert_eq!(labels(&l), ["Three"]);
    }

    #[test]
    fn headings_of_another_note_load_in_the_background_then_show() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Other.md"), "# Alpha\n## Beta\n").unwrap();
        let s = Shared::new();
        s.index.borrow_mut().set_dex(
            Some(d.path().to_path_buf()),
            &[nf("Other.md", 7)],
            Vec::new(),
        );
        let c = ctx(
            Kind::Heading {
                note: "other".into(),
            },
            "",
        );
        let first = s.lookup(&c, "", day());
        assert!(
            first.items.is_empty() && first.loading,
            "nothing yet, loading"
        );
        let mut got = Lookup::default();
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            got = s.lookup(&c, "", day());
            if !got.loading {
                break;
            }
        }
        assert_eq!(labels(&got), ["Alpha", "Beta"]);
        // An unknown note has nothing and is not loading.
        let none = s.lookup(
            &ctx(
                Kind::Heading {
                    note: "ghost".into(),
                },
                "",
            ),
            "",
            day(),
        );
        assert!(none.items.is_empty() && !none.loading);
    }

    #[test]
    fn embeds_list_images_first_with_the_shortest_unambiguous_name() {
        let d = tempfile::tempdir().unwrap();
        let w = |rel: &str| {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        w("assets/shot.png");
        w("assets/a/dup.png");
        w("assets/b/dup.png");
        w("drawings/flow.excalidraw");
        w("notes/Shot notes.md");
        let s = Shared::new();
        s.index.borrow_mut().set_dex(
            Some(d.path().to_path_buf()),
            &[nf("notes/Shot notes.md", 1)],
            Vec::new(),
        );
        let l = s.lookup(&ctx(Kind::Embed, "shot"), "", day());
        assert_eq!(labels(&l), ["shot.png", "Shot notes"], "{l:?}");
        assert_eq!(l.items[0].insert, "shot.png");
        assert_eq!(l.items[0].icon, Icon::Image);
        assert_eq!(
            l.items[1].insert, "Shot notes",
            "notes lose their extension"
        );
        let l = s.lookup(&ctx(Kind::Embed, "dup"), "", day());
        let ins: Vec<&str> = l.items.iter().map(|c| c.insert.as_str()).collect();
        assert!(
            ins.contains(&"a/dup.png") && ins.contains(&"b/dup.png"),
            "{ins:?}"
        );
        let l = s.lookup(&ctx(Kind::Embed, "flow"), "", day());
        assert_eq!(l.items[0].icon, Icon::Drawing);
        assert_eq!(l.items[0].insert, "flow.excalidraw");
        // Images come before drawings and notes when nothing is typed.
        let l = s.lookup(&ctx(Kind::Embed, ""), "", day());
        assert_eq!(l.items[0].icon, Icon::Image);
        assert_eq!(l.items.last().unwrap().icon, Icon::Note);
    }

    #[test]
    fn markdown_links_are_relative_to_the_open_note() {
        assert_eq!(relative_path("a/b", "a/b/c.md"), "c.md");
        assert_eq!(relative_path("a/b", "a/x.md"), "../x.md");
        assert_eq!(relative_path("a/b", "z/y.md"), "../../z/y.md");
        assert_eq!(relative_path("", "z/y.md"), "z/y.md");
        assert_eq!(relative_path("a", "a/a.md"), "a.md");
        let s = dex(
            &[("Area/Sub/me.md", 3), ("Area/other.md", 2), ("top.md", 1)],
            &[],
        );
        s.set_current(Some("Area/Sub/me.md".into()));
        let l = s.lookup(&ctx(Kind::MdLink, "oth"), "", day());
        assert_eq!(l.items[0].insert, "../other.md");
        let l = s.lookup(&ctx(Kind::MdLink, "../"), "", day());
        assert!(l.items.iter().any(|c| c.insert == "../other.md"));
        let l = s.lookup(&ctx(Kind::MdLink, ""), "", day());
        assert_eq!(l.items[0].insert, "me.md");
    }

    #[test]
    fn disabled_completion_returns_nothing() {
        let s = dex(&[("a.md", 1)], &[("t", 1)]);
        s.set_enabled(false);
        assert!(
            s.lookup(&ctx(Kind::Wikilink, "a"), "", day())
                .items
                .is_empty()
        );
        assert!(s.lookup(&ctx(Kind::Date, ""), "", day()).items.is_empty());
        s.set_enabled(true);
        assert!(
            !s.lookup(&ctx(Kind::Wikilink, "a"), "", day())
                .items
                .is_empty()
        );
    }

    #[test]
    fn shortest_unique_suffixes() {
        let all = ["a/b/x.png", "a/c/x.png", "y.png", "d/y.png"];
        assert_eq!(shortest_unique("a/b/x.png", &all), "b/x.png");
        assert_eq!(shortest_unique("a/c/x.png", &all), "c/x.png");
        assert_eq!(shortest_unique("only.png", &["only.png"]), "only.png");
    }
}
