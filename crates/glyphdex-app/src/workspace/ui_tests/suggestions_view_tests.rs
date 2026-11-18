//! UI tests for the Suggestions view: finding, the list and its filters,
//! accept (closed note, open editor), edit, reject, stale, undo, accept all,
//! the sidebar count and the keys. They run inside `ui_tests` and use its
//! helpers (`setup`, `with_ws`, `open_editor`, ...).
use super::*;
use crate::suggestions::{Edit, Group, OriginFilter};
use glyphdex_graph::proposals::{Kind, ProposalStore, Status};

const TOKENS: &str = "# Design Tokens\n\nTokens carry colors and spacing for the system.\n";
const GUIDE: &str = "# Style Guide\n\nRules for typography and layout.\n";
const PLAN: &str = "# Plan\n\nWe will adopt Design Tokens next quarter for all screens.\n";
const REVIEW: &str = "# Review\n\nFollow the Style Guide when you review pages.\n";
const OTHER: &str = "# Other\n\nSee Design Tokens for the palette.\n";

fn dex() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Design Tokens.md", TOKENS),
        ("Style Guide.md", GUIDE),
        ("a/Plan.md", PLAN),
        ("a/Review.md", REVIEW),
        ("b/Other.md", OTHER),
    ]
}

fn read(f: &Fixture, rel: &str) -> String {
    fs::read_to_string(f.dir.join(rel)).unwrap()
}

fn run_palette(cx: &mut TestAppContext, f: &Fixture, query: &str) {
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, query);
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
}

/// Find suggestions through the palette and keep only the link proposals
/// visible (related notes depend on the text statistics, not on what is tested).
fn found(cx: &mut TestAppContext, name: &str) -> Fixture {
    let f = setup(cx, name, &dex());
    run_palette(cx, &f, ">find suggestions");
    with_ws(cx, &f, |ws, _, _| {
        ws.sugg.filter.kind = Some(Kind::Link);
    });
    draw(cx, &f);
    f
}

fn rows(cx: &mut TestAppContext, f: &Fixture) -> Vec<(String, String)> {
    with_ws(cx, f, |ws, _, _| {
        ws.sugg_flat()
            .into_iter()
            .map(|p| (p.source, p.target))
            .collect()
    })
}

fn id_of(cx: &mut TestAppContext, f: &Fixture, source: &str) -> String {
    with_ws(cx, f, |ws, _, _| {
        ws.sugg_flat()
            .into_iter()
            .find(|p| p.source == source)
            .expect("row")
            .id
    })
}

fn accept(cx: &mut TestAppContext, f: &Fixture, id: &str) {
    let id = id.to_string();
    with_ws(cx, f, |ws, window, cx| {
        ws.sugg_accept(&id, Edit::default(), window, cx)
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn find_suggestions_lists_mentions_and_summarises(cx: &mut TestAppContext) {
    let f = found(cx, "sg-find");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Suggestions);
        assert!(ws.sugg.finding.is_none());
        let s = ws.sugg.summary.clone().unwrap();
        assert!(s.starts_with("3 mentions, "), "{s}");
        assert!(s.contains("skipped as rejected"), "{s}");
        assert!(ws.sugg.pending.unwrap() >= 3, "sidebar count");
    });
    let got = rows(cx, &f);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got.contains(&("a/Plan.md".into(), "Design Tokens.md".into())));
    assert!(got.contains(&("a/Review.md".into(), "Style Guide.md".into())));
    // Finding writes nothing into the notes.
    assert_eq!(read(&f, "a/Plan.md"), PLAN);
    assert!(f.dir.join(".glyphdex/graph/proposals.jsonl").exists());
}

