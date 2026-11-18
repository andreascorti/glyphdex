//! The order of notes in the sidebar tree: by name, by creation date, by last
//! change, or by hand. Folders always come first, sorted by name.
//!
//! Two small hidden files in the dex hold what the file system cannot:
//! - `.glyphdex/created.json`, note path to creation time (Unix seconds).
//!   A copy (the Obsidian import, a backup restore) resets file creation
//!   dates, so the real ones are kept here once known. A note missing from it
//!   falls back to its file creation date.
//! - `.glyphdex/order.json`, folder path (`""` for the root) to note file
//!   names in the order the user dragged them. Notes not listed follow,
//!   by name.
//!
//! Both are plain JSON and are only ever rewritten whole and atomically.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::vault::{NoteFile, TreeKind, TreeNode, Vault};

pub const CREATED_REL: &str = ".glyphdex/created.json";
pub const ORDER_REL: &str = ".glyphdex/order.json";

/// How the notes of each folder are ordered in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeSort {
    #[default]
    Name,
    /// Oldest first: the order the notes were written in.
    Created,
    /// Most recently changed first.
    Modified,
    /// The order the user dragged the notes into.
    Manual,
}

impl TreeSort {
    pub const ALL: [TreeSort; 4] = [
        TreeSort::Name,
        TreeSort::Created,
        TreeSort::Modified,
        TreeSort::Manual,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Manual => "manual",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "created" => Self::Created,
            "modified" => Self::Modified,
            "manual" => Self::Manual,
            _ => Self::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Created => "Date created (oldest first)",
            Self::Modified => "Date modified (newest first)",
            Self::Manual => "Manual (drag to reorder)",
        }
    }
}

fn read_json(vault: &Vault, rel: &str) -> Option<serde_json::Map<String, Value>> {
    let text = vault.read(rel).ok()?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Some(m),
        _ => {
            eprintln!("glyphdex: {rel} is not a JSON object; ignored");
            None
        }
    }
}

/// Folder of a vault path (`""` at the root) and its last segment.
fn split(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

/// `rel` after the note or folder `old` became `new`, when it is affected.
fn rebased(rel: &str, old: &str, new: &str) -> Option<String> {
    if rel == old {
        return Some(new.to_string());
    }
    let rest = rel.strip_prefix(old)?.strip_prefix('/')?;
    Some(format!("{new}/{rest}"))
}

// ----- creation dates --------------------------------------------------------

/// Known creation times, note path to Unix seconds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Created(BTreeMap<String, i64>);

impl Created {
    pub fn load(vault: &Vault) -> Self {
        let map = read_json(vault, CREATED_REL).unwrap_or_default();
        Created(
            map.into_iter()
                .filter_map(|(k, v)| Some((k, v.as_i64()?)))
                .collect(),
        )
    }

    pub fn save(&self, vault: &Vault) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&json!(self.0)).unwrap_or_default();
        vault.write_atomic(CREATED_REL, &(text + "\n"))
    }

    pub fn get(&self, rel: &str) -> Option<i64> {
        self.0.get(rel).copied()
    }

    pub fn set(&mut self, rel: &str, secs: i64) {
        self.0.insert(rel.to_string(), secs);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The note or folder `old` is now `new`: its notes keep their dates.
    /// Returns whether anything changed.
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        let moved: Vec<(String, String)> = self
            .0
            .keys()
            .filter_map(|k| Some((k.clone(), rebased(k, old, new)?)))
            .collect();
        for (from, to) in &moved {
            if let Some(v) = self.0.remove(from) {
                self.0.insert(to.clone(), v);
            }
        }
        !moved.is_empty()
    }
}

/// Record now as the creation time of a note the app just made. Errors are
/// logged: a missing date only changes where the note sorts.
pub fn record_created_now(vault: &Vault, rel: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let mut c = Created::load(vault);
    c.set(rel, now);
    if let Err(e) = c.save(vault) {
        eprintln!("glyphdex: could not record the creation date of {rel}: {e}");
    }
}

/// Creation time of a file, from the file system (Unix seconds).
fn birth_secs(path: &Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.created().ok()?;
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_secs()).ok()
}

/// A `created:` (or `date:`) day in the note's frontmatter, as Unix seconds
/// at noon UTC (a day alone has no time; noon keeps it on that day).
pub fn frontmatter_created(text: &str) -> Option<i64> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut date = None;
    for line in rest.lines() {
        let line = line.trim_end();
        if line == "---" || line == "..." {
            break;
        }
        for key in ["created", "date"] {
            if let Some(v) = line.strip_prefix(key).and_then(|v| v.strip_prefix(':')) {
                let v = v.trim().trim_matches(['"', '\'']);
                if let Some(d) = v.get(..10).and_then(|d| d.parse::<NaiveDate>().ok()) {
                    // `created` wins over `date` when a note has both.
                    if key == "created" || date.is_none() {
                        date = Some(d);
                    }
                }
            }
        }
    }
    Some(date?.and_hms_opt(12, 0, 0)?.and_utc().timestamp())
}

