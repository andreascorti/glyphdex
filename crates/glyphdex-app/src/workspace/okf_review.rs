//! "Needs review": which notes a person should look at, and the trust badge
//! of the open note. Pure and UI free so it is tested as a table and can run
//! off the main thread.
//!
//! A note needs review when, from its own frontmatter or its sidecar (the
//! note's own value wins, as in `okf::concept_for`):
//! - `status` is `draft`; or
//! - `stale_after` has passed; or
//! - an agent generated it and nobody verified it (`generated.by` is neither
//!   `human:` nor `process:`, and `verified` is empty).
//!
//! A person's verification only covers the version they read: when an agent
//! edits the note afterwards (`generated.at` later than the verification),
//! the note is unreviewed again and "Verify" is offered again. A current
//! human verification also clears `draft`: the person has reviewed it.

use chrono::{DateTime, FixedOffset};
use glyphdex_core::okf::trust::effective_status;
use glyphdex_core::okf::{OkfFrontmatter, Sidecar, TrustTier, is_stale, trust_tier};
use glyphdex_core::vault::NoteFile;
use glyphdex_core::{Note, Vault};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Draft,
    Stale,
    Unverified,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Reason::Draft => "draft",
            Reason::Stale => "stale",
            Reason::Unverified => "unverified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRow {
    /// Vault relative path.
    pub rel: String,
    pub reasons: Vec<Reason>,
    /// Who generated it (or last touched it, per the sidecar).
    pub actor: Option<String>,
    /// When, ISO 8601: generation, else the last sidecar event, else `stale_after`.
    pub date: Option<String>,
}

/// The note's OKF frontmatter with the sidecar filling what the note lacks.
fn merged(text: &str, sidecar: Option<&Sidecar>) -> OkfFrontmatter {
    let note = Note::parse(text);
    let mut fm = note
        .frontmatter
        .as_ref()
        .filter(|f| f.valid)
        .and_then(|f| OkfFrontmatter::from_yaml(&text[f.yaml.clone()]))
        .unwrap_or_default();
    if let Some(sc) = sidecar {
        if fm.generated.is_none() {
            fm.generated = sc.generated.clone();
        }
        if fm.verified.is_empty() {
            fm.verified = sc.verified.clone();
        }
        if fm.status.is_none() {
            fm.status = sc.status.clone();
        }
        if fm.stale_after.is_none() {
            fm.stale_after = sc.stale_after.clone();
        }
    }
    fm
}

fn is_agent(by: &str) -> bool {
    !by.starts_with("human:") && !by.starts_with("process:")
}

fn instant(s: Option<&str>) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s?).ok()
}

/// An agent wrote the note.
fn agent_generated(fm: &OkfFrontmatter) -> bool {
    fm.generated.as_ref().is_some_and(|g| is_agent(&g.by))
}

/// A person verified the note at or after the agent's last edit. Without a
/// generation date, or an undated verification (written by hand), we cannot
/// tell the order, so it counts.
fn human_verified_current(fm: &OkfFrontmatter) -> bool {
    let generated = instant(fm.generated.as_ref().and_then(|g| g.at.as_deref()));
    fm.verified
        .iter()
        .filter(|v| v.by.starts_with("human:"))
        .any(|v| match (generated, instant(v.at.as_deref())) {
            (None, _) => true,
            (Some(g), Some(at)) => at >= g,
            (Some(_), None) => true,
        })
}

