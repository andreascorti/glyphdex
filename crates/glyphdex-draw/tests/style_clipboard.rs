//! Style patches, defaults, and copy/cut/paste/duplicate.

use glyphdex_draw::edit::{
    ChangeKind, Editor, FillStyle, Roundness, StrokeStyle, StylePatch, TextAlign,
};
use glyphdex_draw::schema::{Drawing, Element};
use serde_json::{Value, json};

fn els(ed: &Editor) -> Vec<Element> {
    ed.scene.drawing.elements.clone()
}

fn live(ed: &Editor) -> usize {
    ed.scene.live().count()
}

/// Rectangle with a label, ready to restyle.
fn labelled() -> (Editor, String, String) {
    let mut ed = Editor::new(Drawing::default());
    let r = ed.create_shape("rectangle", 0.0, 0.0, 200.0, 80.0).unwrap();
    let l = ed.add_label(&r, "hello").unwrap();
    ed.selection = vec![r.clone()];
    (ed, r, l)
}

// ---- style ---------------------------------------------------------------

#[test]
fn set_style_applies_shape_props_and_is_one_undoable_step() {
    let (mut ed, r, l) = labelled();
    let before = els(&ed);
    let patch = StylePatch {
        stroke_color: Some("#e03131".into()),
        background_color: Some("#ffc9c9".into()),
        fill_style: Some(FillStyle::CrossHatch),
        stroke_width: Some(4.0),
        stroke_style: Some(StrokeStyle::Dashed),
        opacity: Some(60.0),
        roundness: Some(Roundness::Sharp),
        ..Default::default()
    };
    ed.set_style(&patch).unwrap();
    let e = ed.scene.get(&r).unwrap();
    assert_eq!(e.stroke_color.as_deref(), Some("#e03131"));
    assert_eq!(e.background_color.as_deref(), Some("#ffc9c9"));
    assert_eq!(e.fill_style.as_deref(), Some("cross-hatch"));
    assert_eq!(e.stroke_width, Some(4.0));
    assert_eq!(e.stroke_style.as_deref(), Some("dashed"));
    assert_eq!(e.opacity, Some(60.0));
    assert!(!e.has_roundness());
    // The label follows stroke colour and opacity, nothing else.
    let t = ed.scene.get(&l).unwrap();
    assert_eq!(t.stroke_color.as_deref(), Some("#e03131"));
    assert_eq!(t.opacity, Some(60.0));
    assert_eq!(t.background_color.as_deref(), Some("transparent"));
    assert_eq!(t.stroke_width, Some(1.0));
    let after = els(&ed);

    let d = ed.undo().unwrap();
    assert_eq!((d.kind, d.label.as_str()), (ChangeKind::Undo, "set-style"));
    assert_eq!(els(&ed), before);
    // The whole patch was one entry: the previous step is the label add.
    assert_eq!(ed.undo().unwrap().label, "add-label");
    ed.redo().unwrap();
    ed.redo().unwrap();
    assert_eq!(els(&ed), after);
}

#[test]
fn set_style_undo_and_redo_round_trip_exactly() {
    let (mut ed, r, _) = labelled();
    let before = els(&ed);
    ed.set_style(&StylePatch {
        stroke_color: Some("#1971c2".into()),
        ..Default::default()
    })
    .unwrap();
    let after = els(&ed);
    assert_ne!(before, after);
    ed.undo().unwrap();
    assert_eq!(els(&ed), before);
    ed.redo().unwrap();
    assert_eq!(els(&ed), after);
    assert_eq!(
        ed.scene.get(&r).unwrap().stroke_color.as_deref(),
        Some("#1971c2")
    );
}

#[test]
fn roundness_uses_the_excalidraw_types_per_kind() {
    let mut ed = Editor::new(Drawing::default());
    let r = ed.create_shape("rectangle", 0.0, 0.0, 50.0, 50.0).unwrap();
    let d = ed.create_shape("diamond", 100.0, 0.0, 50.0, 50.0).unwrap();
    let a = ed
        .create_linear("arrow", [0.0, 200.0], [100.0, 200.0])
        .unwrap();
    ed.selection = vec![r.clone(), d.clone(), a.clone()];
    ed.set_style(&StylePatch {
        roundness: Some(Roundness::Sharp),
        ..Default::default()
    })
    .unwrap();
    assert!(ed.selection_style().roundness == Some(Roundness::Sharp));
    ed.set_style(&StylePatch {
        roundness: Some(Roundness::Round),
        ..Default::default()
    })
    .unwrap();
    let ty = |id: &str| ed.scene.get(id).unwrap().roundness.clone().unwrap()["type"].clone();
    assert_eq!(ty(&r), json!(3));
    assert_eq!(ty(&d), json!(2));
    assert_eq!(ty(&a), json!(2));
}

