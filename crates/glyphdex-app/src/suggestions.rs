//! The review queue of graph suggestions (docs/16 feature 6): the pure part.
//! No GPUI here, so it is tested on temp dexes and can run off the main thread.
//!
//! - "Find suggestions": [`mention_drafts`] and [`related_drafts`] compute
//!   proposals for the whole dex, [`store_drafts`] adds them to the store
//!   (duplicates and rejected pairs are dropped), [`find_suggestions`] does all.
//! - The list: [`ListFilter`], [`visible`], [`grouped`], [`highlight`].
//! - Accepting: [`plan_accept`] computes the new text of the source note
//!   without writing, so the caller can apply it through an editor session or
//!   straight to disk ([`Applied`], [`undo_on_disk`]).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::Path;

use glyphdex_core::archive::is_archived;
use glyphdex_core::links::resolve_link;
use glyphdex_core::vault::NoteFile;
use glyphdex_core::{Note, Vault};
use glyphdex_graph::accept::{accept_mention, accept_related};
use glyphdex_graph::mentions::{MentionFinder, MentionOptions, occurrences_of};
use glyphdex_graph::proposals::{
    CONFIDENCE_FLOOR, Kind, Origin, Proposal, ProposalDraft, ProposalStore, Status, normalize_ws,
    proposal_id, title_of,
};
use glyphdex_graph::similar::Similarity;

// ----- finding -------------------------------------------------------------

/// Cosine score from which two notes count as related. Measured on the
/// 602-note dex (3 per note): 0.2 gives 687 pairs, 0.3 gives 233, 0.4 gives
/// 93, 0.5 gives 52. 0.3 keeps the queue reviewable; at this score the
/// confidence below is 0.6, well above `CONFIDENCE_FLOOR`.
pub const RELATED_MIN_SCORE: f32 = 0.3;
/// Related notes proposed per note.
pub const RELATED_PER_NOTE: usize = 3;

/// Confidence of an unlinked mention, from simple features of the match:
/// start at 0.5; longer titles are more specific (+0.1 from 8 characters,
/// +0.1 more from 12; -0.1 under 5); a title of two or more words is rarely
/// an accident (+0.1); the text written exactly as the title, case included
/// (+0.1). Capped at 0.95: a computed match is never certain.
pub fn link_confidence(title: &str, written: &str) -> f32 {
    let chars = title.chars().count();
    let mut c = 0.5;
    if chars >= 8 {
        c += 0.1;
    }
    if chars >= 12 {
        c += 0.1;
    }
    if chars < 5 {
        c -= 0.1;
    }
    if title.split_whitespace().count() >= 2 {
        c += 0.1;
    }
    if written == title {
        c += 0.1;
    }
    f32::min(c, 0.95)
}

/// Confidence of a related pair: twice the cosine score, capped at 0.95.
pub fn related_confidence(score: f32) -> f32 {
    (score * 2.0).clamp(0.0, 0.95)
}

/// Unlinked mentions of the whole dex as `Link` drafts.
pub fn mention_drafts(vault: &Vault) -> Vec<ProposalDraft> {
    let finder = MentionFinder::build(vault, &MentionOptions::default());
    let mut texts: HashMap<String, String> = HashMap::new();
    finder
        .all()
        .iter()
        // Archived notes neither get nor give suggestions.
        .filter(|m| !is_archived(&m.source) && !is_archived(&m.target))
        .map(|m| {
            let text = texts
                .entry(m.source.clone())
                .or_insert_with(|| vault.read(&m.source).unwrap_or_default());
            let written = text.get(m.range.clone()).unwrap_or(&m.title);
            ProposalDraft {
                kind: Kind::Link,
                source: m.source.clone(),
                target: m.target.clone(),
                evidence: m.evidence.clone(),
                confidence: link_confidence(&m.title, written),
                origin: Origin::Computed,
                reason: None,
            }
        })
        .collect()
}

