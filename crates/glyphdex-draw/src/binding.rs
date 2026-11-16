//! Connector binding geometry: where a bound arrow end sits on a shape and
//! how it re-routes when the shape moves or resizes.
//!
//! Ported from Excalidraw v0.17.6 (the `focus` + `gap` binding model that the
//! vault files use; newer master switched to `fixedPoint`):
//! - `src/element/binding.ts`: `updateBoundPoint`, `updateBoundElements`,
//!   `calculateFocusAndGap`, `maybeCalculateNewGapWhenScaling`.
//! - `src/element/collision.ts`: `determineFocusDistance`, `determineFocusPoint`,
//!   `intersectElementWithLine`, `getSortedElementLineIntersections`,
//!   `getCorners`, `intersectSegment`, `offsetSegment`, `getEllipseIntersections`,
//!   `getCircleIntersections`, `findFocusPointForRectangulars`,
//!   `findFocusPointForEllipse`, `maxBindingGap`, `distanceToBindableElement`
//!   (rectangle, diamond, ellipse).
//! - `src/ga*.ts` (2D projective geometric algebra) is replaced by plain 2D
//!   vector math; the line convention is `m*x + n*y + c = 0` with `(m, n)` a
//!   unit normal and `through(a, b)` giving `(m, n) = (-dy, dx)/|d|`, which
//!   was verified numerically against the original GA code.
//!
//! shortcut: arrows with a non-zero `angle` are not rotated about their
//! bounding-box center when reading global points; upgrade if rotated arrows
//! matter (1 of 688 in the real vault).

use crate::scene::Scene;
use crate::schema::{Binding, Element};

pub type P = [f64; 2];

/// Line `m*x + n*y + c = 0`, `(m, n)` unit length.
#[derive(Clone, Copy, Debug)]
struct Line {
    m: f64,
    n: f64,
    c: f64,
}

fn through(a: P, b: P) -> Line {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    let (m, n) = (-dy / len, dx / len);
    Line {
        m,
        n,
        c: -(m * a[0] + n * a[1]),
    }
}

fn signed_dist(p: P, l: Line) -> f64 {
    l.m * p[0] + l.n * p[1] + l.c
}

fn meet(l1: Line, l2: Line) -> P {
    let det = l1.m * l2.n - l2.m * l1.n;
    [
        (l1.n * l2.c - l2.n * l1.c) / det,
        (l2.m * l1.c - l1.m * l2.c) / det,
    ]
}

fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn center(e: &Element) -> P {
    [e.x + e.width / 2.0, e.y + e.height / 2.0]
}

/// Absolute point to coordinates relative to the element center, unrotated.
fn to_rel(e: &Element, p: P) -> P {
    let c = center(e);
    let (s, co) = e.angle.sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [dx * co + dy * s, -dx * s + dy * co]
}

fn from_rel(e: &Element, q: P) -> P {
    let c = center(e);
    let (s, co) = e.angle.sin_cos();
    [q[0] * co - q[1] * s + c[0], q[0] * s + q[1] * co + c[1]]
}

/// `maxBindingGap`: how far outside a shape a bind may start.
pub fn max_binding_gap(e: &Element, w: f64, h: f64) -> f64 {
    let ratio = if e.kind == "diamond" {
        1.0 / 2f64.sqrt()
    } else {
        1.0
    };
    (0.25 * ratio * w.min(h)).clamp(16.0, 32.0)
}

/// `determineFocusDistance`: oriented ratio in roughly [-1, 1] describing which
/// "focus image" tangent the line `a -> b` follows.
pub fn determine_focus_distance(e: &Element, a: P, b: P) -> f64 {
    let l = through(to_rel(e, a), to_rel(e, b));
    let q = e.height / e.width;
    let (hw, hh) = (e.width / 2.0, e.height / 2.0);
    // The original names these `n = line[2]`, `m = line[3]`, `c = line[1]`.
    let (n, m, c) = (l.m, l.n, l.c);
    let ret = match e.kind.as_str() {
        "diamond" => {
            if m.abs() < n.abs() {
                c / (n.abs() * hw)
            } else {
                c / (m.abs() * hh)
            }
        }
        "ellipse" => c / (hw * (n * n + q * q * m * m).sqrt()),
        _ => c / (hw * (n.abs() + q * m.abs())),
    };
    if ret.is_finite() { ret } else { 0.0 }
}

