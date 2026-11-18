//! Provenance sidecar: `<dex>/.glyphdex/okf/<note path>.json`. Holds OKF
//! metadata for notes the user wrote, so the note itself is never modified.

use std::io;

use serde_json::{Value, json};

use super::frontmatter::Stamp;
use crate::vault::Vault;

/// One append only history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: String,
    pub by: String,
    pub kind: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sidecar {
    pub generated: Option<Stamp>,
    pub verified: Vec<Stamp>,
    pub sources: Vec<Value>,
    pub status: Option<String>,
    pub stale_after: Option<String>,
    /// Append only: entries are never edited or removed.
    pub events: Vec<Event>,
}

/// Vault relative location of the sidecar of `note_path`.
pub fn sidecar_rel(note_path: &str) -> String {
    format!(".glyphdex/okf/{note_path}.json")
}

fn stamp_json(s: &Stamp) -> Value {
    match &s.at {
        Some(at) => json!({"by": s.by, "at": at}),
        None => json!({"by": s.by}),
    }
}

fn stamp_from(v: &Value) -> Option<Stamp> {
    Some(Stamp {
        by: v.get("by")?.as_str()?.to_string(),
        at: v.get("at").and_then(Value::as_str).map(str::to_string),
    })
}

impl Sidecar {
    /// Loads the sidecar of `note_path`; a missing file is an empty sidecar.
    /// Malformed JSON is an error (never silently discarded, the next save
    /// would overwrite the history).
    pub fn load(dex: &Vault, note_path: &str) -> io::Result<Sidecar> {
        let text = match dex.read(&sidecar_rel(note_path)) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Sidecar::default()),
            Err(e) => return Err(e),
        };
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let list = |k: &str| {
            v.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Ok(Sidecar {
            generated: v.get("generated").and_then(stamp_from),
            verified: list("verified").iter().filter_map(stamp_from).collect(),
            sources: list("sources"),
            status: s("status"),
            stale_after: s("stale_after"),
            events: list("events")
                .iter()
                .filter_map(|e| {
                    let f = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
                    Some(Event {
                        at: f("at")?,
                        by: f("by")?,
                        kind: f("kind")?,
                        summary: f("summary").unwrap_or_default(),
                    })
                })
                .collect(),
        })
    }

    /// Atomic write (temp file, fsync, rename). Never touches the note.
    pub fn save(&self, dex: &Vault, note_path: &str) -> io::Result<()> {
        let mut obj = serde_json::Map::new();
        if let Some(g) = &self.generated {
            obj.insert("generated".into(), stamp_json(g));
        }
        obj.insert(
            "verified".into(),
            Value::Array(self.verified.iter().map(stamp_json).collect()),
        );
        obj.insert("sources".into(), Value::Array(self.sources.clone()));
        if let Some(s) = &self.status {
            obj.insert("status".into(), json!(s));
        }
        if let Some(s) = &self.stale_after {
            obj.insert("stale_after".into(), json!(s));
        }
        let events: Vec<Value> = self
            .events
            .iter()
            .map(|e| json!({"at": e.at, "by": e.by, "kind": e.kind, "summary": e.summary}))
            .collect();
        obj.insert("events".into(), Value::Array(events));
        let text = serde_json::to_string_pretty(&Value::Object(obj))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        dex.write_atomic(&sidecar_rel(note_path), &format!("{text}\n"))
    }

    /// Appends an event (in memory; call [`Sidecar::save`] to persist).
    pub fn record_event(&mut self, at: &str, by: &str, kind: &str, summary: &str) {
        self.events.push(Event {
            at: at.into(),
            by: by.into(),
            kind: kind.into(),
            summary: summary.into(),
        });
    }

    /// Adds a verification and logs it. An earlier entry by the same actor is
    /// replaced (latest `at` per verifier).
    pub fn set_verified(&mut self, by: &str, at: &str) {
        self.verified.retain(|s| s.by != by);
        self.verified.push(Stamp {
            by: by.into(),
            at: Some(at.into()),
        });
        self.record_event(at, by, "verified", "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn missing_sidecar_is_empty_and_round_trips_without_touching_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        v.write_atomic("Area/Plan.md", "# Plan\n").unwrap();
        assert_eq!(
            Sidecar::load(&v, "Area/Plan.md").unwrap(),
            Sidecar::default()
        );

        let mut sc = Sidecar {
            generated: Some(Stamp {
                by: "kiro/1".into(),
                at: Some("2026-11-17T14:00:00+01:00".into()),
            }),
            status: Some("draft".into()),
            ..Sidecar::default()
        };
        sc.sources
            .push(json!({"id": "s1", "resource": "/Area/Plan.md"}));
        sc.record_event(
            "2026-11-17T14:00:00+01:00",
            "kiro/1",
            "append",
            "added a section",
        );
        sc.set_verified("human:ana", "2026-11-18T09:00:00+01:00");
        sc.set_verified("human:ana", "2026-11-19T09:00:00+01:00");
        sc.save(&v, "Area/Plan.md").unwrap();

        assert!(dir.path().join(".glyphdex/okf/Area/Plan.md.json").is_file());
        assert_eq!(v.read("Area/Plan.md").unwrap(), "# Plan\n");
        let back = Sidecar::load(&v, "Area/Plan.md").unwrap();
        assert_eq!(back, sc);
        assert_eq!(back.verified.len(), 1, "same verifier replaced");
        assert_eq!(back.events.len(), 3, "events are append only");
        assert!(v.scan().unwrap().iter().all(|f| !f.rel.starts_with('.')));
    }

    #[test]
    fn malformed_sidecar_is_an_error_and_escapes_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        v.write_atomic(".glyphdex/okf/a.md.json", "{nope").unwrap();
        assert!(Sidecar::load(&v, "a.md").is_err());
        assert!(Sidecar::default().save(&v, "../evil.md").is_err());
    }
}
