//! UI tests for the Insights page, its tabs, "Propose as entity", "Create
//! note" and the Home card. They run inside `ui_tests` and use its helpers.
use super::*;

const MEETINGS: [&str; 5] = [
    "Meetings/2026-11-01 Sync.md",
    "Meetings/2026-11-02 Sync.md",
    "Meetings/2026-11-03 Sync.md",
    "Meetings/2026-10-20 Plan.md",
    "Meetings/Undated.md",
];

/// Five notes name "Quillon" in the middle of a sentence and no note is titled
/// after it.
fn world() -> Vec<(String, String)> {
    MEETINGS
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                p.to_string(),
                format!("# Meeting {i}\n\nWe met Quillon about the plan {i}.\n"),
            )
        })
        .collect()
}

fn setup_world(cx: &mut TestAppContext, name: &str) -> Fixture {
    let w = world();
    let notes: Vec<(&str, &str)> = w.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    setup(cx, name, &notes)
}

fn run_palette(cx: &mut TestAppContext, f: &Fixture, query: &str) {
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, query);
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
}

fn open_and_compute(cx: &mut TestAppContext, f: &Fixture) {
    with_ws(cx, f, |ws, window, cx| ws.open_insights(window, cx));
    draw(cx, f);
}

fn store_lines(f: &Fixture) -> Vec<String> {
    fs::read_to_string(f.dir.join(".glyphdex/graph/proposals.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn all_notes(f: &Fixture) -> Vec<(String, String)> {
    MEETINGS
        .iter()
        .map(|p| (p.to_string(), fs::read_to_string(f.dir.join(p)).unwrap()))
        .collect()
}

#[gpui_kit::test]
fn the_palette_opens_insights_which_computes_off_the_main_thread(cx: &mut TestAppContext) {
    let f = setup_world(cx, "insopen");
    cx.run_until_parked();
    with_ws(cx, &f, |ws, window, cx| {
        ws.go_home(window, cx);
        ws.open_insights(window, cx);
        assert_eq!(ws.view, View::Insights);
        assert!(ws.insights.computing, "the analysis runs in the background");
        assert!(ws.insights.data.is_none(), "nothing blocked the UI for it");
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        assert!(!ws.insights.computing);
        let d = ws.insights.data.clone().expect("computed");
        let q = d
            .ins
            .missing_notes
            .iter()
            .find(|c| c.name == "Quillon")
            .expect("Quillon is a missing note");
        assert_eq!(q.notes.len(), 5);
        assert_eq!(
            d.ins.timeline.meeting_count(),
            4,
            "four dated meetings, one undated"
        );
        ws.go_home(window, cx);
    });
    run_palette(cx, &f, ">insights");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Insights));
    assert!(
        !f.dir.join(".glyphdex").exists(),
        "looking at insights writes nothing into the dex"
    );
}

#[gpui_kit::test]
fn every_tab_draws_and_switching_keeps_the_data(cx: &mut TestAppContext) {
    let f = setup_world(cx, "instabs");
    open_and_compute(cx, &f);
    for tab in [
        insights_view::Tab::Gaps,
        insights_view::Tab::Timeline,
        insights_view::Tab::Overview,
        insights_view::Tab::Clusters,
    ] {
        with_ws(cx, &f, |ws, _, cx| {
            ws.set_insights_tab(tab, cx);
            assert_eq!(ws.insights.tab, tab);
            assert!(ws.insights.data.is_some());
        });
        draw(cx, &f);
    }
    // A cluster row opens and closes.
    with_ws(cx, &f, |ws, _, cx| {
        ws.toggle_cluster(0, cx);
        assert_eq!(ws.insights.open_cluster, Some(0));
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        ws.toggle_cluster(0, cx);
        assert_eq!(ws.insights.open_cluster, None);
    });
}

#[gpui_kit::test]
fn propose_as_entity_writes_one_store_line_and_no_note(cx: &mut TestAppContext) {
    let f = setup_world(cx, "insprop");
    let before = all_notes(&f);
    open_and_compute(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.propose_entity("Quillon", cx));
    draw(cx, &f);
    let lines = store_lines(&f);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("\"kind\":\"entity\""), "{}", lines[0]);
    assert!(lines[0].contains("\"target\":\"Quillon\""), "{}", lines[0]);
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.notice.as_deref().unwrap_or("").starts_with("Proposed"));
        assert!(
            ws.insights
                .data
                .as_ref()
                .unwrap()
                .proposed
                .contains("Quillon")
        );
        assert_eq!(ws.insights.home.pending, 1, "the Home card counts it");
    });
    // Again: refused as a duplicate, still one line.
    with_ws(cx, &f, |ws, _, cx| ws.propose_entity("Quillon", cx));
    assert_eq!(store_lines(&f).len(), 1);
    // A name that is not on the page proposes nothing.
    with_ws(cx, &f, |ws, _, cx| ws.propose_entity("Nobody", cx));
    assert_eq!(store_lines(&f).len(), 1);
    assert_eq!(all_notes(&f), before, "no note was touched");
    assert!(!f.dir.join("Quillon.md").exists(), "no note was created");
    // The page still draws with the proposal marked.
    with_ws(cx, &f, |ws, _, cx| {
        ws.set_insights_tab(insights_view::Tab::Gaps, cx)
    });
    draw(cx, &f);
}

