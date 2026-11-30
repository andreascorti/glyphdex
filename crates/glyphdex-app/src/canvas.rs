//! GPU painter for a drawing scene (the screen renderer of ADR 0003 / A4).
//!
//! Mirrors the semantics of `glyphdex_draw::svg` so the screen and the export
//! agree: solid fills, rounded rectangles, ellipses, diamonds, polyline or
//! Catmull-Rom curved arrows with arrow/triangle heads, and text. The pure
//! geometry helpers are separate from the painting so they can be unit tested.

use std::sync::Arc;

use glyphdex_draw::{scene::Scene, schema::Element};
use gpui_kit::*;

pub mod fonts;

/// Axis-aligned extent of a scene in scene units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Extent {
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

/// Points of a linear element (arrow, line) in scene coordinates.
pub fn absolute_points(e: &Element) -> Vec<[f64; 2]> {
    e.points
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|p| [e.x + p[0], e.y + p[1]])
        .collect()
}

/// The painter draws something for `e`. An element that leaves no mark (empty
/// text, an invisible shape, a kind the painter skips) must not widen the
/// extent, or the drawing is shown with blank margins around its content.
fn paints_something(e: &Element) -> bool {
    if e.opacity.is_some_and(|o| o <= 0.0) {
        return false;
    }
    match e.kind.as_str() {
        "text" => e.text.as_deref().is_some_and(|t| !t.trim().is_empty()),
        "rectangle" | "ellipse" | "diamond" => {
            let none = |c: &Option<String>| c.as_deref().is_some_and(|c| parse_color(c).is_none());
            let no_fill = e.background_color.is_none() || none(&e.background_color);
            !(no_fill && none(&e.stroke_color))
        }
        "arrow" | "line" | "image" => true,
        _ => false,
    }
}

/// Extent of all live elements, or `None` for an empty scene.
pub fn scene_extent(scene: &Scene) -> Option<Extent> {
    let mut ext: Option<Extent> = None;
    let mut grow = |x: f64, y: f64| {
        let r = ext.get_or_insert(Extent {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
        });
        r.x0 = r.x0.min(x);
        r.y0 = r.y0.min(y);
        r.x1 = r.x1.max(x);
        r.y1 = r.y1.max(y);
    };
    for e in scene.live().filter(|e| paints_something(e)) {
        if matches!(e.kind.as_str(), "arrow" | "line") && e.points.is_some() {
            for p in absolute_points(e) {
                grow(p[0], p[1]);
            }
        } else {
            grow(e.x, e.y);
            grow(e.x + e.width, e.y + e.height);
        }
    }
    ext
}

/// Parsed CSS-ish color: r, g, b in 0..=255 and alpha in 0..=1.
pub fn parse_color(s: &str) -> Option<(u8, u8, u8, f32)> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("transparent") || s.is_empty() {
        return None;
    }
    let hex = s.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        3 => {
            let n = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|v| v * 17);
            Some((n(0)?, n(1)?, n(2)?, 1.0))
        }
        6 => Some((byte(0)?, byte(2)?, byte(4)?, 1.0)),
        8 => Some((byte(0)?, byte(2)?, byte(4)?, f32::from(byte(6)?) / 255.0)),
        _ => None,
    }
}

/// Cubic Bezier segments (c1, c2, end) of a Catmull-Rom spline through `pts`,
/// the same smoothing the SVG renderer uses.
pub fn catmull_rom(pts: &[[f64; 2]]) -> Vec<[[f64; 2]; 3]> {
    let mut out = Vec::new();
    for i in 0..pts.len().saturating_sub(1) {
        let p0 = pts[i.saturating_sub(1)];
        let (p1, p2) = (pts[i], pts[i + 1]);
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        let c1 = [p1[0] + (p2[0] - p0[0]) / 6.0, p1[1] + (p2[1] - p0[1]) / 6.0];
        let c2 = [p2[0] - (p3[0] - p1[0]) / 6.0, p2[1] - (p3[1] - p1[1]) / 6.0];
        out.push([c1, c2, p2]);
    }
    out
}

