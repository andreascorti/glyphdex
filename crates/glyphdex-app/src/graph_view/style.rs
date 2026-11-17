//! Colours of the graph view. Which colour a node gets is pure (a `Slot`);
//! the slot becomes a real colour for the light or the dark theme at paint
//! time.

use gpui_kit::{Hsla, hsla};

use super::data::PageData;
use glyphdex_graph::model::NodeKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// By top level folder (the default, ADR 0011).
    Folder,
    /// By the first tag of the note.
    Tag,
    /// By community (label propagation).
    Community,
}

impl ColorMode {
    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Folder => "Colour: folder",
            ColorMode::Tag => "Colour: tag",
            ColorMode::Community => "Colour: community",
        }
    }

    pub fn next(self) -> ColorMode {
        match self {
            ColorMode::Folder => ColorMode::Tag,
            ColorMode::Tag => ColorMode::Community,
            ColorMode::Community => ColorMode::Folder,
        }
    }
}

/// Distinct hues for folders and communities.
const HUES: [f32; 9] = [0.58, 0.08, 0.38, 0.95, 0.13, 0.50, 0.72, 0.02, 0.27];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// One of the category hues.
    Hue(usize),
    /// Notes with no folder, or no tag in tag mode.
    Neutral,
    /// Tag nodes (purple, ADR 0011).
    Tag,
    /// Unresolved links (grey, drawn hollow).
    Ghost,
}

/// The colour slot of node `i`.
pub fn slot(mode: ColorMode, d: &PageData, i: usize) -> Slot {
    let kind = d.graph.nodes[i].kind;
    match kind {
        NodeKind::Tag | NodeKind::Entity => return Slot::Tag,
        NodeKind::Ghost => return Slot::Ghost,
        NodeKind::Note | NodeKind::Folder => {}
    }
    match mode {
        ColorMode::Folder => d
            .folders
            .iter()
            .position(|f| *f == d.top_folder[i])
            .map_or(Slot::Neutral, |p| Slot::Hue(p % HUES.len())),
        ColorMode::Tag => match d.first_tag[i] {
            Some(t) => Slot::Hue(t % HUES.len()),
            None => Slot::Neutral,
        },
        ColorMode::Community => Slot::Hue(d.community[i] as usize % HUES.len()),
    }
}

/// The colour of a slot in the light or the dark theme.
pub fn color(slot: Slot, dark: bool) -> Hsla {
    let (s, l) = if dark { (0.65, 0.62) } else { (0.62, 0.46) };
    match slot {
        Slot::Hue(h) => hsla(HUES[h % HUES.len()], s, l, 1.0),
        Slot::Neutral => hsla(0.6, 0.12, if dark { 0.6 } else { 0.5 }, 1.0),
        Slot::Tag => hsla(0.76, s, if dark { 0.68 } else { 0.5 }, 1.0),
        Slot::Ghost => hsla(0.0, 0.0, 0.55, 1.0),
    }
}

/// Link edges are dark and solid, the skeleton edges thin and faint.
pub fn link_color(dark: bool) -> Hsla {
    hsla(0.6, 0.1, if dark { 0.82 } else { 0.2 }, 0.85)
}

pub fn faint_color(dark: bool) -> Hsla {
    hsla(0.6, 0.1, if dark { 0.7 } else { 0.4 }, 0.22)
}

pub fn proposed_color(dark: bool) -> Hsla {
    hsla(0.08, 0.85, if dark { 0.65 } else { 0.5 }, 0.9)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_graph::model::{Edge, EdgeKind, Graph, Node, NodeId};

    fn data() -> PageData {
        let mk = |i: u32, kind, label: &str, path: Option<&str>, folder: &str| Node {
            id: NodeId(i),
            kind,
            label: label.into(),
            path: path.map(Into::into),
            folder: folder.into(),
        };
        let nodes = vec![
            mk(0, NodeKind::Note, "a", Some("A/a.md"), "A"),
            mk(1, NodeKind::Note, "b", Some("B/b.md"), "B"),
            mk(2, NodeKind::Note, "r", Some("r.md"), ""),
            mk(3, NodeKind::Tag, "t", None, ""),
            mk(4, NodeKind::Ghost, "g", None, ""),
        ];
        let edges = vec![Edge::explicit(NodeId(0), NodeId(3), EdgeKind::Tag)];
        PageData::from_graph(Graph::new(nodes, edges), None, &[])
    }

    #[test]
    fn folder_mode_gives_each_top_folder_a_hue_and_the_root_none() {
        let d = data();
        assert_eq!(slot(ColorMode::Folder, &d, 0), Slot::Hue(0));
        assert_eq!(slot(ColorMode::Folder, &d, 1), Slot::Hue(1));
        assert_eq!(slot(ColorMode::Folder, &d, 2), Slot::Neutral);
        assert_eq!(slot(ColorMode::Folder, &d, 3), Slot::Tag);
        assert_eq!(slot(ColorMode::Folder, &d, 4), Slot::Ghost);
    }

    #[test]
    fn tag_and_community_modes_colour_by_their_own_key() {
        let d = data();
        assert!(matches!(slot(ColorMode::Tag, &d, 0), Slot::Hue(_)));
        assert_eq!(slot(ColorMode::Tag, &d, 1), Slot::Neutral, "no tag");
        assert!(matches!(slot(ColorMode::Community, &d, 1), Slot::Hue(_)));
        assert_eq!(ColorMode::Folder.next().next().next(), ColorMode::Folder);
    }

    #[test]
    fn dark_and_light_differ() {
        assert_ne!(color(Slot::Hue(0), true), color(Slot::Hue(0), false));
        assert_ne!(link_color(true), link_color(false));
    }
}
