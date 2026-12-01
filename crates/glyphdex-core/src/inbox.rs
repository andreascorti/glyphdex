//! The Inbox: generic tasks that belong to no note, created from Home.
//!
//! They live in one hidden file inside the dex, `.glyphdex/inbox.md`, as
//! ordinary Obsidian Tasks lines (`- [ ] text ⏫ 📅 2026-11-20`). Hidden means
//! the note scan, the tree, search and the file watcher ignore it, so it is
//! never listed as a note, and Obsidian ignores dot folders too. It is plain
//! text: Home reads it with the same task parser as any note, and ticking a
//! task reuses the same editing code.
//!
//! Tasks written inside notes are separate and unchanged: the index reports
//! them as before. Callers add [`task_rows`] to those.

use chrono::NaiveDate;

use crate::index::TaskRow;
use crate::task::Priority;
use crate::{Note, Vault};

/// Vault path of the Inbox file.
pub const INBOX_REL: &str = ".glyphdex/inbox.md";

/// What Home calls the Inbox in lists.
pub const INBOX_TITLE: &str = "Inbox";

const HEADER: &str =
    "# Inbox\n\nGeneric tasks created from Glyphdex Home. Plain Tasks lines: edit freely.\n\n";

fn priority_mark(p: Priority) -> &'static str {
    match p {
        Priority::Highest => "\u{1f53a}",
        Priority::High => "\u{23eb}",
        Priority::Medium => "\u{1f53c}",
        Priority::Low => "\u{1f53d}",
        Priority::Lowest => "\u{23ec}",
    }
}

/// One task line: `- [ ] text 🔼 📅 date`. The text is made single line (line
/// breaks become spaces); `None` when nothing is left of it. A `📅 date`
/// already in the text wins over `due`, so a line never gets two.
pub fn task_line(text: &str, due: Option<NaiveDate>, priority: Option<Priority>) -> Option<String> {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return None;
    }
    let mut line = format!("- [ ] {flat}");
    if let Some(p) = priority {
        line.push(' ');
        line.push_str(priority_mark(p));
    }
    if let Some(d) = due
        && !crate::task_edit::has_due_marker(&line)
    {
        line.push_str(&format!(" \u{1f4c5} {d}"));
    }
    Some(line)
}

/// `inbox` (the file's text, possibly empty) with `line` appended; a header
/// is written first when the file is new.
pub fn with_task(inbox: &str, line: &str) -> String {
    let mut out = if inbox.trim().is_empty() {
        HEADER.to_string()
    } else {
        let mut s = inbox.to_string();
        if !s.ends_with('\n') {
            s.push('\n');
        }
        s
    };
    out.push_str(line);
    out.push('\n');
    out
}

/// `inbox` without the task on 1-based `line`. `None` when that line is not a
/// task (the file changed since Home looked), so nothing else is ever removed.
pub fn without_task(inbox: &str, line: usize) -> Option<String> {
    let is_task = Note::parse(inbox).tasks.iter().any(|t| t.line == line);
    if !is_task || line == 0 {
        return None;
    }
    let mut out = String::with_capacity(inbox.len());
    for (i, l) in inbox.split_inclusive('\n').enumerate() {
        if i + 1 != line {
            out.push_str(l);
        }
    }
    Some(out)
}

fn read(vault: &Vault) -> String {
    vault.read(INBOX_REL).unwrap_or_default()
}

/// Add a task to the Inbox file (created on first use).
pub fn add_task(
    vault: &Vault,
    text: &str,
    due: Option<NaiveDate>,
    priority: Option<Priority>,
) -> std::io::Result<String> {
    let line = task_line(text, due, priority).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "the task is empty")
    })?;
    vault.write_atomic(INBOX_REL, &with_task(&read(vault), &line))?;
    Ok(line)
}

/// Delete the task on 1-based `line` of the Inbox file.
pub fn remove_task(vault: &Vault, line: usize) -> std::io::Result<()> {
    let text = vault.read(INBOX_REL)?;
    let new = without_task(&text, line)
        .ok_or_else(|| std::io::Error::other("that line is no longer a task: reopen Home"))?;
    vault.write_atomic(INBOX_REL, &new)
}

/// The Inbox tasks as index rows (path [`INBOX_REL`]), for Home and counts.
pub fn task_rows(vault: &Vault) -> Vec<TaskRow> {
    let Ok(text) = vault.read(INBOX_REL) else {
        return Vec::new();
    };
    Note::parse(&text)
        .tasks
        .into_iter()
        .map(|t| TaskRow {
            path: INBOX_REL.to_string(),
            line: t.line,
            symbol: t.symbol,
            description: t.description,
            due: t.due,
            scheduled: t.scheduled,
            done: t.done,
            priority: Priority::rank(t.priority),
            open: t.state.is_open(),
        })
        .collect()
}

/// Where [`move_open_tasks`] keeps a copy of a note before changing it.
pub const BACKUP_DIR: &str = ".glyphdex/backup";