fn corners(e: &Element, scale: f64) -> [P; 4] {
    let (hx, hy) = (scale * e.width / 2.0, scale * e.height / 2.0);
    if e.kind == "diamond" {
        [[0.0, hy], [hx, 0.0], [0.0, -hy], [-hx, 0.0]]
    } else {
        [[hx, hy], [hx, -hy], [-hx, -hy], [-hx, hy]]
    }
}

fn focus_point_rectangular(e: &Element, focus: f64, point: P) -> Option<P> {
    let orientation = focus.signum();
    let mut best = 0.0;
    let mut tangent = None;
    for corner in corners(e, focus.abs()) {
        let d = orientation * through(point, corner).c;
        if d > best {
            best = d;
            tangent = Some(corner);
        }
    }
    tangent
}

fn focus_point_ellipse(e: &Element, focus: f64, point: P) -> P {
    let rd = focus.abs();
    let (a, b) = (e.width * rd / 2.0, e.height * rd / 2.0);
    let orientation = focus.signum();
    let (px, pyo) = (point[0], point[1]);
    let py = if pyo == 0.0 { 0.0001 } else { pyo };
    let squares = px * px * b * b + py * py * a * a;
    let m = (-px * b * b + orientation * py * (squares - a * a * b * b).max(0.0).sqrt()) / squares;
    let mut n = (-m * px - 1.0) / py;
    if n == 0.0 {
        n = if n.is_sign_negative() { -0.01 } else { 0.01 };
    }
    let x = -(a * a * m) / (n * n * b * b + m * m * a * a);
    [x, (-m * x - 1.0) / n]
}

/// `determineFocusPoint`: the point inside the shape the arrow "aims at".
pub fn determine_focus_point(e: &Element, focus: f64, adjacent: P) -> P {
    if focus == 0.0 {
        return center(e);
    }
    let adj = to_rel(e, adjacent);
    let q = if e.kind == "ellipse" {
        Some(focus_point_ellipse(e, focus, adj))
    } else {
        focus_point_rectangular(e, focus, adj)
    };
    // The original dereferences null here; fall back to the center.
    q.map_or(center(e), |q| from_rel(e, q))
}

fn circle_intersections(c: P, r: f64, l: Line) -> Vec<P> {
    if r == 0.0 {
        return if signed_dist(c, l) == 0.0 {
            vec![c]
        } else {
            vec![]
        };
    }
    let (m, n, k) = (l.m, l.n, l.c);
    let (a, b) = (c[0], c[1]);
    let squares = m * m + n * n;
    let discr = r * r * squares - (m * a + n * b + k).powi(2);
    if squares == 0.0 || discr <= 0.0 {
        return vec![];
    }
    let root = discr.sqrt();
    let xn = a * n * n - b * m * n - m * k;
    let yn = b * m * m - a * m * n - n * k;
    vec![
        [(xn + n * root) / squares, (yn - m * root) / squares],
        [(xn - n * root) / squares, (yn + m * root) / squares],
    ]
}

fn ellipse_intersections(e: &Element, gap: f64, l: Line) -> Vec<P> {
    let (a, b) = (e.width / 2.0 + gap, e.height / 2.0 + gap);
    let (m, n, c) = (l.m, l.n, l.c);
    let squares = a * a * m * m + b * b * n * n;
    let discr = squares - c * c;
    if squares == 0.0 || discr <= 0.0 {
        return vec![];
    }
    let root = discr.sqrt();
    let (xn, yn) = (-a * a * m * c, -b * b * n * c);
    vec![
        [
            (xn + a * b * n * root) / squares,
            (yn - a * b * m * root) / squares,
        ],
        [
            (xn - a * b * n * root) / squares,
            (yn + a * b * m * root) / squares,
        ],
    ]
}

