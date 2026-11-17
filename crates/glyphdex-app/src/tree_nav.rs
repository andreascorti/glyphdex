//! Pure logic behind the sidebar tree: which folders lead to a note, how many
//! notes sit under each folder, and what an arrow key does on a row.

use std::collections::{HashMap, HashSet};

/// A visible tree row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub rel: String,
    pub is_dir: bool,
}

/// Folder paths above `rel`, outermost first: `A/B/n.md` -> `A`, `A/B`.
pub fn ancestors(rel: &str) -> Vec<String> {
    let parts: Vec<&str> = rel.split('/').collect();
    (1..parts.len()).map(|n| parts[..n].join("/")).collect()
}

/// Notes under each folder, at any depth.
pub fn counts<'a>(notes: impl IntoIterator<Item = &'a str>) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    for rel in notes {
        for dir in ancestors(rel) {
            *out.entry(dir).or_default() += 1;
        }
    }
    out
}

/// The folder at nesting level `level` (0 = top) on the way to `rel`.
pub fn ancestor_at(rel: &str, level: usize) -> Option<String> {
    ancestors(rel).into_iter().nth(level)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Home,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Move the cursor to this row.
    Move(String),
    Expand(String),
    Collapse(String),
    Open(String),
    Nothing,
}

/// What `key` does with the cursor on `cursor` (the first row when none).
pub fn step(rows: &[Row], expanded: &HashSet<String>, cursor: Option<&str>, key: Key) -> Action {
    if rows.is_empty() {
        return Action::Nothing;
    }
    let at = cursor
        .and_then(|c| rows.iter().position(|r| r.rel == c))
        .unwrap_or(0);
    let row = &rows[at];
    let mv = |i: usize| Action::Move(rows[i.min(rows.len() - 1)].rel.clone());
    match key {
        Key::Down => mv(at + 1),
        Key::Up => mv(at.saturating_sub(1)),
        Key::Home => mv(0),
        Key::End => mv(rows.len() - 1),
        Key::Right if row.is_dir && !expanded.contains(&row.rel) => Action::Expand(row.rel.clone()),
        Key::Right if row.is_dir => match rows.get(at + 1) {
            Some(next) if next.depth > row.depth => Action::Move(next.rel.clone()),
            _ => Action::Nothing,
        },
        Key::Right => Action::Open(row.rel.clone()),
        Key::Left if row.is_dir && expanded.contains(&row.rel) => Action::Collapse(row.rel.clone()),
        Key::Left => rows[..at]
            .iter()
            .rev()
            .find(|r| r.depth < row.depth)
            .map_or(Action::Nothing, |p| Action::Move(p.rel.clone())),
        Key::Enter if row.is_dir && expanded.contains(&row.rel) => {
            Action::Collapse(row.rel.clone())
        }
        Key::Enter if row.is_dir => Action::Expand(row.rel.clone()),
        Key::Enter => Action::Open(row.rel.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn rows() -> Vec<Row> {
        let r = |depth, rel: &str, is_dir| Row {
            depth,
            rel: rel.into(),
            is_dir,
        };
        vec![
            r(0, "A", true),
            r(1, "A/B", true),
            r(2, "A/B/n.md", false),
            r(1, "A/m.md", false),
            r(0, "top.md", false),
        ]
    }

    fn open(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn ancestors_and_counts() {
        assert_eq!(ancestors("A/B/n.md"), ["A", "A/B"]);
        assert!(ancestors("top.md").is_empty());
        assert_eq!(ancestor_at("A/B/n.md", 1).as_deref(), Some("A/B"));
        assert_eq!(ancestor_at("A/B/n.md", 2), None);
        let c = counts(["A/B/n.md", "A/m.md", "top.md", "A/B/o.md"]);
        assert_eq!((c["A"], c["A/B"]), (4 - 1, 2));
        assert!(!c.contains_key("top.md"));
    }

    #[test]
    fn arrows_walk_the_visible_rows() {
        let e = open(&["A", "A/B"]);
        let go = |c: Option<&str>, k| step(&rows(), &e, c, k);
        assert_eq!(
            go(None, Key::Down),
            Action::Move("A/B".into()),
            "first row is the start"
        );
        assert_eq!(go(Some("A/m.md"), Key::Down), Action::Move("top.md".into()));
        assert_eq!(
            go(Some("top.md"), Key::Down),
            Action::Move("top.md".into()),
            "stops at the end"
        );
        assert_eq!(go(Some("A"), Key::Up), Action::Move("A".into()));
        assert_eq!(go(Some("A/B"), Key::Home), Action::Move("A".into()));
        assert_eq!(go(Some("A"), Key::End), Action::Move("top.md".into()));
    }

    #[test]
    fn left_and_right_fold_and_climb() {
        let e = open(&["A", "A/B"]);
        let go = |c: &str, k| step(&rows(), &e, Some(c), k);
        assert_eq!(go("A/B", Key::Left), Action::Collapse("A/B".into()));
        assert_eq!(
            go("A/B/n.md", Key::Left),
            Action::Move("A/B".into()),
            "to the parent folder"
        );
        assert_eq!(go("A/m.md", Key::Left), Action::Move("A".into()));
        assert_eq!(
            go("top.md", Key::Left),
            Action::Nothing,
            "already top level"
        );
        assert_eq!(
            go("A", Key::Right),
            Action::Move("A/B".into()),
            "into an open folder"
        );
        assert_eq!(go("A/m.md", Key::Right), Action::Open("A/m.md".into()));
        let closed = HashSet::new();
        assert_eq!(
            step(&rows(), &closed, Some("A"), Key::Right),
            Action::Expand("A".into())
        );
        assert_eq!(
            step(&rows(), &closed, Some("A"), Key::Enter),
            Action::Expand("A".into())
        );
        assert_eq!(
            step(&rows(), &e, Some("A"), Key::Enter),
            Action::Collapse("A".into())
        );
        assert_eq!(
            step(&rows(), &e, Some("top.md"), Key::Enter),
            Action::Open("top.md".into())
        );
        assert_eq!(step(&[], &e, None, Key::Down), Action::Nothing);
    }
}
