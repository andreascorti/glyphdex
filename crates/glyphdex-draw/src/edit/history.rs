//! Undo/redo history. Every mutation is recorded as a [`Delta`]: the elements
//! it changed (before and after) plus the z order when that changed, so undo
//! restores the scene exactly. Continuous gestures merge into one entry.

use serde::Serialize;

use crate::scene::Scene;
use crate::schema::Element;

#[derive(Debug, Clone, PartialEq)]
struct Change {
    id: String,
    /// `None`: the element is absent on that side (created or removed).
    before: Option<Element>,
    after: Option<Element>,
}

/// Difference between two scene states.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Delta {
    changes: Vec<Change>,
    order: Option<(Vec<String>, Vec<String>)>,
}

impl Delta {
    /// Delta from element lists `before` to `after` (z order included).
    pub fn between(before: &[Element], after: &[Element]) -> Self {
        let old: std::collections::HashMap<&str, &Element> =
            before.iter().map(|e| (e.id.as_str(), e)).collect();
        let new: std::collections::HashMap<&str, &Element> =
            after.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut changes = Vec::new();
        for e in after {
            match old.get(e.id.as_str()) {
                Some(o) if *o == e => {}
                o => changes.push(Change {
                    id: e.id.clone(),
                    before: o.map(|o| (*o).clone()),
                    after: Some(e.clone()),
                }),
            }
        }
        for e in before {
            if !new.contains_key(e.id.as_str()) {
                changes.push(Change {
                    id: e.id.clone(),
                    before: Some(e.clone()),
                    after: None,
                });
            }
        }
        let ids = |v: &[Element]| v.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let (a, b) = (ids(before), ids(after));
        Self {
            changes,
            order: (a != b).then_some((a, b)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.order.is_none()
    }

    /// Ids of every element this delta touches.
    pub fn ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self.changes.iter().map(|c| c.id.clone()).collect();
        v.sort();
        v
    }

    /// Fold a later delta into this one (this one happened first).
    fn merge(&mut self, later: Delta) {
        for c in later.changes {
            match self.changes.iter_mut().find(|x| x.id == c.id) {
                Some(x) => x.after = c.after,
                None => self.changes.push(c),
            }
        }
        self.order = match (self.order.take(), later.order) {
            (Some((b, _)), Some((_, a))) => Some((b, a)),
            (o, None) | (None, o) => o,
        };
    }

    fn apply(&self, scene: &mut Scene, forward: bool) {
        for c in &self.changes {
            let target = if forward { &c.after } else { &c.before };
            let pos = scene.drawing.elements.iter().position(|e| e.id == c.id);
            match (pos, target) {
                (Some(i), Some(t)) => scene.drawing.elements[i] = t.clone(),
                (Some(i), None) => {
                    scene.drawing.elements.remove(i);
                }
                (None, Some(t)) => scene.drawing.elements.push(t.clone()),
                (None, None) => {}
            }
        }
        if let Some((b, a)) = &self.order {
            let want = if forward { a } else { b };
            let rank: std::collections::HashMap<&str, usize> = want
                .iter()
                .enumerate()
                .map(|(i, s)| (s.as_str(), i))
                .collect();
            scene
                .drawing
                .elements
                .sort_by_key(|e| rank.get(e.id.as_str()).copied().unwrap_or(usize::MAX));
        }
        scene.reindex();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ChangeKind {
    Do,
    Undo,
    Redo,
}

/// Stable, host-facing description of one history step, for integrating this
/// stack into a larger (note-wide) undo stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeDescription {
    pub kind: ChangeKind,
    /// Short command name, for example `move`, `resize`, `delete`.
    pub label: String,
    /// Sorted ids of the elements the step changed.
    pub ids: Vec<String>,
    /// `true` when the step was merged into the previous entry (a drag tick).
    pub merged: bool,
}

#[derive(Debug, Clone)]
struct Entry {
    delta: Delta,
    label: String,
    merge_key: Option<String>,
}

/// Undo/redo stacks.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// A gesture ended: the next command must not merge into the last entry.
    closed: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Run `f` on the scene and record the resulting delta. A no-op records
    /// nothing. Entries with equal `merge_key` merge until [`Self::end_gesture`].
    pub fn execute<R>(
        &mut self,
        scene: &mut Scene,
        label: &str,
        merge_key: Option<String>,
        f: impl FnOnce(&mut Scene) -> R,
    ) -> (R, Option<ChangeDescription>) {
        let before = scene.drawing.elements.clone();
        let r = f(scene);
        let delta = Delta::between(&before, &scene.drawing.elements);
        if delta.is_empty() {
            return (r, None);
        }
        self.redo.clear();
        let ids = delta.ids();
        let mergeable = !self.closed
            && merge_key.is_some()
            && self.undo.last().is_some_and(|l| l.merge_key == merge_key);
        if mergeable {
            self.undo.last_mut().unwrap().delta.merge(delta);
        } else {
            self.undo.push(Entry {
                delta,
                label: label.to_string(),
                merge_key,
            });
        }
        self.closed = false;
        let d = ChangeDescription {
            kind: ChangeKind::Do,
            label: label.to_string(),
            ids,
            merged: mergeable,
        };
        (r, Some(d))
    }

    /// Mark the end of a continuous gesture (pointer up).
    pub fn end_gesture(&mut self) {
        self.closed = true;
    }

    pub fn undo(&mut self, scene: &mut Scene) -> Option<ChangeDescription> {
        let e = self.undo.pop()?;
        e.delta.apply(scene, false);
        let d = describe(&e, ChangeKind::Undo);
        self.redo.push(e);
        self.closed = true;
        Some(d)
    }

    pub fn redo(&mut self, scene: &mut Scene) -> Option<ChangeDescription> {
        let e = self.redo.pop()?;
        e.delta.apply(scene, true);
        let d = describe(&e, ChangeKind::Redo);
        self.undo.push(e);
        self.closed = true;
        Some(d)
    }
}

fn describe(e: &Entry, kind: ChangeKind) -> ChangeDescription {
    ChangeDescription {
        kind,
        label: e.label.clone(),
        ids: e.delta.ids(),
        merged: false,
    }
}