/// The two wing points of an arrowhead at `tip`, coming from `from`.
/// `triangle` heads are smaller and sharper, matching the SVG renderer.
pub fn arrowhead_wings(
    tip: [f64; 2],
    from: [f64; 2],
    triangle: bool,
    stroke_width: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let (dx, dy) = (tip[0] - from[0], tip[1] - from[1]);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (size, ang) = if triangle { (15.0, 25.0) } else { (25.0, 20.0) };
    let size = f64::min(size, len * 0.5).max(stroke_width * 3.0);
    let (s, c) = f64::to_radians(ang).sin_cos();
    let wing = |sign: f64| {
        let (rx, ry) = (-ux * c + sign * uy * s, -uy * c - sign * ux * s);
        [tip[0] + rx * size, tip[1] + ry * size]
    };
    Some((wing(1.0), wing(-1.0)))
}

/// The arrowhead kind of an `startArrowhead`/`endArrowhead` JSON value.
fn head_kind(v: &Option<serde_json::Value>) -> Option<&str> {
    v.as_ref().and_then(|v| v.as_str())
}

/// Counters from one paint pass, logged when `GLYPHDEX_PAINT_LOG` is set so a
/// headless run can show that something was drawn.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PaintStats {
    pub quads: usize,
    pub paths: usize,
    pub texts: usize,
}

/// Scene to window mapping: `window = origin + (scene - (x0, y0)) * scale`.
pub struct Mapper {
    ox: f32,
    oy: f32,
    scale: f32,
    x0: f64,
    y0: f64,
}

impl Mapper {
    /// Fit `ext` into `bounds`, centered (inline read-only drawings).
    pub fn fit(ext: Extent, bounds: Bounds<Pixels>) -> Mapper {
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        let (sw, sh) = (ext.width().max(1.0) as f32, ext.height().max(1.0) as f32);
        let scale = (bw / sw).min(bh / sh);
        Mapper {
            ox: f32::from(bounds.origin.x) + (bw - sw * scale) / 2.0,
            oy: f32::from(bounds.origin.y) + (bh - sh * scale) / 2.0,
            scale,
            x0: ext.x0,
            y0: ext.y0,
        }
    }

    /// A camera: scene point `(x, y)` at the top-left of `bounds`, `zoom`
    /// window pixels per scene unit (the canvas editor).
    pub fn camera(bounds: Bounds<Pixels>, x: f64, y: f64, zoom: f64) -> Mapper {
        Mapper {
            ox: f32::from(bounds.origin.x),
            oy: f32::from(bounds.origin.y),
            scale: zoom as f32,
            x0: x,
            y0: y,
        }
    }

    pub fn pt(&self, p: [f64; 2]) -> Point<Pixels> {
        point(
            px(self.ox + (p[0] - self.x0) as f32 * self.scale),
            px(self.oy + (p[1] - self.y0) as f32 * self.scale),
        )
    }
    pub fn len(&self, v: f64) -> Pixels {
        px(v as f32 * self.scale)
    }
}

/// Excalidraw's dark mode look, applied per colour: its canvas is drawn
/// through the CSS filter `invert(93%) hue-rotate(180deg)`, which keeps hues
/// recognisable while turning dark ink light and light fills dark. Drawings
/// store their light-mode colours either way, so files stay identical.
pub fn dark_variant(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let inv = |c: u8| 0.07 * f32::from(c) + 0.93 * (255.0 - f32::from(c));
    let (r, g, b) = (inv(r), inv(g), inv(b));
    // hue-rotate(180deg) colour matrix from the CSS Filter Effects spec.
    let out = |x: f32, y: f32, z: f32| (x * r + y * g + z * b).round().clamp(0.0, 255.0) as u8;
    (
        out(-0.574, 1.430, 0.144),
        out(0.426, 0.430, 0.144),
        out(0.426, 1.430, -0.856),
    )
}

