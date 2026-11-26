//! Cmd+F find and replace in Preview, the Live editor and the Source editor.
use super::find_view::Target;
use super::*;

const NOTE: &str = "# Title\n\nalpha **beta** beta\nbeta [link](http://beta.example)\n";

fn find_state(
    cx: &mut TestAppContext,
    f: &Fixture,
) -> Option<(usize, Option<usize>, Option<String>)> {
    with_ws(cx, f, |ws, _, _| {
        ws.find
            .as_ref()
            .map(|x| (x.count(), x.current(), x.error().map(str::to_string)))
    })
}

fn open_note(cx: &mut TestAppContext, name: &str, edit: Option<EditMode>) -> Fixture {
    let f = setup(cx, name, &[("n.md", NOTE)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.open(0, window, cx);
        if let Some(m) = edit {
            ws.config.edit_mode = m;
            ws.toggle_mode(window, cx);
        }
    });
    draw(cx, &f);
    draw(cx, &f);
    f
}

fn set_query(cx: &mut TestAppContext, f: &Fixture, q: &str) {
    with_ws(cx, f, |ws, window, cx| {
        let input = ws.find.as_ref().expect("bar open").query.clone();
        input.update(cx, |s, cx| s.set_value(q, window, cx));
        // set_value does not emit Change.
        ws.find_recompute(true, cx);
    });
    draw(cx, f);
}

fn set_replacement(cx: &mut TestAppContext, f: &Fixture, r: &str) {
    with_ws(cx, f, |ws, window, cx| {
        let input = ws.find.as_ref().expect("bar open").replacement.clone();
        input.update(cx, |s, cx| s.set_value(r, window, cx));
    });
}

fn options(cx: &mut TestAppContext, f: &Fixture, regex: bool, case: bool) {
    with_ws(cx, f, |ws, _, cx| {
        ws.find_toggle(
            |o| {
                o.regex = regex;
                o.case_sensitive = case
            },
            cx,
        )
    });
    draw(cx, f);
}

#[gpui_kit::test]
fn cmd_f_in_preview_counts_rendered_text_only(cx: &mut TestAppContext) {
    let f = open_note(cx, "findp", None);
    cx.simulate_keystrokes(f.window, "cmd-f");
    assert!(find_state(cx, &f).is_some(), "Cmd+F opened the bar");
    set_query(cx, &f, "beta");
    // alpha **beta** beta / beta [link](http://beta.example): the URL is not text.
    assert_eq!(find_state(cx, &f).unwrap().0, 3);
    set_query(cx, &f, "http");
    assert_eq!(find_state(cx, &f).unwrap().0, 0, "link target is not shown");
    set_query(cx, &f, "**");
    assert_eq!(find_state(cx, &f).unwrap().0, 0, "markers are not shown");
    // Replace does nothing in Preview.
    with_ws(cx, &f, |ws, window, cx| {
        ws.find_replace_all(window, cx);
        assert_eq!(ws.note.body, NOTE);
    });
    cx.simulate_keystrokes(f.window, "escape");
    assert!(find_state(cx, &f).is_none(), "Esc closes the bar");
}

#[gpui_kit::test]
fn live_counts_only_what_shows_and_regex_errors_do_not_panic(cx: &mut TestAppContext) {
    let f = open_note(cx, "findl", Some(EditMode::Live));
    cx.simulate_keystrokes(f.window, "cmd-f");
    set_query(cx, &f, "beta");
    // The link target is hidden syntax in the Live editor.
    assert_eq!(find_state(cx, &f).unwrap().0, 3);
    set_query(cx, &f, "**");
    assert_eq!(
        find_state(cx, &f).unwrap().0,
        0,
        "hidden markers do not count"
    );
    set_query(cx, &f, "(");
    options(cx, &f, true, false);
    let (n, cur, err) = find_state(cx, &f).unwrap();
    assert_eq!((n, cur), (0, None));
    assert!(err.is_some(), "invalid regex shows an error state");
    set_query(cx, &f, "alp(ha)");
    assert_eq!(find_state(cx, &f).unwrap().2, None);
    assert_eq!(find_state(cx, &f).unwrap().0, 1);
}