/// `intersectElementWithLine`: 0 or 2 points where the line `a -> b` crosses
/// the shape outline inflated by `gap`, nearest to `a` first.
pub fn intersect_element_with_line(e: &Element, a: P, b: P, gap: f64) -> Vec<P> {
    let (ar, br) = (to_rel(e, a), to_rel(e, b));
    let line = through(ar, br);
    let mut pts: Vec<P> = if e.kind == "ellipse" {
        ellipse_intersections(e, gap, line)
    } else {
        let cs = corners(e, 1.0);
        let mut v = Vec::new();
        for i in 0..4 {
            let (p, q) = (cs[i], cs[(i + 1) % 4]);
            // offsetSegment: translate by `gap` along the left normal of p -> q.
            let len = dist(p, q);
            let (ox, oy) = (-(q[1] - p[1]) / len * gap, (q[0] - p[0]) / len * gap);
            let (p, q) = ([p[0] + ox, p[1] + oy], [q[0] + ox, q[1] + oy]);
            // intersectSegment: strict sign change across the line.
            if signed_dist(p, line) * signed_dist(q, line) < 0.0 {
                v.push(meet(line, through(p, q)));
            }
        }
        for c in cs {
            v.extend(circle_intersections(c, gap, line));
        }
        v
    };
    if pts.len() < 2 {
        return vec![];
    }
    pts.sort_by(|i, j| dist(*i, ar).total_cmp(&dist(*j, ar)));
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    vec![from_rel(e, first), from_rel(e, last)]
}

/// `updateBoundPoint` core: where the arrow end bound by `b` to `shape` should
/// sit, given the adjacent arrow point (global coordinates).
pub fn bound_edge_point(shape: &Element, b: &Binding, adjacent: P) -> P {
    let focus_point = determine_focus_point(shape, b.focus, adjacent);
    if b.gap == 0.0 {
        return focus_point;
    }
    intersect_element_with_line(shape, adjacent, focus_point, b.gap)
        .first()
        .copied()
        .unwrap_or(focus_point)
}

/// Signed distance from `p` to the shape outline (negative inside).
/// Port of `distanceToBindableElement` for rectangle-like, diamond, ellipse.
pub fn distance_to_shape(e: &Element, p: P) -> f64 {
    let r = to_rel(e, p);
    let rel = [r[0].abs(), r[1].abs()];
    let (hw, hh) = (e.width / 2.0, e.height / 2.0);
    match e.kind.as_str() {
        "diamond" => {
            let norm = hh.hypot(hw);
            (hh * rel[0] + hw * rel[1] - hh * hw) / norm
        }
        "ellipse" => {
            let (mut tx, mut ty) = (0.707_f64, 0.707_f64);
            let (a, b) = (hw, hh);
            for _ in 0..4 {
                let (xx, yy) = (a * tx, b * ty);
                let ex = (a * a - b * b) * tx.powi(3) / a;
                let ey = (b * b - a * a) * ty.powi(3) / b;
                let (rx, ry) = (xx - ex, yy - ey);
                let (qx, qy) = (rel[0] - ex, rel[1] - ey);
                let (rr, qq) = (ry.hypot(rx), qy.hypot(qx));
                tx = ((qx * rr / qq + ex) / a).clamp(0.0, 1.0);
                ty = ((qy * rr / qq + ey) / b).clamp(0.0, 1.0);
                let t = ty.hypot(tx);
                tx /= t;
                ty /= t;
            }
            let q = [a * tx, b * ty];
            let s = (q[0] - rel[0]) * q[0] + (q[1] - rel[1]) * q[1];
            -s.signum() * if s == 0.0 { 0.0 } else { dist(rel, q) }
        }
        _ => (rel[1] - hh).max(rel[0] - hw),
    }
}

/// Global coordinates of an arrow's points (ignores `angle`, see module docs).
pub fn global_points(arrow: &Element) -> Vec<P> {
    arrow
        .points
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|p| [arrow.x + p[0], arrow.y + p[1]])
        .collect()
}

