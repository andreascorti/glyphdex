//! The inline canvas block (A-prime, ADR 0002) as a gpui-component
//! `MarkdownPlugin`: a paragraph that is only `{canvas: id}` becomes the
//! drawing stored under that id in the note's frontmatter, rendered in the
//! document flow. Confirmed viable by the embed-canvas spike (ADR 0007).

use std::{collections::HashMap, sync::Arc};

use glyphdex_core::Note;
use glyphdex_draw::{scene::Scene, schema};
use gpui_kit::component::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin};
use gpui_kit::*;
use markdown::mdast;

use crate::canvas::scene_element;

const NODE_NAME: &str = "glyph-canvas";
/// Widest a canvas is drawn; wider drawings scale down to fit.
const MAX_CANVAS_WIDTH: f32 = 880.0;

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

pub struct CanvasPlugin {
    scenes: Scenes,
}

impl CanvasPlugin {
    pub fn new(scenes: Scenes) -> Self {
        Self { scenes }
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
            Some(scene) => div()
                .my_3()
                .child(scene_element(scene.clone(), MAX_CANVAS_WIDTH))
                .into_any_element(),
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