#[gpui_kit::test]
fn create_note_asks_first_then_makes_an_empty_note(cx: &mut TestAppContext) {
    let f = setup_world(cx, "inscreate");
    open_and_compute(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        ws.set_insights_tab(insights_view::Tab::Gaps, cx);
        ws.ask_create_note("Quillon", cx);
        assert_eq!(ws.insights.confirm_create.as_deref(), Some("Quillon"));
    });
    draw(cx, &f);
    assert!(
        !f.dir.join("Quillon.md").exists(),
        "nothing before the confirmation"
    );
    with_ws(cx, &f, |ws, _, cx| ws.cancel_create_note(cx));
    assert!(!f.dir.join("Quillon.md").exists(), "cancel creates nothing");
    with_ws(cx, &f, |ws, _, cx| {
        ws.ask_create_note("Quillon", cx);
    });
    with_ws(cx, &f, |ws, window, cx| {
        ws.create_entity_note("Quillon", window, cx)
    });
    assert_eq!(fs::read_to_string(f.dir.join("Quillon.md")).unwrap(), "");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("Quillon.md"));
        assert_eq!(ws.insights.confirm_create, None);
    });
    // A name that cannot be a file name is refused with a notice.
    with_ws(cx, &f, |ws, window, cx| {
        ws.create_entity_note("a/b", window, cx)
    });
    assert!(!f.dir.join("a").exists());
    with_ws(cx, &f, |ws, _, _| {
        assert!(
            ws.notice
                .as_deref()
                .unwrap_or("")
                .contains("cannot contain")
        )
    });
}

fn home_card(cx: &mut TestAppContext, f: &Fixture) -> bool {
    with_ws(cx, f, |ws, window, cx| ws.go_home(window, cx));
    draw(cx, f);
    with_ws(cx, f, |ws, _, cx| ws.render_insights_card(cx).is_some())
}

#[gpui_kit::test]
fn the_home_card_is_silent_on_a_fresh_dex(cx: &mut TestAppContext) {
    let f = setup(cx, "inshome0", &[("a.md", "# a\n"), ("b.md", "# b\n")]);
    assert!(!home_card(cx, &f), "two notes with no links are not news");
    assert!(!f.dir.join(".glyphdex").exists());
}

#[gpui_kit::test]
fn the_home_card_reports_orphans_pending_and_review(cx: &mut TestAppContext) {
    // Twelve notes, two of them linked: ten orphans.
    let mut notes: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("n{i}.md"),
                format!("# n{i}\n\nWe met Quillon about plan {i}.\n"),
            )
        })
        .collect();
    notes[0].1.push_str("[[n1]]\n");
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let f = setup(cx, "inshome1", &refs);
    assert!(home_card(cx, &f));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.insights.home.orphans, 10);
        assert_eq!(ws.insights.home.pending, 0);
        assert_eq!(ws.insights.home.review, 0);
    });

    // A pending suggestion and a draft note add their lines.
    open_and_compute(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.propose_entity("Quillon", cx));
    fs::write(f.dir.join("draft.md"), "---\nstatus: draft\n---\n# d\n").unwrap();
    with_ws(cx, &f, |ws, _, _| {
        let v = Vault::open(&f.dir).unwrap();
        ws.files = sorted_files(&v);
    });
    assert!(home_card(cx, &f));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.insights.home.pending, 1);
        assert_eq!(ws.insights.home.review, 1);
    });
}

#[gpui_kit::test]
fn the_home_card_hides_again_when_everything_is_linked(cx: &mut TestAppContext) {
    // A ring of twelve notes: nobody is an orphan.
    let notes: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("n{i}.md"),
                format!("# n{i}\n\n[[n{}]]\n", (i + 1) % 12),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let f = setup(cx, "inshome2", &refs);
    assert!(!home_card(cx, &f));
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.insights.home.orphans, 0));
}