/// The first prose line long enough to say what the note is about, cut at 160
/// characters: a verbatim part of the note, used as the evidence of a related
/// proposal.
fn lead_line(text: &str) -> Option<String> {
    Note::parse(text)
        .prose_text()
        .lines()
        .map(str::trim)
        .find(|l| l.chars().count() >= 15 && !l.starts_with(['#', '|', '>', '{']))
        .map(|l| {
            l.chars()
                .take(160)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
}

/// Related notes of the whole dex as `Related` drafts: for each note its best
/// `per_note` neighbours with a score of at least `min_score`, unless either
/// note already links to the other, one direction per pair, and not when the
/// pair is already proposed as a link (a mention draft in `links`).
pub fn related_drafts(
    vault: &Vault,
    links: &[ProposalDraft],
    per_note: usize,
    min_score: f32,
) -> Vec<ProposalDraft> {
    let sim = Similarity::build(vault);
    let files = vault.scan().unwrap_or_default();
    let mut texts: HashMap<&str, String> = HashMap::new();
    let mut linked: HashSet<(usize, usize)> = HashSet::new();
    let index: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.rel.as_str(), i))
        .collect();
    for (i, f) in files.iter().enumerate() {
        let text = vault.read(&f.rel).unwrap_or_default();
        for l in &Note::parse(&text).links {
            if let Some(j) = resolve_link(&files, &l.target) {
                linked.insert((i, j));
                linked.insert((j, i));
            }
        }
        texts.insert(f.rel.as_str(), text);
    }
    let proposed: HashSet<(&str, &str)> = links
        .iter()
        .flat_map(|d| {
            [
                (d.source.as_str(), d.target.as_str()),
                (d.target.as_str(), d.source.as_str()),
            ]
        })
        .collect();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut out = Vec::new();
    for f in files.iter().filter(|f| !is_archived(&f.rel)) {
        let a = index[f.rel.as_str()];
        let Some(evidence) = lead_line(&texts[f.rel.as_str()]) else {
            continue;
        };
        for (other, score) in sim.related(&f.rel, per_note) {
            let Some(&b) = index.get(other.as_str()) else {
                continue;
            };
            if score < min_score
                || is_archived(&other)
                || linked.contains(&(a, b))
                || proposed.contains(&(f.rel.as_str(), other.as_str()))
                || !seen.insert((a.min(b), a.max(b)))
            {
                continue;
            }
            out.push(ProposalDraft {
                kind: Kind::Related,
                source: f.rel.clone(),
                target: other,
                evidence: evidence.clone(),
                confidence: related_confidence(score),
                origin: Origin::Computed,
                reason: None,
            });
        }
    }
    out
}

/// What a "Find suggestions" run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub mentions: usize,
    pub related: usize,
    /// Dropped because the user rejected the pair before.
    pub rejected: usize,
    /// Dropped as already proposed (pending or accepted).
    pub duplicates: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} mentions, {} related, {} skipped as rejected",
            self.mentions, self.related, self.rejected
        )?;
        if self.duplicates > 0 {
            write!(f, ", {} already proposed", self.duplicates)?;
        }
        Ok(())
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Adds computed drafts to the store. The drafts come from the detectors, so
/// their evidence and targets are already checked against the notes; what is
/// left to drop is what the store already knows.
pub fn store_drafts(store: &ProposalStore, drafts: Vec<ProposalDraft>) -> io::Result<Summary> {
    let view = store.view()?;
    let mut sum = Summary::default();
    let mut batch: Vec<Proposal> = Vec::new();
    for d in drafts {
        let id = proposal_id(d.kind, &d.source, &d.target);
        if view
            .rejected
            .contains(&(d.source.clone(), d.target.clone()))
        {
            sum.rejected += 1;
        } else {
            batch.push(Proposal {
                id,
                kind: d.kind,
                source: d.source,
                target: d.target,
                evidence: d.evidence.trim().to_string(),
                confidence: d.confidence,
                origin: d.origin,
                created_at: now(),
                status: Status::Pending,
                reason: d.reason,
            });
        }
    }
    // One lock and one disk sync for the whole run.
    let added = store.add_many(&batch)?;
    for (p, ok) in batch.iter().zip(added) {
        if !ok {
            sum.duplicates += 1;
        } else if p.kind == Kind::Related {
            sum.related += 1;
        } else {
            sum.mentions += 1;
        }
    }
    Ok(sum)
}

/// The whole run, blocking: mentions, related notes, the store. The app runs
/// the same three steps one by one to report progress; tests use this.
#[cfg(test)]
pub fn find_suggestions(vault: &Vault, store: &ProposalStore) -> io::Result<Summary> {
    let mut drafts = mention_drafts(vault);
    let related = related_drafts(vault, &drafts, RELATED_PER_NOTE, RELATED_MIN_SCORE);
    drafts.extend(related);
    store_drafts(store, drafts)
}

