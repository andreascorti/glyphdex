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
pub fn count_vault(root: &Path, today: NaiveDate) -> std::io::Result<Counts> {
    let vault = Vault::open(root)?;
    let mut c = Counts::default();
    for f in vault.scan()? {
        if let Ok(src) = vault.read(&f.rel) {
            add_tasks(&mut c, &Note::parse(&src).tasks, today);
        }
    }
    Ok(c)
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
