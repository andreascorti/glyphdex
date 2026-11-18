//! Completing a task from the menu: find the card's line again, tick it the
//! way the app does, write the note atomically. Never writes a stale guess.

use std::io;
use std::path::Path;

use chrono::NaiveDate;
use glyphdex_core::Vault;
use glyphdex_core::task_edit::toggle_task;

use crate::counts::Card;

/// What the user is told when the task cannot be completed.
pub const CHANGED: &str = "The task changed, refresh";

#[derive(Debug)]
pub enum CompleteError {
    /// The task is gone, moved ambiguously, or the note kept changing.
    Changed,
    Io(io::Error),
}

fn lines(source: &str) -> impl Iterator<Item = &str> {
    source
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// Zero-based line of the card's task in `source`: the stored line when it
/// still holds the same text, else the only line with exactly that text.
/// `None` when it is gone or two lines are identical.
pub fn locate(source: &str, card: &Card) -> Option<usize> {
    if lines(source).nth(card.line) == Some(card.text.as_str()) {
        return Some(card.line);
    }
    let mut found = lines(source)
        .enumerate()
        .filter(|(_, l)| *l == card.text)
        .map(|(i, _)| i);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// `source` with the card's task done, or `None` when it cannot be found.
pub fn complete_source(source: &str, card: &Card, today: NaiveDate) -> Option<String> {
    toggle_task(source, locate(source, card)?, true, today)
}

pub fn complete_task(root: &Path, card: &Card, today: NaiveDate) -> Result<(), CompleteError> {
    complete_with(root, card, today, &mut |_| {})
}

/// `between(attempt)` runs after the read and before the re-check: a test hook.
fn complete_with(
    root: &Path,
    card: &Card,
    today: NaiveDate,
    between: &mut dyn FnMut(usize),
) -> Result<(), CompleteError> {
    let vault = Vault::open(root).map_err(CompleteError::Io)?;
    for attempt in 0..2 {
        let read = || match vault.read(&card.note) {
            Ok(s) => Ok(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(CompleteError::Changed),
            Err(e) => Err(CompleteError::Io(e)),
        };
        let src = read()?;
        let new = complete_source(&src, card, today).ok_or(CompleteError::Changed)?;
        between(attempt);
        // Changed since we read it: start again from the fresh text.
        if read()? != src {
            continue;
        }
        vault
            .write_atomic(&card.note, &new)
            .map_err(CompleteError::Io)?;
        return Ok(());
    }
    Err(CompleteError::Changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn today() -> NaiveDate {
        "2026-11-18".parse().unwrap()
    }

    fn card(note: &str, line: usize, text: &str) -> Card {
        Card {
            description: String::new(),
            note: note.into(),
            date: today(),
            priority: 3,
            line,
            text: text.into(),
        }
    }

    #[test]
    fn locates_in_place_moved_edited_and_duplicate() {
        let c = card("a.md", 1, "- [ ] x");
        assert_eq!(locate("h\n- [ ] x\n", &c), Some(1));
        assert_eq!(locate("new\nh\n- [ ] x\n", &c), Some(2), "moved");
        assert_eq!(locate("h\n- [ ] x edited\n", &c), None, "edited");
        assert_eq!(locate("h\n- [x] x\n", &c), None, "already done");
        assert_eq!(
            locate("- [ ] x\n- [ ] x\n", &card("a.md", 5, "- [ ] x")),
            None
        );
        // Two identical lines but the stored line still matches: unambiguous.
        assert_eq!(
            locate("- [ ] x\n- [ ] x\n", &card("a.md", 1, "- [ ] x")),
            Some(1)
        );
    }

    #[test]
    fn writes_only_the_task_line_byte_for_byte() {
        let c = card("a.md", 1, "- [ ] x 📅 2026-11-18");
        let src = "keep  \r\n- [ ] x 📅 2026-11-18\r\n\t- [ ] y\r\nlast";
        assert_eq!(
            complete_source(src, &c, today()).unwrap(),
            "keep  \r\n- [x] x 📅 2026-11-18 ✅ 2026-11-18\r\n\t- [ ] y\r\nlast"
        );
        // No trailing newline, task last; quote and list nesting.
        let q = card("a.md", 1, "> - [ ] q");
        assert_eq!(
            complete_source("> [!todo]\n> - [ ] q", &q, today()).unwrap(),
            "> [!todo]\n> - [x] q ✅ 2026-11-18"
        );
        let n = card("a.md", 0, "  * [ ] n");
        assert_eq!(
            complete_source("  * [ ] n", &n, today()).unwrap(),
            "  * [x] n ✅ 2026-11-18"
        );
    }

    #[test]
    fn completes_notes_and_the_inbox_on_disk() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join(".glyphdex")).unwrap();
        fs::write(d.path().join("n.md"), "a\n- [ ] t\nb\n").unwrap();
        fs::write(d.path().join(".glyphdex/inbox.md"), "# Inbox\n\n- [ ] g\n").unwrap();
        complete_task(d.path(), &card("n.md", 1, "- [ ] t"), today()).unwrap();
        complete_task(d.path(), &card(".glyphdex/inbox.md", 2, "- [ ] g"), today()).unwrap();
        assert_eq!(
            fs::read_to_string(d.path().join("n.md")).unwrap(),
            "a\n- [x] t ✅ 2026-11-18\nb\n"
        );
        assert_eq!(
            fs::read_to_string(d.path().join(".glyphdex/inbox.md")).unwrap(),
            "# Inbox\n\n- [x] g ✅ 2026-11-18\n"
        );
        let left: Vec<_> = fs::read_dir(d.path().join(".glyphdex")).unwrap().collect();
        assert_eq!(left.len(), 1, "no temp file left behind");
    }

    #[test]
    fn refuses_on_mismatch_and_leaves_the_file_alone() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("n.md"), "- [ ] edited\n").unwrap();
        let r = complete_task(d.path(), &card("n.md", 0, "- [ ] t"), today());
        assert!(matches!(r, Err(CompleteError::Changed)));
        let r = complete_task(d.path(), &card("gone.md", 0, "- [ ] t"), today());
        assert!(matches!(r, Err(CompleteError::Changed)));
        assert_eq!(
            fs::read_to_string(d.path().join("n.md")).unwrap(),
            "- [ ] edited\n"
        );
    }

    #[test]
    fn a_change_between_read_and_write_retries_once_then_gives_up() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("n.md");
        fs::write(&p, "- [ ] t\n").unwrap();
        let c = card("n.md", 0, "- [ ] t");
        // One concurrent edit: the retry reads the new text and succeeds.
        let mut calls = 0;
        complete_with(d.path(), &c, today(), &mut |_| {
            calls += 1;
            if calls == 1 {
                fs::write(&p, "intro\n- [ ] t\n").unwrap();
            }
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "intro\n- [x] t ✅ 2026-11-18\n"
        );
        // The note keeps changing: give up, write nothing.
        fs::write(&p, "- [ ] t\n").unwrap();
        let mut n = 0;
        let r = complete_with(d.path(), &c, today(), &mut |_| {
            n += 1;
            fs::write(&p, format!("{}- [ ] t\n", "x\n".repeat(n))).unwrap();
        });
        assert!(matches!(r, Err(CompleteError::Changed)));
        assert!(!fs::read_to_string(&p).unwrap().contains('✅'));
    }
}
