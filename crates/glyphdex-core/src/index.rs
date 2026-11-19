//! SQLite vault index: notes, tags, links, tasks and an FTS5 table over prose
//! plus in-canvas text labels (S3). Raw canvas JSON is never indexed.

use std::collections::HashSet;
use std::path::Path;

use chrono::{Datelike, Days, NaiveDate, Weekday};
use rusqlite::{Connection, params};

use crate::note::Note;
use crate::task::Priority;
use crate::vault::Vault;

#[derive(Debug)]
pub enum IndexError {
    Sql(rusqlite::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "sqlite: {e}"),
            Self::Io(e) => write!(f, "io: {e}"),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<rusqlite::Error> for IndexError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}

impl From<std::io::Error> for IndexError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, IndexError>;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    mtime_ns INTEGER NOT NULL,
    size INTEGER NOT NULL,
    has_canvas INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS tags (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS tags_tag ON tags(tag);
CREATE TABLE IF NOT EXISTS links (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    target TEXT NOT NULL,
    target_key TEXT NOT NULL,
    heading TEXT,
    alias TEXT,
    embed INTEGER NOT NULL,
    line INTEGER NOT NULL,
    context TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS links_target ON links(target_key);
CREATE TABLE IF NOT EXISTS tasks (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    line INTEGER NOT NULL,
    symbol TEXT NOT NULL,
    state TEXT NOT NULL,
    is_open INTEGER NOT NULL,
    description TEXT NOT NULL,
    due TEXT,
    scheduled TEXT,
    start TEXT,
    done TEXT,
    priority INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS tasks_due ON tasks(due);
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(
    title, body, canvas,
    note_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);
";

/// Lowercased last path segment without `.md`: how wikilinks resolve (LN6).
pub fn link_key(target: &str) -> String {
    let last = target.rsplit('/').next().unwrap_or(target);
    last.strip_suffix(".md")
        .unwrap_or(last)
        .trim()
        .to_lowercase()
}

/// Note title: file name without the `.md` extension.
pub fn title_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncStats {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    /// Files that could not be read or decoded (rel path, message).
    pub errors: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Counts {
    pub notes: usize,
    pub notes_with_canvas: usize,
    pub tags: usize,
    pub links: usize,
    pub tasks_open: usize,
    pub tasks_done: usize,
    pub tasks_with_due: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub source_path: String,
    pub source_title: String,
    pub line: usize,
    /// The full source line holding the link, trimmed and capped at 300 chars.
    pub context: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub path: String,
    pub line: usize,
    pub symbol: char,
    pub description: String,
    pub due: Option<NaiveDate>,
    pub scheduled: Option<NaiveDate>,
    pub done: Option<NaiveDate>,
    /// 0 highest .. 5 lowest, 3 = none (see [`Priority::rank`]).
    pub priority: i64,
    /// Not done and not cancelled.
    pub open: bool,
}

/// The five Home dashboard buckets. Buckets are independent queries and can
/// overlap (a task due today is also in `this_week`), as in the Tasks plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskBuckets {
    pub overdue: Vec<TaskRow>,
    pub due_today: Vec<TaskRow>,
    pub this_week: Vec<TaskRow>,
    /// Due or scheduled after this week, or no due date.
    pub backlog: Vec<TaskRow>,
    pub done_last_week: Vec<TaskRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    /// Match excerpt with hits wrapped in `[` `]`.
    pub snippet: String,
    /// bm25 score, lower is better.
    pub rank: f64,
}

pub struct Index {
    conn: Connection,
}

/// First day of the week containing `day`.
pub fn week_start(day: NaiveDate, first: Weekday) -> NaiveDate {
    let back = (7 + day.weekday().num_days_from_monday() - first.num_days_from_monday()) % 7;
    day - Days::new(u64::from(back))
}

impl Index {
    pub fn open(path: impl AsRef<Path>) -> Result<Index> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Index> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Index> {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Index { conn })
    }

    /// True when the linked SQLite was built with FTS5.
    pub fn fts5_available(&self) -> bool {
        self.conn
            .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|v| v == 1)
    }

    pub fn sqlite_version(&self) -> String {
        self.conn
            .query_row("SELECT sqlite_version()", [], |r| r.get(0))
            .unwrap_or_default()
    }

    /// Indexes (or re-indexes) one note from its source text.
    pub fn upsert_note(
        &mut self,
        path: &str,
        mtime_ns: i64,
        size: u64,
        source: &str,
    ) -> Result<()> {
        let note = Note::parse(source);
        let title = title_of(path);
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM fts WHERE note_id IN (SELECT id FROM notes WHERE path = ?1)",
            [path],
        )?;
        tx.execute("DELETE FROM notes WHERE path = ?1", [path])?;
        tx.execute(
            "INSERT INTO notes (path, title, mtime_ns, size, has_canvas) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![path, title, mtime_ns, size as i64, note.has_canvas()],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut ins =
                tx.prepare("INSERT INTO tags (note_id, tag, line) VALUES (?1, ?2, ?3)")?;
            for t in &note.tags {
                ins.execute(params![id, t.name, t.line as i64])?;
            }
            let mut ins = tx.prepare(
                "INSERT INTO links (note_id, target, target_key, heading, alias, embed, line, context)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for l in &note.links {
                let ctx: String = note.line_text(l.line).trim().chars().take(300).collect();
                let key = if l.target.is_empty() {
                    link_key(title)
                } else {
                    link_key(&l.target)
                };
                ins.execute(params![
                    id,
                    l.target,
                    key,
                    l.heading,
                    l.alias,
                    l.embed,
                    l.line as i64,
                    ctx
                ])?;
            }
            let mut ins = tx.prepare(
                "INSERT INTO tasks (note_id, line, symbol, state, is_open, description, due, scheduled, start, done, priority)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            let iso = |d: Option<NaiveDate>| d.map(|d| d.to_string());
            for t in &note.tasks {
                ins.execute(params![
                    id,
                    t.line as i64,
                    t.symbol.to_string(),
                    t.state.name(),
                    t.state.is_open(),
                    t.description,
                    iso(t.due),
                    iso(t.scheduled),
                    iso(t.start),
                    iso(t.done),
                    Priority::rank(t.priority),
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO fts (title, body, canvas, note_id) VALUES (?1, ?2, ?3, ?4)",
            params![title, note.prose_text(), note.canvas_text(), id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_note(&mut self, path: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        let id: Option<i64> = tx
            .query_row("SELECT id FROM notes WHERE path = ?1", [path], |r| r.get(0))
            .ok();
        if let Some(id) = id {
            tx.execute("DELETE FROM fts WHERE note_id = ?1", [id])?;
            tx.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Brings the index in line with the vault: new and changed files (by
    /// mtime and size) are re-indexed, vanished files are dropped.
    pub fn sync(&mut self, vault: &Vault) -> Result<SyncStats> {
        let mut stats = SyncStats::default();
        let known: Vec<(String, i64, i64)> = {
            let mut st = self
                .conn
                .prepare("SELECT path, mtime_ns, size FROM notes")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        let seen: HashSet<String> = vault.scan()?.iter().map(|n| n.rel.clone()).collect();
        for (p, ..) in &known {
            if !seen.contains(p) {
                self.remove_note(p)?;
                stats.removed += 1;
            }
        }
        for f in vault.scan()? {
            let prev = known.iter().find(|(p, ..)| *p == f.rel);
            if prev.is_some_and(|(_, m, s)| *m == f.mtime_ns && *s == f.size as i64) {
                stats.unchanged += 1;
                continue;
            }
            match vault.read(&f.rel) {
                Ok(src) => {
                    self.upsert_note(&f.rel, f.mtime_ns, f.size, &src)?;
                    if prev.is_some() {
                        stats.updated += 1;
                    } else {
                        stats.added += 1;
                    }
                }
                Err(e) => stats.errors.push((f.rel, e.to_string())),
            }
        }
        Ok(stats)
    }

    /// Re-index one note after it was saved: no walk of the vault, so it
    /// stays cheap however many notes there are. New or vanished files still
    /// go through [`Self::sync`].
    pub fn sync_note(&mut self, vault: &Vault, rel: &str) -> Result<()> {
        let f = vault.stat(rel)?;
        let src = vault.read(rel)?;
        self.upsert_note(rel, f.mtime_ns, f.size, &src)
    }

    pub fn counts(&self) -> Result<Counts> {
        let n = |sql: &str| -> Result<usize> {
            Ok(self.conn.query_row(sql, [], |r| r.get::<_, i64>(0))? as usize)
        };
        Ok(Counts {
            notes: n("SELECT count(*) FROM notes")?,
            notes_with_canvas: n("SELECT count(*) FROM notes WHERE has_canvas = 1")?,
            tags: n("SELECT count(*) FROM tags")?,
            links: n("SELECT count(*) FROM links")?,
            tasks_open: n("SELECT count(*) FROM tasks WHERE is_open = 1")?,
            tasks_done: n("SELECT count(*) FROM tasks WHERE is_open = 0")?,
            tasks_with_due: n("SELECT count(*) FROM tasks WHERE due IS NOT NULL")?,
        })
    }

    /// Notes linking to the note at `path`, with the line around each link.
    /// Links resolve by title (last path segment, case-insensitive); the note's
    /// own links to itself are excluded. Embeds count as links.
    pub fn backlinks(&self, path: &str) -> Result<Vec<Backlink>> {
        let key = link_key(title_of(path));
        let mut st = self.conn.prepare(
            "SELECT n.path, n.title, l.line, l.context FROM links l JOIN notes n ON n.id = l.note_id
             WHERE l.target_key = ?1 AND n.path <> ?2 ORDER BY n.path, l.line",
        )?;
        let rows = st.query_map(params![key, path], |r| {
            Ok(Backlink {
                source_path: r.get(0)?,
                source_title: r.get(1)?,
                line: r.get::<_, i64>(2)? as usize,
                context: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Every tag in the vault with the number of notes using it, most used
    /// first, then alphabetical.
    pub fn all_tags(&self) -> Result<Vec<(String, usize)>> {
        let mut st = self.conn.prepare(
            "SELECT tag, count(DISTINCT note_id) AS n FROM tags GROUP BY tag ORDER BY n DESC, tag",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn notes_with_tag(&self, tag: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT n.path FROM tags t JOIN notes n ON n.id = t.note_id
             WHERE t.tag = ?1 OR t.tag LIKE ?1 || '/%' ORDER BY n.path",
        )?;
        let rows = st.query_map([tag], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn task_rows(&self, cond: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<TaskRow>> {
        let sql = format!(
            "SELECT n.path, t.line, t.symbol, t.description, t.due, t.scheduled, t.done, t.priority,
                    t.is_open
             FROM tasks t JOIN notes n ON n.id = t.note_id WHERE {cond}
             ORDER BY t.priority, n.path, t.line"
        );
        let date = |s: Option<String>| s.and_then(|s| s.parse::<NaiveDate>().ok());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(args, |r| {
            Ok(TaskRow {
                path: r.get(0)?,
                line: r.get::<_, i64>(1)? as usize,
                symbol: r.get::<_, String>(2)?.chars().next().unwrap_or(' '),
                description: r.get(3)?,
                due: date(r.get(4)?),
                scheduled: date(r.get(5)?),
                done: date(r.get(6)?),
                priority: r.get(7)?,
                open: r.get::<_, i64>(8)? != 0,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Every task in the vault (open, done and cancelled), sorted by priority,
    /// file and line. The app classifies them itself for its Home view.
    pub fn tasks(&self) -> Result<Vec<TaskRow>> {
        self.task_rows("1 = 1", &[])
    }

    /// The Home dashboard buckets relative to an injected `now`. "This week"
    /// runs from the most recent `first_day` to six days later. Open means not
    /// done and not cancelled. Each bucket is sorted by priority, file, line.
    pub fn task_buckets(&self, now: NaiveDate, first_day: Weekday) -> Result<TaskBuckets> {
        let ws = week_start(now, first_day);
        let we = ws + Days::new(6);
        let (lws, lwe) = (ws - Days::new(7), ws - Days::new(1));
        let s = |d: NaiveDate| d.to_string();
        let (today, ws, we, lws, lwe) = (s(now), s(ws), s(we), s(lws), s(lwe));
        Ok(TaskBuckets {
            overdue: self.task_rows("t.is_open = 1 AND t.due < ?1", &[&ws])?,
            due_today: self.task_rows(
                "t.is_open = 1 AND (t.due = ?1 OR t.scheduled = ?1)",
                &[&today],
            )?,
            this_week: self.task_rows(
                "t.is_open = 1 AND ((t.due BETWEEN ?1 AND ?2) OR (t.scheduled BETWEEN ?1 AND ?2))",
                &[&ws, &we],
            )?,
            backlog: self.task_rows(
                "t.is_open = 1 AND (t.due > ?1 OR t.scheduled > ?1 OR t.due IS NULL)",
                &[&we],
            )?,
            done_last_week: self.task_rows(
                "t.state = 'done' AND t.done BETWEEN ?1 AND ?2",
                &[&lws, &lwe],
            )?,
        })
    }

    /// Ranked full-text search over title, prose and canvas labels. Each word
    /// is quoted (no FTS syntax is exposed) and the last one matches as a
    /// prefix, for find-as-you-type. Title hits weigh most, then prose, then
    /// canvas labels.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let words: Vec<String> = query
            .split_whitespace()
            .map(|w| w.replace('"', "\"\""))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let last = words.len() - 1;
        let m = words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                if i == last {
                    format!("\"{w}\"*")
                } else {
                    format!("\"{w}\"")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut st = self.conn.prepare(
            "SELECT n.path, n.title,
                    snippet(fts, -1, '[', ']', '…', 12),
                    bm25(fts, 10.0, 1.0, 2.0) AS rank
             FROM fts JOIN notes n ON n.id = fts.note_id
             WHERE fts MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        let rows = st.query_map(params![m, limit as i64], |r| {
            Ok(SearchHit {
                path: r.get(0)?,
                title: r.get(1)?,
                snippet: r.get(2)?,
                rank: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn fixture() -> Index {
        let mut ix = Index::open_in_memory().unwrap();
        // 2026-11-18 is a Wednesday. Sunday-start week: 11-15..11-21; Monday-start: 11-16..11-22.
        let a = "---\ntitle: A\ncanvases:\n  c1: {\"elements\": [{\"type\": \"text\", \"text\": \"Quokka gateway\"}, {\"type\": \"rectangle\", \"x\": 1234567}]}\n---\nProse about the router #t/x. See [[B]].\n\n{canvas: c1}\n\n- [ ] overdue ⏫ 📅 2026-11-10\n- [ ] sunday 📅 2026-11-15\n- [ ] today 📅 2026-11-18\n- [ ] sched today ⏳ 2026-11-18\n- [ ] saturday 📅 2026-11-21\n- [ ] sat22 📅 2026-11-22\n- [ ] later 📅 2026-12-01\n- [ ] nodate\n- [-] cancelled 📅 2026-11-01\n- [x] done lw ✅ 2026-11-10 📅 2026-11-09\n- [x] done old ✅ 2026-10-01\n";
        let b = "Back to [[A#top]] and [[a|alias]] here.\nSecond [[folder/A]] line\n";
        ix.upsert_note("A.md", 1, a.len() as u64, a).unwrap();
        ix.upsert_note("sub/B.md", 1, b.len() as u64, b).unwrap();
        ix
    }

    fn descs(rows: &[TaskRow]) -> Vec<&str> {
        rows.iter().map(|r| r.description.as_str()).collect()
    }

    #[test]
    fn fts5_is_available() {
        let ix = Index::open_in_memory().unwrap();
        assert!(ix.fts5_available());
    }

    #[test]
    fn backlinks_with_context() {
        let ix = fixture();
        let bl = ix.backlinks("A.md").unwrap();
        let got: Vec<_> = bl
            .iter()
            .map(|b| (b.source_path.as_str(), b.line))
            .collect();
        assert_eq!(got, [("sub/B.md", 1), ("sub/B.md", 1), ("sub/B.md", 2)]);
        assert_eq!(bl[0].context, "Back to [[A#top]] and [[a|alias]] here.");
        let to_b = ix.backlinks("sub/B.md").unwrap();
        assert_eq!(to_b.len(), 1);
        assert_eq!(to_b[0].source_path, "A.md");
    }

    #[test]
    fn buckets_sunday_start() {
        let b = fixture()
            .task_buckets(d("2026-11-18"), Weekday::Sun)
            .unwrap();
        assert_eq!(descs(&b.overdue), ["overdue"]);
        assert_eq!(descs(&b.due_today), ["today", "sched today"]);
        assert_eq!(
            descs(&b.this_week),
            ["sunday", "today", "sched today", "saturday"]
        );
        // "no due date" ignores the scheduled date, exactly as the Home query does.
        assert_eq!(
            descs(&b.backlog),
            ["sched today", "sat22", "later", "nodate"]
        );
        assert_eq!(descs(&b.done_last_week), ["done lw"]);
    }

    #[test]
    fn buckets_monday_start_moves_the_boundary() {
        let b = fixture()
            .task_buckets(d("2026-11-18"), Weekday::Mon)
            .unwrap();
        // Sunday 11-15 now belongs to last week, so it is overdue.
        assert_eq!(descs(&b.overdue), ["overdue", "sunday"]);
        assert_eq!(
            descs(&b.this_week),
            ["today", "sched today", "saturday", "sat22"]
        );
        assert_eq!(descs(&b.backlog), ["sched today", "later", "nodate"]);
    }

    #[test]
    fn week_start_math() {
        assert_eq!(week_start(d("2026-11-15"), Weekday::Sun), d("2026-11-15"));
        assert_eq!(week_start(d("2026-11-15"), Weekday::Mon), d("2026-11-09"));
        assert_eq!(week_start(d("2026-11-21"), Weekday::Sun), d("2026-11-15"));
    }

    #[test]
    fn search_finds_prose_and_canvas_labels_but_not_json() {
        let ix = fixture();
        let prose = ix.search("rout", 10).unwrap();
        assert_eq!(prose[0].path, "A.md");
        assert!(
            prose[0].snippet.contains("[router]"),
            "{}",
            prose[0].snippet
        );
        let label = ix.search("quokka", 10).unwrap();
        assert_eq!(label.len(), 1);
        assert!(ix.search("1234567", 10).unwrap().is_empty());
        assert!(ix.search("elements", 10).unwrap().is_empty());
        assert!(ix.search("\"unbalanced OR (", 10).unwrap().is_empty());
        assert!(ix.search("   ", 10).unwrap().is_empty());
    }

    #[test]
    fn reindex_replaces_rows_and_remove_cleans_fts() {
        let mut ix = fixture();
        ix.upsert_note("A.md", 2, 1, "now only zebra").unwrap();
        assert!(ix.search("router", 5).unwrap().is_empty());
        assert_eq!(ix.search("zebra", 5).unwrap().len(), 1);
        assert_eq!(ix.counts().unwrap().tasks_open, 0);
        ix.remove_note("A.md").unwrap();
        assert!(ix.search("zebra", 5).unwrap().is_empty());
        assert_eq!(ix.counts().unwrap().notes, 1);
    }

    #[test]
    fn tag_query_includes_nested() {
        let ix = fixture();
        assert_eq!(ix.notes_with_tag("t").unwrap(), ["A.md"]);
        assert_eq!(ix.notes_with_tag("t/x").unwrap(), ["A.md"]);
        assert!(ix.notes_with_tag("x").unwrap().is_empty());
    }

    #[test]
    fn all_tags_counts_notes_most_used_first() {
        let mut ix = fixture();
        ix.upsert_note("B.md", 3, 1, "other #t/x and #solo\n")
            .unwrap();
        let tags = ix.all_tags().unwrap();
        let get = |t: &str| tags.iter().find(|(n, _)| n == t).map(|(_, c)| *c);
        assert_eq!(get("t/x"), Some(2), "{tags:?}");
        assert_eq!(get("solo"), Some(1));
        assert!(tags.windows(2).all(|w| w[0].1 >= w[1].1), "sorted by count");
    }
}
