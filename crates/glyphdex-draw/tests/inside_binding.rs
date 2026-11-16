//! Arrows bind when they start or end inside a filled shape.

use glyphdex_draw::binding::{distance_to_shape, global_points};
use glyphdex_draw::edit::Editor;
use glyphdex_draw::schema::Drawing;

fn fill(ed: &mut Editor, id: &str) {
    ed.scene.get_mut(id).unwrap().background_color = Some("#ffc9c9".into());
}

fn start_of(ed: &Editor, id: &str) -> [f64; 2] {
    global_points(ed.scene.get(id).unwrap())[0]
}

fn end_of(ed: &Editor, id: &str) -> [f64; 2] {
    *global_points(ed.scene.get(id).unwrap()).last().unwrap()
}

#[test]
fn filled_shapes_bind_from_deep_inside_and_snap_to_the_outline() {
    for kind in ["rectangle", "ellipse", "diamond"] {
        let mut ed = Editor::new(Drawing::default());
        let a = ed.create_shape(kind, 0.0, 0.0, 200.0, 120.0).unwrap();
        fill(&mut ed, &a);
        // From the middle of the shape to a free point on the right.
        let arrow = ed
            .create_linear("arrow", [100.0, 60.0], [500.0, 60.0])
            .unwrap();
        let ar = ed.scene.get(&arrow).unwrap();
        assert_eq!(ar.start_binding.as_ref().unwrap().element_id, a, "{kind}");
        assert!(ar.end_binding.is_none());
        let s = start_of(&ed, &arrow);
        let shape = ed.scene.get(&a).unwrap();
        assert!(s[0] > 190.0, "{kind}: start left inside the shape {s:?}");
        let d = distance_to_shape(shape, s);
        assert!((0.0..4.0).contains(&d), "{kind}: gap {d}");
        assert!(
            ed.scene
                .get(&a)
                .unwrap()
                .bound_elements
                .as_ref()
                .unwrap()
                .iter()
                .any(|b| b.id == arrow)
        );
    }
}

#[test]
fn transparent_shapes_bind_only_near_the_outline() {
    let mut ed = Editor::new(Drawing::default());
    let a = ed
        .create_shape("rectangle", 0.0, 0.0, 200.0, 120.0)
        .unwrap();
    let inside = ed
        .create_linear("arrow", [100.0, 60.0], [500.0, 60.0])
        .unwrap();
    assert!(ed.scene.get(&inside).unwrap().start_binding.is_none());
    assert_eq!(start_of(&ed, &inside), [100.0, 60.0]);
    let near = ed
        .create_linear("arrow", [204.0, 60.0], [500.0, 60.0])
        .unwrap();
    assert_eq!(
        ed.scene
            .get(&near)
            .unwrap()
            .start_binding
            .as_ref()
            .unwrap()
            .element_id,
        a
    );
}

#[test]
fn topmost_filled_shape_wins_when_shapes_overlap() {
    let mut ed = Editor::new(Drawing::default());
    let low = ed
        .create_shape("rectangle", 0.0, 0.0, 200.0, 200.0)
        .unwrap();
    let high = ed
        .create_shape("rectangle", 50.0, 50.0, 100.0, 100.0)
        .unwrap();
    fill(&mut ed, &low);
    fill(&mut ed, &high);
    let arrow = ed
        .create_linear("arrow", [100.0, 100.0], [600.0, 100.0])
        .unwrap();
    let b = ed.scene.get(&arrow).unwrap().start_binding.clone().unwrap();
    assert_eq!(b.element_id, high);
    // A point only inside the lower shape binds to it.
    let arrow2 = ed
        .create_linear("arrow", [20.0, 100.0], [600.0, 300.0])
        .unwrap();
    let b2 = ed
        .scene
        .get(&arrow2)
        .unwrap()
        .start_binding
        .clone()
        .unwrap();
    assert_eq!(b2.element_id, low);
}

#[test]
fn drag_arrow_end_into_a_filled_shape_binds_and_reroutes_onto_the_outline() {
    let mut ed = Editor::new(Drawing::default());
    let a = ed
        .create_shape("ellipse", 300.0, 0.0, 200.0, 120.0)
        .unwrap();
    fill(&mut ed, &a);
    let arrow = ed
        .create_linear("arrow", [0.0, 60.0], [250.0, 60.0])
        .unwrap();
    assert!(ed.scene.get(&arrow).unwrap().end_binding.is_none());
    ed.drag_arrow_end(&arrow, false, [400.0, 60.0]).unwrap();
    ed.end_gesture();
    let ar = ed.scene.get(&arrow).unwrap();
    assert_eq!(ar.end_binding.as_ref().unwrap().element_id, a);
    // Entered from the left: the end sits on the left outline, not inside.
    let e = end_of(&ed, &arrow);
    assert!(e[0] < 302.0 && e[0] > 280.0, "{e:?}");
    // Dragging back out unbinds.
    ed.drag_arrow_end(&arrow, false, [200.0, 60.0]).unwrap();
    assert!(ed.scene.get(&arrow).unwrap().end_binding.is_none());
}

#[test]
fn a_short_arrow_inside_one_filled_shape_does_not_bind_both_ends() {
    let mut ed = Editor::new(Drawing::default());
    let a = ed
        .create_shape("rectangle", 0.0, 0.0, 300.0, 200.0)
        .unwrap();
    fill(&mut ed, &a);
    let arrow = ed
        .create_linear("arrow", [50.0, 100.0], [250.0, 100.0])
        .unwrap();
    let ar = ed.scene.get(&arrow).unwrap();
    assert!(ar.start_binding.is_some() ^ ar.end_binding.is_some());
}
