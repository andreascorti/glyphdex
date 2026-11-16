//! Editing commands. Each [`Command`] is a pure function of the scene; the
//! [`crate::edit::Editor`] runs it through the history so it is undoable.

use std::collections::HashSet;

use crate::binding::{
    self, P, arrows_bound_to, calculate_focus_and_gap, global_points, reroute_arrow,
    set_global_points,
};
use crate::edit::hit::hovered_for_binding;
use crate::edit::new::{MeasureFn, new_text};
use crate::edit::style::{self, StylePatch};
use crate::label::{BOUND_TEXT_PADDING, label_id, longest_word, reposition_label, wrap_text};
use crate::scene::Scene;
use crate::schema::{BoundElement, Element};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
}

impl Handle {
    fn west(self) -> bool {
        matches!(self, Handle::W | Handle::NW | Handle::SW)
    }
    fn east(self) -> bool {
        matches!(self, Handle::E | Handle::NE | Handle::SE)
    }
    fn north(self) -> bool {
        matches!(self, Handle::N | Handle::NE | Handle::NW)
    }
    fn south(self) -> bool {
        matches!(self, Handle::S | Handle::SE | Handle::SW)
    }
    fn corner(self) -> bool {
        (self.west() || self.east()) && (self.north() || self.south())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrder {
    Forward,
    Backward,
    ToFront,
    ToBack,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EditError {
    NotFound(String),
    Invalid(String),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "element not found: {id}"),
            Self::Invalid(m) => write!(f, "invalid edit: {m}"),
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Debug, Clone)]
pub enum Command {
    /// Translate elements (their labels follow, arrows bound to them re-route).
    Move {
        ids: Vec<String>,
        dx: f64,
        dy: f64,
    },
    /// Drag a handle by `(dx, dy)` relative to the element's current rectangle.
    /// `keep_aspect` is the shift modifier.
    Resize {
        id: String,
        handle: Handle,
        dx: f64,
        dy: f64,
        keep_aspect: bool,
    },
    Delete {
        ids: Vec<String>,
    },
    Reorder {
        ids: Vec<String>,
        op: ZOrder,
    },
    /// Add an element on top. A new arrow binds its ends to shapes under them.
    Create {
        element: Box<Element>,
    },
    /// Replace the text of a text element or label (empty text deletes it).
    SetText {
        id: String,
        text: String,
    },
    /// Create a label (text-in-container) on a shape or arrow.
    AddLabel {
        container_id: String,
        label_id: String,
        seed: u32,
        text: String,
    },
    /// Drag one end of an arrow to `to`, binding to or unbinding from shapes.
    MoveArrowEnd {
        id: String,
        start: bool,
        to: P,
    },
    /// Apply a [`StylePatch`] to elements (and the labels of containers).
    SetStyle {
        ids: Vec<String>,
        patch: StylePatch,
    },
    /// Add several elements on top as one step, keeping their bindings as
    /// given (paste: references are already remapped by the caller).
    Paste {
        elements: Vec<Element>,
    },
}

impl Command {
    /// Short stable name, used in change descriptions.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Move { .. } => "move",
            Self::Resize { .. } => "resize",
            Self::Delete { .. } => "delete",
            Self::Reorder { .. } => "reorder",
            Self::Create { .. } => "create",
            Self::SetText { .. } => "set-text",
            Self::AddLabel { .. } => "add-label",
            Self::MoveArrowEnd { .. } => "move-arrow-end",
            Self::SetStyle { .. } => "set-style",
            Self::Paste { .. } => "paste",
        }
    }

    /// Commands with an equal key merge into one history entry until the
    /// gesture ends (continuous drags and typing).
    pub fn merge_key(&self) -> Option<String> {
        match self {
            Self::Move { ids, .. } => Some(format!("move:{}", ids.join(","))),
            Self::Resize { id, handle, .. } => Some(format!("resize:{id}:{handle:?}")),
            Self::MoveArrowEnd { id, start, .. } => Some(format!("arrow-end:{id}:{start}")),
            Self::SetText { id, .. } => Some(format!("text:{id}")),
            _ => None,
        }
    }

    pub fn apply(&self, scene: &mut Scene, measure: &MeasureFn) -> Result<(), EditError> {
        match self {
            Self::Move { ids, dx, dy } => {
                need(scene, ids)?;
                move_set(scene, ids, *dx, *dy);
            }
            Self::Resize {
                id,
                handle,
                dx,
                dy,
                keep_aspect,
            } => {
                need(scene, std::slice::from_ref(id))?;
                resize(scene, id, *handle, *dx, *dy, *keep_aspect);
            }
            Self::Delete { ids } => {
                need(scene, ids)?;
                delete_set(scene, ids);
            }
            Self::Reorder { ids, op } => {
                need(scene, ids)?;
                reorder(scene, ids, *op);
            }
            Self::Create { element } => {
                if scene.get(&element.id).is_some() {
                    return Err(EditError::Invalid(format!("duplicate id {}", element.id)));
                }
                create(scene, (**element).clone());
            }
            Self::SetText { id, text } => {
                let is_text = scene.get(id).is_some_and(|e| e.kind == "text");
                if !is_text {
                    return Err(EditError::NotFound(id.clone()));
                }
                set_text(scene, id, text, measure);
            }
            Self::AddLabel {
                container_id,
                label_id: lid,
                seed,
                text,
            } => add_label(scene, container_id, lid, *seed, text, measure)?,
            Self::MoveArrowEnd { id, start, to } => {
                if !scene.get(id).is_some_and(|e| e.is_arrow()) {
                    return Err(EditError::NotFound(id.clone()));
                }
                move_arrow_end(scene, id, *start, *to);
            }
            Self::SetStyle { ids, patch } => style::set_style(scene, ids, patch, measure)?,
            Self::Paste { elements } => {
                if let Some(e) = elements.iter().find(|e| scene.get(&e.id).is_some()) {
                    return Err(EditError::Invalid(format!("duplicate id {}", e.id)));
                }
                for e in elements {
                    scene.push(e.clone());
                }
            }
        }
        Ok(())
    }
}

