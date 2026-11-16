//! Editing model: each command, undo/redo round trips, binding on edit.

use glyphdex_draw::binding::global_points;
use glyphdex_draw::edit::{ChangeKind, Command, Editor, Handle, ZOrder};
use glyphdex_draw::schema::{Drawing, Element};

fn els(ed: &Editor) -> Vec<Element> {
    ed.scene.drawing.elements.clone()
}

/// Two rectangles A (0,0,100x60) and B (300,0,100x60), arrow A -> B, bound.
fn diagram() -> (Editor, String, String, String) {
    let mut ed = Editor::new(Drawing::default());
    let a = ed.create_shape("rectangle", 0.0, 0.0, 100.0, 60.0).unwrap();
    let b = ed
        .create_shape("rectangle", 300.0, 0.0, 100.0, 60.0)
        .unwrap();
    let arrow = ed
        .create_linear("arrow", [104.0, 30.0], [296.0, 30.0])
        .unwrap();
    (ed, a, b, arrow)
}

fn end_of(ed: &Editor, arrow: &str) -> [f64; 2] {
    *global_points(ed.scene.get(arrow).unwrap()).last().unwrap()
}

#[test]
fn creating_an_arrow_binds_both_ends() {
    let (ed, a, b, arrow) = diagram();
    let ar = ed.scene.get(&arrow).unwrap();
    assert_eq!(ar.start_binding.as_ref().unwrap().element_id, a);
    assert_eq!(ar.end_binding.as_ref().unwrap().element_id, b);
    for s in [&a, &b] {
        let bound = ed.scene.get(s).unwrap().bound_elements.as_ref().unwrap();
        assert!(bound.iter().any(|x| x.id == arrow && x.kind == "arrow"));
    }
    // Snapped to the binding gap (distance from the outline, at least 1).
    assert!(end_of(&ed, &arrow)[0] < 300.0);
}

#[test]
fn move_then_undo_restores_the_exact_scene_and_redo_replays_it() {
    let (mut ed, a, _, arrow) = diagram();
    let before = els(&ed);
    ed.selection = vec![a.clone()];
    ed.move_selection(40.0, 25.0).unwrap();
    let after = els(&ed);
    assert_ne!(before, after);
    // The bound arrow followed the shape.
    assert!(global_points(ed.scene.get(&arrow).unwrap())[0][1] > 30.0);
    let d = ed.undo().unwrap();
    assert_eq!(d.kind, ChangeKind::Undo);
    assert_eq!(els(&ed), before);
    ed.redo().unwrap();
    assert_eq!(els(&ed), after);
}

#[test]
fn drag_ticks_merge_into_one_entry_until_the_gesture_ends() {
    let (mut ed, a, _, _) = diagram();
    let before = els(&ed);
    ed.selection = vec![a];
    for _ in 0..5 {
        ed.move_selection(3.0, 0.0).unwrap();
    }
    ed.end_gesture();
    ed.move_selection(0.0, 7.0).unwrap();
    ed.undo().unwrap(); // second gesture only
    assert_ne!(els(&ed), before);
    ed.undo().unwrap(); // the whole first drag
    assert_eq!(els(&ed), before);
}

#[test]
fn a_noop_records_nothing() {
    let (mut ed, a, _, _) = diagram();
    ed.selection = vec![a];
    assert!(ed.move_selection(0.0, 0.0).unwrap().is_none());
}

#[test]
fn moving_a_shape_moves_its_label_and_arrow_labels_follow_reroute() {
    let (mut ed, a, b, arrow) = diagram();
    let sl = ed.add_label(&a, "start").unwrap();
    let al = ed.add_label(&arrow, "go").unwrap();
    let (a0, l0) = (ed.scene.get(&a).unwrap().x, ed.scene.get(&sl).unwrap().x);
    ed.selection = vec![b.clone()];
    ed.move_selection(0.0, 100.0).unwrap();
    // Arrow label sits on the new midpoint.
    let ar = ed.scene.get(&arrow).unwrap();
    let l = ed.scene.get(&al).unwrap();
    let mid = glyphdex_draw::label::arrow_midpoint(ar).unwrap();
    assert!((l.x + l.width / 2.0 - mid[0]).abs() < 1e-9);
    assert!((l.y + l.height / 2.0 - mid[1]).abs() < 1e-9);
    // Shape A and its label did not move.
    assert_eq!(ed.scene.get(&a).unwrap().x, a0);
    assert_eq!(ed.scene.get(&sl).unwrap().x, l0);
    ed.selection = vec![a.clone()];
    ed.move_selection(10.0, 0.0).unwrap();
    assert_eq!(ed.scene.get(&sl).unwrap().x, l0 + 10.0);
}

