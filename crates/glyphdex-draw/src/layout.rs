//! Intent-to-canvas layout (AG4): nodes-and-edges intent in, a normal
//! Excalidraw scene out.
//!
//! The output is built with the editor's own constructors ([`new_shape`],
//! [`new_text`], [`new_linear`]) and bound with [`bind_end`], so a laid out
//! drawing behaves like a hand drawn one: labels are bound text, arrows carry
//! `startBinding` / `endBinding` and are listed in the shapes' `boundElements`,
//! so moving a box drags its arrows.
//!
//! Algorithm (Sugiyama-lite):
//! 1. cycles are broken by a DFS in input order (back edges are drawn against
//!    the flow, still pointing from `from` to `to`);
//! 2. longest-path ranks;
//! 3. edges spanning several ranks get one dummy waypoint per crossed rank, so
//!    long arrows run in their own channel instead of through boxes;
//! 4. barycenter sweeps order each rank (best of a few sweeps by crossing
//!    count); members of a group are kept contiguous within a rank;
//! 5. cross-axis coordinates by iterated neighbour averaging with minimum
//!    separation; rank-axis coordinates by rank thickness plus a gap that
//!    grows to fit edge labels.
//!
//! Limits (shortcut: best effort, upgrade to a real compound-graph layout if
//! agents start drawing heavily nested or cross-cutting groups):
//! - a group frame is the bounding box of its members. Members of one group
//!   are contiguous within a rank, but a group spanning several ranks can
//!   enclose a non-member that sits between its members in another rank.
//!   Frames are drawn behind everything and never move nodes apart, so this
//!   is a visual overlap only; node boxes never overlap each other.
//! - a node belongs to at most one group; groups do not nest.
//! - an edge label is centred on the arrow midpoint and may touch a
//!   neighbouring arrow in dense graphs.
//! - multi-rank arrows are smoothed curves through their waypoints; parallel
//!   or opposite edges between the same two boxes are bowed apart.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::binding::{P, intersect_element_with_line, set_global_points};
use crate::edit::command::bind_end;
use crate::edit::new::{IdGen, LINE_HEIGHT, new_linear, new_shape, new_text};
use crate::label::reposition_label;
use crate::scene::Scene;
use crate::schema::{BoundElement, Drawing, to_value};

/// Hard cap on nodes per drawing.
pub const MAX_NODES: usize = 60;

const FONT_SIZE: f64 = 20.0;
/// Average glyph width of the drawing font, in em.
const CHAR_EM: f64 = 0.47;
const WRAP_AT: usize = 24;
const MIN_W: f64 = 140.0;
const MIN_H: f64 = 60.0;
const PAD_X: f64 = 16.0;
const PAD_Y: f64 = 12.0;
const NODE_GAP: f64 = 40.0;
const DUMMY_GAP: f64 = 20.0;
const DUMMY_SIZE: f64 = 10.0;
const RANK_GAP: f64 = 90.0;
const GROUP_PAD: f64 = 24.0;
const GROUP_TOP: f64 = 52.0;
const PARALLEL_GAP: f64 = 36.0;
/// Length of the straight lead-in of an arrow leaving or entering a box.
const STUB: f64 = 24.0;

/// A drawing described as data; glyphdex owns the geometry.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub layout: Direction,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub shape: Shape,
    /// Palette name (`blue`, `green`, `red`, `yellow`, `violet`, `grey`) or `#rrggbb`.
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Rect,
    Ellipse,
    Diamond,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub dashed: bool,
}

/// A labelled frame drawn around its member nodes.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub label: String,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Direction {
    #[default]
    #[serde(rename = "layered-lr")]
    LayeredLr,
    #[serde(rename = "layered-tb")]
    LayeredTb,
}

#[derive(Debug, PartialEq)]
pub enum LayoutError {
    Empty,
    TooManyNodes(usize),
    EmptyNodeId,
    DuplicateNode(String),
    /// An edge or group names a node that is not in `nodes`.
    UnknownNode {
        used_in: String,
        id: String,
    },
    SelfLoop(String),
    BadColor {
        node: String,
        color: String,
    },
    EmptyGroup(String),
    NodeInTwoGroups(String),
    Internal(String),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(
                f,
                "the drawing has no nodes; add at least one entry to `nodes`"
            ),
            Self::TooManyNodes(n) => write!(
                f,
                "the drawing has {n} nodes but at most {MAX_NODES} are supported; split it into several drawings or merge detail nodes"
            ),
            Self::EmptyNodeId => write!(
                f,
                "a node has an empty `id`; every node needs a unique non-empty id"
            ),
            Self::DuplicateNode(id) => write!(
                f,
                "node id `{id}` appears more than once; node ids must be unique"
            ),
            Self::UnknownNode { used_in, id } => write!(
                f,
                "{used_in} refers to node `{id}`, which is not defined in `nodes`; add it or fix the id"
            ),
            Self::SelfLoop(id) => {
                write!(f, "edge from `{id}` to itself is not supported; remove it")
            }
            Self::BadColor { node, color } => write!(
                f,
                "node `{node}` has invalid color `{color}`; use blue, green, red, yellow, violet, grey or #rrggbb"
            ),
            Self::EmptyGroup(l) => write!(
                f,
                "group `{l}` has no nodes; list at least one node id or drop the group"
            ),
            Self::NodeInTwoGroups(id) => write!(
                f,
                "node `{id}` is in more than one group; a node can belong to one group only"
            ),
            Self::Internal(m) => write!(f, "internal layout error: {m}"),
        }
    }
}

impl std::error::Error for LayoutError {}

