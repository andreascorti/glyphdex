mod suggest_common;

use std::fs;

use glyphdex_graph::accept::*;
use glyphdex_graph::mentions::{Mention, MentionOptions, find_unlinked_mentions};
use glyphdex_graph::proposals::*;
use suggest_common::vault;

fn mention(text: &str, needle: &str, title: &str) -> Mention {
    let start = text.find(needle).unwrap();
    Mention {
        source: "a.md".into(),
        target: format!("{title}.md"),
        evidence: String::new(),
        range: start..start + needle.len(),
        title: title.into(),
    }
}

#[test]
fn mention_exact_case_becomes_plain_link() {
    let t = "---\ntitle: x\n---\nWe use Cockpit daily.\r\nSecond line.";
    let out = accept_mention(t, &mention(t, "Cockpit", "Cockpit")).unwrap();
    assert_eq!(
        out,
        "---\ntitle: x\n---\nWe use [[Cockpit]] daily.\r\nSecond line."
    );
}

#[test]
fn mention_with_other_case_or_plural_keeps_the_written_form_as_alias() {
    let t = "the cockpits ship";
    assert_eq!(
        accept_mention(t, &mention(t, "cockpits", "Cockpit")).unwrap(),
        "the [[Cockpit|cockpits]] ship"
    );
    let t = "the COCKPIT ships";
    assert_eq!(
        accept_mention(t, &mention(t, "COCKPIT", "Cockpit")).unwrap(),
        "the [[Cockpit|COCKPIT]] ships"
    );
}

#[test]
fn mention_in_a_table_row_escapes_the_alias_bar() {
    let t = "| a | cockpit |\n";
    assert_eq!(
        accept_mention(t, &mention(t, "cockpit", "Cockpit")).unwrap(),
        "| a | [[Cockpit\\|cockpit]] |\n"
    );
}

#[test]
fn stale_mention_is_refused() {
    let t = "something else";
    let m = Mention {
        range: 0..4,
        ..mention("Cockpit", "Cockpit", "Cockpit")
    };
    assert!(matches!(accept_mention(t, &m), Err(AcceptError::Stale(_))));
    let m = Mention { range: 0..400, ..m };
    assert!(matches!(accept_mention(t, &m), Err(AcceptError::Stale(_))));
}

#[test]
fn mention_accept_changes_only_the_range() {
    let t = "ünï Cockpit çà 日本\nline 2\n";
    let m = mention(t, "Cockpit", "Cockpit");
    let out = accept_mention(t, &m).unwrap();
    assert_eq!(out.replace("[[Cockpit]]", "Cockpit"), t);
}

#[test]
fn related_creates_the_section_after_one_blank_line() {
    assert_eq!(
        accept_related("Body\n", "B", None),
        "Body\n\n## Related\n- [[B]]\n"
    );
    assert_eq!(
        accept_related("Body\n\n", "B", None),
        "Body\n\n## Related\n- [[B]]\n"
    );
    assert_eq!(
        accept_related("Body", "B", Some("why  so\nmuch")),
        "Body\n\n## Related\n- [[B]] why so much"
    );
    assert_eq!(accept_related("", "B", None), "## Related\n- [[B]]\n");
}

#[test]
fn related_crlf_is_kept() {
    assert_eq!(
        accept_related("Body\r\n- [ ] last task\r\n", "B", None),
        "Body\r\n- [ ] last task\r\n\r\n## Related\r\n- [[B]]\r\n"
    );
    assert_eq!(
        accept_related("Body\r\n\r\n## Related\r\n- [[A]]\r\n", "B", Some("r")),
        "Body\r\n\r\n## Related\r\n- [[A]]\r\n- [[B]] r\r\n"
    );
}

#[test]
fn related_appends_to_an_existing_section_before_the_next_one() {
    let t = "Intro\n\n## Related\n- [[A]]\n\n## Other\ntext\n";
    assert_eq!(
        accept_related(t, "B", None),
        "Intro\n\n## Related\n- [[A]]\n- [[B]]\n\n## Other\ntext\n"
    );
    let t = "## Related\n\n# Top\n";
    assert_eq!(
        accept_related(t, "B", None),
        "## Related\n- [[B]]\n\n# Top\n"
    );
}

#[test]
fn related_section_at_eof_without_final_newline() {
    assert_eq!(
        accept_related("x\n\n## Related\n- [[A]]", "B", None),
        "x\n\n## Related\n- [[A]]\n- [[B]]"
    );
    assert_eq!(
        accept_related("x\n\n## Related", "B", None),
        "x\n\n## Related\n- [[B]]"
    );
}

#[test]
fn related_is_idempotent_and_detects_existing_links() {
    let once = accept_related("Body\n", "B", Some("r"));
    assert_eq!(accept_related(&once, "B", Some("r")), once);
    assert_eq!(accept_related(&once, "b", None), once, "case insensitive");
    let t = "## Related\n- [[folder/B#h|alias]] x\n";
    assert_eq!(accept_related(t, "B", None), t);
    let t2 = "## Related\n- [[B.md]]\n";
    assert_eq!(accept_related(t2, "B", None), t2);
}

#[test]
fn related_ignores_headings_in_code_and_frontmatter() {
    let t = "---\nk: v\n---\n```\n## Related\n```\n";
    assert_eq!(
        accept_related(t, "B", None),
        format!("{t}\n## Related\n- [[B]]\n")
    );
}