#[gpui_kit::test]
fn live_replace_all_uses_groups_and_is_one_undo_step(cx: &mut TestAppContext) {
    let f = open_note(cx, "findlr", Some(EditMode::Live));
    cx.simulate_keystrokes(f.window, "cmd-alt-f");
    options(cx, &f, true, true);
    set_query(cx, &f, r"(\w+) \*\*(\w+)\*\*");
    set_replacement(cx, &f, "$2 $1");
    with_ws(cx, &f, |ws, window, cx| ws.find_replace_all(window, cx));
    draw(cx, &f);
    assert_eq!(
        editor_text(cx, &f),
        NOTE.replace("alpha **beta**", "beta alpha")
    );
    // Focus back in the editor: one undo restores everything.
    with_ws(cx, &f, |ws, window, cx| ws.close_find(window, cx));
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(editor_text(cx, &f), NOTE);
}

#[gpui_kit::test]
fn live_replace_one_moves_to_the_next(cx: &mut TestAppContext) {
    let f = open_note(cx, "findl1", Some(EditMode::Live));
    cx.simulate_keystrokes(f.window, "cmd-alt-f");
    set_query(cx, &f, "beta");
    set_replacement(cx, &f, "gamma");
    with_ws(cx, &f, |ws, window, cx| ws.find_replace_one(window, cx));
    draw(cx, &f);
    let t = editor_text(cx, &f);
    assert_eq!(t.matches("gamma").count(), 1, "{t}");
    assert_eq!(find_state(cx, &f).unwrap().0, 2);
}

#[gpui_kit::test]
fn source_find_sees_the_markup_and_replaces_in_one_step(cx: &mut TestAppContext) {
    let f = open_note(cx, "finds", Some(EditMode::Source));
    cx.simulate_keystrokes(f.window, "cmd-f");
    assert!(
        find_state(cx, &f).is_some(),
        "Cmd+F reaches the bar from the editor"
    );
    set_query(cx, &f, "beta");
    assert_eq!(find_state(cx, &f).unwrap().0, 4, "the URL counts in Source");
    set_query(cx, &f, "**");
    assert_eq!(find_state(cx, &f).unwrap().0, 2);
    set_query(cx, &f, "beta");
    set_replacement(cx, &f, "x");
    with_ws(cx, &f, |ws, window, cx| ws.find_replace_all(window, cx));
    draw(cx, &f);
    let shown = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string());
    assert_eq!(shown, NOTE.replace("beta", "x"));
    let saved = with_ws(cx, &f, |ws, _, _| ws.session.text.clone());
    assert_eq!(saved, shown, "the replacement reaches the autosave session");
    assert_eq!(find_state(cx, &f).unwrap().0, 0);
    with_ws(cx, &f, |ws, window, cx| ws.close_find(window, cx));
    cx.simulate_keystrokes(f.window, "cmd-z");
    let shown = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string());
    assert_eq!(shown, NOTE, "one undo");
}

#[gpui_kit::test]
fn the_bar_follows_a_mode_switch_and_steps_with_cmd_g(cx: &mut TestAppContext) {
    let f = open_note(cx, "findm", None);
    cx.simulate_keystrokes(f.window, "cmd-f");
    set_query(cx, &f, "beta");
    cx.simulate_keystrokes(f.window, "escape");
    cx.simulate_keystrokes(f.window, "cmd-f");
    set_query(cx, &f, "beta");
    let c0 = find_state(cx, &f).unwrap().1;
    with_ws(cx, &f, |ws, window, cx| ws.find_step(1, window, cx));
    assert_ne!(find_state(cx, &f).unwrap().1, c0);
    with_ws(cx, &f, |ws, window, cx| ws.toggle_mode(window, cx));
    draw(cx, &f);
    draw(cx, &f);
    assert_eq!(
        find_state(cx, &f).unwrap().0,
        3,
        "searched again in the editor"
    );
    with_ws(cx, &f, |ws, window, cx| {
        for _ in 0..3 {
            ws.find_step(1, window, cx);
        }
    });
    assert_eq!(find_state(cx, &f).unwrap().1, Some(0), "wraps around");
}