#[gpui_kit::test]
fn accept_changes_exactly_one_line_and_undo_restores_the_bytes(cx: &mut TestAppContext) {
    let f = found(cx, "sg-accept");
    let id = id_of(cx, &f, "a/Plan.md");
    let before = with_ws(cx, &f, |ws, _, _| ws.sugg.pending.unwrap());
    accept(cx, &f, &id);
    assert_eq!(
        read(&f, "a/Plan.md"),
        "# Plan\n\nWe will adopt [[Design Tokens]] next quarter for all screens.\n"
    );
    assert_eq!(read(&f, "Design Tokens.md"), TOKENS);
    assert_eq!(read(&f, "a/Review.md"), REVIEW);
    assert_eq!(read(&f, "b/Other.md"), OTHER, "other notes untouched");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.sugg.pending, Some(before - 1), "count follows");
        assert_eq!(ws.sugg.applied.len(), 1);
        // The note list and the index know the new link.
        let ix = ws.index.as_ref().unwrap();
        assert_eq!(ix.backlinks("Design Tokens.md").unwrap().len(), 1);
    });
    assert_eq!(rows(cx, &f).len(), 2, "the accepted row left the queue");
    // Cmd+Z in the list undoes it, byte identical, and the row is back.
    cx.simulate_keystrokes(f.window, "cmd-z");
    cx.run_until_parked();
    assert_eq!(read(&f, "a/Plan.md"), PLAN);
    assert_eq!(rows(cx, &f).len(), 3);
    with_ws(cx, &f, |ws, _, _| assert!(ws.sugg.applied.is_empty()));
}

#[gpui_kit::test]
fn undo_refuses_a_note_that_changed_since(cx: &mut TestAppContext) {
    let f = found(cx, "sg-undo-changed");
    let id = id_of(cx, &f, "a/Plan.md");
    accept(cx, &f, &id);
    let edited = format!("{}more\n", read(&f, "a/Plan.md"));
    fs::write(f.dir.join("a/Plan.md"), &edited).unwrap();
    with_ws(cx, &f, |ws, window, cx| ws.sugg_undo_last(window, cx));
    assert_eq!(read(&f, "a/Plan.md"), edited, "the later edit is kept");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice.as_deref().unwrap().contains("changed since"));
        assert_eq!(ws.sugg.applied.len(), 1, "still undoable later");
    });
}

#[gpui_kit::test]
fn a_stale_proposal_is_not_applied_and_the_row_says_so(cx: &mut TestAppContext) {
    let f = found(cx, "sg-stale");
    let id = id_of(cx, &f, "a/Plan.md");
    let changed = "# Plan\n\nWe dropped that idea.\n";
    fs::write(f.dir.join("a/Plan.md"), changed).unwrap();
    accept(cx, &f, &id);
    assert_eq!(read(&f, "a/Plan.md"), changed, "nothing written");
    with_ws(cx, &f, |ws, _, _| {
        assert!(
            ws.notice.as_deref().unwrap().starts_with("Stale"),
            "{:?}",
            ws.notice
        );
        assert!(ws.sugg.stale.contains(&id));
        assert!(ws.sugg.applied.is_empty());
    });
    // Still pending in the store, so the user can reject it.
    let store = ProposalStore::open(&f.dir).unwrap();
    let p = store
        .load()
        .unwrap()
        .proposals
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert_eq!(p.status, Status::Pending);
    draw(cx, &f);
}

