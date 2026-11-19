//! UI tests for the OKF verify command, the Needs review view, the trust
//! badge and the Knowledge settings. They run inside `ui_tests` and use its
//! helpers (`setup`, `with_ws`, `open_editor`, ...).
use super::*;
use glyphdex_core::config::OkfTypeRule;
use glyphdex_core::okf::{Sidecar, TrustTier};

const OKF_NOTE: &str = "---\ntype: Note\ngenerated: {by: kiro-crew/test, at: 2026-11-10T09:00:00+01:00}\nzeta: keep\n---\n# Title\n\nbody\n";

fn set_input(
    cx: &mut TestAppContext,
    f: &Fixture,
    pick: fn(&Workspace) -> Entity<InputState>,
    v: &str,
) {
    with_ws(cx, f, |ws, window, cx| {
        let input = pick(ws);
        input.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
    });
}

fn run_palette(cx: &mut TestAppContext, f: &Fixture, query: &str) {
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, query);
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
}

fn verified_count(text: &str) -> usize {
    text.matches("by: human:ana").count()
}

#[gpui_kit::test]
fn settings_edit_the_human_id_and_the_type_rules(cx: &mut TestAppContext) {
    let f = setup(cx, "okfset", &[("n.md", "x\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.open_settings(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Settings);
        assert_eq!(ws.config.okf_human_id, None, "unset by default");
        assert!(ws.config.okf_actor().starts_with("human:"));
        assert!(ws.config_path.is_none(), "tests never write real settings");
    });

    // The human id is stored when confirmed.
    set_input(cx, &f, |ws| ws.okf.human.clone(), " ana ");
    with_ws(cx, &f, |ws, _, cx| ws.commit_okf_settings(cx));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.config.okf_actor(), "human:ana")
    });

    // Add two rules; a half filled row is kept on screen but not stored.
    with_ws(cx, &f, |ws, window, cx| {
        ws.add_okf_rule(window, cx);
        ws.add_okf_rule(window, cx);
        assert_eq!(ws.okf.rules.len(), 2);
        ws.commit_okf_settings(cx);
        assert!(
            ws.config.okf_type_rules.is_empty(),
            "empty rows are not rules"
        );
        let (a, b) = (ws.okf.rules[0].folder.clone(), ws.okf.rules[0].ty.clone());
        a.update(cx, |s, cx| s.set_value("Meetings/".to_string(), window, cx));
        b.update(cx, |s, cx| s.set_value("Meeting".to_string(), window, cx));
        let c = ws.okf.rules[1].folder.clone();
        c.update(cx, |s, cx| s.set_value("Half".to_string(), window, cx));
        ws.commit_okf_settings(cx);
        assert_eq!(
            ws.config.okf_type_rules,
            [OkfTypeRule {
                folder: "Meetings".into(),
                type_: "Meeting".into()
            }]
        );
        assert_eq!(
            ws.config.okf_type_rules().type_for("Meetings/x.md"),
            Some("Meeting")
        );
    });
    draw(cx, &f);

    // Edit a rule, then remove it.
    with_ws(cx, &f, |ws, window, cx| {
        let b = ws.okf.rules[0].ty.clone();
        b.update(cx, |s, cx| {
            s.set_value("Notes of a meeting".to_string(), window, cx)
        });
        ws.commit_okf_settings(cx);
        assert_eq!(ws.config.okf_type_rules[0].type_, "Notes of a meeting");
        ws.remove_okf_rule(0, cx);
        assert!(ws.config.okf_type_rules.is_empty());
        assert_eq!(ws.okf.rules.len(), 1, "the other row stays");
    });
    draw(cx, &f);
}

#[gpui_kit::test]
fn settings_edit_the_folders_agents_must_not_read(cx: &mut TestAppContext) {
    let f = setup(cx, "okfblock", &[("n.md", "x\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.open_settings(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        assert!(
            ws.config.agent_blocked_folders.is_empty(),
            "none by default"
        );
        ws.add_blocked_folder(window, cx);
        ws.add_blocked_folder(window, cx);
        ws.add_blocked_folder(window, cx);
        ws.commit_okf_settings(cx);
        assert!(
            ws.config.agent_blocked_folders.is_empty(),
            "empty rows are not stored"
        );
        for (row, v) in ws
            .okf
            .blocked
            .iter()
            .zip(["Personal/", "Work/HR", "Personal"])
        {
            row.folder
                .update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
        }
        ws.commit_okf_settings(cx);
        assert_eq!(ws.config.agent_blocked_folders, ["Personal", "Work/HR"]);
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        ws.remove_blocked_folder(0, cx);
        // The duplicate third row now counts.
        assert_eq!(ws.config.agent_blocked_folders, ["Work/HR", "Personal"]);
        assert_eq!(ws.okf.blocked.len(), 2, "the other rows stay");
    });
    draw(cx, &f);
}

