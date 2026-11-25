//! UI tests for the Graph page, the local graph panel and the orphans and
//! ghosts lists. They run inside `ui_tests` and use its helpers (`setup`,
//! `with_ws`, `draw`, ...). Graphs are tiny: a debug build lays out 700 nodes
//! in seconds, so the real dex is never settled here.
use super::*;
use crate::graph_view::{
    geometry::{self, Dir, P},
    style::ColorMode,
};
use glyphdex_graph::model::{EdgeKind, NodeKind};

use crate::workspace::graph_page::{Layer, Sim, Tab};

const ALPHA: &str = "# Alpha\n\nsee [[Bravo]]\n";
const BRAVO: &str = "Bravo links [[Ghosty]] and [[Alpha]]\n";
const CHARLIE: &str = "Charlie is tagged #topic\n";
const DELTA: &str = "Delta has no links\n";
const ECHO: &str = "Echo stands alone too\n";

fn notes() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Arch/Alpha.md", ALPHA),
        ("Arch/Bravo.md", BRAVO),
        ("Meet/Charlie.md", CHARLIE),
        ("Delta.md", DELTA),
        ("Echo.md", ECHO),
    ]
}

/// Draw and let the background tasks finish, a few times: a task finishing
/// asks for a new frame, which may start the next task.
fn settle(cx: &mut TestAppContext, f: &Fixture) {
    for _ in 0..4 {
        draw(cx, f);
        cx.run_until_parked();
    }
    draw(cx, f);
}

fn open_graph(cx: &mut TestAppContext, f: &Fixture) {
    with_ws(cx, f, |ws, window, cx| ws.open_graph(window, cx));
    settle(cx, f);
}

fn node_ix(cx: &mut TestAppContext, f: &Fixture, rel: &str) -> usize {
    with_ws(cx, f, |ws, _, _| {
        ws.graph
            .data
            .as_ref()
            .and_then(|d| d.graph.find_by_path(rel))
            .map(|id| id.index())
            .unwrap_or_else(|| panic!("{rel} is not in the graph"))
    })
}

/// Where node `i` is drawn, in the graph area's own pixels.
fn at(cx: &mut TestAppContext, f: &Fixture, i: usize) -> P {
    with_ws(cx, f, |ws, _, _| {
        let d = ws.graph.data.as_ref().expect("graph data");
        geometry::to_view(ws.graph.cam, d.positions()[i])
    })
}

fn drawn_kinds(cx: &mut TestAppContext, f: &Fixture) -> Vec<EdgeKind> {
    with_ws(cx, f, |ws, _, _| {
        let d = ws.graph.data.as_ref().expect("graph data");
        ws.graph
            .vis_edges
            .iter()
            .map(|&e| d.graph.edges[e].kind)
            .collect()
    })
}

fn read(f: &Fixture, rel: &str) -> String {
    fs::read_to_string(f.dir.join(rel)).unwrap()
}

#[gpui_kit::test]
fn the_graph_opens_from_the_sidebar_and_from_the_palette(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-open", &notes());
    // The sidebar row calls `open_graph`, as the palette command does.
    with_ws(cx, &f, |ws, window, cx| ws.open_graph(window, cx));
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Graph);
        let d = ws.graph.data.as_ref().expect("the graph was built");
        assert!(d.graph.find_by_path("Arch/Alpha.md").is_some());
        assert!(ws.graph.fitted, "fitted once the size is known");
        assert!(ws.graph.cam.zoom > 0.0);
    });
    with_ws(cx, &f, |ws, window, cx| ws.go_home(window, cx));
    run_palette_graph(cx, &f);
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Graph));
}