#[gpui_kit::test]
fn edit_changes_the_link_text_before_accepting(cx: &mut TestAppContext) {
    let f = found(cx, "sg-edit");
    let id = id_of(cx, &f, "a/Plan.md");
    with_ws(cx, &f, |ws, window, cx| {
        ws.sugg_begin_edit(&id, window, cx);
        assert_eq!(
            ws.sugg.edit_input.read(cx).value().to_string(),
            "Design Tokens"
        );
        ws.sugg.edit_input.update(cx, |s, cx| {
            s.set_value("the tokens".to_string(), window, cx)
        });
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| ws.sugg_commit_edit(window, cx));
    cx.run_until_parked();
    assert_eq!(
        read(&f, "a/Plan.md"),
        "# Plan\n\nWe will adopt [[Design Tokens|the tokens]] next quarter for all screens.\n"
    );
    with_ws(cx, &f, |ws, _, _| assert!(ws.sugg.editing.is_none()));
}

#[gpui_kit::test]
fn reject_is_remembered_across_a_restart_and_a_new_run(cx: &mut TestAppContext) {
    let f = found(cx, "sg-reject");
    let id = id_of(cx, &f, "b/Other.md");
    with_ws(cx, &f, |ws, _, cx| ws.sugg_reject(&id, cx));
    assert_eq!(rows(cx, &f).len(), 2);
    assert_eq!(read(&f, "b/Other.md"), OTHER);
    // A new run skips it and says so.
    run_palette(cx, &f, ">find suggestions");
    with_ws(cx, &f, |ws, _, _| {
        let s = ws.sugg.summary.clone().unwrap();
        assert!(s.contains("1 skipped as rejected"), "{s}");
        ws.sugg.filter.status = Status::Rejected;
    });
    assert_eq!(rows(cx, &f).len(), 1, "the Rejected tab shows it");
    // A fresh store (a restart) still knows.
    let store = ProposalStore::open(&f.dir).unwrap();
    assert!(store.is_rejected("b/Other.md", "Design Tokens.md").unwrap());
    draw(cx, &f);
}

#[gpui_kit::test]
fn filters_narrow_the_list(cx: &mut TestAppContext) {
    let f = found(cx, "sg-filter");
    with_ws(cx, &f, |ws, _, _| {
        ws.sugg.filter.folder = Some("a".into());
    });
    assert_eq!(rows(cx, &f).len(), 2);
    with_ws(cx, &f, |ws, _, _| ws.sugg.filter.folder = Some("b".into()));
    assert_eq!(rows(cx, &f).len(), 1);
    with_ws(cx, &f, |ws, _, _| {
        ws.sugg.filter.folder = None;
        ws.sugg.filter.floor = 0.99;
    });
    assert!(rows(cx, &f).is_empty(), "the floor hides them");
    with_ws(cx, &f, |ws, _, _| {
        ws.sugg.filter.floor = 0.0;
        ws.sugg.filter.origin = OriginFilter::Agent;
    });
    assert!(rows(cx, &f).is_empty(), "none came from an agent");
    with_ws(cx, &f, |ws, _, _| {
        ws.sugg.filter.origin = OriginFilter::Computed;
        ws.sugg.group = Group::Kind;
    });
    assert_eq!(rows(cx, &f).len(), 3);
    draw(cx, &f);
    // The chips are drawn and clickable.
    with_ws(cx, &f, |ws, _, _| ws.sugg.filter.kind = None);
    draw(cx, &f);
}

#[gpui_kit::test]
fn accept_all_in_a_folder_confirms_with_the_count_and_undoes_as_a_run(cx: &mut TestAppContext) {
    let f = found(cx, "sg-all");
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.sugg_folder_batch().is_empty(), "needs a folder");
        ws.sugg.filter.folder = Some("a".into());
        ws.sugg_ask_accept_all(cx);
        assert_eq!(ws.sugg.confirm_all.as_ref().map(Vec::len), Some(2));
    });
    draw(cx, &f);
    assert_eq!(
        read(&f, "a/Plan.md"),
        PLAN,
        "nothing before the confirmation"
    );
    with_ws(cx, &f, |ws, window, cx| {
        ws.sugg_confirm_accept_all(window, cx)
    });
    cx.run_until_parked();
    assert!(read(&f, "a/Plan.md").contains("[[Design Tokens]]"));
    assert!(read(&f, "a/Review.md").contains("Follow the [[Style Guide]] when"));
    assert_eq!(read(&f, "b/Other.md"), OTHER, "other folders untouched");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice.as_deref().unwrap().starts_with("Accepted 2"));
        assert_eq!(ws.sugg.applied.len(), 2);
    });
    with_ws(cx, &f, |ws, window, cx| ws.sugg_undo_run(window, cx));
    cx.run_until_parked();
    assert_eq!(read(&f, "a/Plan.md"), PLAN);
    assert_eq!(read(&f, "a/Review.md"), REVIEW);
    with_ws(cx, &f, |ws, _, _| assert!(ws.sugg.applied.is_empty()));
    draw(cx, &f);
}

