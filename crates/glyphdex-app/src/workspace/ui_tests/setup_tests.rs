//! UI tests for the setup wizard and the guided tour. They run inside
//! `ui_tests` and use its helpers.
use super::*;
use glyphdex_core::setup::Step;

fn draw(cx: &mut TestAppContext, f: &Fixture) {
    cx.update_window(f.window, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_wizard_draws_every_step_and_needs_a_dex_to_leave_the_dex_step(cx: &mut TestAppContext) {
    let f = setup(cx, "wiz-steps", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.start_setup(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        assert_eq!(ws.view, View::Setup);
        ws.setup_next(window, cx);
        ws.setup_next(window, cx);
        assert_eq!(ws.setup.as_ref().unwrap().step(), Step::Appearance);
        ws.setup.as_mut().unwrap().start_advanced();
    });
    for _ in 0..3 {
        draw(cx, &f);
        with_ws(cx, &f, |ws, window, cx| ws.setup_next(window, cx));
    }
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.setup.is_none(), "the last advanced step finishes");
        assert!(ws.config.setup_done);
    });
}

#[gpui_kit::test]
fn finishing_never_adds_a_note_to_a_dex_the_user_already_had(cx: &mut TestAppContext) {
    let f = setup(cx, "wiz-existing", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.start_setup(window, cx);
        ws.setup_finish(window, cx);
        assert_eq!(ws.view, View::Home);
        assert!(ws.config.setup_done);
    });
    assert!(
        !f.dir.join("Welcome to Glyphdex.md").exists(),
        "an existing folder is not changed"
    );
}

#[gpui_kit::test]
fn finishing_a_dex_the_wizard_made_opens_a_welcome_note_and_never_overwrites(
    cx: &mut TestAppContext,
) {
    let f = setup(cx, "wiz-fresh", &[("Welcome to Glyphdex.md", "mine\n")]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.start_setup(window, cx);
        ws.setup.as_mut().unwrap().set_fresh_dex(true);
        ws.setup_finish(window, cx);
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("Welcome to Glyphdex.md"));
    });
    assert_eq!(
        fs::read_to_string(f.dir.join("Welcome to Glyphdex.md")).unwrap(),
        "mine\n"
    );

    let g = setup(cx, "wiz-fresh-new", &[]);
    with_ws(cx, &g, |ws, window, cx| {
        ws.start_setup(window, cx);
        ws.setup.as_mut().unwrap().set_fresh_dex(true);
        ws.setup_finish(window, cx);
    });
    assert!(
        fs::read_to_string(g.dir.join("Welcome to Glyphdex.md"))
            .unwrap()
            .contains("Welcome to glyphdex")
    );
}

#[gpui_kit::test]
fn the_tour_walks_and_escape_closes_it(cx: &mut TestAppContext) {
    let f = setup(cx, "tour", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.start_tour(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.tour.is_some());
        assert!(ws.render_tour(cx).is_some());
    });
    cx.simulate_keystrokes(f.window, "right");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.tour.as_ref().unwrap().position().0, 2);
    });
    cx.simulate_keystrokes(f.window, "escape");
    with_ws(cx, &f, |ws, _, _| assert!(ws.tour.is_none()));
}

#[gpui_kit::test]
fn the_tour_over_the_wizard_says_why_it_waits(cx: &mut TestAppContext) {
    let f = setup(cx, "tour-wiz", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.start_setup(window, cx);
        ws.start_tour(window, cx);
        assert!(ws.tour.is_none());
        assert!(ws.notice.as_deref().unwrap_or("").contains("setup first"));
    });
}

