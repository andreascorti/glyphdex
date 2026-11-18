//! Insights (docs/16 feature 8): named clusters, gaps and missing notes, a
//! meeting timeline and overview statistics. Pure and deterministic: the same
//! graph and texts give the same output, so names are stable between runs.
//! Nothing here writes to a note; the one file written is the small growth
//! snapshot, in a directory the caller chooses (never the dex).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use glyphdex_core::{Note, Vault};
use serde::{Deserialize, Serialize};

use crate::build::{BuildOptions, build_graph};
use crate::lists::orphans_without_meetings;
use crate::mentions::{load_texts, masked};
use crate::metrics::Metrics;
use crate::model::{EdgeKind, Graph, NodeId, NodeKind, Status};
use crate::similar::tokenize;

/// Edges that say something about content (not folder or tag structure) and
/// are not rejected.
fn is_content(e: &crate::model::Edge) -> bool {
    !matches!(e.kind, EdgeKind::Folder | EdgeKind::Tag) && e.status != Status::Rejected
}

fn is_note(g: &Graph, id: NodeId) -> bool {
    g.node(id).kind == NodeKind::Note
}

// ----- TF-IDF corpus -----------------------------------------------------------

/// TF-IDF vectors of every note's prose, used to name clusters and to compare
/// their centroids.
pub struct Corpus {
    index: HashMap<String, usize>,
    terms: Vec<String>,
    /// Notes containing each term.
    df: Vec<u32>,
    /// Per document: sorted `(term, weight)`, L2 normalised.
    docs: Vec<Vec<(u32, f32)>>,
}

impl Corpus {
    /// `texts` are `(path, raw note text)`. Terms in one note only, or in more
    /// than half of them, do not discriminate and are ignored.
    pub fn new(texts: &[(String, String)]) -> Corpus {
        let n = texts.len();
        let mut ids: HashMap<String, u32> = HashMap::new();
        let mut terms: Vec<String> = Vec::new();
        let mut df: HashMap<u32, u32> = HashMap::new();
        let mut tfs: Vec<HashMap<u32, u32>> = Vec::with_capacity(n);
        for (_, text) in texts {
            let mut tf: HashMap<u32, u32> = HashMap::new();
            for tok in tokenize(&prose(text)) {
                let id = *ids.entry(tok.clone()).or_insert_with(|| {
                    terms.push(tok);
                    (terms.len() - 1) as u32
                });
                *tf.entry(id).or_default() += 1;
            }
            for &t in tf.keys() {
                *df.entry(t).or_default() += 1;
            }
            tfs.push(tf);
        }
        let df_by_term: Vec<u32> = (0..terms.len() as u32)
            .map(|t| df.get(&t).copied().unwrap_or(0))
            .collect();
        let max_df = if n >= 10 { n as u32 / 2 } else { n as u32 };
        let docs = tfs
            .iter()
            .map(|tf| {
                let mut v: Vec<(u32, f32)> = tf
                    .iter()
                    .filter(|(t, _)| (2..=max_df).contains(&df[t]))
                    .map(|(&t, &c)| {
                        let idf = (n as f32 / df[&t] as f32).ln() + 1.0;
                        (t, (1.0 + (c as f32).ln()) * idf)
                    })
                    .collect();
                v.sort_by_key(|&(t, _)| t);
                normalise(&mut v);
                v
            })
            .collect();
        let index = texts
            .iter()
            .enumerate()
            .map(|(i, (p, _))| (p.clone(), i))
            .collect();
        Corpus {
            index,
            terms,
            df: df_by_term,
            docs,
        }
    }

    /// Sum of the documents' vectors, normalised.
    fn centroid(&self, docs: &[usize]) -> Vec<(u32, f32)> {
        let mut sum: BTreeMap<u32, f32> = BTreeMap::new();
        for &d in docs {
            for &(t, w) in &self.docs[d] {
                *sum.entry(t).or_default() += w;
            }
        }
        let mut v: Vec<(u32, f32)> = sum.into_iter().collect();
        normalise(&mut v);
        v
    }

    fn term(&self, t: u32) -> &str {
        &self.terms[t as usize]
    }

    /// The `k` heaviest terms of a vector, ties by term text.
    fn top_terms(&self, v: &[(u32, f32)], k: usize) -> Vec<String> {
        self.rank(v.to_vec(), k)
    }

    /// Terms that describe a group of notes: the centroid weight times the
    /// share of the term's notes that are in the group (a word spread over the
    /// whole dex loses to one the group owns) and the root of the share of the
    /// group's notes that use it (a word of two notes loses to a shared one). Needs the
    /// term in at least two of the group's notes (one for a group of one).
    fn describe(&self, docs: &[usize], k: usize) -> Vec<String> {
        let mut cdf: HashMap<u32, u32> = HashMap::new();
        for &d in docs {
            for &(t, _) in &self.docs[d] {
                *cdf.entry(t).or_default() += 1;
            }
        }
        let need = if docs.len() > 1 { 2 } else { 1 };
        let scored = self
            .centroid(docs)
            .into_iter()
            .filter(|&(t, _)| cdf[&t] >= need)
            .map(|(t, w)| {
                let own = cdf[&t] as f32;
                // Owned by the group, and spread over a fair part of it.
                (
                    t,
                    w * own / self.df[t as usize].max(1) as f32 * (own / docs.len() as f32).sqrt(),
                )
            })
            .collect();
        self.rank(scored, k)
    }

    fn rank(&self, mut v: Vec<(u32, f32)>, k: usize) -> Vec<String> {
        v.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.term(a.0).cmp(self.term(b.0)))
        });
        v.into_iter()
            .take(k)
            .map(|(t, _)| self.term(t).to_string())
            .collect()
    }
}

/// The note text a person reads: no frontmatter, code, links, URLs or HTML.
fn prose(text: &str) -> String {
    let note = Note::parse(text);
    let m = masked(text, &note);
    // A lossy mask means shifted offsets; the plain prose is still right.
    if m.len() == text.len() {
        m.replace('\u{1}', " ")
    } else {
        note.prose_text()
    }
}

fn normalise(v: &mut [(u32, f32)]) {
    let norm = v.iter().map(|&(_, w)| w * w).sum::<f32>().sqrt();
    if norm > 0.0 {
        for e in v {
            e.1 /= norm;
        }
    }
}

fn cosine(a: &[(u32, f32)], b: &[(u32, f32)]) -> f32 {
    let (mut i, mut j, mut s) = (0, 0, 0.0);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                s += a[i].1 * b[j].1;
                i += 1;
                j += 1;
            }
        }
    }
    s
}

// ----- clusters ----------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ClusterOptions {
    /// Merge until at most this many clusters remain (when the size cap allows).
    pub target_max: usize,
    /// Smaller groups are merged into their best connected neighbour.
    pub min_size: usize,
    /// A merge never makes a cluster larger than this share of all notes
    /// (except to reach `min_size`).
    pub max_fraction: f32,
    /// A hub names its cluster when it has at least this many note links.
    pub hub_min_degree: u32,
    pub top_terms: usize,
}