#[test]
fn font_size_regrows_the_container_for_its_label_and_undoes() {
    let mut ed = Editor::new(Drawing::default());
    let r = ed.create_shape("rectangle", 0.0, 0.0, 120.0, 50.0).unwrap();
    let l = ed.add_label(&r, "hello").unwrap();
    ed.selection = vec![r.clone()];
    let before = els(&ed);
    let (w0, h0) = {
        let c = ed.scene.get(&r).unwrap();
        (c.width, c.height)
    };
    ed.set_style(&StylePatch {
        font_size: Some(48.0),
        text_align: Some(TextAlign::Right),
        ..Default::default()
    })
    .unwrap();
    let t = ed.scene.get(&l).unwrap().clone();
    let c = ed.scene.get(&r).unwrap().clone();
    assert_eq!(t.font_size, Some(48.0));
    assert_eq!(t.text_align.as_deref(), Some("right"));
    // 5 chars * 48 * 0.6 = 144 wide, 60 high, plus 5 padding each side.
    assert!((t.width - 144.0).abs() < 1e-9 && (t.height - 60.0).abs() < 1e-9);
    assert!(
        c.width >= t.width + 10.0 && c.width > w0,
        "{} {}",
        c.width,
        w0
    );
    assert!(c.height >= t.height + 10.0 && c.height > h0);
    // Label stays centred in the grown container.
    assert!((t.x + t.width / 2.0 - (c.x + c.width / 2.0)).abs() < 1e-9);
    assert!((t.y + t.height / 2.0 - (c.y + c.height / 2.0)).abs() < 1e-9);
    ed.undo().unwrap();
    assert_eq!(els(&ed), before);
}

#[test]
fn font_size_on_free_text_remeasures_and_selection_style_reads_back() {
    let mut ed = Editor::new(Drawing::default());
    let t = ed.create_text(10.0, 10.0, "abcd").unwrap();
    ed.set_style(&StylePatch {
        font_size: Some(40.0),
        ..Default::default()
    })
    .unwrap();
    let e = ed.scene.get(&t).unwrap();
    assert_eq!(e.font_size, Some(40.0));
    assert!((e.width - 4.0 * 40.0 * 0.6).abs() < 1e-9);
    let s = ed.selection_style();
    assert_eq!(s.font_size, Some(40.0));
    assert_eq!(s.text_align, Some(TextAlign::Left));
    // Background does not apply to text.
    assert_eq!(s.background_color, None);
}

#[test]
fn selection_style_reports_shared_values_and_none_when_mixed() {
    let mut ed = Editor::new(Drawing::default());
    let a = ed.create_shape("rectangle", 0.0, 0.0, 50.0, 50.0).unwrap();
    let b = ed.create_shape("ellipse", 100.0, 0.0, 50.0, 50.0).unwrap();
    ed.selection = vec![a.clone(), b.clone()];
    let s = ed.selection_style();
    assert_eq!(s.stroke_color.as_deref(), Some("#1e1e1e"));
    assert_eq!(s.stroke_style, Some(StrokeStyle::Solid));
    assert_eq!(s.opacity, Some(100.0));
    // Only the rectangle takes roundness, so it decides.
    assert_eq!(s.roundness, Some(Roundness::Round));
    ed.selection = vec![a.clone()];
    ed.set_style(&StylePatch {
        stroke_color: Some("#2f9e44".into()),
        ..Default::default()
    })
    .unwrap();
    ed.selection = vec![a, b];
    let s = ed.selection_style();
    assert_eq!(s.stroke_color, None);
    assert_eq!(s.opacity, Some(100.0));
    assert_eq!(s.font_size, None);
    ed.selection.clear();
    assert!(ed.selection_style().is_empty());
}