/// Recover the real creation dates of the dex notes: a `created:` day in the
/// note, else the creation date of the same note in `source` (the Obsidian
/// vault the dex was imported from, only read). Notes that already have a
/// date keep it. Returns how many dates were added.
pub fn recover_created(vault: &Vault, source: Option<&Path>) -> std::io::Result<usize> {
    let mut c = Created::load(vault);
    let mut added = 0;
    for f in vault.scan()? {
        if c.get(&f.rel).is_some() {
            continue;
        }
        let from_note = vault
            .read(&f.rel)
            .ok()
            .and_then(|t| frontmatter_created(&t));
        let from_source = || source.and_then(|s| birth_secs(&s.join(&f.rel)));
        if let Some(secs) = from_note.or_else(from_source) {
            c.set(&f.rel, secs);
            added += 1;
        }
    }
    if added > 0 {
        c.save(vault)?;
    }
    Ok(added)
}

// ----- manual order -----------------------------------------------------------

/// Hand-made order: folder path to note file names, first to last.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Order(BTreeMap<String, Vec<String>>);

impl Order {
    pub fn load(vault: &Vault) -> Self {
        let map = read_json(vault, ORDER_REL).unwrap_or_default();
        Order(
            map.into_iter()
                .filter_map(|(k, v)| {
                    let names = v
                        .as_array()?
                        .iter()
                        .filter_map(|n| n.as_str().map(str::to_string))
                        .collect();
                    Some((k, names))
                })
                .collect(),
        )
    }

    pub fn save(&self, vault: &Vault) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&json!(self.0)).unwrap_or_default();
        vault.write_atomic(ORDER_REL, &(text + "\n"))
    }

    pub fn folder(&self, folder: &str) -> &[String] {
        self.0.get(folder).map_or(&[], Vec::as_slice)
    }

    /// Forget the hand-made order of `folder`, so the next [`Self::place`]
    /// starts from what is shown.
    pub fn clear_folder(&mut self, folder: &str) {
        self.0.remove(folder);
    }

    /// Put note `name` just before `before` (or last) in `folder`, whose
    /// notes are shown now as `shown`. A folder never ordered by hand starts
    /// from what is shown, so nothing else moves.
    pub fn place(&mut self, folder: &str, shown: &[String], name: &str, before: Option<&str>) {
        let mut list: Vec<String> = match self.0.get(folder) {
            Some(l) if !l.is_empty() => {
                // Notes added since the folder was ordered join at the end.
                let mut l = l.clone();
                for s in shown {
                    if !l.contains(s) {
                        l.push(s.clone());
                    }
                }
                l
            }
            _ => shown.to_vec(),
        };
        list.retain(|n| n != name);
        let at = before
            .filter(|b| *b != name)
            .and_then(|b| list.iter().position(|n| n == b))
            .unwrap_or(list.len());
        list.insert(at, name.to_string());
        self.0.insert(folder.to_string(), list);
    }

    /// The note `old` is now `new` (a rename keeps its place, a move to
    /// another folder leaves the old list), or the folder `old` is now `new`
    /// (its list and its subfolders' lists follow). Returns whether anything
    /// changed.
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        // A folder: move the lists keyed under it.
        let keys: Vec<(String, String)> = self
            .0
            .keys()
            .filter_map(|k| Some((k.clone(), rebased(k, old, new)?)))
            .collect();
        for (from, to) in keys {
            if let Some(v) = self.0.remove(&from) {
                self.0.insert(to, v);
                changed = true;
            }
        }
        // A note: its name in its folder's list.
        let ((old_dir, old_name), (new_dir, new_name)) = (split(old), split(new));
        if let Some(list) = self.0.get_mut(old_dir)
            && let Some(i) = list.iter().position(|n| n == old_name)
        {
            if old_dir == new_dir {
                list[i] = new_name.to_string();
            } else {
                list.remove(i);
            }
            changed = true;
        }
        changed
    }
}

// ----- sorting -----------------------------------------------------------------

/// Sort every folder of `tree` by `mode`. Folders stay first, by name.
/// `files` gives modification times; creation times come from `created`, then
/// the file system under `root`.
pub fn sort_tree(
    tree: &mut TreeNode,
    mode: TreeSort,
    files: &[NoteFile],
    created: &Created,
    order: &Order,
    root: &Path,
) {
    let mtime: HashMap<&str, i64> = files.iter().map(|f| (f.rel.as_str(), f.mtime_ns)).collect();
    let mut born: HashMap<String, i64> = HashMap::new();
    if mode == TreeSort::Created {
        collect_born(tree, created, root, &mut born);
    }
    sort_node(tree, mode, &mtime, &born, order);
}