#[gpui_kit::test]
fn the_palette_verifies_a_note_with_okf_frontmatter_in_place(cx: &mut TestAppContext) {
    let f = setup(cx, "okfver1", &[("n.md", OKF_NOTE)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.open(0, window, cx);
    });
    run_palette(cx, &f, ">mark as verified");
    let after = saved(&f);
    assert_eq!(verified_count(&after), 1, "{after}");
    assert!(after.contains("zeta: keep") && after.ends_with("---\n# Title\n\nbody\n"));
    assert!(
        !f.dir.join(".glyphdex").exists(),
        "no sidecar for an OKF note"
    );
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice.as_deref().unwrap_or("").contains("human:ana"));
        assert_eq!(ws.okf.badge, Some(TrustTier::HumanReviewed));
    });
    // A verified note has nothing left to verify: a second call changes nothing.
    run_palette(cx, &f, ">mark as verified");
    assert_eq!(verified_count(&saved(&f)), 1);
    with_ws(cx, &f, |ws, _, _| {
        assert!(!ws.okf.can_verify);
        assert!(ws.notice.as_deref().unwrap_or("").contains("Only notes"));
    });
}

#[gpui_kit::test]
fn only_agent_generated_notes_can_be_verified(cx: &mut TestAppContext) {
    // A hand written note, a note with OKF keys but no agent, and one a person
    // already verified: none offers Verify, and the command refuses.
    let plain = "# Plain\n\nno frontmatter\n";
    let human =
        "---\ntype: Note\ngenerated: {by: human:ana, at: 2026-11-10T09:00:00+01:00}\n---\n# H\n";
    let done = "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T09:00:00+01:00}\nverified: {by: human:ana, at: 2026-11-11T09:00:00+01:00}\n---\n# D\n";
    let f = setup(
        cx,
        "okfver2",
        &[
            ("a.md", plain),
            ("b.md", human),
            ("c.md", done),
            ("d.md", OKF_NOTE),
        ],
    );
    for (ix, rel, can) in [
        (0, "a.md", false),
        (1, "b.md", false),
        (2, "c.md", false),
        (3, "d.md", true),
    ] {
        with_ws(cx, &f, |ws, window, cx| {
            ws.config.okf_human_id = Some("ana".into());
            ws.open(ix, window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some(rel));
            assert_eq!(ws.okf.can_verify, can, "{rel}");
            if !can {
                ws.mark_verified(window, cx);
                assert!(ws.notice.as_deref().unwrap_or("").contains("Only notes"));
            }
        });
        draw(cx, &f);
    }
    let on_disk = |name: &str| std::fs::read_to_string(f.dir.join(name)).unwrap();
    assert_eq!(on_disk("a.md"), plain, "a plain note is never touched");
    assert_eq!(on_disk("b.md"), human);
    assert_eq!(on_disk("c.md"), done);
    assert!(!f.dir.join(".glyphdex").exists(), "no sidecar written");
}

#[gpui_kit::test]
fn an_agent_note_known_only_from_its_sidecar_is_verified_in_the_sidecar(cx: &mut TestAppContext) {
    let plain = "# Plain\n\nwritten by an agent, no keys in the note\n";
    let f = setup(cx, "okfver2b", &[("n.md", plain)]);
    {
        let v = Vault::open(&f.dir).unwrap();
        let mut sc = Sidecar::load(&v, "n.md").unwrap();
        sc.generated = Some(glyphdex_core::okf::Stamp {
            by: "kiro/1".into(),
            at: Some("2026-11-10T09:00:00+01:00".into()),
        });
        sc.save(&v, "n.md").unwrap();
    }
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.open(0, window, cx);
        assert!(ws.okf.can_verify);
    });
    run_palette(cx, &f, ">verified");
    assert_eq!(saved(&f), plain, "the note is not touched");
    let v = Vault::open(&f.dir).unwrap();
    let sc = Sidecar::load(&v, "n.md").unwrap();
    assert_eq!(sc.verified.len(), 1);
    assert_eq!(sc.verified[0].by, "human:ana");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.okf.badge, Some(TrustTier::HumanReviewed));
        assert!(!ws.okf.can_verify, "verified once, nothing left to do");
    });
}