/// A drawing colour as painted: as stored in light mode, through
/// [`dark_variant`] in dark mode.
pub fn display_color(color: &str, opacity: f32, dark: bool) -> Option<Hsla> {
    let (r, g, b, a) = parse_color(color)?;
    let (r, g, b) = if dark {
        dark_variant(r, g, b)
    } else {
        (r, g, b)
    };
    let mut h: Hsla =
        rgba((u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xff).into();
    h.a = a * opacity;
    Some(h)
}

/// Paint `scene` into `bounds`, scaled to fit and centered.
pub fn paint_scene(
    scene: &Scene,
    ext: Extent,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> PaintStats {
    paint_mapped(scene, &Mapper::fit(ext, bounds), window, cx)
}

/// Paint `scene` through an explicit mapping.
pub fn paint_mapped(scene: &Scene, m: &Mapper, window: &mut Window, cx: &mut App) -> PaintStats {
    paint_mapped_except(scene, m, None, window, cx)
}

/// Like [`paint_mapped`], skipping the element `hidden` (the one being edited
/// in place, so its text does not show twice).
pub fn paint_mapped_except(
    scene: &Scene,
    m: &Mapper,
    hidden: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> PaintStats {
    let mut stats = PaintStats::default();
    let dark = gpui_kit::component::ActiveTheme::theme(cx).is_dark();

    for e in scene.live().filter(|e| Some(e.id.as_str()) != hidden) {
        let opacity = (e.opacity.unwrap_or(100.0) / 100.0) as f32;
        let stroke = display_color(
            e.stroke_color.as_deref().unwrap_or("#1e1e1e"),
            opacity,
            dark,
        );
        let fill = e
            .background_color
            .as_deref()
            .and_then(|c| display_color(c, opacity, dark));
        let stroke_w = e.stroke_width.unwrap_or(1.0).max(0.5);
        match e.kind.as_str() {
            "rectangle" => {
                let b = Bounds::new(m.pt([e.x, e.y]), size(m.len(e.width), m.len(e.height)));
                let radius = if e.has_roundness() {
                    (e.width.min(e.height) * 0.25).min(32.0)
                } else {
                    0.0
                };
                window.paint_quad(quad(
                    b,
                    m.len(radius),
                    fill.unwrap_or_else(transparent_black),
                    m.len(stroke_w),
                    stroke.unwrap_or_else(transparent_black),
                    if e.stroke_style.as_deref() == Some("dashed") {
                        BorderStyle::Dashed
                    } else {
                        BorderStyle::Solid
                    },
                ));
                stats.quads += 1;
            }
            "ellipse" | "diamond" => {
                let (cx0, cy0) = (e.x + e.width / 2.0, e.y + e.height / 2.0);
                let (rx, ry) = (e.width / 2.0, e.height / 2.0);
                let build = |mut pb: PathBuilder| {
                    if e.kind == "ellipse" {
                        const K: f64 = 0.552_284_75;
                        pb.move_to(m.pt([cx0 + rx, cy0]));
                        pb.cubic_bezier_to(
                            m.pt([cx0, cy0 + ry]),
                            m.pt([cx0 + rx, cy0 + ry * K]),
                            m.pt([cx0 + rx * K, cy0 + ry]),
                        );
                        pb.cubic_bezier_to(
                            m.pt([cx0 - rx, cy0]),
                            m.pt([cx0 - rx * K, cy0 + ry]),
                            m.pt([cx0 - rx, cy0 + ry * K]),
                        );
                        pb.cubic_bezier_to(
                            m.pt([cx0, cy0 - ry]),
                            m.pt([cx0 - rx, cy0 - ry * K]),
                            m.pt([cx0 - rx * K, cy0 - ry]),
                        );
                        pb.cubic_bezier_to(
                            m.pt([cx0 + rx, cy0]),
                            m.pt([cx0 + rx * K, cy0 - ry]),
                            m.pt([cx0 + rx, cy0 - ry * K]),
                        );
                    } else {
                        pb.move_to(m.pt([cx0, cy0 - ry]));
                        pb.line_to(m.pt([cx0 + rx, cy0]));
                        pb.line_to(m.pt([cx0, cy0 + ry]));
                        pb.line_to(m.pt([cx0 - rx, cy0]));
                    }
                    pb.close();
                    pb.build()
                };
                if let Some(f) = fill
                    && let Ok(path) = build(PathBuilder::fill())
                {
                    window.paint_path(path, f);
                    stats.paths += 1;
                }
                if let Some(s) = stroke
                    && let Ok(path) = build(PathBuilder::stroke(m.len(stroke_w)))
                {
                    window.paint_path(path, s);
                    stats.paths += 1;
                }
            }
            "arrow" | "line" => {
                let pts = absolute_points(e);
                if pts.len() < 2 {
                    continue;
                }
                let Some(s) = stroke else { continue };
                let mut pb = PathBuilder::stroke(m.len(stroke_w));
                match e.stroke_style.as_deref() {
                    Some("dashed") => {
                        pb = pb.dash_array(&[m.len(stroke_w * 6.0), m.len(stroke_w * 4.0)])
                    }
                    Some("dotted") => pb = pb.dash_array(&[m.len(stroke_w), m.len(stroke_w * 4.0)]),
                    _ => {}
                }
                pb.move_to(m.pt(pts[0]));
                if e.has_roundness() && pts.len() > 2 {
                    for [c1, c2, end] in catmull_rom(&pts) {
                        pb.cubic_bezier_to(m.pt(end), m.pt(c1), m.pt(c2));
                    }
                } else {
                    for p in &pts[1..] {
                        pb.line_to(m.pt(*p));
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, s);
                    stats.paths += 1;
                }
                if e.kind == "arrow" {
                    let n = pts.len();
                    for (kind, tip, from) in [
                        (head_kind(&e.end_arrowhead), pts[n - 1], pts[n - 2]),
                        (head_kind(&e.start_arrowhead), pts[0], pts[1]),
                    ] {
                        let Some(kind) = kind else { continue };
                        let triangle = kind == "triangle";
                        let Some((a, b)) = arrowhead_wings(tip, from, triangle, stroke_w) else {
                            continue;
                        };
                        let mut pb = if triangle {
                            PathBuilder::fill()
                        } else {
                            PathBuilder::stroke(m.len(stroke_w))
                        };
                        pb.move_to(m.pt(a));
                        pb.line_to(m.pt(tip));
                        pb.line_to(m.pt(b));
                        if triangle {
                            pb.close();
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, s);
                            stats.paths += 1;
                        }
                    }
                }
            }
            "text" => {
                // A label on an arrow sits on the line: clear the line under
                // it (as Excalidraw and the SVG export do) so it reads.
                if is_arrow_label(scene, e) {
                    let pad = glyphdex_draw::label::BOUND_TEXT_PADDING;
                    let b = Bounds::new(
                        m.pt([e.x - pad, e.y - pad]),
                        size(m.len(e.width + 2.0 * pad), m.len(e.height + 2.0 * pad)),
                    );
                    let bg = gpui_kit::component::ActiveTheme::theme(cx).background;
                    window.paint_quad(gpui_kit::fill(b, bg));
                    stats.quads += 1;
                }
                paint_text(e, stroke, m, window, cx, &mut stats);
            }
            "image" => {
                let b = Bounds::new(m.pt([e.x, e.y]), size(m.len(e.width), m.len(e.height)));
                if let Some(c) = display_color("#e9ecef", 1.0, dark) {
                    window.paint_quad(gpui_kit::fill(b, c));
                    stats.quads += 1;
                }
            }
            _ => {}
        }
    }
    stats
}

/// `e` is the label of an arrow (text bound to it).
fn is_arrow_label(scene: &Scene, e: &Element) -> bool {
    e.kind == "text"
        && e.container_id
            .as_deref()
            .and_then(|c| scene.get(c))
            .is_some_and(|c| c.is_arrow())
}

fn paint_text(
    e: &Element,
    color: Option<Hsla>,
    m: &Mapper,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    let Some(text) = e.text.as_deref() else {
        return;
    };
    fonts::init(cx);
    let color = color.unwrap_or_else(black);
    let style = fonts::text_style(e);
    let (font_size, line_h, align) = (style.font_size, style.line_h, style.align);
    for (i, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let run = TextRun {
            len: line.len(),
            font: Font {
                family: style.family.clone(),
                ..Default::default()
            },
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            line.to_string().into(),
            m.len(font_size),
            &[run],
            None,
        );
        let origin = m.pt([e.x, e.y + line_h * i as f64]);
        if shaped
            .paint(
                origin,
                m.len(line_h),
                align,
                Some(m.len(e.width)),
                window,
                cx,
            )
            .is_ok()
        {
            stats.texts += 1;
        }
    }
}

/// Width a drawing is shown at when there is room: its natural width, scaled
/// by [`crate::canvas_plugin::fit_scale`] for `max_width`.
pub fn drawn_width(scene: &Scene, max_width: f32) -> f32 {
    let Some(ext) = scene_extent(scene) else {
        return 0.0;
    };
    let w = ext.width().max(1.0) as f32;
    w * crate::canvas_plugin::fit_scale(max_width, w)
}

/// A GPUI element that paints a scene at natural size, scaled down to fit
/// `max_width` and to the width of the space it is in (a narrow window), keeping
/// its aspect ratio. Read-only (Phase 2).
pub fn scene_element(scene: Arc<Scene>, max_width: f32) -> impl IntoElement {
    let Some(ext) = scene_extent(&scene) else {
        return div().into_any_element();
    };
    let natural_w = ext.width().max(1.0) as f32;
    let natural_h = ext.height().max(1.0) as f32;
    let s = crate::canvas_plugin::fit_scale(max_width, natural_w);
    let log = std::env::var_os("GLYPHDEX_PAINT_LOG").is_some();
    div()
        // Full width, capped at the drawing's size: a fixed width clamped by
        // `max_w_full` keeps the height of the unclamped width, which left a
        // blank band under a drawing in a narrow window.
        .w_full()
        .max_w(px(natural_w * s))
        // The height follows the width, so shrinking keeps the proportions.
        .aspect_ratio(natural_w / natural_h)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let stats = paint_scene(&scene, ext, bounds, window, cx);
                    if log {
                        eprintln!("glyphdex canvas painted: {stats:?}");
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_draw::schema;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    fn scene(json: &str) -> Scene {
        Scene::new(schema::parse(json).expect("valid drawing"))
    }

    #[test]
    fn invisible_elements_do_not_widen_the_extent() {
        let sc = scene(
            r#"{"elements":[
            {"id":"a","type":"rectangle","x":0,"y":0,"width":100,"height":50},
            {"id":"t","type":"text","x":900,"y":700,"width":40,"height":20,"text":"  "},
            {"id":"g","type":"rectangle","x":500,"y":500,"width":10,"height":10,"strokeColor":"transparent","backgroundColor":"transparent"},
            {"id":"h","type":"rectangle","x":600,"y":600,"width":10,"height":10,"opacity":0},
            {"id":"f","type":"freedraw","x":800,"y":800,"width":10,"height":10}
        ]}"#,
        );
        let e = scene_extent(&sc).unwrap();
        assert_eq!((e.x1, e.y1), (100.0, 50.0));
    }

    #[test]
    fn only_text_bound_to_an_arrow_gets_its_line_cleared() {
        let sc = scene(
            r#"{"elements":[
            {"id":"a","type":"arrow","x":0,"y":0,"width":100,"height":0,"points":[[0,0],[100,0]],"boundElements":[{"id":"t","type":"text"}]},
            {"id":"t","type":"text","x":30,"y":-10,"width":40,"height":20,"text":"go","containerId":"a"},
            {"id":"r","type":"rectangle","x":0,"y":50,"width":80,"height":40,"boundElements":[{"id":"u","type":"text"}]},
            {"id":"u","type":"text","x":10,"y":60,"width":60,"height":20,"text":"box","containerId":"r"},
            {"id":"f","type":"text","x":0,"y":100,"width":40,"height":20,"text":"free"}
        ]}"#,
        );
        let label = |id: &str| is_arrow_label(&sc, sc.get(id).unwrap());
        assert!(label("t"), "the arrow label");
        assert!(!label("u"), "a label in a shape keeps the shape fill");
        assert!(!label("f"), "free text");
        assert!(!label("a"));
    }

    #[test]
    fn colors_parse_and_transparent_is_none() {
        assert_eq!(parse_color("#1e1e1e"), Some((0x1e, 0x1e, 0x1e, 1.0)));
        assert_eq!(parse_color("#fff"), Some((255, 255, 255, 1.0)));
        assert_eq!(parse_color("transparent"), None);
        assert_eq!(
            parse_color("#ff000080").map(|c| c.3 > 0.49 && c.3 < 0.51),
            Some(true)
        );
        assert_eq!(parse_color("not-a-color"), None);
    }

    #[test]
    fn dark_mode_matches_excalidraws_filter() {
        // Ink turns light, white paper turns near-black, greys stay grey.
        assert_eq!(dark_variant(0x1e, 0x1e, 0x1e), (211, 211, 211));
        assert_eq!(dark_variant(255, 255, 255), (18, 18, 18));
        // Hues survive: a red stroke is still reddish, a blue fill still bluish.
        let (r, g, b) = dark_variant(0xe0, 0x31, 0x31);
        assert!(r > g && r > b, "red stays red: {r},{g},{b}");
        let (r, g, b) = dark_variant(0xa5, 0xd8, 0xff);
        assert!(b > r, "light blue stays blue: {r},{g},{b}");
        let light = display_color("#1e1e1e", 1.0, false).unwrap();
        let dark = display_color("#1e1e1e", 1.0, true).unwrap();
        assert!(dark.l > light.l + 0.5);
    }

    #[test]
    fn extent_covers_shapes_and_arrow_points() {
        let s = scene(
            r#"{"elements":[
              {"id":"a","type":"rectangle","x":10,"y":20,"width":100,"height":50},
              {"id":"b","type":"arrow","x":110,"y":45,"width":90,"height":0,"points":[[0,0],[90,30]]},
              {"id":"c","type":"rectangle","x":-500,"y":-500,"width":1,"height":1,"isDeleted":true}
            ]}"#,
        );
        let e = scene_extent(&s).expect("non-empty");
        assert_eq!((e.x0, e.y0, e.x1, e.y1), (10.0, 20.0, 200.0, 75.0));
        assert!(scene_extent(&scene(r#"{"elements":[]}"#)).is_none());
    }

    #[test]
    fn catmull_rom_passes_through_the_points() {
        let pts = [[0.0, 0.0], [10.0, 10.0], [20.0, 0.0]];
        let segs = catmull_rom(&pts);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0][2], pts[1]);
        assert_eq!(segs[1][2], pts[2]);
    }

    #[test]
    fn arrowhead_wings_are_symmetric_about_the_shaft() {
        let (a, b) = arrowhead_wings([100.0, 0.0], [0.0, 0.0], false, 2.0).expect("head");
        assert!(
            (a[0] - b[0]).abs() < 1e-9,
            "wings share an x for a horizontal shaft"
        );
        assert!((a[1] + b[1]).abs() < 1e-9, "wings mirror across the shaft");
        assert!(a[0] < 100.0, "wings sit behind the tip");
        assert!(arrowhead_wings([1.0, 1.0], [1.0, 1.0], false, 1.0).is_none());
    }
}
