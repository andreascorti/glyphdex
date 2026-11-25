//! UI tests for the Weekly update page and its Home card. They run inside
//! `ui_tests` and use its helpers.
use super::*;
use glyphdex_core::report;

fn week() -> NaiveDate {
    report::default_week(chrono::Local::now().date_naive())
}

#[gpui_kit::test]
fn home_links_to_the_weekly_page_which_writes_nothing(cx: &mut TestAppContext) {
    let done = format!("- [x] Ship the importer ✅ {}\n", week());
    let f = setup(cx, "weekly-page", &[("Atlas.md", done.as_str())]);
    with_ws(cx, &f, |ws, window, cx| ws.go_home(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        let line = ws.weekly_home.expect("Home line");
        assert_eq!((line.start, line.done), (week(), 1));
        assert!(ws.render_weekly_card(cx).is_some());
    });
    with_ws(cx, &f, |ws, window, cx| ws.open_weekly(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Weekly);
        let (start, text) = ws.weekly.clone().unwrap();
        assert_eq!(start, week());
        assert!(text.contains("- Ship the importer (Atlas)"), "{text}");
        // AI writing is off until chosen in Settings.
        assert_eq!(ws.config.ai_writer, None);
    });
    assert!(
        !f.dir.join(".glyphdex/reports").exists(),
        "opening writes nothing"
    );
}

#[gpui_kit::test]
fn the_page_steps_through_weeks(cx: &mut TestAppContext) {
    let f = setup(cx, "weekly-weeks", &[("a.md", "# a\n")]);
    with_ws(cx, &f, |ws, window, cx| ws.open_weekly(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        ws.set_weekly_week(week() - chrono::Days::new(7), cx)
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.weekly.as_ref().unwrap().0, week() - chrono::Days::new(7));
        // Home keeps speaking about the default week.
        assert_eq!(ws.weekly_home.unwrap().start, week());
    });
}

#[gpui_kit::test]
fn a_written_update_is_the_report_of_its_week(cx: &mut TestAppContext) {
    let f = setup(cx, "weekly-written", &[("a.md", "# a\n")]);
    let rel = report::written_rel(week());
    let path = f.dir.join(&rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Shipped the importer.\n\n## Done\n- Importer\n").unwrap();
    with_ws(cx, &f, |ws, window, cx| ws.open_weekly(window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(
            ws.weekly_written.as_deref(),
            Some("Shipped the importer.\n\n## Done\n- Importer\n")
        );
        assert!(ws.weekly_home.unwrap().written);
    });
    // Editing loads it into the text area; saving writes the edit back.
    with_ws(cx, &f, |ws, window, cx| ws.ai_edit(week(), window, cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        assert!(ws.ai_editing());
        ws.ai
            .text
            .update(cx, |t, cx| t.set_value("Edited.", window, cx));
    });
    with_ws(cx, &f, |ws, _, cx| ws.ai_save(cx));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Edited.");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.weekly_written.as_deref(), Some("Edited."));
        assert!(!ws.ai_editing());
    });
    // Another week has no written update.
    with_ws(cx, &f, |ws, _, cx| {
        ws.set_weekly_week(week() - chrono::Days::new(7), cx)
    });
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.weekly_written, None));
}