#[gpui_kit::test]
fn verifying_in_the_live_editor_is_one_undo_step(cx: &mut TestAppContext) {
    let f = open_editor(cx, "okfver3", OKF_NOTE);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.mark_verified(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(verified_count(&editor_text(cx, &f)), 1);
    assert_eq!(verified_count(&saved(&f)), 1, "saved at once");
    // One undo gives back the note exactly.
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(editor_text(cx, &f), OKF_NOTE);
    after_autosave_delay(cx);
    assert_eq!(saved(&f), OKF_NOTE);
    cx.simulate_keystrokes(f.window, "cmd-shift-z");
    assert_eq!(verified_count(&editor_text(cx, &f)), 1, "redo");
}

#[gpui_kit::test]
fn verifying_in_the_source_editor_is_one_undo_step(cx: &mut TestAppContext) {
    let f = setup(cx, "okfver4", &[("n.md", OKF_NOTE)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.edit_mode = EditMode::Source;
        ws.config.okf_human_id = Some("ana".into());
        ws.open(0, window, cx);
        ws.toggle_mode(window, cx);
        ws.mark_verified(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(verified_count(&saved(&f)), 1);
    let shown = |cx: &mut TestAppContext| {
        with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string())
    };
    assert_eq!(verified_count(&shown(cx)), 1);
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(shown(cx), OKF_NOTE);
    after_autosave_delay(cx);
    assert_eq!(saved(&f), OKF_NOTE);
}

#[gpui_kit::test]
fn verify_keeps_a_drawing_payload_out_of_the_editor_and_in_the_file(cx: &mut TestAppContext) {
    let f = open_editor(cx, "okfver5", EDIT_NOTE_OKF);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.mark_verified(window, cx);
    });
    cx.run_until_parked();
    let on_disk = saved(&f);
    assert!(
        on_disk.contains("\"elements\":[]") && verified_count(&on_disk) == 1,
        "{on_disk}"
    );
    assert!(!editor_text(cx, &f).contains("elements"));
}

const EDIT_NOTE_OKF: &str = "---\ntype: Note\ngenerated: {by: kiro-crew/test, at: 2026-11-10T09:00:00+01:00}\ncanvases:\n  d: {\"elements\":[]}\n---\n# Title\n\nbody\n\n{canvas: d}\n";

#[gpui_kit::test]
fn verify_outside_a_note_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let f = setup(cx, "okfver6", &[("n.md", OKF_NOTE)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.mark_verified(window, cx);
        assert!(ws.notice.as_deref().unwrap_or("").contains("Open a note"));
    });
    assert_eq!(saved(&f), OKF_NOTE);
    assert!(!f.dir.join(".glyphdex").exists());
}

#[gpui_kit::test]
fn needs_review_lists_notes_off_the_main_thread_and_opens_one(cx: &mut TestAppContext) {
    let draft = "---\ntype: Note\nstatus: draft\n---\n# D\n";
    let agent =
        "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T09:00:00+01:00}\n---\n# A\n";
    let stale = "---\ntype: Note\nstale_after: 2020-01-01T00:00:00Z\n---\n# S\n";
    let f = setup(
        cx,
        "okfrev",
        &[
            ("A/draft.md", draft),
            ("B/agent.md", agent),
            ("C/stale.md", stale),
            ("D/fine.md", "# fine\n"),
            ("E/side.md", "# side\n"),
        ],
    );
    let v = Vault::open(&f.dir).unwrap();
    let mut sc = Sidecar {
        status: Some("draft".into()),
        ..Sidecar::default()
    };
    sc.record_event("2026-11-12T10:00:00+01:00", "kiro/2", "append", "x");
    sc.save(&v, "E/side.md").unwrap();

    cx.run_until_parked();
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_review(window, cx);
        assert_eq!(ws.view, View::Review);
        assert!(ws.okf.review.scanning, "the scan runs in the background");
        assert!(
            ws.okf.review.rows.is_none(),
            "nothing blocked the UI for it"
        );
    });
    draw(cx, &f);
    cx.run_until_parked();
    let rows = with_ws(cx, &f, |ws, _, _| {
        assert!(!ws.okf.review.scanning);
        ws.okf.review.rows.clone().unwrap()
    });
    let got: Vec<(&str, Vec<&str>)> = rows
        .iter()
        .map(|r| {
            (
                r.rel.as_str(),
                r.reasons.iter().map(|x| x.label()).collect(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("E/side.md", vec!["draft"]),
            ("B/agent.md", vec!["unverified"]),
            // Dated rows first (stale: its `stale_after`), undated last.
            ("C/stale.md", vec!["stale"]),
            ("A/draft.md", vec!["draft"]),
        ]
    );
    draw(cx, &f);

    // The palette reaches the same view.
    with_ws(cx, &f, |ws, window, cx| ws.go_home(window, cx));
    run_palette(cx, &f, ">needs review");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Review));

    // Clicking a row opens the note.
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_note("B/agent.md", window, cx)
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("B/agent.md"));
        assert_eq!(
            ws.okf.badge,
            Some(TrustTier::Unverified),
            "agent note badge"
        );
    });
}