/// JSON Schema for [`Intent`], for the MCP tool's `inputSchema`.
pub fn intent_schema() -> Value {
    json!({
        "type": "object",
        "description": "A drawing as nodes and edges. glyphdex computes all coordinates; never give positions.",
        "additionalProperties": false,
        "required": ["nodes"],
        "properties": {
            "nodes": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_NODES,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "label"],
                    "properties": {
                        "id": {"type": "string", "minLength": 1, "description": "Unique node id, referenced by edges and groups."},
                        "label": {"type": "string", "description": "Text shown in the box. Labels over 24 characters wrap onto two lines."},
                        "shape": {"type": "string", "enum": ["rect", "ellipse", "diamond"], "default": "rect"},
                        "color": {
                            "type": "string",
                            "description": "Fill: blue, green, red, yellow, violet, grey, or #rrggbb."
                        }
                    }
                }
            },
            "edges": {
                "type": "array",
                "default": [],
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["from", "to"],
                    "properties": {
                        "from": {"type": "string", "description": "Source node id."},
                        "to": {"type": "string", "description": "Target node id (the arrow points here)."},
                        "label": {"type": "string", "description": "Text on the arrow."},
                        "dashed": {"type": "boolean", "default": false}
                    }
                }
            },
            "groups": {
                "type": "array",
                "default": [],
                "description": "Labelled frames around sets of nodes. A node can be in one group; groups do not nest.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["label", "nodes"],
                    "properties": {
                        "label": {"type": "string"},
                        "nodes": {"type": "array", "minItems": 1, "items": {"type": "string"}}
                    }
                }
            },
            "layout": {
                "type": "string",
                "enum": ["layered-lr", "layered-tb"],
                "default": "layered-lr",
                "description": "Flow direction: left to right or top to bottom."
            }
        }
    })
}

// ---------------------------------------------------------------- text sizing

/// Drawing-font text size at 0.47 em per character.
fn measure(text: &str, font_size: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.split('\n').collect();
    let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    (
        cols as f64 * font_size * CHAR_EM,
        lines.len() as f64 * font_size * LINE_HEIGHT,
    )
}

/// Labels over [`WRAP_AT`] characters break onto two lines at the space
/// nearest the middle (or mid-word when there is none).
fn wrap(label: &str) -> String {
    let chars: Vec<char> = label.chars().collect();
    if chars.len() <= WRAP_AT || label.contains('\n') {
        return label.to_string();
    }
    let mid = chars.len() / 2;
    let split = (0..chars.len())
        .filter(|&i| chars[i] == ' ')
        .min_by_key(|&i| i.abs_diff(mid));
    match split {
        Some(i) => {
            let a: String = chars[..i].iter().collect();
            let b: String = chars[i + 1..].iter().collect();
            format!("{a}\n{b}")
        }
        None => {
            let a: String = chars[..mid].iter().collect();
            let b: String = chars[mid..].iter().collect();
            format!("{a}\n{b}")
        }
    }
}

/// Box size for a label; ellipses and diamonds need more room for the
/// inscribed text rectangle.
fn node_size(shape: Shape, text: &str) -> (f64, f64) {
    let (tw, th) = measure(text, FONT_SIZE);
    let k = match shape {
        Shape::Rect => 1.0,
        Shape::Ellipse => std::f64::consts::SQRT_2,
        Shape::Diamond => 2.0,
    };
    let even = |v: f64| (v / 2.0).ceil() * 2.0;
    (
        even((tw * k + 2.0 * PAD_X).max(MIN_W)),
        even((th * k + 2.0 * PAD_Y).max(MIN_H)),
    )
}

// ----------------------------------------------------------------- validation

struct Checked {
    index: BTreeMap<String, usize>,
    fills: Vec<Option<String>>,
    group_of: Vec<Option<usize>>,
    edges: Vec<(usize, usize)>,
}

fn fill(node: &Node) -> Result<Option<String>, LayoutError> {
    let Some(c) = node.color.as_deref() else {
        return Ok(None);
    };
    let l = c.to_ascii_lowercase();
    let named = [
        ("blue", "#a5d8ff"),
        ("green", "#b2f2bb"),
        ("red", "#ffc9c9"),
        ("yellow", "#ffec99"),
        ("violet", "#d0bfff"),
        ("grey", "#dee2e6"),
        ("gray", "#dee2e6"),
    ];
    if let Some((_, hex)) = named.iter().find(|(n, _)| *n == l) {
        return Ok(Some((*hex).to_string()));
    }
    if l.len() == 7 && l.starts_with('#') && l[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(Some(l));
    }
    Err(LayoutError::BadColor {
        node: node.id.clone(),
        color: c.to_string(),
    })
}

fn check(intent: &Intent) -> Result<Checked, LayoutError> {
    let n = intent.nodes.len();
    if n == 0 {
        return Err(LayoutError::Empty);
    }
    if n > MAX_NODES {
        return Err(LayoutError::TooManyNodes(n));
    }
    let mut index = BTreeMap::new();
    for (i, node) in intent.nodes.iter().enumerate() {
        if node.id.is_empty() {
            return Err(LayoutError::EmptyNodeId);
        }
        if index.insert(node.id.clone(), i).is_some() {
            return Err(LayoutError::DuplicateNode(node.id.clone()));
        }
    }
    let fills = intent.nodes.iter().map(fill).collect::<Result<_, _>>()?;
    let look = |used_in: String, id: &str| {
        index.get(id).copied().ok_or(LayoutError::UnknownNode {
            used_in,
            id: id.to_string(),
        })
    };
    let mut edges = Vec::new();
    for (i, e) in intent.edges.iter().enumerate() {
        let u = look(format!("edge {} (from)", i + 1), &e.from)?;
        let v = look(format!("edge {} (to)", i + 1), &e.to)?;
        if u == v {
            return Err(LayoutError::SelfLoop(e.from.clone()));
        }
        edges.push((u, v));
    }
    let mut group_of = vec![None; n];
    for (gi, g) in intent.groups.iter().enumerate() {
        if g.nodes.is_empty() {
            return Err(LayoutError::EmptyGroup(g.label.clone()));
        }
        for id in &g.nodes {
            let i = look(format!("group `{}`", g.label), id)?;
            if group_of[i].replace(gi).is_some_and(|old| old != gi) {
                return Err(LayoutError::NodeInTwoGroups(id.clone()));
            }
        }
    }
    Ok(Checked {
        index,
        fills,
        group_of,
        edges,
    })
}

