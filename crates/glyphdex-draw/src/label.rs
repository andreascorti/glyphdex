//! Labels bound to containers: where an arrow label sits and how it follows.
//!
//! Ported from Excalidraw v0.17.6:
//! - `src/element/linearElementEditor.ts`: `getBoundTextElementPosition`,
//!   `getSegmentMidPoint`
//! - `src/math.ts`: `getControlPointsForBezierCurve`, `getBezierXY`,
//!   `getPointsInBezierCurve`, `getBezierCurveArcLengths`, `mapIntervalToBezierT`
//!
//! The label of an arrow is centered on the path midpoint: the middle point
//! for an odd point count, otherwise the middle of the middle segment (the
//! curve point at half the arc length when the arrow is curved).
//!
//! shortcut: Excalidraw reads the control points from the rough.js drawable,
//! which carries random jitter; here they come from the exact Catmull-Rom
//! curve the SVG renderer draws. Curved multi-point arrows can therefore
//! differ by a few px. Rotated arrows ignore `angle` (see `binding`).

use crate::binding::{P, global_points};
use crate::edit::MeasureFn;
use crate::scene::Scene;
use crate::schema::Element;

/// `BOUND_TEXT_PADDING` in Excalidraw: space between a label and its container.
pub const BOUND_TEXT_PADDING: f64 = 5.0;

/// The text as typed: `originalText`, else the (possibly wrapped) `text`.
pub fn raw_text(e: &Element) -> &str {
    e.extra
        .get("originalText")
        .and_then(|v| v.as_str())
        .or(e.text.as_deref())
        .unwrap_or("")
}

/// Width of the widest unbreakable word of `text`.
pub fn longest_word(text: &str, font_size: f64, measure: &MeasureFn) -> f64 {
    text.split_whitespace()
        .map(|w| measure(w, font_size).0)
        .fold(0.0, f64::max)
}

