//! Orphans, ghosts, local graph and backlinks.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{EdgeKind, Graph, Node, NodeId, NodeKind};

/// Edges that connect two notes (or a note and a ghost) by content.
fn is_content(k: EdgeKind) -> bool {
    !matches!(k, EdgeKind::Folder | EdgeKind::Tag)
}

/// Notes with no note-to-note link in or out. Folder and tag edges are
/// ignored; a link to or from a ghost counts as not connected to a note.
pub fn orphans(g: &Graph) -> Vec<NodeId> {
    let mut linked = vec![false; g.nodes.len()];
    for e in &g.edges {
        if !is_content(e.kind) {
            continue;
        }
        let both_notes =
            g.node(e.source).kind == NodeKind::Note && g.node(e.target).kind == NodeKind::Note;
        if both_notes && e.source != e.target {
            linked[e.source.index()] = true;
            linked[e.target.index()] = true;
        }
    }
    g.nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Note && !linked[n.id.index()])
        .map(|n| n.id)
        .collect()
}

/// A meeting note: one of its folders has "meeting" in its name (any case).
/// Meeting notes are dated records, one per meeting, and are rarely linked.
pub fn is_meeting_note(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop(); // the file name is not a folder
    parts.iter().any(|d| d.to_lowercase().contains("meeting"))
}

/// [`orphans`] without the meeting notes: the list worth acting on.
pub fn orphans_without_meetings(g: &Graph) -> Vec<NodeId> {
    orphans(g)
        .into_iter()
        .filter(|id| {
            g.node(*id)
                .path
                .as_deref()
                .is_none_or(|p| !is_meeting_note(p))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostRow {
    pub target: String,
    pub node: NodeId,
    /// Paths of the notes that link to it, sorted.
    pub referenced_by: Vec<String>,
}

/// Unresolved link targets, most referenced first, then by name.
pub fn ghosts(g: &Graph) -> Vec<GhostRow> {
    let mut by: BTreeMap<NodeId, BTreeSet<String>> = BTreeMap::new();
    for e in &g.edges {
        let t = g.node(e.target);
        if t.kind == NodeKind::Ghost
            && let Some(p) = &g.node(e.source).path
        {
            by.entry(e.target).or_default().insert(p.clone());
        }
    }
    let mut rows: Vec<GhostRow> = g
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Ghost)
        .map(|n| GhostRow {
            target: n.label.clone(),
            node: n.id,
            referenced_by: by.remove(&n.id).unwrap_or_default().into_iter().collect(),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.referenced_by
            .len()
            .cmp(&a.referenced_by.len())
            .then_with(|| a.target.cmp(&b.target))
    });
    rows
}

#[derive(Debug, Clone, PartialEq)]
pub struct Subgraph {
    pub center: NodeId,
    /// Nodes within the depth, the center first, then by distance and id.
    pub nodes: Vec<NodeId>,
    /// Indexes into `Graph::edges` of edges between included nodes.
    pub edges: Vec<usize>,
}

/// The neighbourhood of `note` up to `depth` hops, including folder and tag
/// nodes only when they are within reach through their edges.
pub fn local_graph(g: &Graph, note: NodeId, depth: usize) -> Subgraph {
    let mut nodes = vec![note];
    nodes.extend(g.neighbors(note, depth));
    let set: BTreeSet<NodeId> = nodes.iter().copied().collect();
    let edges = g
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| set.contains(&e.source) && set.contains(&e.target))
        .map(|(i, _)| i)
        .collect();
    Subgraph {
        center: note,
        nodes,
        edges,
    }
}

/// Notes that link to or embed `note`, sorted by path.
pub fn backlinks(g: &Graph, note: NodeId) -> Vec<&Node> {
    let mut v: Vec<&Node> = g
        .edges
        .iter()
        .filter(|e| {
            e.target == note
                && e.source != note
                && matches!(e.kind, EdgeKind::Link | EdgeKind::Embed)
        })
        .map(|e| g.node(e.source))
        .filter(|n| n.kind == NodeKind::Note)
        .collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    v.dedup_by(|a, b| a.id == b.id);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{BuildOptions, build_graph, tests::dex};

    fn graph() -> Graph {
        let (_d, v) = dex(&[
            ("a.md", "[[b]] [[Ghost]] #t"),
            ("b.md", "![[c]]"),
            ("c.md", "x"),
            ("d/lonely.md", "#t"),
            ("e.md", "[[Ghost]] [[Other]]"),
            ("f.md", "[[b]]"),
        ]);
        build_graph(&v, &BuildOptions::default()).unwrap()
    }

    fn id(g: &Graph, label: &str) -> NodeId {
        g.nodes.iter().find(|n| n.label == label).unwrap().id
    }

    #[test]
    fn meeting_notes_are_found_by_their_folder() {
        assert!(is_meeting_note("02 Meeting Notes/UIS/25-05-05.md"));
        assert!(is_meeting_note("Team meetings/x.md"));
        assert!(
            !is_meeting_note("Meeting plan.md"),
            "a file name is not a folder"
        );
        assert!(!is_meeting_note("00 Archi notes/Cockpit.md"));
    }

    #[test]
    fn orphans_ignore_folder_tag_and_ghost_edges() {
        let g = graph();
        let o: Vec<&str> = orphans(&g)
            .iter()
            .map(|&i| g.node(i).label.as_str())
            .collect();
        assert_eq!(o, vec!["lonely", "e"]);
    }

    #[test]
    fn ghosts_sorted_by_references() {
        let g = graph();
        let rows = ghosts(&g);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].target, "Ghost");
        assert_eq!(rows[0].referenced_by, vec!["a.md", "e.md"]);
        assert_eq!(rows[1].target, "Other");
    }

    #[test]
    fn local_graph_depth() {
        let g = graph();
        let b = id(&g, "b");
        let one = local_graph(&g, b, 1);
        let labels: Vec<&str> = one
            .nodes
            .iter()
            .map(|&i| g.node(i).label.as_str())
            .collect();
        assert_eq!(labels[0], "b");
        for l in ["a", "c", "f"] {
            assert!(labels.contains(&l), "{l}");
        }
        assert!(!labels.contains(&"Ghost"));
        let two = local_graph(&g, b, 2);
        assert!(two.nodes.iter().any(|&i| g.node(i).label == "Ghost"));
        for &ei in &one.edges {
            assert!(one.nodes.contains(&g.edges[ei].source));
        }
    }

    #[test]
    fn backlinks_sorted() {
        let g = graph();
        let b = backlinks(&g, id(&g, "b"));
        let l: Vec<&str> = b.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(l, vec!["a", "f"]);
        let c = backlinks(&g, id(&g, "c"));
        assert_eq!(c.len(), 1); // the embed counts
    }
}
