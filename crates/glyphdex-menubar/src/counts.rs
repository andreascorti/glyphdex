//! Pure counting of today / overdue tasks. Read-only on the vault.

use std::path::Path;

use chrono::NaiveDate;
use glyphdex_core::task::Task;
use glyphdex_core::{Note, Vault};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub today: usize,
    pub overdue: usize,
}

/// Mirrors `Bucket::Overdue` / `Bucket::Today` in
/// `crates/glyphdex-app/src/agenda.rs` (`classify`): open tasks only, keyed by
/// the due date, else the scheduled date; tasks without a date count nowhere.
pub fn add_tasks(c: &mut Counts, tasks: &[Task], today: NaiveDate) {
    for t in tasks.iter().filter(|t| t.state.is_open()) {
        match t.due.or(t.scheduled) {
            Some(d) if d < today => c.overdue += 1,
            Some(d) if d == today => c.today += 1,
            _ => {}
        }
    }
}

/// Scans the vault and counts. Unreadable notes are skipped.
#[cfg(test)]
pub fn count_vault(root: &Path, today: NaiveDate) -> std::io::Result<Counts> {
    Ok(agenda(root, today)?.counts)
}

/// One task as shown in the menu bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub description: String,
    /// Vault path of the note holding it.
    pub note: String,
    /// The due date, else the scheduled date.
    pub date: NaiveDate,
    /// 0 highest .. 5 lowest, 3 none (`Priority::rank`).
    pub priority: i64,
    /// Zero-based line of the task in its note.
    pub line: usize,
    /// The task's exact source line (without its line terminator), used to
    /// find the task again before completing it.
    pub text: String,
}

impl Card {
    /// Note title (file name without `.md`); "Inbox" for the hidden file of
    /// generic tasks created on Home.
    pub fn note_title(&self) -> &str {
        if self.note == glyphdex_core::inbox::INBOX_REL {
            return glyphdex_core::inbox::INBOX_TITLE;
        }
        let name = self.note.rsplit('/').next().unwrap_or(&self.note);
        name.strip_suffix(".md").unwrap_or(name)
    }

    /// Second line: note and when, e.g. `Plan · 3 days late`.
    pub fn subtitle(&self, today: NaiveDate) -> String {
        let late = (today - self.date).num_days();
        let when = match late {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            n if n > 1 => format!("{n} days late"),
            _ => self.date.format("%a %-d %b").to_string(),
        };
        format!("{} \u{b7} {when}", self.note_title())
    }

    /// Priority marker as in the Tasks plugin, or nothing.
    pub fn priority_mark(&self) -> &'static str {
        match self.priority {
            0 => "\u{1f53a} ",
            1 => "\u{23eb} ",
            2 => "\u{1f53c} ",
            _ => "",
        }
    }
}

/// Counts plus the tasks behind them: overdue oldest first, today by
/// priority, each group in a stable order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Agenda {
    pub counts: Counts,
    pub overdue: Vec<Card>,
    pub today: Vec<Card>,
    /// Notes that need a person's review (the app's Needs review queue).
    pub review: usize,
}

/// The line starting at byte `offset`, without its `\n` or `\r\n`.
fn source_line(src: &str, offset: usize) -> &str {
    let rest = src.get(offset..).unwrap_or("");
    let line = rest.split('\n').next().unwrap_or("");
    line.strip_suffix('\r').unwrap_or(line)
}

