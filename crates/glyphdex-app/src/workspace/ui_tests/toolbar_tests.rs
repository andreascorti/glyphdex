//! The formatting toolbar: its buttons are single undo steps, and the link
//! panel makes, edits and removes links.
use super::toolbar::Cmd;
use super::*;
use crate::live_editor::FormatCmd;
use glyphdex_live::format::ListKind;

fn open(cx: &mut TestAppContext, name: &str, note: &str) -> Fixture {
    let f = setup(cx, name, &[("n.md", note)]);
    with_ws(cx, &f, |ws, window, cx| {
        ws.open(0, window, cx);
        ws.toggle_mode(window, cx);
    });
    draw(cx, &f);
    draw(cx, &f);
    f
}

fn text(cx: &mut TestAppContext, f: &Fixture) -> String {
    with_ws(cx, f, |ws, _, cx| {
        ws.live_editor.read(cx).text().to_string()
    })
}

fn run(cx: &mut TestAppContext, f: &Fixture, cmd: Cmd) {
    with_ws(cx, f, |ws, window, cx| {
        let bar = ws.format_toolbar.clone();
        bar.update(cx, |b, cx| b.run(cmd, window, cx));
    });
}

fn select(cx: &mut TestAppContext, f: &Fixture, from: usize, to: usize) {
    with_ws(cx, f, |ws, _, cx| {
        ws.live_editor
            .update(cx, |e, cx| e.select_for_test(from, to, cx))
    });
}

#[gpui_kit::test]
fn toolbar_buttons_format_and_each_is_one_undo_step(cx: &mut TestAppContext) {
    let f = open(cx, "tb1", "alpha beta\n");
    select(cx, &f, 0, 5);
    run(cx, &f, Cmd::Format(FormatCmd::Bold));
    assert_eq!(text(cx, &f), "**alpha** beta\n");
    run(cx, &f, Cmd::Format(FormatCmd::List(ListKind::Task)));
    assert_eq!(text(cx, &f), "- [ ] **alpha** beta\n");
    run(cx, &f, Cmd::Format(FormatCmd::Heading(2)));
    cx.simulate_keystrokes(f.window, "cmd-z");
    assert_eq!(
        text(cx, &f),
        "- [ ] **alpha** beta\n",
        "heading was one step"
    );
    run(cx, &f, Cmd::Format(FormatCmd::Callout("tip")));
    assert!(text(cx, &f).starts_with("> [!tip]\n> "), "{}", text(cx, &f));
}

#[gpui_kit::test]
fn active_state_follows_the_caret(cx: &mut TestAppContext) {
    let f = open(cx, "tb2", "## Title\n\nplain **bold** x\n");
    let active = |cx: &mut TestAppContext, f: &Fixture| {
        with_ws(cx, f, |ws, _, cx| ws.live_editor.read(cx).active_formats())
    };
    select(cx, &f, 3, 3);
    assert_eq!(active(cx, &f).heading, Some(2));
    select(cx, &f, 17, 17);
    let a = active(cx, &f);
    assert!(a.bold && a.heading.is_none(), "{a:?}");
}

#[gpui_kit::test]
fn link_panel_makes_edits_and_removes_a_link(cx: &mut TestAppContext) {
    let f = open(cx, "tb3", "see docs here\n");
    select(cx, &f, 4, 8);
    run(cx, &f, Cmd::Link);
    with_ws(cx, &f, |ws, window, cx| {
        let bar = ws.format_toolbar.clone();
        bar.update(cx, |b, cx| {
            assert!(b.link_open);
            assert_eq!(b.link_text.read(cx).value().as_ref(), "docs");
            b.link_url
                .update(cx, |s, cx| s.set_value("https://a.b", window, cx));
            b.apply_link(false, window, cx);
        });
    });
    assert_eq!(text(cx, &f), "see [docs](https://a.b) here\n");
    // The caret is after the link: open the panel again, it shows the link.
    select(cx, &f, 6, 6);
    run(cx, &f, Cmd::Link);
    with_ws(cx, &f, |ws, window, cx| {
        let bar = ws.format_toolbar.clone();
        bar.update(cx, |b, cx| {
            assert_eq!(b.link_url.read(cx).value().as_ref(), "https://a.b");
            b.apply_link(true, window, cx);
        });
    });
    assert_eq!(text(cx, &f), "see docs here\n");
}

#[gpui_kit::test]
fn link_to_a_note_opens_the_completion_between_the_brackets(cx: &mut TestAppContext) {
    let f = open(cx, "tb4", "x\n");
    select(cx, &f, 1, 1);
    run(cx, &f, Cmd::Format(FormatCmd::Wikilink));
    assert_eq!(text(cx, &f), "x[[]]\n");
}

#[gpui_kit::test]
fn floating_bar_anchors_to_a_selection_only(cx: &mut TestAppContext) {
    let f = open(cx, "tb5", "alpha beta gamma\n");
    let anchor = |cx: &mut TestAppContext, f: &Fixture| {
        with_ws(cx, f, |ws, _, cx| {
            ws.live_editor.read(cx).selection_anchor()
        })
    };
    select(cx, &f, 2, 2);
    draw(cx, &f);
    assert!(anchor(cx, &f).is_none(), "no bar for a bare caret");
    select(cx, &f, 6, 10);
    draw(cx, &f);
    let (x, y, _, w) = anchor(cx, &f).expect("a selection has an anchor");
    assert!(x > px(0.0) && x < w && y >= px(0.0), "{x:?} {y:?} {w:?}");
}
