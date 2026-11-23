//! Graph model: nodes, edges and adjacency (docs/integrations/16-knowledge-graph-plan.md).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u32);

impl NodeId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeKind {
    Note,
    Tag,
    Folder,
    Ghost,
    Entity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EdgeKind {
    Link,
    Embed,
    Tag,
    Folder,
    Mention,
    Similar,
    Related,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Origin {
    Explicit,
    Computed,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Status {
    Accepted,
    Proposed,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    /// Vault relative path for notes and folders, `None` otherwise.
    pub path: Option<String>,
    /// Containing folder (vault relative, empty for the root). For a folder
    /// node it is the parent folder.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub source: NodeId,
    pub target: NodeId,
    pub kind: EdgeKind,
    pub weight: f32,
    pub origin: Origin,
    pub status: Status,
}

impl Edge {
    /// An accepted, explicit edge of weight 1.
    pub fn explicit(source: NodeId, target: NodeId, kind: EdgeKind) -> Edge {
        Edge {
            source,
            target,
            kind,
            weight: 1.0,
            origin: Origin::Explicit,
            status: Status::Accepted,
        }
    }
}

/// Nodes and edges plus adjacency lists, built once by [`Graph::new`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    #[serde(skip)]
    adj: Vec<Vec<(NodeId, usize)>>,
    #[serde(skip)]
    out_deg: Vec<u32>,
    #[serde(skip)]
    in_deg: Vec<u32>,
    #[serde(skip)]
    by_path: std::collections::HashMap<String, NodeId>,
}

impl Graph {
    /// Builds the adjacency data. Node ids must equal their index.
    pub fn new(nodes: Vec<Node>, edges: Vec<Edge>) -> Graph {
        let mut g = Graph {
            nodes,
            edges,
            ..Graph::default()
        };
        g.reindex();
        g
    }

    /// Rebuilds adjacency; call after editing `nodes` or `edges` directly
    /// (also after deserializing).
    pub fn reindex(&mut self) {
        let n = self.nodes.len();
        self.adj = vec![Vec::new(); n];
        self.out_deg = vec![0; n];
        self.in_deg = vec![0; n];
        for (i, e) in self.edges.iter().enumerate() {
            let (s, t) = (e.source.index(), e.target.index());
            self.adj[s].push((e.target, i));
            if s != t {
                self.adj[t].push((e.source, i));
            }
            self.out_deg[s] += 1;
            self.in_deg[t] += 1;
        }
        self.by_path = self
            .nodes
            .iter()
            .filter_map(|n| {
                n.path
                    .as_ref()
                    .filter(|_| matches!(n.kind, NodeKind::Note | NodeKind::Folder))
                    .map(|p| (p.clone(), n.id))
            })
            .collect();
    }

    /// Adjacent nodes with the index of the connecting edge, both directions.
    pub fn adjacent(&self, id: NodeId) -> &[(NodeId, usize)] {
        &self.adj[id.index()]
    }

    /// Edge count touching the node (in plus out, a self loop counts twice).
    pub fn degree(&self, id: NodeId) -> usize {
        (self.out_deg[id.index()] + self.in_deg[id.index()]) as usize
    }

    pub fn in_degree(&self, id: NodeId) -> usize {
        self.in_deg[id.index()] as usize
    }

    pub fn out_degree(&self, id: NodeId) -> usize {
        self.out_deg[id.index()] as usize
    }

    pub fn find_by_path(&self, path: &str) -> Option<NodeId> {
        self.by_path.get(path).copied()
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    /// Nodes within `depth` hops of `id` (undirected), the node itself
    /// excluded, ordered by distance then id.
    pub fn neighbors(&self, id: NodeId, depth: usize) -> Vec<NodeId> {
        let mut dist = vec![usize::MAX; self.nodes.len()];
        dist[id.index()] = 0;
        let mut frontier = vec![id];
        let mut out = Vec::new();
        for d in 1..=depth {
            let mut next = Vec::new();
            for &u in &frontier {
                for &(v, _) in &self.adj[u.index()] {
                    if dist[v.index()] == usize::MAX {
                        dist[v.index()] = d;
                        next.push(v);
                    }
                }
            }
            next.sort();
            out.extend(&next);
            frontier = next;
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn node(i: u32, kind: NodeKind, label: &str) -> Node {
        Node {
            id: NodeId(i),
            kind,
            label: label.into(),
            path: (kind == NodeKind::Note).then(|| format!("{label}.md")),
            folder: String::new(),
        }
    }

    pub(crate) fn chain(n: u32) -> Graph {
        let nodes = (0..n)
            .map(|i| node(i, NodeKind::Note, &format!("n{i}")))
            .collect();
        let edges = (1..n)
            .map(|i| Edge::explicit(NodeId(i - 1), NodeId(i), EdgeKind::Link))
            .collect();
        Graph::new(nodes, edges)
    }

    #[test]
    fn degrees_and_neighbors() {
        let g = chain(5);
        assert_eq!(g.degree(NodeId(0)), 1);
        assert_eq!(g.degree(NodeId(2)), 2);
        assert_eq!(g.in_degree(NodeId(2)), 1);
        assert_eq!(g.neighbors(NodeId(2), 1), vec![NodeId(1), NodeId(3)]);
        assert_eq!(
            g.neighbors(NodeId(0), 3),
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );
        assert_eq!(g.find_by_path("n3.md"), Some(NodeId(3)));
        assert_eq!(g.find_by_path("nope.md"), None);
    }

    #[test]
    fn serde_roundtrip_then_reindex() {
        let g = chain(3);
        let json = serde_json::to_string(&g).unwrap();
        let mut back: Graph = serde_json::from_str(&json).unwrap();
        back.reindex();
        assert_eq!(back.degree(NodeId(1)), 2);
        assert_eq!(back.edges, g.edges);
    }
}