/// `text` without its open tasks, and those tasks as Inbox lines.
///
/// Open means "not done and not cancelled". A task takes its indented
/// continuation lines with it (sub-bullets, notes); tasks inside quotes or
/// callouts stay where they are. Moved lines are kept exactly as written
/// (dates, priorities, tags) and made top level. `None` when there is
/// nothing to move.
pub fn take_open_tasks(text: &str) -> Option<(String, Vec<String>)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let indent = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let mut taken = vec![false; lines.len()];
    let mut moved: Vec<String> = Vec::new();
    for t in Note::parse(text).tasks.iter().filter(|t| t.state.is_open()) {
        let i = t.line.saturating_sub(1);
        let Some(first) = lines.get(i) else { continue };
        if taken[i] || first.trim_start().starts_with('>') {
            continue;
        }
        let base = indent(first);
        let mut end = i + 1;
        while end < lines.len() {
            let l = lines[end].trim_end_matches(['\n', '\r']);
            if l.trim().is_empty() || indent(l) <= base {
                break;
            }
            end += 1;
        }
        for (k, l) in lines[i..end].iter().enumerate() {
            taken[i + k] = true;
            let l = l.trim_end_matches(['\n', '\r']);
            // The task line becomes top level; its children keep their depth.
            moved.push(if k == 0 {
                l.trim_start().to_string()
            } else {
                l[base.min(indent(l))..].to_string()
            });
        }
    }
    if moved.is_empty() {
        return None;
    }
    let rest: String = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !taken[*i])
        .map(|(_, l)| *l)
        .collect();
    Some((rest, moved))
}

