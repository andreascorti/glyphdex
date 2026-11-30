//! The inline canvas block (A-prime, ADR 0002) as a gpui-component
//! `MarkdownPlugin`: a paragraph that is only `{canvas: id}` becomes the
//! drawing stored under that id in the note's frontmatter, rendered in the
//! document flow. Confirmed viable by the embed-canvas spike (ADR 0007).

use std::{collections::HashMap, sync::Arc};

use glyphdex_core::Note;
use glyphdex_draw::{scene::Scene, schema};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markdown::mdast;

use crate::canvas::scene_element;

const NODE_NAME: &str = "glyph-canvas";
/// The scale a drawing of natural width `natural` gets in a column `max` wide:
/// it shrinks to fit and grows at most [`MAX_CANVAS_UPSCALE`].
pub fn fit_scale(max: f32, natural: f32) -> f32 {
    (max / natural.max(1.0)).min(MAX_CANVAS_UPSCALE)
}

/// Widest a canvas is drawn; wider drawings scale down to fit.
pub const MAX_CANVAS_WIDTH: f32 = READING_WIDTH;
/// Widest column of note text, in the Preview and the editors. Wide windows
/// use it, narrow ones shrink it.
pub const READING_WIDTH: f32 = 1600.0;
/// How far a small drawing may grow to fill the column (1.0 is its own size).
pub const MAX_CANVAS_UPSCALE: f32 = 1.5;

/// Parsed scenes of one note, by canvas id.
pub type Scenes = Arc<HashMap<String, Arc<Scene>>>;

/// Load every `canvases:` payload of a note. Payloads that are not valid
/// drawings are skipped and reported in the second return value.
pub fn load_scenes(note: &Note) -> (Scenes, Vec<String>) {
    let mut scenes = HashMap::new();
    let mut errors = Vec::new();
    if let Some(fm) = &note.frontmatter {
        for c in &fm.canvases {
            match serde_json::from_value::<schema::Drawing>(c.value.clone()) {
                Ok(d) => {
                    scenes.insert(c.id.clone(), Arc::new(Scene::new(d)));
                }
                Err(e) => errors.push(format!("canvas `{}`: {e}", c.id)),
            }
        }
    }
    (Arc::new(scenes), errors)
}

/// The id of a `{canvas: id}` placeholder line, if `text` is exactly one.
pub fn placeholder_id(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    let id = inner.trim().strip_prefix("canvas:")?.trim();
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some(id)
}

#[derive(Debug, Clone, PartialEq)]
struct CanvasRef {
    id: String,
}

/// Called with a canvas id when the user asks to edit that drawing.
pub type OpenCanvas = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

pub struct CanvasPlugin {
    scenes: Scenes,
    on_open: Option<OpenCanvas>,
    on_delete: Option<OpenCanvas>,
    on_zoom: Option<OpenCanvas>,
}

impl CanvasPlugin {
    pub fn new(scenes: Scenes) -> Self {
        Self {
            scenes,
            on_open: None,
            on_delete: None,
            on_zoom: None,
        }
    }

    /// Show a "Zoom" button that opens the drawing in the zoom view.
    pub fn on_zoom(mut self, f: OpenCanvas) -> Self {
        self.on_zoom = Some(f);
        self
    }

    /// Show a "Delete" button next to "Edit drawing".
    pub fn on_delete(mut self, f: OpenCanvas) -> Self {
        self.on_delete = Some(f);
        self
    }

    /// Show an "Edit drawing" button and open on double-click.
    pub fn on_open(mut self, f: OpenCanvas) -> Self {
        self.on_open = Some(f);
        self
    }
}

