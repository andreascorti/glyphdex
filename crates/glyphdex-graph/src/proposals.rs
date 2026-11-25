//! Proposals: suggested connections with evidence, their JSON lines store and
//! the validation every proposal goes through (agents included).
//!
//! Storage under `<dex>/.glyphdex/graph/`:
//! - `proposals.jsonl`: append only log of proposal states, the last line per
//!   id wins. Status changes append, so a concurrent writer never loses a
//!   line. `compact` rewrites it atomically with the last state per id.
//! - `rejected.jsonl`: one line per rejected `(source, target)` pair, so it is
//!   never suggested again.
//!
//! All writes hold a lock file (`.lock` next to the data) so appends and
//! compaction from two stores or two processes serialize.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glyphdex_core::links::resolve_link;
use glyphdex_core::{Note, Vault};
use serde::{Deserialize, Serialize};

use crate::mentions::{Mention, stem};

/// Proposals below this confidence are hidden by default in list filters.
pub const CONFIDENCE_FLOOR: f32 = 0.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Replace a plain mention by a wikilink, in place.
    Link,
    Tag,
    /// A named entity that deserves a note of its own (created on accept).
    Entity,
    /// An entry in the `## Related` section of the source note.
    Related,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Link => "link",
            Kind::Tag => "tag",
            Kind::Entity => "entity",
            Kind::Related => "related",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Origin {
    Computed,
    Agent { agent: String, model: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub kind: Kind,
    /// Vault relative path of the note the proposal is about.
    pub source: String,
    /// A note path (Link, Related), a tag name (Tag) or an entity name (Entity).
    pub target: String,
    pub evidence: String,
    pub confidence: f32,
    pub origin: Origin,
    /// RFC 3339.
    pub created_at: String,
    pub status: Status,
    /// Why (a short reason from the agent, or why it was rejected).
    pub reason: Option<String>,
}

/// Stable id: FNV-1a 64 over kind, source and target.
pub fn proposal_id(kind: Kind, source: &str, target: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in [kind.as_str(), "\0", source, "\0", target] {
        for b in part.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{h:016x}")
}

/// What a producer (computed or agent) submits. Validation turns it into a
/// [`Proposal`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProposalDraft {
    pub kind: Kind,
    pub source: String,
    pub target: String,
    pub evidence: String,
    pub confidence: f32,
    pub origin: Origin,
    pub reason: Option<String>,
}

impl ProposalDraft {
    /// A computed Link draft for an unlinked mention.
    pub fn from_mention(m: &Mention) -> ProposalDraft {
        ProposalDraft {
            kind: Kind::Link,
            source: m.source.clone(),
            target: m.target.clone(),
            evidence: m.evidence.clone(),
            confidence: 0.9,
            origin: Origin::Computed,
            reason: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub status: Option<Status>,
    pub kind: Option<Kind>,
    pub source: Option<String>,
    /// Include proposals below [`CONFIDENCE_FLOOR`].
    pub include_low_confidence: bool,
}

/// Result of reading the log.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// Latest state per id, in first-seen order.
    pub proposals: Vec<Proposal>,
    /// Lines that could not be parsed. They are skipped and kept on disk.
    pub malformed: usize,
}

pub struct ProposalStore {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct RejectedLine {
    source: String,
    target: String,
    kind: Kind,
    at: String,
    reason: Option<String>,
}

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Appends one line, repairing a previous line that lacks its newline.
fn append_line(path: &Path, line: &str) -> io::Result<()> {
    let needs_nl = match fs::read(path) {
        Ok(b) => !b.is_empty() && b.last() != Some(&b'\n'),
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let mut buf = String::new();
    if needs_nl {
        buf.push('\n');
    }
    buf.push_str(line);
    buf.push('\n');
    f.write_all(buf.as_bytes())?;
    f.sync_all()
}

/// Temp file in the same folder, fsync, rename over the target.
fn write_replace(path: &Path, contents: &str) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let res = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn read_lines<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<(Vec<T>, usize)> {
    let text = match fs::read(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(e) => return Err(e),
    };
    let (mut ok, mut bad) = (Vec::new(), 0);
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str(l) {
            Ok(v) => ok.push(v),
            Err(_) => bad += 1,
        }
    }
    Ok((ok, bad))
}

impl ProposalStore {
    /// Store for the dex at `dex_root`. Creates `.glyphdex/graph/` on first write.
    pub fn open(dex_root: impl AsRef<Path>) -> io::Result<ProposalStore> {
        let dir = dex_root.as_ref().join(".glyphdex").join("graph");
        fs::create_dir_all(&dir)?;
        Ok(ProposalStore { dir })
    }

    fn proposals_path(&self) -> PathBuf {
        self.dir.join("proposals.jsonl")
    }

    fn rejected_path(&self) -> PathBuf {
        self.dir.join("rejected.jsonl")
    }

    fn lock(&self) -> io::Result<Lock> {
        let path = self.dir.join(".lock");
        let start = Instant::now();
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    // shortcut: a lock older than 30 s is a crashed writer; break it.
                    let stale = fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(30));
                    if stale {
                        let _ = fs::remove_file(&path);
                    } else if start.elapsed() > Duration::from_secs(10) {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "graph store is locked",
                        ));
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Reads the log: latest state per id, malformed lines counted.
    pub fn load(&self) -> io::Result<Loaded> {
        let (lines, malformed) = read_lines::<Proposal>(&self.proposals_path())?;
        let mut pos: HashMap<String, usize> = HashMap::new();
        let mut proposals: Vec<Proposal> = Vec::new();
        for p in lines {
            match pos.get(&p.id) {
                Some(&i) => proposals[i] = p,
                None => {
                    pos.insert(p.id.clone(), proposals.len());
                    proposals.push(p);
                }
            }
        }
        Ok(Loaded {
            proposals,
            malformed,
        })
    }

    /// Adds a proposal. Returns false (nothing written) when its id is already
    /// pending or accepted, or its pair was rejected before.
    pub fn add(&self, p: &Proposal) -> io::Result<bool> {
        let _lock = self.lock()?;
        let loaded = self.load()?;
        if loaded
            .proposals
            .iter()
            .any(|e| e.id == p.id && e.status != Status::Rejected)
            || self
                .rejected_pairs()?
                .contains(&(p.source.clone(), p.target.clone()))
        {
            return Ok(false);
        }
        append_line(
            &self.proposals_path(),
            &serde_json::to_string(p).map_err(io::Error::other)?,
        )?;
        Ok(true)
    }

    /// Adds many proposals with one lock, one read and one disk sync (a scan
    /// adds hundreds, and a sync per line took close to a minute). The answer
    /// has one flag per input, with the same meaning as `add`; duplicates inside
    /// the batch count once.
    pub fn add_many(&self, ps: &[Proposal]) -> io::Result<Vec<bool>> {
        if ps.is_empty() {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let loaded = self.load()?;
        let rejected = self.rejected_pairs()?;
        let mut known: HashSet<&str> = loaded
            .proposals
            .iter()
            .filter(|e| e.status != Status::Rejected)
            .map(|e| e.id.as_str())
            .collect();
        let mut out = Vec::with_capacity(ps.len());
        let mut lines = String::new();
        for p in ps {
            if known.contains(p.id.as_str())
                || rejected.contains(&(p.source.clone(), p.target.clone()))
            {
                out.push(false);
                continue;
            }
            known.insert(p.id.as_str());
            lines.push_str(&serde_json::to_string(p).map_err(io::Error::other)?);
            lines.push('\n');
            out.push(true);
        }
        if !lines.is_empty() {
            // `append_line` adds the newline itself and repairs a missing one.
            append_line(&self.proposals_path(), lines.trim_end_matches('\n'))?;
        }
        Ok(out)
    }

    /// Sets the status of many proposals with one lock and one disk sync per
    /// file. Unknown ids are skipped; returns how many changed. Rejecting also
    /// remembers each pair, like `set_status`.
    pub fn set_status_many(
        &self,
        ids: &[String],
        status: Status,
        reason: Option<String>,
    ) -> io::Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let _lock = self.lock()?;
        let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut proposals = String::new();
        let mut rejected = String::new();
        let mut changed = 0;
        for mut p in self.load()?.proposals {
            if !want.contains(p.id.as_str()) {
                continue;
            }
            p.status = status;
            if reason.is_some() {
                p.reason = reason.clone();
            }
            if status == Status::Rejected {
                let line = RejectedLine {
                    source: p.source.clone(),
                    target: p.target.clone(),
                    kind: p.kind,
                    at: now(),
                    reason: p.reason.clone(),
                };
                rejected.push_str(&serde_json::to_string(&line).map_err(io::Error::other)?);
                rejected.push('\n');
            }
            proposals.push_str(&serde_json::to_string(&p).map_err(io::Error::other)?);
            proposals.push('\n');
            changed += 1;
        }
        // The rejection memory first: if the second write fails, the pairs
        // are already remembered and the proposals stay pending.
        if !rejected.is_empty() {
            append_line(&self.rejected_path(), rejected.trim_end_matches('\n'))?;
        }
        if !proposals.is_empty() {
            append_line(&self.proposals_path(), proposals.trim_end_matches('\n'))?;
        }
        Ok(changed)
    }

    pub fn list(&self, f: &Filter) -> io::Result<Vec<Proposal>> {
        let mut v: Vec<Proposal> = self
            .load()?
            .proposals
            .into_iter()
            .filter(|p| f.status.is_none_or(|s| p.status == s))
            .filter(|p| f.kind.is_none_or(|k| p.kind == k))
            .filter(|p| f.source.as_ref().is_none_or(|s| &p.source == s))
            .filter(|p| f.include_low_confidence || p.confidence >= CONFIDENCE_FLOOR)
            // Archived notes get no suggestions; they come back on restore.
            .filter(|p| {
                !(glyphdex_core::archive::is_archived(&p.source)
                    || glyphdex_core::archive::is_archived(&p.target))
            })
            .collect();
        v.sort_by(|a, b| {
            b.confidence
                .total_cmp(&a.confidence)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(v)
    }

    /// Sets the status of proposal `id`. Rejecting also remembers the pair.
    /// Returns false when the id is unknown.
    pub fn set_status(&self, id: &str, status: Status, reason: Option<String>) -> io::Result<bool> {
        let _lock = self.lock()?;
        let Some(mut p) = self.load()?.proposals.into_iter().find(|p| p.id == id) else {
            return Ok(false);
        };
        p.status = status;
        if reason.is_some() {
            p.reason = reason;
        }
        if status == Status::Rejected {
            let line = RejectedLine {
                source: p.source.clone(),
                target: p.target.clone(),
                kind: p.kind,
                at: now(),
                reason: p.reason.clone(),
            };
            append_line(
                &self.rejected_path(),
                &serde_json::to_string(&line).map_err(io::Error::other)?,
            )?;
        }
        append_line(
            &self.proposals_path(),
            &serde_json::to_string(&p).map_err(io::Error::other)?,
        )?;
        Ok(true)
    }

    fn rejected_pairs(&self) -> io::Result<HashSet<(String, String)>> {
        let (lines, _) = read_lines::<RejectedLine>(&self.rejected_path())?;
        Ok(lines.into_iter().map(|l| (l.source, l.target)).collect())
    }

    /// True when `(source, target)` was rejected, whatever the kind.
    pub fn is_rejected(&self, source: &str, target: &str) -> io::Result<bool> {
        Ok(self
            .rejected_pairs()?
            .contains(&(source.to_string(), target.to_string())))
    }

    /// Rewrites both files with one line per proposal (latest state) and one
    /// per rejected pair. Malformed lines are kept at the end, never dropped.
    /// The old files stay intact when a write fails.
    pub fn compact(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        for (path, key_of) in [
            (
                self.proposals_path(),
                key_proposal as fn(&serde_json::Value) -> Option<String>,
            ),
            (self.rejected_path(), key_rejected),
        ] {
            let text = match fs::read(&path) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let mut order: Vec<String> = Vec::new();
            let mut latest: HashMap<String, String> = HashMap::new();
            let mut junk: Vec<&str> = Vec::new();
            for l in text.lines().filter(|l| !l.trim().is_empty()) {
                match serde_json::from_str::<serde_json::Value>(l)
                    .ok()
                    .and_then(|v| key_of(&v))
                {
                    Some(k) => {
                        if latest.insert(k.clone(), l.to_string()).is_none() {
                            order.push(k);
                        }
                    }
                    None => junk.push(l),
                }
            }
            let mut out = String::new();
            for k in &order {
                out.push_str(&latest[k]);
                out.push('\n');
            }
            for l in junk {
                out.push_str(l);
                out.push('\n');
            }
            write_replace(&path, &out)?;
        }
        Ok(())
    }

    /// Snapshot for [`validate`].
    pub fn view(&self) -> io::Result<StoreView> {
        Ok(StoreView {
            proposals: self.load()?.proposals,
            rejected: self.rejected_pairs()?,
        })
    }
}

fn key_proposal(v: &serde_json::Value) -> Option<String> {
    serde_json::from_value::<Proposal>(v.clone())
        .ok()
        .map(|p| p.id)
}

fn key_rejected(v: &serde_json::Value) -> Option<String> {
    serde_json::from_value::<RejectedLine>(v.clone())
        .ok()
        .map(|r| format!("{}\0{}", r.source, r.target))
}

/// What validation needs to know about the store.
#[derive(Debug, Clone, Default)]
pub struct StoreView {
    pub proposals: Vec<Proposal>,
    pub rejected: HashSet<(String, String)>,
}

/// Why a draft was refused. The messages tell an agent what to fix.
#[derive(Debug, Clone, PartialEq)]
pub enum Rejection {
    SourceMissing(String),
    EvidenceEmpty,
    EvidenceNotInSource,
    TargetMissing(String),
    EntityNameEmpty,
    EntityHasNote(String),
    TagInvalid(String),
    SelfLink,
    AlreadyLinked,
    Duplicate(String),
    PreviouslyRejected,
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Rejection::SourceMissing(s) => write!(
                f,
                "source note '{s}' does not exist; use a vault relative path such as 'folder/Note.md'"
            ),
            Rejection::EvidenceEmpty => write!(
                f,
                "evidence is empty; quote the sentence of the source note that justifies the proposal"
            ),
            Rejection::EvidenceNotInSource => write!(
                f,
                "evidence is not a verbatim quote of the source note; copy the text exactly as written (whitespace differences are ignored)"
            ),
            Rejection::TargetMissing(t) => write!(
                f,
                "target '{t}' is not a note of this vault; use an existing note path or title, or propose kind 'entity' with a name"
            ),
            Rejection::EntityNameEmpty => {
                write!(f, "entity name is empty; put the entity name in target")
            }
            Rejection::EntityHasNote(p) => write!(
                f,
                "a note for this entity already exists ({p}); propose a 'link' or 'related' to it instead"
            ),
            Rejection::TagInvalid(t) => write!(
                f,
                "'{t}' is not a valid tag; use letters, digits, '-', '_' or '/' without spaces"
            ),
            Rejection::SelfLink => write!(f, "source and target are the same note"),
            Rejection::AlreadyLinked => write!(f, "the source note already links to the target"),
            Rejection::Duplicate(id) => write!(f, "this proposal already exists ({id})"),
            Rejection::PreviouslyRejected => write!(
                f,
                "the user rejected this connection before; do not propose it again"
            ),
        }
    }
}

impl std::error::Error for Rejection {}

/// Collapses whitespace runs to one space and trims.
pub fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn valid_tag(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
        && !t.chars().all(|c| c.is_numeric())
}

/// Checks a draft against the vault and the store and returns the proposal to
/// store. Nothing is written. Evidence must be a verbatim substring of the
/// source note (after whitespace normalisation), so invented quotes are refused.
pub fn validate(
    vault: &Vault,
    draft: &ProposalDraft,
    view: &StoreView,
) -> Result<Proposal, Rejection> {
    let files = vault.scan().unwrap_or_default();
    let source = draft.source.trim();
    if !files.iter().any(|f| f.rel == source) {
        return Err(Rejection::SourceMissing(draft.source.clone()));
    }
    let text = vault
        .read(source)
        .map_err(|_| Rejection::SourceMissing(draft.source.clone()))?;
    let ev = normalize_ws(&draft.evidence);
    if ev.is_empty() {
        return Err(Rejection::EvidenceEmpty);
    }
    if !normalize_ws(&text).contains(&ev) {
        return Err(Rejection::EvidenceNotInSource);
    }
    let raw_target = draft.target.trim();
    let target = match draft.kind {
        Kind::Entity => {
            let name = normalize_ws(raw_target);
            if name.is_empty() {
                return Err(Rejection::EntityNameEmpty);
            }
            if let Some(i) = resolve_link(&files, &name) {
                return Err(Rejection::EntityHasNote(files[i].rel.clone()));
            }
            name
        }
        Kind::Tag => {
            let t = raw_target.trim_start_matches('#');
            if !valid_tag(t) {
                return Err(Rejection::TagInvalid(draft.target.clone()));
            }
            t.to_string()
        }
        Kind::Link | Kind::Related => {
            let by_path = files.iter().position(|f| f.rel == raw_target);
            let i = by_path
                .or_else(|| resolve_link(&files, raw_target))
                .ok_or_else(|| Rejection::TargetMissing(draft.target.clone()))?;
            let t = files[i].rel.clone();
            if t == source {
                return Err(Rejection::SelfLink);
            }
            let note = Note::parse(&text);
            if note
                .links
                .iter()
                .any(|l| resolve_link(&files, &l.target).is_some_and(|j| files[j].rel == t))
            {
                return Err(Rejection::AlreadyLinked);
            }
            t
        }
    };
    // NaN and infinities are not confidences: they count as 0 (hidden by default).
    let confidence = if draft.confidence.is_finite() {
        draft.confidence.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let id = proposal_id(draft.kind, source, &target);
    if view
        .rejected
        .contains(&(source.to_string(), target.clone()))
        || view
            .proposals
            .iter()
            .any(|p| p.id == id && p.status == Status::Rejected)
    {
        return Err(Rejection::PreviouslyRejected);
    }
    if view.proposals.iter().any(|p| p.id == id) {
        return Err(Rejection::Duplicate(id));
    }
    Ok(Proposal {
        id,
        kind: draft.kind,
        source: source.to_string(),
        target,
        evidence: draft.evidence.trim().to_string(),
        confidence,
        origin: draft.origin.clone(),
        created_at: now(),
        status: Status::Pending,
        reason: draft.reason.clone(),
    })
}

/// Title of a note path, as written inside `[[ ]]`.
pub fn title_of(path: &str) -> &str {
    stem(path)
}
