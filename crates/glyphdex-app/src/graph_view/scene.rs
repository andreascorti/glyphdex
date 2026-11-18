//! The draw list of one frame: what is on screen after culling, with its
//! emphasis (hover lights the neighbourhood, the rest dims) and which nodes get
//! a label. Pure, so it is tested and its cost can be measured without a GPU.

use std::collections::HashSet;

use glyphdex_graph::model::{EdgeKind, NodeKind};

use super::data::PageData;
use super::geometry::{
    P, Viewport, label_visible, node_in_view, screen_radius, segment_in_view, to_view,
};
use crate::canvas_tool::Camera;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeClass {
    /// Link and embed: dark and solid.
    Link,
    /// Folder and tag: thin and faint.
    Faint,
    /// A pending proposal: dashed.
    Proposed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    Normal,
    /// In the neighbourhood of the hovered or selected node.
    Lit,
    /// Outside it.
    Dim,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneEdge {
    pub a: P,
    pub b: P,
    pub class: EdgeClass,
    pub emphasis: Emphasis,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneNode {
    pub index: usize,
    pub center: P,
    pub radius: f64,
    pub hollow: bool,
    pub emphasis: Emphasis,
    pub selected: bool,
    pub hovered: bool,
    pub label: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Scene {
    pub edges: Vec<SceneEdge>,
    pub nodes: Vec<SceneNode>,
}

/// Labels beyond this many are dropped (the busiest frames stay cheap).
pub const MAX_LABELS: usize = 220;

pub struct SceneInput<'a> {
    pub data: &'a PageData,
    pub visible: &'a [bool],
    /// Indexes into `graph.edges` that are drawn (both ends visible).
    pub edges: &'a [usize],
    pub cam: Camera,
    pub viewport: Viewport,
    pub hovered: Option<usize>,
    pub selected: Option<usize>,
}

pub fn build_scene(inp: &SceneInput) -> Scene {
    let d = inp.data;
    let pos = d.positions();
    let focus = inp.hovered.or(inp.selected);
    let near: Option<HashSet<usize>> = focus.map(|f| {
        let id = d.graph.nodes[f].id;
        let mut s: HashSet<usize> = d
            .graph
            .adjacent(id)
            .iter()
            .map(|(o, _)| o.index())
            .collect();
        s.insert(f);
        s
    });
    let emphasis_of = |i: usize| match &near {
        None => Emphasis::Normal,
        Some(s) if s.contains(&i) => Emphasis::Lit,
        Some(_) => Emphasis::Dim,
    };
    let edge_emphasis = |s: usize, t: usize| match (focus, &near) {
        (Some(f), Some(_)) if s == f || t == f => Emphasis::Lit,
        (Some(_), Some(_)) => Emphasis::Dim,
        _ => Emphasis::Normal,
    };

    let mut scene = Scene::default();
    for &ei in inp.edges {
        let e = &d.graph.edges[ei];
        if e.source == e.target {
            continue;
        }
        let (s, t) = (e.source.index(), e.target.index());
        let (a, b) = (to_view(inp.cam, pos[s]), to_view(inp.cam, pos[t]));
        if !segment_in_view(a, b, inp.viewport) {
            continue;
        }
        let class = match e.kind {
            EdgeKind::Link | EdgeKind::Embed => EdgeClass::Link,
            EdgeKind::Folder | EdgeKind::Tag => EdgeClass::Faint,
            EdgeKind::Mention | EdgeKind::Similar | EdgeKind::Related => EdgeClass::Proposed,
        };
        scene.edges.push(SceneEdge {
            a,
            b,
            class,
            emphasis: edge_emphasis(s, t),
        });
    }
    for &(s, t) in &d.proposed {
        if !(inp.visible[s] && inp.visible[t]) {
            continue;
        }
        let (a, b) = (to_view(inp.cam, pos[s]), to_view(inp.cam, pos[t]));
        if segment_in_view(a, b, inp.viewport) {
            scene.edges.push(SceneEdge {
                a,
                b,
                class: EdgeClass::Proposed,
                emphasis: edge_emphasis(s, t),
            });
        }
    }

    let mut labels = 0;
    for (i, nd) in d.graph.nodes.iter().enumerate() {
        if !inp.visible[i] {
            continue;
        }
        let center = to_view(inp.cam, pos[i]);
        let radius = screen_radius(d.link_degree[i], inp.cam.zoom);
        if !node_in_view(center, radius, inp.viewport) {
            continue;
        }
        let hovered = inp.hovered == Some(i);
        let selected = inp.selected == Some(i);
        let emphasised = hovered || selected;
        let mut label = label_visible(d.rank[i], inp.cam.zoom, emphasised);
        // A label is for a note, a tag or a ghost; folder hubs name themselves
        // only when asked for (hover) to keep the picture calm.
        if nd.kind == NodeKind::Folder && !emphasised {
            label = false;
        }
        if label && !emphasised {
            labels += 1;
            if labels > MAX_LABELS {
                label = false;
            }
        }
        scene.nodes.push(SceneNode {
            index: i,
            center,
            radius,
            hollow: nd.kind == NodeKind::Ghost,
            emphasis: emphasis_of(i),
            selected,
            hovered,
            label,
        });
    }
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph_view::data::Filters;
    use glyphdex_graph::model::{Edge, Graph, Node, NodeId};

    fn grid(n: u32) -> PageData {
        let nodes: Vec<Node> = (0..n)
            .map(|i| Node {
                id: NodeId(i),
                kind: NodeKind::Note,
                label: format!("n{i}"),
                path: Some(format!("n{i}.md")),
                folder: String::new(),
            })
            .collect();
        let edges = (1..n)
            .map(|i| Edge::explicit(NodeId(i - 1), NodeId(i), EdgeKind::Link))
            .collect();
        PageData::from_graph(Graph::new(nodes, edges), None, &[])
    }

    fn input<'a>(
        d: &'a PageData,
        vis: &'a [bool],
        edges: &'a [usize],
        cam: Camera,
        hovered: Option<usize>,
    ) -> SceneInput<'a> {
        SceneInput {
            data: d,
            visible: vis,
            edges,
            cam,
            viewport: Viewport { w: 800.0, h: 600.0 },
            hovered,
            selected: None,
        }
    }

    #[test]
    fn culling_drops_what_is_off_screen() {
        let d = grid(30);
        let vis = d.visible_nodes(&Filters::default());
        let edges = d.visible_edges(&vis);
        let far = Camera {
            x: 1.0e6,
            y: 1.0e6,
            zoom: 1.0,
        };
        let s = build_scene(&input(&d, &vis, &edges, far, None));
        assert!(s.nodes.is_empty() && s.edges.is_empty());
        let fit = crate::graph_view::geometry::fit_camera(
            d.positions(),
            &vis,
            Viewport { w: 800.0, h: 600.0 },
        );
        let s = build_scene(&input(&d, &vis, &edges, fit, None));
        assert_eq!(s.nodes.len(), 30);
        assert_eq!(s.edges.len(), 29);
        // Hidden nodes are not drawn.
        let mut vis2 = vis.clone();
        vis2[3] = false;
        let edges2 = d.visible_edges(&vis2);
        let s = build_scene(&input(&d, &vis2, &edges2, fit, None));
        assert_eq!(s.nodes.len(), 29);
        assert_eq!(s.edges.len(), 27);
    }

    #[test]
    fn hover_lights_the_neighbourhood_and_dims_the_rest() {
        let d = grid(6);
        let vis = d.visible_nodes(&Filters::default());
        let edges = d.visible_edges(&vis);
        let fit = crate::graph_view::geometry::fit_camera(
            d.positions(),
            &vis,
            Viewport { w: 800.0, h: 600.0 },
        );
        let s = build_scene(&input(&d, &vis, &edges, fit, Some(2)));
        let em = |i: usize| s.nodes.iter().find(|n| n.index == i).unwrap().emphasis;
        assert_eq!(em(2), Emphasis::Lit);
        assert_eq!(em(1), Emphasis::Lit);
        assert_eq!(em(3), Emphasis::Lit);
        assert_eq!(em(5), Emphasis::Dim);
        let lit = s
            .edges
            .iter()
            .filter(|e| e.emphasis == Emphasis::Lit)
            .count();
        assert_eq!(lit, 2, "the two edges of the hovered node");
        assert!(s.nodes.iter().find(|n| n.index == 2).unwrap().label);
        let none = build_scene(&input(&d, &vis, &edges, fit, None));
        assert!(none.nodes.iter().all(|n| n.emphasis == Emphasis::Normal));
    }

    #[test]
    fn proposals_are_dashed_edges_between_visible_notes() {
        let nodes: Vec<Node> = (0..3)
            .map(|i| Node {
                id: NodeId(i),
                kind: NodeKind::Note,
                label: format!("n{i}"),
                path: Some(format!("n{i}.md")),
                folder: String::new(),
            })
            .collect();
        let g = Graph::new(
            nodes,
            vec![Edge::explicit(NodeId(0), NodeId(1), EdgeKind::Link)],
        );
        let d = PageData::from_graph(g, None, &[("n1.md".into(), "n2.md".into())]);
        let vis = vec![true; 3];
        let edges = d.visible_edges(&vis);
        let fit = crate::graph_view::geometry::fit_camera(
            d.positions(),
            &vis,
            Viewport { w: 800.0, h: 600.0 },
        );
        let s = build_scene(&input(&d, &vis, &edges, fit, None));
        assert_eq!(
            s.edges
                .iter()
                .filter(|e| e.class == EdgeClass::Proposed)
                .count(),
            1
        );
        assert_eq!(
            s.edges
                .iter()
                .filter(|e| e.class == EdgeClass::Link)
                .count(),
            1
        );
    }

    #[test]
    fn far_zoomed_out_only_hubs_have_labels() {
        let d = grid(60);
        let vis = d.visible_nodes(&Filters::default());
        let edges = d.visible_edges(&vis);
        let out = Camera {
            x: -400.0,
            y: -300.0,
            zoom: 0.25,
        };
        let s = build_scene(&input(&d, &vis, &edges, out, None));
        let labelled = s.nodes.iter().filter(|n| n.label).count();
        assert!(
            labelled > 0 && labelled < s.nodes.len(),
            "{labelled} of {}",
            s.nodes.len()
        );
    }
}