/// Pending proposals above the confidence floor, read without creating
/// anything: `None` when the dex has no proposal file yet.
pub fn pending_on_disk(root: &Path) -> Option<usize> {
    let file = root.join(".glyphdex").join("graph").join("proposals.jsonl");
    if !file.is_file() {
        return None;
    }
    let loaded = ProposalStore::open(root).ok()?.load().ok()?;
    Some(pending_count(&loaded.proposals))
}

pub fn pending_count(all: &[Proposal]) -> usize {
    all.iter()
        .filter(|p| p.status == Status::Pending && p.confidence >= CONFIDENCE_FLOOR)
        .count()
}

// ----- the list ------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginFilter {
    Any,
    Computed,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Source,
    Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListFilter {
    pub status: Status,
    pub kind: Option<Kind>,
    pub origin: OriginFilter,
    /// Rows below this confidence are hidden.
    pub floor: f32,
    /// Only proposals whose source note is in this folder (`""` is the root).
    pub folder: Option<String>,
}

impl Default for ListFilter {
    fn default() -> Self {
        ListFilter {
            status: Status::Pending,
            kind: None,
            origin: OriginFilter::Any,
            floor: CONFIDENCE_FLOOR,
            folder: None,
        }
    }
}

/// Folder of a vault path, `""` for the root.
pub fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(f, _)| f)
}

/// The proposals the filter lets through, best first.
pub fn visible<'a>(all: &'a [Proposal], f: &ListFilter) -> Vec<&'a Proposal> {
    let mut v: Vec<&Proposal> = all
        .iter()
        .filter(|p| p.status == f.status)
        .filter(|p| f.kind.is_none_or(|k| p.kind == k))
        .filter(|p| match f.origin {
            OriginFilter::Any => true,
            OriginFilter::Computed => p.origin == Origin::Computed,
            OriginFilter::Agent => matches!(p.origin, Origin::Agent { .. }),
        })
        .filter(|p| p.confidence >= f.floor)
        .filter(|p| {
            f.folder
                .as_deref()
                .is_none_or(|d| folder_of(&p.source) == d)
        })
        .collect();
    v.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| a.id.cmp(&b.id))
    });
    v
}

/// Below this confidence a pending suggestion counts as noise: a short title, a
/// lowercase match, or a weak similarity. "Reject low confidence" clears them.
pub const NOISE_BELOW: f32 = 0.7;

/// Ids of the pending proposals below [`NOISE_BELOW`], whatever the filters.
pub fn noise(all: &[Proposal]) -> Vec<String> {
    all.iter()
        .filter(|p| p.status == Status::Pending && p.confidence < NOISE_BELOW)
        .filter(|p| matches!(p.kind, Kind::Link | Kind::Related))
        .map(|p| p.id.clone())
        .collect()
}

/// Every source folder with at least one proposal, sorted.
pub fn folders(all: &[Proposal]) -> Vec<String> {
    let mut v: Vec<String> = all
        .iter()
        .map(|p| folder_of(&p.source).to_string())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Groups `rows` (already filtered and sorted) by source note or by kind. The
/// order inside a group is kept; groups are ordered by title or kind.
pub fn grouped<'a>(rows: &[&'a Proposal], by: Group) -> Vec<(String, Vec<&'a Proposal>)> {
    let key = |p: &Proposal| match by {
        Group::Source => title_of(&p.source).to_string(),
        Group::Kind => match p.kind {
            Kind::Link => "Links in text".to_string(),
            Kind::Related => "Related notes".to_string(),
            Kind::Entity => "New notes".to_string(),
            Kind::Tag => "Tags".to_string(),
        },
    };
    let mut groups: Vec<(String, Vec<&Proposal>)> = Vec::new();
    for p in rows {
        let k = key(p);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(p),
            None => groups.push((k, vec![p])),
        }
    }
    if by == Group::Source {
        groups.sort_by_key(|g| g.0.to_lowercase());
    }
    groups
}

pub fn origin_label(o: &Origin) -> String {
    match o {
        Origin::Computed => "computed".into(),
        Origin::Agent { agent, model } => format!("{agent} ({model})"),
    }
}