/// The row for a note that needs review, `None` when it does not.
pub fn classify(
    rel: &str,
    text: &str,
    sidecar: Option<&Sidecar>,
    now: DateTime<FixedOffset>,
) -> Option<ReviewRow> {
    let fm = merged(text, sidecar);
    let mut reasons = Vec::new();
    let reviewed = human_verified_current(&fm);
    if effective_status(&fm) == "draft" && !reviewed {
        reasons.push(Reason::Draft);
    }
    if is_stale(&fm, now) {
        reasons.push(Reason::Stale);
    }
    if agent_generated(&fm) && !reviewed && (fm.verified.is_empty() || has_human(&fm)) {
        reasons.push(Reason::Unverified);
    }
    if reasons.is_empty() {
        return None;
    }
    let last_event = sidecar.and_then(|s| s.events.last());
    let actor = fm
        .generated
        .as_ref()
        .map(|g| g.by.clone())
        .or_else(|| last_event.map(|e| e.by.clone()));
    let date = fm
        .generated
        .as_ref()
        .and_then(|g| g.at.clone())
        .or_else(|| last_event.map(|e| e.at.clone()))
        .or(fm.stale_after.clone());
    Some(ReviewRow {
        rel: rel.to_string(),
        reasons,
        actor,
        date,
    })
}

/// Reads every note and its sidecar and lists the ones that need review,
/// newest first. Blocking: call it from a background task.
pub fn scan(vault: &Vault, files: &[NoteFile], now: DateTime<FixedOffset>) -> Vec<ReviewRow> {
    let mut rows: Vec<ReviewRow> = files
        .iter()
        .filter_map(|f| {
            let text = vault.read(&f.rel).ok()?;
            // A malformed sidecar is ignored here: the note still counts.
            let sc = Sidecar::load(vault, &f.rel).ok();
            classify(&f.rel, &text, sc.as_ref(), now)
        })
        .collect();
    rows.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.rel.cmp(&b.rel)));
    rows
}

/// Whether the note is one an agent generated and no person has verified yet.
/// Only these offer "Verify": notes written by hand or already in the dex are
/// the user's own, so there is nothing to confirm.
pub fn can_verify(text: &str, sidecar: Option<&Sidecar>) -> bool {
    let fm = merged(text, sidecar);
    agent_generated(&fm) && !human_verified_current(&fm)
}

fn has_human(fm: &OkfFrontmatter) -> bool {
    fm.verified.iter().any(|v| v.by.starts_with("human:"))
}

/// The trust badge of a note: only when it has trust frontmatter (`generated`
/// or `verified`) or a sidecar with content; plain human notes have none.
pub fn badge(text: &str, sidecar: Option<&Sidecar>) -> Option<TrustTier> {
    let fm = merged(text, sidecar);
    let has_sidecar = sidecar.is_some_and(|s| *s != Sidecar::default());
    (fm.generated.is_some() || !fm.verified.is_empty() || has_sidecar).then(|| {
        // Reviewed by a person, then changed by an agent: not reviewed now.
        if agent_generated(&fm) && has_human(&fm) && !human_verified_current(&fm) {
            TrustTier::Unverified
        } else {
            trust_tier(&fm)
        }
    })
}

