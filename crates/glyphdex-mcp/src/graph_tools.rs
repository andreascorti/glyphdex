//! The graph tools (docs/integrations/16-knowledge-graph-plan "Agents", docs/integrations/18-graph-mapping.md): four read
//! tools over the link graph, `graph_propose` (the only write of the family,
//! it appends a validated proposal and never touches a note) and the two
//! mapping tools. Results are compact tab separated text, deterministic, and
//! never mention a blocked folder.

use std::collections::BTreeSet;

use glyphdex_core::links::resolve_link;
use glyphdex_core::vault::NoteFile;
use glyphdex_core::{Note, Vault};
use glyphdex_graph::build::{BuildOptions, build_from_notes};
use glyphdex_graph::lists;
use glyphdex_graph::mentions::{MentionFinder, MentionOptions};
use glyphdex_graph::metrics::Metrics;
use glyphdex_graph::model::{EdgeKind, Graph, NodeId, NodeKind};
use glyphdex_graph::proposals::{
    self as props, Filter, Kind, Origin, ProposalDraft, ProposalStore, Rejection,
};
use glyphdex_graph::similar::Similarity;
use serde_json::{Value, json};

use crate::mapping::{self, Entry, Item, State};
use crate::provenance;
use crate::tools::{Tools, note_path, opt_str, str_arg};

type Out = Result<String, String>;

const MAX_ROWS: usize = 100;

pub struct Built {
    pub graph: Graph,
    pub metrics: Metrics,
}

/// The graph, similarity and mention finder of the visible notes, rebuilt
/// only when a note was added, removed or changed (path, mtime and size of
/// every visible note are compared on each call: a scan, no reads).
#[derive(Default)]
pub struct GraphCache {
    stamp: Option<Vec<(String, i64, u64)>>,
    built: Option<Built>,
    similarity: Option<Similarity>,
    mentions: Option<MentionFinder>,
    /// How many times each part was built (for tests).
    pub builds: [u32; 3],
}

impl GraphCache {
    fn sync(&mut self, files: &[NoteFile]) {
        let stamp: Vec<_> = files
            .iter()
            .map(|f| (f.rel.clone(), f.mtime_ns, f.size))
            .collect();
        if self.stamp.as_ref() != Some(&stamp) {
            self.built = None;
            self.similarity = None;
            self.mentions = None;
            self.stamp = Some(stamp);
        }
    }

    fn built(&mut self, vault: &Vault, files: &[NoteFile]) -> Result<&Built, String> {
        if self.built.is_none() {
            let notes = read_notes(vault, files)?;
            // Content links only: folder and tag edges would drown the rest.
            let opts = BuildOptions {
                include_folders: false,
                include_tags: false,
                ..BuildOptions::default()
            };
            let notes: Vec<Note> = notes.into_iter().map(|n| n.1).collect();
            let graph = build_from_notes(files, &notes, &opts);
            let metrics = Metrics::compute(&graph);
            self.built = Some(Built { graph, metrics });
            self.builds[0] += 1;
        }
        Ok(self.built.as_ref().expect("just built"))
    }

    fn similarity(&mut self, vault: &Vault, files: &[NoteFile]) -> Result<&Similarity, String> {
        if self.similarity.is_none() {
            let texts = read_notes(vault, files)?
                .into_iter()
                .map(|(rel, n)| (rel, n.prose_text()))
                .collect();
            self.similarity = Some(Similarity::from_texts(texts));
            self.builds[1] += 1;
        }
        Ok(self.similarity.as_ref().expect("just built"))
    }

    fn mentions(&mut self, vault: &Vault) -> &MentionFinder {
        if self.mentions.is_none() {
            self.mentions = Some(MentionFinder::build(vault, &MentionOptions::default()));
            self.builds[2] += 1;
        }
        self.mentions.as_ref().expect("just built")
    }
}

fn read_notes(vault: &Vault, files: &[NoteFile]) -> Result<Vec<(String, Note)>, String> {
    files
        .iter()
        .map(|f| {
            vault
                .read(&f.rel)
                .map(|t| (f.rel.clone(), Note::parse(&t)))
                .map_err(|e| format!("cannot read `{}`: {e}", f.rel))
        })
        .collect()
}

fn rows_cap(mut rows: Vec<String>, what: &str) -> Vec<String> {
    if rows.len() > MAX_ROWS {
        let more = rows.len() - MAX_ROWS;
        rows.truncate(MAX_ROWS);
        rows.push(format!("... {more} more {what}"));
    }
    rows
}

fn int_arg(args: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<u64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .map(|n| n.clamp(min, max))
            .ok_or_else(|| format!("`{key}` must be an integer")),
    }
}

impl Tools {
    /// The visible notes, with the cache dropped when any of them changed.
    fn fresh_files(&mut self) -> Result<Vec<NoteFile>, String> {
        let files = self.visible_files()?;
        self.cache.sync(&files);
        Ok(files)
    }

    /// A note given as a path (`Folder/Note`) or a title (`Note`).
    fn resolve_note(&self, files: &[NoteFile], raw: &str) -> Result<String, String> {
        let raw = raw.trim();
        if let Ok(p) = note_path(raw) {
            self.privacy.check(&p)?;
            if files.iter().any(|f| f.rel == p) {
                return Ok(p);
            }
        }
        match resolve_link(files, raw) {
            Some(i) => Ok(files[i].rel.clone()),
            None => Err(format!(
                "no note `{raw}` (use list_notes or search_notes to find it)"
            )),
        }
    }

    fn pending_proposals(&self) -> usize {
        let root = self.vault.root();
        if !root.join(".glyphdex/graph").is_dir() {
            return 0;
        }
        let Ok(store) = ProposalStore::open(root) else {
            return 0;
        };
        let filter = Filter {
            status: Some(props::Status::Pending),
            include_low_confidence: true,
            ..Filter::default()
        };
        store.list(&filter).map_or(0, |v| {
            v.iter()
                .filter(|p| {
                    !self.privacy.is_blocked(&p.source)
                        && !(matches!(p.kind, Kind::Link | Kind::Related)
                            && self.privacy.is_blocked(&p.target))
                })
                .count()
        })
    }

    pub fn graph_overview(&mut self, _args: &Value) -> Out {
        let files = self.fresh_files()?;
        let pending = self.pending_proposals();
        let b = self.cache.built(&self.vault, &files)?;
        let g = &b.graph;
        let notes = g.nodes.iter().filter(|n| n.kind == NodeKind::Note).count();
        let mut out = format!(
            "notes\t{notes}\nlinks\t{} (wikilinks and embeds, to notes and to missing notes)\norphans\t{} (notes with no link to another note)\nghosts\t{} (link targets that are not notes)\ncomponents\t{} (connected groups, a ghost counts as a node)\nproposals pending\t{pending}\n\ntop hubs by link degree\ndegree\tnote\n",
            g.edges.len(),
            lists::orphans(g).len(),
            lists::ghosts(g).len(),
            b.metrics.component_count,
        );
        let hubs = b
            .metrics
            .top_hubs(g.nodes.len())
            .into_iter()
            .filter(|(id, d)| *d > 0 && g.node(*id).kind == NodeKind::Note)
            .take(10);
        for (id, d) in hubs {
            out.push_str(&format!(
                "{d}\t{}\n",
                g.node(id).path.as_deref().unwrap_or("")
            ));
        }
        Ok(out)
    }