fn run_palette_graph(cx: &mut TestAppContext, f: &Fixture) {
    cx.simulate_keystrokes(f.window, "cmd-k");
    cx.simulate_input(f.window, ">open graph");
    cx.run_until_parked();
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn toggles_change_the_visible_edge_set(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-toggles", &notes());
    open_graph(cx, &f);
    let kinds = drawn_kinds(cx, &f);
    assert!(
        kinds.contains(&EdgeKind::Folder),
        "folders are edges by default"
    );
    assert!(kinds.contains(&EdgeKind::Tag));
    assert!(kinds.contains(&EdgeKind::Link));
    let all = kinds.len();

    // Folders off: the folder edges are gone.
    with_ws(cx, &f, |ws, _, cx| {
        ws.graph_toggle_layer(Layer::Folders, cx)
    });
    settle(cx, &f);
    let kinds = drawn_kinds(cx, &f);
    assert!(!kinds.contains(&EdgeKind::Folder));
    assert!(kinds.len() < all);
    with_ws(cx, &f, |ws, _, _| {
        assert!(!ws.graph.folders);
        let d = ws.graph.data.as_ref().unwrap();
        assert!(d.graph.nodes.iter().all(|n| n.kind != NodeKind::Folder));
    });

    // Tags off.
    with_ws(cx, &f, |ws, _, cx| ws.graph_toggle_layer(Layer::Tags, cx));
    settle(cx, &f);
    assert!(!drawn_kinds(cx, &f).contains(&EdgeKind::Tag));

    // Ghosts off: the unresolved link and its node disappear.
    let has_ghost = |cx: &mut TestAppContext| {
        with_ws(cx, &f, |ws, _, _| {
            let d = ws.graph.data.as_ref().unwrap();
            d.graph
                .nodes
                .iter()
                .zip(&ws.graph.vis)
                .any(|(n, v)| *v && n.kind == NodeKind::Ghost)
        })
    };
    assert!(has_ghost(cx));
    with_ws(cx, &f, |ws, _, cx| ws.graph_toggle_layer(Layer::Ghosts, cx));
    settle(cx, &f);
    assert!(!has_ghost(cx));

    // Only connected: Delta and Echo have no edge once folders are off.
    let shown = |cx: &mut TestAppContext, rel: &str| {
        let i = node_ix(cx, &f, rel);
        with_ws(cx, &f, |ws, _, _| ws.graph.vis[i])
    };
    assert!(!shown(cx, "Delta.md"), "orphans are hidden by default");
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_only_connected(false, cx));
    assert!(shown(cx, "Delta.md"), "unless only connected is turned off");

    // The colour toggle cycles the mode.
    with_ws(cx, &f, |ws, _, cx| ws.graph_cycle_color(cx));
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.graph.color, ColorMode::Tag)
    });
}

#[gpui_kit::test]
fn the_folder_filter_shows_one_top_level_folder(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-folder", &notes());
    open_graph(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.graph_toggle_folder_menu(cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, cx| {
        assert!(ws.graph.folder_menu);
        let folders = ws.graph.data.as_ref().unwrap().folders.clone();
        assert_eq!(folders, vec!["Arch", "Meet"]);
        ws.graph_set_folder(Some("Arch".into()), cx);
    });
    let (alpha, charlie) = (
        node_ix(cx, &f, "Arch/Alpha.md"),
        node_ix(cx, &f, "Meet/Charlie.md"),
    );
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.graph.vis[alpha]);
        assert!(!ws.graph.vis[charlie]);
        assert!(!ws.graph.folder_menu, "choosing closes the menu");
    });
}

#[gpui_kit::test]
fn selecting_a_node_shows_its_card_and_open_navigates(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-select", &notes());
    open_graph(cx, &f);
    let bravo = node_ix(cx, &f, "Arch/Bravo.md");
    let p = at(cx, &f, bravo);

    // Hover lights the neighbourhood.
    with_ws(cx, &f, |ws, _, cx| ws.graph_pointer_move(p, false, cx));
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.graph.hovered, Some(bravo)));

    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down(p, 1, window, cx)
    });
    with_ws(cx, &f, |ws, _, cx| ws.graph_pointer_up(cx));
    draw(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.graph.selected, Some(bravo))
    });
    with_ws(cx, &f, |ws, _, _| {
        let d = ws.graph.data.as_ref().unwrap();
        assert_eq!(d.backlinks[bravo], 1, "Alpha links to Bravo");
        assert_eq!(d.graph.nodes[bravo].label, "Bravo");
    });

    // The Open button on the card.
    with_ws(cx, &f, |ws, window, cx| {
        // The card's Open button.
        let i = ws.graph.selected.expect("selected");
        ws.graph_open_node(i, window, cx)
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("Arch/Bravo.md"));
    });

    // Double click opens too; so does Enter on the selection.
    open_graph(cx, &f);
    let alpha = node_ix(cx, &f, "Arch/Alpha.md");
    let p = at(cx, &f, alpha);
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down(p, 2, window, cx)
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.rel.as_deref(), Some("Arch/Alpha.md"))
    });
    open_graph(cx, &f);
    let charlie = node_ix(cx, &f, "Meet/Charlie.md");
    let p = at(cx, &f, charlie);
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down(p, 1, window, cx)
    });
    with_ws(cx, &f, |ws, _, cx| ws.graph_pointer_up(cx));
    cx.simulate_keystrokes(f.window, "enter");
    cx.run_until_parked();
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.rel.as_deref(), Some("Meet/Charlie.md"))
    });
}