pub fn badge_label(t: TrustTier) -> &'static str {
    match t {
        TrustTier::Unverified => "Unverified",
        TrustTier::MachineConfirmed => "Machine confirmed",
        TrustTier::HumanReviewed => "Human reviewed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_core::okf::Stamp;

    fn now() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-17T12:00:00+01:00").unwrap()
    }

    fn why(text: &str, sc: Option<&Sidecar>) -> Vec<&'static str> {
        classify("n.md", text, sc, now())
            .map(|r| r.reasons.iter().map(|r| r.label()).collect())
            .unwrap_or_default()
    }

    fn sidecar(f: impl FnOnce(&mut Sidecar)) -> Sidecar {
        let mut s = Sidecar::default();
        f(&mut s);
        s
    }

    #[test]
    fn classification_table() {
        let agent = "generated: {by: kiro/1, at: 2026-11-01T10:00:00Z}\n";
        let human_ok = "verified: [{by: human:ana, at: 2026-11-02T10:00:00Z}]\n";
        let cases: Vec<(&str, String, Vec<&str>)> = vec![
            ("plain note", "# Plain\n".into(), vec![]),
            (
                "plain frontmatter",
                "---\ntags: [a]\n---\nb\n".into(),
                vec![],
            ),
            (
                "explicit stable",
                "---\ntype: Note\nstatus: stable\n---\n".into(),
                vec![],
            ),
            (
                "draft",
                "---\ntype: Note\nstatus: draft\n---\n".into(),
                vec!["draft"],
            ),
            (
                "stale",
                "---\ntype: Note\nstale_after: 2026-11-17T10:00:00Z\n---\n".into(),
                vec!["stale"],
            ),
            (
                "not yet stale",
                "---\ntype: Note\nstale_after: 2026-12-01T00:00:00Z\n---\n".into(),
                vec![],
            ),
            (
                "agent note, unverified",
                format!("---\ntype: Note\n{agent}---\n"),
                vec!["unverified"],
            ),
            (
                "agent draft",
                format!("---\ntype: Note\n{agent}status: draft\n---\n"),
                vec!["draft", "unverified"],
            ),
            (
                "agent note verified by a human",
                format!("---\ntype: Note\n{agent}{human_ok}---\n"),
                vec![],
            ),
            (
                "agent note confirmed by a process is still verified",
                format!(
                    "---\ntype: Note\n{agent}verified: [{{by: process:nightly, at: 2026-11-02T10:00:00Z}}]\n---\n"
                ),
                vec![],
            ),
            (
                "human generated, no verification",
                "---\ntype: Note\ngenerated: {by: human:ana, at: 2026-11-01T10:00:00Z}\n---\n"
                    .into(),
                vec![],
            ),
            (
                "process generated, no verification",
                "---\ntype: Note\ngenerated: {by: process:import, at: 2026-11-01T10:00:00Z}\n---\n"
                    .into(),
                vec![],
            ),
            (
                "verified draft that went stale",
                format!(
                    "---\ntype: Note\nstatus: draft\nstale_after: 2026-01-01T00:00:00Z\n{human_ok}---\n"
                ),
                vec!["stale"],
            ),
        ];
        for (name, text, want) in cases {
            assert_eq!(why(&text, None), want, "{name}");
        }
    }

    #[test]
    fn the_sidecar_fills_what_the_note_lacks_and_the_note_wins_otherwise() {
        let sc = sidecar(|s| {
            s.generated = Some(Stamp {
                by: "kiro/1".into(),
                at: Some("2026-11-03T08:00:00Z".into()),
            });
            s.status = Some("draft".into());
        });
        let r = classify("n.md", "# Human note\n", Some(&sc), now()).unwrap();
        assert_eq!(r.reasons, [Reason::Draft, Reason::Unverified]);
        assert_eq!(r.actor.as_deref(), Some("kiro/1"));
        assert_eq!(r.date.as_deref(), Some("2026-11-03T08:00:00Z"));

        // A human verification in the sidecar: reviewed, draft included.
        let mut ok = sc.clone();
        ok.verified.push(Stamp {
            by: "human:ana".into(),
            at: None,
        });
        assert!(why("# x\n", Some(&ok)).is_empty());
        // The note's own status wins over the sidecar's.
        assert_eq!(
            why("---\nstatus: stable\n---\n", Some(&ok)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn an_agent_edit_after_a_review_needs_review_again() {
        let note = |gen_at: &str, ver_at: &str| {
            format!(
                "---\ntype: Note\ngenerated: {{by: kiro/1, at: {gen_at}}}\nstatus: draft\nverified:\n- by: human:ana\n  at: {ver_at}\n---\n# x\n"
            )
        };
        // Reviewed after the agent wrote it: nothing to do, draft included.
        let ok = note("2026-11-19T09:00:00+01:00", "2026-11-19T11:05:17+01:00");
        assert!(why(&ok, None).is_empty());
        assert!(!can_verify(&ok, None));
        assert_eq!(badge(&ok, None), Some(TrustTier::HumanReviewed));
        // The agent edited it after the review: review it again.
        let changed = note("2026-11-19T14:05:49+01:00", "2026-11-19T11:05:17+01:00");
        assert_eq!(why(&changed, None), ["draft", "unverified"]);
        assert!(can_verify(&changed, None), "Verify is offered again");
        assert_eq!(badge(&changed, None), Some(TrustTier::Unverified));
        // Offsets are compared as instants, not as text.
        let tz = note("2026-11-19T14:00:00+01:00", "2026-11-19T13:30:00Z");
        assert!(!can_verify(&tz, None), "13:30Z is after 14:00+01:00");
    }

    #[test]
    fn a_sidecar_with_only_events_names_the_last_actor_and_date() {
        let sc = sidecar(|s| {
            s.status = Some("draft".into());
            s.record_event(
                "2026-11-05T09:00:00Z",
                "kiro/2",
                "append",
                "added a section",
            );
        });
        let r = classify("n.md", "# x\n", Some(&sc), now()).unwrap();
        assert_eq!(r.actor.as_deref(), Some("kiro/2"));
        assert_eq!(r.date.as_deref(), Some("2026-11-05T09:00:00Z"));
    }

    #[test]
    fn badge_only_for_notes_with_trust_data() {
        assert_eq!(badge("# plain\n", None), None);
        assert_eq!(badge("---\nstatus: draft\n---\n", None), None);
        assert_eq!(badge("# plain\n", Some(&Sidecar::default())), None);
        assert_eq!(
            badge("---\ntype: Note\ngenerated: {by: kiro/1}\n---\n", None),
            Some(TrustTier::Unverified)
        );
        assert_eq!(
            badge(
                "---\ngenerated: {by: kiro/1}\nverified: [{by: human:ana}]\n---\n",
                None
            ),
            Some(TrustTier::HumanReviewed)
        );
        let sc = sidecar(|s| {
            s.verified.push(Stamp {
                by: "process:x".into(),
                at: None,
            })
        });
        assert_eq!(badge("# p\n", Some(&sc)), Some(TrustTier::MachineConfirmed));
    }

    #[test]
    fn scan_reads_notes_and_sidecars_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        v.write_atomic("A/old.md", "---\ntype: Note\nstatus: draft\ngenerated: {by: kiro/1, at: 2026-10-01T00:00:00Z}\n---\n").unwrap();
        v.write_atomic(
            "B/new.md",
            "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T00:00:00Z}\n---\n",
        )
        .unwrap();
        v.write_atomic("C/side.md", "# side\n").unwrap();
        v.write_atomic("D/fine.md", "# fine\n").unwrap();
        v.write_atomic(
            ".glyphdex/okf/C/side.md.json",
            r#"{"status":"draft","generated":{"by":"kiro/2","at":"2026-11-12T00:00:00Z"}}"#,
        )
        .unwrap();
        v.write_atomic("E/broken.md", "# b\n").unwrap();
        v.write_atomic(".glyphdex/okf/E/broken.md.json", "{nope")
            .unwrap();
        let files = v.scan().unwrap();
        let rows = scan(&v, &files, now());
        let order: Vec<&str> = rows.iter().map(|r| r.rel.as_str()).collect();
        assert_eq!(order, ["C/side.md", "B/new.md", "A/old.md"]);
        assert_eq!(rows[2].reasons, [Reason::Draft, Reason::Unverified]);
    }

    /// Set `GLYPHDEX_DEX_COPY` to a copy of a real dex to scan it (read only).
    #[test]
    fn scanning_a_real_dex_copy_works_and_is_fast() {
        let Some(root) = std::env::var_os("GLYPHDEX_DEX_COPY") else {
            return;
        };
        let v = Vault::open(root).unwrap();
        let files = v.scan().unwrap();
        let t = std::time::Instant::now();
        let rows = scan(&v, &files, now());
        eprintln!(
            "{} notes scanned, {} need review, {:?}",
            files.len(),
            rows.len(),
            t.elapsed()
        );
        assert!(rows.len() <= files.len());
    }
}
