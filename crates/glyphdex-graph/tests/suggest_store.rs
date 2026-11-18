mod suggest_common;

use std::fs;

use glyphdex_graph::proposals::*;
use suggest_common::vault;

fn draft(kind: Kind, source: &str, target: &str, evidence: &str) -> ProposalDraft {
    ProposalDraft {
        kind,
        source: source.into(),
        target: target.into(),
        evidence: evidence.into(),
        confidence: 0.8,
        origin: Origin::Agent {
            agent: "a".into(),
            model: "m".into(),
        },
        reason: None,
    }
}

fn prop(id_target: &str, conf: f32) -> Proposal {
    Proposal {
        id: proposal_id(Kind::Link, "a.md", id_target),
        kind: Kind::Link,
        source: "a.md".into(),
        target: id_target.into(),
        evidence: "e".into(),
        confidence: conf,
        origin: Origin::Computed,
        created_at: "2026-11-17T10:00:00Z".into(),
        status: Status::Pending,
        reason: None,
    }
}

#[test]
fn id_is_stable() {
    assert_eq!(
        proposal_id(Kind::Link, "a.md", "b.md"),
        proposal_id(Kind::Link, "a.md", "b.md")
    );
    assert_ne!(
        proposal_id(Kind::Link, "a.md", "b.md"),
        proposal_id(Kind::Related, "a.md", "b.md")
    );
    assert_eq!(proposal_id(Kind::Link, "a.md", "b.md").len(), 16);
}