#[gpui_kit::test]
fn the_search_box_focuses_a_node_and_the_keys_work(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-search", &notes());
    open_graph(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph
            .search
            .update(cx, |s, cx| s.set_value("charl".to_string(), window, cx));
        ws.graph_search(false, window, cx);
    });
    let charlie = node_ix(cx, &f, "Meet/Charlie.md");
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.graph.selected, Some(charlie), "fuzzy by title");
        let vp = ws.graph.viewport();
        let d = ws.graph.data.as_ref().unwrap();
        let c = geometry::to_view(ws.graph.cam, d.positions()[charlie]);
        assert!(
            (c[0] - vp.w / 2.0).abs() < 1.0 && (c[1] - vp.h / 2.0).abs() < 1.0,
            "centred"
        );
    });

    // Enter in the box hands the keyboard to the graph; Esc clears; 0 fits.
    with_ws(cx, &f, |ws, window, cx| ws.graph_search(true, window, cx));
    cx.simulate_keystrokes(f.window, "escape");
    with_ws(cx, &f, |ws, _, _| assert_eq!(ws.graph.selected, None));
    with_ws(cx, &f, |ws, _, _| ws.graph.cam.zoom = 3.0);
    cx.simulate_keystrokes(f.window, "0");
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.graph.cam.zoom < 3.0, "0 fits the whole graph again")
    });
}

#[gpui_kit::test]
fn arrow_keys_move_the_selection_towards_that_side(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-arrows", &notes());
    open_graph(cx, &f);
    let alpha = node_ix(cx, &f, "Arch/Alpha.md");
    with_ws(cx, &f, |ws, _, _| ws.graph.selected = Some(alpha));
    for (key, dir) in [
        ("left", Dir::Left),
        ("right", Dir::Right),
        ("up", Dir::Up),
        ("down", Dir::Down),
    ] {
        with_ws(cx, &f, |ws, _, _| ws.graph.selected = Some(alpha));
        cx.simulate_keystrokes(f.window, key);
        with_ws(cx, &f, |ws, _, _| {
            let d = ws.graph.data.as_ref().unwrap();
            let (a, b) = (
                d.positions()[alpha],
                d.positions()[ws.graph.selected.unwrap()],
            );
            let ok = match dir {
                Dir::Left => b.0 <= a.0,
                Dir::Right => b.0 >= a.0,
                Dir::Up => b.1 <= a.1,
                Dir::Down => b.1 >= a.1,
            };
            assert!(ok, "{key}: {a:?} -> {b:?}");
        });
    }
}