impl Default for ClusterOptions {
    fn default() -> Self {
        ClusterOptions {
            target_max: 22,
            min_size: 6,
            max_fraction: 0.3,
            hub_min_degree: 3,
            top_terms: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    /// Position in the returned list (largest first, `loose` last).
    pub id: usize,
    /// Note nodes, ordered by node id (so by path).
    pub members: Vec<NodeId>,
    pub name: String,
    pub top_terms: Vec<String>,
    /// The most linked member (by note to note links), if any has a link.
    pub hub: Option<NodeId>,
    /// Content links between two members.
    pub internal_edges: u32,
    /// Content links from a member to a note of another cluster.
    pub external_edges: u32,
    /// The leftover group of small notes nothing connects to a cluster.
    pub loose: bool,
}

fn folder_leaf(folder: &str) -> &str {
    folder.rsplit('/').next().unwrap_or(folder)
}

/// Coarse clusters: the fine label propagation communities of `m` merged by
/// shared edge weight (all edges count, folders too), smallest first until
/// every group has `min_size` notes, then the most strongly tied pair until at
/// most `target_max` remain. Ties break on the lowest index, so it is
/// deterministic.
pub fn clusters(g: &Graph, m: &Metrics, corpus: &Corpus, o: &ClusterOptions) -> Vec<Cluster> {
    // Groups start as the communities. Those without a note (folders, tags,
    // ghosts) only carry weight: phase 1 folds them into a neighbour.
    let mut group_of_comm: BTreeMap<u32, usize> = BTreeMap::new();
    let mut groups: Vec<Option<Vec<NodeId>>> = Vec::new();
    for n in &g.nodes {
        let c = m.community[n.id.index()];
        let gi = *group_of_comm.entry(c).or_insert_with(|| {
            groups.push(Some(Vec::new()));
            groups.len() - 1
        });
        if n.kind == NodeKind::Note {
            groups[gi].as_mut().expect("alive").push(n.id);
        }
    }
    let total: usize = groups.iter().flatten().map(Vec::len).sum();
    let mut weights: BTreeMap<(usize, usize), f32> = BTreeMap::new();
    for e in g.edges.iter().filter(|e| e.status != Status::Rejected) {
        let (Some(&a), Some(&b)) = (
            group_of_comm.get(&m.community[e.source.index()]),
            group_of_comm.get(&m.community[e.target.index()]),
        ) else {
            continue;
        };
        if a != b {
            *weights.entry((a.min(b), a.max(b))).or_default() += e.weight;
        }
    }
    let size = |groups: &[Option<Vec<NodeId>>], i: usize| groups[i].as_ref().map_or(0, Vec::len);
    let merge = |groups: &mut Vec<Option<Vec<NodeId>>>,
                 weights: &mut BTreeMap<(usize, usize), f32>,
                 a: usize,
                 b: usize| {
        let moved = groups[b].take().expect("alive");
        groups[a].as_mut().expect("alive").extend(moved);
        let old = std::mem::take(weights);
        for ((x, y), w) in old {
            let (x, y) = (if x == b { a } else { x }, if y == b { a } else { y });
            if x != y {
                *weights.entry((x.min(y), x.max(y))).or_default() += w;
            }
        }
    };
    let neighbours = |weights: &BTreeMap<(usize, usize), f32>, i: usize| -> Vec<(usize, f32)> {
        weights
            .iter()
            .filter_map(|(&(x, y), &w)| {
                (x == i)
                    .then_some((y, w))
                    .or_else(|| (y == i).then_some((x, w)))
            })
            .collect()
    };

    // Phase 1: absorb small groups into their strongest neighbour.
    loop {
        let mut small: Vec<(usize, usize)> = (0..groups.len())
            .filter(|&i| groups[i].is_some() && size(&groups, i) < o.min_size)
            .map(|i| (size(&groups, i), i))
            .collect();
        small.sort();
        let pick = small.into_iter().find_map(|(_, i)| {
            neighbours(&weights, i)
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                .map(|(j, _)| (i, j))
        });
        let Some((i, j)) = pick else { break };
        merge(&mut groups, &mut weights, i.min(j), i.max(j));
    }

    // Phase 2: merge the most tied pair while there are too many clusters.
    let cap = ((o.max_fraction * total as f32) as usize).max(o.min_size);
    loop {
        let alive = groups
            .iter()
            .flatten()
            .filter(|g| g.len() >= o.min_size)
            .count();
        if alive <= o.target_max {
            break;
        }
        let best = weights
            .iter()
            .filter(|&(&(a, b), _)| {
                size(&groups, a) >= o.min_size
                    && size(&groups, b) >= o.min_size
                    && size(&groups, a) + size(&groups, b) <= cap
            })
            .map(|(&(a, b), &w)| {
                let s = w / ((size(&groups, a) * size(&groups, b)) as f32).sqrt();
                (s, a, b)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0).then(y.1.cmp(&x.1)).then(y.2.cmp(&x.2)));
        let Some((_, a, b)) = best else { break };
        merge(&mut groups, &mut weights, a, b);
    }

    // Whatever is still below `min_size` has no neighbour: one loose cluster.
    let mut loose: Vec<NodeId> = Vec::new();
    let mut real: Vec<Vec<NodeId>> = Vec::new();
    for mut members in groups.into_iter().flatten() {
        members.sort();
        if members.len() < o.min_size {
            loose.extend(members);
        } else {
            real.push(members);
        }
    }
    loose.sort();
    real.sort_by(|a, b| {
        b.len()
            .cmp(&a.len())
            .then_with(|| path_of(g, a[0]).cmp(path_of(g, b[0])))
    });
    let n_real = real.len();
    if !loose.is_empty() {
        real.push(loose);
    }

    // Content links per note and per cluster.
    let mut cluster_of = vec![usize::MAX; g.nodes.len()];
    for (ci, members) in real.iter().enumerate() {
        for &n in members {
            cluster_of[n.index()] = ci;
        }
    }
    let mut note_deg = vec![0u32; g.nodes.len()];
    let mut internal = vec![0u32; real.len()];
    let mut external = vec![0u32; real.len()];
    for e in g.edges.iter().filter(|e| is_content(e)) {
        if e.source == e.target || !is_note(g, e.source) || !is_note(g, e.target) {
            continue;
        }
        note_deg[e.source.index()] += 1;
        note_deg[e.target.index()] += 1;
        let (a, b) = (cluster_of[e.source.index()], cluster_of[e.target.index()]);
        if a == b {
            internal[a] += 1;
        } else {
            external[a] += 1;
            external[b] += 1;
        }
    }

    let mut used: BTreeMap<String, u32> = BTreeMap::new();
    real.iter()
        .enumerate()
        .map(|(ci, members)| {
            let is_loose = ci >= n_real;
            let docs: Vec<usize> = members
                .iter()
                .filter_map(|&n| g.node(n).path.as_ref().and_then(|p| corpus.index.get(p)))
                .copied()
                .collect();
            let top_terms = corpus.describe(&docs, o.top_terms);
            let hub = members
                .iter()
                .copied()
                .filter(|n| note_deg[n.index()] > 0)
                .max_by(|a, b| {
                    note_deg[a.index()]
                        .cmp(&note_deg[b.index()])
                        .then_with(|| path_of(g, *b).cmp(path_of(g, *a)))
                });
            let base = if is_loose {
                "Unconnected notes".to_string()
            } else {
                name_for(g, members, hub, &note_deg, &top_terms, o)
            };
            let count = used.entry(base.clone()).or_default();
            *count += 1;
            let name = if *count == 1 {
                base
            } else {
                format!("{base} ({count})")
            };
            Cluster {
                id: ci,
                members: members.clone(),
                name,
                top_terms,
                hub,
                internal_edges: internal[ci],
                external_edges: external[ci],
                loose: is_loose,
            }
        })
        .collect()
}

fn path_of(g: &Graph, id: NodeId) -> &str {
    g.node(id).path.as_deref().unwrap_or("")
}

fn name_for(
    g: &Graph,
    members: &[NodeId],
    hub: Option<NodeId>,
    note_deg: &[u32],
    terms: &[String],
    o: &ClusterOptions,
) -> String {
    if let Some(h) = hub
        && note_deg[h.index()] >= o.hub_min_degree
    {
        return g.node(h).label.clone();
    }
    let mut by_folder: BTreeMap<&str, usize> = BTreeMap::new();
    for &n in members {
        *by_folder.entry(g.node(n).folder.as_str()).or_default() += 1;
    }
    let dominant = by_folder
        .iter()
        .filter(|(f, _)| !f.is_empty())
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .filter(|&(_, &c)| c * 2 >= members.len())
        .map(|(f, _)| folder_leaf(f).to_string());
    let words = terms.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    match (dominant, words.is_empty()) {
        (Some(f), false) => format!("{f}: {words}"),
        (Some(f), true) => f,
        (None, false) => words,
        (None, true) => g.node(members[0]).label.clone(),
    }
}

// ----- gaps: clusters that never link ------------------------------------------

/// Two clusters about similar things with no link between them.
#[derive(Debug, Clone, PartialEq)]
pub struct ClusterGap {
    /// Indexes into the cluster list.
    pub a: usize,
    pub b: usize,
    /// Cosine of the centroids, 0..1.
    pub similarity: f32,
    /// Terms both clusters weigh heavily.
    pub shared_terms: Vec<String>,
}

/// Pairs of real (not loose) clusters whose centroid cosine is at least
/// `min_similarity` and that share no content link, most similar first, at
/// most `max` of them.
pub fn cluster_gaps(
    g: &Graph,
    clusters: &[Cluster],
    corpus: &Corpus,
    min_similarity: f32,
    max: usize,
) -> Vec<ClusterGap> {
    let mut cluster_of = vec![usize::MAX; g.nodes.len()];
    for c in clusters {
        for &n in &c.members {
            cluster_of[n.index()] = c.id;
        }
    }
    let mut linked: BTreeSet<(usize, usize)> = BTreeSet::new();
    for e in g.edges.iter().filter(|e| is_content(e)) {
        let (a, b) = (cluster_of[e.source.index()], cluster_of[e.target.index()]);
        if a != b && a != usize::MAX && b != usize::MAX {
            linked.insert((a.min(b), a.max(b)));
        }
    }
    let centroids: Vec<Vec<(u32, f32)>> = clusters
        .iter()
        .map(|c| {
            let docs: Vec<usize> = c
                .members
                .iter()
                .filter_map(|&n| g.node(n).path.as_ref().and_then(|p| corpus.index.get(p)))
                .copied()
                .collect();
            corpus.centroid(&docs)
        })
        .collect();
    let mut out = Vec::new();
    for a in clusters.iter().filter(|c| !c.loose) {
        for b in clusters.iter().filter(|c| !c.loose && c.id > a.id) {
            if linked.contains(&(a.id, b.id)) {
                continue;
            }
            let similarity = cosine(&centroids[a.id], &centroids[b.id]);
            if similarity >= min_similarity {
                let mut both: Vec<(u32, f32)> = Vec::new();
                let (x, y) = (&centroids[a.id], &centroids[b.id]);
                for &(t, w) in x {
                    if let Ok(i) = y.binary_search_by_key(&t, |e| e.0) {
                        both.push((t, w * y[i].1));
                    }
                }
                out.push(ClusterGap {
                    a: a.id,
                    b: b.id,
                    similarity,
                    shared_terms: corpus.top_terms(&both, 3),
                });
            }
        }
    }
    out.sort_by(|p, q| {
        q.similarity
            .total_cmp(&p.similarity)
            .then(p.a.cmp(&q.a))
            .then(p.b.cmp(&q.b))
    });
    out.truncate(max);
    out
}

// ----- gaps: missing notes (hubs without a note) -------------------------------

#[derive(Debug, Clone)]
pub struct EntityOptions {
    /// A candidate must appear in at least this many notes.
    pub min_notes: usize,
    /// Longest phrase, in words.
    pub max_words: usize,
    pub max_results: usize,
}

impl Default for EntityOptions {
    fn default() -> Self {
        EntityOptions {
            min_notes: 4,
            max_words: 3,
            max_results: 100,
        }
    }
}

/// A name that many notes mention and no note carries as its title.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityCandidate {
    pub name: String,
    /// Paths of the notes that mention it, sorted.
    pub notes: Vec<String>,
    /// The note the evidence comes from.
    pub evidence_note: String,
    /// One sentence of `evidence_note`, verbatim (so a proposal validates).
    pub evidence: String,
}

/// Capitalised words that are not names: months and weekdays (English and
/// French), and labels that open lines of meeting notes.
const NOT_NAMES: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "janvier",
    "fevrier",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "aout",
    "septembre",
    "octobre",
    "novembre",
    "decembre",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "lundi",
    "mardi",
    "mercredi",
    "jeudi",
    "vendredi",
    "samedi",
    "dimanche",
    "todo",
    "tbd",
    "fyi",
    "note",
    "notes",
    "meeting",
    "agenda",
    "attendees",
    "action",
    "actions",
    "summary",
    "context",
    "goal",
    "goals",
    "decision",
    "decisions",
    "question",
    "questions",
    "ok",
    "yes",
    "no",
    "none",
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
    "creator",
    "drawing",
    "saving",
    "excalidraw",
];

