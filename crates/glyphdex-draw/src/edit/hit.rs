//! Hit testing and bounds.

use crate::binding::{P, distance_to_shape, global_points, max_binding_gap};
use crate::label::{bezier_xy, curve_segments};
use crate::scene::Scene;
use crate::schema::Element;

/// Axis-aligned bounds `[x0, y0, x1, y1]`, including the points of linear elements.
pub fn element_bounds(e: &Element) -> [f64; 4] {
    let mut b = [
        e.x.min(e.x + e.width),
        e.y.min(e.y + e.height),
        e.x.max(e.x + e.width),
        e.y.max(e.y + e.height),
    ];
    if matches!(e.kind.as_str(), "line" | "arrow") {
        for p in global_points(e) {
            b = [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ];
        }
    }
    b
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// The path of a linear element as a polyline (curves sampled), global coordinates.
pub fn path_polyline(e: &Element) -> Vec<P> {
    let rel = e.points.as_deref().unwrap_or(&[]);
    if rel.len() > 2 && e.has_roundness() && !e.is_elbow() {
        let mut out = vec![[e.x + rel[0][0], e.y + rel[0][1]]];
        for seg in curve_segments(rel) {
            for k in 1..=12 {
                // t = 1 is the segment start in Excalidraw's parametrization.
                let q = bezier_xy(&seg, 1.0 - k as f64 / 12.0);
                out.push([e.x + q[0], e.y + q[1]]);
            }
        }
        out
    } else {
        global_points(e)
    }
}

/// Distance from `p` to the path of a linear element.
pub fn distance_to_path(e: &Element, p: P) -> f64 {
    path_polyline(e)
        .windows(2)
        .map(|w| seg_dist(p, w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

fn in_box(e: &Element, p: P, tol: f64) -> bool {
    let b = element_bounds(e);
    p[0] >= b[0] - tol && p[0] <= b[2] + tol && p[1] >= b[1] - tol && p[1] <= b[3] + tol
}

/// Non-transparent background (Excalidraw `isTransparent` is false).
fn is_filled(e: &Element) -> bool {
    e.background_color
        .as_deref()
        .is_some_and(|c| c != "transparent")
}

/// Does `p` hit element `e`? `tol` is in scene units (callers divide by zoom).
/// Filled shapes hit inside; transparent shapes only near the outline.
pub fn hits(e: &Element, p: P, tol: f64) -> bool {
    let half = e.stroke_width.unwrap_or(1.0) / 2.0;
    match e.kind.as_str() {
        "line" | "arrow" => distance_to_path(e, p) <= tol + half,
        "rectangle" | "ellipse" | "diamond" => {
            let d = distance_to_shape(e, p);
            if is_filled(e) {
                d <= tol + half
            } else {
                d.abs() <= tol + half
            }
        }
        _ => in_box(e, p, tol),
    }
}

/// Topmost live element under `p`. A label resolves to its container.
pub fn hit_test(scene: &Scene, p: P, tol: f64) -> Option<String> {
    scene
        .drawing
        .elements
        .iter()
        .rev()
        .filter(|e| !e.is_deleted)
        .find(|e| hits(e, p, tol))
        .map(
            |e| match e.container_id.as_deref().and_then(|c| scene.get(c)) {
                Some(c) if !c.is_deleted => c.id.clone(),
                _ => e.id.clone(),
            },
        )
}

/// `getHoveredElementForBinding`: topmost bindable shape whose outline is
/// within the binding gap of `p`, ignoring `exclude`. A shape with a
/// non-transparent background also binds from anywhere inside it, the
/// `isInsideCheck` that `isElementDraggableFromInside` selects in Excalidraw's
/// `isHittingElementNotConsideringBoundingBox` (`collision.ts`); the
/// v0.17.6 `bindingBorderTest` itself only used the outside check.
pub fn hovered_for_binding(scene: &Scene, p: P, exclude: &[&str]) -> Option<String> {
    scene
        .drawing
        .elements
        .iter()
        .rev()
        .filter(|e| !e.is_deleted && e.is_bindable() && e.container_id.is_none())
        .filter(|e| !exclude.contains(&e.id.as_str()))
        .filter(|e| e.width > 0.0 && e.height > 0.0)
        .find(|e| {
            let gap = max_binding_gap(e, e.width, e.height);
            match e.kind.as_str() {
                "rectangle" | "ellipse" | "diamond" => {
                    let d = distance_to_shape(e, p);
                    if is_filled(e) {
                        d <= gap
                    } else {
                        d.abs() <= gap
                    }
                }
                _ => in_box(e, p, gap),
            }
        })
        .map(|e| e.id.clone())
}

/// Ids of live elements fully inside the rectangle (labels resolve to their
/// container, which is selected instead).
pub fn in_rect(scene: &Scene, a: P, b: P) -> Vec<String> {
    let r = [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ];
    scene
        .live()
        .filter(|e| e.container_id.is_none())
        .filter(|e| {
            let bb = element_bounds(e);
            bb[0] >= r[0] && bb[1] >= r[1] && bb[2] <= r[2] && bb[3] <= r[3]
        })
        .map(|e| e.id.clone())
        .collect()
}
