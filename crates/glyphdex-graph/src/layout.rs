//! Deterministic force directed layout: Barnes-Hut repulsion, springs by
//! edge kind, gravity per community, positions seeded from a hash of the
//! node key (no randomness, no threads), so the same graph always gives the
//! same positions and they can be cached.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::metrics::Metrics;
use crate::model::{EdgeKind, Graph, Node, NodeId, NodeKind};

#[derive(Debug, Clone)]
pub struct LayoutOptions {
    /// Spring strength multiplier per edge kind (times the edge weight).
    pub link: f32,
    pub embed: f32,
    pub tag: f32,
    pub folder: f32,
    /// Mention, Similar and Related edges.
    pub suggested: f32,
    pub rest_length: f32,
    pub repulsion: f32,
    /// Pull towards the origin.
    pub gravity: f32,
    /// Pull towards the centroid of the node's community.
    pub community_gravity: f32,
    /// Barnes-Hut opening angle.
    pub theta: f32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        LayoutOptions {
            link: 1.0,
            embed: 0.8,
            tag: 0.4,
            folder: 0.5,
            suggested: 0.3,
            rest_length: 30.0,
            repulsion: 60.0,
            gravity: 0.03,
            community_gravity: 0.05,
            theta: 0.9,
        }
    }
}

impl LayoutOptions {
    fn kind_strength(&self, k: EdgeKind) -> f32 {
        match k {
            EdgeKind::Link => self.link,
            EdgeKind::Embed => self.embed,
            EdgeKind::Tag => self.tag,
            EdgeKind::Folder => self.folder,
            EdgeKind::Mention | EdgeKind::Similar | EdgeKind::Related => self.suggested,
        }
    }
}

/// Stable key of a node across rebuilds: its path, or kind and label.
pub fn node_key(n: &Node) -> String {
    match (&n.path, n.kind) {
        (Some(p), NodeKind::Folder) => format!("folder:{p}"),
        (Some(p), _) => p.clone(),
        (None, k) => format!("{k:?}:{}", n.label).to_lowercase(),
    }
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    // final avalanche so close keys give distant seeds
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51afd7ed558ccd);
    h ^= h >> 33;
    h
}

fn seed_position(key: &str, radius: f32) -> (f32, f32) {
    let h = fnv(key);
    let u = (h & 0xffff_ffff) as f32 / 4_294_967_296.0;
    let v = (h >> 32) as f32 / 4_294_967_296.0;
    let r = radius * u.sqrt();
    let a = v * std::f32::consts::TAU;
    (r * a.cos(), r * a.sin())
}

/// Positions by node key, as JSON. A `BTreeMap` keeps the output stable.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutCache {
    pub positions: BTreeMap<String, (f32, f32)>,
}

