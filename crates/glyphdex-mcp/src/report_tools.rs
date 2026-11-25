//! `weekly_digest`: the deterministic weekly update (layer 1) for an agent.
//!
//! Read only. It returns what was done, what is next and what is at risk, so
//! an agent can write the narrative around them; the facts are never the
//! model's. Blocked
//! folders are left out of every figure and name.

use chrono::{Local, NaiveDate};
use glyphdex_core::inbox;
use glyphdex_core::report::{self, TaskRef, WeekReport};
use serde_json::{Value, json};

use crate::tools::{Tools, opt_str};

type Out = Result<String, String>;

fn day_of(ns: i64) -> Option<NaiveDate> {
    chrono::DateTime::from_timestamp(ns.div_euclid(1_000_000_000), 0)
        .map(|d| d.with_timezone(&Local).date_naive())
}

fn task_json(t: &TaskRef) -> Value {
    json!({"note": t.title, "text": t.text, "date": t.date.map(|d| d.to_string())})
}

/// The update as JSON, for agents that want to compute on it.
pub fn to_json(r: &WeekReport) -> Value {
    let list = |v: &[TaskRef]| v.iter().map(task_json).collect::<Vec<_>>();
    json!({
        "week": report::week_label(r.start),
        "start": r.start.to_string(),
        "end": r.end.to_string(),
        "done": list(&r.done),
        "next_week": list(&r.next),
        "at_risk": list(&r.at_risk),
        "notes_worked_on": r.notes,
        "caveats": [
            "notes_worked_on counts a note in the week of its last modification only",
            "tasks have no creation date, so created tasks are not reported",
        ],
    })
}

impl Tools {
    pub fn weekly_digest(&mut self, args: &Value) -> Out {
        let start = match opt_str(args, "week_of") {
            Some(d) => NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d")
                .map_err(|_| format!("`week_of` must be YYYY-MM-DD, got `{d}`"))?,
            None => report::last_week_start(Local::now().date_naive()),
        };
        let as_json = match opt_str(args, "format") {
            None | Some("markdown") => false,
            Some("json") => true,
            Some(f) => return Err(format!("`format` `{f}`: use markdown or json")),
        };
        let files = self.visible_files()?;
        let mut tasks = self
            .synced_index()?
            .tasks()
            .map_err(|e| format!("reading tasks failed: {e}"))?;
        tasks.retain(|t| !self.privacy.is_blocked(&t.path));
        tasks.extend(inbox::task_rows(&self.vault));
        let r = report::compute(&files, &tasks, start, &day_of);
        Ok(if as_json {
            serde_json::to_string_pretty(&to_json(&r)).map_err(|e| e.to_string())?
        } else {
            report::to_markdown(&r)
        })
    }
}

pub fn definitions() -> Value {
    json!([
        {
            "name": "weekly_digest",
            "description": "The deterministic weekly update, short enough to send to a manager: tasks done, tasks due next week, tasks at risk (overdue) and the notes worked on. Monday to Sunday. Facts come from the files, not a model: write your commentary around them and never alter them. Defaults to the last complete week.",
            "inputSchema": {"type": "object", "properties": {
                "week_of": {"type": "string", "description": "Any day (YYYY-MM-DD) in the wanted week; default: the last complete week"},
                "format": {"type": "string", "enum": ["markdown", "json"], "description": "Default markdown"}
            }},
            "annotations": {"readOnlyHint": true}
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_core::Vault;

    fn tools(files: &[(&str, &str)]) -> (tempfile::TempDir, Tools) {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        let v = Vault::open(d.path()).unwrap();
        (d, Tools::new(v, false))
    }

    #[test]
    fn digest_counts_done_tasks_of_the_week() {
        let (_d, mut t) = tools(&[
            (
                "A/x.md",
                "- [x] shipped ✅ 2026-11-17\n- [ ] later 📅 2026-11-19\n",
            ),
            ("Private/s.md", "- [x] secret ✅ 2026-11-17\n"),
        ]);
        t.privacy = crate::privacy::Privacy::new(vec!["Private".into()]);
        let out = t
            .weekly_digest(&json!({"week_of": "2026-11-18", "format": "json"}))
            .unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["week"], "2026-W47");
        assert_eq!(v["done"].as_array().unwrap().len(), 1);
        assert_eq!(v["at_risk"].as_array().unwrap().len(), 1);
        assert!(!out.contains("secret"));
    }

    #[test]
    fn digest_is_markdown_by_default_and_checks_arguments() {
        let (_d, mut t) = tools(&[]);
        let md = t.weekly_digest(&json!({"week_of": "2026-11-18"})).unwrap();
        assert!(md.starts_with("# Weekly update, 16 to 22 November 2026"));
        assert!(t.weekly_digest(&json!({"week_of": "soon"})).is_err());
        assert!(t.weekly_digest(&json!({"format": "xml"})).is_err());
        // Last complete week by default.
        assert!(
            t.weekly_digest(&json!({}))
                .unwrap()
                .contains("Weekly update")
        );
    }

    #[test]
    fn digest_works_read_only() {
        let (d, _) = tools(&[]);
        let mut t = Tools::new(Vault::open(d.path()).unwrap(), true);
        assert!(t.weekly_digest(&json!({})).is_ok());
    }
}
