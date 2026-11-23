//! Mapping plan and state for the agent mapping run (docs/integrations/18-graph-mapping.md).
//!
//! The planner groups the notes into at most `max_jobs` jobs by folder. The
//! grouping is computed over ALL visible notes, then reduced to the notes that
//! changed since they were last mapped, so a job keeps its id and its notes
//! while other workers mark theirs as mapped.
//!
//! State: `.glyphdex/graph/mapping-state.json`, a map from note path to the
//! mtime, content hash and time of its last mapping.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const STATE_REL: &str = ".glyphdex/graph/mapping-state.json";

/// Fixed input a worker spends per job: the mapper prompt and tool schemas.
pub const JOB_OVERHEAD_TOKENS: u64 = 3000;
/// Input a worker spends per note on tool results (neighbors, similar,
/// mentions) besides reading the note.
pub const NOTE_TOOL_TOKENS: u64 = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub mtime_ns: i64,
    pub hash: String,
    pub mapped_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub notes: BTreeMap<String, Entry>,
}

/// FNV-1a 64 of the text, as 16 hex digits.
pub fn content_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

impl State {
    pub fn parse(text: &str) -> Result<State, String> {
        serde_json::from_str(text).map_err(|e| {
            format!("{STATE_REL} is not readable ({e}); fix it or delete the file by hand to map everything again")
        })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("state serialises") + "\n"
    }

    /// True when the note needs mapping: never mapped, or its mtime moved and
    /// its content differs from what was mapped.
    /// shortcut: an edit that keeps the mtime is missed; upgrade by also
    /// storing the size.
    pub fn is_changed(&self, rel: &str, mtime_ns: i64, text: impl FnOnce() -> String) -> bool {
        match self.notes.get(rel) {
            None => true,
            Some(e) if e.mtime_ns == mtime_ns => false,
            Some(e) => e.hash != content_hash(&text()),
        }
    }
}

/// Exclusive lock for the read-modify-write of the state: several workers
/// (separate server processes) mark notes at the same time.
pub struct Lock(PathBuf);

impl Lock {
    pub fn acquire(dir: PathBuf) -> io::Result<Lock> {
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("mapping-state.lock");
        let start = Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    // shortcut: a lock older than 30 s is a crashed writer; break it.
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(30));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                    } else if start.elapsed() > Duration::from_secs(10) {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "the mapping state is locked by another worker",
                        ));
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One note as the planner sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub rel: String,
    pub chars: u64,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    /// Folders the job covers; a split folder carries `(part i/n)`.
    pub folders: Vec<String>,
    /// All the job's notes, changed or not.
    pub items: Vec<Item>,
}

impl Job {
    pub fn changed(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.changed)
    }

    pub fn note_count(&self) -> usize {
        self.changed().count()
    }

    pub fn chars(&self) -> u64 {
        self.changed().map(|i| i.chars).sum()
    }

    pub fn tokens(&self, token_per_char: f64) -> u64 {
        (self.chars() as f64 * token_per_char).ceil() as u64
            + self.note_count() as u64 * NOTE_TOOL_TOKENS
            + JOB_OVERHEAD_TOKENS
    }
}

/// A group of notes that stays together: one folder, or one part of it.
struct Leaf {
    label: String,
    items: Vec<Item>,
    chars: u64,
}

fn total(items: &[Item]) -> u64 {
    items.iter().map(|i| i.chars).sum()
}