#[gpui_kit::test]
fn the_keys_move_accept_and_reject(cx: &mut TestAppContext) {
    let f = found(cx, "sg-keys");
    with_ws(cx, &f, |ws, window, cx| ws.open_suggestions(window, cx));
    draw(cx, &f);
    let first = with_ws(cx, &f, |ws, _, _| ws.sugg_current().unwrap());
    cx.simulate_keystrokes(f.window, "down");
    let second = with_ws(cx, &f, |ws, _, _| ws.sugg_current().unwrap());
    assert_ne!(first.id, second.id);
    cx.simulate_keystrokes(f.window, "up");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.sugg.cursor, 0));
    // Enter accepts the row under the cursor.
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    let src = read(&f, &first.source);
    assert!(src.contains("[["), "{src}");
    // Backspace rejects the next one.
    let next = with_ws(cx, &f, |ws, _, _| ws.sugg_current().unwrap());
    cx.simulate_keystrokes(f.window, "backspace");
    cx.run_until_parked();
    assert!(!read(&f, &next.source).contains("[["));
    let store = ProposalStore::open(&f.dir).unwrap();
    assert!(store.is_rejected(&next.source, &next.target).unwrap());
    assert_eq!(rows(cx, &f).len(), 1);
}

#[gpui_kit::test]
fn the_sidebar_entry_and_palette_commands_open_the_view(cx: &mut TestAppContext) {
    let f = setup(cx, "sg-nav", &dex());
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.sugg.pending, None, "no proposal file: no count");
    });
    assert!(
        !f.dir.join(".glyphdex").exists(),
        "nothing is created on start"
    );
    run_palette(cx, &f, ">review suggestions");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Suggestions));
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| ws.go_home(window, cx));
    run_palette(cx, &f, ">find suggestions");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Suggestions));
    draw(cx, &f);
}

#[gpui_kit::test]
fn accepting_in_the_open_live_editor_is_one_undo_step(cx: &mut TestAppContext) {
    let f = found(cx, "sg-live");
    // Open a.md/Plan in the Live editor with an unsaved edit in it.
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_note("a/Plan.md", window, cx);
        ws.toggle_mode(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_input(f.window, "X ");
    cx.run_until_parked();
    with_ws(cx, &f, |ws, window, cx| ws.open_suggestions(window, cx));
    let id = id_of(cx, &f, "a/Plan.md");
    accept(cx, &f, &id);
    let expected = "X # Plan\n\nWe will adopt [[Design Tokens]] next quarter for all screens.\n";
    assert_eq!(editor_text(cx, &f), expected, "the user's edit is kept");
    assert_eq!(read(&f, "a/Plan.md"), expected, "saved through the session");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.text, expected);
        assert_ne!(ws.session.state, SaveState::Conflict);
    });
    // Back on the note, the editor's own undo takes back exactly the accept.
    with_ws(cx, &f, |ws, _, _| ws.view = View::Note);
    draw(cx, &f);
    let h = with_ws(cx, &f, |ws, _, cx| ws.live_editor.read(cx).focus_handle(cx));
    cx.update_window(f.window, |_, window, cx| window.focus(&h, cx))
        .unwrap();
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(
        editor_text(cx, &f),
        "X # Plan\n\nWe will adopt Design Tokens next quarter for all screens.\n"
    );
}

#[gpui_kit::test]
fn accepting_in_the_open_note_and_undoing_from_the_list_restores_it(cx: &mut TestAppContext) {
    let f = found(cx, "sg-live2");
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_note("a/Plan.md", window, cx);
        ws.toggle_mode(window, cx);
        ws.open_suggestions(window, cx);
    });
    cx.run_until_parked();
    let id = id_of(cx, &f, "a/Plan.md");
    accept(cx, &f, &id);
    assert!(editor_text(cx, &f).contains("[[Design Tokens]]"));
    assert!(read(&f, "a/Plan.md").contains("[[Design Tokens]]"));
    cx.simulate_keystrokes(f.window, "cmd-z");
    cx.run_until_parked();
    assert_eq!(editor_text(cx, &f), PLAN);
    assert_eq!(read(&f, "a/Plan.md"), PLAN);
    assert_eq!(rows(cx, &f).len(), 3);
}

#[gpui_kit::test]
fn open_note_jumps_to_the_evidence_in_the_editor(cx: &mut TestAppContext) {
    let f = found(cx, "sg-open");
    let id = id_of(cx, &f, "a/Plan.md");
    with_ws(cx, &f, |ws, window, cx| {
        ws.sugg_open_source(&id, window, cx)
    });
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, cx| {
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("a/Plan.md"));
        let caret = ws.live_editor.read(cx).caret();
        assert!(
            PLAN[caret..].starts_with("We will adopt"),
            "caret at {caret}"
        );
    });
}