fn need(scene: &Scene, ids: &[String]) -> Result<(), EditError> {
    match ids.iter().find(|i| scene.get(i).is_none()) {
        Some(i) => Err(EditError::NotFound(i.clone())),
        None => Ok(()),
    }
}

/// `ids` plus the labels bound to them.
fn with_labels(scene: &Scene, ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(id) {
            out.push(id.clone());
        }
        if let Some(l) = label_id(scene, id)
            && !out.contains(&l)
        {
            out.push(l);
        }
    }
    out
}

fn remove_bound(scene: &mut Scene, shape: &str, arrow: &str) {
    if let Some(s) = scene.get_mut(shape)
        && let Some(b) = s.bound_elements.as_mut()
    {
        b.retain(|x| x.id != arrow);
    }
}

/// `unbindLinearElement`: drop one end binding and the back reference.
pub fn unbind_end(scene: &mut Scene, arrow: &str, start: bool) {
    let Some(a) = scene.get_mut(arrow) else {
        return;
    };
    let old = if start {
        a.start_binding.take()
    } else {
        a.end_binding.take()
    };
    let other = if start {
        &a.end_binding
    } else {
        &a.start_binding
    };
    let still = old
        .as_ref()
        .is_some_and(|o| other.as_ref().is_some_and(|b| b.element_id == o.element_id));
    if let Some(o) = old
        && !still
    {
        remove_bound(scene, &o.element_id, arrow);
    }
}

/// `bindLinearElement`: bind one arrow end to `shape`, then snap the end to
/// its gap distance from the outline.
pub fn bind_end(scene: &mut Scene, arrow: &str, start: bool, shape: &str) {
    let (Some(a), Some(s)) = (scene.get(arrow), scene.get(shape)) else {
        return;
    };
    if global_points(a).len() < 2 {
        return;
    }
    let b = calculate_focus_and_gap(a, s, start);
    unbind_end(scene, arrow, start);
    if let Some(a) = scene.get_mut(arrow) {
        if start {
            a.start_binding = Some(b);
        } else {
            a.end_binding = Some(b);
        }
    }
    if let Some(s) = scene.get_mut(shape) {
        let list = s.bound_elements.get_or_insert_with(Vec::new);
        if !list.iter().any(|x| x.id == arrow) {
            list.push(BoundElement {
                id: arrow.into(),
                kind: "arrow".into(),
            });
        }
    }
    reroute_arrow(scene, arrow, shape);
}

