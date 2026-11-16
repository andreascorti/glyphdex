//! glyphdex's own task agenda for the built-in Home (not the Obsidian Tasks
//! query blocks): every task falls in exactly one bucket by its key date,
//! the due date if it has one, else the scheduled date.
//!
//! Pure functions, unit tested.

use chrono::{Datelike, Days, NaiveDate, Weekday};
use glyphdex_core::index::TaskRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bucket {
    Overdue,
    Today,
    ThisWeek,
    Later,
    NoDate,
    /// Completed in the last 7 days.
    Done,
}

impl Bucket {
    pub const ALL: [Bucket; 6] = [
        Bucket::Overdue,
        Bucket::Today,
        Bucket::ThisWeek,
        Bucket::Later,
        Bucket::NoDate,
        Bucket::Done,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Bucket::Overdue => "Overdue",
            Bucket::Today => "Today",
            Bucket::ThisWeek => "This week",
            Bucket::Later => "Later",
            Bucket::NoDate => "No date",
            Bucket::Done => "Done (7 days)",
        }
    }

    /// Accent colour of the bucket's widget.
    pub fn color(self) -> u32 {
        match self {
            Bucket::Overdue => 0xd1242f,
            Bucket::Today => 0xd97706,
            Bucket::ThisWeek => 0x2563eb,
            Bucket::Later => 0x7c3aed,
            Bucket::NoDate => 0x6b7280,
            Bucket::Done => 0x16a34a,
        }
    }
}

/// Last day of the week containing `today`, weeks starting on `first_day`.
pub fn week_end(today: NaiveDate, first_day: Weekday) -> NaiveDate {
    let since_start =
        (7 + today.weekday().num_days_from_sunday() - first_day.num_days_from_sunday()) % 7;
    today + Days::new(u64::from(6 - since_start))
}

/// The date a task is planned for: due, else scheduled.
pub fn key_date(t: &TaskRow) -> Option<NaiveDate> {
    t.due.or(t.scheduled)
}

/// Which bucket a task belongs to, or `None` for an old completed task.
pub fn classify(t: &TaskRow, today: NaiveDate, first_day: Weekday) -> Option<Bucket> {
    if !t.open {
        let recent = t
            .done
            .is_some_and(|d| d <= today && d > today - Days::new(7));
        return recent.then_some(Bucket::Done);
    }
    Some(match key_date(t) {
        None => Bucket::NoDate,
        Some(d) if d < today => Bucket::Overdue,
        Some(d) if d == today => Bucket::Today,
        Some(d) if d <= week_end(today, first_day) => Bucket::ThisWeek,
        Some(_) => Bucket::Later,
    })
}

/// Tasks of one bucket, ordered: dated tasks by date, then priority, file and line.
pub fn in_bucket<'a>(
    tasks: &'a [TaskRow],
    bucket: Bucket,
    today: NaiveDate,
    first_day: Weekday,
) -> Vec<&'a TaskRow> {
    let mut v: Vec<&TaskRow> = tasks
        .iter()
        .filter(|t| classify(t, today, first_day) == Some(bucket))
        .collect();
    v.sort_by(|a, b| {
        let da = if bucket == Bucket::Done {
            b.done
        } else {
            key_date(a)
        };
        let db = if bucket == Bucket::Done {
            a.done
        } else {
            key_date(b)
        };
        da.cmp(&db)
            .then(a.priority.cmp(&b.priority))
            .then(a.path.cmp(&b.path))
            .then(a.line.cmp(&b.line))
    });
    v
}

/// Count per bucket, in `Bucket::ALL` order.
pub fn counts(tasks: &[TaskRow], today: NaiveDate, first_day: Weekday) -> [usize; 6] {
    let mut c = [0; 6];
    for t in tasks {
        if let Some(b) = classify(t, today, first_day) {
            let i = Bucket::ALL.iter().position(|x| *x == b).unwrap_or(0);
            c[i] += 1;
        }
    }
    c
}

/// Short, human due label relative to today ("2 days late", "today",
/// "tomorrow", "Fri", "in 12 days", "Mar 4").
pub fn relative_label(d: NaiveDate, today: NaiveDate) -> String {
    let delta = (d - today).num_days();
    match delta {
        i64::MIN..=-2 => format!("{} days late", -delta),
        -1 => "yesterday".into(),
        0 => "today".into(),
        1 => "tomorrow".into(),
        2..=6 => d.format("%a").to_string(),
        7..=60 => format!("in {delta} days"),
        _ => d.format("%b %-d, %Y").to_string(),
    }
}