#[gpui_kit::test]
fn dragging_pins_a_node_and_the_background_pans(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-drag", &notes());
    open_graph(cx, &f);
    let alpha = node_ix(cx, &f, "Arch/Alpha.md");
    let p = at(cx, &f, alpha);
    let to = [p[0] + 60.0, p[1] + 40.0];
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down(p, 1, window, cx);
        ws.graph_pointer_move([p[0] + 1.0, p[1]], true, cx);
        ws.graph_pointer_move(to, true, cx);
        ws.graph_pointer_up(cx);
    });
    with_ws(cx, &f, |ws, _, _| {
        let d = ws.graph.data.as_ref().unwrap();
        let got = geometry::to_view(ws.graph.cam, d.positions()[alpha]);
        assert!(
            (got[0] - to[0]).abs() < 0.5 && (got[1] - to[1]).abs() < 0.5,
            "{got:?}"
        );
        assert_eq!(ws.graph.selected, Some(alpha));
    });

    // Drag the empty background: the camera follows the pointer.
    let before = with_ws(cx, &f, |ws, _, _| ws.graph.cam);
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down([2.0, 2.0], 1, window, cx);
        ws.graph_pointer_move([42.0, 22.0], true, cx);
        ws.graph_pointer_up(cx);
    });
    let after = with_ws(cx, &f, |ws, _, _| ws.graph.cam);
    assert!((before.x - after.x - 40.0 / before.zoom).abs() < 1e-6);
    assert!((before.y - after.y - 20.0 / before.zoom).abs() < 1e-6);
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.graph.selected, Some(alpha), "a drag does not deselect")
    });
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_pointer_down([2.0, 2.0], 1, window, cx);
        ws.graph_pointer_up(cx);
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(
            ws.graph.selected, None,
            "a click on the background deselects"
        )
    });

    // Wheel zoom keeps the point under the pointer.
    let w0 = with_ws(cx, &f, |ws, _, _| {
        geometry::to_world(ws.graph.cam, [100.0, 80.0])
    });
    with_ws(cx, &f, |ws, _, cx| ws.graph_zoom([100.0, 80.0], 1.5, cx));
    with_ws(cx, &f, |ws, _, _| {
        let w1 = geometry::to_world(ws.graph.cam, [100.0, 80.0]);
        assert!((w0.0 - w1.0).abs() < 1e-3 && (w0.1 - w1.1).abs() < 1e-3);
        assert!(ws.graph.cam.zoom > before.zoom);
    });
}

#[gpui_kit::test]
fn reduced_motion_keeps_the_neighbours_still_while_a_node_is_dragged(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-motion", &notes());
    open_graph(cx, &f);
    let alpha = node_ix(cx, &f, "Arch/Alpha.md");
    let positions = |cx: &mut TestAppContext| {
        with_ws(cx, &f, |ws, _, _| {
            ws.graph.data.as_ref().unwrap().positions().to_vec()
        })
    };
    let drag = |cx: &mut TestAppContext| {
        let p = at(cx, &f, alpha);
        with_ws(cx, &f, |ws, window, cx| {
            ws.graph_pointer_down(p, 1, window, cx);
            ws.graph_pointer_move([p[0] + 80.0, p[1] + 5.0], true, cx);
            ws.graph_pointer_up(cx);
        });
    };

    with_ws(cx, &f, |ws, _, _| ws.graph.reduced_motion = true);
    let before = positions(cx);
    drag(cx);
    let after = positions(cx);
    let moved: Vec<usize> = (0..before.len())
        .filter(|&i| before[i] != after[i])
        .collect();
    assert_eq!(moved, vec![alpha], "only the dragged node moves");

    with_ws(cx, &f, |ws, _, _| ws.graph.reduced_motion = false);
    let before = positions(cx);
    drag(cx);
    let after = positions(cx);
    assert!(
        (0..before.len()).any(|i| i != alpha && before[i] != after[i]),
        "without the setting the neighbours follow"
    );
}