/// Splits `items` (all under `folder`, sorted by path) until each leaf is at
/// most `cap` characters, or cannot be split further: by subfolder first,
/// then, for a single big folder, into consecutive parts.
fn split(folder: &str, items: Vec<Item>, cap: u64, out: &mut Vec<Leaf>) {
    let chars = total(&items);
    let label = if folder.is_empty() { "(root)" } else { folder };
    if chars <= cap || items.len() <= 1 {
        out.push(Leaf {
            label: label.into(),
            items,
            chars,
        });
        return;
    }
    // Group by the next path segment below `folder`; direct notes go first.
    let skip = if folder.is_empty() {
        0
    } else {
        folder.len() + 1
    };
    let mut direct: Vec<Item> = Vec::new();
    let mut subs: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for it in items {
        match it.rel[skip..].split_once('/') {
            Some((seg, _)) => subs.entry(seg.to_string()).or_default().push(it),
            None => direct.push(it),
        }
    }
    if subs.is_empty() {
        // One flat folder: consecutive parts of about equal size.
        let parts = chars.div_ceil(cap.max(1)) as usize;
        let per = chars.div_ceil(parts as u64);
        let mut chunks: Vec<Vec<Item>> = vec![Vec::new()];
        let mut sum = 0;
        for it in direct {
            if sum >= per && chunks.len() < parts {
                chunks.push(Vec::new());
                sum = 0;
            }
            sum += it.chars;
            chunks.last_mut().expect("never empty").push(it);
        }
        let n = chunks.len();
        for (i, c) in chunks.into_iter().enumerate() {
            out.push(Leaf {
                label: if n == 1 {
                    label.into()
                } else {
                    format!("{label} (part {}/{n})", i + 1)
                },
                chars: total(&c),
                items: c,
            });
        }
        return;
    }
    if !direct.is_empty() {
        out.push(Leaf {
            label: format!("{label} (notes directly in it)"),
            chars: total(&direct),
            items: direct,
        });
    }
    for (seg, children) in subs {
        let child = if folder.is_empty() {
            seg
        } else {
            format!("{folder}/{seg}")
        };
        split(&child, children, cap, out);
    }
}

fn pack(leaves: &[Leaf], cap: u64) -> Vec<Vec<usize>> {
    let mut jobs: Vec<Vec<usize>> = Vec::new();
    let mut sum = 0;
    for (i, l) in leaves.iter().enumerate() {
        match jobs.last_mut() {
            Some(j) if sum + l.chars <= cap => {
                j.push(i);
                sum += l.chars;
            }
            _ => {
                jobs.push(vec![i]);
                sum = l.chars;
            }
        }
    }
    jobs
}