/// Replace the global points and renormalize `x`, `y`, `points`, size.
pub(crate) fn set_global_points(arrow: &mut Element, pts: &[P]) {
    let o = pts[0];
    arrow.x = o[0];
    arrow.y = o[1];
    let rel: Vec<[f64; 2]> = pts.iter().map(|p| [p[0] - o[0], p[1] - o[1]]).collect();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &rel {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    arrow.width = hi[0] - lo[0];
    arrow.height = hi[1] - lo[1];
    arrow.points = Some(rel);
}

/// `calculateFocusAndGap`: binding values for attaching an arrow end to a shape.
pub fn calculate_focus_and_gap(arrow: &Element, shape: &Element, start: bool) -> Binding {
    let pts = global_points(arrow);
    let (edge, adj) = if start {
        (pts[0], pts[1])
    } else {
        (pts[pts.len() - 1], pts[pts.len() - 2])
    };
    Binding {
        element_id: shape.id.clone(),
        focus: determine_focus_distance(shape, adj, edge),
        gap: distance_to_shape(shape, edge).max(1.0),
        extra: Default::default(),
    }
}

/// `updateBoundElements` for one arrow after `changed_id` moved or resized.
/// Returns `true` if the arrow changed.
pub fn reroute_arrow(scene: &mut Scene, arrow_id: &str, changed_id: &str) -> bool {
    let Some(arrow) = scene.get(arrow_id).cloned() else {
        return false;
    };
    let mut pts = global_points(&arrow);
    if pts.len() < 2 {
        return false;
    }
    let mut touched = false;
    for start in [true, false] {
        let binding = if start {
            &arrow.start_binding
        } else {
            &arrow.end_binding
        };
        let Some(b) = binding else { continue };
        // Multi-point arrows only update the end bound to the changed shape.
        if b.element_id != changed_id && pts.len() > 2 {
            continue;
        }
        let Some(shape) = scene.get(&b.element_id) else {
            continue;
        };
        let (edge, adj) = if start {
            (0, 1)
        } else {
            (pts.len() - 1, pts.len() - 2)
        };
        pts[edge] = bound_edge_point(shape, b, pts[adj]);
        touched = true;
    }
    if touched && let Some(a) = scene.get_mut(arrow_id) {
        set_global_points(a, &pts);
        crate::label::reposition_label(scene, arrow_id);
    }
    touched
}

pub(crate) fn arrows_bound_to(scene: &Scene, shape_id: &str) -> Vec<String> {
    scene
        .live()
        .filter(|a| a.is_arrow())
        .filter(|a| {
            [&a.start_binding, &a.end_binding]
                .into_iter()
                .flatten()
                .any(|b| b.element_id == shape_id)
        })
        .map(|a| a.id.clone())
        .collect()
}

pub(crate) fn bound_text_ids(scene: &Scene, shape_id: &str) -> Vec<String> {
    scene.get(shape_id).map_or(vec![], |s| {
        s.bound_elements
            .iter()
            .flatten()
            .filter(|b| b.kind == "text")
            .map(|b| b.id.clone())
            .collect()
    })
}

/// Re-route every arrow bound to `shape_id`.
pub fn reroute_bound_to(scene: &mut Scene, shape_id: &str) {
    for id in arrows_bound_to(scene, shape_id) {
        reroute_arrow(scene, &id, shape_id);
    }
}

/// Move a shape (and its bound label) and re-route arrows bound to it.
pub fn move_element(scene: &mut Scene, id: &str, dx: f64, dy: f64) {
    let mut ids = bound_text_ids(scene, id);
    ids.push(id.to_string());
    for i in ids {
        if let Some(e) = scene.get_mut(&i) {
            e.x += dx;
            e.y += dy;
        }
    }
    reroute_bound_to(scene, id);
}

/// Resize a shape: rescale gaps like `maybeCalculateNewGapWhenScaling`,
/// recenter its label, and re-route bound arrows.
///
/// shortcut: labels are recentered but not re-wrapped; upgrade with text layout.
pub fn resize_element(scene: &mut Scene, id: &str, new_w: f64, new_h: f64) {
    let Some(shape) = scene.get(id).cloned() else {
        return;
    };
    let factor = if new_w < new_h {
        new_w / shape.width
    } else {
        new_h / shape.height
    };
    let cap = max_binding_gap(&shape, new_w, new_h);
    for aid in arrows_bound_to(scene, id) {
        if let Some(a) = scene.get_mut(&aid) {
            for b in [a.start_binding.as_mut(), a.end_binding.as_mut()]
                .into_iter()
                .flatten()
                .filter(|b| b.element_id == id)
            {
                b.gap = (b.gap * factor).min(cap).max(1.0);
            }
        }
    }
    if let Some(s) = scene.get_mut(id) {
        s.width = new_w;
        s.height = new_h;
    }
    for t in bound_text_ids(scene, id) {
        if let Some(t) = scene.get_mut(&t) {
            t.x = shape.x + (new_w - t.width) / 2.0;
            t.y = shape.y + (new_h - t.height) / 2.0;
        }
    }
    reroute_bound_to(scene, id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Element;

    fn shape(kind: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
        Element {
            id: format!("{kind}1"),
            kind: kind.into(),
            x,
            y,
            width: w,
            height: h,
            ..Default::default()
        }
    }

    #[test]
    fn rectangle_endpoint_sits_at_gap_from_outline() {
        let r = shape("rectangle", 100.0, 100.0, 100.0, 50.0);
        let b = Binding {
            element_id: r.id.clone(),
            focus: 0.0,
            gap: 8.0,
            extra: Default::default(),
        };
        let p = bound_edge_point(&r, &b, [0.0, 125.0]);
        assert!(
            (p[0] - 92.0).abs() < 1e-9 && (p[1] - 125.0).abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn ellipse_and_diamond_endpoint_at_gap() {
        for kind in ["ellipse", "diamond"] {
            let s = shape(kind, 100.0, 100.0, 100.0, 60.0);
            let b = Binding {
                element_id: s.id.clone(),
                focus: 0.0,
                gap: 10.0,
                extra: Default::default(),
            };
            let p = bound_edge_point(&s, &b, [0.0, 130.0]);
            assert!((p[0] - 90.0).abs() < 1e-6, "{kind} {p:?}");
            // Excalidraw's diamond distance is to the side line, not the vertex.
            if kind == "ellipse" {
                assert!((distance_to_shape(&s, p) - 10.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn calculate_focus_and_gap_round_trips() {
        for kind in ["rectangle", "ellipse", "diamond"] {
            let s = shape(kind, 100.0, 100.0, 120.0, 80.0);
            let arrow = Element {
                id: "a".into(),
                kind: "arrow".into(),
                x: 20.0,
                y: 90.0,
                points: Some(vec![[0.0, 0.0], [72.0, 40.0]]),
                ..Default::default()
            };
            let b = calculate_focus_and_gap(&arrow, &s, false);
            let pts = global_points(&arrow);
            let p = bound_edge_point(&s, &b, pts[0]);
            assert!(dist(p, pts[1]) < 1.0, "{kind}: {p:?} vs {:?}", pts[1]);
        }
    }

    #[test]
    fn move_keeps_endpoint_on_outline_at_gap() {
        let r = shape("rectangle", 200.0, 100.0, 100.0, 50.0);
        let arrow = Element {
            id: "a".into(),
            kind: "arrow".into(),
            x: 0.0,
            y: 125.0,
            points: Some(vec![[0.0, 0.0], [192.0, 0.0]]),
            end_binding: Some(Binding {
                element_id: r.id.clone(),
                focus: 0.0,
                gap: 8.0,
                extra: Default::default(),
            }),
            ..Default::default()
        };
        let mut sc = Scene::new(crate::schema::Drawing {
            elements: vec![r, arrow],
            ..Default::default()
        });
        move_element(&mut sc, "rectangle1", 50.0, 40.0);
        let a = sc.get("a").unwrap();
        let end = global_points(a)[1];
        assert!((end[0] - 242.0).abs() < 1e-6, "{end:?}");
    }
}
