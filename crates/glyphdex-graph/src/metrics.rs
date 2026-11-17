//! Graph metrics: degree, components, communities, paths, hubs. Everything
//! is deterministic: fixed node order and fixed tie breaks.

use std::collections::VecDeque;

use crate::model::{Graph, NodeId};

#[derive(Debug, Clone)]
pub struct Metrics {
    pub degree: Vec<u32>,
    /// Degree divided by the maximum degree (0 for an edgeless graph).
    pub centrality: Vec<f32>,
    /// Component index per node; components are numbered by lowest node id.
    pub component: Vec<u32>,
    pub component_count: usize,
    /// Community index per node (label propagation), numbered by lowest
    /// node id, so they are stable for equal graphs.
    pub community: Vec<u32>,
    pub community_count: usize,
}

impl Metrics {
    pub fn compute(g: &Graph) -> Metrics {
        let degree: Vec<u32> = g.nodes.iter().map(|n| g.degree(n.id) as u32).collect();
        let max = degree.iter().copied().max().unwrap_or(0).max(1) as f32;
        let centrality = degree.iter().map(|&d| d as f32 / max).collect();
        let (component, component_count) = components(g);
        let (community, community_count) = communities(g, 50);
        Metrics {
            degree,
            centrality,
            component,
            component_count,
            community,
            community_count,
        }
    }

    /// The `n` most connected nodes, by degree then lowest id.
    pub fn top_hubs(&self, n: usize) -> Vec<(NodeId, u32)> {
        let mut v: Vec<(NodeId, u32)> = self
            .degree
            .iter()
            .enumerate()
            .map(|(i, &d)| (NodeId(i as u32), d))
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(n);
        v
    }

    /// Node count per component, indexed by component number.
    pub fn component_sizes(&self) -> Vec<usize> {
        let mut s = vec![0; self.component_count];
        for &c in &self.component {
            s[c as usize] += 1;
        }
        s
    }
}

/// Renumbers labels by first appearance in node order.
fn renumber(labels: &[u32]) -> (Vec<u32>, usize) {
    let mut map = std::collections::HashMap::new();
    let out = labels
        .iter()
        .map(|l| {
            let next = map.len() as u32;
            *map.entry(*l).or_insert(next)
        })
        .collect();
    (out, map.len())
}

fn components(g: &Graph) -> (Vec<u32>, usize) {
    let n = g.nodes.len();
    let mut comp = vec![u32::MAX; n];
    let mut count = 0;
    for s in 0..n {
        if comp[s] != u32::MAX {
            continue;
        }
        comp[s] = count;
        let mut q = VecDeque::from([s]);
        while let Some(u) = q.pop_front() {
            for &(v, _) in g.adjacent(NodeId(u as u32)) {
                if comp[v.index()] == u32::MAX {
                    comp[v.index()] = count;
                    q.push_back(v.index());
                }
            }
        }
        count += 1;
    }
    (comp, count as usize)
}