// ------------------------------------------------------------------ the graph

/// A real node (`0..n`) or a waypoint of a long edge.
struct Item {
    layer: usize,
    group: Option<usize>,
    /// Footprint along the flow and across it.
    along: f64,
    cross: f64,
}

/// One edge of the acyclic graph, lo (earlier rank) to hi.
struct Dag {
    lo: usize,
    hi: usize,
    edge: usize,
    reversed: bool,
    /// lo, waypoints..., hi
    chain: Vec<usize>,
}

fn dfs(
    u: usize,
    out: &[Vec<(usize, usize)>],
    state: &mut [u8],
    dag: &mut Vec<(usize, usize, usize, bool)>,
) {
    state[u] = 1;
    for &(v, e) in &out[u] {
        match state[v] {
            1 => dag.push((v, u, e, true)),
            2 => dag.push((u, v, e, false)),
            _ => {
                dag.push((u, v, e, false));
                dfs(v, out, state, dag);
            }
        }
    }
    state[u] = 2;
}

fn rank_of(v: usize, preds: &[Vec<usize>], memo: &mut [Option<usize>]) -> usize {
    if let Some(r) = memo[v] {
        return r;
    }
    let r = preds[v]
        .iter()
        .map(|&u| rank_of(u, preds, memo) + 1)
        .max()
        .unwrap_or(0);
    memo[v] = Some(r);
    r
}

fn crossings(layers: &[Vec<usize>], down: &[Vec<usize>], pos: &[usize]) -> usize {
    let mut total = 0;
    for l in layers.iter().take(layers.len().saturating_sub(1)) {
        let edges: Vec<(usize, usize)> = l
            .iter()
            .flat_map(|&x| down[x].iter().map(move |&y| (pos[x], pos[y])))
            .collect();
        for (i, a) in edges.iter().enumerate() {
            for b in &edges[i + 1..] {
                if (a.0 < b.0 && a.1 > b.1) || (a.0 > b.0 && a.1 < b.1) {
                    total += 1;
                }
            }
        }
    }
    total
}

fn positions(layers: &[Vec<usize>], pos: &mut [usize]) {
    for l in layers {
        for (i, &x) in l.iter().enumerate() {
            pos[x] = i;
        }
    }
}

/// Reorder one layer by `key`; members of one group share the group's mean key
/// so they stay contiguous.
fn reorder(layer: &mut Vec<usize>, key: &[f64], items: &[Item], ngroups: usize) {
    let mut sums: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
    for &x in layer.iter() {
        if let Some(g) = items[x].group {
            let s = sums.entry(g).or_default();
            s.0 += key[x];
            s.1 += 1;
        }
    }
    let mut rows: Vec<(f64, usize, f64, usize, usize)> = layer
        .iter()
        .enumerate()
        .map(|(cur, &x)| match items[x].group {
            Some(g) => {
                let (s, c) = sums[&g];
                (s / c as f64, g, key[x], cur, x)
            }
            None => (key[x], ngroups + x, key[x], cur, x),
        })
        .collect();
    rows.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    *layer = rows.into_iter().map(|r| r.4).collect();
}

fn order_layers(
    layers: &mut [Vec<usize>],
    up: &[Vec<usize>],
    down: &[Vec<usize>],
    items: &[Item],
    ngroups: usize,
) {
    let mut pos = vec![0; items.len()];
    positions(layers, &mut pos);
    let mut best = layers.to_vec();
    let mut best_c = crossings(layers, down, &pos);
    for sweep in 0..24 {
        if best_c == 0 {
            break;
        }
        let downward = sweep % 2 == 0;
        let idx: Vec<usize> = if downward {
            (1..layers.len()).collect()
        } else {
            (0..layers.len().saturating_sub(1)).rev().collect()
        };
        for l in idx {
            let nb = if downward { up } else { down };
            let key: Vec<f64> = (0..items.len())
                .map(|x| {
                    if nb[x].is_empty() {
                        pos[x] as f64
                    } else {
                        nb[x].iter().map(|&y| pos[y] as f64).sum::<f64>() / nb[x].len() as f64
                    }
                })
                .collect();
            reorder(&mut layers[l], &key, items, ngroups);
            positions(layers, &mut pos);
        }
        let c = crossings(layers, down, &pos);
        if c < best_c {
            best_c = c;
            best = layers.to_vec();
        }
    }
    layers.clone_from_slice(&best);
}