#[gpui_kit::test]
fn live_replace_all_changes_exactly_the_counted_matches(cx: &mut TestAppContext) {
    let f = open_note(cx, "findlc", Some(EditMode::Live));
    cx.simulate_keystrokes(f.window, "cmd-alt-f");
    set_query(cx, &f, "beta");
    set_replacement(cx, &f, "x");
    let n = find_state(cx, &f).unwrap().0;
    assert_eq!(n, 3);
    with_ws(cx, &f, |ws, window, cx| ws.find_replace_all(window, cx));
    draw(cx, &f);
    let t = editor_text(cx, &f);
    // The link target is hidden syntax: not counted, so not changed.
    assert_eq!(t.matches("beta").count(), 4 - n, "{t}");
    assert_eq!(t.matches('x').count(), n + 1, "{t}"); // + the "x" of "example"
}

#[gpui_kit::test]
fn closing_the_bar_after_a_mode_switch_clears_the_live_highlights(cx: &mut TestAppContext) {
    let f = open_note(cx, "findh", Some(EditMode::Live));
    cx.simulate_keystrokes(f.window, "cmd-f");
    set_query(cx, &f, "beta");
    assert_eq!(
        with_ws(cx, &f, |ws, _, cx| ws.live_editor.read(cx).find_painted()),
        3
    );
    // Switch to Source; the bar searches there now.
    with_ws(cx, &f, |ws, window, cx| {
        ws.config.edit_mode = EditMode::Source;
        ws.find_recompute(false, cx);
        let _ = window;
    });
    draw(cx, &f);
    assert_eq!(
        with_ws(cx, &f, |ws, _, cx| ws.live_editor.read(cx).find_painted()),
        0
    );
    with_ws(cx, &f, |ws, window, cx| ws.close_find(window, cx));
    assert_eq!(
        with_ws(cx, &f, |ws, _, cx| ws.live_editor.read(cx).find_painted()),
        0
    );
}

fn replace_from_preview(cx: &mut TestAppContext, name: &str, mode: EditMode, via_key: bool) {
    let f = open_note(cx, name, None);
    with_ws(cx, &f, |ws, _, _| ws.config.edit_mode = mode);
    cx.simulate_keystrokes(f.window, "cmd-f");
    set_query(cx, &f, "beta");
    with_ws(cx, &f, |ws, _, _| {
        if let Some(f) = ws.find.as_mut() {
            f.cur = Some(1);
        }
    });
    if via_key {
        cx.simulate_keystrokes(f.window, "alt-cmd-f");
    } else {
        with_ws(cx, &f, |ws, window, cx| ws.open_find(true, window, cx));
    }
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert_eq!(ws.mode, Mode::Edit, "switched to the edit mode");
        let want = if mode == EditMode::Live {
            Target::Live
        } else {
            Target::Source
        };
        assert_eq!(ws.find_target(), Some(want));
        let f = ws.find.as_ref().expect("bar stays open");
        assert!(f.replace_open, "replace row is open");
        assert_eq!(f.query.read(cx).value().as_ref(), "beta", "query kept");
        assert!(f.count() >= 3);
        assert_eq!(f.current(), Some(1), "current match kept");
    });
}

#[gpui_kit::test]
fn replace_from_preview_switches_to_live(cx: &mut TestAppContext) {
    replace_from_preview(cx, "findrpl", EditMode::Live, true);
}

#[gpui_kit::test]
fn replace_from_preview_switches_to_source(cx: &mut TestAppContext) {
    replace_from_preview(cx, "findrps", EditMode::Source, false);
}