#[gpui_kit::test]
fn related_suggestions_are_added_and_accepted_into_a_related_section(cx: &mut TestAppContext) {
    let notes = [
        (
            "a.md",
            "Cockpit design system tokens angular components themes.\n",
        ),
        (
            "b.md",
            "Angular components for the cockpit design system tokens.\n",
        ),
        (
            "c.md",
            "Tomatoes grow in summer gardens with sun and water.\n",
        ),
    ];
    let f = setup(cx, "sg-related", &notes);
    run_palette(cx, &f, ">find suggestions");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.sugg.summary.as_deref().unwrap().contains("1 related"));
        ws.sugg.filter.kind = Some(Kind::Related);
    });
    let got = rows(cx, &f);
    assert_eq!(got, [("a.md".to_string(), "b.md".to_string())]);
    let id = id_of(cx, &f, "a.md");
    accept(cx, &f, &id);
    assert_eq!(
        read(&f, "a.md"),
        "Cockpit design system tokens angular components themes.\n\n## Related\n- [[b]]\n"
    );
    assert_eq!(read(&f, "b.md"), notes[1].1);
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(read(&f, "a.md"), notes[0].1);
}

#[gpui_kit::test]
fn reject_low_confidence_clears_the_noise_and_keeps_the_rest(cx: &mut TestAppContext) {
    let f = found(cx, "sg-noise");
    // Lower a few scores by hand: those are the noise.
    let (low, high) = with_ws(cx, &f, |ws, _, _| {
        let store = ws.sugg_store().unwrap();
        let all = store.load().unwrap().proposals;
        assert!(all.len() >= 3, "{} proposals", all.len());
        let mut low = Vec::new();
        for (i, p) in all.iter().enumerate() {
            let mut p = p.clone();
            p.confidence = if i == 0 { 0.9 } else { 0.5 };
            if i != 0 {
                low.push(p.id.clone());
            }
            // The latest line of an id wins in the proposal log.
            let mut f = fs::OpenOptions::new()
                .append(true)
                .open(
                    ws.vault
                        .as_ref()
                        .unwrap()
                        .root()
                        .join(".glyphdex/graph/proposals.jsonl"),
                )
                .unwrap();
            use std::io::Write as _;
            writeln!(f, "{}", serde_json::to_string(&p).unwrap()).unwrap();
        }
        ws.reload_suggestions();
        (low, all[0].id.clone())
    });
    with_ws(cx, &f, |ws, _, cx| {
        assert_eq!(crate::suggestions::noise(&ws.sugg.all).len(), low.len());
        ws.sugg_ask_reject_noise(cx);
        assert_eq!(
            ws.sugg.confirm_noise.as_ref().map(Vec::len),
            Some(low.len())
        );
    });
    draw(cx, &f);
    // The notes are never touched by this.
    let before: Vec<String> = ["Design Tokens.md", "a/Plan.md", "b/Other.md"]
        .iter()
        .map(|r| read(&f, r))
        .collect();
    with_ws(cx, &f, |ws, _, cx| ws.sugg_confirm_reject_noise(cx));
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.sugg.confirm_noise.is_none());
        assert!(crate::suggestions::noise(&ws.sugg.all).is_empty());
        let pending: Vec<_> = ws
            .sugg
            .all
            .iter()
            .filter(|p| p.status == Status::Pending)
            .map(|p| p.id.clone())
            .collect();
        assert_eq!(
            pending,
            vec![high.clone()],
            "only the confident one is left"
        );
        assert!(ws.notice.as_deref().unwrap_or("").contains("Rejected"));
    });
    let after: Vec<String> = ["Design Tokens.md", "a/Plan.md", "b/Other.md"]
        .iter()
        .map(|r| read(&f, r))
        .collect();
    assert_eq!(before, after);
    // A new scan does not bring the rejected ones back.
    run_palette(cx, &f, ">find suggestions");
    with_ws(cx, &f, |ws, _, _| {
        let back = ws
            .sugg
            .all
            .iter()
            .filter(|p| p.status == Status::Pending && low.contains(&p.id))
            .count();
        assert_eq!(back, 0);
    });
}