/// Scans the vault. Unreadable notes are skipped. Read-only.
pub fn agenda(root: &Path, today: NaiveDate) -> std::io::Result<Agenda> {
    let vault = Vault::open(root)?;
    let mut a = Agenda::default();
    // The scan skips hidden files: add the Inbox of generic tasks by hand.
    let mut sources: Vec<(String, String)> = Vec::new();
    if let Ok(src) = vault.read(glyphdex_core::inbox::INBOX_REL) {
        sources.push((glyphdex_core::inbox::INBOX_REL.to_string(), src));
    }
    for f in vault.scan()? {
        if let Ok(src) = vault.read(&f.rel) {
            sources.push((f.rel, src));
        }
    }
    let files = vault.scan()?;
    a.review =
        glyphdex_core::okf::review::scan(&vault, &files, chrono::Local::now().fixed_offset()).len();
    for (rel, src) in sources {
        let tasks = Note::parse(&src).tasks;
        add_tasks(&mut a.counts, &tasks, today);
        for t in tasks.iter().filter(|t| t.state.is_open()) {
            let Some(date) = t.due.or(t.scheduled) else {
                continue;
            };
            let card = Card {
                description: t.description.trim().to_string(),
                note: rel.clone(),
                date,
                priority: glyphdex_core::Priority::rank(t.priority),
                line: t.line.saturating_sub(1),
                text: source_line(&src, t.offset).to_string(),
            };
            if date < today {
                a.overdue.push(card);
            } else if date == today {
                a.today.push(card);
            }
        }
    }
    a.overdue
        .sort_by(|x, y| (x.date, x.priority, &x.note).cmp(&(y.date, y.priority, &y.note)));
    a.today
        .sort_by(|x, y| (x.priority, &x.note).cmp(&(y.priority, &y.note)));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn count_source(source: &str, today: NaiveDate) -> Counts {
        let mut c = Counts::default();
        add_tasks(&mut c, &Note::parse(source).tasks, today);
        c
    }

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn buckets() {
        let src = "\
- [ ] overdue 📅 2026-11-15
- [/] today 📅 2026-11-16
- [ ] scheduled today ⏳ 2026-11-16
- [ ] future 📅 2026-11-17
- [ ] no date
- [x] done overdue 📅 2026-11-01
- [-] cancelled 📅 2026-11-16
";
        let c = count_source(src, d("2026-11-16"));
        assert_eq!(
            c,
            Counts {
                today: 2,
                overdue: 1
            }
        );
    }

    #[test]
    fn midnight_rollover() {
        let src = "- [ ] a 📅 2026-11-16\n";
        assert_eq!(count_source(src, d("2026-11-16")).today, 1);
        let c = count_source(src, d("2026-11-17"));
        assert_eq!((c.today, c.overdue), (0, 1));
    }

    #[test]
    fn cards_carry_note_date_and_order() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Work")).unwrap();
        std::fs::write(
            dir.path().join("Work/Plan.md"),
            "- [ ] old 📅 2026-11-10\n- [ ] newer 📅 2026-11-15\n- [ ] low today 🔽 📅 2026-11-16\n- [ ] urgent ⏫ 📅 2026-11-16\n- [x] done 📅 2026-11-16\n",
        )
        .unwrap();
        let a = agenda(dir.path(), d("2026-11-16")).unwrap();
        let names = |v: &[Card]| v.iter().map(|c| c.description.clone()).collect::<Vec<_>>();
        assert_eq!(names(&a.overdue), ["old", "newer"]);
        assert_eq!(names(&a.today), ["urgent", "low today"]);
        assert_eq!(
            a.counts,
            Counts {
                today: 2,
                overdue: 2
            }
        );
        let today = d("2026-11-16");
        assert_eq!(a.overdue[0].subtitle(today), "Plan \u{b7} 6 days late");
        assert_eq!(a.overdue[1].subtitle(today), "Plan \u{b7} yesterday");
        assert_eq!(a.today[0].subtitle(today), "Plan \u{b7} today");
        assert_eq!(a.today[0].priority_mark(), "\u{23eb} ");
        assert_eq!(a.today[0].note, "Work/Plan.md");
        assert_eq!(a.today[0].line, 3);
        assert_eq!(a.today[0].text, "- [ ] urgent ⏫ 📅 2026-11-16");
        assert_eq!(a.overdue[0].line, 0);
    }

    #[test]
    fn inbox_tasks_count_and_show_as_inbox_cards() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "- [ ] in a note 📅 2026-11-16\n").unwrap();
        std::fs::create_dir(dir.path().join(".glyphdex")).unwrap();
        std::fs::write(
            dir.path().join(".glyphdex/inbox.md"),
            "# Inbox\n\n- [ ] generic today 📅 2026-11-16\n- [ ] generic late 📅 2026-11-10\n- [x] done 📅 2026-11-16\n",
        )
        .unwrap();
        let a = agenda(dir.path(), d("2026-11-16")).unwrap();
        assert_eq!(
            a.counts,
            Counts {
                today: 2,
                overdue: 1
            }
        );
        let inbox: Vec<&Card> = a
            .today
            .iter()
            .chain(&a.overdue)
            .filter(|c| c.note_title() == "Inbox")
            .collect();
        assert_eq!(inbox.len(), 2);
        assert!(
            inbox
                .iter()
                .any(|c| c.subtitle(d("2026-11-16")) == "Inbox \u{b7} today")
        );
    }

    #[test]
    fn vault_scan() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("a.md"), "- [ ] x 📅 2026-11-10\n").unwrap();
        std::fs::write(dir.path().join("sub/b.md"), "- [ ] y 📅 2026-11-16\n").unwrap();
        let c = count_vault(dir.path(), d("2026-11-16")).unwrap();
        assert_eq!(
            c,
            Counts {
                today: 1,
                overdue: 1
            }
        );
    }
}