    pub fn graph_neighbors(&mut self, args: &Value) -> Out {
        let raw_depth = int_arg(args, "depth", 1, 1, u64::MAX)?;
        let depth = raw_depth.min(3) as usize;
        let files = self.fresh_files()?;
        let rel = self.resolve_note(&files, str_arg(args, "note")?)?;
        let g = &self.cache.built(&self.vault, &files)?.graph;
        let id = g
            .find_by_path(&rel)
            .ok_or_else(|| format!("no note `{rel}` in the graph"))?;
        let mut rows = Vec::new();
        let mut seen = 0;
        let all = g.neighbors(id, depth);
        for d in 1..=depth {
            let upto = g.neighbors(id, d).len();
            for &n in &all[seen..upto] {
                let node = g.node(n);
                let (kind, shown) = match node.kind {
                    NodeKind::Note => ("note", node.path.clone().unwrap_or_default()),
                    NodeKind::Ghost => ("ghost", format!("[[{}]]", node.label)),
                    _ => ("other", node.label.clone()),
                };
                rows.push(format!(
                    "{d}\t{kind}\t{shown}\t{}",
                    if d == 1 {
                        relation(g, id, n)
                    } else {
                        "-".into()
                    }
                ));
            }
            seen = upto;
        }
        let total = rows.len();
        let cap = if raw_depth > 3 {
            " (depth capped at 3)"
        } else {
            ""
        };
        Ok(format!(
            "{total} nodes within {depth} hops of {rel}{cap}, content links only\ndist\tkind\tnode\trelation\n{}",
            rows_cap(rows, "nodes").join("\n")
        ))
    }

    pub fn graph_unlinked_mentions(&mut self, args: &Value) -> Out {
        let files = self.fresh_files()?;
        let rel = self.resolve_note(&files, str_arg(args, "note")?)?;
        let finder = self.cache.mentions(&self.vault);
        let mut found: Vec<_> = finder
            .for_note(&rel)
            .into_iter()
            .filter(|m| !self.privacy.is_blocked(&m.target))
            .collect();
        found.sort_by_key(|m| (m.range.start, m.target.clone()));
        let rows: Vec<String> = found
            .iter()
            .map(|m| {
                format!(
                    "{}-{}\t{}\t{}",
                    m.range.start,
                    m.range.end,
                    m.target,
                    props::normalize_ws(&m.evidence)
                )
            })
            .collect();
        if rows.is_empty() {
            return Ok(format!("no unlinked mentions in {rel}"));
        }
        Ok(format!(
            "{} unlinked mentions in {rel} (byte range, target note, evidence; check each really means the target)\nrange\ttarget\tevidence\n{}",
            rows.len(),
            rows_cap(rows, "mentions").join("\n")
        ))
    }

    pub fn graph_similar(&mut self, args: &Value) -> Out {
        let raw_k = int_arg(args, "k", 10, 1, u64::MAX)?;
        let k = raw_k.min(20) as usize;
        let files = self.fresh_files()?;
        let rel = self.resolve_note(&files, str_arg(args, "note")?)?;
        let hits = self.cache.similarity(&self.vault, &files)?.related(&rel, k);
        let g = &self.cache.built(&self.vault, &files)?.graph;
        let me = g.find_by_path(&rel);
        let rows: Vec<String> = hits
            .iter()
            .map(|(p, s)| {
                let linked = me
                    .zip(g.find_by_path(p))
                    .is_some_and(|(a, b)| g.adjacent(a).iter().any(|&(n, _)| n == b));
                format!("{s:.2}\t{}\t{p}", if linked { "yes" } else { "no" })
            })
            .collect();
        if rows.is_empty() {
            return Ok(format!("no similar notes for {rel}"));
        }
        let cap = if raw_k > 20 { " (k capped at 20)" } else { "" };
        Ok(format!(
            "{} notes most similar to {rel} by text{cap}\nscore\tlinked\tnote\n{}",
            rows.len(),
            rows.join("\n")
        ))
    }

    pub fn graph_propose(&mut self, args: &Value) -> Out {
        self.writable()?;
        let kind = match str_arg(args, "kind")? {
            "link" => Kind::Link,
            "related" => Kind::Related,
            "tag" => Kind::Tag,
            "entity" => Kind::Entity,
            other => {
                return Err(format!("kind `{other}`: use link, related, tag or entity"));
            }
        };
        let agent = provenance::agent(args)?;
        let model = str_arg(args, "model")?.trim();
        if model.is_empty() || model.chars().count() > 80 || model.chars().any(char::is_control) {
            return Err(
                "`model` is required: the model id, one line, at most 80 characters".into(),
            );
        }
        let confidence = args
            .get("confidence")
            .and_then(Value::as_f64)
            .filter(|c| (0.0..=1.0).contains(c))
            .ok_or("`confidence` (number from 0 to 1) is required")?;
        let reason = opt_str(args, "reason").map(|r| r.trim().to_string());
        if reason.as_ref().is_some_and(|r| r.chars().count() > 500) {
            return Err("`reason` is over 500 characters".into());
        }
        let source = note_path(str_arg(args, "source")?)?;
        self.privacy.check(&source)?;
        let draft = ProposalDraft {
            kind,
            source,
            target: str_arg(args, "target")?.trim().to_string(),
            evidence: str_arg(args, "evidence")?.to_string(),
            confidence: confidence as f32,
            origin: Origin::Agent {
                agent,
                model: model.to_string(),
            },
            reason,
        };
        let store = ProposalStore::open(self.vault.root())
            .map_err(|e| format!("cannot open the proposal store: {e}"))?;
        let view = store
            .view()
            .map_err(|e| format!("cannot read the proposal store: {e}"))?;
        let p = props::validate(&self.vault, &draft, &view).map_err(|r| self.refusal(&draft, r))?;
        if matches!(p.kind, Kind::Link | Kind::Related) && self.privacy.is_blocked(&p.target) {
            // Same answer as a target that does not exist.
            return Err(self.refusal(&draft, Rejection::TargetMissing(draft.target.clone())));
        }
        match store.add(&p) {
            Ok(true) => Ok(format!(
                "proposed {} ({} {} -> {}, confidence {:.2}); the user reviews it in Glyphdex, no note was changed",
                p.id,
                p.kind.as_str(),
                p.source,
                p.target,
                p.confidence
            )),
            Ok(false) => Err(
                "not added: this proposal is already pending or accepted, or the user rejected the pair before"
                    .into(),
            ),
            Err(e) => Err(format!("cannot save the proposal: {e}")),
        }
    }