#[test]
fn round_trip_status_and_filters() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    let (p1, p2, low) = (prop("b.md", 0.9), prop("c.md", 0.7), prop("d.md", 0.1));
    assert!(s.add(&p1).unwrap() && s.add(&p2).unwrap() && s.add(&low).unwrap());
    assert!(!s.add(&p1).unwrap(), "duplicate id is not added twice");
    let l = s.list(&Filter::default()).unwrap();
    assert_eq!(
        l,
        vec![p1.clone(), p2.clone()],
        "best first, low confidence hidden"
    );
    let all = s
        .list(&Filter {
            include_low_confidence: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(all.len(), 3);
    assert!(s.set_status(&p1.id, Status::Accepted, None).unwrap());
    assert!(!s.set_status("nope", Status::Accepted, None).unwrap());
    let acc = s
        .list(&Filter {
            status: Some(Status::Accepted),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(acc.len(), 1);
    assert_eq!(acc[0].id, p1.id);
    // A fresh store sees the same state.
    let s2 = ProposalStore::open(dir.path()).unwrap();
    assert_eq!(s2.list(&Filter::default()).unwrap().len(), 2);
    assert!(dir.path().join(".glyphdex/graph/proposals.jsonl").exists());
}

#[test]
fn reject_is_remembered_and_blocks_re_adding() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    let p = prop("b.md", 0.9);
    s.add(&p).unwrap();
    assert!(!s.is_rejected("a.md", "b.md").unwrap());
    s.set_status(&p.id, Status::Rejected, Some("wrong".into()))
        .unwrap();
    assert!(s.is_rejected("a.md", "b.md").unwrap());
    assert!(!s.add(&p).unwrap());
    let got = s
        .list(&Filter {
            status: Some(Status::Rejected),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(got[0].reason.as_deref(), Some("wrong"));
}

#[test]
fn malformed_lines_are_skipped_counted_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    s.add(&prop("b.md", 0.9)).unwrap();
    let path = dir.path().join(".glyphdex/graph/proposals.jsonl");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("{not json\n{\"id\":\"x\"}\n{\"truncated");
    fs::write(&path, text).unwrap();
    let loaded = s.load().unwrap();
    assert_eq!(loaded.proposals.len(), 1);
    assert_eq!(loaded.malformed, 3);
    // The next add repairs the missing newline and loses nothing.
    assert!(s.add(&prop("c.md", 0.9)).unwrap());
    assert_eq!(s.load().unwrap().proposals.len(), 2);
    s.compact().unwrap();
    let after = fs::read_to_string(&path).unwrap();
    assert!(
        after.contains("{not json") && after.contains("{\"truncated"),
        "history is kept"
    );
    assert_eq!(s.load().unwrap().proposals.len(), 2);
}

#[test]
fn compaction_keeps_one_line_per_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    let p = prop("b.md", 0.9);
    s.add(&p).unwrap();
    s.set_status(&p.id, Status::Accepted, None).unwrap();
    s.set_status(&p.id, Status::Rejected, None).unwrap();
    let path = dir.path().join(".glyphdex/graph/proposals.jsonl");
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 3);
    s.compact().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
    assert_eq!(s.load().unwrap().proposals[0].status, Status::Rejected);
    assert!(s.is_rejected("a.md", "b.md").unwrap());
}

#[test]
fn two_stores_adding_concurrently_lose_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let root = root.clone();
            std::thread::spawn(move || {
                let s = ProposalStore::open(&root).unwrap();
                for i in 0..25 {
                    assert!(s.add(&prop(&format!("t{t}-{i}.md"), 0.9)).unwrap());
                    if i % 10 == 0 {
                        s.compact().unwrap();
                    }
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let s = ProposalStore::open(&root).unwrap();
    let loaded = s.load().unwrap();
    assert_eq!(loaded.proposals.len(), 100);
    assert_eq!(loaded.malformed, 0);
}

#[test]
fn add_many_matches_add_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    assert!(s.add(&prop("old.md", 0.9)).unwrap());
    s.set_status(
        &proposal_id(Kind::Link, "a.md", "rej.md"),
        Status::Rejected,
        None,
    )
    .unwrap();
    // Reject a pair that was never added: it must still be remembered.
    assert!(s.add(&prop("rej.md", 0.9)).unwrap());
    s.set_status(
        &proposal_id(Kind::Link, "a.md", "rej.md"),
        Status::Rejected,
        None,
    )
    .unwrap();
    let batch = vec![
        prop("old.md", 0.9),
        prop("new1.md", 0.9),
        prop("new1.md", 0.9),
        prop("rej.md", 0.9),
        prop("new2.md", 0.9),
    ];
    let flags = s.add_many(&batch).unwrap();
    assert_eq!(flags, vec![false, true, false, false, true]);
    assert!(s.add_many(&[]).unwrap().is_empty());
    let loaded = s.load().unwrap();
    assert_eq!(loaded.malformed, 0);
    let pending = loaded
        .proposals
        .iter()
        .filter(|p| p.status == Status::Pending)
        .count();
    assert_eq!(pending, 3, "old, new1 and new2");
    // A second identical batch adds nothing.
    assert_eq!(s.add_many(&batch).unwrap(), vec![false; 5]);
}

#[test]
fn set_status_many_rejects_in_one_pass_and_remembers_the_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let s = ProposalStore::open(dir.path()).unwrap();
    for t in ["a1.md", "a2.md", "a3.md"] {
        assert!(s.add(&prop(t, 0.5)).unwrap());
    }
    let ids: Vec<String> = ["a1.md", "a3.md", "nope.md"]
        .iter()
        .map(|t| proposal_id(Kind::Link, "a.md", t))
        .collect();
    assert_eq!(s.set_status_many(&ids, Status::Rejected, None).unwrap(), 2);
    assert!(s.is_rejected("a.md", "a1.md").unwrap());
    assert!(s.is_rejected("a.md", "a3.md").unwrap());
    assert!(!s.is_rejected("a.md", "a2.md").unwrap());
    let pending = s
        .list(&Filter {
            status: Some(Status::Pending),
            include_low_confidence: true,
            ..Filter::default()
        })
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(s.load().unwrap().malformed, 0);
    // A rejected pair is not proposed again.
    assert!(!s.add(&prop("a1.md", 0.5)).unwrap());
    assert_eq!(s.set_status_many(&[], Status::Rejected, None).unwrap(), 0);
}

fn setup() -> (tempfile::TempDir, glyphdex_core::Vault) {
    vault(&[
        (
            "a.md",
            "We rely on Cockpit for the\n  release   train. Nothing else.\n",
        ),
        ("Cockpit.md", "x"),
        ("sub/Other.md", "x"),
        ("linked.md", "See [[Cockpit]] for the release train.\n"),
    ])
}

#[test]
fn validate_accepts_a_good_draft_and_normalises() {
    let (_d, v) = setup();
    let mut d = draft(
        Kind::Link,
        "a.md",
        "cockpit",
        "rely on Cockpit for the release train.",
    );
    d.confidence = 7.0;
    let p = validate(&v, &d, &StoreView::default()).unwrap();
    assert_eq!(p.target, "Cockpit.md");
    assert_eq!(p.confidence, 1.0);
    assert_eq!(p.status, Status::Pending);
    assert_eq!(p.id, proposal_id(Kind::Link, "a.md", "Cockpit.md"));
    d.confidence = -2.0;
    assert_eq!(
        validate(&v, &d, &StoreView::default()).unwrap().confidence,
        0.0
    );
    d.confidence = f32::NAN;
    assert_eq!(
        validate(&v, &d, &StoreView::default()).unwrap().confidence,
        0.0
    );
}

#[test]
fn validate_every_rejection() {
    let (_d, v) = setup();
    let ok = draft(Kind::Link, "a.md", "Cockpit.md", "We rely on Cockpit");
    let view = StoreView::default();
    let check = |d: ProposalDraft| validate(&v, &d, &view).unwrap_err();

    let mut d = ok.clone();
    d.source = "missing.md".into();
    assert!(matches!(check(d), Rejection::SourceMissing(_)));
    let mut d = ok.clone();
    d.evidence = "  ".into();
    assert_eq!(check(d), Rejection::EvidenceEmpty);
    let mut d = ok.clone();
    d.evidence = "We rely on Nevio".into();
    assert_eq!(check(d), Rejection::EvidenceNotInSource);
    let mut d = ok.clone();
    d.target = "Ghost.md".into();
    assert!(matches!(check(d), Rejection::TargetMissing(_)));
    let mut d = ok.clone();
    d.target = "a.md".into();
    assert_eq!(check(d), Rejection::SelfLink);
    let mut d = ok.clone();
    d.source = "linked.md".into();
    d.evidence = "See [[Cockpit]]".into();
    assert_eq!(check(d), Rejection::AlreadyLinked);
    let mut d = draft(Kind::Entity, "a.md", "  ", "We rely on Cockpit");
    assert_eq!(check(d.clone()), Rejection::EntityNameEmpty);
    d.target = "Cockpit".into();
    assert!(matches!(check(d.clone()), Rejection::EntityHasNote(_)));
    d.target = "Nevio".into();
    assert_eq!(validate(&v, &d, &view).unwrap().target, "Nevio");
    let d = draft(Kind::Tag, "a.md", "two words", "We rely on Cockpit");
    assert!(matches!(check(d), Rejection::TagInvalid(_)));

    let p = validate(&v, &ok, &view).unwrap();
    let dup = StoreView {
        proposals: vec![p.clone()],
        ..Default::default()
    };
    assert_eq!(
        validate(&v, &ok, &dup).unwrap_err(),
        Rejection::Duplicate(p.id.clone())
    );
    let mut rej = p.clone();
    rej.status = Status::Rejected;
    let was = StoreView {
        proposals: vec![rej],
        ..Default::default()
    };
    assert_eq!(
        validate(&v, &ok, &was).unwrap_err(),
        Rejection::PreviouslyRejected
    );
    let pair = StoreView {
        rejected: [("a.md".to_string(), "Cockpit.md".to_string())].into(),
        ..Default::default()
    };
    assert_eq!(
        validate(&v, &ok, &pair).unwrap_err(),
        Rejection::PreviouslyRejected
    );
}

#[test]
fn rejection_messages_tell_the_agent_what_to_do() {
    for r in [
        Rejection::SourceMissing("x".into()),
        Rejection::EvidenceEmpty,
        Rejection::EvidenceNotInSource,
        Rejection::TargetMissing("x".into()),
        Rejection::EntityNameEmpty,
        Rejection::TagInvalid("x".into()),
        Rejection::PreviouslyRejected,
    ] {
        assert!(r.to_string().len() > 30, "{r}");
    }
    assert_eq!(CONFIDENCE_FLOOR, 0.4);
}