/// Move the open tasks of note `rel` into the Inbox. Order matters: a copy of
/// the note goes to [`BACKUP_DIR`], the tasks are added to the Inbox, and only
/// then are they removed from the note, so an interruption can duplicate a
/// task but never lose one. Returns how many tasks moved (0: nothing done).
pub fn move_open_tasks(vault: &Vault, rel: &str, today: NaiveDate) -> std::io::Result<usize> {
    let text = vault.read(rel)?;
    let Some((rest, lines)) = take_open_tasks(&text) else {
        return Ok(0);
    };
    let before = Note::parse(&text).tasks.len();
    let moved_tasks = lines
        .iter()
        .filter(|l| Note::parse(l).tasks.len() == 1)
        .count();
    // Verify before touching anything: the note keeps every task but the moved ones.
    if Note::parse(&rest).tasks.len() + moved_tasks > before {
        return Err(std::io::Error::other(
            "the task count does not add up; nothing moved",
        ));
    }
    let stem = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .trim_end_matches(".md");
    let mut backup = format!("{BACKUP_DIR}/{stem}.{today}.md");
    let mut n = 2;
    while vault.read(&backup).is_ok() {
        backup = format!("{BACKUP_DIR}/{stem}.{today}-{n}.md");
        n += 1;
    }
    vault.write_atomic(&backup, &text)?;
    let mut inbox = vault.read(INBOX_REL).unwrap_or_default();
    for l in &lines {
        inbox = with_task(&inbox, l);
    }
    vault.write_atomic(INBOX_REL, &inbox)?;
    vault.write_atomic(rel, &rest)?;
    Ok(moved_tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("note.md"),
            "# N\n\n- [ ] in a note 📅 2026-11-20\n",
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        (dir, v)
    }

    #[test]
    fn task_lines_use_the_tasks_format() {
        assert_eq!(
            task_line(
                "Call  Marine\nabout PI",
                Some(d("2026-11-20")),
                Some(Priority::High)
            )
            .as_deref(),
            Some("- [ ] Call Marine about PI \u{23eb} \u{1f4c5} 2026-11-20")
        );
        assert_eq!(
            task_line("  plain ", None, None).as_deref(),
            Some("- [ ] plain")
        );
        assert_eq!(task_line(" \n ", None, None), None);
        // A date typed in the text wins: the line never gets a second one.
        assert_eq!(
            task_line("review \u{1f4c5} 2027-01-04", Some(d("2026-12-01")), None).as_deref(),
            Some("- [ ] review \u{1f4c5} 2027-01-04")
        );
    }

    #[test]
    fn adding_creates_the_hidden_file_and_appends() {
        let (dir, v) = vault();
        assert!(task_rows(&v).is_empty(), "no file yet");
        add_task(&v, "first", Some(d("2026-11-17")), None).unwrap();
        add_task(&v, "second", None, Some(Priority::Low)).unwrap();
        let text = std::fs::read_to_string(dir.path().join(".glyphdex/inbox.md")).unwrap();
        assert!(text.starts_with("# Inbox\n"), "{text}");
        assert!(
            text.ends_with("- [ ] first \u{1f4c5} 2026-11-17\n- [ ] second \u{1f53d}\n"),
            "{text}"
        );
        let rows = task_rows(&v);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].path.as_str(), rows[0].due, rows[0].open),
            (INBOX_REL, Some(d("2026-11-17")), true)
        );
        assert_eq!(rows[1].priority, 4);
        assert_eq!(
            text.lines().position(|l| l.contains("first")).unwrap() + 1,
            rows[0].line
        );
        assert!(add_task(&v, "  ", None, None).is_err());
        // Never listed as a note, never in the scan.
        assert_eq!(v.scan().unwrap().len(), 1);
        assert_eq!(v.file_tree().unwrap().children.len(), 1);
    }

    #[test]
    fn open_tasks_are_taken_with_their_children_and_nothing_else() {
        let text = "# T\n- [x] done 📅 2025-01-01 ✅ 2025-01-01\n- [ ] open one 📅 2026-11-19\n  - a child\n  - [ ] nested open\n\n> - [ ] quoted stays\n- [/] in progress ⏫\n- [-] cancelled\ntext\n";
        let (rest, moved) = take_open_tasks(text).expect("something to move");
        assert_eq!(
            rest,
            "# T\n- [x] done 📅 2025-01-01 ✅ 2025-01-01\n\n> - [ ] quoted stays\n- [-] cancelled\ntext\n"
        );
        assert_eq!(
            moved,
            [
                "- [ ] open one 📅 2026-11-19",
                "  - a child",
                "  - [ ] nested open",
                "- [/] in progress ⏫"
            ]
        );
        assert_eq!(take_open_tasks("- [x] a\n- [-] b\nplain\n"), None);
        // CRLF notes lose nothing and the moved lines carry no stray \r.
        let (rest, moved) = take_open_tasks("- [ ] a\r\n- [x] b\r\n").unwrap();
        assert_eq!(
            (rest.as_str(), moved.as_slice()),
            ("- [x] b\r\n", ["- [ ] a".to_string()].as_slice())
        );
    }

    #[test]
    fn moving_backs_up_adds_then_removes() {
        let (dir, v) = vault();
        let note = "- [x] old ✅ 2025-01-01\n- [ ] keep me safe 📅 2026-11-19\n";
        std::fs::write(dir.path().join("Generic tasks.md"), note).unwrap();
        assert_eq!(
            move_open_tasks(&v, "Generic tasks.md", d("2026-11-17")).unwrap(),
            1
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Generic tasks.md")).unwrap(),
            "- [x] old ✅ 2025-01-01\n"
        );
        assert_eq!(
            std::fs::read_to_string(
                dir.path()
                    .join(".glyphdex/backup/Generic tasks.2026-11-17.md")
            )
            .unwrap(),
            note
        );
        let rows = task_rows(&v);
        assert_eq!(
            (rows.len(), rows[0].description.as_str(), rows[0].due),
            (1, "keep me safe", Some(d("2026-11-19")))
        );
        // Nothing left to move: nothing is touched, no second backup.
        assert_eq!(
            move_open_tasks(&v, "Generic tasks.md", d("2026-11-17")).unwrap(),
            0
        );
        assert_eq!(
            std::fs::read_dir(dir.path().join(".glyphdex/backup"))
                .unwrap()
                .count(),
            1
        );
        // A second run on another day with another open task: new backup, appended.
        std::fs::write(dir.path().join("Generic tasks.md"), "- [ ] again\n").unwrap();
        assert_eq!(
            move_open_tasks(&v, "Generic tasks.md", d("2026-11-17")).unwrap(),
            1
        );
        assert_eq!(task_rows(&v).len(), 2);
        assert!(
            dir.path()
                .join(".glyphdex/backup/Generic tasks.2026-11-17-2.md")
                .exists()
        );
    }

    #[test]
    fn appending_keeps_a_file_without_a_final_newline() {
        assert_eq!(
            with_task("# Inbox\n\n- [ ] a", "- [ ] b"),
            "# Inbox\n\n- [ ] a\n- [ ] b\n"
        );
    }

    #[test]
    fn removing_takes_only_that_task_line() {
        let text = "# Inbox\n\n- [ ] a\n- [x] b ✅ 2026-11-16\nnotes I wrote here\n- [ ] c\n";
        assert_eq!(
            without_task(text, 4).as_deref(),
            Some("# Inbox\n\n- [ ] a\nnotes I wrote here\n- [ ] c\n")
        );
        assert_eq!(without_task(text, 5), None, "a plain line is never removed");
        assert_eq!(without_task(text, 1), None);
        assert_eq!(without_task(text, 99), None);
        assert_eq!(without_task(text, 0), None);
    }

    #[test]
    fn removing_through_the_vault_and_stale_lines() {
        let (_d, v) = vault();
        add_task(&v, "a", None, None).unwrap();
        add_task(&v, "b", None, None).unwrap();
        let rows = task_rows(&v);
        remove_task(&v, rows[0].line).unwrap();
        let left = task_rows(&v);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].description, "b");
        // Home still holds the old line number: the task there is now `b`.
        // The old line of `a` is past the end, so nothing is removed.
        assert!(remove_task(&v, rows[1].line + 5).is_err());
        assert_eq!(task_rows(&v).len(), 1);
    }
}