fn collect_born(n: &TreeNode, created: &Created, root: &Path, out: &mut HashMap<String, i64>) {
    for c in &n.children {
        match c.kind {
            TreeKind::Dir => collect_born(c, created, root, out),
            TreeKind::Note => {
                let secs = created
                    .get(&c.rel)
                    .or_else(|| birth_secs(&root.join(&c.rel)))
                    .unwrap_or(i64::MAX);
                out.insert(c.rel.clone(), secs);
            }
        }
    }
}

fn sort_node(
    n: &mut TreeNode,
    mode: TreeSort,
    mtime: &HashMap<&str, i64>,
    born: &HashMap<String, i64>,
    order: &Order,
) {
    let by_name = |a: &TreeNode, b: &TreeNode| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    let manual = order.folder(&n.rel);
    let rank = |t: &TreeNode| {
        manual
            .iter()
            .position(|m| *m == t.name)
            .unwrap_or(usize::MAX)
    };
    n.children.sort_by(|a, b| {
        let note = |x: &TreeNode| x.kind == TreeKind::Note;
        note(a).cmp(&note(b)).then_with(|| {
            if !note(a) {
                return by_name(a, b);
            }
            match mode {
                TreeSort::Name => by_name(a, b),
                TreeSort::Created => born
                    .get(&a.rel)
                    .cmp(&born.get(&b.rel))
                    .then_with(|| by_name(a, b)),
                TreeSort::Modified => mtime
                    .get(b.rel.as_str())
                    .cmp(&mtime.get(a.rel.as_str()))
                    .then_with(|| by_name(a, b)),
                TreeSort::Manual => rank(a).cmp(&rank(b)).then_with(|| by_name(a, b)),
            }
        })
    });
    for c in &mut n.children {
        sort_node(c, mode, mtime, born, order);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dex(files: &[(&str, &str)]) -> (tempfile::TempDir, Vault) {
        let t = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let p = t.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let v = Vault::open(t.path()).unwrap();
        (t, v)
    }

    fn names(n: &TreeNode) -> Vec<String> {
        n.children.iter().map(|c| c.name.clone()).collect()
    }

    fn sorted(v: &Vault, mode: TreeSort) -> TreeNode {
        let mut tree = v.file_tree().unwrap();
        let files = v.scan().unwrap();
        sort_tree(
            &mut tree,
            mode,
            &files,
            &Created::load(v),
            &Order::load(v),
            v.root(),
        );
        tree
    }

    #[test]
    fn sort_names_round_trip() {
        for m in TreeSort::ALL {
            assert_eq!(TreeSort::parse(m.as_str()), m);
        }
        assert_eq!(TreeSort::parse("nonsense"), TreeSort::Name);
    }

    #[test]
    fn creation_order_uses_the_recorded_dates_and_keeps_folders_first() {
        let (_t, v) = dex(&[("b.md", ""), ("a.md", ""), ("c.md", ""), ("Z/x.md", "")]);
        let mut c = Created::default();
        c.set("a.md", 300);
        c.set("b.md", 100);
        c.set("c.md", 200);
        c.save(&v).unwrap();
        assert_eq!(
            names(&sorted(&v, TreeSort::Created)),
            ["Z", "b.md", "c.md", "a.md"]
        );
        assert_eq!(
            names(&sorted(&v, TreeSort::Name)),
            ["Z", "a.md", "b.md", "c.md"]
        );
    }

    #[test]
    fn modified_order_is_newest_first() {
        let (_t, v) = dex(&[("old.md", ""), ("new.md", "")]);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let f = std::fs::File::options()
            .write(true)
            .open(v.root().join("old.md"))
            .unwrap();
        f.set_modified(old).unwrap();
        assert_eq!(names(&sorted(&v, TreeSort::Modified)), ["new.md", "old.md"]);
    }

    #[test]
    fn manual_order_places_notes_and_unlisted_ones_follow_by_name() {
        let (_t, v) = dex(&[("a.md", ""), ("b.md", ""), ("c.md", ""), ("d.md", "")]);
        let mut o = Order::default();
        let shown: Vec<String> = ["a.md", "b.md", "c.md"].map(String::from).to_vec();
        // Drag c before a: nothing else moves.
        o.place("", &shown, "c.md", Some("a.md"));
        assert_eq!(o.folder(""), ["c.md", "a.md", "b.md"]);
        // Drag a to the end (dropped on no note).
        o.place("", &shown, "a.md", None);
        assert_eq!(o.folder(""), ["c.md", "b.md", "a.md"]);
        o.save(&v).unwrap();
        // d.md was never ordered: it follows.
        assert_eq!(
            names(&sorted(&v, TreeSort::Manual)),
            ["c.md", "b.md", "a.md", "d.md"]
        );
    }

    #[test]
    fn a_new_note_joins_an_ordered_folder_at_the_end() {
        let mut o = Order::default();
        let shown: Vec<String> = ["a.md", "b.md"].map(String::from).to_vec();
        o.place("F", &shown, "b.md", Some("a.md"));
        let now: Vec<String> = ["b.md", "a.md", "c.md"].map(String::from).to_vec();
        o.place("F", &now, "a.md", Some("b.md"));
        assert_eq!(o.folder("F"), ["a.md", "b.md", "c.md"]);
    }

    #[test]
    fn renames_and_moves_carry_dates_and_places() {
        let mut c = Created::default();
        c.set("F/a.md", 1);
        c.set("F/Sub/b.md", 2);
        c.set("Fx/c.md", 3);
        assert!(c.rename("F", "G"));
        assert_eq!((c.get("G/a.md"), c.get("G/Sub/b.md")), (Some(1), Some(2)));
        assert_eq!(c.get("Fx/c.md"), Some(3), "a name prefix is not a folder");
        assert!(c.rename("G/a.md", "a.md"));
        assert_eq!(c.get("a.md"), Some(1));
        assert!(!c.rename("nothing.md", "x.md"));

        let mut o = Order::default();
        let shown: Vec<String> = ["a.md", "b.md"].map(String::from).to_vec();
        o.place("F", &shown, "b.md", Some("a.md"));
        o.place("F/Sub", &shown, "a.md", None);
        // Renaming a note keeps its place.
        assert!(o.rename("F/a.md", "F/z.md"));
        assert_eq!(o.folder("F"), ["b.md", "z.md"]);
        // Moving it away drops it from the old list.
        assert!(o.rename("F/z.md", "Other/z.md"));
        assert_eq!(o.folder("F"), ["b.md"]);
        // A folder rename moves its lists and its subfolders'.
        assert!(o.rename("F", "G"));
        assert_eq!(o.folder("G"), ["b.md"]);
        assert_eq!(o.folder("G/Sub"), ["b.md", "a.md"]);
        assert!(o.folder("F").is_empty());
    }

    #[test]
    fn frontmatter_dates_are_read() {
        let day = |t: &str| {
            frontmatter_created(t).map(|s| {
                chrono::DateTime::from_timestamp(s, 0)
                    .unwrap()
                    .date_naive()
                    .to_string()
            })
        };
        assert_eq!(
            day("---\ncreated: 2024-03-05\n---\nx").as_deref(),
            Some("2024-03-05")
        );
        assert_eq!(
            day("---\ndate: \"2024-01-02T10:00\"\ncreated: 2023-12-31\n---\n").as_deref(),
            Some("2023-12-31"),
            "created wins over date"
        );
        assert_eq!(
            day("---\ntitle: x\n---\ncreated: 2024-01-01\n"),
            None,
            "body is not frontmatter"
        );
        assert_eq!(day("no frontmatter"), None);
        assert_eq!(day("---\ncreated: soon\n---\n"), None);
    }

    #[test]
    fn recovery_prefers_the_note_then_the_source_and_keeps_known_dates() {
        let (_s, src) = dex(&[("a.md", ""), ("sub/b.md", "")]);
        let (_t, v) = dex(&[
            ("a.md", ""),
            ("sub/b.md", ""),
            ("c.md", "---\ncreated: 2020-05-01\n---\n"),
            ("only-here.md", ""),
            ("known.md", ""),
        ]);
        let mut c = Created::default();
        c.set("known.md", 42);
        c.save(&v).unwrap();
        let added = recover_created(&v, Some(src.root())).unwrap();
        assert_eq!(added, 3, "a, sub/b from the source; c from its frontmatter");
        let c = Created::load(&v);
        assert_eq!(c.get("known.md"), Some(42));
        assert!(
            c.get("only-here.md").is_none(),
            "nothing to recover it from"
        );
        assert_eq!(c.get("a.md"), birth_secs(&src.root().join("a.md")));
        assert!(c.get("c.md").unwrap() < 1_600_000_000);
        // Running it again adds nothing and writes nothing.
        assert_eq!(recover_created(&v, Some(src.root())).unwrap(), 0);
    }

    #[test]
    fn a_broken_file_is_ignored_not_fatal() {
        let (_t, v) = dex(&[("a.md", ""), (".glyphdex/order.json", "[1, 2")]);
        assert!(Order::load(&v).folder("").is_empty());
        assert_eq!(names(&sorted(&v, TreeSort::Manual)), ["a.md"]);
    }
}