#[test]
fn moving_an_arrow_away_unbinds_it_but_moving_with_its_shapes_keeps_binding() {
    let (mut ed, a, b, arrow) = diagram();
    ed.selection = vec![arrow.clone()];
    ed.move_selection(0.0, 200.0).unwrap();
    let ar = ed.scene.get(&arrow).unwrap();
    assert!(ar.start_binding.is_none() && ar.end_binding.is_none());
    assert!(
        ed.scene
            .get(&a)
            .unwrap()
            .bound_elements
            .as_ref()
            .unwrap()
            .is_empty(),
        "back reference removed"
    );
    ed.undo().unwrap();
    ed.selection = vec![a, b, arrow.clone()];
    ed.end_gesture();
    ed.move_selection(0.0, 200.0).unwrap();
    let ar = ed.scene.get(&arrow).unwrap();
    assert!(ar.start_binding.is_some() && ar.end_binding.is_some());
}

#[test]
fn resize_handles_and_aspect_lock() {
    let mut ed = Editor::new(Drawing::default());
    let r = ed
        .create_shape("rectangle", 100.0, 100.0, 100.0, 50.0)
        .unwrap();
    let before = els(&ed);
    ed.resize(&r, Handle::E, 20.0, 0.0, false).unwrap();
    let e = ed.scene.get(&r).unwrap();
    assert_eq!((e.x, e.width, e.height), (100.0, 120.0, 50.0));
    ed.resize(&r, Handle::NW, -10.0, -5.0, false).unwrap();
    let e = ed.scene.get(&r).unwrap();
    assert_eq!((e.x, e.y, e.width, e.height), (90.0, 95.0, 130.0, 55.0));
    ed.end_gesture();
    ed.resize(&r, Handle::SE, 30.0, 0.0, true).unwrap();
    let e = ed.scene.get(&r).unwrap();
    assert!((e.width / e.height - 130.0 / 55.0).abs() < 1e-9);
    ed.end_gesture();
    ed.resize(&r, Handle::S, 0.0, 11.0, true).unwrap();
    let e = ed.scene.get(&r).unwrap();
    assert!((e.width / e.height - 130.0 / 55.0).abs() < 1e-6);
    while ed.undo().is_some() {}
    // Undo of the create is included: scene is empty again.
    assert!(ed.scene.drawing.elements.is_empty());
    assert!(before.len() == 1);
}

#[test]
fn resize_reroutes_arrows_and_clamps_to_minimum() {
    let (mut ed, a, _, arrow) = diagram();
    let start0 = global_points(ed.scene.get(&arrow).unwrap())[0];
    ed.resize(&a, Handle::E, 60.0, 0.0, false).unwrap();
    let start1 = global_points(ed.scene.get(&arrow).unwrap())[0];
    assert!(start1[0] > start0[0] + 50.0, "{start0:?} -> {start1:?}");
    ed.resize(&a, Handle::E, -1000.0, 0.0, false).unwrap();
    assert_eq!(ed.scene.get(&a).unwrap().width, 1.0);
}

