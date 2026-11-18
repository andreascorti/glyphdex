//! The "Move to..." folder picker: right click a note (or the palette command),
//! type to filter the folders, Enter moves the note and keeps its links.
use super::*;

fn dex() -> Vec<(&'static str, &'static str)> {
    vec![
        ("a/Plan.md", "# Plan\n\nsee [[Other]]\n"),
        ("b/c/Deep.md", "# Deep\n"),
        ("b/Other.md", "# Other\n\nback to [[Plan]]\n"),
        ("Root.md", "links to [[Plan]]\n"),
        ("empty/.keep.md", "x"),
    ]
}

fn type_in_picker(cx: &mut TestAppContext, f: &Fixture, q: &str) {
    cx.simulate_input(f.window, q);
    cx.run_until_parked();
}

#[test]
fn the_folder_list_is_fuzzy_skips_the_current_folder_and_offers_the_root() {
    use crate::palette::{Item, folder_results};
    let folders: Vec<String> = [
        "",
        "00 Archi notes",
        "00 Archi notes/001 UI Lifecycle",
        "b",
        "b/c",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let paths = |v: Vec<Item>| -> Vec<String> {
        v.into_iter()
            .filter_map(|i| match i {
                Item::Folder { path } => Some(path),
                _ => None,
            })
            .collect()
    };
    // Empty query: everything but where the note already is, root first.
    let all = paths(folder_results("", &folders, "b"));
    assert_eq!(all[0], "");
    assert!(!all.contains(&"b".to_string()) && all.len() == 4);
    // Fuzzy over the whole path.
    let hit = paths(folder_results("ui life", &folders, ""));
    assert_eq!(hit[0], "00 Archi notes/001 UI Lifecycle");
    // The root answers to its name.
    assert_eq!(paths(folder_results("root", &folders, "b"))[0], "");
    assert!(paths(folder_results("zzzz", &folders, "b")).is_empty());
}

#[gpui_kit::test]
fn move_to_moves_the_note_and_rewrites_the_links(cx: &mut TestAppContext) {
    let f = setup(cx, "moveto", &dex());
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_move_to("a/Plan.md".into(), window, cx);
        let items = &ws.palette.as_ref().unwrap().items;
        assert!(!items.is_empty());
    });
    draw(cx, &f);
    type_in_picker(cx, &f, "b/c");
    with_ws(cx, &f, |ws, _, _| {
        let first = ws.palette.as_ref().unwrap().items.first().cloned();
        assert_eq!(
            first,
            Some(crate::palette::Item::Folder { path: "b/c".into() })
        );
    });
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    assert!(!f.dir.join("a/Plan.md").exists());
    assert!(f.dir.join("b/c/Plan.md").is_file());
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.palette.is_none(), "the picker closes");
        assert!(
            ws.notice.as_deref().unwrap_or("").contains("Moved"),
            "{:?}",
            ws.notice
        );
    });
    // Links are by title, so nothing needs rewriting; other notes are untouched.
    assert_eq!(
        fs::read_to_string(f.dir.join("Root.md")).unwrap(),
        "links to [[Plan]]\n"
    );
}

#[gpui_kit::test]
fn move_to_the_dex_root_and_the_palette_command(cx: &mut TestAppContext) {
    let f = setup(cx, "moveto2", &dex());
    // The palette command acts on the open note.
    with_ws(cx, &f, |ws, window, cx| {
        ws.open_path("b/c/Deep.md", window, cx)
    });
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, ">move note");
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert!(matches!(
            ws.palette.as_ref().map(|p| &p.purpose),
            Some(super::super::palette_view::Purpose::MoveTo(r)) if r == "b/c/Deep.md"
        ));
    });
    type_in_picker(cx, &f, "root");
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    assert!(f.dir.join("Deep.md").is_file());
    assert!(!f.dir.join("b/c/Deep.md").exists());
}

#[gpui_kit::test]
fn the_command_needs_an_open_note(cx: &mut TestAppContext) {
    let f = setup(cx, "moveto3", &dex());
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, ">move note");
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.palette.is_none());
        assert!(ws.notice.as_deref().unwrap_or("").contains("Open a note"));
    });
}