/// Tech acronyms every dex uses; they are vocabulary, not entities.
const COMMON_ACRONYMS: &[&str] = &[
    "AI", "API", "CD", "CDN", "CI", "CLI", "CORS", "CPU", "CSP", "CSRF", "CSS", "DNS", "DOM",
    "FQDN", "HTML", "HTTP", "HTTPS", "ID", "IP", "ISO", "JS", "JSON", "KPI", "LLM", "MD", "MIT",
    "OK", "OS", "PAAS", "PDF", "PII", "PM", "PO", "PR", "QA", "REST", "RFC", "SAAS", "SDK", "SLA",
    "SPA", "SQL", "SRE", "SSE", "SSG", "SSH", "SSL", "SSO", "SSR", "TLS", "TS", "TTL", "TBC",
    "ROI", "GA", "FE", "BE", "NFR", "UI", "UK", "URL", "US", "UX", "VPN", "WAF", "XML", "XSS",
    "YAML",
];

/// `APIs` and `UIs` are the acronym, plural.
fn canonical(name: &str) -> String {
    match name.strip_suffix('s') {
        Some(base)
            if base.chars().count() >= 2
                && base.chars().all(|c| c.is_uppercase() || c.is_ascii_digit()) =>
        {
            base.to_string()
        }
        _ => name.to_string(),
    }
}

struct Word {
    start: usize,
    end: usize,
}