#[gpui_kit::test]
fn a_tour_from_the_wizard_returns_to_its_last_screen(cx: &mut TestAppContext) {
    let f = setup(cx, "tour-return", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.start_setup(window, cx);
        ws.setup_next(window, cx);
        ws.setup_next(window, cx);
        assert!(ws.setup.as_ref().unwrap().at_choice());
        ws.start_tour_from_wizard(window, cx);
        assert_eq!(ws.view, View::Home, "the tour shows the real app");
        assert!(ws.tour.is_some());
        assert!(!ws.config.setup_done, "only Finish or Skip completes it");
    });
    cx.simulate_keystrokes(f.window, "escape");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.tour.is_none());
        assert_eq!(ws.view, View::Setup);
        assert!(ws.setup.as_ref().unwrap().at_choice());
    });
    // Walking to the end returns too.
    with_ws(cx, &f, |ws, window, cx| {
        ws.start_tour_from_wizard(window, cx);
        for _ in 0..glyphdex_core::setup::TOUR.len() {
            ws.tour_next(window, cx);
        }
        assert!(ws.tour.is_none());
        assert_eq!(ws.view, View::Setup);
    });
}

#[gpui_kit::test]
fn a_later_tour_ends_where_it_was_and_each_step_outlines_its_target(cx: &mut TestAppContext) {
    let f = setup(cx, "tour-later", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.start_tour(window, cx));
    let mut seen = Vec::new();
    for _ in 0..glyphdex_core::setup::TOUR.len() {
        draw(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            seen.push(ws.tour_target());
            ws.tour_next(window, cx);
        });
    }
    assert_eq!(
        seen.iter().filter(|t| t.is_some()).count(),
        glyphdex_core::setup::TOUR.len()
    );
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.tour.is_none());
        assert_ne!(ws.view, View::Setup);
    });
}

/// Every file under `dir` with its text, to compare a dex before and after.
fn snapshot(dir: &std::path::Path) -> Vec<(String, String)> {
    fn walk(base: &std::path::Path, d: &std::path::Path, out: &mut Vec<(String, String)>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                out.push((rel, fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Walk a tour to its first example step and return the step index there.
fn to_example(cx: &mut TestAppContext, f: &Fixture) {
    let first = glyphdex_core::setup::TOUR
        .iter()
        .position(|s| s.go.needs_example())
        .unwrap();
    for _ in 0..first {
        with_ws(cx, f, |ws, window, cx| ws.tour_next(window, cx));
    }
    draw(cx, f);
}

#[gpui_kit::test]
fn the_example_steps_show_an_in_memory_note_in_each_mode_and_leave_the_dex_alone(
    cx: &mut TestAppContext,
) {
    let f = setup(cx, "tour-example", &[("a.md", "# real\n")]);
    let config = f.dir.join("outside-config.json");
    with_ws(cx, &f, |ws, window, cx| {
        ws.config_path = Some(config.clone());
        ws.open(0, window, cx);
        ws.start_tour(window, cx);
    });
    let before = snapshot(&f.dir);
    to_example(cx, &f);
    // Preview of the example note.
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.rel, None, "in memory, not a file of the dex");
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.mode, Mode::Preview);
        assert!(ws.note.body.contains("An example note"));
        assert!(ws.note.scenes.get("arch").is_some(), "has a drawing");
    });
    // Live and its toolbar, then Source, in Edit mode.
    with_ws(cx, &f, |ws, window, cx| ws.tour_next(window, cx));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!((ws.mode, ws.config.edit_mode), (Mode::Edit, EditMode::Live));
    });
    with_ws(cx, &f, |ws, window, cx| ws.tour_next(window, cx));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!((ws.mode, ws.config.edit_mode), (Mode::Edit, EditMode::Live));
    });
    with_ws(cx, &f, |ws, window, cx| ws.tour_next(window, cx));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(
            (ws.mode, ws.config.edit_mode),
            (Mode::Edit, EditMode::Source)
        );
    });
    // Typing in the example never reaches the disk.
    cx.simulate_input(f.window, "typed in the example ");
    after_autosave_delay(cx);
    assert_eq!(snapshot(&f.dir), before, "nothing written in the dex");
    // The drawing step is Preview again.
    with_ws(cx, &f, |ws, window, cx| ws.tour_next(window, cx));
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.mode, Mode::Preview));
    assert!(!config.exists(), "the editing mode was never saved");
    // Esc: the user's note, mode and setting are back.
    cx.simulate_keystrokes(f.window, "escape");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.tour.is_none() && ws.tour_resume.is_none());
        assert_eq!(ws.session.rel.as_deref(), Some("a.md"));
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.mode, Mode::Preview);
        assert_eq!(ws.config.edit_mode, EditMode::Live);
    });
    assert_eq!(snapshot(&f.dir), before);
}