/// Cross-axis centres: iterated neighbour averaging, then minimum separation.
fn place_cross(
    layers: &[Vec<usize>],
    up: &[Vec<usize>],
    down: &[Vec<usize>],
    items: &[Item],
) -> Vec<f64> {
    let sep = |a: usize, b: usize| {
        let gap = if items[a].along == 0.0 || items[b].along == 0.0 {
            DUMMY_GAP
        } else {
            NODE_GAP
        };
        (items[a].cross + items[b].cross) / 2.0 + gap
    };
    let mut cc = vec![0.0; items.len()];
    for l in layers {
        let mut x = 0.0;
        for (i, &it) in l.iter().enumerate() {
            if i > 0 {
                x += sep(l[i - 1], it);
            }
            cc[it] = x;
        }
        let mid = x / 2.0;
        for &it in l {
            cc[it] -= mid;
        }
    }
    for round in 0..16 {
        let order: Vec<usize> = if round % 2 == 0 {
            (0..layers.len()).collect()
        } else {
            (0..layers.len()).rev().collect()
        };
        for li in order {
            let l = &layers[li];
            let want: Vec<f64> = l
                .iter()
                .map(|&x| {
                    let nb: Vec<f64> = up[x].iter().chain(&down[x]).map(|&y| cc[y]).collect();
                    if nb.is_empty() {
                        cc[x]
                    } else {
                        nb.iter().sum::<f64>() / nb.len() as f64
                    }
                })
                .collect();
            let m = l.len();
            let mut fwd = want.clone();
            for i in 1..m {
                fwd[i] = fwd[i].max(fwd[i - 1] + sep(l[i - 1], l[i]));
            }
            let mut bwd = want;
            for i in (0..m.saturating_sub(1)).rev() {
                bwd[i] = bwd[i].min(bwd[i + 1] - sep(l[i], l[i + 1]));
            }
            for i in 0..m {
                cc[l[i]] = (fwd[i] + bwd[i]) / 2.0;
            }
        }
    }
    cc
}

// ------------------------------------------------------------------- elements