/// Maximal alphanumeric runs, a `-` before a capital or digit and a `_` before
/// an alphanumeric staying inside (`AG-UI`, `DF_CATALOG`). Masked bytes are never alphanumeric.
fn words(s: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start = None;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        // `AG-UI` stays whole; `DF-styled` splits (a lower case tail is a compound).
        let inner = start.is_some()
            && match c {
                '-' => it
                    .peek()
                    .is_some_and(|&(_, n)| n.is_uppercase() || n.is_ascii_digit()),
                '_' => it.peek().is_some_and(|&(_, n)| n.is_alphanumeric()),
                _ => false,
            };
        match (c.is_alphanumeric() || inner, start) {
            (true, None) => start = Some(i),
            (false, Some(st)) => {
                out.push(Word { start: st, end: i });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(st) = start {
        out.push(Word {
            start: st,
            end: s.len(),
        });
    }
    out
}

fn is_cap(w: &str) -> bool {
    let mut cs = w.chars();
    cs.next().is_some_and(char::is_uppercase) && w.chars().count() >= 2
}

/// First word of a sentence or list item (a capital there says nothing).
fn at_sentence_start(s: &str, pos: usize) -> bool {
    let b = s.as_bytes();
    let mut i = pos;
    while i > 0 {
        match b[i - 1] {
            b' ' | b'\t' | b'-' | b'*' | b'>' | b'#' | b'+' | b'|' | b'"' | b'(' | b'[' => i -= 1,
            b'\n' | b'.' | b'!' | b'?' => return true,
            _ => return false,
        }
    }
    true
}

fn in_heading(s: &str, pos: usize) -> bool {
    let line = s[..pos].rfind('\n').map_or(0, |i| i + 1);
    s[line..].trim_start().starts_with('#')
}

/// The sentence around `start..end` (verbatim slice of `raw`), at most about
/// 240 bytes: line and sentence ends bound it.
fn sentence_around(masked: &str, raw: &str, start: usize, end: usize) -> String {
    let stop = |c: char| matches!(c, '\n' | '.' | '!' | '?');
    let from = masked[..start].rfind(stop).map_or(0, |i| i + 1);
    let to = masked[end..]
        .find(stop)
        .map_or(masked.len(), |i| end + i + 1);
    let (mut from, mut to) = (from, to);
    if to - from > 240 {
        from = from.max(start.saturating_sub(100));
        to = to.min(end + 100);
        while !raw.is_char_boundary(from) {
            from += 1;
        }
        while !raw.is_char_boundary(to) {
            to -= 1;
        }
    }
    raw[from..to].trim().to_string()
}

#[derive(Default)]
struct Cand {
    display: String,
    notes: BTreeSet<usize>,
    nonstart_notes: BTreeSet<usize>,
    /// `(note, start, end)` of the first occurrence not at a sentence start,
    /// else of the first one.
    first: Option<(bool, usize, usize, usize)>,
}

/// Names mentioned in at least `min_notes` notes that no note is titled after:
/// capitalised words and phrases (1 to `max_words` words) read from prose only
/// (not code, links, URLs, headings), not at sentence starts only, and not
/// words that are mostly written in lower case elsewhere (so `Design` is
/// dropped and `Nevio` kept). Ranked by number of notes, then name.
pub fn missing_notes(
    g: &Graph,
    texts: &[(String, String)],
    o: &EntityOptions,
) -> Vec<EntityCandidate> {
    let titles: BTreeSet<String> = g
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Note)
        .map(|n| n.label.to_lowercase())
        .collect();
    let prepared: Vec<(String, Vec<Word>)> = texts
        .iter()
        .map(|(_, t)| {
            let m = masked(t, &Note::parse(t));
            // Masking keeps byte offsets only when it stayed valid UTF-8.
            let m = if m.len() == t.len() { m } else { String::new() };
            let w = words(&m);
            (m, w)
        })
        .collect();

    // Pass 1: how often is each word written in lower case, and capitalised
    // inside a sentence?
    let mut lower: HashMap<String, u32> = HashMap::new();
    let mut cap_inside: HashMap<String, u32> = HashMap::new();
    for (m, ws) in &prepared {
        for w in ws {
            let s = &m[w.start..w.end];
            if s.chars().count() < 2 {
                continue;
            }
            if is_cap(s) {
                if !at_sentence_start(m, w.start) {
                    *cap_inside.entry(s.to_lowercase()).or_default() += 1;
                }
            } else if s.chars().next().is_some_and(char::is_lowercase) {
                *lower.entry(s.to_lowercase()).or_default() += 1;
            }
        }
    }
    // A word is name like when it is written with a capital inside sentences
    // at least twice as often as without.
    let name_like = |lc: &str| {
        let cap = cap_inside.get(lc).copied().unwrap_or(0);
        !NOT_NAMES.contains(&fold_ascii(lc).as_str())
            && cap > 0
            && lower.get(lc).copied().unwrap_or(0) * 2 <= cap
    };

    // Pass 2: runs of capitalised words.
    let mut cands: BTreeMap<String, Cand> = BTreeMap::new();
    for (ni, (m, ws)) in prepared.iter().enumerate() {
        let mut i = 0;
        while i < ws.len() {
            let w = &m[ws[i].start..ws[i].end];
            if !is_cap(w) || w.contains('_') || in_heading(m, ws[i].start) {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < ws.len()
                && &m[ws[j - 1].end..ws[j].start] == " "
                && is_cap(&m[ws[j].start..ws[j].end])
            {
                j += 1;
            }
            let (mut a, b) = (i, j);
            let first_idx = a;
            i = j;
            if b - a > o.max_words {
                continue; // a title cased line, not a name
            }
            let start_of_sentence = at_sentence_start(m, ws[a].start);
            if start_of_sentence {
                // The first word of a sentence is capitalised anyway: drop it
                // when it is an ordinary word, skip a lone one.
                let lc = m[ws[a].start..ws[a].end].to_lowercase();
                if b - a == 1 {
                    continue;
                }
                if !name_like(&lc) {
                    a += 1;
                }
            }
            if a >= b {
                continue;
            }
            let parts: Vec<String> = (a..b)
                .map(|k| m[ws[k].start..ws[k].end].to_string())
                .collect();
            if !parts.iter().any(|p| name_like(&p.to_lowercase())) {
                continue;
            }
            let display = canonical(&parts.join(" "));
            if display
                .split(' ')
                .all(|w| COMMON_ACRONYMS.contains(&w.to_uppercase().as_str()))
            {
                continue;
            }
            let (s, e) = (ws[a].start, ws[b - 1].end);
            let key = display.to_lowercase();
            if titles.contains(&key) {
                continue;
            }
            let nonstart = !(start_of_sentence && a == first_idx);
            let c = cands.entry(key).or_default();
            if c.display.is_empty() {
                c.display = display;
            }
            c.notes.insert(ni);
            if nonstart {
                c.nonstart_notes.insert(ni);
            }
            let better = c.first.is_none_or(|(ns, ..)| !ns && nonstart);
            if better {
                c.first = Some((nonstart, ni, s, e));
            }
        }
    }

    let mut out: Vec<EntityCandidate> = cands
        .into_values()
        .filter(|c| c.notes.len() >= o.min_notes && c.nonstart_notes.len() >= 2)
        .filter_map(|c| {
            let (_, ni, s, e) = c.first?;
            let evidence = sentence_around(&prepared[ni].0, &texts[ni].1, s, e);
            Some(EntityCandidate {
                name: c.display,
                notes: c.notes.iter().map(|&n| texts[n].0.clone()).collect(),
                evidence_note: texts[ni].0.clone(),
                evidence,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.notes
            .len()
            .cmp(&a.notes.len())
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(o.max_results);
    out
}

fn fold_ascii(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' => 'e',
            'û' | 'ù' => 'u',
            c => c,
        })
        .collect()
}

// ----- timeline ----------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct TimelineOptions {
    /// A note is a meeting when a folder of its path contains this text (any case).
    pub folder_pattern: String,
}

impl Default for TimelineOptions {
    fn default() -> Self {
        TimelineOptions {
            folder_pattern: "Meeting".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub path: String,
    pub date: NaiveDate,
    /// No link from this note to another note.
    pub no_outgoing_link: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthBucket {
    pub year: i32,
    pub month: u32,
    /// Oldest first.
    pub meetings: Vec<Meeting>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timeline {
    /// Newest month first.
    pub months: Vec<MonthBucket>,
    /// Meeting notes with no date in the name or the frontmatter.
    pub undated: Vec<String>,
}

impl Timeline {
    pub fn meeting_count(&self) -> usize {
        self.months.iter().map(|m| m.meetings.len()).sum()
    }
}

fn digits(b: &[u8], from: usize, n: usize) -> Option<u32> {
    let s = b.get(from..from + n)?;
    s.iter()
        .all(u8::is_ascii_digit)
        .then(|| s.iter().fold(0, |a, &d| a * 10 + u32::from(d - b'0')))
}

/// A date inside a file name or a frontmatter value: `YYYY-MM-DD`,
/// `YYYYMMDD` or `DD-MM-YYYY`, plus `YY-MM-DD` as a last resort, with no digit
/// touching either side. The first valid one in the text wins, formats tried in
/// that order.
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    let free = |i: usize, n: usize| {
        (i == 0 || !b[i - 1].is_ascii_digit()) && b.get(i + n).is_none_or(|c| !c.is_ascii_digit())
    };
    let ymd = |y: u32, m: u32, d: u32| {
        (1900..=2100)
            .contains(&y)
            .then(|| NaiveDate::from_ymd_opt(y as i32, m, d))
            .flatten()
    };
    type At<'a> = &'a dyn Fn(usize) -> Option<NaiveDate>;
    let tries: [(usize, At); 4] = [
        (10, &|i| {
            (b.get(i + 4) == Some(&b'-') && b.get(i + 7) == Some(&b'-'))
                .then(|| ymd(digits(b, i, 4)?, digits(b, i + 5, 2)?, digits(b, i + 8, 2)?))
                .flatten()
        }),
        (8, &|i| {
            ymd(digits(b, i, 4)?, digits(b, i + 4, 2)?, digits(b, i + 6, 2)?)
        }),
        (10, &|i| {
            (b.get(i + 2) == Some(&b'-') && b.get(i + 5) == Some(&b'-'))
                .then(|| ymd(digits(b, i + 6, 4)?, digits(b, i + 3, 2)?, digits(b, i, 2)?))
                .flatten()
        }),
        // `YY-MM-DD` (the dex's own meeting notes, `25-02-06`): years 2000 to 2099.
        (8, &|i| {
            (b.get(i + 2) == Some(&b'-') && b.get(i + 5) == Some(&b'-'))
                .then(|| {
                    ymd(
                        2000 + digits(b, i, 2)?,
                        digits(b, i + 3, 2)?,
                        digits(b, i + 6, 2)?,
                    )
                })
                .flatten()
        }),
    ];
    for (len, f) in tries {
        for i in 0..b.len() {
            if free(i, len)
                && let Some(d) = f(i)
            {
                return Some(d);
            }
        }
    }
    None
}

/// The `date:` value of a note's frontmatter, if any.
fn frontmatter_date(text: &str) -> Option<NaiveDate> {
    let note = Note::parse(text);
    let fm = note.frontmatter.as_ref()?;
    text[fm.yaml.clone()].lines().find_map(|l| {
        let v = l.strip_prefix("date:")?;
        parse_date(v.trim().trim_matches(['"', '\'']))
    })
}

/// Meeting notes grouped by month. The date comes from the file name, else
/// the frontmatter `date`.
pub fn timeline(g: &Graph, texts: &[(String, String)], o: &TimelineOptions) -> Timeline {
    let pat = o.folder_pattern.to_lowercase();
    let mut by_month: BTreeMap<(i32, u32), Vec<Meeting>> = BTreeMap::new();
    let mut undated = Vec::new();
    for (path, text) in texts {
        let Some(id) = g.find_by_path(path) else {
            continue;
        };
        let is_meeting = !pat.is_empty()
            && g.node(id)
                .folder
                .split('/')
                .any(|c| c.to_lowercase().contains(&pat));
        if !is_meeting {
            continue;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let Some(date) = parse_date(name).or_else(|| frontmatter_date(text)) else {
            undated.push(path.clone());
            continue;
        };
        let no_outgoing_link = !g
            .edges
            .iter()
            .any(|e| e.source == id && is_content(e) && is_note(g, e.target) && e.target != id);
        by_month
            .entry((date.year(), date.month()))
            .or_default()
            .push(Meeting {
                path: path.clone(),
                date,
                no_outgoing_link,
            });
    }
    undated.sort();
    let months = by_month
        .into_iter()
        .rev()
        .map(|((year, month), mut meetings)| {
            meetings.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.path.cmp(&b.path)));
            MonthBucket {
                year,
                month,
                meetings,
            }
        })
        .collect();
    Timeline { months, undated }
}

// ----- stats and growth --------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub notes: usize,
    pub orphans: usize,
    /// `orphans / notes`, 0 for an empty dex.
    pub orphan_share: f32,
    /// Note to note links (links, embeds, related).
    pub links: usize,
    /// `links / notes`.
    pub link_density: f32,
    /// Unresolved link targets.
    pub ghosts: usize,
}

pub fn stats(g: &Graph) -> Stats {
    let notes = g.nodes.iter().filter(|n| n.kind == NodeKind::Note).count();
    // Meeting notes are not counted: they are dated records, not loose ideas.
    let orphans = orphans_without_meetings(g).len();
    let links = g
        .edges
        .iter()
        .filter(|e| is_content(e) && is_note(g, e.source) && is_note(g, e.target))
        .count();
    let share = |n: usize| {
        if notes == 0 {
            0.0
        } else {
            n as f32 / notes as f32
        }
    };
    Stats {
        notes,
        orphans,
        orphan_share: share(orphans),
        links,
        link_density: share(links),
        ghosts: g.nodes.iter().filter(|n| n.kind == NodeKind::Ghost).count(),
    }
}

/// What was stored the last time, in the app cache (never in the dex).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// `YYYY-MM-DD`.
    pub date: String,
    pub notes: usize,
    pub links: usize,
    pub orphans: usize,
}

/// Change since a snapshot (negative numbers are shrinkage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Growth {
    pub since: String,
    pub notes: i64,
    pub links: i64,
    pub orphans: i64,
}

pub fn growth(prev: &Snapshot, now: &Stats) -> Growth {
    let d = |a: usize, b: usize| a as i64 - b as i64;
    Growth {
        since: prev.date.clone(),
        notes: d(now.notes, prev.notes),
        links: d(now.links, prev.links),
        orphans: d(now.orphans, prev.orphans),
    }
}

const SNAPSHOT_FILE: &str = "insights-snapshot.json";

fn load_snapshot(dir: &Path) -> Option<Snapshot> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(SNAPSHOT_FILE)).ok()?).ok()
}

