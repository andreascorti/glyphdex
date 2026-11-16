//! Pure helpers for the Home dashboard (H2, H3): the contribution grid of the
//! user's "My productivity" widget (a 360 day heatmap where activity is file
//! modification time) and grouping of task rows by file.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Days, Local, NaiveDate, Weekday};
use glyphdex_core::{index::TaskRow, vault::NoteFile};

/// Number of weeks drawn (53 columns cover 360+ days).
pub const WEEKS: usize = 53;

/// Colour buckets of the user's Home note (`cellStyleRules`, ocean palette).
/// Returns `None` for no activity, else the hex colour.
pub fn heat_color(count: u32) -> Option<u32> {
    match count {
        0 => None,
        1 => Some(0x8dd1e2),
        2 => Some(0x63a1be),
        3..=4 => Some(0x376d93),
        _ => Some(0x012f60),
    }
}

/// Local calendar date of a modification time in nanoseconds since the epoch.
pub fn local_date(mtime_ns: i64) -> Option<NaiveDate> {
    let secs = mtime_ns.div_euclid(1_000_000_000);
    DateTime::from_timestamp(secs, 0).map(|d| d.with_timezone(&Local).date_naive())
}

/// Notes modified per day.
pub fn activity_by_day(files: &[NoteFile]) -> BTreeMap<NaiveDate, u32> {
    let mut map = BTreeMap::new();
    for f in files {
        if let Some(d) = local_date(f.mtime_ns) {
            *map.entry(d).or_insert(0) += 1;
        }
    }
    map
}

/// The grid: `WEEKS` columns (oldest first), each of 7 rows starting at
/// `first_day`. Days after `today` are `None`.
pub fn activity_grid(
    activity: &BTreeMap<NaiveDate, u32>,
    today: NaiveDate,
    first_day: Weekday,
) -> Vec<[Option<u32>; 7]> {
    let back = (7 + today.weekday().num_days_from_sunday() - first_day.num_days_from_sunday()) % 7;
    let this_week_start = today - Days::new(u64::from(back));
    let start = this_week_start - Days::new(7 * (WEEKS as u64 - 1));
    (0..WEEKS)
        .map(|w| {
            let mut col = [None; 7];
            for (d, slot) in col.iter_mut().enumerate() {
                let day = start + Days::new(7 * w as u64 + d as u64);
                if day <= today {
                    *slot = Some(activity.get(&day).copied().unwrap_or(0));
                }
            }
            col
        })
        .collect()
}

/// Group task rows by file, keeping the order of first appearance.
pub fn group_by_file(rows: &[TaskRow]) -> Vec<(&str, Vec<&TaskRow>)> {
    let mut out: Vec<(&str, Vec<&TaskRow>)> = Vec::new();
    for r in rows {
        match out.iter_mut().find(|(p, _)| *p == r.path) {
            Some((_, v)) => v.push(r),
            None => out.push((r.path.as_str(), vec![r])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn heat_buckets_match_the_home_note_rules() {
        assert_eq!(heat_color(0), None);
        assert_eq!(heat_color(1), Some(0x8dd1e2));
        assert_eq!(heat_color(2), Some(0x63a1be));
        assert_eq!(heat_color(4), Some(0x376d93));
        assert_eq!(heat_color(99), Some(0x012f60));
    }

    #[test]
    fn grid_has_53_weeks_ends_today_and_blanks_the_future() {
        // 2026-11-16 is a Monday.
        let today = d(2026, 11, 16);
        let mut act = BTreeMap::new();
        act.insert(today, 3);
        act.insert(d(2026, 11, 15), 1); // the Sunday before
        let g = activity_grid(&act, today, Weekday::Sun);
        assert_eq!(g.len(), WEEKS);
        let last = g.last().expect("last week");
        // Sunday-first week containing Monday 16th: Sun 15th, Mon 16th, rest future.
        assert_eq!(last[0], Some(1));
        assert_eq!(last[1], Some(3));
        assert!(last[2..].iter().all(Option::is_none));
        assert!(
            g[0].iter().all(Option::is_some),
            "oldest week is fully in the past"
        );
    }

    #[test]
    fn monday_first_shifts_rows() {
        let today = d(2026, 11, 16); // Monday: first row of its week
        let mut act = BTreeMap::new();
        act.insert(today, 2);
        let g = activity_grid(&act, today, Weekday::Mon);
        assert_eq!(g.last().expect("last week")[0], Some(2));
    }

    #[test]
    fn activity_counts_notes_per_local_day() {
        let ns = |y, m, day| {
            let dt = d(y, m, day).and_hms_opt(12, 0, 0).expect("time");
            dt.and_local_timezone(Local)
                .single()
                .expect("unambiguous local time")
                .timestamp()
                * 1_000_000_000
        };
        let files: Vec<NoteFile> = [(2026, 11, 3), (2026, 11, 3), (2026, 11, 4)]
            .iter()
            .map(|&(y, m, day)| NoteFile {
                rel: "x.md".into(),
                mtime_ns: ns(y, m, day),
                size: 0,
            })
            .collect();
        let a = activity_by_day(&files);
        assert_eq!(a.get(&d(2026, 11, 3)), Some(&2));
        assert_eq!(a.get(&d(2026, 11, 4)), Some(&1));
    }

    #[test]
    fn rows_group_by_file_in_first_seen_order() {
        let row = |p: &str, n: usize| TaskRow {
            path: p.into(),
            line: n,
            symbol: ' ',
            description: format!("t{n}"),
            due: None,
            scheduled: None,
            done: None,
            priority: 3,
        };
        let rows = vec![row("b.md", 1), row("a.md", 2), row("b.md", 3)];
        let g = group_by_file(&rows);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "b.md");
        assert_eq!(g[0].1.len(), 2);
    }
}