#[gpui_kit::test]
fn an_orphan_is_linked_with_exactly_one_related_line(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-orphan", &notes());
    open_graph(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_tab(Tab::Orphans, cx));
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        let paths: Vec<&str> = ws.graph.orphans.iter().map(|o| o.path.as_str()).collect();
        assert!(
            paths.contains(&"Delta.md") && paths.contains(&"Echo.md"),
            "{paths:?}"
        );
        assert!(!paths.contains(&"Arch/Alpha.md"), "Alpha has a link");
    });

    let before: Vec<(&str, String)> = notes().iter().map(|(r, _)| (*r, read(&f, r))).collect();
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_open_picker("Delta.md", window, cx);
        ws.graph_picker_query("alph", cx);
    });
    draw(cx, &f);
    with_ws(cx, &f, |ws, window, cx| {
        let items = ws.graph.picker.as_ref().unwrap().items.clone();
        assert_eq!(items.first().map(String::as_str), Some("Arch/Alpha.md"));
        ws.graph_pick("Arch/Alpha.md", window, cx);
    });
    cx.run_until_parked();

    // Byte level: Delta only grew by a `## Related` section with one link.
    let after = read(&f, "Delta.md");
    assert_eq!(
        after,
        glyphdex_graph::accept::accept_related(DELTA, "Alpha", None)
    );
    assert!(after.starts_with(DELTA));
    assert_eq!(&after[DELTA.len()..], "\n## Related\n- [[Alpha]]\n");
    assert_eq!(after.matches("[[").count(), 1);
    for (rel, text) in before.iter().filter(|(r, _)| *r != "Delta.md") {
        assert_eq!(read(&f, rel), *text, "{rel} must not change");
    }
    assert!(
        !f.dir.join(".glyphdex").exists(),
        "nothing else was written"
    );

    // Linking the same pair again changes nothing.
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_link("Delta.md", "Arch/Alpha.md", window, cx)
    });
    assert_eq!(read(&f, "Delta.md"), after);

    // The lists follow: Delta is no longer an orphan.
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        assert!(ws.graph.orphans.iter().all(|o| o.path != "Delta.md"));
        assert!(ws.graph.orphans.iter().any(|o| o.path == "Echo.md"));
    });
}

#[gpui_kit::test]
fn a_ghost_is_listed_and_create_note_makes_the_note(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-ghost", &notes());
    open_graph(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_tab(Tab::Ghosts, cx));
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        let rows = &ws.graph.ghost_rows;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].target, "Ghosty");
        assert_eq!(rows[0].referenced_by, vec!["Arch/Bravo.md"]);
    });
    let others: Vec<(&str, String)> = notes().iter().map(|(r, _)| (*r, read(&f, r))).collect();
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_create_ghost("Ghosty", window, cx)
    });
    settle(cx, &f);
    assert_eq!(read(&f, "Ghosty.md"), "", "an empty note, like a new one");
    for (rel, text) in &others {
        assert_eq!(read(&f, rel), *text);
    }
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.view, View::Note);
        assert_eq!(ws.session.rel.as_deref(), Some("Ghosty.md"));
        assert!(ws.graph.ghost_rows.is_empty(), "the target resolves now");
    });
}

#[gpui_kit::test]
fn the_local_graph_panel_follows_the_open_note(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-local", &notes());
    with_ws(cx, &f, |ws, window, cx| {
        let i = ws
            .files
            .iter()
            .position(|f| f.rel == "Arch/Alpha.md")
            .unwrap();
        ws.open(i, window, cx);
    });
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        let l = ws.graph.local.as_ref().expect("local graph computed");
        assert_eq!(l.key, ("Arch/Alpha.md".to_string(), 1));
        let labels: Vec<&str> = l
            .data
            .graph
            .nodes
            .iter()
            .map(|n| n.label.as_str())
            .collect();
        assert_eq!(labels[0], "Alpha");
        assert!(labels.contains(&"Bravo"));
        assert!(!labels.contains(&"Ghosty"), "two hops away");
        assert!(
            matches!(ws.graph.sim, Sim::Ready(_)),
            "related notes computed"
        );
    });

    // Depth 2 reaches the ghost.
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_depth(2, cx));
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, _| {
        let l = ws.graph.local.as_ref().unwrap();
        assert_eq!(l.key.1, 2);
        assert!(l.data.graph.nodes.iter().any(|n| n.label == "Ghosty"));
    });

    // Clicking a neighbour in the panel navigates.
    let target = with_ws(cx, &f, |ws, _, _| {
        let l = ws.graph.local.as_ref().unwrap();
        let b = ws.graph.local_bounds.get();
        let d = &l.data;
        let vis = vec![true; d.graph.nodes.len()];
        let vp = geometry::Viewport {
            w: f64::from(f32::from(b.size.width)),
            h: f64::from(f32::from(b.size.height)),
        };
        let cam = geometry::fit_camera(d.positions(), &vis, vp);
        let i = d
            .graph
            .nodes
            .iter()
            .position(|n| n.label == "Bravo")
            .unwrap();
        let v = geometry::to_view(cam, d.positions()[i]);
        point(b.origin.x + px(v[0] as f32), b.origin.y + px(v[1] as f32))
    });
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_local_click(target, window, cx)
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.rel.as_deref(), Some("Arch/Bravo.md"))
    });
}