impl LayoutCache {
    pub fn from_layout(g: &Graph, l: &Layout) -> LayoutCache {
        LayoutCache {
            positions: g
                .nodes
                .iter()
                .zip(l.positions())
                .map(|(n, &p)| (node_key(n), p))
                .collect(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> Option<LayoutCache> {
        serde_json::from_str(s).ok()
    }
}

const NONE: u32 = u32::MAX;
const MAX_DEPTH: u32 = 40;

struct Cell {
    x0: f32,
    y0: f32,
    size: f32,
    mass: f32,
    cx: f32,
    cy: f32,
    child: [u32; 4],
    /// Single point held by a leaf.
    point: u32,
}

struct Quad {
    cells: Vec<Cell>,
}

impl Quad {
    fn build(pos: &[(f32, f32)]) -> Quad {
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in pos {
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
        }
        let size = (maxx - minx).max(maxy - miny).max(1.0) * 1.001;
        let mut q = Quad {
            cells: Vec::with_capacity(pos.len() * 2),
        };
        q.cells.push(Cell::new(minx, miny, size));
        for i in 0..pos.len() {
            q.insert(0, i as u32, pos, 0);
        }
        q
    }

    fn quadrant(c: &Cell, x: f32, y: f32) -> usize {
        let h = c.size / 2.0;
        (usize::from(x >= c.x0 + h)) | (usize::from(y >= c.y0 + h) << 1)
    }

    fn child_for(&mut self, ci: usize, q: usize) -> usize {
        if self.cells[ci].child[q] == NONE {
            let c = &self.cells[ci];
            let h = c.size / 2.0;
            let cell = Cell::new(
                c.x0 + if q & 1 == 1 { h } else { 0.0 },
                c.y0 + if q & 2 == 2 { h } else { 0.0 },
                h,
            );
            self.cells.push(cell);
            self.cells[ci].child[q] = (self.cells.len() - 1) as u32;
        }
        self.cells[ci].child[q] as usize
    }

    fn insert(&mut self, ci: usize, p: u32, pos: &[(f32, f32)], depth: u32) {
        let (x, y) = pos[p as usize];
        let c = &mut self.cells[ci];
        let m = c.mass;
        c.cx = (c.cx * m + x) / (m + 1.0);
        c.cy = (c.cy * m + y) / (m + 1.0);
        c.mass = m + 1.0;
        let internal = c.child.iter().any(|&k| k != NONE);
        if m == 0.0 {
            c.point = p;
            return;
        }
        if depth >= MAX_DEPTH {
            c.point = NONE; // merged points: acts as one heavy body
            return;
        }
        if !internal {
            // Leaf holding one point: push it down, then the new one.
            let old = c.point;
            if old == NONE {
                return;
            }
            c.point = NONE;
            let (ox, oy) = pos[old as usize];
            let q = Quad::quadrant(&self.cells[ci], ox, oy);
            let k = self.child_for(ci, q);
            self.insert_into_fresh(k, old, pos);
        }
        let q = Quad::quadrant(&self.cells[ci], x, y);
        let k = self.child_for(ci, q);
        self.insert(k, p, pos, depth + 1);
    }

    fn insert_into_fresh(&mut self, ci: usize, p: u32, pos: &[(f32, f32)]) {
        let (x, y) = pos[p as usize];
        let c = &mut self.cells[ci];
        c.cx = x;
        c.cy = y;
        c.mass = 1.0;
        c.point = p;
    }
}

impl Cell {
    fn new(x0: f32, y0: f32, size: f32) -> Cell {
        Cell {
            x0,
            y0,
            size,
            mass: 0.0,
            cx: 0.0,
            cy: 0.0,
            child: [NONE; 4],
            point: NONE,
        }
    }
}

pub struct Layout {
    opts: LayoutOptions,
    pos: Vec<(f32, f32)>,
    vel: Vec<(f32, f32)>,
    pinned: Vec<bool>,
    /// (source, target, spring strength)
    springs: Vec<(u32, u32, f32)>,
    degree: Vec<u32>,
    community: Vec<u32>,
    community_count: usize,
    alpha: f32,
}

const ALPHA_MIN: f32 = 0.001;
const ALPHA_DECAY: f32 = 0.0228; // 300 steps from 1 to ALPHA_MIN
const FRICTION: f32 = 0.6;

impl Layout {
    pub fn new(g: &Graph, opts: &LayoutOptions) -> Layout {
        Layout::with_cache(g, opts, None)
    }

    /// Like `new`, but nodes found in `cache` start at their cached
    /// position (and the layout starts cooler, so it stays close to it).
    pub fn with_cache(g: &Graph, opts: &LayoutOptions, cache: Option<&LayoutCache>) -> Layout {
        let n = g.nodes.len();
        let radius = opts.rest_length * (n as f32).sqrt().max(1.0);
        let mut hits = 0;
        let pos: Vec<(f32, f32)> = g
            .nodes
            .iter()
            .map(|node| {
                let key = node_key(node);
                match cache.and_then(|c| c.positions.get(&key)) {
                    Some(&p) if p.0.is_finite() && p.1.is_finite() => {
                        hits += 1;
                        p
                    }
                    _ => seed_position(&key, radius),
                }
            })
            .collect();
        let m = Metrics::compute(g);
        let springs = g
            .edges
            .iter()
            .filter(|e| e.source != e.target)
            .map(|e| {
                (
                    e.source.0,
                    e.target.0,
                    opts.kind_strength(e.kind) * e.weight,
                )
            })
            .collect();
        Layout {
            opts: opts.clone(),
            pos,
            vel: vec![(0.0, 0.0); n],
            pinned: vec![false; n],
            springs,
            degree: m.degree.clone(),
            community: m.community,
            community_count: m.community_count,
            alpha: if n > 0 && hits == n { 0.3 } else { 1.0 },
        }
    }

    pub fn positions(&self) -> &[(f32, f32)] {
        &self.pos
    }

    /// True once the simulation has cooled down.
    pub fn is_cool(&self) -> bool {
        self.alpha < ALPHA_MIN
    }

    /// Fixes a node at `pos` (dragging) and warms the simulation up so its
    /// neighbours follow. Call again for every drag move.
    pub fn pin(&mut self, node: NodeId, pos: (f32, f32)) {
        let i = node.index();
        self.pos[i] = pos;
        self.vel[i] = (0.0, 0.0);
        self.pinned[i] = true;
        self.alpha = self.alpha.max(0.3);
    }

    pub fn unpin(&mut self, node: NodeId) {
        self.pinned[node.index()] = false;
    }

    /// Runs `n` steps; returns the largest displacement of the last one.
    pub fn step(&mut self, n: usize) -> f32 {
        let mut moved = 0.0;
        for _ in 0..n {
            moved = self.step_once();
        }
        moved
    }

    /// Steps until the largest displacement drops below `tolerance`, the
    /// simulation has cooled, or `max_iters` is reached. Returns the number
    /// of steps taken.
    pub fn run_until_settled(&mut self, max_iters: usize, tolerance: f32) -> usize {
        for i in 0..max_iters {
            let moved = self.step_once();
            if moved < tolerance || self.is_cool() {
                return i + 1;
            }
        }
        max_iters
    }

    fn step_once(&mut self) -> f32 {
        let n = self.pos.len();
        if n == 0 {
            return 0.0;
        }
        self.alpha = (self.alpha * (1.0 - ALPHA_DECAY)).max(0.0);
        let mut force = vec![(0.0f32, 0.0f32); n];

        // Repulsion (Barnes-Hut).
        let quad = Quad::build(&self.pos);
        let theta2 = self.opts.theta * self.opts.theta;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        for i in 0..n {
            let (px, py) = self.pos[i];
            let (mut fx, mut fy) = (0.0f32, 0.0f32);
            stack.push(0);
            while let Some(ci) = stack.pop() {
                let c = &quad.cells[ci as usize];
                if c.mass == 0.0 || (c.point == i as u32) {
                    continue;
                }
                let mut dx = c.cx - px;
                let mut dy = c.cy - py;
                let mut d2 = dx * dx + dy * dy;
                let internal = c.child.iter().any(|&k| k != NONE);
                if internal && c.size * c.size >= theta2 * d2 {
                    stack.extend(c.child.iter().copied().filter(|&k| k != NONE));
                    continue;
                }
                if d2 < 1.0 {
                    // Coincident: push apart along a fixed per-node direction.
                    let a = (i as f32) * 2.399_963;
                    dx = a.cos();
                    dy = a.sin();
                    d2 = 1.0;
                }
                // 1/d falloff: force magnitude = k * mass / d.
                let f = self.opts.repulsion * c.mass / d2;
                fx -= dx * f;
                fy -= dy * f;
            }
            force[i] = (fx, fy);
        }

        // Springs, softened for hubs by the smaller endpoint degree.
        for &(s, t, k) in &self.springs {
            let (s, t) = (s as usize, t as usize);
            let dx = self.pos[t].0 - self.pos[s].0;
            let dy = self.pos[t].1 - self.pos[s].1;
            let d = (dx * dx + dy * dy).sqrt().max(0.01);
            let bias = 1.0 / self.degree[s].min(self.degree[t]).max(1) as f32;
            let f = k * bias * (d - self.opts.rest_length) / d;
            force[s].0 += dx * f;
            force[s].1 += dy * f;
            force[t].0 -= dx * f;
            force[t].1 -= dy * f;
        }

        // Gravity: to the origin and to the community centroid.
        let mut cen = vec![(0.0f32, 0.0f32, 0.0f32); self.community_count];
        for i in 0..n {
            let c = &mut cen[self.community[i] as usize];
            c.0 += self.pos[i].0;
            c.1 += self.pos[i].1;
            c.2 += 1.0;
        }
        for i in 0..n {
            let c = cen[self.community[i] as usize];
            let (gx, gy) = (c.0 / c.2, c.1 / c.2);
            force[i].0 -= self.pos[i].0 * self.opts.gravity
                + (self.pos[i].0 - gx) * self.opts.community_gravity;
            force[i].1 -= self.pos[i].1 * self.opts.gravity
                + (self.pos[i].1 - gy) * self.opts.community_gravity;
        }

        let max_step = self.opts.rest_length * 4.0;
        let mut moved = 0.0f32;
        for i in 0..n {
            if self.pinned[i] {
                continue;
            }
            let v = &mut self.vel[i];
            v.0 = (v.0 + force[i].0 * self.alpha) * FRICTION;
            v.1 = (v.1 + force[i].1 * self.alpha) * FRICTION;
            let len = (v.0 * v.0 + v.1 * v.1).sqrt();
            if len > max_step {
                v.0 *= max_step / len;
                v.1 *= max_step / len;
            }
            self.pos[i].0 += v.0;
            self.pos[i].1 += v.1;
            moved = moved.max(len.min(max_step));
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{chain, node};
    use crate::model::{Edge, NodeKind};

    fn grid_graph(n: u32) -> Graph {
        let nodes = (0..n)
            .map(|i| node(i, NodeKind::Note, &format!("note{i}")))
            .collect();
        let mut edges = Vec::new();
        for i in 1..n {
            edges.push(Edge::explicit(NodeId(i), NodeId(i / 3), EdgeKind::Link));
            if i % 7 == 0 {
                edges.push(Edge::explicit(NodeId(i), NodeId(i / 2), EdgeKind::Tag));
            }
        }
        Graph::new(nodes, edges)
    }

    fn run(g: &Graph) -> Vec<(f32, f32)> {
        let mut l = Layout::new(g, &LayoutOptions::default());
        l.run_until_settled(600, 0.01);
        l.positions().to_vec()
    }

    #[test]
    fn deterministic_byte_identical() {
        let g = grid_graph(200);
        let a = run(&g);
        let b = run(&g);
        let bits = |v: &[(f32, f32)]| -> Vec<(u32, u32)> {
            v.iter().map(|p| (p.0.to_bits(), p.1.to_bits())).collect()
        };
        assert_eq!(bits(&a), bits(&b));
    }

    #[test]
    fn finite_bounded_and_settles() {
        let g = grid_graph(300);
        let mut l = Layout::new(&g, &LayoutOptions::default());
        let iters = l.run_until_settled(1000, 0.05);
        assert!(iters < 1000, "did not settle: {iters}");
        for &(x, y) in l.positions() {
            assert!(x.is_finite() && y.is_finite());
            assert!(x.abs() < 1e5 && y.abs() < 1e5);
        }
    }

    #[test]
    fn linked_nodes_end_closer_than_strangers() {
        let g = chain(2);
        let mut nodes = g.nodes.clone();
        nodes.push(node(2, NodeKind::Note, "far"));
        let g = Graph::new(nodes, g.edges.clone());
        let mut l = Layout::new(&g, &LayoutOptions::default());
        l.run_until_settled(600, 0.01);
        let p = l.positions();
        let d = |a: usize, b: usize| ((p[a].0 - p[b].0).powi(2) + (p[a].1 - p[b].1).powi(2)).sqrt();
        assert!(d(0, 1) < d(0, 2));
    }

    #[test]
    fn empty_and_single_node() {
        let mut l = Layout::new(&Graph::default(), &LayoutOptions::default());
        assert_eq!(l.run_until_settled(10, 0.1), 1);
        let g = Graph::new(vec![node(0, NodeKind::Note, "a")], vec![]);
        let mut l = Layout::new(&g, &LayoutOptions::default());
        l.step(50);
        assert!(l.positions()[0].0.is_finite());
    }

    #[test]
    fn coincident_points_do_not_blow_up() {
        let g = grid_graph(20);
        let mut l = Layout::new(&g, &LayoutOptions::default());
        for p in l.pos.iter_mut() {
            *p = (5.0, 5.0);
        }
        l.step(100);
        assert!(
            l.positions()
                .iter()
                .all(|p| p.0.is_finite() && p.1.is_finite())
        );
    }

    #[test]
    fn pin_holds_node_and_drags_neighbours() {
        let g = chain(3);
        let mut l = Layout::new(&g, &LayoutOptions::default());
        l.run_until_settled(600, 0.01);
        let before = l.positions()[1];
        l.pin(NodeId(0), (500.0, 500.0));
        l.step(100);
        assert_eq!(l.positions()[0], (500.0, 500.0));
        assert_ne!(l.positions()[1], before);
        l.unpin(NodeId(0));
    }

    #[test]
    fn cache_roundtrip_restores_positions() {
        let g = grid_graph(50);
        let mut l = Layout::new(&g, &LayoutOptions::default());
        l.run_until_settled(600, 0.01);
        let cache = LayoutCache::from_layout(&g, &l);
        let back = LayoutCache::from_json(&cache.to_json()).unwrap();
        assert_eq!(back, cache);
        let l2 = Layout::with_cache(&g, &LayoutOptions::default(), Some(&back));
        assert_eq!(l2.positions(), l.positions());
        assert!(LayoutCache::from_json("nonsense").is_none());
    }
}