/// The evidence split around the matched text, with a few words of context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    pub before: String,
    pub matched: String,
    pub after: String,
}

const CONTEXT_WORDS: usize = 8;

fn last_words(s: &str, n: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let cut = words.len().saturating_sub(n);
    let lead = if cut > 0 { "\u{2026} " } else { "" };
    let tail = if s.ends_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    format!("{lead}{}{tail}", words[cut..].join(" "))
}

fn first_words(s: &str, n: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let head = if s.starts_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    let trail = if words.len() > n { " \u{2026}" } else { "" };
    format!("{head}{}{trail}", words[..words.len().min(n)].join(" "))
}

/// For a `Link`, the title (or its plural) found in the evidence is the match;
/// for anything else the evidence is shown whole, unmarked.
pub fn highlight(p: &Proposal) -> Highlight {
    let ev = p.evidence.as_str();
    let whole = || Highlight {
        before: first_words(ev, CONTEXT_WORDS * 2),
        matched: String::new(),
        after: String::new(),
    };
    if p.kind != Kind::Link {
        return whole();
    }
    let title = title_of(&p.target).to_lowercase();
    let lower = ev.to_lowercase();
    // Lowercasing may change byte lengths; only trust the position when the
    // lengths agree (otherwise show the evidence unmarked).
    if lower.len() != ev.len() {
        return whole();
    }
    let Some(at) = lower.find(&title) else {
        return whole();
    };
    let mut end = at + title.len();
    if lower[end..].starts_with('s') {
        end += 1;
    }
    let (Some(_), Some(_)) = (ev.get(..at), ev.get(end..)) else {
        return whole();
    };
    Highlight {
        before: last_words(&ev[..at], CONTEXT_WORDS),
        matched: ev[at..end].to_string(),
        after: first_words(&ev[end..], CONTEXT_WORDS),
    }
}

// ----- accepting -------------------------------------------------------------

/// What the user changed before accepting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    /// `Link`: the text shown for the link, written as `[[Title|alias]]`.
    pub alias: Option<String>,
    /// `Related`: the reason written after the link.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Planned {
    /// The note text after the change.
    Change(String),
    /// The note already has the link: nothing to write.
    NoChange,
    /// The proposal no longer applies; the text says why.
    Stale(String),
    /// This kind cannot be accepted here (tags, entities).
    Unsupported(Kind),
}

/// The text of the source note after accepting `p`, computed from `text` (the
/// note as it is now, in an editor or on disk) and the dex `files`. Mirrors
/// `glyphdex_graph::accept::apply_accept` without writing, so the caller
/// decides where the change goes. Only the intended lines change.
pub fn plan_accept(files: &[NoteFile], text: &str, p: &Proposal, edit: &Edit) -> Planned {
    if p.status != Status::Pending {
        return Planned::Stale(format!("the proposal is {:?}, not pending", p.status));
    }
    if !matches!(p.kind, Kind::Link | Kind::Related) {
        return Planned::Unsupported(p.kind);
    }
    let ev = normalize_ws(&p.evidence);
    if ev.is_empty() || !normalize_ws(text).contains(&ev) {
        return Planned::Stale("the evidence is no longer in the note".into());
    }
    if !files.iter().any(|f| f.rel == p.target) {
        return Planned::Stale(format!("target note '{}' no longer exists", p.target));
    }
    let title = title_of(&p.target);
    let linked = Note::parse(text)
        .links
        .iter()
        .any(|l| resolve_link(files, &l.target).is_some_and(|i| files[i].rel == p.target));
    if linked {
        return Planned::NoChange;
    }
    let updated = if p.kind == Kind::Link {
        let hit = occurrences_of(text, &p.target, title)
            .into_iter()
            .find(|m| {
                let e = normalize_ws(&m.evidence);
                e.contains(&ev) || ev.contains(&e)
            });
        let Some(mut m) = hit else {
            return Planned::Stale("the mention is no longer in the note".into());
        };
        m.source = p.source.clone();
        let alias = edit
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty());
        match alias {
            None => match accept_mention(text, &m) {
                Ok(t) => t,
                Err(e) => return Planned::Stale(e.to_string()),
            },
            Some(a) => {
                let line_start = text[..m.range.start].rfind('\n').map_or(0, |i| i + 1);
                let bar = if text[line_start..].trim_start().starts_with('|') {
                    "\\|"
                } else {
                    "|"
                };
                let link = if a == title {
                    format!("[[{title}]]")
                } else {
                    format!("[[{title}{bar}{a}]]")
                };
                format!("{}{}{}", &text[..m.range.start], link, &text[m.range.end..])
            }
        }
    } else {
        let reason = edit.reason.as_deref().or(p.reason.as_deref());
        accept_related(text, title, reason)
    };
    if updated == text {
        Planned::NoChange
    } else {
        Planned::Change(updated)
    }
}