/// Growth against the stored snapshot, then stores today's numbers when the
/// snapshot is older than `today` (so the baseline moves once a day and the
/// growth shown stays stable within a day). `dir` is the app cache directory.
pub fn track_growth(dir: &Path, today: &str, now: &Stats) -> io::Result<Option<Growth>> {
    let prev = load_snapshot(dir);
    let g = prev.as_ref().map(|p| growth(p, now));
    if prev.as_ref().is_none_or(|p| p.date.as_str() < today) {
        std::fs::create_dir_all(dir)?;
        let snap = Snapshot {
            date: today.to_string(),
            notes: now.notes,
            links: now.links,
            orphans: now.orphans,
        };
        let tmp = dir.join(format!("{SNAPSHOT_FILE}.tmp"));
        std::fs::write(
            &tmp,
            serde_json::to_string(&snap).map_err(io::Error::other)?,
        )?;
        std::fs::rename(&tmp, dir.join(SNAPSHOT_FILE))?;
    }
    Ok(g)
}

// ----- everything --------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct InsightsOptions {
    pub cluster: ClusterOptions,
    pub entity: EntityOptions,
    pub timeline: TimelineOptions,
    /// Centroid cosine from which two unlinked clusters are a gap.
    pub gap_min_similarity: f32,
    pub max_gaps: usize,
}