    /// A `Rejection` as text with a hint on how to fix the call. A path that
    /// is in a blocked folder is never named.
    fn refusal(&self, draft: &ProposalDraft, r: Rejection) -> String {
        let hint = match &r {
            Rejection::EvidenceNotInSource | Rejection::EvidenceEmpty => {
                "hint: read the source with read_note and copy one sentence exactly as written"
            }
            Rejection::TargetMissing(_) => {
                "hint: pass the path of an existing note (see list_notes), or kind `entity` with a name"
            }
            Rejection::AlreadyLinked | Rejection::Duplicate(_) => {
                "hint: nothing to do for this pair; look for another connection"
            }
            Rejection::PreviouslyRejected => "hint: skip this pair",
            _ => "hint: fix the argument and call again",
        };
        let msg = match &r {
            Rejection::EntityHasNote(p) if self.privacy.is_blocked(p) => {
                Rejection::EntityHasNote("a note you cannot see".into()).to_string()
            }
            _ => r.to_string(),
        };
        let _ = draft;
        format!("proposal refused: {msg}\n{hint}")
    }

    pub fn graph_mapping_plan(&mut self, args: &Value) -> Out {
        let max_jobs = int_arg(args, "max_jobs", 15, 1, 50)? as usize;
        let tpc = match args.get("token_per_char") {
            None | Some(Value::Null) => 0.3,
            Some(v) => v
                .as_f64()
                .filter(|t| (0.05..=2.0).contains(t))
                .ok_or("`token_per_char` must be a number from 0.05 to 2")?,
        };
        let budget = args.get("budget_tokens").and_then(Value::as_u64);
        let files = self.visible_files()?;
        let state = self.load_state()?;
        let mut items = Vec::with_capacity(files.len());
        for f in &files {
            let text = self
                .vault
                .read(&f.rel)
                .map_err(|e| format!("cannot read `{}`: {e}", f.rel))?;
            let changed = state.is_changed(&f.rel, f.mtime_ns, || text.clone());
            items.push(Item {
                rel: f.rel.clone(),
                chars: text.chars().count() as u64,
                changed,
            });
        }
        let to_map = items.iter().filter(|i| i.changed).count();
        let jobs = mapping::plan(items, max_jobs);
        if jobs.is_empty() {
            return Ok(format!(
                "nothing to map: all {} visible notes are already mapped and unchanged",
                files.len()
            ));
        }
        if let Some(id) = opt_str(args, "job") {
            let job = jobs
                .iter()
                .find(|j| j.id.eq_ignore_ascii_case(id))
                .ok_or_else(|| {
                    format!(
                        "no job `{id}` with notes to map; jobs now: {}",
                        jobs.iter()
                            .map(|j| j.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            let rows: Vec<String> = job
                .changed()
                .map(|i| format!("{}\t{}", i.rel, i.chars))
                .collect();
            return Ok(format!(
                "job {} ({}): {} notes to map\nnote\tchars\n{}",
                job.id,
                job.folders.join("; "),
                rows.len(),
                rows.join("\n")
            ));
        }
        let mut out = format!(
            "mapping plan (dry run, nothing written): {to_map} notes to map of {} visible, {} jobs\njob\tnotes\tchars\test_input_tokens\tfolders\n",
            files.len(),
            jobs.len()
        );
        let (mut n, mut c, mut t) = (0, 0, 0);
        for j in &jobs {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                j.id,
                j.note_count(),
                j.chars(),
                j.tokens(tpc),
                j.folders.join("; ")
            ));
            n += j.note_count();
            c += j.chars();
            t += j.tokens(tpc);
        }
        out.push_str(&format!("total\t{n}\t{c}\t{t}\n"));
        out.push_str(&format!(
            "estimate: input tokens = chars x {tpc} + {} per note for tool results + {} per job for the prompt; output tokens not included\n",
            mapping::NOTE_TOOL_TOKENS,
            mapping::JOB_OVERHEAD_TOKENS
        ));
        if let Some(b) = budget {
            out.push_str(&format!(
                "budget: {b} tokens, estimate {}\n",
                if t <= b {
                    "within budget"
                } else {
                    "OVER BUDGET: do not start the run, raise the budget or map fewer folders"
                }
            ));
        }
        out.push_str("per job notes: call graph_mapping_plan with `job`\n");
        Ok(out)
    }

    fn load_state(&self) -> Result<State, String> {
        match self.vault.read(mapping::STATE_REL) {
            Ok(t) => State::parse(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(format!("cannot read {}: {e}", mapping::STATE_REL)),
        }
    }

    pub fn graph_mapping_mark(&mut self, args: &Value) -> Out {
        self.writable()?;
        let list = args
            .get("paths")
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty() && l.len() <= 2000)
            .ok_or("`paths` (list of 1 to 2000 note paths) is required")?;
        let files = self.visible_files()?;
        let mut rels = BTreeSet::new();
        for p in list {
            let raw = p.as_str().ok_or("`paths` must be strings")?;
            let rel = note_path(raw)?;
            self.privacy.check(&rel)?;
            if !files.iter().any(|f| f.rel == rel) {
                return Err(format!("no note `{rel}`; nothing marked"));
            }
            rels.insert(rel);
        }
        let _lock = mapping::Lock::acquire(self.vault.root().join(".glyphdex/graph"))
            .map_err(|e| e.to_string())?;
        let mut state = self.load_state()?;
        let at = provenance::now();
        for rel in &rels {
            let text = self
                .vault
                .read(rel)
                .map_err(|e| format!("cannot read `{rel}`: {e}"))?;
            let mtime_ns = files
                .iter()
                .find(|f| &f.rel == rel)
                .map_or(0, |f| f.mtime_ns);
            state.notes.insert(
                rel.clone(),
                Entry {
                    mtime_ns,
                    hash: mapping::content_hash(&text),
                    mapped_at: at.clone(),
                },
            );
        }
        self.vault
            .write_atomic(mapping::STATE_REL, &state.to_json())
            .map_err(|e| format!("cannot save {}: {e}", mapping::STATE_REL))?;
        Ok(format!(
            "marked {} notes as mapped ({} mapped in total)",
            rels.len(),
            state.notes.len()
        ))
    }
}

/// `out link`, `in link`, `out embed`... between `a` and its neighbour `b`.
fn relation(g: &Graph, a: NodeId, b: NodeId) -> String {
    let mut set = BTreeSet::new();
    for &(n, ei) in g.adjacent(a) {
        if n != b {
            continue;
        }
        let e = &g.edges[ei];
        let kind = match e.kind {
            EdgeKind::Link => "link",
            EdgeKind::Embed => "embed",
            _ => "other",
        };
        set.insert(format!(
            "{} {kind}",
            if e.source == a { "out" } else { "in" }
        ));
    }
    set.into_iter().collect::<Vec<_>>().join(", ")
}

pub fn definitions() -> Value {
    let note = json!({"type": "string", "description": "Dex path (`Projects/Plan`, `.md` optional) or the note's title"});
    let agent = json!({"type": "string", "description": "Who proposes, as `<producer>/<version>`, e.g. `kiro-crew/claude`. Defaults to `agent/unknown`."});
    json!([
        {
            "name": "graph_overview",
            "description": "The shape of the link graph: counts of notes, links, orphans, ghosts and components, the 10 most linked notes and how many proposals wait for the user. Start here.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "graph_neighbors",
            "description": "Notes connected to a note by wikilinks, up to `depth` hops (1 to 3), with the direction of the direct links.",
            "inputSchema": {"type": "object", "properties": {
                "note": note.clone(),
                "depth": {"type": "integer", "minimum": 1, "maximum": 3, "description": "Default 1"}
            }, "required": ["note"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "graph_unlinked_mentions",
            "description": "Places where a note's text names another note's title without linking it, with the byte range and the exact evidence text. Candidates for graph_propose kind `link`.",
            "inputSchema": {"type": "object", "properties": {"note": note.clone()}, "required": ["note"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "graph_similar",
            "description": "The notes whose text is most similar to a note (TF-IDF), and whether they are already linked. Candidates for graph_propose kind `related`; read both notes before proposing.",
            "inputSchema": {"type": "object", "properties": {
                "note": note,
                "k": {"type": "integer", "minimum": 1, "maximum": 20, "description": "Default 10"}
            }, "required": ["note"]},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "graph_propose",
            "description": "Propose a connection for the user to review. It only records a proposal; no note is changed. `evidence` must be copied verbatim from the source note. kind: `link` (the source mentions the target note), `related` (the notes are about the same thing), `tag` (target is a tag name) or `entity` (target is a name that deserves its own note, only when it appears in at least 3 notes). Refusals say what to fix.",
            "inputSchema": {"type": "object", "properties": {
                "kind": {"type": "string", "enum": ["link", "related", "tag", "entity"]},
                "source": {"type": "string", "description": "Dex path of the note the evidence is quoted from"},
                "target": {"type": "string", "description": "An existing note (path or title), a tag name, or an entity name"},
                "evidence": {"type": "string", "description": "A sentence copied exactly from the source note"},
                "confidence": {"type": "number", "minimum": 0, "maximum": 1},
                "agent": agent,
                "model": {"type": "string", "description": "Model id that made the proposal, e.g. `claude-sonnet-4.5`"},
                "reason": {"type": "string", "description": "One short sentence: why the notes belong together"}
            }, "required": ["kind", "source", "target", "evidence", "confidence", "model"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true}
        },
        {
            "name": "graph_mapping_plan",
            "description": "Dry run for a mapping run: groups the notes that changed since they were last mapped into at most `max_jobs` jobs by folder and estimates the input tokens. Writes nothing. Pass `job` (e.g. `J03`) to list the notes of one job.",
            "inputSchema": {"type": "object", "properties": {
                "max_jobs": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Default 15"},
                "token_per_char": {"type": "number", "description": "Tokens per character, default 0.3"},
                "budget_tokens": {"type": "integer", "description": "Compare the estimate with this cap"},
                "job": {"type": "string", "description": "A job id from the plan: list its notes instead"}
            }},
            "annotations": {"readOnlyHint": true}
        },
        {
            "name": "graph_mapping_mark",
            "description": "Record notes as mapped, so the next plan skips them until they change. Call it at the end of a job for the notes you covered.",
            "inputSchema": {"type": "object", "properties": {
                "paths": {"type": "array", "items": {"type": "string"}, "description": "Dex paths of the notes covered"}
            }, "required": ["paths"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true}
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy::Privacy;

    const ALPHA: &str = "Alpha talks about the Nevio platform and links to [[Beta]].\n";
    const BETA: &str = "Beta covers the cockpit design system tokens and angular components.\n";
    const NEVIO: &str =
        "Nevio is a platform with cockpit design system tokens and angular components.\n";
    const LONELY: &str = "Nothing here, see [[Nowhere Land]].\n";
    const SECRET: &str =
        "Secret plan mentions Alpha and the cockpit design system tokens and angular components.\n";

    fn dex(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        d
    }

    fn tools_in(d: &tempfile::TempDir, blocked: &[&str], read_only: bool) -> Tools {
        Tools::new(Vault::open(d.path()).unwrap(), read_only)
            .with_privacy(Privacy::new(blocked.iter().map(|s| s.to_string())))
    }

    fn base() -> tempfile::TempDir {
        dex(&[
            ("Alpha.md", ALPHA),
            ("Beta.md", BETA),
            ("Nevio.md", NEVIO),
            ("Lonely.md", LONELY),
            ("Private/Secret.md", SECRET),
        ])
    }

    fn read(d: &tempfile::TempDir, p: &str) -> String {
        std::fs::read_to_string(d.path().join(p)).unwrap()
    }

    fn call(t: &mut Tools, name: &str, args: Value) -> Out {
        t.call(name, &args)
    }

    fn tree_snapshot(d: &tempfile::TempDir) -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
            let mut es: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
            es.sort_by_key(|e| e.file_name());
            for e in es {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, root, out);
                } else {
                    let rel = p.strip_prefix(root).unwrap().display().to_string();
                    out.push((
                        rel,
                        mapping::content_hash(&String::from_utf8_lossy(
                            &std::fs::read(&p).unwrap(),
                        )),
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(d.path(), d.path(), &mut out);
        out
    }

    // ----- privacy on every existing tool ------------------------------------

    #[test]
    fn blocked_folders_are_invisible_to_every_read_tool() {
        let d = dex(&[
            (
                "Public/Open.md",
                "# Open\n\nSee [[Hidden]] and [[Open friend]].\n",
            ),
            ("Public/Open friend.md", "friend zebra\n"),
            ("Private/Hidden.md", "hidden zebra secret\n"),
            ("Private/Deep/Hidden2.md", "more\n"),
            ("Privately/Ok.md", "not blocked\n"),
        ]);
        let mut t = tools_in(&d, &["Private"], false);
        let l = call(&mut t, "list_notes", json!({})).unwrap();
        assert!(l.starts_with("3 notes") && !l.contains("Private/"), "{l}");
        assert!(l.contains("Privately/Ok.md"), "{l}");
        assert!(call(&mut t, "list_notes", json!({"folder": "Private"})).is_err());
        assert!(call(&mut t, "list_notes", json!({"folder": "Private/Deep"})).is_err());
        assert!(call(&mut t, "read_note", json!({"path": "Private/Hidden"})).is_err());
        assert!(
            call(
                &mut t,
                "read_note",
                json!({"path": "Private/Deep/Hidden2.md"})
            )
            .is_err()
        );
        assert!(call(&mut t, "okf_read", json!({"path": "Private/Hidden"})).is_err());
        assert!(call(&mut t, "okf_index", json!({"folder": "Private"})).is_err());
        let s = call(&mut t, "search_notes", json!({"query": "zebra"})).unwrap();
        assert!(s.contains("Open friend") && !s.contains("Private"), "{s}");
        assert!(
            call(&mut t, "search_notes", json!({"query": "secret"}))
                .unwrap()
                .contains("no notes match")
        );
        let root = call(&mut t, "okf_index", json!({})).unwrap();
        assert!(
            root.contains("Privately") && !root.contains("/Private/"),
            "{root}"
        );
        // A visible note linking to a blocked one does not resolve it.
        let o = call(&mut t, "okf_read", json!({"path": "Public/Open"})).unwrap();
        assert!(
            o.contains("(/Public/Open%20friend.md)") && !o.contains("Private/"),
            "{o}"
        );
        // The same call is fine without the setting.
        let mut open = tools_in(&d, &[], false);
        assert!(call(&mut open, "read_note", json!({"path": "Private/Hidden"})).is_ok());
    }

    #[test]
    fn blocked_folders_refuse_every_write_and_change_nothing() {
        let d = dex(&[("Private/Hidden.md", "hidden\n"), ("Public/Ok.md", "ok\n")]);
        let before = tree_snapshot(&d);
        let mut t = tools_in(&d, &["Private"], false);
        let intent = json!({"nodes": [{"id": "a", "label": "A"}]});
        for (name, args) in [
            (
                "create_note",
                json!({"path": "Private/New", "content": "x"}),
            ),
            (
                "create_note",
                json!({"path": "Private/Deep/New", "content": "x"}),
            ),
            (
                "append_section",
                json!({"path": "Private/Hidden", "content": "x"}),
            ),
            ("add_task", json!({"path": "Private/Hidden", "text": "x"})),
            (
                "insert_drawing",
                json!({"path": "Private/Hidden", "intent": intent}),
            ),
            (
                "graph_propose",
                json!({"kind": "link", "source": "Private/Hidden", "target": "Public/Ok", "evidence": "hidden", "confidence": 0.9, "model": "m"}),
            ),
            ("graph_mapping_mark", json!({"paths": ["Private/Hidden"]})),
            (
                "graph_mapping_mark",
                json!({"paths": ["Public/Ok", "Private/Hidden"]}),
            ),
            ("graph_overview", json!({})),
        ] {
            let r = call(&mut t, name, args);
            if name == "graph_overview" {
                assert!(r.is_ok());
            } else {
                assert!(r.unwrap_err().contains("private"), "{name}");
            }
        }
        assert_eq!(
            tree_snapshot(&d),
            before,
            "nothing written, not even a mark"
        );
    }

    #[test]
    fn path_tricks_cannot_reach_a_blocked_folder() {
        let d = dex(&[("Private/Hidden.md", "hidden\n"), ("Public/Ok.md", "ok\n")]);
        let mut t = tools_in(&d, &["Private"], false);
        for p in [
            "Public/../Private/Hidden",
            "./Private/Hidden",
            "Private//Hidden",
            "/Private/Hidden",
            "Private\\Hidden",
            ".glyphdex/../Private/Hidden",
        ] {
            assert!(
                call(&mut t, "read_note", json!({"path": p})).is_err(),
                "{p}"
            );
        }
        // Hidden folders are never readable, blocked or not.
        assert!(call(&mut t, "read_note", json!({"path": ".glyphdex/graph/x"})).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("Private"), d.path().join("Public/alias"))
                .unwrap();
            let r = call(&mut t, "read_note", json!({"path": "Public/alias/Hidden"}));
            assert!(r.unwrap_err().contains("private"));
            assert!(call(&mut t, "create_note", json!({"path": "Public/alias/New"})).is_err());
            assert!(!d.path().join("Private/New.md").exists());
        }
        // On a case insensitive disk another letter case is the same folder.
        if d.path().join("private").exists() {
            assert!(call(&mut t, "read_note", json!({"path": "private/Hidden"})).is_err());
        }
    }

    #[test]
    fn nested_and_multiple_blocked_folders() {
        let d = dex(&[("A/B/n.md", "x\n"), ("A/m.md", "y\n"), ("C/o.md", "z\n")]);
        let mut t = tools_in(&d, &["A/B", "C/"], false);
        let l = call(&mut t, "list_notes", json!({})).unwrap();
        assert!(l.starts_with("1 notes") && l.contains("A/m.md"), "{l}");
        assert!(call(&mut t, "read_note", json!({"path": "A/B/n"})).is_err());
        assert!(call(&mut t, "read_note", json!({"path": "A/m"})).is_ok());
    }

    // ----- graph read tools ----------------------------------------------------

    #[test]
    fn overview_counts_the_visible_graph() {
        let d = base();
        let mut t = tools_in(&d, &["Private"], true);
        let o = call(&mut t, "graph_overview", json!({})).unwrap();
        assert!(o.contains("notes\t4\n"), "{o}");
        assert!(o.contains("links\t2 "), "{o}");
        assert!(o.contains("orphans\t2 "), "{o}");
        assert!(o.contains("ghosts\t1 "), "{o}");
        assert!(o.contains("components\t3 "), "{o}");
        assert!(o.contains("proposals pending\t0\n"), "{o}");
        assert!(
            o.contains("1\tAlpha.md\n1\tBeta.md\n") || o.contains("2\t"),
            "{o}"
        );
        assert!(!o.contains("Secret") && !o.contains("Private"), "{o}");
        // Deterministic.
        assert_eq!(o, call(&mut t, "graph_overview", json!({})).unwrap());
        // Without the setting the blocked note counts.
        let mut open = tools_in(&d, &[], true);
        assert!(
            call(&mut open, "graph_overview", json!({}))
                .unwrap()
                .contains("notes\t5\n")
        );
    }

    #[test]
    fn neighbors_show_direction_depth_and_ghosts() {
        let d = dex(&[
            ("A.md", "[[B]]\n"),
            ("B.md", "[[C]]\n"),
            ("C.md", "[[D]] and [[Missing]]\n"),
            ("D.md", "end\n"),
        ]);
        let mut t = tools_in(&d, &[], true);
        let n = call(&mut t, "graph_neighbors", json!({"note": "B"})).unwrap();
        assert!(n.contains("2 nodes within 1 hops of B.md"), "{n}");
        assert!(n.contains("1\tnote\tA.md\tin link\n"), "{n}");
        assert!(n.contains("1\tnote\tC.md\tout link"), "{n}");
        let n2 = call(
            &mut t,
            "graph_neighbors",
            json!({"note": "A.md", "depth": 3}),
        )
        .unwrap();
        assert!(n2.contains("2\tnote\tC.md\t-"), "{n2}");
        assert!(n2.contains("3\tnote\tD.md\t-"), "{n2}");
        assert!(n2.contains("3\tghost\t[[Missing]]\t-"), "{n2}");
        let capped = call(&mut t, "graph_neighbors", json!({"note": "A", "depth": 9})).unwrap();
        assert!(capped.contains("depth capped at 3"), "{capped}");
        assert!(
            call(&mut t, "graph_neighbors", json!({"note": "Nope"}))
                .unwrap_err()
                .contains("no note")
        );
        assert!(call(&mut t, "graph_neighbors", json!({})).is_err());
        assert!(call(&mut t, "graph_neighbors", json!({"note": "../x"})).is_err());
    }

    #[test]
    fn neighbors_never_show_blocked_notes() {
        let d = dex(&[
            ("Pub/A.md", "[[Secret]] and [[B]]\n"),
            ("Pub/B.md", "b\n"),
            ("Private/Secret.md", "[[A]]\n"),
        ]);
        let mut t = tools_in(&d, &["Private"], true);
        let n = call(
            &mut t,
            "graph_neighbors",
            json!({"note": "Pub/A", "depth": 3}),
        )
        .unwrap();
        assert!(!n.contains("Private/"), "{n}");
        assert!(n.contains("Pub/B.md"), "{n}");
        let r = call(&mut t, "graph_neighbors", json!({"note": "Private/Secret"}));
        assert!(r.unwrap_err().contains("private"));
        // By title too: the title of a blocked note does not resolve.
        let r = call(&mut t, "graph_neighbors", json!({"note": "Secret"}));
        assert!(r.unwrap_err().contains("no note"));
    }

    #[test]
    fn unlinked_mentions_come_with_evidence_and_range() {
        let d = base();
        let mut t = tools_in(&d, &["Private"], true);
        let m = call(&mut t, "graph_unlinked_mentions", json!({"note": "Alpha"})).unwrap();
        assert!(m.contains("1 unlinked mentions in Alpha.md"), "{m}");
        let row = m
            .lines()
            .find(|l| l.contains("Nevio.md"))
            .expect("a Nevio row");
        let start = ALPHA.find("Nevio").unwrap();
        assert!(
            row.starts_with(&format!("{start}-{}\t", start + 5)),
            "{row}"
        );
        assert!(row.contains("Nevio platform"), "{row}");
        let none = call(&mut t, "graph_unlinked_mentions", json!({"note": "Beta"})).unwrap();
        assert_eq!(none, "no unlinked mentions in Beta.md");
        assert!(
            call(
                &mut t,
                "graph_unlinked_mentions",
                json!({"note": "Private/Secret"})
            )
            .is_err()
        );
    }

    #[test]
    fn unlinked_mentions_of_a_blocked_title_are_hidden() {
        let d = dex(&[
            ("Pub/A.md", "We met the Zebra Project team yesterday.\n"),
            ("Private/Zebra Project.md", "secret\n"),
            ("Pub/Other.md", "Another thing entirely.\n"),
        ]);
        let mut t = tools_in(&d, &["Private"], true);
        let m = call(&mut t, "graph_unlinked_mentions", json!({"note": "Pub/A"})).unwrap();
        assert_eq!(m, "no unlinked mentions in Pub/A.md");
        let mut open = tools_in(&d, &[], true);
        let m = call(
            &mut open,
            "graph_unlinked_mentions",
            json!({"note": "Pub/A"}),
        )
        .unwrap();
        assert!(m.contains("Private/Zebra Project.md"), "{m}");
    }

    #[test]
    fn similar_ranks_twins_and_flags_existing_links() {
        let d = base();
        let mut t = tools_in(&d, &["Private"], true);
        let s = call(&mut t, "graph_similar", json!({"note": "Beta"})).unwrap();
        let first = s.lines().nth(2).unwrap();
        assert!(
            first.ends_with("\tNevio.md") && first.contains("\tno\t"),
            "{s}"
        );
        assert!(!s.contains("Private") && !s.contains("Secret"), "{s}");
        let a = call(&mut t, "graph_similar", json!({"note": "Nevio", "k": 50})).unwrap();
        assert!(a.contains("k capped at 20"), "{a}");
        // Beta and Alpha are linked: Alpha shares few terms but the flag is exact.
        let g = call(&mut t, "graph_similar", json!({"note": "Alpha", "k": 20})).unwrap();
        if let Some(row) = g.lines().find(|l| l.ends_with("\tBeta.md")) {
            assert!(row.contains("\tyes\t"), "{row}");
        }
        assert!(call(&mut t, "graph_similar", json!({"note": "Private/Secret"})).is_err());
        assert_eq!(
            call(&mut t, "graph_similar", json!({"note": "Lonely"})).unwrap(),
            "no similar notes for Lonely.md"
        );
    }

    #[test]
    fn the_cache_is_reused_and_dropped_when_a_note_changes() {
        let d = base();
        let mut t = tools_in(&d, &["Private"], false);
        for _ in 0..3 {
            call(&mut t, "graph_overview", json!({})).unwrap();
            call(&mut t, "graph_neighbors", json!({"note": "Alpha"})).unwrap();
            call(&mut t, "graph_similar", json!({"note": "Beta"})).unwrap();
            call(&mut t, "graph_unlinked_mentions", json!({"note": "Alpha"})).unwrap();
        }
        assert_eq!(t.cache.builds, [1, 1, 1], "built once, used many times");
        // A blocked note changing does not invalidate: it is not in the stamp.
        std::fs::write(d.path().join("Private/Secret.md"), "changed\n").unwrap();
        call(&mut t, "graph_overview", json!({})).unwrap();
        assert_eq!(t.cache.builds[0], 1);
        // A visible edit does, and the new link shows up.
        std::fs::write(
            d.path().join("Nevio.md"),
            format!("{NEVIO}See [[Alpha]] now.\n"),
        )
        .unwrap();
        let n = call(&mut t, "graph_neighbors", json!({"note": "Alpha"})).unwrap();
        assert!(n.contains("Nevio.md\tin link"), "{n}");
        call(&mut t, "graph_similar", json!({"note": "Beta"})).unwrap();
        call(&mut t, "graph_unlinked_mentions", json!({"note": "Alpha"})).unwrap();
        assert_eq!(t.cache.builds, [2, 2, 2]);
        // An added note too.
        std::fs::write(d.path().join("New.md"), "new\n").unwrap();
        assert!(
            call(&mut t, "graph_overview", json!({}))
                .unwrap()
                .contains("notes\t5\n")
        );
        assert_eq!(t.cache.builds[0], 3);
    }

    #[test]
    fn read_tools_work_read_only_and_write_nothing() {
        let d = base();
        let before = tree_snapshot(&d);
        let mut t = tools_in(&d, &[], true);
        for (n, a) in [
            ("graph_overview", json!({})),
            ("graph_neighbors", json!({"note": "Alpha"})),
            ("graph_unlinked_mentions", json!({"note": "Alpha"})),
            ("graph_similar", json!({"note": "Beta"})),
            ("graph_mapping_plan", json!({})),
        ] {
            assert!(call(&mut t, n, a).is_ok(), "{n}");
        }
        assert_eq!(tree_snapshot(&d), before);
    }

    // ----- graph_propose ---------------------------------------------------------

    fn propose(t: &mut Tools, extra: Value) -> Out {
        let mut a = json!({"kind": "link", "source": "Alpha", "target": "Nevio", "evidence": "the Nevio platform",
            "confidence": 0.8, "agent": "kiro-crew/claude", "model": "claude-x", "reason": "named in the text"});
        for (k, v) in extra.as_object().unwrap() {
            if v.is_null() {
                a.as_object_mut().unwrap().remove(k);
            } else {
                a[k] = v.clone();
            }
        }
        t.call("graph_propose", &a)
    }

    #[test]
    fn propose_records_a_pending_proposal_and_changes_no_note() {
        let d = base();
        let before_notes: Vec<_> = ["Alpha.md", "Nevio.md"]
            .iter()
            .map(|p| read(&d, p))
            .collect();
        let mut t = tools_in(&d, &[], false);
        let r = propose(&mut t, json!({})).unwrap();
        assert!(
            r.starts_with("proposed ") && r.contains("no note was changed"),
            "{r}"
        );
        let log = read(&d, ".glyphdex/graph/proposals.jsonl");
        assert_eq!(log.lines().count(), 1, "{log}");
        let v: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
        assert_eq!(v["kind"], "link");
        assert_eq!(v["source"], "Alpha.md");
        assert_eq!(v["target"], "Nevio.md");
        assert_eq!(v["status"], "pending");
        assert_eq!(v["origin"]["agent"], "kiro-crew/claude");
        assert_eq!(v["origin"]["model"], "claude-x");
        assert_eq!(v["reason"], "named in the text");
        let after: Vec<_> = ["Alpha.md", "Nevio.md"]
            .iter()
            .map(|p| read(&d, p))
            .collect();
        assert_eq!(before_notes, after);
        assert!(
            call(&mut t, "graph_overview", json!({}))
                .unwrap()
                .contains("proposals pending\t1\n")
        );
        // Entity, tag and related kinds.
        let e = propose(
            &mut t,
            json!({"kind": "entity", "target": "Orion Programme", "evidence": "Alpha talks about"}),
        );
        assert!(e.unwrap().starts_with("proposed "));
        let tag = propose(
            &mut t,
            json!({"kind": "tag", "target": "#platform", "evidence": "Nevio platform"}),
        );
        assert!(tag.unwrap().starts_with("proposed "));
        let rel = propose(
            &mut t,
            json!({"kind": "related", "source": "Beta", "target": "Nevio", "evidence": "design system tokens"}),
        );
        assert!(rel.unwrap().starts_with("proposed "));
    }

    #[test]
    fn propose_rejections_are_readable_and_write_nothing() {
        let d = base();
        let mut t = tools_in(&d, &["Private"], false);
        let cases = [
            (
                json!({"evidence": "words that are not in the note"}),
                "verbatim",
            ),
            (json!({"evidence": "  "}), "evidence is empty"),
            (
                json!({"target": "No Such Note"}),
                "not a note of this vault",
            ),
            (json!({"source": "Missing"}), "does not exist"),
            (json!({"target": "Alpha"}), "same note"),
            (
                json!({"source": "Alpha", "target": "Beta", "evidence": "links to"}),
                "already links",
            ),
            (
                json!({"kind": "tag", "target": "two words"}),
                "not a valid tag",
            ),
            (
                json!({"kind": "entity", "target": "Beta"}),
                "already exists",
            ),
            (json!({"kind": "wat"}), "use link, related, tag or entity"),
            (json!({"confidence": 1.5}), "confidence"),
            (json!({"confidence": null}), "confidence"),
            (json!({"model": null}), "model"),
            (json!({"agent": "human:me"}), "agent"),
            (json!({"source": "../x"}), "cannot be empty"),
        ];
        for (extra, want) in cases {
            let e = propose(&mut t, extra.clone()).unwrap_err();
            assert!(e.contains(want), "{extra}: {e}");
        }
        assert!(
            propose(&mut t, json!({"evidence": "x"}))
                .unwrap_err()
                .contains("hint:")
        );
        assert!(!d.path().join(".glyphdex/graph/proposals.jsonl").exists());
        // A blocked target is indistinguishable from a missing one.
        let e = propose(
            &mut t,
            json!({"source": "Alpha", "target": "Private/Secret"}),
        )
        .unwrap_err();
        assert!(e.contains("not a note of this vault"), "{e}");
        let e = propose(&mut t, json!({"source": "Alpha", "target": "Secret"})).unwrap_err();
        assert!(!e.contains("Private"), "{e}");
        let e = propose(
            &mut t,
            json!({"kind": "entity", "target": "Secret", "evidence": "Alpha talks about"}),
        )
        .unwrap_err();
        assert!(!e.contains("Private"), "{e}");
    }

    #[test]
    fn propose_refuses_duplicates_and_rejected_pairs() {
        let d = base();
        let mut t = tools_in(&d, &[], false);
        let id = propose(&mut t, json!({})).unwrap();
        let id = id.split_whitespace().nth(1).unwrap().to_string();
        assert!(
            propose(&mut t, json!({}))
                .unwrap_err()
                .contains("already exists")
        );
        let store = ProposalStore::open(d.path()).unwrap();
        store
            .set_status(&id, props::Status::Rejected, Some("no".into()))
            .unwrap();
        assert!(propose(&mut t, json!({})).unwrap_err().contains("rejected"));
    }

    #[test]
    fn propose_is_a_write_and_read_only_refuses_it() {
        let d = base();
        let mut t = tools_in(&d, &[], true);
        for (n, a) in [
            ("graph_propose", json!({"kind": "link"})),
            ("graph_mapping_mark", json!({"paths": ["Alpha"]})),
        ] {
            assert!(call(&mut t, n, a).unwrap_err().contains("read-only"), "{n}");
        }
        assert!(!d.path().join(".glyphdex").exists());
    }

    #[test]
    fn there_is_no_tool_that_edits_links() {
        let names: Vec<String> = crate::tools::definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect();
        for n in &names {
            assert!(
                !n.contains("accept") && !n.contains("link_note") && !n.contains("set_link"),
                "{n}"
            );
        }
        let graph: Vec<_> = names.iter().filter(|n| n.starts_with("graph_")).collect();
        assert_eq!(graph.len(), 7, "{graph:?}");
    }

    // ----- mapping ---------------------------------------------------------------

    fn big_dex() -> tempfile::TempDir {
        let mut files: Vec<(String, String)> = Vec::new();
        for i in 0..30 {
            files.push((format!("Huge/Sub{}/n{i}.md", i % 3), "word ".repeat(400)));
        }
        for i in 0..4 {
            files.push((format!("Small{i}/n.md"), "tiny note\n".into()));
        }
        files.push(("Private/p1.md".into(), "x ".repeat(5000)));
        files.push(("Private/Deep/p2.md".into(), "x ".repeat(5000)));
        files.push(("Root.md".into(), "root\n".into()));
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        dex(&refs)
    }

    #[test]
    fn the_plan_groups_by_folder_and_skips_blocked_folders() {
        let d = big_dex();
        let mut t = tools_in(&d, &["Private"], true);
        let p = call(&mut t, "graph_mapping_plan", json!({"max_jobs": 5})).unwrap();
        assert!(p.contains("35 notes to map of 35 visible"), "{p}");
        assert!(p.contains("(dry run, nothing written)"), "{p}");
        assert!(!p.contains("Private"), "{p}");
        let jobs: Vec<&str> = p.lines().filter(|l| l.starts_with('J')).collect();
        assert!(!jobs.is_empty() && jobs.len() <= 5, "{p}");
        assert!(jobs.iter().any(|j| j.contains("Huge/Sub0")), "{p}");
        let total: u64 = jobs
            .iter()
            .map(|j| j.split('\t').nth(1).unwrap().parse::<u64>().unwrap())
            .sum();
        assert_eq!(total, 35);
        // Tokens: chars x 0.3 + per note + per job.
        let tl = p.lines().find(|l| l.starts_with("total")).unwrap();
        assert!(tl.starts_with("total\t35\t"), "{tl}");
        // One job lists its notes.
        let id = jobs[0].split('\t').next().unwrap();
        let one = call(
            &mut t,
            "graph_mapping_plan",
            json!({"max_jobs": 5, "job": id}),
        )
        .unwrap();
        assert!(one.starts_with(&format!("job {id} (")), "{one}");
        assert!(
            call(
                &mut t,
                "graph_mapping_plan",
                json!({"max_jobs": 5, "job": "J99"})
            )
            .is_err()
        );
        // Budget line.
        let b = call(&mut t, "graph_mapping_plan", json!({"budget_tokens": 10})).unwrap();
        assert!(b.contains("OVER BUDGET"), "{b}");
        let b = call(
            &mut t,
            "graph_mapping_plan",
            json!({"budget_tokens": 100000000}),
        )
        .unwrap();
        assert!(b.contains("within budget"), "{b}");
        // Deterministic, and bounded arguments.
        assert_eq!(
            p,
            call(&mut t, "graph_mapping_plan", json!({"max_jobs": 5})).unwrap()
        );
        assert!(call(&mut t, "graph_mapping_plan", json!({"token_per_char": 0})).is_err());
        // Without the setting the private notes are planned too.
        let mut open = tools_in(&d, &[], true);
        let all = call(&mut open, "graph_mapping_plan", json!({"max_jobs": 5})).unwrap();
        assert!(all.contains("37 notes to map of 37 visible"), "{all}");
    }

    #[test]
    fn the_plan_is_incremental_after_marks_and_edits() {
        let d = dex(&[
            ("A/1.md", "one\n"),
            ("A/2.md", "two\n"),
            ("B/1.md", "three\n"),
            ("C/1.md", "four\n"),
        ]);
        let mut t = tools_in(&d, &[], false);
        let p = call(&mut t, "graph_mapping_plan", json!({"max_jobs": 3})).unwrap();
        assert!(p.contains("4 notes to map of 4"), "{p}");
        let r = call(
            &mut t,
            "graph_mapping_mark",
            json!({"paths": ["A/1", "A/2.md", "B/1"]}),
        )
        .unwrap();
        assert!(r.starts_with("marked 3 notes"), "{r}");
        let state: Value =
            serde_json::from_str(&read(&d, ".glyphdex/graph/mapping-state.json")).unwrap();
        assert!(
            state["notes"]["A/1.md"]["hash"].is_string()
                && state["notes"]["B/1.md"]["mtime_ns"].is_number()
        );
        let p = call(&mut t, "graph_mapping_plan", json!({"max_jobs": 3})).unwrap();
        assert!(p.contains("1 notes to map of 4"), "{p}");
        assert!(p.contains("C"), "{p}");
        // Editing a mapped note brings it back; a touch without change does not.
        std::fs::write(d.path().join("A/1.md"), "one, edited\n").unwrap();
        let p = call(&mut t, "graph_mapping_plan", json!({"max_jobs": 3})).unwrap();
        assert!(p.contains("2 notes to map of 4"), "{p}");
        call(
            &mut t,
            "graph_mapping_mark",
            json!({"paths": ["A/1", "C/1"]}),
        )
        .unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(d.path().join("A/1.md"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let p = call(&mut t, "graph_mapping_plan", json!({"max_jobs": 3})).unwrap();
        assert!(p.starts_with("nothing to map: all 4 visible notes"), "{p}");
        // Unknown notes are refused and nothing is marked.
        assert!(
            call(
                &mut t,
                "graph_mapping_mark",
                json!({"paths": ["A/1", "Nope"]})
            )
            .is_err()
        );
        assert!(call(&mut t, "graph_mapping_mark", json!({"paths": []})).is_err());
        assert!(call(&mut t, "graph_mapping_mark", json!({"paths": ["../x"]})).is_err());
        // A damaged state file is an error, never a silent full remap.
        std::fs::write(d.path().join(".glyphdex/graph/mapping-state.json"), "{nope").unwrap();
        assert!(
            call(&mut t, "graph_mapping_plan", json!({}))
                .unwrap_err()
                .contains("mapping-state.json")
        );
    }

    #[test]
    fn job_ids_survive_marking() {
        let d = dex(&[
            ("A/1.md", "one\n"),
            ("B/1.md", "two\n"),
            ("C/1.md", "three\n"),
        ]);
        let mut t = tools_in(&d, &[], false);
        let ids = |t: &mut Tools| -> Vec<String> {
            call(t, "graph_mapping_plan", json!({"max_jobs": 3}))
                .unwrap()
                .lines()
                .filter(|l| l.starts_with('J'))
                .map(|l| l.split('\t').next().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids(&mut t), ["J01", "J02", "J03"]);
        call(&mut t, "graph_mapping_mark", json!({"paths": ["A/1"]})).unwrap();
        assert_eq!(ids(&mut t), ["J02", "J03"]);
    }

    #[test]
    fn there_is_no_mapping_reset_tool() {
        let names = crate::tools::definitions();
        assert!(
            names
                .as_array()
                .unwrap()
                .iter()
                .all(|d| !d["name"].as_str().unwrap().contains("reset"))
        );
    }
}