/// Groups `items` (visible notes only, any order) into at most `max_jobs`
/// jobs. Deterministic. Jobs with no changed note are dropped, which keeps the
/// ids of the others.
pub fn plan(mut items: Vec<Item>, max_jobs: usize) -> Vec<Job> {
    let max_jobs = max_jobs.max(1);
    items.sort_by(|a, b| a.rel.cmp(&b.rel));
    let all = total(&items);
    let mut cap = all.div_ceil(max_jobs as u64).max(1);
    // Top level folders first, so a small folder is merged only with its
    // neighbours in path order and a big one is split by subfolder.
    let mut groups: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for it in items {
        let top = it.rel.split_once('/').map_or("", |(t, _)| t).to_string();
        groups.entry(top).or_default().push(it);
    }
    loop {
        let mut leaves: Vec<Leaf> = Vec::new();
        for (top, g) in &groups {
            split(top, g.clone(), cap, &mut leaves);
        }
        let packed = pack(&leaves, cap);
        if packed.len() <= max_jobs {
            let mut jobs = Vec::new();
            // The id is the position among ALL packed jobs, so it survives
            // marking: a job with nothing left to map is skipped, not renumbered.
            for (n, idx) in packed.iter().enumerate() {
                let items: Vec<Item> = idx
                    .iter()
                    .flat_map(|&i| leaves[i].items.iter().cloned())
                    .collect();
                if !items.iter().any(|i| i.changed) {
                    continue;
                }
                let mut folders: Vec<String> = Vec::new();
                for &i in idx {
                    let l = &leaves[i];
                    if !l.items.is_empty() && !folders.contains(&l.label) {
                        folders.push(l.label.clone());
                    }
                }
                jobs.push(Job {
                    id: format!("J{:02}", n + 1),
                    folders,
                    items,
                });
            }
            return jobs;
        }
        cap = cap + cap / 7 + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(rel: &str, chars: u64) -> Item {
        Item {
            rel: rel.into(),
            chars,
            changed: true,
        }
    }

    fn ids(jobs: &[Job]) -> Vec<&str> {
        jobs.iter().map(|j| j.id.as_str()).collect()
    }

    #[test]
    fn small_folders_merge_in_path_order() {
        let items = vec![
            item("A/1.md", 10),
            item("B/1.md", 10),
            item("C/1.md", 10),
            item("D/1.md", 10),
        ];
        let jobs = plan(items, 2);
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].folders, ["A", "B"]);
        assert_eq!(jobs[1].folders, ["C", "D"]);
    }

    #[test]
    fn a_huge_folder_is_split_by_subfolder_then_in_parts() {
        let mut items = Vec::new();
        for s in ["x", "y", "z"] {
            for i in 0..4 {
                items.push(item(&format!("Big/{s}/{i}.md"), 100));
            }
        }
        for i in 0..6 {
            items.push(item(&format!("Flat/{i}.md"), 100));
        }
        items.push(item("Small/a.md", 5));
        let jobs = plan(items, 6);
        assert!(jobs.len() <= 6, "{jobs:?}");
        let all: usize = jobs.iter().map(|j| j.items.len()).sum();
        assert_eq!(all, 12 + 6 + 1, "every note lands in exactly one job");
        assert!(
            jobs.iter()
                .any(|j| j.folders.iter().any(|f| f.starts_with("Big/x")))
        );
        assert!(
            jobs.iter()
                .flat_map(|j| &j.folders)
                .any(|f| f.starts_with("Flat (part")),
            "{jobs:?}"
        );
    }

    #[test]
    fn never_more_than_max_jobs_even_with_one_huge_note() {
        let mut items: Vec<Item> = (0..40).map(|i| item(&format!("F{i}/n.md"), 10)).collect();
        items.push(item("Huge/n.md", 100_000));
        for max in [1, 3, 15] {
            let jobs = plan(items.clone(), max);
            assert!(
                jobs.len() <= max && !jobs.is_empty(),
                "{max}: {}",
                jobs.len()
            );
        }
    }

    #[test]
    fn unchanged_notes_drop_out_and_ids_stay() {
        let mut items = vec![
            item("A/1.md", 100),
            item("B/1.md", 100),
            item("C/1.md", 100),
        ];
        let first = plan(items.clone(), 3);
        assert_eq!(ids(&first), ["J01", "J02", "J03"]);
        items[0].changed = false;
        let second = plan(items, 3);
        assert_eq!(ids(&second), ["J02", "J03"]);
        assert_eq!(second[0].items, first[1].items);
    }

    #[test]
    fn estimate_counts_changed_notes_only() {
        let mut items = vec![item("A/1.md", 1000), item("A/2.md", 1000)];
        items[1].changed = false;
        let jobs = plan(items, 1);
        let j = &jobs[0];
        assert_eq!((j.note_count(), j.chars()), (1, 1000));
        assert_eq!(j.tokens(0.3), 300 + NOTE_TOOL_TOKENS + JOB_OVERHEAD_TOKENS);
    }

    #[test]
    fn hash_and_change_detection() {
        let mut s = State::default();
        assert!(s.is_changed("a.md", 1, || "x".into()));
        s.notes.insert(
            "a.md".into(),
            Entry {
                mtime_ns: 1,
                hash: content_hash("x"),
                mapped_at: "t".into(),
            },
        );
        assert!(!s.is_changed("a.md", 1, || unreachable!()));
        assert!(
            !s.is_changed("a.md", 2, || "x".into()),
            "touched, same text"
        );
        assert!(s.is_changed("a.md", 2, || "y".into()));
        assert_eq!(State::parse(&s.to_json()).unwrap(), s);
        assert!(State::parse("{nope").is_err());
    }
}