/// Greedy word wrap at `max_w`; explicit newlines are kept. A word wider than
/// `max_w` stays on its own line (callers widen the container to it).
pub fn wrap_text(text: &str, font_size: f64, max_w: f64, measure: &MeasureFn) -> String {
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut words = para.split(' ');
        let mut line = words.next().unwrap_or("").to_string();
        for word in words {
            let cand = format!("{line} {word}");
            // An empty word is a typed space: it never starts a new line.
            if word.is_empty() || measure(&cand, font_size).0 <= max_w {
                line = cand;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Cubic Bezier segments of the smoothed arrow curve, in element-local
/// coordinates, one per consecutive point pair.
pub(crate) fn curve_segments(pts: &[[f64; 2]]) -> Vec<[P; 4]> {
    let n = pts.len();
    (0..n - 1)
        .map(|i| {
            let p0 = pts[i.saturating_sub(1)];
            let (p1, p2) = (pts[i], pts[i + 1]);
            let p3 = pts[(i + 2).min(n - 1)];
            [
                p1,
                [p1[0] + (p2[0] - p0[0]) / 6.0, p1[1] + (p2[1] - p0[1]) / 6.0],
                [p2[0] - (p3[0] - p1[0]) / 6.0, p2[1] - (p3[1] - p1[1]) / 6.0],
                p2,
            ]
        })
        .collect()
}

/// `getBezierXY`: note Excalidraw weights `p3` by `(1-t)^3`, so `t = 1` is the
/// segment start.
pub(crate) fn bezier_xy(c: &[P; 4], t: f64) -> P {
    let eq = |i: usize| {
        (1.0 - t).powi(3) * c[3][i]
            + 3.0 * t * (1.0 - t).powi(2) * c[2][i]
            + 3.0 * t * t * (1.0 - t) * c[1][i]
            + c[0][i] * t.powi(3)
    };
    [eq(0), eq(1)]
}

/// `mapIntervalToBezierT` over the 20-point polyline Excalidraw samples.
fn interval_to_t(c: &[P; 4], end: P, interval: f64) -> f64 {
    let mut pts = Vec::new();
    let mut t = 1.0_f64;
    while t > 0.0 {
        pts.push(bezier_xy(c, t));
        t -= 0.05;
    }
    if pts.last() == Some(&end) {
        pts.push(end);
    }
    let mut arc = vec![0.0];
    let mut d = 0.0;
    for w in pts.windows(2) {
        d += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        arc.push(d);
    }
    let count = arc.len() - 1;
    let target = interval * arc[count];
    let (mut low, mut high, mut index) = (0usize, count, 0usize);
    while low < high {
        index = low + (high - low) / 2;
        if arc[index] < target {
            low = index + 1;
        } else {
            high = index;
        }
    }
    if arc[index] > target {
        index = index.saturating_sub(1);
    }
    if arc[index] == target {
        return index as f64 / count as f64;
    }
    let frac = (target - arc[index]) / (arc[index + 1] - arc[index]);
    1.0 - (index as f64 + frac) / count as f64
}

/// Midpoint of an arrow path in global coordinates, where its label is centered.
pub fn arrow_midpoint(arrow: &Element) -> Option<P> {
    let rel = arrow.points.as_deref()?;
    let n = rel.len();
    if n < 2 {
        return None;
    }
    let g = global_points(arrow);
    if n % 2 == 1 {
        return Some(g[n / 2]);
    }
    let i = n / 2 - 1;
    let mut mid = [(g[i][0] + g[i + 1][0]) / 2.0, (g[i][1] + g[i + 1][1]) / 2.0];
    if n > 2 && arrow.has_roundness() {
        let seg = curve_segments(rel)[i];
        let t = interval_to_t(&seg, rel[i + 1], 0.5);
        let q = bezier_xy(&seg, t);
        mid = [arrow.x + q[0], arrow.y + q[1]];
    }
    Some(mid)
}

/// Top-left position of a label bound to `arrow`.
pub fn arrow_label_position(arrow: &Element, label: &Element) -> Option<P> {
    let m = arrow_midpoint(arrow)?;
    Some([m[0] - label.width / 2.0, m[1] - label.height / 2.0])
}

/// Id of the text bound to `container`, if any.
pub fn label_id(scene: &Scene, container_id: &str) -> Option<String> {
    scene
        .get(container_id)?
        .bound_elements
        .iter()
        .flatten()
        .find(|b| b.kind == "text")
        .map(|b| b.id.clone())
}

/// Recenter the label of `container_id` (arrow: path midpoint, shape: center).
/// Returns `true` if a label exists and was placed.
pub fn reposition_label(scene: &mut Scene, container_id: &str) -> bool {
    let Some(lid) = label_id(scene, container_id) else {
        return false;
    };
    let (Some(c), Some(l)) = (scene.get(container_id), scene.get(&lid)) else {
        return false;
    };
    let pos = if c.is_arrow() {
        arrow_label_position(c, l)
    } else {
        Some([
            c.x + (c.width - l.width) / 2.0,
            c.y + (c.height - l.height) / 2.0,
        ])
    };
    let Some(pos) = pos else { return false };
    if let Some(l) = scene.get_mut(&lid) {
        l.x = pos[0];
        l.y = pos[1];
    }
    true
}

/// Result of checking one stored arrow label against the computed position.
#[derive(Debug, Clone)]
pub struct LabelResult {
    pub arrow_id: String,
    pub err: f64,
    pub tags: Vec<String>,
}

fn tags_for(arrow: &Element) -> Vec<String> {
    let n = arrow.points.as_ref().map_or(0, Vec::len);
    let mut t = vec![format!("points:{n}")];
    t.push(
        if arrow.has_roundness() {
            "curved"
        } else {
            "straight"
        }
        .into(),
    );
    if arrow.angle != 0.0 {
        t.push("arrow:rotated".into());
    }
    if arrow.id.len() != 21 && arrow.id.len() != 8 {
        t.push("arrow:script-id".into());
    }
    t
}

/// Single most likely cause of a failed label (priority order).
pub fn primary_cause(r: &LabelResult) -> &'static str {
    let has = |t: &str| r.tags.iter().any(|x| x == t);
    if has("arrow:rotated") {
        "rotated arrow (not ported)"
    } else if has("points:4") || has("points:6") {
        "even multi-point curve (rough.js jitter approximated)"
    } else if r.err > 50.0 {
        "label far from path (file stale: arrow edited without moving label)"
    } else {
        "label near but off the path midpoint (file stale: drifted)"
    }
}

/// Compare every live arrow label with the position computed from the arrow
/// geometry. With `reroute`, every arrow is first re-routed from its bindings
/// (a no-op edit), which also repositions its label.
pub fn check_scene(scene: &Scene, reroute: bool) -> Vec<LabelResult> {
    let mut scene = scene.clone();
    let stored: Vec<(String, String, P)> = scene
        .live()
        .filter(|a| a.is_arrow())
        .filter_map(|a| {
            let lid = label_id(&scene, &a.id)?;
            let l = scene.get(&lid)?;
            (!l.is_deleted).then(|| (a.id.clone(), lid, [l.x, l.y]))
        })
        .collect();
    if reroute {
        let ids: Vec<String> = stored.iter().map(|s| s.0.clone()).collect();
        for id in ids {
            let a = scene.get(&id).cloned().unwrap();
            for b in [&a.start_binding, &a.end_binding].into_iter().flatten() {
                crate::binding::reroute_arrow(&mut scene, &id, &b.element_id);
            }
        }
    }
    let mut out = Vec::new();
    for (aid, lid, [sx, sy]) in stored {
        let (a, l) = (scene.get(&aid).unwrap(), scene.get(&lid).unwrap());
        let Some(p) = arrow_label_position(a, l) else {
            continue;
        };
        let mut tags = tags_for(a);
        if reroute {
            tags.push("rerouted".into());
        }
        out.push(LabelResult {
            arrow_id: aid,
            err: (p[0] - sx).hypot(p[1] - sy),
            tags,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{BoundElement, Drawing};

    fn arrow(points: Vec<[f64; 2]>, curved: bool) -> Element {
        Element {
            id: "a".into(),
            kind: "arrow".into(),
            x: 10.0,
            y: 20.0,
            points: Some(points),
            roundness: curved.then(|| serde_json::json!({"type": 2})),
            bound_elements: Some(vec![BoundElement {
                id: "t".into(),
                kind: "text".into(),
            }]),
            ..Default::default()
        }
    }

    fn text() -> Element {
        Element {
            id: "t".into(),
            kind: "text".into(),
            width: 40.0,
            height: 20.0,
            container_id: Some("a".into()),
            ..Default::default()
        }
    }

    #[test]
    fn two_point_label_is_centered_on_the_segment() {
        let a = arrow(vec![[0.0, 0.0], [100.0, 0.0]], false);
        assert_eq!(arrow_midpoint(&a), Some([60.0, 20.0]));
        assert_eq!(arrow_label_position(&a, &text()), Some([40.0, 10.0]));
    }

    #[test]
    fn odd_point_count_uses_the_middle_point() {
        let a = arrow(vec![[0.0, 0.0], [30.0, 40.0], [100.0, 0.0]], false);
        assert_eq!(arrow_midpoint(&a), Some([40.0, 60.0]));
    }

    #[test]
    fn curved_even_arrow_midpoint_lies_between_the_middle_points() {
        let a = arrow(
            vec![[0.0, 0.0], [50.0, 0.0], [100.0, 50.0], [150.0, 50.0]],
            true,
        );
        let m = arrow_midpoint(&a).unwrap();
        // The curve is symmetric about the center of the 150 x 50 box.
        assert!(
            (m[0] - 85.0).abs() < 1.5 && (m[1] - 45.0).abs() < 1.5,
            "{m:?}"
        );
    }

    #[test]
    fn reposition_follows_the_arrow() {
        let mut a = arrow(vec![[0.0, 0.0], [100.0, 0.0]], false);
        let mut sc = Scene::new(Drawing {
            elements: vec![a.clone(), text()],
            ..Default::default()
        });
        a.x += 30.0;
        *sc.get_mut("a").unwrap() = a;
        assert!(reposition_label(&mut sc, "a"));
        assert_eq!(
            (sc.get("t").unwrap().x, sc.get("t").unwrap().y),
            (70.0, 10.0)
        );
    }

    #[test]
    fn wrapping_is_greedy_keeps_newlines_and_never_cuts_a_word() {
        // 10 units per character.
        let m = |t: &str, _: f64| (t.chars().count() as f64 * 10.0, 25.0);
        assert_eq!(wrap_text("aa bb cc", 20.0, 50.0, &m), "aa bb\ncc");
        assert_eq!(wrap_text("aa\nbb", 20.0, 500.0, &m), "aa\nbb");
        assert_eq!(wrap_text("abcdefgh x", 20.0, 30.0, &m), "abcdefgh\nx");
        assert_eq!(
            wrap_text("aa ", 20.0, 20.0, &m),
            "aa ",
            "a typed space stays"
        );
        assert_eq!(longest_word("a bbb cc", 20.0, &m), 30.0);
    }
}