fn move_set(scene: &mut Scene, ids: &[String], dx: f64, dy: f64) {
    let set = with_labels(scene, ids);
    let in_set: HashSet<&str> = set.iter().map(String::as_str).collect();
    for id in &set {
        if let Some(e) = scene.get_mut(id) {
            e.x += dx;
            e.y += dy;
        }
    }
    // An arrow dragged away from a shape that stays put detaches from it.
    for id in &set {
        let Some(a) = scene.get(id).filter(|e| e.is_arrow()).cloned() else {
            continue;
        };
        for start in [true, false] {
            let b = if start {
                &a.start_binding
            } else {
                &a.end_binding
            };
            if b.as_ref()
                .is_some_and(|b| !in_set.contains(b.element_id.as_str()))
            {
                unbind_end(scene, id, start);
            }
        }
    }
    // Arrows outside the set follow the shapes that moved.
    for id in &set {
        if scene
            .get(id)
            .is_none_or(|e| e.is_arrow() || e.kind == "text")
        {
            continue;
        }
        for aid in arrows_bound_to(scene, id) {
            if !in_set.contains(aid.as_str()) {
                reroute_arrow(scene, &aid, id);
            }
        }
    }
    // Labels of arrows that moved rigidly kept their offset; shape labels moved with the set.
}

fn resize(scene: &mut Scene, id: &str, h: Handle, dx: f64, dy: f64, keep: bool) {
    let Some(e) = scene.get(id).cloned() else {
        return;
    };
    let (mut w, mut ht) = (e.width, e.height);
    if h.east() {
        w += dx;
    }
    if h.west() {
        w -= dx;
    }
    if h.south() {
        ht += dy;
    }
    if h.north() {
        ht -= dy;
    }
    if keep && e.width > 0.0 && e.height > 0.0 {
        let ratio = e.width / e.height;
        if h.corner() {
            let (sw, sh) = (w / e.width, ht / e.height);
            let s = if (sw - 1.0).abs() > (sh - 1.0).abs() {
                sw
            } else {
                sh
            };
            w = e.width * s;
            ht = e.height * s;
        } else if h.east() || h.west() {
            ht = w / ratio;
        } else {
            w = ht * ratio;
        }
    }
    // A label's text must still fit inside its container.
    let (mut min_w, mut min_h) = (1.0, 1.0);
    if !matches!(e.kind.as_str(), "line" | "arrow" | "text")
        && let Some(l) = label_id(scene, id).and_then(|l| scene.get(&l))
    {
        min_w = l.width + 2.0 * BOUND_TEXT_PADDING;
        min_h = l.height + 2.0 * BOUND_TEXT_PADDING;
    }
    w = w.max(min_w);
    ht = ht.max(min_h);
    let ns_only = matches!(h, Handle::N | Handle::S);
    let ew_only = matches!(h, Handle::E | Handle::W);
    let nx = if h.west() {
        e.x + e.width - w
    } else if ns_only && keep {
        e.x + (e.width - w) / 2.0
    } else {
        e.x
    };
    let ny = if h.north() {
        e.y + e.height - ht
    } else if ew_only && keep {
        e.y + (e.height - ht) / 2.0
    } else {
        e.y
    };
    match e.kind.as_str() {
        "line" | "arrow" => resize_linear(scene, &e, nx, ny, w, ht),
        "text" => {
            if let Some(t) = scene.get_mut(id) {
                if e.height > 0.0 {
                    t.font_size = Some(e.font_size.unwrap_or(20.0) * ht / e.height);
                }
                (t.x, t.y, t.width, t.height) = (nx, ny, w, ht);
            }
        }
        _ => {
            if let Some(s) = scene.get_mut(id) {
                s.x = nx;
                s.y = ny;
            }
            binding::resize_element(scene, id, w, ht);
        }
    }
}