#[test]
fn invalid_patches_are_rejected_and_leave_the_scene_alone() {
    let (mut ed, ..) = labelled();
    let before = els(&ed);
    for p in [
        StylePatch {
            font_size: Some(0.0),
            ..Default::default()
        },
        StylePatch {
            stroke_width: Some(-1.0),
            ..Default::default()
        },
        StylePatch {
            opacity: Some(f64::NAN),
            ..Default::default()
        },
    ] {
        assert!(ed.set_style(&p).is_err());
    }
    assert_eq!(els(&ed), before);
    // Opacity is clamped to 0..=100.
    ed.set_style(&StylePatch {
        opacity: Some(250.0),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(ed.selection_style().opacity, Some(100.0));
}

#[test]
fn default_style_applies_to_new_elements_in_the_create_step() {
    let mut ed = Editor::new(Drawing::default());
    ed.default_style = StylePatch {
        stroke_color: Some("#f08c00".into()),
        background_color: Some("#fff3bf".into()),
        stroke_width: Some(4.0),
        roundness: Some(Roundness::Sharp),
        font_size: Some(36.0),
        text_align: Some(TextAlign::Center),
        ..Default::default()
    };
    let r = ed.create_shape("rectangle", 0.0, 0.0, 80.0, 40.0).unwrap();
    let a = ed
        .create_linear("arrow", [0.0, 100.0], [200.0, 100.0])
        .unwrap();
    let t = ed.create_text(0.0, 200.0, "ab").unwrap();
    let rect = ed.scene.get(&r).unwrap();
    assert_eq!(rect.stroke_color.as_deref(), Some("#f08c00"));
    assert_eq!(rect.background_color.as_deref(), Some("#fff3bf"));
    assert_eq!(rect.stroke_width, Some(4.0));
    assert!(!rect.has_roundness());
    let arrow = ed.scene.get(&a).unwrap();
    assert_eq!(arrow.stroke_color.as_deref(), Some("#f08c00"));
    // Arrows take no background.
    assert_eq!(arrow.background_color.as_deref(), Some("transparent"));
    let text = ed.scene.get(&t).unwrap();
    assert_eq!(text.font_size, Some(36.0));
    assert_eq!(text.text_align.as_deref(), Some("center"));
    assert!((text.width - 2.0 * 36.0 * 0.6).abs() < 1e-9);
    // Each create is one undo step, and one undo removes it entirely.
    ed.undo().unwrap();
    assert!(ed.scene.get(&t).is_none());
    ed.undo().unwrap();
    assert!(ed.scene.get(&a).is_none());
    assert!(ed.scene.get(&r).is_some());
}

// ---- clipboard ------------------------------------------------------------

/// A (labelled) -> B arrow, all selected.
fn diagram() -> (Editor, String, String, String, String) {
    let mut ed = Editor::new(Drawing::default());
    let a = ed.create_shape("rectangle", 0.0, 0.0, 100.0, 60.0).unwrap();
    let b = ed
        .create_shape("rectangle", 300.0, 0.0, 100.0, 60.0)
        .unwrap();
    let l = ed.add_label(&a, "A").unwrap();
    let arrow = ed
        .create_linear("arrow", [104.0, 30.0], [296.0, 30.0])
        .unwrap();
    ed.selection = vec![a.clone(), b.clone(), arrow.clone()];
    (ed, a, b, arrow, l)
}

fn parsed(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

#[test]
fn copy_produces_excalidraw_clipboard_json_with_labels() {
    let (ed, a, b, arrow, l) = diagram();
    let v = parsed(&ed.copy_selection().unwrap());
    assert_eq!(v["type"], "excalidraw/clipboard");
    assert_eq!(v["files"], json!({}));
    let ids: Vec<&str> = v["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    for id in [&a, &b, &arrow, &l] {
        assert!(ids.contains(&id.as_str()), "{id}");
    }
    // Only the container selected still brings its label.
    let mut ed = ed;
    ed.selection = vec![a.clone()];
    let v = parsed(&ed.copy_selection().unwrap());
    assert_eq!(v["elements"].as_array().unwrap().len(), 2);
    ed.selection.clear();
    assert!(ed.copy_selection().is_none());
}

#[test]
fn paste_remaps_ids_and_references_and_is_one_undo_step() {
    let (mut ed, a, b, arrow, l) = diagram();
    let json = ed.copy_selection().unwrap();
    let old: Vec<String> = els(&ed).iter().map(|e| e.id.clone()).collect();
    let before = els(&ed);
    let new = ed.paste(&json, None).unwrap();
    assert_eq!(new.len(), 3, "labels are not top level");
    assert_eq!(ed.selection, new);
    assert_eq!(live(&ed), 8);
    let fresh: Vec<Element> = els(&ed)
        .into_iter()
        .filter(|e| !old.contains(&e.id))
        .collect();
    assert_eq!(fresh.len(), 4);
    let by = |orig: &Element| -> Element {
        fresh
            .iter()
            .find(|f| f.kind == orig.kind && (f.x - orig.x - 20.0).abs() < 1e-9)
            .cloned()
            .unwrap()
    };
    let (na, nb, narrow, nl) = (
        by(ed.scene.get(&a).unwrap()),
        by(ed.scene.get(&b).unwrap()),
        by(ed.scene.get(&arrow).unwrap()),
        by(ed.scene.get(&l).unwrap()),
    );
    assert_eq!(nl.container_id.as_deref(), Some(na.id.as_str()));
    assert!(
        na.bound_elements
            .as_ref()
            .unwrap()
            .iter()
            .any(|x| x.id == nl.id)
    );
    assert!(
        na.bound_elements
            .as_ref()
            .unwrap()
            .iter()
            .any(|x| x.id == narrow.id)
    );
    assert_eq!(narrow.start_binding.unwrap().element_id, na.id);
    assert_eq!(narrow.end_binding.unwrap().element_id, nb.id);
    // No reference leaks to the originals.
    for f in &fresh {
        let refs = f.bound_elements.iter().flatten().map(|b| &b.id);
        for r in refs {
            assert!(!old.contains(r));
        }
    }
    // One undo removes the whole paste; redo restores it.
    ed.undo().unwrap();
    assert_eq!(els(&ed), before);
    ed.redo().unwrap();
    assert_eq!(live(&ed), 8);
}

#[test]
fn paste_drops_references_to_elements_that_were_not_copied() {
    let (mut ed, a, _b, arrow, _l) = diagram();
    // Copy the arrow only: both bindings point outside the paste.
    ed.selection = vec![arrow.clone()];
    let json = ed.copy_selection().unwrap();
    let new = ed.paste(&json, None).unwrap();
    let n = ed.scene.get(&new[0]).unwrap();
    assert!(n.start_binding.is_none() && n.end_binding.is_none());
    // The shape's own back references are untouched.
    let back = ed.scene.get(&a).unwrap().bound_elements.clone().unwrap();
    assert!(!back.iter().any(|x| x.id == n.id));
    // Copy the shape only: its arrow entry is not carried over.
    ed.selection = vec![a];
    let json = ed.copy_selection().unwrap();
    let new = ed.paste(&json, None).unwrap();
    let s = ed.scene.get(&new[0]).unwrap();
    assert!(s.bound_elements.iter().flatten().all(|x| x.kind == "text"));
}

#[test]
fn paste_centres_the_group_on_the_given_point() {
    let (mut ed, ..) = diagram();
    let json = ed.copy_selection().unwrap();
    // Group bounds are x 0..400, y 0..60: centre (200, 30).
    let new = ed.paste(&json, Some([1000.0, 500.0])).unwrap();
    let dx = ed.scene.get(&new[0]).unwrap().x;
    assert!((dx - 800.0).abs() < 1e-9, "{dx}");
    let ys: Vec<f64> = new.iter().map(|i| ed.scene.get(i).unwrap().y).collect();
    assert!(ys.iter().any(|y| (y - 470.0).abs() < 1e-9), "{ys:?}");
}

#[test]
fn paste_accepts_a_plain_drawing_and_rejects_garbage() {
    let mut ed = Editor::new(Drawing::default());
    let plain = r##"{"type":"excalidraw","elements":[
        {"id":"s","type":"rectangle","x":0,"y":0,"width":10,"height":10,"groupIds":["g"]},
        {"id":"t","type":"rectangle","x":20,"y":0,"width":10,"height":10,"groupIds":["g"]},
        {"id":"gone","type":"rectangle","x":0,"y":0,"width":1,"height":1,"isDeleted":true}]}"##;
    let new = ed.paste(plain, None).unwrap();
    assert_eq!(new.len(), 2);
    let g: Vec<_> = new
        .iter()
        .map(|i| ed.scene.get(i).unwrap().group_ids.clone().unwrap())
        .collect();
    assert_eq!(g[0], g[1]);
    assert_ne!(g[0], vec!["g".to_string()]);
    assert!(ed.scene.get("s").is_none());
    for bad in [
        "nope",
        "{}",
        r#"{"type":"other","elements":[]}"#,
        r#"{"elements":[]}"#,
    ] {
        assert!(ed.paste(bad, None).is_err(), "{bad}");
    }
    assert_eq!(live(&ed), 2);
}

#[test]
fn cut_removes_in_one_undo_step_and_duplicate_offsets() {
    let (mut ed, a, b, arrow, _l) = diagram();
    let before = els(&ed);
    let json = ed.cut_selection().unwrap().unwrap();
    assert_eq!(live(&ed), 0);
    assert!(parsed(&json)["elements"].as_array().unwrap().len() == 4);
    ed.undo().unwrap();
    assert_eq!(els(&ed), before);

    ed.selection = vec![a.clone(), b, arrow];
    let new = ed.duplicate_selection().unwrap();
    assert_eq!(new.len(), 3);
    assert_eq!(live(&ed), 8);
    let dup = ed
        .scene
        .live()
        .find(|e| e.x == 20.0 && e.kind == "rectangle")
        .unwrap();
    assert!(dup.id != a);
    ed.selection.clear();
    assert!(ed.duplicate_selection().unwrap().is_empty());
    assert!(ed.cut_selection().unwrap().is_none());
}

#[test]
fn pasted_drawing_round_trips_through_json() {
    let (mut ed, ..) = diagram();
    let json = ed.copy_selection().unwrap();
    ed.paste(&json, None).unwrap();
    let out = ed.scene.to_json().unwrap();
    let again = glyphdex_draw::schema::parse(&out).unwrap();
    assert_eq!(again.elements.len(), 8);
}