#[gpui_kit::test]
fn verifying_removes_a_note_from_needs_review(cx: &mut TestAppContext) {
    let agent =
        "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T09:00:00+01:00}\n---\n# A\n";
    let f = setup(cx, "okfrev2", &[("a.md", agent)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.open_review(window, cx);
    });
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.okf.review.rows.as_ref().map(Vec::len), Some(1))
    });
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_note("a.md", window, cx);
        ws.mark_verified(window, cx);
        ws.open_review(window, cx);
    });
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.okf.review.rows.as_ref().map(Vec::len), Some(0))
    });
}

#[gpui_kit::test]
fn verifying_updates_the_review_list_and_rail_count_at_once(cx: &mut TestAppContext) {
    let agent =
        "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T09:00:00+01:00}\n---\n# A\n";
    let f = setup(cx, "okfrev3", &[("a.md", agent), ("b.md", agent)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.open_review(window, cx);
    });
    cx.run_until_parked();
    with_ws(cx, &f, |ws, window, cx| {
        assert_eq!(ws.okf.review.rows.as_ref().map(Vec::len), Some(2));
        ws.open_note("a.md", window, cx);
        ws.mark_verified(window, cx);
        // No second visit to the list: the count is already right.
        assert_eq!(ws.okf.review.rows.as_ref().map(Vec::len), Some(1));
    });
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        let rows = ws.okf.review.rows.as_ref().expect("scanned again");
        assert_eq!(
            rows.iter().map(|r| r.rel.as_str()).collect::<Vec<_>>(),
            ["b.md"]
        );
    });
}

#[gpui_kit::test]
fn needs_review_is_counted_at_launch_and_follows_outside_changes(cx: &mut TestAppContext) {
    let agent =
        "---\ntype: Note\ngenerated: {by: kiro/1, at: 2026-11-10T09:00:00+01:00}\n---\n# A\n";
    let f = setup(cx, "okflive", &[("a.md", agent), ("h.md", "# mine\n")]);
    draw(cx, &f);
    cx.executor()
        .advance_clock(super::DEX_REFRESH_DELAY + Duration::from_millis(100));
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_ne!(ws.view, View::Review, "never visited");
        assert_eq!(
            ws.okf.review.rows.as_ref().map(Vec::len),
            Some(1),
            "counted at launch"
        );
    });
    // An agent writes a second note outside the app (the watcher reports it).
    fs::write(f.dir.join("b.md"), agent).unwrap();
    with_ws(cx, &f, |ws, window, cx| {
        ws.handle_vault_events(&[VaultEvent::Changed("b.md".into())], window, cx)
    });
    draw(cx, &f);
    cx.executor()
        .advance_clock(super::DEX_REFRESH_DELAY + Duration::from_millis(100));
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(
            ws.okf.review.rows.as_ref().map(Vec::len),
            Some(2),
            "the new note counts"
        );
    });
}

#[gpui_kit::test]
fn a_notice_is_a_toast_that_goes_away_by_itself(cx: &mut TestAppContext) {
    use crate::workspace::toast::TOAST_FOR;
    let f = setup(cx, "toast", &[("n.md", OKF_NOTE)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.okf_human_id = Some("ana".into());
        ws.open(0, window, cx);
        ws.mark_verified(window, cx);
        assert!(
            ws.notice
                .as_deref()
                .unwrap_or("")
                .contains("Marked as verified")
        );
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice_watch.is_some(), "timer armed")
    });
    cx.executor()
        .advance_clock(TOAST_FOR + Duration::from_millis(100));
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice.is_none(), "the toast went away");
    });
    // A newer notice is not cut short by an older timer.
    with_ws(cx, &f, |ws, _, cx| {
        ws.notice = Some("first".into());
        cx.notify();
    });
    draw(cx, &f);
    cx.executor().advance_clock(Duration::from_secs(3));
    with_ws(cx, &f, |ws, _, cx| {
        ws.notice = Some("second".into());
        cx.notify();
    });
    draw(cx, &f);
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.notice.as_deref(), Some("second"))
    });
}