fn resize_linear(scene: &mut Scene, e: &Element, nx: f64, ny: f64, w: f64, h: f64) {
    let rel = e.points.clone().unwrap_or_default();
    if rel.is_empty() {
        return;
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &rel {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let sx = if hi[0] > lo[0] {
        w / (hi[0] - lo[0])
    } else {
        1.0
    };
    let sy = if hi[1] > lo[1] {
        h / (hi[1] - lo[1])
    } else {
        1.0
    };
    for start in [true, false] {
        unbind_end(scene, &e.id, start);
    }
    if let Some(a) = scene.get_mut(&e.id) {
        a.points = Some(rel.iter().map(|p| [p[0] * sx, p[1] * sy]).collect());
        a.x = nx - lo[0] * sx;
        a.y = ny - lo[1] * sy;
        a.width = w;
        a.height = h;
    }
    reposition_label(scene, &e.id);
}

fn delete_set(scene: &mut Scene, ids: &[String]) {
    let set = with_labels(scene, ids);
    for id in &set {
        let Some(e) = scene.get(id).cloned() else {
            continue;
        };
        if e.is_arrow() {
            for start in [true, false] {
                unbind_end(scene, id, start);
            }
        } else if e.is_bindable() {
            for aid in arrows_bound_to(scene, id) {
                for start in [true, false] {
                    let bound = scene.get(&aid).is_some_and(|a| {
                        let b = if start {
                            &a.start_binding
                        } else {
                            &a.end_binding
                        };
                        b.as_ref().is_some_and(|b| b.element_id == *id)
                    });
                    if bound {
                        unbind_end(scene, &aid, start);
                    }
                }
            }
        }
        if let Some(c) = &e.container_id {
            remove_bound(scene, c, id);
        }
        if let Some(e) = scene.get_mut(id) {
            e.is_deleted = true;
        }
    }
}

fn reorder(scene: &mut Scene, ids: &[String], op: ZOrder) {
    let sel: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let v = &mut scene.drawing.elements;
    let n = v.len();
    match op {
        ZOrder::ToFront => v.sort_by_key(|e| sel.contains(e.id.as_str())),
        ZOrder::ToBack => v.sort_by_key(|e| !sel.contains(e.id.as_str())),
        ZOrder::Forward => {
            for i in (0..n.saturating_sub(1)).rev() {
                if sel.contains(v[i].id.as_str()) && !sel.contains(v[i + 1].id.as_str()) {
                    v.swap(i, i + 1);
                }
            }
        }
        ZOrder::Backward => {
            for i in 1..n {
                if sel.contains(v[i].id.as_str()) && !sel.contains(v[i - 1].id.as_str()) {
                    v.swap(i, i - 1);
                }
            }
        }
    }
    scene.reindex();
}

fn create(scene: &mut Scene, e: Element) {
    let (id, arrow) = (e.id.clone(), e.is_arrow());
    scene.push(e);
    if arrow {
        for start in [true, false] {
            bind_if_hovered(scene, &id, start);
        }
    }
}

fn bind_if_hovered(scene: &mut Scene, arrow: &str, start: bool) {
    let Some(a) = scene.get(arrow) else { return };
    let pts = global_points(a);
    let Some(p) = (if start { pts.first() } else { pts.last() }).copied() else {
        return;
    };
    // `isLinearElementSimpleAndAlreadyBoundOnOppositeEdge`: a two-point arrow
    // never binds both ends to the same shape.
    let other = if start {
        &a.end_binding
    } else {
        &a.start_binding
    };
    let simple = pts.len() < 3;
    match hovered_for_binding(scene, p, &[arrow]) {
        Some(s) if !(simple && other.as_ref().is_some_and(|b| b.element_id == s)) => {
            bind_end(scene, arrow, start, &s)
        }
        _ => unbind_end(scene, arrow, start),
    }
}

fn move_arrow_end(scene: &mut Scene, id: &str, start: bool, to: P) {
    let Some(a) = scene.get(id) else { return };
    let mut pts = global_points(a);
    if pts.len() < 2 {
        return;
    }
    let i = if start { 0 } else { pts.len() - 1 };
    pts[i] = to;
    if let Some(a) = scene.get_mut(id) {
        set_global_points(a, &pts);
    }
    bind_if_hovered(scene, id, start);
    reposition_label(scene, id);
}

pub(super) fn set_text(scene: &mut Scene, id: &str, text: &str, measure: &MeasureFn) {
    if text.is_empty() {
        delete_set(scene, &[id.to_string()]);
        return;
    }
    let Some(t) = scene.get(id) else { return };
    let fs = t.font_size.unwrap_or(20.0);
    let container = t.container_id.clone();
    // A shape label wraps at the shape's width minus padding (like Excalidraw);
    // a word wider than that grows the shape instead of being cut.
    // shortcut: arrow labels and free text are not wrapped.
    let shown = match container
        .as_deref()
        .and_then(|c| scene.get(c))
        .filter(|c| !c.is_arrow())
    {
        Some(c) => {
            let inner = c.width - 2.0 * BOUND_TEXT_PADDING;
            wrap_text(
                text,
                fs,
                inner.max(longest_word(text, fs, measure)),
                measure,
            )
        }
        None => text.to_string(),
    };
    let (w, h) = measure(&shown, fs);
    let Some(t) = scene.get_mut(id) else { return };
    t.text = Some(shown);
    t.extra.insert("originalText".into(), text.into());
    match container {
        None => {
            // Keep the anchor implied by the alignment while the text grows.
            t.x = match t.text_align.as_deref() {
                Some("center") => t.x + (t.width - w) / 2.0,
                Some("right") => t.x + t.width - w,
                _ => t.x,
            };
            t.width = w;
            t.height = h;
        }
        Some(c) => {
            t.width = w;
            t.height = h;
            fit_container(scene, &c);
        }
    }
}

/// Grow a shape so its label fits (keeping its center); recenter the label.
fn fit_container(scene: &mut Scene, cid: &str) {
    let Some(c) = scene.get(cid).cloned() else {
        return;
    };
    if c.is_arrow() {
        reposition_label(scene, cid);
        return;
    }
    let Some(l) = label_id(scene, cid).and_then(|l| scene.get(&l).cloned()) else {
        return;
    };
    let need_w = l.width + 2.0 * BOUND_TEXT_PADDING;
    let need_h = l.height + 2.0 * BOUND_TEXT_PADDING;
    if c.width >= need_w && c.height >= need_h {
        reposition_label(scene, cid);
        return;
    }
    let (nw, nh) = (c.width.max(need_w), c.height.max(need_h));
    if let Some(s) = scene.get_mut(cid) {
        s.x -= (nw - c.width) / 2.0;
        s.y -= (nh - c.height) / 2.0;
    }
    binding::resize_element(scene, cid, nw, nh);
}

fn add_label(
    scene: &mut Scene,
    cid: &str,
    lid: &str,
    seed: u32,
    text: &str,
    measure: &MeasureFn,
) -> Result<(), EditError> {
    let c = scene
        .get(cid)
        .ok_or_else(|| EditError::NotFound(cid.into()))?;
    if c.kind == "text" || c.is_deleted {
        return Err(EditError::Invalid(
            "a label needs a shape or arrow container".into(),
        ));
    }
    if label_id(scene, cid).is_some() {
        return Err(EditError::Invalid("container already has a label".into()));
    }
    if scene.get(lid).is_some() || text.is_empty() {
        return Err(EditError::Invalid(
            "duplicate label id or empty text".into(),
        ));
    }
    let t = new_text(lid.into(), seed, c.x, c.y, text, Some(cid.into()), measure);
    scene.push(t);
    if let Some(c) = scene.get_mut(cid) {
        c.bound_elements
            .get_or_insert_with(Vec::new)
            .push(BoundElement {
                id: lid.into(),
                kind: "text".into(),
            });
    }
    // Wraps the label to the container and grows the container to fit.
    set_text(scene, lid, text, measure);
    Ok(())
}