impl Default for InsightsOptions {
    fn default() -> Self {
        InsightsOptions {
            cluster: ClusterOptions::default(),
            entity: EntityOptions::default(),
            timeline: TimelineOptions::default(),
            gap_min_similarity: 0.3,
            max_gaps: 20,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Insights {
    pub clusters: Vec<Cluster>,
    pub cluster_gaps: Vec<ClusterGap>,
    pub missing_notes: Vec<EntityCandidate>,
    pub timeline: Timeline,
    pub stats: Stats,
    pub orphans: Vec<NodeId>,
    pub growth: Option<Growth>,
}

/// Pure part: `texts` are `(path, raw text)` of the notes of `g`.
pub fn analyze(g: &Graph, texts: &[(String, String)], o: &InsightsOptions) -> Insights {
    let metrics = Metrics::compute(g);
    let corpus = Corpus::new(texts);
    let clusters = clusters(g, &metrics, &corpus, &o.cluster);
    let cluster_gaps = cluster_gaps(g, &clusters, &corpus, o.gap_min_similarity, o.max_gaps);
    Insights {
        cluster_gaps,
        missing_notes: missing_notes(g, texts, &o.entity),
        timeline: timeline(g, texts, &o.timeline),
        stats: stats(g),
        orphans: orphans_without_meetings(g),
        growth: None,
        clusters,
    }
}

/// Reads the vault (blocking: run it off the main thread), analyses it and,
/// when `cache` is `Some((dir, today))`, tracks growth in `dir`.
pub fn analyze_vault(
    vault: &Vault,
    o: &InsightsOptions,
    cache: Option<(&Path, &str)>,
) -> io::Result<(Graph, Insights)> {
    let g = build_graph(vault, &BuildOptions::default())?;
    let texts = load_texts(vault);
    let mut ins = analyze(&g, &texts, o);
    if let Some((dir, today)) = cache {
        ins.growth = track_growth(dir, today, &ins.stats)?;
    }
    Ok((g, ins))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Edge, Node};

    fn note(i: u32, path: &str) -> Node {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        Node {
            id: NodeId(i),
            kind: NodeKind::Note,
            label: name.trim_end_matches(".md").to_string(),
            path: Some(path.to_string()),
            folder: folder.to_string(),
        }
    }

    fn link(a: u32, b: u32) -> Edge {
        Edge::explicit(NodeId(a), NodeId(b), EdgeKind::Link)
    }

    /// Four groups of eight notes: "alpha" about cockpit design and "beta"
    /// about cockpit tokens (similar vocabulary), "gamma" about cooking and
    /// "delta" about rockets.
    /// Groups are rings plus a hub; alpha and beta never link.
    fn world() -> (Graph, Vec<(String, String)>) {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut texts = Vec::new();
        for (gi, (folder, words)) in [
            ("Alpha", "cockpit design system angular components layout"),
            ("Beta", "cockpit design tokens angular theming palette"),
            ("Gamma", "recipe pasta tomato basil oven kitchen"),
            ("Delta", "satellite orbit rocket launch telemetry thruster"),
        ]
        .iter()
        .enumerate()
        {
            let base = (gi * 8) as u32;
            for k in 0..8 {
                let path = format!("{folder}/{folder}{k}.md");
                nodes.push(note(base + k, &path));
                texts.push((path, format!("# {folder}{k}\n\n{words} item{k} word{gi}\n")));
            }
            for k in 0..8u32 {
                edges.push(link(base + k, base + (k + 1) % 8));
                if k > 0 {
                    edges.push(link(base + k, base)); // hub: the first note
                }
            }
        }
        (Graph::new(nodes, edges), texts)
    }

    #[test]
    fn clusters_are_deterministic_named_and_sized() {
        let (g, texts) = world();
        let corpus = Corpus::new(&texts);
        let m = Metrics::compute(&g);
        let o = ClusterOptions {
            min_size: 4,
            ..ClusterOptions::default()
        };
        let a = clusters(&g, &m, &corpus, &o);
        let b = clusters(&g, &Metrics::compute(&g), &Corpus::new(&texts), &o);
        assert_eq!(a, b, "same input, same clusters and names");
        assert_eq!(a.len(), 4);
        for c in &a {
            assert!(c.members.len() >= o.min_size);
            assert!(!c.loose);
            assert_eq!(c.external_edges, 0);
            assert_eq!(c.internal_edges, 15);
        }
        // The hub of each ring names it.
        let mut names: Vec<&str> = a.iter().map(|c| c.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Alpha0", "Beta0", "Delta0", "Gamma0"]);
        assert!(a.iter().all(|c| !c.top_terms.is_empty()));
    }

    #[test]
    fn names_fall_back_to_folder_and_terms_and_stay_unique() {
        // A ring has no hub of degree 3, so the folder and terms name it.
        let nodes: Vec<Node> = (0..6).map(|i| note(i, &format!("F/n{i}.md"))).collect();
        let edges = (0..6).map(|i| link(i, (i + 1) % 6)).collect();
        let g = Graph::new(nodes, edges);
        let texts: Vec<(String, String)> = (0..6)
            .map(|i| {
                (
                    format!("F/n{i}.md"),
                    format!("zebra stripes savanna x{i} y{i}"),
                )
            })
            .collect();
        let c = clusters(
            &g,
            &Metrics::compute(&g),
            &Corpus::new(&texts),
            &ClusterOptions {
                min_size: 3,
                ..Default::default()
            },
        );
        assert_eq!(c.len(), 1);
        assert!(c[0].name.starts_with("F: "), "{}", c[0].name);
        assert!(c[0].name.contains("zebra") || c[0].name.contains("savanna"));
    }

    #[test]
    fn small_groups_merge_and_isolated_notes_are_loose() {
        let (g, texts) = world();
        let mut nodes = g.nodes.clone();
        // Two notes nothing connects to.
        nodes.push(note(32, "Lone/a.md"));
        nodes.push(note(33, "Lone/b.md"));
        let g2 = Graph::new(nodes, g.edges.clone());
        let mut texts = texts;
        texts.push(("Lone/a.md".into(), "xx".into()));
        texts.push(("Lone/b.md".into(), "yy".into()));
        let o = ClusterOptions {
            min_size: 4,
            ..Default::default()
        };
        let c = clusters(&g2, &Metrics::compute(&g2), &Corpus::new(&texts), &o);
        assert_eq!(c.len(), 5);
        let loose = c.last().unwrap();
        assert!(loose.loose);
        assert_eq!(loose.members.len(), 2);
        assert_eq!(loose.name, "Unconnected notes");
        assert_eq!(c.iter().filter(|c| c.loose).count(), 1);
        // Every note is in exactly one cluster.
        let total: usize = c.iter().map(|c| c.members.len()).sum();
        assert_eq!(total, 34);
    }

    #[test]
    fn target_max_merges_the_most_tied_pair() {
        let (g, texts) = world();
        // Tie alpha and beta with extra links, ask for two clusters.
        let mut edges = g.edges.clone();
        for k in 1..5 {
            edges.push(link(k, 8 + k));
        }
        let g = Graph::new(g.nodes.clone(), edges);
        let o = ClusterOptions {
            min_size: 4,
            target_max: 3,
            max_fraction: 0.8,
            ..Default::default()
        };
        let c = clusters(&g, &Metrics::compute(&g), &Corpus::new(&texts), &o);
        let sizes: Vec<usize> = c.iter().map(|c| c.members.len()).collect();
        assert_eq!(sizes, [16, 8, 8], "alpha and beta merged");
    }

    #[test]
    fn similar_clusters_that_never_link_are_a_gap_until_linked() {
        let (g, texts) = world();
        let corpus = Corpus::new(&texts);
        let o = ClusterOptions {
            min_size: 4,
            ..Default::default()
        };
        let c = clusters(&g, &Metrics::compute(&g), &corpus, &o);
        let gaps = cluster_gaps(&g, &c, &corpus, 0.2, 10);
        assert_eq!(gaps.len(), 1, "{gaps:?}");
        let (a, b) = (&c[gaps[0].a], &c[gaps[0].b]);
        let mut n = [a.name.as_str(), b.name.as_str()];
        n.sort();
        assert_eq!(n, ["Alpha0", "Beta0"], "cooking is not similar");
        assert!(gaps[0].shared_terms.contains(&"cockpit".to_string()));

        let mut edges = g.edges.clone();
        edges.push(link(1, 9));
        let linked = Graph::new(g.nodes.clone(), edges);
        let c2 = clusters(&linked, &Metrics::compute(&linked), &corpus, &o);
        assert!(cluster_gaps(&linked, &c2, &corpus, 0.2, 10).is_empty());
    }

    fn entity_texts() -> (Graph, Vec<(String, String)>) {
        let mut texts: Vec<(String, String)> = (0..6)
            .map(|i| {
                (
                    format!("N/note{i}.md"),
                    format!(
                        "# Note {i}\n\nThe plan was fine. We talked with Nevio about the design on Monday. \
                         Later Nevio Rossi agreed. See [[Elsewhere]] and `Cockpit` in code.\n\n\
                         ## Next Steps\n\nThe design was reviewed, a good design overall.\n\
                         Design review notes. Cockpit ships soon, says Marc.\n"
                    ),
                )
            })
            .collect();
        // A note titled Cockpit exists: not a missing note.
        texts.push((
            "N/Cockpit.md".into(),
            "Cockpit page, see Marc and Nevio.\n".into(),
        ));
        let nodes = texts
            .iter()
            .enumerate()
            .map(|(i, (p, _))| note(i as u32, p))
            .collect();
        (Graph::new(nodes, vec![]), texts)
    }

    #[test]
    fn entity_candidates_keep_names_and_drop_noise() {
        let (g, texts) = entity_texts();
        let found = missing_notes(&g, &texts, &EntityOptions::default());
        let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"Nevio"), "{names:?}");
        assert!(names.contains(&"Nevio Rossi"), "{names:?}");
        assert!(names.contains(&"Marc"), "{names:?}");
        for noise in [
            "The",
            "Monday",
            "Design",
            "Next Steps",
            "Cockpit",
            "See",
            "Later",
            "Elsewhere",
            "We",
        ] {
            assert!(!names.contains(&noise), "{noise} in {names:?}");
        }
        let nevio = found.iter().find(|c| c.name == "Nevio").unwrap();
        assert_eq!(nevio.notes.len(), 7);
        assert_eq!(nevio.evidence_note, "N/note0.md");
        assert!(nevio.evidence.contains("Nevio"));
        // Evidence is a verbatim sentence of its note, so a proposal validates.
        let raw = &texts
            .iter()
            .find(|(p, _)| *p == nevio.evidence_note)
            .unwrap()
            .1;
        assert!(raw.contains(&nevio.evidence), "{}", nevio.evidence);
        assert!(!nevio.evidence.contains('\n'));
        // Ranked by number of notes.
        assert!(
            found
                .windows(2)
                .all(|w| w[0].notes.len() >= w[1].notes.len())
        );
    }

    #[test]
    fn entity_threshold_and_sentence_start_only_names() {
        let (g, mut texts) = entity_texts();
        let few = missing_notes(
            &g,
            &texts,
            &EntityOptions {
                min_notes: 8,
                ..Default::default()
            },
        );
        assert!(few.iter().all(|c| c.notes.len() >= 8) && few.is_empty());
        // A word that only ever opens sentences is not a name.
        for (i, (_, t)) in texts.iter_mut().enumerate() {
            t.push_str(&format!("\nZephyr is mentioned here {i}.\n"));
        }
        let found = missing_notes(&g, &texts, &EntityOptions::default());
        assert!(!found.iter().any(|c| c.name == "Zephyr"));
    }

    #[test]
    fn date_parsing_cases() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd);
        let cases: &[(&str, Option<NaiveDate>)] = &[
            ("2026-11-17 Weekly sync.md", d(2026, 11, 17)),
            ("Weekly 20261117.md", d(2026, 11, 17)),
            ("Sync 17-11-2026.md", d(2026, 11, 17)),
            ("Sync 03-02-2026", d(2026, 2, 3)),
            ("2026-13-45 bad.md", None),
            ("Budget 2026.md", None),
            ("Ticket 12345678.md", None),
            ("v120261117x", None),
            ("2026-02-30.md", None),
            ("Standup", None),
            ("2026-11-17T09:00:00Z", d(2026, 11, 17)),
            ("SDA 25-04-03.md", d(2025, 4, 3)),
            ("25-07-XX.md", None),
            ("24-04-00 Objectives", None),
        ];
        for (s, want) in cases {
            assert_eq!(parse_date(s), *want, "{s}");
        }
    }

    #[test]
    fn timeline_groups_by_month_and_flags_meetings_without_links() {
        let paths = [
            "Meeting Notes/2026-11-03 Kickoff.md",
            "Meeting Notes/2026-11-10 Sync.md",
            "Meeting Notes/2026-10-27 Plan.md",
            "Meeting Notes/Undated.md",
            "Meeting Notes/Fm.md",
            "Docs/2026-11-03 Not a meeting.md",
        ];
        let nodes: Vec<Node> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| note(i as u32, p))
            .collect();
        // Kickoff links to Plan; Sync links to a note outside the meetings.
        let g = Graph::new(nodes, vec![link(0, 2), link(1, 5)]);
        let texts: Vec<(String, String)> = paths
            .iter()
            .map(|p| {
                let t = if p.ends_with("Fm.md") {
                    "---\ndate: \"2026-09-15\"\n---\nx\n"
                } else {
                    "x\n"
                };
                (p.to_string(), t.to_string())
            })
            .collect();
        let t = timeline(&g, &texts, &TimelineOptions::default());
        let months: Vec<(i32, u32, usize)> = t
            .months
            .iter()
            .map(|m| (m.year, m.month, m.meetings.len()))
            .collect();
        assert_eq!(months, [(2026, 11, 2), (2026, 10, 1), (2026, 9, 1)]);
        assert_eq!(t.undated, ["Meeting Notes/Undated.md"]);
        assert_eq!(t.meeting_count(), 4);
        let flag = |p: &str| {
            t.months
                .iter()
                .flat_map(|m| &m.meetings)
                .find(|m| m.path == p)
                .unwrap()
                .no_outgoing_link
        };
        assert!(!flag(paths[0]));
        assert!(!flag(paths[1]), "a link to any note counts");
        assert!(flag(paths[2]), "Plan only has an incoming link");
        assert!(flag(paths[4]));
        let none = timeline(
            &g,
            &texts,
            &TimelineOptions {
                folder_pattern: "Standups".into(),
            },
        );
        assert_eq!(none, Timeline::default());
    }

    #[test]
    fn stats_and_growth_snapshot() {
        let nodes: Vec<Node> = (0..4).map(|i| note(i, &format!("n{i}.md"))).collect();
        let g = Graph::new(nodes, vec![link(0, 1)]);
        let s = stats(&g);
        assert_eq!((s.notes, s.orphans, s.links), (4, 2, 1));
        assert!((s.orphan_share - 0.5).abs() < 1e-6 && (s.link_density - 0.25).abs() < 1e-6);

        let dir = tempfile::tempdir().unwrap();
        assert_eq!(track_growth(dir.path(), "2026-11-16", &s).unwrap(), None);
        // The next day: growth since the stored day.
        let nodes: Vec<Node> = (0..6).map(|i| note(i, &format!("n{i}.md"))).collect();
        let s2 = stats(&Graph::new(nodes, vec![link(0, 1), link(1, 2), link(2, 3)]));
        let grown = track_growth(dir.path(), "2026-11-17", &s2)
            .unwrap()
            .unwrap();
        assert_eq!(
            grown,
            Growth {
                since: "2026-11-16".into(),
                notes: 2,
                links: 2,
                orphans: 0
            }
        );
        // Same day again: the baseline moved to the 17th, growth is zero.
        let again = track_growth(dir.path(), "2026-11-17", &s2)
            .unwrap()
            .unwrap();
        assert_eq!((again.notes, again.links, again.orphans), (0, 0, 0));
        // A corrupt snapshot is ignored and replaced.
        std::fs::write(dir.path().join(SNAPSHOT_FILE), "{nope").unwrap();
        assert_eq!(track_growth(dir.path(), "2026-11-18", &s2).unwrap(), None);
        assert!(load_snapshot(dir.path()).is_some());
    }

    fn dex_copy() -> Option<std::path::PathBuf> {
        let p = std::path::PathBuf::from(std::env::var_os("KIROCREW_SCRATCH")?).join("dex-copy");
        if p.is_dir() {
            Some(p)
        } else {
            eprintln!("skipped: no dex copy at {}", p.display());
            None
        }
    }

    /// FNV-1a over every file's path and bytes, hidden ones included.
    fn digest(dir: &std::path::Path) -> u64 {
        let mut files = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    files.push(p);
                }
            }
        }
        files.sort();
        let mut h: u64 = 0xcbf29ce484222325;
        for f in files {
            let bytes = std::fs::read(&f).unwrap();
            for b in f.to_string_lossy().bytes().chain(bytes) {
                h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
            }
        }
        h
    }

    /// Prints the clusters, the 20 top missing notes and the meeting timeline
    /// of the dex copy; asserts it is deterministic and leaves the copy
    /// byte identical.
    #[test]
    fn dex_copy_insights_are_deterministic() {
        let Some(root) = dex_copy() else { return };
        let before = digest(&root);
        let v = Vault::open(&root).unwrap();
        let o = InsightsOptions::default();
        let t = std::time::Instant::now();
        let (_, a) = analyze_vault(&v, &o, None).unwrap();
        eprintln!("insights in {:?}", t.elapsed());
        let (_, b) = analyze_vault(&v, &o, None).unwrap();
        assert_eq!(a.clusters, b.clusters);
        assert_eq!(a.cluster_gaps, b.cluster_gaps);
        assert_eq!(a.missing_notes, b.missing_notes);
        assert_eq!(a.timeline, b.timeline);
        eprintln!("{} clusters", a.clusters.len());
        for c in &a.clusters {
            eprintln!(
                "  #{} {:>3} notes  int {:>3} ext {:>3}  {}  [{}]",
                c.id,
                c.members.len(),
                c.internal_edges,
                c.external_edges,
                c.name,
                c.top_terms.join(" ")
            );
        }
        eprintln!("{} cluster gaps", a.cluster_gaps.len());
        for gp in a.cluster_gaps.iter().take(8) {
            eprintln!(
                "  {:.2} {} <-> {} [{}]",
                gp.similarity,
                a.clusters[gp.a].name,
                a.clusters[gp.b].name,
                gp.shared_terms.join(" ")
            );
        }
        eprintln!("{} missing notes, top 20:", a.missing_notes.len());
        for c in a.missing_notes.iter().take(20) {
            eprintln!("  {:>3} {}", c.notes.len(), c.name);
        }
        if std::env::var_os("INSIGHTS_DUMP").is_some() {
            for (i, c) in a.missing_notes.iter().enumerate() {
                eprintln!(
                    "CAND {i} | {} | {} notes | {}",
                    c.name,
                    c.notes.len(),
                    c.evidence
                );
            }
        }
        eprintln!(
            "timeline: {} meetings, {} undated",
            a.timeline.meeting_count(),
            a.timeline.undated.len()
        );
        for m in &a.timeline.months {
            let iso = m.meetings.iter().filter(|x| x.no_outgoing_link).count();
            eprintln!(
                "  {}-{:02}: {} meetings, {} without a link",
                m.year,
                m.month,
                m.meetings.len(),
                iso
            );
        }
        eprintln!("stats: {:?}", a.stats);
        let all: usize = a.clusters.iter().map(|c| c.members.len()).sum();
        assert_eq!(all, a.stats.notes, "every note is in one cluster");
        assert_eq!(digest(&root), before, "the dex copy is byte identical");
    }
}