#[test]
fn delete_unbinds_arrows_removes_labels_and_undoes() {
    let (mut ed, a, b, arrow) = diagram();
    let lbl = ed.add_label(&a, "hello").unwrap();
    let before = els(&ed);
    ed.selection = vec![a.clone()];
    ed.delete_selection().unwrap();
    assert!(ed.scene.get(&a).unwrap().is_deleted);
    assert!(ed.scene.get(&lbl).unwrap().is_deleted);
    assert!(ed.scene.get(&arrow).unwrap().start_binding.is_none());
    assert!(ed.scene.get(&arrow).unwrap().end_binding.is_some());
    assert!(ed.selection.is_empty());
    ed.undo().unwrap();
    assert_eq!(els(&ed), before);
    // Deleting the arrow clears the back reference on its shapes.
    ed.selection = vec![arrow.clone()];
    ed.delete_selection().unwrap();
    assert!(
        ed.scene
            .get(&b)
            .unwrap()
            .bound_elements
            .as_ref()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn z_order_commands() {
    let mut ed = Editor::new(Drawing::default());
    let ids: Vec<String> = (0..4)
        .map(|i| {
            ed.create_shape("rectangle", i as f64 * 10.0, 0.0, 5.0, 5.0)
                .unwrap()
        })
        .collect();
    let order = |ed: &Editor| -> Vec<usize> {
        ed.scene
            .drawing
            .elements
            .iter()
            .map(|e| ids.iter().position(|i| *i == e.id).unwrap())
            .collect()
    };
    ed.selection = vec![ids[0].clone()];
    ed.reorder_selection(ZOrder::ToFront).unwrap();
    assert_eq!(order(&ed), vec![1, 2, 3, 0]);
    ed.reorder_selection(ZOrder::Backward).unwrap();
    assert_eq!(order(&ed), vec![1, 2, 0, 3]);
    ed.reorder_selection(ZOrder::ToBack).unwrap();
    assert_eq!(order(&ed), vec![0, 1, 2, 3]);
    ed.reorder_selection(ZOrder::Forward).unwrap();
    assert_eq!(order(&ed), vec![1, 0, 2, 3]);
    ed.undo().unwrap();
    assert_eq!(order(&ed), vec![0, 1, 2, 3]);
    // Index stays consistent after reordering and undo.
    for id in &ids {
        assert_eq!(&ed.scene.get(id).unwrap().id, id);
    }
}

#[test]
fn dragging_an_arrow_end_binds_near_a_shape_and_unbinds_away_from_it() {
    let (mut ed, _, b, arrow) = diagram();
    let c = ed
        .create_shape("ellipse", 300.0, 200.0, 100.0, 60.0)
        .unwrap();
    // Drop the end 10 px outside the ellipse: within the binding gap.
    ed.drag_arrow_end(&arrow, false, [350.0, 190.0]).unwrap();
    ed.end_gesture();
    let ar = ed.scene.get(&arrow).unwrap();
    assert_eq!(ar.end_binding.as_ref().unwrap().element_id, c);
    let bound_b = ed.scene.get(&b).unwrap().bound_elements.as_ref().unwrap();
    assert!(
        !bound_b.iter().any(|x| x.id == arrow),
        "unbound from old shape"
    );
    assert!(
        ed.scene
            .get(&c)
            .unwrap()
            .bound_elements
            .as_ref()
            .unwrap()
            .iter()
            .any(|x| x.id == arrow)
    );
    // Far from everything: unbound.
    ed.drag_arrow_end(&arrow, false, [700.0, 700.0]).unwrap();
    assert!(ed.scene.get(&arrow).unwrap().end_binding.is_none());
    ed.undo().unwrap();
    assert_eq!(
        ed.scene
            .get(&arrow)
            .unwrap()
            .end_binding
            .as_ref()
            .unwrap()
            .element_id,
        c
    );
}

#[test]
fn labels_grow_the_container_and_text_edits_auto_grow() {
    let mut ed = Editor::new(Drawing::default());
    let r = ed
        .create_shape("rectangle", 100.0, 100.0, 40.0, 20.0)
        .unwrap();
    let l = ed.add_label(&r, "a long label").unwrap();
    let (rr, ll) = (ed.scene.get(&r).unwrap(), ed.scene.get(&l).unwrap());
    assert!(rr.width >= ll.width + 10.0 && rr.height >= ll.height + 10.0);
    // Label centered, and the shape grew around its old center.
    assert!((ll.x + ll.width / 2.0 - (rr.x + rr.width / 2.0)).abs() < 1e-9);
    assert!((rr.x + rr.width / 2.0 - 120.0).abs() < 1e-9);
    let w0 = rr.width;
    ed.set_text(&l, "a much much longer label").unwrap();
    assert!(ed.scene.get(&r).unwrap().width > w0);
    ed.set_text(&l, "").unwrap();
    assert!(ed.scene.get(&l).unwrap().is_deleted);
    assert!(
        ed.scene
            .get(&r)
            .unwrap()
            .bound_elements
            .as_ref()
            .unwrap()
            .is_empty()
    );
    assert!(ed.add_label(&l, "x").is_err(), "text cannot be a container");
}

#[test]
fn free_text_grows_from_its_anchor() {
    let mut ed = Editor::new(Drawing::default());
    let t = ed.create_text(10.0, 10.0, "hi").unwrap();
    let w0 = ed.scene.get(&t).unwrap().width;
    ed.set_text(&t, "hello world").unwrap();
    let e = ed.scene.get(&t).unwrap();
    assert_eq!(e.x, 10.0);
    assert!(e.width > w0);
}

#[test]
fn hit_testing_and_selection() {
    let (mut ed, a, b, arrow) = diagram();
    let l = ed.add_label(&a, "x").unwrap();
    // Unfilled rectangle: the stroke hits, the empty interior does not.
    let ra = ed.scene.get(&a).unwrap().clone();
    assert_eq!(ed.hit_test([ra.x, ra.y + 10.0], 3.0), Some(a.clone()));
    assert_eq!(ed.hit_test([ra.x + 20.0, ra.y + 5.0], 1.0), None);
    // The label resolves to its container.
    let lab = ed.scene.get(&l).unwrap().clone();
    assert_eq!(
        ed.hit_test([lab.x + 1.0, lab.y + 1.0], 1.0),
        Some(a.clone())
    );
    // Arrow: distance to the path, tolerance respected.
    let mid = [200.0, 30.0];
    assert_eq!(
        ed.hit_test([mid[0], mid[1] + 2.0], 3.0),
        Some(arrow.clone())
    );
    assert_eq!(ed.hit_test([mid[0], mid[1] + 20.0], 3.0), None);
    // Selection: click, toggle, marquee, select all.
    ed.select_at([ra.x, ra.y + 10.0], 3.0, false);
    assert_eq!(ed.selection, vec![a.clone()]);
    ed.select_at([mid[0], mid[1]], 3.0, true);
    assert_eq!(ed.selection, vec![a.clone(), arrow.clone()]);
    ed.select_at([mid[0], mid[1]], 3.0, true);
    assert_eq!(ed.selection, vec![a.clone()]);
    ed.select_rect([-10.0, -10.0], [410.0, 70.0], false);
    assert_eq!(ed.selection.len(), 3, "A, B and the arrow (not the label)");
    ed.select_rect([-10.0, -10.0], [150.0, 70.0], false);
    assert_eq!(ed.selection, vec![a.clone()]);
    ed.select_all();
    assert!(ed.selection.contains(&b) && !ed.selection.contains(&l));
    ed.select_at([900.0, 900.0], 3.0, false);
    assert!(ed.selection.is_empty());
}

#[test]
fn topmost_filled_element_wins() {
    let mut ed = Editor::new(Drawing::default());
    let bottom = ed
        .create_shape("rectangle", 0.0, 0.0, 100.0, 100.0)
        .unwrap();
    let top = ed
        .create_shape("rectangle", 20.0, 20.0, 50.0, 50.0)
        .unwrap();
    for id in [&bottom, &top] {
        ed.scene.get_mut(id).unwrap().background_color = Some("#ff0000".into());
    }
    assert_eq!(ed.hit_test([40.0, 40.0], 2.0), Some(top.clone()));
    ed.selection = vec![top];
    ed.reorder_selection(ZOrder::ToBack).unwrap();
    assert_eq!(ed.hit_test([40.0, 40.0], 2.0), Some(bottom));
}

/// Property style: a random command sequence undoes to the exact start and
/// redoes to the exact end.
#[test]
fn random_sequences_undo_and_redo_exactly() {
    let (mut ed, a, b, arrow) = diagram();
    let l = ed.add_label(&arrow, "x").unwrap();
    let start = els(&ed);
    let mut rng = 0x1234_5678_9abc_def1u64;
    let mut next = move |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n
    };
    let targets = [a.clone(), b.clone(), arrow.clone(), l];
    let mut steps = 0;
    for _ in 0..60 {
        let id = targets[next(4) as usize].clone();
        let (dx, dy) = (next(80) as f64 - 40.0, next(80) as f64 - 40.0);
        let cmd = match next(6) {
            0 => Command::Move {
                ids: vec![id],
                dx,
                dy,
            },
            1 => Command::Resize {
                id,
                handle: [Handle::N, Handle::SE, Handle::W, Handle::NE][next(4) as usize],
                dx,
                dy,
                keep_aspect: next(2) == 0,
            },
            2 => Command::Reorder {
                ids: vec![id],
                op: ZOrder::ToFront,
            },
            3 => Command::MoveArrowEnd {
                id: arrow.clone(),
                start: next(2) == 0,
                to: [dx * 5.0, dy * 5.0],
            },
            4 => Command::SetText {
                id: targets[3].clone(),
                text: "y".repeat(1 + next(12) as usize),
            },
            _ => Command::Move {
                ids: vec![id],
                dx: 0.0,
                dy: 0.0,
            },
        };
        if ed.execute(cmd).ok().flatten().is_some() {
            steps += 1;
        }
        ed.end_gesture();
    }
    assert!(steps > 20, "sequence did real work: {steps}");
    let end = els(&ed);
    for _ in 0..steps {
        ed.undo().unwrap();
    }
    assert_eq!(els(&ed), start);
    for _ in 0..steps {
        ed.redo().unwrap();
    }
    assert!(ed.redo().is_none());
    assert_eq!(els(&ed), end);
}

#[test]
fn unknown_ids_error_and_leave_the_scene_untouched() {
    let (mut ed, ..) = diagram();
    let before = els(&ed);
    assert!(
        ed.execute(Command::Delete {
            ids: vec!["nope".into()]
        })
        .is_err()
    );
    assert!(
        ed.execute(Command::SetText {
            id: "nope".into(),
            text: "x".into()
        })
        .is_err()
    );
    assert_eq!(els(&ed), before);
}

#[test]
fn change_descriptions_are_stable() {
    let (mut ed, a, ..) = diagram();
    ed.selection = vec![a.clone()];
    let d = ed.move_selection(5.0, 5.0).unwrap().unwrap();
    assert_eq!(d.label, "move");
    assert_eq!(d.kind, ChangeKind::Do);
    assert!(d.ids.contains(&a));
    let again = ed.move_selection(5.0, 5.0).unwrap().unwrap();
    assert!(again.merged);
    let u = ed.undo().unwrap();
    assert_eq!((u.label.as_str(), u.kind), ("move", ChangeKind::Undo));
}