/// The note title of a task's file (file name without `.md`).
pub fn note_title(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).expect("valid date")
    }

    // 2026-11-16 is a Monday.
    const SUN: Weekday = Weekday::Sun;

    fn task(due: Option<NaiveDate>, scheduled: Option<NaiveDate>, open: bool) -> TaskRow {
        TaskRow {
            path: "a.md".into(),
            line: 1,
            symbol: if open { ' ' } else { 'x' },
            description: "t".into(),
            due,
            scheduled,
            done: None,
            priority: 3,
            open,
        }
    }

    #[test]
    fn every_open_task_has_exactly_one_bucket() {
        let today = d(11, 16);
        assert_eq!(
            classify(&task(Some(d(11, 10)), None, true), today, SUN),
            Some(Bucket::Overdue)
        );
        assert_eq!(
            classify(&task(Some(d(11, 15)), None, true), today, SUN),
            Some(Bucket::Overdue)
        );
        assert_eq!(
            classify(&task(Some(today), None, true), today, SUN),
            Some(Bucket::Today)
        );
        assert_eq!(
            classify(&task(Some(d(11, 21)), None, true), today, SUN),
            Some(Bucket::ThisWeek)
        );
        assert_eq!(
            classify(&task(Some(d(11, 22)), None, true), today, SUN),
            Some(Bucket::Later)
        );
        assert_eq!(
            classify(&task(None, None, true), today, SUN),
            Some(Bucket::NoDate)
        );
    }

    #[test]
    fn due_wins_over_scheduled_and_scheduled_counts_alone() {
        let today = d(11, 16);
        let t = task(Some(d(12, 1)), Some(d(11, 1)), true);
        assert_eq!(classify(&t, today, SUN), Some(Bucket::Later), "due decides");
        let s = task(None, Some(today), true);
        assert_eq!(classify(&s, today, SUN), Some(Bucket::Today));
    }

    #[test]
    fn only_recent_completions_show() {
        let today = d(11, 16);
        let mut t = task(None, None, false);
        t.done = Some(d(11, 12));
        assert_eq!(classify(&t, today, SUN), Some(Bucket::Done));
        t.done = Some(d(11, 9));
        assert_eq!(classify(&t, today, SUN), None, "older than 7 days");
        t.done = None;
        assert_eq!(classify(&t, today, SUN), None, "done without a date");
    }

    #[test]
    fn week_end_respects_the_first_day() {
        assert_eq!(
            week_end(d(11, 16), Weekday::Sun),
            d(11, 21),
            "Sunday weeks end Saturday"
        );
        assert_eq!(
            week_end(d(11, 16), Weekday::Mon),
            d(11, 22),
            "Monday weeks end Sunday"
        );
        assert_eq!(week_end(d(11, 21), Weekday::Sun), d(11, 21));
    }

    #[test]
    fn buckets_are_date_ordered_and_counted() {
        let today = d(11, 16);
        let mut a = task(Some(d(11, 12)), None, true);
        a.line = 2;
        let b = task(Some(d(11, 3)), None, true);
        let tasks = vec![a, b, task(None, None, true)];
        let over = in_bucket(&tasks, Bucket::Overdue, today, SUN);
        assert_eq!(over.len(), 2);
        assert_eq!(over[0].due, Some(d(11, 3)), "oldest first");
        assert_eq!(counts(&tasks, today, SUN), [2, 0, 0, 0, 1, 0]);
    }

    #[test]
    fn relative_labels_read_naturally() {
        let today = d(11, 16);
        assert_eq!(relative_label(d(11, 13), today), "3 days late");
        assert_eq!(relative_label(d(11, 15), today), "yesterday");
        assert_eq!(relative_label(today, today), "today");
        assert_eq!(relative_label(d(11, 17), today), "tomorrow");
        assert_eq!(relative_label(d(11, 20), today), "Fri");
        assert_eq!(relative_label(d(12, 1), today), "in 15 days");
        assert_eq!(note_title("a/b/Plan.md"), "Plan");
    }
}