#[gpui_kit::test]
fn opening_the_graph_changes_no_file_and_a_vault_change_rebuilds_it(cx: &mut TestAppContext) {
    let f = setup(cx, "gv-bytes", &notes());
    let before: Vec<(&str, String)> = notes().iter().map(|(r, _)| (*r, read(&f, r))).collect();
    open_graph(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_tab(Tab::Orphans, cx));
    settle(cx, &f);
    with_ws(cx, &f, |ws, _, cx| ws.graph_set_tab(Tab::Graph, cx));
    settle(cx, &f);
    for (rel, text) in &before {
        assert_eq!(read(&f, rel), *text, "{rel}");
    }
    assert!(!f.dir.join(".glyphdex").exists());

    // A note appears on disk: the watcher path marks the graph stale and the
    // page rebuilds with it.
    fs::write(f.dir.join("Foxtrot.md"), "new [[Echo]]\n").unwrap();
    with_ws(cx, &f, |ws, window, cx| {
        ws.handle_vault_events(
            &[glyphdex_core::vault::VaultEvent::Changed(
                "Foxtrot.md".into(),
            )],
            window,
            cx,
        )
    });
    settle(cx, &f);
    let _ = node_ix(cx, &f, "Foxtrot.md");
}

#[gpui_kit::test]
fn the_card_lists_the_neighbouring_notes_and_each_opens(cx: &mut TestAppContext) {
    use crate::workspace::graph_page::card_notes;
    let f = setup(cx, "gv-card-notes", &notes());
    open_graph(cx, &f);
    let alpha = node_ix(cx, &f, "Arch/Alpha.md");
    let bravo = node_ix(cx, &f, "Arch/Bravo.md");
    let arch_folder = with_ws(cx, &f, |ws, _, _| {
        let d = ws.graph.data.as_ref().unwrap();
        d.graph
            .nodes
            .iter()
            .position(|n| n.kind == NodeKind::Folder && n.label == "Arch")
            .expect("the Arch folder node")
    });
    with_ws(cx, &f, |ws, _, _| {
        let d = ws.graph.data.as_ref().unwrap();
        // A note lists the notes it links to or is linked from, not folders.
        let (linked, more) = card_notes(d, alpha, 12);
        assert_eq!(linked, vec![(bravo, "Bravo".to_string())]);
        assert_eq!(more, 0);
        // A folder lists its notes, sorted by title, and the cap counts the rest.
        let (linked, more) = card_notes(d, arch_folder, 12);
        let labels: Vec<_> = linked.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(labels, ["Alpha", "Bravo"]);
        assert_eq!(more, 0);
        let (linked, more) = card_notes(d, arch_folder, 1);
        assert_eq!((linked.len(), more), (1, 1));
    });
    // Clicking a listed note opens it.
    with_ws(cx, &f, |ws, window, cx| {
        ws.graph_open_node(bravo, window, cx)
    });
    with_ws(cx, &f, |ws, _, _| {
        assert_eq!(ws.session.rel.as_deref(), Some("Arch/Bravo.md"))
    });
}

#[gpui_kit::test]
fn the_nav_rail_reaches_every_page(cx: &mut TestAppContext) {
    let f = setup(cx, "nav-rail", &notes());
    for (open, want) in [
        (0, View::Graph),
        (1, View::Suggestions),
        (2, View::Review),
        (3, View::Weekly),
        (4, View::Insights),
    ] {
        with_ws(cx, &f, |ws, window, cx| {
            let items = ws.rail_views();
            assert_eq!(
                items,
                [
                    View::Graph,
                    View::Suggestions,
                    View::Review,
                    View::Weekly,
                    View::Insights
                ]
            );
            ws.rail_open(items[open], window, cx)
        });
        settle(cx, &f);
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, want));
    }
}
