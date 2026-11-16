//! Headless SVG export of a scene (clean, solid rendering: DE4 skips the
//! hand-drawn look). Also the visual oracle for binding re-routing.
//!
//! shortcut: hachure and cross-hatch fills render as a flat tint, images as a
//! placeholder box; upgrade with the real renderer.

use std::fmt::Write;

use crate::scene::Scene;
use crate::schema::Element;

const PAD: f64 = 24.0;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn bounds(scene: &Scene) -> [f64; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for e in scene.live() {
        // A line or arrow is exactly its points (relative to x, y, possibly
        // negative); its width/height box is not anchored at x, y.
        let pts: Vec<[f64; 2]> = match &e.points {
            Some(p) if !p.is_empty() => p.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect(),
            _ => vec![[e.x, e.y], [e.x + e.width, e.y + e.height]],
        };
        for p in pts {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
    }
    if x0 > x1 {
        [0.0, 0.0, 1.0, 1.0]
    } else {
        [x0 - PAD, y0 - PAD, x1 + PAD, y1 + PAD]
    }
}

fn style(e: &Element, fill: bool) -> String {
    let stroke = e.stroke_color.as_deref().unwrap_or("#1e1e1e");
    let bg = e.background_color.as_deref().unwrap_or("transparent");
    let sw = e.stroke_width.unwrap_or(1.0);
    let mut s = format!(r#"stroke="{}" stroke-width="{sw}""#, esc(stroke));
    let fill_attr = if fill && bg != "transparent" {
        esc(bg)
    } else {
        "none".into()
    };
    let _ = write!(s, r#" fill="{fill_attr}""#);
    match e.stroke_style.as_deref() {
        Some("dashed") => {
            let _ = write!(
                s,
                r#" stroke-dasharray="{} {}""#,
                8.0 * sw.max(1.0),
                6.0 * sw.max(1.0)
            );
        }
        Some("dotted") => {
            let _ = write!(
                s,
                r#" stroke-dasharray="{} {}""#,
                sw.max(1.0),
                5.0 * sw.max(1.0)
            );
        }
        _ => {}
    }
    if let Some(o) = e.opacity.filter(|o| *o < 100.0) {
        let _ = write!(s, r#" opacity="{}""#, o / 100.0);
    }
    s.push_str(r#" stroke-linecap="round" stroke-linejoin="round""#);
    s
}

fn rot(e: &Element) -> String {
    if e.angle == 0.0 {
        return String::new();
    }
    let (cx, cy) = (e.x + e.width / 2.0, e.y + e.height / 2.0);
    format!(r#" transform="rotate({} {cx} {cy})""#, e.angle.to_degrees())
}

/// Path through `pts`: polyline, or Catmull-Rom smoothed when `curved`.
fn path_d(pts: &[[f64; 2]], curved: bool) -> String {
    let mut d = format!("M{} {}", pts[0][0], pts[0][1]);
    if curved && pts.len() > 2 {
        for i in 0..pts.len() - 1 {
            let p0 = pts[i.saturating_sub(1)];
            let (p1, p2) = (pts[i], pts[i + 1]);
            let p3 = pts[(i + 2).min(pts.len() - 1)];
            let c1 = [p1[0] + (p2[0] - p0[0]) / 6.0, p1[1] + (p2[1] - p0[1]) / 6.0];
            let c2 = [p2[0] - (p3[0] - p1[0]) / 6.0, p2[1] - (p3[1] - p1[1]) / 6.0];
            let _ = write!(
                d,
                " C{} {} {} {} {} {}",
                c1[0], c1[1], c2[0], c2[1], p2[0], p2[1]
            );
        }
    } else {
        for p in &pts[1..] {
            let _ = write!(d, " L{} {}", p[0], p[1]);
        }
    }
    d
}

fn arrowhead(out: &mut String, kind: &str, tip: [f64; 2], from: [f64; 2], e: &Element) {
    let (dx, dy) = (tip[0] - from[0], tip[1] - from[1]);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let sw = e.stroke_width.unwrap_or(1.0);
    let (size, ang): (f64, f64) = if kind == "triangle" {
        (15.0, 25.0)
    } else {
        (25.0, 20.0)
    };
    let size = size.min(len * 0.5).max(sw * 3.0);
    let (s, c) = ang.to_radians().sin_cos();
    let wing = |sign: f64| {
        let (rx, ry) = (-ux * c + sign * uy * s, -uy * c - sign * ux * s);
        [tip[0] + rx * size, tip[1] + ry * size]
    };
    let (a, b) = (wing(1.0), wing(-1.0));
    let stroke = esc(e.stroke_color.as_deref().unwrap_or("#1e1e1e"));
    let base = format!(
        r#"stroke="{stroke}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round""#
    );
    if kind == "triangle" {
        let _ = writeln!(
            out,
            r#"<polygon points="{},{} {},{} {},{}" fill="{stroke}" {base}/>"#,
            tip[0], tip[1], a[0], a[1], b[0], b[1]
        );
    } else if kind == "bar" {
        let (nx, ny) = (-uy * size * 0.5, ux * size * 0.5);
        let _ = writeln!(
            out,
            r#"<path d="M{} {} L{} {}" fill="none" {base}/>"#,
            tip[0] + nx,
            tip[1] + ny,
            tip[0] - nx,
            tip[1] - ny
        );
    } else {
        let _ = writeln!(
            out,
            r#"<path d="M{} {} L{} {} L{} {}" fill="none" {base}/>"#,
            a[0], a[1], tip[0], tip[1], b[0], b[1]
        );
    }
}

fn head_kind(v: &Option<serde_json::Value>) -> Option<&str> {
    v.as_ref().and_then(|v| v.as_str())
}

/// Excalidraw clears the arrow (path and heads) under its label, padded by
/// `BOUND_TEXT_PADDING` (`renderElement.ts`, `drawElementFromCanvas`). A mask
/// cuts the same hole; the label itself is drawn afterwards as normal text.
fn open_label_gap(out: &mut String, e: &Element, label: &Element) {
    let pad = crate::label::BOUND_TEXT_PADDING;
    let _ = writeln!(
        out,
        r##"<mask id="gap-{id}" maskUnits="userSpaceOnUse" x="-1000000" y="-1000000" width="2000000" height="2000000"><rect x="-1000000" y="-1000000" width="2000000" height="2000000" fill="#fff"/><rect x="{}" y="{}" width="{}" height="{}" fill="#000"/></mask>
<g mask="url(#gap-{id})">"##,
        label.x - pad,
        label.y - pad,
        label.width + 2.0 * pad,
        label.height + 2.0 * pad,
        id = esc(&e.id),
    );
}

fn font_family(e: &Element) -> Option<i64> {
    e.extra.get("fontFamily").and_then(|v| v.as_i64())
}

fn element(out: &mut String, e: &Element, label: Option<&Element>) {
    let r = rot(e);
    match e.kind.as_str() {
        "rectangle" => {
            let rx = if e.has_roundness() {
                (0.25 * e.width.min(e.height)).min(32.0)
            } else {
                0.0
            };
            let _ = writeln!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{rx}" {} {r}/>"#,
                e.x,
                e.y,
                e.width,
                e.height,
                style(e, true)
            );
        }
        "ellipse" => {
            let _ = writeln!(
                out,
                r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" {} {r}/>"#,
                e.x + e.width / 2.0,
                e.y + e.height / 2.0,
                e.width / 2.0,
                e.height / 2.0,
                style(e, true)
            );
        }
        "diamond" => {
            let (cx, cy) = (e.x + e.width / 2.0, e.y + e.height / 2.0);
            let _ = writeln!(
                out,
                r#"<polygon points="{cx},{} {},{cy} {cx},{} {},{cy}" {} {r}/>"#,
                e.y,
                e.x + e.width,
                e.y + e.height,
                e.x,
                style(e, true)
            );
        }
        "line" | "arrow" => {
            let pts: Vec<[f64; 2]> = crate::binding::global_points(e);
            if pts.len() < 2 {
                return;
            }
            let curved = e.has_roundness() && !e.is_elbow();
            if let Some(l) = label.filter(|_| e.kind == "arrow") {
                open_label_gap(out, e, l);
            }
            let _ = writeln!(
                out,
                r#"<path d="{}" {}/>"#,
                path_d(&pts, curved),
                style(e, e.kind == "line")
            );
            if e.kind == "arrow" {
                let n = pts.len();
                if let Some(k) = head_kind(&e.end_arrowhead) {
                    arrowhead(out, k, pts[n - 1], pts[n - 2], e);
                }
                if let Some(k) = head_kind(&e.start_arrowhead) {
                    arrowhead(out, k, pts[0], pts[1], e);
                }
            }
            if label.is_some() && e.kind == "arrow" {
                out.push_str("</g>\n");
            }
        }
        "text" => {
            let fs = e.font_size.unwrap_or(20.0);
            let (anchor, x) = match e.text_align.as_deref() {
                Some("center") => ("middle", e.x + e.width / 2.0),
                Some("right") => ("end", e.x + e.width),
                _ => ("start", e.x),
            };
            let fill = esc(e.stroke_color.as_deref().unwrap_or("#1e1e1e"));
            let family = crate::font::css_stack(font_family(e));
            let mut t = format!(
                r#"<text font-family="{family}" font-size="{fs}" text-anchor="{anchor}" fill="{fill}"{r}>"#
            );
            for (i, line) in e.text.as_deref().unwrap_or("").lines().enumerate() {
                let y = e.y + fs * 0.95 + i as f64 * fs * 1.25;
                let _ = write!(t, r#"<tspan x="{x}" y="{y}">{}</tspan>"#, esc(line));
            }
            t.push_str("</text>\n");
            out.push_str(&t);
        }
        "image" => {
            let _ = writeln!(
                out,
                r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#eef1f5" stroke="#9aa5b1" stroke-dasharray="6 4" {r}/>"##,
                e.x, e.y, e.width, e.height
            );
        }
        _ => {}
    }
}

/// Render the scene to a standalone SVG document.
pub fn render(scene: &Scene) -> String {
    render_with(scene, true)
}

/// Like [`render`]; `label_gap = false` skips the cut-out behind arrow labels
/// (the arrow strikes through its label), kept for before/after comparisons.
pub fn render_with(scene: &Scene, label_gap: bool) -> String {
    let [x0, y0, x1, y1] = bounds(scene);
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"{x0} {y0} {w} {h}\">\n<rect x=\"{x0}\" y=\"{y0}\" width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>\n"
    );
    // Embedded only when some text draws in it: it costs ~116 KB of base64.
    if scene
        .live()
        .any(|e| e.kind == "text" && crate::font::uses_drawing_font(font_family(e)))
    {
        let _ = writeln!(out, "<style>{}</style>", crate::font::font_face_css());
    }
    for e in scene.live() {
        let label = (e.is_arrow())
            .then(|| crate::label::label_id(scene, &e.id))
            .flatten()
            .and_then(|id| scene.get(&id))
            .filter(|l| !l.is_deleted && label_gap);
        element(&mut out, e, label);
    }
    out.push_str("</svg>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;

    fn svg_of(elements: &str) -> String {
        let d = schema::parse(&format!(r#"{{"elements":[{elements}]}}"#)).unwrap();
        render(&Scene::new(d))
    }

    fn text(ff: &str) -> String {
        format!(r#"{{"id":"t","type":"text","x":0,"y":0,"width":5,"height":5,"text":"hi"{ff}}}"#)
    }

    #[test]
    fn upward_arrows_do_not_inflate_the_bounds() {
        // An arrow at (100,100) going up to (100,0), with a box-style
        // width/height that would wrongly reach y=200.
        let d = schema::parse(
            r#"{"elements":[{"id":"a","type":"arrow","x":100,"y":100,"width":0,"height":100,"points":[[0,0],[0,-100]]}]}"#,
        )
        .unwrap();
        let b = bounds(&Scene::new(d));
        assert_eq!(b, [100.0 - PAD, 0.0 - PAD, 100.0 + PAD, 100.0 + PAD]);
    }

    #[test]
    fn text_follows_the_font_family_mapping() {
        for ff in [r#","fontFamily":1"#, r#","fontFamily":5"#, ""] {
            let svg = svg_of(&text(ff));
            assert!(
                svg.contains(r#"font-family="Fondamento, 'Segoe Print', cursive""#),
                "{ff}"
            );
        }
        assert!(
            svg_of(&text(r#","fontFamily":2"#))
                .contains(r#"font-family="Helvetica, Arial, sans-serif""#)
        );
        assert!(svg_of(&text(r#","fontFamily":3"#)).contains("monospace\""));
    }

    #[test]
    fn font_is_embedded_only_when_text_uses_it() {
        let has = |s: &str| s.contains("@font-face") && s.contains("data:font/ttf;base64,");
        assert!(has(&svg_of(&text(r#","fontFamily":1"#))));
        assert!(has(&svg_of(&text(""))));
        assert!(!has(&svg_of(&text(r#","fontFamily":3"#))));
        assert!(!has(&svg_of(&text(r#","fontFamily":2"#))));
        assert!(!has(&svg_of(
            r#"{"id":"r","type":"rectangle","x":0,"y":0,"width":9,"height":9}"#
        )));
        let deleted = text(r#","fontFamily":1,"isDeleted":true"#);
        assert!(!has(&svg_of(&deleted)));
    }

    #[test]
    fn renders_shapes_and_escapes_text() {
        let d = schema::parse(
            r##"{"elements":[
            {"id":"r","type":"rectangle","x":0,"y":0,"width":10,"height":10,"backgroundColor":"#f00"},
            {"id":"t","type":"text","x":1,"y":1,"width":5,"height":5,"text":"a<b & c"},
            {"id":"a","type":"arrow","x":0,"y":0,"points":[[0,0],[50,0]],"endArrowhead":"arrow"}]}"##,
        )
        .unwrap();
        let svg = render(&Scene::new(d));
        assert!(svg.contains("<rect") && svg.contains("a&lt;b &amp; c") && svg.contains("<path"));
        assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
    }
}