/// Label propagation: nodes are visited in id order and take the label with
/// the highest summed edge weight among neighbours, ties broken by the
/// smallest label. An edge weighs more the more neighbours its ends share
/// (weight times one plus the common neighbours), so a lone bridge between
/// two dense groups does not merge them. Stops when stable or after
/// `max_iters`.
fn communities(g: &Graph, max_iters: usize) -> (Vec<u32>, usize) {
    let n = g.nodes.len();
    let sorted: Vec<Vec<u32>> = (0..n)
        .map(|u| {
            let mut v: Vec<u32> = g
                .adjacent(NodeId(u as u32))
                .iter()
                .map(|a| a.0.0)
                .filter(|&x| x as usize != u)
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        })
        .collect();
    let common = |a: usize, b: usize| -> f32 {
        let (x, y) = (&sorted[a], &sorted[b]);
        let (mut i, mut j, mut c) = (0, 0, 0);
        while i < x.len() && j < y.len() {
            match x[i].cmp(&y[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    c += 1;
                    i += 1;
                    j += 1;
                }
            }
        }
        c as f32
    };
    let ew: Vec<f32> = g
        .edges
        .iter()
        .map(|e| e.weight * (1.0 + common(e.source.index(), e.target.index())))
        .collect();
    let mut label: Vec<u32> = (0..n as u32).collect();
    for _ in 0..max_iters {
        let mut changed = false;
        for u in 0..n {
            let adj = g.adjacent(NodeId(u as u32));
            if adj.is_empty() {
                continue;
            }
            let mut score: Vec<(u32, f32)> = Vec::new();
            for &(v, ei) in adj {
                let l = label[v.index()];
                let w = ew[ei];
                match score.iter_mut().find(|(k, _)| *k == l) {
                    Some(s) => s.1 += w,
                    None => score.push((l, w)),
                }
            }
            let best = score
                .iter()
                .copied()
                .reduce(|a, b| {
                    if b.1 > a.1 || (b.1 == a.1 && b.0 < a.0) {
                        b
                    } else {
                        a
                    }
                })
                .map(|s| s.0)
                .unwrap_or(label[u]);
            // Keep the current label when it ties with the best, so stable
            // communities do not flip around.
            let cur = score.iter().find(|(k, _)| *k == label[u]).map(|s| s.1);
            let top = score.iter().map(|s| s.1).fold(0.0, f32::max);
            if cur.is_some_and(|c| c >= top) {
                continue;
            }
            if best != label[u] {
                label[u] = best;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    renumber(&label)
}

/// Shortest path by hop count (undirected), `from` and `to` included, or
/// `None` when they are not connected. Ties resolve to the lowest ids.
pub fn shortest_path(g: &Graph, from: NodeId, to: NodeId) -> Option<Vec<NodeId>> {
    let n = g.nodes.len();
    let mut prev = vec![u32::MAX; n];
    let mut seen = vec![false; n];
    seen[from.index()] = true;
    let mut q = VecDeque::from([from]);
    while let Some(u) = q.pop_front() {
        if u == to {
            let mut path = vec![to];
            let mut cur = to;
            while cur != from {
                cur = NodeId(prev[cur.index()]);
                path.push(cur);
            }
            path.reverse();
            return Some(path);
        }
        let mut next: Vec<NodeId> = g.adjacent(u).iter().map(|a| a.0).collect();
        next.sort();
        for v in next {
            if !seen[v.index()] {
                seen[v.index()] = true;
                prev[v.index()] = u.0;
                q.push_back(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{chain, node};
    use crate::model::{Edge, EdgeKind, NodeKind};

    fn two_cliques() -> Graph {
        // 5-cliques 0..5 and 5..10, bridge 4-5, isolated 10.
        let nodes = (0..11)
            .map(|i| node(i, NodeKind::Note, &format!("n{i}")))
            .collect();
        let mut pairs = vec![(4, 5)];
        for base in [0, 5] {
            for a in 0..5 {
                for b in a + 1..5 {
                    pairs.push((base + a, base + b));
                }
            }
        }
        let edges = pairs
            .iter()
            .map(|&(a, b)| Edge::explicit(NodeId(a), NodeId(b), EdgeKind::Link))
            .collect();
        Graph::new(nodes, edges)
    }

    #[test]
    fn components_and_degree() {
        let g = two_cliques();
        let m = Metrics::compute(&g);
        assert_eq!(m.component_count, 2);
        assert_eq!(m.component_sizes(), vec![10, 1]);
        assert_eq!(m.degree[4], 5);
        assert_eq!(m.top_hubs(2), vec![(NodeId(4), 5), (NodeId(5), 5)]);
        assert_eq!(m.centrality[10], 0.0);
        assert_eq!(m.centrality[4], 1.0);
    }

    #[test]
    fn communities_split_cliques_and_are_deterministic() {
        let g = two_cliques();
        let a = Metrics::compute(&g);
        let b = Metrics::compute(&g);
        assert_eq!(a.community, b.community);
        assert!(a.community[..5].iter().all(|&c| c == a.community[0]));
        assert!(a.community[5..10].iter().all(|&c| c == a.community[5]));
        assert_ne!(a.community[0], a.community[5]);
        assert_eq!(a.community_count, 3); // two cliques and the isolated node
    }

    #[test]
    fn paths() {
        let g = chain(5);
        let p = shortest_path(&g, NodeId(0), NodeId(4)).unwrap();
        assert_eq!(p.len(), 5);
        assert_eq!(p[2], NodeId(2));
        assert_eq!(
            shortest_path(&g, NodeId(3), NodeId(3)),
            Some(vec![NodeId(3)])
        );
        let g = two_cliques();
        assert!(shortest_path(&g, NodeId(0), NodeId(10)).is_none());
        assert_eq!(shortest_path(&g, NodeId(0), NodeId(9)).unwrap().len(), 4);
    }

    #[test]
    fn empty_graph_is_fine() {
        let m = Metrics::compute(&Graph::default());
        assert_eq!(m.component_count, 0);
        assert!(m.top_hubs(3).is_empty());
    }
}