/// One accepted change, kept for this session so it can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub id: String,
    pub source: String,
    pub original: String,
    pub updated: String,
    /// Accepts of one "Accept all" share a batch number.
    pub batch: usize,
}

/// Writes `a.original` back when the note on disk still equals `a.updated`.
pub fn undo_on_disk(vault: &Vault, a: &Applied) -> Result<(), String> {
    let now = vault.read(&a.source).map_err(|e| e.to_string())?;
    if now != a.updated {
        return Err(format!(
            "{} changed since the suggestion was accepted; left as it is",
            title_of(&a.source)
        ));
    }
    vault
        .write_atomic(&a.source, &a.original)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_graph::accept::{AcceptOutcome, apply_accept};

    fn dex(notes: &[(&str, &str)]) -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        for (rel, text) in notes {
            v.write_atomic(rel, text).unwrap();
        }
        (dir, v)
    }

    fn corpus() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "Design Tokens.md",
                "# Design Tokens\n\nTokens carry colors and spacing for the system.\n",
            ),
            (
                "a/Plan.md",
                "# Plan\n\nWe will adopt Design Tokens next quarter for all screens.\n",
            ),
            (
                "a/Gardening.md",
                "# Gardening\n\nTomatoes need sun and water every morning in summer.\n",
            ),
        ]
    }

    fn pending(store: &ProposalStore) -> Vec<Proposal> {
        store
            .list(&glyphdex_graph::proposals::Filter {
                status: Some(Status::Pending),
                include_low_confidence: true,
                ..Default::default()
            })
            .unwrap()
    }

    #[test]
    fn confidence_features() {
        let long = link_confidence("Design Tokens", "Design Tokens");
        assert!((long - 0.9).abs() < 1e-5, "{long}");
        assert!(link_confidence("Design Tokens", "design tokens") < long);
        assert!(link_confidence("Plan", "Plan") < link_confidence("Planning", "Planning"));
        assert!(link_confidence("Zed", "Zed") < link_confidence("Planning", "Planning"));
        assert_eq!(related_confidence(0.3), 0.6);
        assert_eq!(related_confidence(0.9), 0.95);
    }

    #[test]
    fn find_suggestions_adds_mentions_and_skips_rejected_ones() {
        let (dir, v) = dex(&corpus());
        let store = ProposalStore::open(dir.path()).unwrap();
        let sum = find_suggestions(&v, &store).unwrap();
        assert_eq!(sum.mentions, 1, "{sum}");
        let got = pending(&store);
        let link = got.iter().find(|p| p.kind == Kind::Link).unwrap();
        assert_eq!(link.source, "a/Plan.md");
        assert_eq!(link.target, "Design Tokens.md");
        assert!(link.evidence.contains("Design Tokens"));
        // A second run adds nothing.
        let again = find_suggestions(&v, &store).unwrap();
        assert_eq!((again.mentions, again.related), (0, 0));
        assert!(again.duplicates >= 1);
        // A rejected pair is not suggested again, even after a restart.
        assert!(store.set_status(&link.id, Status::Rejected, None).unwrap());
        drop(store);
        let store = ProposalStore::open(dir.path()).unwrap();
        let after = find_suggestions(&v, &store).unwrap();
        assert_eq!(after.mentions, 0);
        assert_eq!(after.rejected, 1, "{after}");
        assert!(after.to_string().contains("1 skipped as rejected"));
    }

    #[test]
    fn related_pairs_respect_threshold_links_and_direction() {
        let notes = [
            (
                "a.md",
                "Cockpit design system tokens angular components themes.\n",
            ),
            (
                "b.md",
                "Angular components for the cockpit design system tokens.\n",
            ),
            (
                "c.md",
                "Tomatoes grow in summer gardens with sun and water.\n",
            ),
            (
                "d.md",
                "Summer gardens: tomatoes need sun and water daily.\n",
            ),
            (
                "e.md",
                "Quarterly budget forecast spreadsheets and revenue planning.\n",
            ),
        ];
        let (_d, v) = dex(&notes);
        let got = related_drafts(&v, &[], 3, RELATED_MIN_SCORE);
        let pairs: Vec<(String, String)> = got
            .iter()
            .map(|d| (d.source.clone(), d.target.clone()))
            .collect();
        assert_eq!(pairs.len(), 2, "{pairs:?}");
        assert!(pairs.contains(&("a.md".into(), "b.md".into())));
        assert!(pairs.contains(&("c.md".into(), "d.md".into())));
        assert!(
            got.iter()
                .all(|d| d.kind == Kind::Related && d.evidence.len() >= 15)
        );
        // Nothing under a high threshold; nothing when already linked.
        assert!(related_drafts(&v, &[], 3, 1.01).is_empty());
        let mut linked = notes.to_vec();
        linked[0].1 = "Cockpit design system tokens angular components themes [[b]].\n";
        let (_d2, v2) = dex(&linked);
        let got2 = related_drafts(&v2, &[], 3, RELATED_MIN_SCORE);
        assert!(
            !got2
                .iter()
                .any(|d| d.source == "a.md" || d.target == "a.md")
        );
        // A pair already proposed as a link is not proposed as related.
        let link = ProposalDraft {
            kind: Kind::Link,
            source: "b.md".into(),
            target: "a.md".into(),
            evidence: String::new(),
            confidence: 0.9,
            origin: Origin::Computed,
            reason: None,
        };
        let got3 = related_drafts(&v, &[link], 3, RELATED_MIN_SCORE);
        assert!(
            !got3
                .iter()
                .any(|d| d.source == "a.md" || d.source == "b.md")
        );
    }

    #[test]
    fn the_list_filters_and_groups() {
        let mk = |id: &str, kind, src: &str, conf: f32, origin: Origin, status| Proposal {
            id: id.into(),
            kind,
            source: src.into(),
            target: "T.md".into(),
            evidence: "e".into(),
            confidence: conf,
            origin,
            created_at: String::new(),
            status,
            reason: None,
        };
        let agent = Origin::Agent {
            agent: "kiro".into(),
            model: "m".into(),
        };
        let all = vec![
            mk(
                "1",
                Kind::Link,
                "a/X.md",
                0.9,
                Origin::Computed,
                Status::Pending,
            ),
            mk(
                "2",
                Kind::Related,
                "a/Y.md",
                0.5,
                Origin::Computed,
                Status::Pending,
            ),
            mk(
                "3",
                Kind::Link,
                "b/Z.md",
                0.8,
                agent.clone(),
                Status::Pending,
            ),
            mk(
                "4",
                Kind::Link,
                "Root.md",
                0.1,
                Origin::Computed,
                Status::Pending,
            ),
            mk(
                "5",
                Kind::Link,
                "a/W.md",
                0.7,
                Origin::Computed,
                Status::Accepted,
            ),
            mk(
                "6",
                Kind::Link,
                "a/V.md",
                0.7,
                Origin::Computed,
                Status::Rejected,
            ),
        ];
        let ids = |f: &ListFilter| -> Vec<String> {
            visible(&all, f).iter().map(|p| p.id.clone()).collect()
        };
        let base = ListFilter::default();
        assert_eq!(ids(&base), ["1", "3", "2"], "floor hides 4, best first");
        assert_eq!(pending_count(&all), 3);
        let low = ListFilter {
            floor: 0.0,
            ..base.clone()
        };
        assert_eq!(ids(&low), ["1", "3", "2", "4"]);
        let related = ListFilter {
            kind: Some(Kind::Related),
            ..base.clone()
        };
        assert_eq!(ids(&related), ["2"]);
        let agents = ListFilter {
            origin: OriginFilter::Agent,
            ..base.clone()
        };
        assert_eq!(ids(&agents), ["3"]);
        let comp = ListFilter {
            origin: OriginFilter::Computed,
            ..base.clone()
        };
        assert_eq!(ids(&comp), ["1", "2"]);
        let folder = ListFilter {
            folder: Some("a".into()),
            ..base.clone()
        };
        assert_eq!(ids(&folder), ["1", "2"]);
        let root = ListFilter {
            folder: Some(String::new()),
            floor: 0.0,
            ..base.clone()
        };
        assert_eq!(ids(&root), ["4"]);
        let acc = ListFilter {
            status: Status::Accepted,
            ..base.clone()
        };
        assert_eq!(ids(&acc), ["5"]);
        let rej = ListFilter {
            status: Status::Rejected,
            ..base.clone()
        };
        assert_eq!(ids(&rej), ["6"]);
        assert_eq!(folders(&all), ["", "a", "b"]);
        let rows = visible(&all, &base);
        let by_src = grouped(&rows, Group::Source);
        assert_eq!(
            by_src.iter().map(|(g, _)| g.as_str()).collect::<Vec<_>>(),
            ["X", "Y", "Z"]
        );
        let by_kind = grouped(&rows, Group::Kind);
        assert_eq!(by_kind[0].0, "Links in text");
        assert_eq!(by_kind[0].1.len(), 2);
        assert_eq!(by_kind[1].0, "Related notes");
    }

    #[test]
    fn highlight_marks_the_title_with_context() {
        let p = Proposal {
            id: "i".into(),
            kind: Kind::Link,
            source: "a.md".into(),
            target: "Design Tokens.md".into(),
            evidence: "one two three four five six seven eight nine ten design tokens eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".into(),
            confidence: 0.9,
            origin: Origin::Computed,
            created_at: String::new(),
            status: Status::Pending,
            reason: None,
        };
        let h = highlight(&p);
        assert_eq!(h.matched, "design tokens");
        assert!(
            h.before.starts_with("\u{2026} ") && h.before.ends_with("ten "),
            "{h:?}"
        );
        assert!(
            h.after.starts_with(" eleven") && h.after.ends_with('\u{2026}'),
            "{h:?}"
        );
        let rel = Proposal {
            kind: Kind::Related,
            ..p
        };
        assert!(highlight(&rel).matched.is_empty());
    }

    fn proposal_for(v: &Vault, store: &ProposalStore, kind: Kind) -> Proposal {
        find_suggestions(v, store).unwrap();
        store
            .load()
            .unwrap()
            .proposals
            .into_iter()
            .find(|p| p.kind == kind)
            .unwrap()
    }

    #[test]
    fn plan_matches_apply_accept_byte_for_byte() {
        let (dir, v) = dex(&corpus());
        let store = ProposalStore::open(dir.path()).unwrap();
        let p = proposal_for(&v, &store, Kind::Link);
        let files = v.scan().unwrap();
        let text = v.read(&p.source).unwrap();
        let Planned::Change(planned) = plan_accept(&files, &text, &p, &Edit::default()) else {
            panic!("expected a change");
        };
        assert_eq!(
            planned,
            "# Plan\n\nWe will adopt [[Design Tokens]] next quarter for all screens.\n"
        );
        let AcceptOutcome::Applied { updated, .. } = apply_accept(&v, &store, &p).unwrap() else {
            panic!("expected applied");
        };
        assert_eq!(planned, updated);
    }

    #[test]
    fn plan_edits_alias_and_reason_and_detects_stale_proposals() {
        let (dir, v) = dex(&corpus());
        let store = ProposalStore::open(dir.path()).unwrap();
        let p = proposal_for(&v, &store, Kind::Link);
        let files = v.scan().unwrap();
        let text = v.read(&p.source).unwrap();
        let alias = Edit {
            alias: Some("the tokens".into()),
            reason: None,
        };
        let Planned::Change(t) = plan_accept(&files, &text, &p, &alias) else {
            panic!()
        };
        assert!(t.contains("adopt [[Design Tokens|the tokens]] next"), "{t}");
        // The evidence changed under the proposal: stale, nothing planned.
        let edited = text.replace("adopt Design Tokens next", "drop it");
        assert!(matches!(
            plan_accept(&files, &edited, &p, &Edit::default()),
            Planned::Stale(_)
        ));
        // Already linked: no change.
        let linked = format!("{text}\nSee [[Design Tokens]].\n");
        assert_eq!(
            plan_accept(&files, &linked, &p, &Edit::default()),
            Planned::NoChange
        );
        // Target gone: stale.
        let none: Vec<NoteFile> = files
            .iter()
            .filter(|f| f.rel != p.target)
            .cloned()
            .collect();
        assert!(matches!(
            plan_accept(&none, &text, &p, &Edit::default()),
            Planned::Stale(_)
        ));
        // Related: the reason edit lands after the link.
        let rel = Proposal {
            kind: Kind::Related,
            id: "r".into(),
            source: "a/Gardening.md".into(),
            target: "Design Tokens.md".into(),
            evidence: "Tomatoes need sun".into(),
            ..p.clone()
        };
        let g = v.read("a/Gardening.md").unwrap();
        let reason = Edit {
            alias: None,
            reason: Some("both short".into()),
        };
        let Planned::Change(t) = plan_accept(&files, &g, &rel, &reason) else {
            panic!()
        };
        assert!(
            t.ends_with("\n## Related\n- [[Design Tokens]] both short\n"),
            "{t}"
        );
        // Tags and entities are not accepted here.
        let tag = Proposal {
            kind: Kind::Tag,
            ..rel
        };
        assert_eq!(
            plan_accept(&files, &g, &tag, &Edit::default()),
            Planned::Unsupported(Kind::Tag)
        );
    }

    #[test]
    fn undo_restores_the_bytes_and_refuses_a_changed_note() {
        let (_d, v) = dex(&[("n.md", "hello\n")]);
        let a = Applied {
            id: "x".into(),
            source: "n.md".into(),
            original: "hello\n".into(),
            updated: "hello [[x]]\n".into(),
            batch: 0,
        };
        v.write_atomic("n.md", &a.updated).unwrap();
        undo_on_disk(&v, &a).unwrap();
        assert_eq!(v.read("n.md").unwrap(), "hello\n");
        v.write_atomic("n.md", "edited meanwhile\n").unwrap();
        assert!(undo_on_disk(&v, &a).is_err());
        assert_eq!(v.read("n.md").unwrap(), "edited meanwhile\n");
    }

    #[test]
    fn pending_on_disk_reads_without_creating() {
        let (dir, v) = dex(&corpus());
        assert_eq!(pending_on_disk(dir.path()), None);
        assert!(!dir.path().join(".glyphdex").exists());
        let store = ProposalStore::open(dir.path()).unwrap();
        find_suggestions(&v, &store).unwrap();
        assert!(pending_on_disk(dir.path()).unwrap() >= 1);
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let (p, d) = (e.path(), to.join(e.file_name()));
            if p.is_dir() {
                copy_dir(&p, &d);
            } else {
                std::fs::copy(&p, &d).unwrap();
            }
        }
    }

    /// On a temp copy of the dex copy (`$KIROCREW_SCRATCH/dex-copy`, never
    /// written): a whole run finishes, adds proposals, and changes no note.
    #[test]
    fn a_whole_run_on_the_dex_copy_changes_no_note() {
        let Some(root) = std::env::var_os("KIROCREW_SCRATCH")
            .map(|s| Path::new(&s).join("dex-copy"))
            .filter(|p| p.is_dir())
        else {
            eprintln!("skipped: KIROCREW_SCRATCH/dex-copy not found");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        copy_dir(&root, tmp.path());
        // A copy of a dex that was used in the app has its own proposals: start clean.
        let _ = std::fs::remove_dir_all(tmp.path().join(".glyphdex").join("graph"));
        let v = Vault::open(tmp.path()).unwrap();
        let files = v.scan().unwrap();
        let before: Vec<String> = files.iter().map(|f| v.read(&f.rel).unwrap()).collect();
        let store = ProposalStore::open(tmp.path()).unwrap();
        let t = std::time::Instant::now();
        let sum = find_suggestions(&v, &store).unwrap();
        eprintln!("{} notes: {sum} in {:?}", files.len(), t.elapsed());
        assert!(sum.mentions + sum.related > 0);
        let after: Vec<String> = files.iter().map(|f| v.read(&f.rel).unwrap()).collect();
        assert_eq!(before, after, "finding never edits a note");
        let again = find_suggestions(&v, &store).unwrap();
        assert_eq!((again.mentions, again.related), (0, 0));
    }
}