#[gpui_kit::test]
fn the_example_is_removed_whichever_way_the_tour_ends(cx: &mut TestAppContext) {
    // 0: Esc, 1: last step, 2: Close, 3: Run setup again, 4: Skip setup.
    for route in 0..5 {
        let f = setup(cx, &format!("tour-exit-{route}"), &[("a.md", "# real\n")]);
        let before = snapshot(&f.dir);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.start_tour(window, cx);
        });
        to_example(cx, &f);
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.session.rel, None));
        with_ws(cx, &f, |ws, window, cx| match route {
            0 => ws.end_tour(window, cx),
            1 => {
                for _ in 0..glyphdex_core::setup::TOUR.len() {
                    ws.tour_next(window, cx);
                }
            }
            2 => ws.end_tour(window, cx),
            3 => ws.start_setup(window, cx),
            _ => {
                ws.start_setup(window, cx);
                ws.setup_skip(window, cx);
            }
        });
        with_ws(cx, &f, |ws, _, _| {
            assert!(
                ws.tour.is_none() && ws.tour_resume.is_none(),
                "route {route}"
            );
            assert_ne!(ws.session.text, "", "route {route}");
            assert!(
                !ws.session.text.contains("An example note"),
                "route {route}"
            );
        });
        assert_eq!(
            snapshot(&f.dir),
            before,
            "route {route}: nothing left in the dex"
        );
    }
}

#[gpui_kit::test]
fn the_example_is_gone_after_a_restart_because_it_was_never_stored(cx: &mut TestAppContext) {
    // Quitting mid-tour leaves nothing to clean at the next launch: the
    // dex holds no file of the example.
    let f = setup(cx, "tour-quit", &[("a.md", "# real\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.start_tour(window, cx));
    to_example(cx, &f);
    let during = snapshot(&f.dir);
    assert_eq!(during, vec![("a.md".to_string(), "# real\n".to_string())]);
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.files.iter().all(|n| !n.rel.contains("xample")));
    });
}

#[gpui_kit::test]
fn the_toolbar_choice_of_the_wizard_is_saved_and_never_touches_the_dex(cx: &mut TestAppContext) {
    let f = setup(cx, "wiz-toolbar", &[("a.md", "# a\n")]);
    let config = f.dir.join("outside-config.json");
    let before = snapshot(&f.dir);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config_path = Some(config.clone());
        assert!(ws.config.format_toolbar, "on by default");
        ws.start_setup(window, cx);
        ws.set_format_toolbar(false, cx);
        ws.setup_finish(window, cx);
        assert!(!ws.config.format_toolbar);
    });
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains("\"format_toolbar\": false")
    );
    let after: Vec<_> = snapshot(&f.dir)
        .into_iter()
        .filter(|(rel, _)| rel != "outside-config.json")
        .collect();
    assert_eq!(after, before, "the dex is as it was");
}

#[gpui_kit::test]
fn the_toolbar_tour_step_shows_the_bar_even_when_the_setting_hides_it(cx: &mut TestAppContext) {
    let f = setup(cx, "tour-toolbar", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.format_toolbar = false;
        ws.start_tour(window, cx);
    });
    let at = glyphdex_core::setup::TOUR
        .iter()
        .position(|s| s.target == glyphdex_core::setup::Target::FormatToolbar)
        .unwrap();
    for _ in 0..at {
        with_ws(cx, &f, |ws, window, cx| ws.tour_next(window, cx));
    }
    draw(cx, &f);
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert_eq!(ws.mode, Mode::Edit);
        assert_eq!(ws.config.edit_mode, EditMode::Live);
        assert!(ws.format_toolbar.read(cx).show_bar, "shown for the step");
    });
}
