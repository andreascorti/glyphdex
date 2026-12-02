//! Headless drag harness for the canvas editor (tests only).
//!
//! `drag_timing` is `#[ignore]`d: run it with `cargo test -p glyphdex-app drag_timing -- --ignored --nocapture`
//! to print per move costs on the demo drawing and on a large real drawing
//! (set `GLYPHDEX_PERF_VAULT`, read-only; skipped when absent).
//!
//! shortcut: the test platform's text system does not shape glyphs like the
//! real one, so paint numbers here understate text heavy drawings.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use glyphdex_draw::schema::{self, Drawing};
use gpui_kit::*;
// gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
use std::prelude::v1::test;

use crate::{
    canvas_editor::{CanvasEditor, CanvasEvent},
    canvas_payload::{read_payload, replace_payload},
};

const DEMO: &str = include_str!("../assets/demo-note.md");

#[derive(Debug, Default, Clone)]
struct Run {
    #[allow(dead_code)]
    moves: usize,
    events: usize,
    bytes: usize,
    /// Time spent in a workspace-like subscriber (`replace_payload`).
    subscriber: Duration,
    /// Wall time of the whole simulated gesture (events, render, paint).
    total: Duration,
    #[allow(dead_code)]
    elements: usize,
}

fn note_with(json: &str) -> String {
    format!("---\ncanvases:\n  d: {json}\n---\n{{canvas: d}}\n")
}

fn demo_drawing() -> Drawing {
    let v = read_payload(DEMO, "arch").expect("demo drawing");
    schema::parse(&v.to_string()).expect("drawing")
}

/// Drag the first shape by `moves` pointer moves through real window events.
fn drag(cx: &mut TestAppContext, drawing: Drawing, moves: usize) -> Run {
    let elements = drawing.elements.len();
    cx.update(gpui_kit::init);
    let run = Rc::new(RefCell::new(Run {
        moves,
        elements,
        ..Run::default()
    }));
    let (window, editor) = cx.update(|cx| {
        let mut ed = None;
        let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let e = cx.new(|cx| CanvasEditor::new(drawing, window, cx));
            ed = Some(e.clone());
            e
        })
        .expect("open test window");
        (w.0, ed.expect("editor"))
    });
    let note = RefCell::new(String::new());
    let sink = run.clone();
    let _sub = cx.update(|cx| {
        cx.subscribe(&editor, move |e, ev: &CanvasEvent, cx| {
            if let CanvasEvent::Changed(json) = ev {
                let t = Instant::now();
                let mut n = note.borrow_mut();
                if n.is_empty() {
                    *n = note_with(json);
                }
                let _ = replace_payload(&n, "d", json);
                let mut r = sink.borrow_mut();
                r.events += 1;
                r.bytes += json.len();
                r.subscriber += t.elapsed();
                let _ = (e, cx);
            }
        })
    });
    cx.run_until_parked();
    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    cx.run_until_parked();

    let (b, cam, target) = cx.update(|cx| {
        let e = editor.read(cx);
        let t = e
            .ctl
            .editor
            .scene
            .live()
            .find(|x| matches!(x.kind.as_str(), "rectangle" | "ellipse" | "diamond"))
            .map(|x| [x.x + x.width / 2.0, x.y + x.height / 2.0])
            .expect("a shape to drag");
        (e.canvas_bounds(), e.ctl.cam, t)
    });
    let at = |s: [f64; 2]| {
        point(
            b.origin.x + px(((s[0] - cam.x) * cam.zoom) as f32),
            b.origin.y + px(((s[1] - cam.y) * cam.zoom) as f32),
        )
    };
    let start = at(target);
    let mut vcx = VisualTestContext::from_window(window, cx);
    let t = Instant::now();
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    let mut last = start;
    for i in 0..moves {
        last = point(
            start.x + px(1.0 + (i % 40) as f32),
            start.y + px((i % 25) as f32),
        );
        vcx.simulate_mouse_move(last, MouseButton::Left, Modifiers::default());
    }
    vcx.simulate_mouse_up(last, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    run.borrow_mut().total = t.elapsed();
    drop(vcx);
    run.borrow().clone()
}

#[gpui_kit::test]
#[ignore = "timing harness, run with --ignored --nocapture"]
fn drag_timing(cx: &mut TestAppContext) {
    let demo = drag(cx, demo_drawing(), 100);
    println!("demo drawing: {demo:?}");
    let Ok(root) = std::env::var("GLYPHDEX_PERF_VAULT") else {
        println!("skipped large drawing: set GLYPHDEX_PERF_VAULT to a dex path");
        return;
    };
    let biggest = glyphdex_draw::vault::find_drawings(std::path::Path::new(&root))
        .into_iter()
        .filter_map(|p| glyphdex_draw::vault::load(&p).ok().map(|d| (p, d)))
        .max_by_key(|(_, d)| d.elements.len());
    match biggest {
        Some((p, d)) => {
            println!("large drawing: {}", p.display());
            let r = drag(cx, d, 100);
            println!("large drawing: {r:?}");
        }
        None => println!("no real drawing found under {root}"),
    }
}