fn fnv(key: &str) -> u64 {
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Stable id and seed for an element, derived from its key.
fn ids(key: &str) -> (String, u32) {
    let mut g = IdGen::new(fnv(key));
    (g.next_id(), g.next_seed())
}

fn push_label(scene: &mut Scene, key: &str, container: &str, text: &str, original: &str) {
    let (id, seed) = ids(key);
    let mut t = new_text(
        id.clone(),
        seed,
        0.0,
        0.0,
        text,
        Some(container.into()),
        measure,
    );
    t.extra.insert("originalText".into(), json!(original));
    scene.push(t);
    if let Some(c) = scene.get_mut(container) {
        c.bound_elements
            .get_or_insert_with(Vec::new)
            .push(BoundElement {
                id,
                kind: "text".into(),
            });
    }
    reposition_label(scene, container);
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Lay out `intent` and return a complete Excalidraw scene, deterministic for
/// the same input.
pub fn layout(intent: &Intent) -> Result<Value, LayoutError> {
    let ck = check(intent)?;
    let n = intent.nodes.len();
    let lr = intent.layout == Direction::LayeredLr;
    let ngroups = intent.groups.len();

    // 1-2. acyclic graph and ranks
    let mut out = vec![Vec::new(); n];
    for (e, &(u, v)) in ck.edges.iter().enumerate() {
        out[u].push((v, e));
    }
    let (mut state, mut raw) = (vec![0u8; n], Vec::new());
    for r in 0..n {
        if state[r] == 0 {
            dfs(r, &out, &mut state, &mut raw);
        }
    }
    let mut preds = vec![Vec::new(); n];
    for &(lo, hi, _, _) in &raw {
        preds[hi].push(lo);
    }
    let mut memo = vec![None; n];
    let rank: Vec<usize> = (0..n).map(|v| rank_of(v, &preds, &mut memo)).collect();

    // node boxes and footprints
    let texts: Vec<String> = intent.nodes.iter().map(|x| wrap(&x.label)).collect();
    let sizes: Vec<(f64, f64)> = intent
        .nodes
        .iter()
        .zip(&texts)
        .map(|(x, t)| node_size(x.shape, t))
        .collect();
    let edge_text: Vec<Option<String>> = intent
        .edges
        .iter()
        .map(|e| e.label.as_deref().filter(|l| !l.is_empty()).map(wrap))
        .collect();
    let edge_dims: Vec<(f64, f64)> = edge_text
        .iter()
        .map(|t| t.as_deref().map_or((0.0, 0.0), |t| measure(t, FONT_SIZE)))
        .collect();

    let mut items: Vec<Item> = (0..n)
        .map(|i| {
            let (mut w, mut h) = sizes[i];
            if ck.group_of[i].is_some() {
                w += 2.0 * GROUP_PAD;
                h += 2.0 * GROUP_TOP;
            }
            Item {
                layer: rank[i],
                group: ck.group_of[i],
                along: if lr { w } else { h },
                cross: if lr { h } else { w },
            }
        })
        .collect();

    // 3. waypoints for edges spanning several ranks
    let layer_count = rank.iter().max().map_or(1, |m| m + 1);
    let mut gap = vec![RANK_GAP; layer_count];
    let mut dags = Vec::new();
    for &(lo, hi, edge, reversed) in &raw {
        let mut chain = vec![lo];
        let (lw, lh) = edge_dims[edge];
        let (label_along, label_cross) = if lr { (lw, lh) } else { (lh, lw) };
        if rank[hi] == rank[lo] + 1 && label_along > 0.0 {
            gap[rank[lo]] = gap[rank[lo]].max(label_along + 2.0 * NODE_GAP);
        }
        for l in rank[lo] + 1..rank[hi] {
            items.push(Item {
                layer: l,
                group: None,
                along: 0.0,
                cross: DUMMY_SIZE.max(if label_cross > 0.0 {
                    label_cross + 10.0
                } else {
                    0.0
                }),
            });
            chain.push(items.len() - 1);
        }
        chain.push(hi);
        dags.push(Dag {
            lo,
            hi,
            edge,
            reversed,
            chain,
        });
    }
    let mut up = vec![Vec::new(); items.len()];
    let mut down = vec![Vec::new(); items.len()];
    for d in &dags {
        for w in d.chain.windows(2) {
            down[w[0]].push(w[1]);
            up[w[1]].push(w[0]);
        }
    }

    // 4. order, 5. coordinates
    let mut layers = vec![Vec::new(); layer_count];
    for (i, it) in items.iter().enumerate() {
        layers[it.layer].push(i);
    }
    order_layers(&mut layers, &up, &down, &items, ngroups);
    let cc = place_cross(&layers, &up, &down, &items);
    let thick: Vec<f64> = layers
        .iter()
        .map(|l| l.iter().map(|&i| items[i].along).fold(0.0, f64::max))
        .collect();
    let mut along = vec![0.0; layer_count];
    for l in 0..layer_count {
        along[l] = if l == 0 {
            thick[0] / 2.0
        } else {
            along[l - 1] + thick[l - 1] / 2.0 + gap[l - 1] + thick[l] / 2.0
        };
    }
    let centre = |i: usize| -> P {
        let a = along[items[i].layer];
        if lr { [a, cc[i]] } else { [cc[i], a] }
    };

    // node and frame rectangles, shifted so the drawing starts at the origin
    let mut rects: Vec<Rect> = (0..n)
        .map(|i| {
            let c = centre(i);
            let (w, h) = sizes[i];
            Rect {
                x: (c[0] - w / 2.0).round(),
                y: (c[1] - h / 2.0).round(),
                w,
                h,
            }
        })
        .collect();
    let mut frames: Vec<Rect> = Vec::new();
    for g in &intent.groups {
        let m: Vec<&Rect> = g.nodes.iter().map(|id| &rects[ck.index[id]]).collect();
        let x0 = m.iter().map(|r| r.x).fold(f64::MAX, f64::min) - GROUP_PAD;
        let y0 = m.iter().map(|r| r.y).fold(f64::MAX, f64::min) - GROUP_TOP;
        let x1 = m.iter().map(|r| r.x + r.w).fold(f64::MIN, f64::max) + GROUP_PAD;
        let y1 = m.iter().map(|r| r.y + r.h).fold(f64::MIN, f64::max) + GROUP_PAD;
        let lw = measure(&g.label, FONT_SIZE).0 + 24.0;
        frames.push(Rect {
            x: x0,
            y: y0,
            w: (x1 - x0).max(lw),
            h: y1 - y0,
        });
    }
    let ox = rects
        .iter()
        .chain(&frames)
        .map(|r| r.x)
        .fold(f64::MAX, f64::min);
    let oy = rects
        .iter()
        .chain(&frames)
        .map(|r| r.y)
        .fold(f64::MAX, f64::min);
    for r in rects.iter_mut().chain(frames.iter_mut()) {
        r.x -= ox;
        r.y -= oy;
    }
    let point = |i: usize| -> P {
        if i < n {
            [rects[i].x + rects[i].w / 2.0, rects[i].y + rects[i].h / 2.0]
        } else {
            let c = centre(i);
            [(c[0] - ox).round(), (c[1] - oy).round()]
        }
    };

    // scene: frames behind, then nodes, then arrows
    let mut scene = Scene::new(Drawing::default());
    for (gi, (g, r)) in intent.groups.iter().zip(&frames).enumerate() {
        let (id, seed) = ids(&format!("group:{gi}:{}", g.label));
        let mut f = new_shape(id, seed, "rectangle", r.x, r.y, r.w, r.h);
        f.stroke_color = Some("#868e96".into());
        f.stroke_style = Some("dashed".into());
        scene.push(f);
        let (tid, tseed) = ids(&format!("grouplabel:{gi}:{}", g.label));
        let t = new_text(tid, tseed, r.x + 12.0, r.y + 12.0, &g.label, None, measure);
        scene.push(t);
    }
    let node_ids: Vec<String> = (0..n)
        .map(|i| ids(&format!("node:{}", intent.nodes[i].id)).0)
        .collect();
    for (i, node) in intent.nodes.iter().enumerate() {
        let (id, seed) = ids(&format!("node:{}", node.id));
        let kind = match node.shape {
            Shape::Rect => "rectangle",
            Shape::Ellipse => "ellipse",
            Shape::Diamond => "diamond",
        };
        let r = rects[i];
        let mut s = new_shape(id.clone(), seed, kind, r.x, r.y, r.w, r.h);
        if let Some(f) = &ck.fills[i] {
            s.background_color = Some(f.clone());
        }
        scene.push(s);
        if !node.label.is_empty() {
            push_label(
                &mut scene,
                &format!("nodelabel:{}", node.id),
                &id,
                &texts[i],
                &node.label,
            );
        }
    }

    // parallel / opposite edges between the same boxes are bowed apart
    let mut pair_total: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for d in dags.iter().filter(|d| d.chain.len() == 2) {
        *pair_total.entry((d.lo, d.hi)).or_default() += 1;
    }
    let mut pair_seen: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut arrows: Vec<&Dag> = dags.iter().collect();
    arrows.sort_by_key(|d| d.edge);
    for d in arrows {
        let e = &intent.edges[d.edge];
        let (from, to) = ck.edges[d.edge];
        let plain = d.chain.len() == 2 && pair_total[&(d.lo, d.hi)] > 1;
        let mut pts: Vec<P> = Vec::new();
        if plain {
            // parallel or opposite edges: centre to centre, bowed apart
            let k = pair_total[&(d.lo, d.hi)];
            let j = pair_seen.entry((d.lo, d.hi)).or_default();
            let off = (*j as f64 - (k as f64 - 1.0) / 2.0) * PARALLEL_GAP;
            *j += 1;
            let (a, b) = (point(d.lo), point(d.hi));
            pts.push(a);
            if off != 0.0 {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy).max(1.0);
                pts.push([
                    (a[0] + b[0]) / 2.0 - dy / len * off,
                    (a[1] + b[1]) / 2.0 + dx / len * off,
                ]);
            }
            pts.push(b);
        } else {
            // Leave a box from the middle of its flow-facing side, run to the
            // edge of its rank band along the flow, and cross to the next
            // band's edge: arrows then stay in the gaps and bands, clear of
            // neighbouring boxes. A waypoint item is just a band crossing.
            let mk = |a: f64, c: f64| -> P { if lr { [a, c] } else { [c, a] } };
            let ao = if lr { ox } else { oy };
            let last_item = d.chain.len() - 1;
            for (k, &i) in d.chain.iter().enumerate() {
                let l = items[i].layer;
                let (b_lo, b_hi) = (
                    (along[l] - thick[l] / 2.0 - ao).round(),
                    (along[l] + thick[l] / 2.0 - ao).round(),
                );
                if i >= n {
                    let c = point(i);
                    let c = if lr { c[1] } else { c[0] };
                    pts.push(mk(b_lo, c));
                    if b_hi != b_lo {
                        pts.push(mk(b_hi, c));
                    }
                    continue;
                }
                let r = rects[i];
                let (n_lo, n_hi, c) = if lr {
                    (r.x, r.x + r.w, r.y + r.h / 2.0)
                } else {
                    (r.y, r.y + r.h, r.x + r.w / 2.0)
                };
                // The first and last segment run along the flow through the
                // box centre (binding focus 0); when the box fills its band,
                // a short stub provides that segment.
                if k == 0 {
                    pts.push(mk(n_hi, c));
                    pts.push(mk(if b_hi != n_hi { b_hi } else { n_hi + STUB }, c));
                } else {
                    debug_assert_eq!(k, last_item);
                    pts.push(mk(if b_lo != n_lo { b_lo } else { n_lo - STUB }, c));
                    pts.push(mk(n_lo, c));
                }
            }
        }
        if d.reversed {
            pts.reverse();
        }
        let last = pts.len() - 1;
        if plain {
            // ends sit on the outline of the shape they leave / enter
            for (idx, adj, shape) in [(0, 1, from), (last, last - 1, to)] {
                let c = point(shape);
                if let Some(s) = scene.get(&node_ids[shape])
                    && let Some(p) = intersect_element_with_line(s, pts[adj], c, 0.0).first()
                {
                    pts[idx] = *p;
                }
            }
        }
        let (id, seed) = ids(&format!("edge:{}:{}:{}", d.edge, e.from, e.to));
        let mut a = new_linear(id.clone(), seed, "arrow", pts[0], pts[last]);
        set_global_points(&mut a, &pts);
        if pts.len() > 2 {
            // polyline: smoothing would overshoot the short lead-in segments
            a.roundness = Some(json!(null));
        }
        if e.dashed {
            a.stroke_style = Some("dashed".into());
        }
        scene.push(a);
        bind_end(&mut scene, &id, true, &node_ids[from]);
        bind_end(&mut scene, &id, false, &node_ids[to]);
        if let Some(t) = &edge_text[d.edge] {
            push_label(
                &mut scene,
                &format!("edgelabel:{}", d.edge),
                &id,
                t,
                e.label.as_deref().unwrap_or(t),
            );
        }
    }

    let mut drawing = scene.drawing;
    for (k, v) in [
        ("type", json!("excalidraw")),
        ("version", json!(2)),
        ("source", json!("glyphdex")),
        ("appState", json!({})),
    ] {
        drawing.extra.insert(k.into(), v);
    }
    to_value(&drawing).map_err(|e| LayoutError::Internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schema, svg};

    const DOC: &str = r#"{
      "nodes": [
        {"id": "gw", "label": "Gateway", "shape": "rect"},
        {"id": "wa", "label": "Worker A", "shape": "rect"},
        {"id": "wb", "label": "Worker B", "shape": "rect"}
      ],
      "edges": [
        {"from": "gw", "to": "wa", "label": "dispatch"},
        {"from": "gw", "to": "wb"}
      ],
      "layout": "layered-lr"
    }"#;

    fn intent(s: &str) -> Intent {
        serde_json::from_str(s).unwrap()
    }

    fn els(v: &Value) -> Vec<Value> {
        v["elements"].as_array().unwrap().clone()
    }

    /// Node shapes: shapes that carry a bound text label.
    fn node_rects(v: &Value) -> Vec<(String, [f64; 4])> {
        let all = els(v);
        all.iter()
            .filter(|e| {
                matches!(
                    e["type"].as_str(),
                    Some("rectangle" | "ellipse" | "diamond")
                )
            })
            .filter(|e| all.iter().any(|t| t["containerId"] == e["id"]))
            .map(|e| {
                let f = |k: &str| e[k].as_f64().unwrap();
                (
                    e["id"].as_str().unwrap().to_string(),
                    [f("x"), f("y"), f("width"), f("height")],
                )
            })
            .collect()
    }

    fn assert_no_overlap(v: &Value) {
        let r = node_rects(v);
        for (i, (a, ra)) in r.iter().enumerate() {
            for (b, rb) in &r[i + 1..] {
                let apart = ra[0] + ra[2] <= rb[0]
                    || rb[0] + rb[2] <= ra[0]
                    || ra[1] + ra[3] <= rb[1]
                    || rb[1] + rb[3] <= ra[1];
                assert!(apart, "{a} overlaps {b}: {ra:?} {rb:?}");
            }
        }
    }

    fn assert_bindings(v: &Value) {
        let all = els(v);
        let by_id = |id: &str| {
            all.iter()
                .find(|e| e["id"] == id)
                .unwrap_or_else(|| panic!("missing {id}"))
        };
        let arrows: Vec<&Value> = all.iter().filter(|e| e["type"] == "arrow").collect();
        assert!(!arrows.is_empty());
        for a in arrows {
            for k in ["startBinding", "endBinding"] {
                let sid = a[k]["elementId"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{k} unbound"));
                let shape = by_id(sid);
                let listed = shape["boundElements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|b| b["id"] == a["id"] && b["type"] == "arrow");
                assert!(listed, "{sid} does not list arrow {}", a["id"]);
            }
        }
        for t in all
            .iter()
            .filter(|e| e["type"] == "text" && !e["containerId"].is_null())
        {
            let c = by_id(t["containerId"].as_str().unwrap());
            assert!(
                c["boundElements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|b| b["id"] == t["id"] && b["type"] == "text")
            );
            assert_eq!(t["fontFamily"], 1);
            assert_eq!(t["textAlign"], "center");
        }
    }

    /// Arrow polylines must not run through boxes other than their own ends.
    fn assert_arrows_clear(v: &Value) {
        let rects = node_rects(v);
        for a in els(v).iter().filter(|e| e["type"] == "arrow") {
            let (x, y) = (a["x"].as_f64().unwrap(), a["y"].as_f64().unwrap());
            let pts: Vec<[f64; 2]> = a["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| [x + p[0].as_f64().unwrap(), y + p[1].as_f64().unwrap()])
                .collect();
            let ends = [
                a["startBinding"]["elementId"].as_str(),
                a["endBinding"]["elementId"].as_str(),
            ];
            for (id, r) in &rects {
                if ends.contains(&Some(id.as_str())) {
                    continue;
                }
                for w in pts.windows(2) {
                    for s in 0..=40 {
                        let t = f64::from(s) / 40.0;
                        let (px, py) = (
                            w[0][0] + (w[1][0] - w[0][0]) * t,
                            w[0][1] + (w[1][1] - w[0][1]) * t,
                        );
                        let inside = px > r[0] && px < r[0] + r[2] && py > r[1] && py < r[1] + r[3];
                        assert!(
                            !inside,
                            "arrow {} crosses box {id} at {px},{py}: {pts:?} box {r:?}",
                            a["id"]
                        );
                    }
                }
            }
        }
    }

    fn render_ok(v: &Value) {
        let d = schema::parse(&v.to_string()).expect("schema::parse");
        let svg = svg::render(&Scene::new(d));
        assert!(svg.starts_with("<svg"));
    }

    fn pseudo_dag() -> Intent {
        let mut s = 7u32;
        let mut next = move || {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (s >> 16) as usize
        };
        let nodes = (0..20)
            .map(|i| Node {
                id: format!("n{i}"),
                label: format!("Node number {i}"),
                shape: [Shape::Rect, Shape::Ellipse, Shape::Diamond][i % 3],
                color: None,
            })
            .collect();
        let mut edges = Vec::new();
        for i in 1..20 {
            edges.push(Edge {
                from: format!("n{}", next() % i),
                to: format!("n{i}"),
                label: None,
                dashed: false,
            });
        }
        for _ in 0..12 {
            let (a, b) = (next() % 19, next() % 19 + 1);
            if a < b {
                edges.push(Edge {
                    from: format!("n{a}"),
                    to: format!("n{b}"),
                    label: None,
                    dashed: false,
                });
            }
        }
        Intent {
            nodes,
            edges,
            groups: vec![],
            layout: Direction::LayeredLr,
        }
    }

    #[test]
    fn doc_example_parses_lays_out_and_renders() {
        let i = intent(DOC);
        let v = layout(&i).unwrap();
        assert_eq!(v["type"], "excalidraw");
        assert_eq!(v["source"], "glyphdex");
        // 3 shapes + 3 node labels + 2 arrows + 1 edge label
        assert_eq!(els(&v).len(), 9);
        assert_no_overlap(&v);
        assert_bindings(&v);
        assert_arrows_clear(&v);
        render_ok(&v);
    }

    #[test]
    fn output_is_deterministic() {
        let i = pseudo_dag();
        assert_eq!(layout(&i).unwrap(), layout(&i).unwrap());
        let ids: std::collections::BTreeSet<String> = els(&layout(&i).unwrap())
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids.len(), els(&layout(&i).unwrap()).len(), "ids are unique");
    }

    #[test]
    fn dag_of_twenty_nodes_has_no_overlaps_and_valid_bindings() {
        for dir in [Direction::LayeredLr, Direction::LayeredTb] {
            let mut i = pseudo_dag();
            i.layout = dir;
            let v = layout(&i).unwrap();
            assert_eq!(node_rects(&v).len(), 20);
            assert_no_overlap(&v);
            assert_bindings(&v);
            assert_arrows_clear(&v);
            render_ok(&v);
        }
    }

    #[test]
    fn cycle_is_laid_out() {
        let i = intent(
            r#"{"nodes":[{"id":"a","label":"A"},{"id":"b","label":"B"},{"id":"c","label":"C"},{"id":"d","label":"D"}],
                "edges":[{"from":"a","to":"b"},{"from":"b","to":"c"},{"from":"c","to":"a","label":"back"},{"from":"b","to":"a"}]}"#,
        );
        let v = layout(&i).unwrap();
        assert_no_overlap(&v);
        assert_bindings(&v);
        render_ok(&v);
        // the isolated node is placed too
        assert_eq!(node_rects(&v).len(), 4);
    }

    #[test]
    fn lr_flows_right_and_tb_flows_down() {
        let src = |dir: &str| {
            intent(&format!(
                r#"{{"nodes":[{{"id":"a","label":"A"}},{{"id":"b","label":"B"}},{{"id":"c","label":"C"}}],
                    "edges":[{{"from":"a","to":"b"}},{{"from":"b","to":"c"}}],"layout":"{dir}"}}"#
            ))
        };
        for (dir, k) in [("layered-lr", 0), ("layered-tb", 1)] {
            let v = layout(&src(dir)).unwrap();
            let r = node_rects(&v);
            let at = |id: &str| {
                let sid = ids(&format!("node:{id}")).0;
                r.iter().find(|(i, _)| *i == sid).unwrap().1
            };
            assert!(at("a")[k] < at("b")[k] && at("b")[k] < at("c")[k], "{dir}");
            // the axis across the flow is shared
            assert_eq!(
                at("a")[1 - k] + at("a")[3 - k] / 2.0,
                at("c")[1 - k] + at("c")[3 - k] / 2.0
            );
            for a in els(&v).iter().filter(|e| e["type"] == "arrow") {
                let d = a["points"][1][k].as_f64().unwrap();
                assert!(d > 0.0, "arrow advances along the flow ({dir})");
            }
        }
    }

    #[test]
    fn groups_get_a_frame_behind_their_members() {
        let i = intent(
            r#"{"nodes":[{"id":"a","label":"A"},{"id":"b","label":"B"},{"id":"c","label":"C"}],
                "edges":[{"from":"a","to":"b"},{"from":"a","to":"c"}],
                "groups":[{"label":"Backend","nodes":["b","c"]}]}"#,
        );
        let v = layout(&i).unwrap();
        let all = els(&v);
        let frame = &all[0];
        assert_eq!(frame["type"], "rectangle");
        assert_eq!(frame["strokeStyle"], "dashed");
        assert_eq!(all[1]["text"], "Backend");
        let (fx, fy, fw, fh) = (
            frame["x"].as_f64().unwrap(),
            frame["y"].as_f64().unwrap(),
            frame["width"].as_f64().unwrap(),
            frame["height"].as_f64().unwrap(),
        );
        for name in ["b", "c"] {
            let sid = ids(&format!("node:{name}")).0;
            let r = node_rects(&v)
                .into_iter()
                .find(|(i, _)| *i == sid)
                .unwrap()
                .1;
            assert!(r[0] >= fx && r[1] > fy && r[0] + r[2] <= fx + fw && r[1] + r[3] <= fy + fh);
        }
        assert_no_overlap(&v);
        render_ok(&v);
    }

    #[test]
    fn colors_and_styles_apply() {
        let i = intent(
            r##"{"nodes":[{"id":"a","label":"A","color":"blue"},{"id":"b","label":"B","color":"#AABBCC","shape":"diamond"}],
                "edges":[{"from":"a","to":"b","dashed":true}]}"##,
        );
        let all = els(&layout(&i).unwrap());
        assert_eq!(all[0]["backgroundColor"], "#a5d8ff");
        assert!(
            all.iter()
                .any(|e| e["type"] == "diamond" && e["backgroundColor"] == "#aabbcc")
        );
        assert!(
            all.iter()
                .any(|e| e["type"] == "arrow" && e["strokeStyle"] == "dashed")
        );
    }

    #[test]
    fn long_labels_wrap_to_two_lines() {
        assert_eq!(wrap("short"), "short");
        assert_eq!(
            wrap("a rather long node label here"),
            "a rather long\nnode label here"
        );
        assert_eq!(wrap(&"x".repeat(30)).lines().count(), 2);
    }

    #[test]
    fn errors_are_specific() {
        let err = |s: &str| layout(&intent(s)).unwrap_err();
        assert_eq!(
            err(r#"{"nodes":[{"id":"a","label":"A"}],"edges":[{"from":"a","to":"zz"}]}"#),
            LayoutError::UnknownNode {
                used_in: "edge 1 (to)".into(),
                id: "zz".into()
            }
        );
        assert_eq!(
            err(r#"{"nodes":[{"id":"a","label":"A"},{"id":"a","label":"B"}]}"#),
            LayoutError::DuplicateNode("a".into())
        );
        assert_eq!(
            err(r#"{"nodes":[{"id":"a","label":"A","color":"pink"}]}"#),
            LayoutError::BadColor {
                node: "a".into(),
                color: "pink".into()
            }
        );
        assert!(matches!(
            err(r##"{"nodes":[{"id":"a","label":"A","color":"#12345"}]}"##),
            LayoutError::BadColor { .. }
        ));
        assert_eq!(err(r#"{"nodes":[]}"#), LayoutError::Empty);
        assert_eq!(
            err(r#"{"nodes":[{"id":"a","label":"A"}],"edges":[{"from":"a","to":"a"}]}"#),
            LayoutError::SelfLoop("a".into())
        );
        assert_eq!(
            err(
                r#"{"nodes":[{"id":"a","label":"A"}],"groups":[{"label":"g","nodes":["a"]},{"label":"h","nodes":["a"]}]}"#
            ),
            LayoutError::NodeInTwoGroups("a".into())
        );
        let many = Intent {
            nodes: (0..61)
                .map(|i| Node {
                    id: i.to_string(),
                    label: "n".into(),
                    shape: Shape::Rect,
                    color: None,
                })
                .collect(),
            edges: vec![],
            groups: vec![],
            layout: Direction::LayeredLr,
        };
        assert_eq!(layout(&many).unwrap_err(), LayoutError::TooManyNodes(61));
        assert!(err(r#"{"nodes":[]}"#).to_string().contains("no nodes"));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        for s in [
            r#"{"nodes":[{"id":"a","label":"A","colour":"red"}]}"#,
            r#"{"nodes":[{"id":"a","label":"A"}],"edgs":[]}"#,
            r#"{"nodes":[{"id":"a","label":"A"}],"edges":[{"from":"a","to":"a","dash":true}]}"#,
            r#"{"nodes":[{"id":"a","label":"A"}],"layout":"radial"}"#,
        ] {
            assert!(serde_json::from_str::<Intent>(s).is_err(), "{s}");
        }
    }

    #[test]
    fn schema_describes_intent() {
        let s = intent_schema();
        assert_eq!(s["required"][0], "nodes");
        assert_eq!(s["properties"]["layout"]["enum"][1], "layered-tb");
        assert_eq!(s["properties"]["nodes"]["maxItems"], MAX_NODES);
    }
}