impl MarkdownPlugin for CanvasPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        NODE_NAME
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Paragraph(p) = node else {
            return None;
        };
        let [mdast::Node::Text(t)] = p.children.as_slice() else {
            return None;
        };
        let id = placeholder_id(&t.value)?.to_string();
        Some(
            MarkdownNode::new(NODE_NAME, CanvasRef { id: id.clone() })
                .text(format!("[drawing {id}]"))
                .markdown(cx.node_source(node).unwrap_or(&t.value)),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Some(CanvasRef { id }) = node.data::<CanvasRef>() else {
            return div().into_any_element();
        };
        match self.scenes.get(id) {
            Some(scene) => {
                let drawing = scene_element(scene.clone(), MAX_CANVAS_WIDTH);
                let Some(open) = self.on_open.clone() else {
                    return div().my_3().child(drawing).into_any_element();
                };
                let (id_dbl, id_btn) = (id.clone(), id.clone());
                let open_btn = open.clone();
                // Full width so a drawing wider than the column shrinks to it
                // (a narrow window) instead of running off the edge.
                div()
                    .my_3()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .child(
                        div()
                            .id(SharedString::from(format!("canvas-{id}")))
                            // Full width capped at the drawing's own, so the
                            // drawing below can keep its aspect ratio.
                            .w_full()
                            .max_w(px(crate::canvas::drawn_width(scene, MAX_CANVAS_WIDTH)))
                            .debug_selector({
                                let id = id.clone();
                                move || format!("canvas-{id}")
                            })
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                                if ev.click_count >= 2 {
                                    open(&id_dbl, window, cx);
                                }
                            })
                            .child(drawing),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(SharedString::from(format!("edit-canvas-{id}")))
                                    .label("Edit drawing")
                                    .small()
                                    .on_click(move |_, window, cx| open_btn(&id_btn, window, cx)),
                            )
                            .when_some(self.on_zoom.clone(), |d, zoom| {
                                let id_zoom = id.clone();
                                d.child(
                                    Button::new(SharedString::from(format!("zoom-canvas-{id}")))
                                        .icon(Icon::new(IconName::ZoomIn))
                                        .label("Zoom")
                                        .small()
                                        .ghost()
                                        .on_click(move |_, window, cx| zoom(&id_zoom, window, cx)),
                                )
                            })
                            .when_some(self.on_delete.clone(), |d, del| {
                                let id_del = id.clone();
                                d.child(
                                    Button::new(SharedString::from(format!("delete-canvas-{id}")))
                                        .icon(Icon::new(IconName::Trash))
                                        .label("Delete")
                                        .small()
                                        .ghost()
                                        .on_click(move |_, window, cx| del(&id_del, window, cx)),
                                )
                            }),
                    )
                    .into_any_element()
            }
            None => div()
                .my_3()
                .text_color(rgb(0xd1242f))
                .child(format!(
                    "missing canvas `{id}` (no payload under `canvases:`)"
                ))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    #[test]
    fn drawings_shrink_to_a_narrow_column_and_grow_a_little_on_a_wide_one() {
        assert_eq!(fit_scale(400.0, 800.0), 0.5, "narrow window: scaled down");
        assert_eq!(
            fit_scale(1100.0, 720.0).min(1.53),
            1.5,
            "wide: capped growth"
        );
        let s = fit_scale(900.0, 720.0);
        assert!(s > 1.0 && s < 1.5, "fills the column: {s}");
        assert_eq!(fit_scale(1000.0, 0.0), MAX_CANVAS_UPSCALE, "empty is safe");
    }

    #[test]
    fn placeholder_is_recognised_strictly() {
        assert_eq!(placeholder_id("{canvas: diag1}"), Some("diag1"));
        assert_eq!(placeholder_id("  {canvas:diag-2}  "), Some("diag-2"));
        assert_eq!(placeholder_id("{canvas: }"), None);
        assert_eq!(placeholder_id("{canvas: two words}"), None);
        assert_eq!(placeholder_id("see {canvas: x} here"), None);
        assert_eq!(placeholder_id("canvas: x"), None);
    }

    #[test]
    fn scenes_load_from_frontmatter_and_bad_payloads_are_reported() {
        let note = Note::parse(
            "---\ncanvases:\n  ok: {\"elements\":[{\"id\":\"a\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":10,\"height\":10}]}\n  bad: {\"elements\":\"nope\"}\n---\n\n{canvas: ok}\n",
        );
        let (scenes, errors) = load_scenes(&note);
        assert!(scenes.contains_key("ok"));
        assert!(!scenes.contains_key("bad"));
        assert_eq!(errors.len(), 1, "{errors:?}");
    }
}