#[test]
fn related_frontmatter_only_note_and_trailing_task() {
    assert_eq!(
        accept_related("---\nk: v\n---\n", "B", None),
        "---\nk: v\n---\n\n## Related\n- [[B]]\n"
    );
    assert_eq!(
        accept_related("- [x] done", "B", None),
        "- [x] done\n\n## Related\n- [[B]]"
    );
}

fn store_with(p: &Proposal, dir: &std::path::Path) -> ProposalStore {
    let s = ProposalStore::open(dir).unwrap();
    assert!(s.add(p).unwrap());
    s
}

fn link_proposal(v: &glyphdex_core::Vault) -> Proposal {
    let m = find_unlinked_mentions(v, &MentionOptions::default()).remove(0);
    validate(v, &ProposalDraft::from_mention(&m), &StoreView::default()).unwrap()
}

#[test]
fn apply_accept_rewrites_one_range_and_undo_restores() {
    let body = "---\ntitle: A\n---\nIntro.\r\nWe use cockpit daily. Other.\r\nTail";
    let (d, v) = vault(&[("a.md", body), ("Cockpit.md", "x"), ("z.md", "untouched\n")]);
    let p = link_proposal(&v);
    let s = store_with(&p, d.path());
    let before_z = fs::read(d.path().join("z.md")).unwrap();
    let AcceptOutcome::Applied {
        original,
        updated,
        status_saved,
    } = apply_accept(&v, &s, &p).unwrap()
    else {
        panic!("not applied");
    };
    assert!(status_saved);
    assert_eq!(original, body);
    assert_eq!(
        updated,
        "---\ntitle: A\n---\nIntro.\r\nWe use [[Cockpit|cockpit]] daily. Other.\r\nTail"
    );
    assert_eq!(fs::read_to_string(d.path().join("a.md")).unwrap(), updated);
    assert_eq!(fs::read(d.path().join("z.md")).unwrap(), before_z);
    assert_eq!(
        s.list(&Filter {
            status: Some(Status::Accepted),
            ..Default::default()
        })
        .unwrap()
        .len(),
        1
    );
    // Accepting again changes nothing (no longer pending).
    assert!(matches!(
        apply_accept(&v, &s, &p).unwrap(),
        AcceptOutcome::Stale(_)
    ));
    // Undo is a plain write of the original.
    v.write_atomic("a.md", &original).unwrap();
    assert_eq!(fs::read_to_string(d.path().join("a.md")).unwrap(), body);
}

#[test]
fn apply_accept_reports_stale_without_writing() {
    let (d, v) = vault(&[("a.md", "We use Cockpit daily.\n"), ("Cockpit.md", "x")]);
    let p = link_proposal(&v);
    let s = store_with(&p, d.path());
    fs::write(d.path().join("a.md"), "Edited, no mention any more.\n").unwrap();
    let AcceptOutcome::Stale(_) = apply_accept(&v, &s, &p).unwrap() else {
        panic!()
    };
    assert_eq!(
        fs::read_to_string(d.path().join("a.md")).unwrap(),
        "Edited, no mention any more.\n"
    );
    assert_eq!(
        s.list(&Filter::default()).unwrap()[0].status,
        Status::Pending
    );
    // Target gone is stale too.
    fs::write(d.path().join("a.md"), "We use Cockpit daily.\n").unwrap();
    fs::remove_file(d.path().join("Cockpit.md")).unwrap();
    assert!(matches!(
        apply_accept(&v, &s, &p).unwrap(),
        AcceptOutcome::Stale(_)
    ));
}

#[test]
fn apply_accept_related_and_idempotence() {
    let (d, v) = vault(&[("a.md", "Talks about design tokens.\n"), ("B.md", "x")]);
    let mut draft = ProposalDraft {
        kind: Kind::Related,
        source: "a.md".into(),
        target: "B.md".into(),
        evidence: "Talks about design tokens.".into(),
        confidence: 0.7,
        origin: Origin::Agent {
            agent: "kiro".into(),
            model: "m".into(),
        },
        reason: Some("shared tokens topic".into()),
    };
    let p = validate(&v, &draft, &StoreView::default()).unwrap();
    let s = store_with(&p, d.path());
    apply_accept(&v, &s, &p).unwrap();
    assert_eq!(
        fs::read_to_string(d.path().join("a.md")).unwrap(),
        "Talks about design tokens.\n\n## Related\n- [[B]] shared tokens topic\n"
    );
    // A second proposal for the same link (fresh id via kind) leaves the file alone.
    draft.kind = Kind::Link;
    assert!(
        validate(&v, &draft, &StoreView::default()).is_err(),
        "already linked is rejected up front"
    );
    let bytes = fs::read(d.path().join("a.md")).unwrap();
    let mut again = p.clone();
    again.status = Status::Pending;
    assert!(matches!(
        apply_accept(&v, &s, &again).unwrap(),
        AcceptOutcome::NoChange
    ));
    assert_eq!(fs::read(d.path().join("a.md")).unwrap(), bytes);
}

#[test]
fn unsupported_kinds_are_errors() {
    let (d, v) = vault(&[("a.md", "Nevio is here.\n")]);
    let draft = ProposalDraft {
        kind: Kind::Entity,
        source: "a.md".into(),
        target: "Nevio".into(),
        evidence: "Nevio is here.".into(),
        confidence: 0.9,
        origin: Origin::Computed,
        reason: None,
    };
    let p = validate(&v, &draft, &StoreView::default()).unwrap();
    let s = store_with(&p, d.path());
    assert!(matches!(
        apply_accept(&v, &s, &p),
        Err(AcceptError::Unsupported(Kind::Entity))
    ));
}
