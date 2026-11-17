//! GPUI painting of a [`Scene`]: edges in a few batched paths (one per style),
//! nodes as quads with a corner radius, labels as shaped lines.

use gpui_kit::*;

use super::geometry::P;
use super::scene::{EdgeClass, Emphasis, Scene};
use super::style::{self, Slot};

/// What the painter needs besides the scene: the colour slot of each node
/// (aligned with `scene.nodes`), the label text of those that have one, and
/// the theme.
pub struct Paint {
    pub scene: Scene,
    pub slots: Vec<Slot>,
    pub labels: Vec<Option<SharedString>>,
    pub dark: bool,
    pub background: Hsla,
    pub foreground: Hsla,
    pub accent: Hsla,
}

fn faded(mut c: Hsla, by: f32) -> Hsla {
    c.a *= by;
    c
}

fn point_at(origin: Point<Pixels>, p: P) -> Point<Pixels> {
    point(origin.x + px(p[0] as f32), origin.y + px(p[1] as f32))
}

/// One path with many separate segments.
fn stroke_batch(
    segments: &[(P, P)],
    origin: Point<Pixels>,
    width: f32,
    dash: bool,
    color: Hsla,
    window: &mut Window,
) {
    if segments.is_empty() {
        return;
    }
    let mut pb = PathBuilder::stroke(px(width));
    if dash {
        pb = pb.dash_array(&[px(5.0), px(4.0)]);
    }
    for (a, b) in segments {
        pb.move_to(point_at(origin, *a));
        pb.line_to(point_at(origin, *b));
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

pub fn paint(p: &Paint, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let origin = bounds.origin;
    let dark = p.dark;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let pick = |class: EdgeClass, em: Emphasis| -> Vec<(P, P)> {
            p.scene
                .edges
                .iter()
                .filter(|e| e.class == class && e.emphasis == em)
                .map(|e| (e.a, e.b))
                .collect()
        };
        // Faint skeleton first, then links, then proposals, lit edges last.
        for (class, width, dash, color) in [
            (EdgeClass::Faint, 0.8, false, style::faint_color(dark)),
            (EdgeClass::Link, 1.3, false, style::link_color(dark)),
            (EdgeClass::Proposed, 1.3, true, style::proposed_color(dark)),
        ] {
            stroke_batch(
                &pick(class, Emphasis::Normal),
                origin,
                width,
                dash,
                color,
                window,
            );
            stroke_batch(
                &pick(class, Emphasis::Dim),
                origin,
                width,
                dash,
                faded(color, 0.25),
                window,
            );
            stroke_batch(
                &pick(class, Emphasis::Lit),
                origin,
                width + 0.8,
                dash,
                if class == EdgeClass::Faint {
                    style::link_color(dark)
                } else {
                    color
                },
                window,
            );
        }

        for (n, slot) in p.scene.nodes.iter().zip(&p.slots) {
            let base = style::color(*slot, dark);
            let color = match n.emphasis {
                Emphasis::Dim => faded(base, 0.3),
                _ => base,
            };
            let r = n.radius as f32;
            let c = point_at(origin, n.center);
            let b = Bounds::new(
                point(c.x - px(r), c.y - px(r)),
                size(px(2.0 * r), px(2.0 * r)),
            );
            let (fill, border, width) = if n.hollow {
                (p.background, color, 1.6)
            } else if n.selected || n.hovered {
                (color, p.foreground, 2.0)
            } else {
                (color, faded(p.background, 0.9), 1.0)
            };
            window.paint_quad(quad(b, px(r), fill, px(width), border, BorderStyle::Solid));
            if n.selected {
                let ring = r + 4.0;
                let rb = Bounds::new(
                    point(c.x - px(ring), c.y - px(ring)),
                    size(px(2.0 * ring), px(2.0 * ring)),
                );
                window.paint_quad(quad(
                    rb,
                    px(ring),
                    gpui_kit::transparent_black(),
                    px(1.5),
                    p.accent,
                    BorderStyle::Solid,
                ));
            }
        }

        let font = window.text_style().font();
        for (n, text) in p.scene.nodes.iter().zip(&p.labels) {
            let Some(text) = text else { continue };
            let color = match n.emphasis {
                Emphasis::Dim => faded(p.foreground, 0.35),
                _ => p.foreground,
            };
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(text.clone(), px(11.0), &[run], None);
            let at = point_at(origin, [n.center[0] + n.radius + 4.0, n.center[1] - 7.0]);
            let _ = shaped.paint(at, px(14.0), TextAlign::Left, None, window, cx);
        }
    });
}
