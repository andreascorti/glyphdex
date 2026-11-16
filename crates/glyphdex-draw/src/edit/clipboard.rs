//! Copy, cut, paste and duplicate through Excalidraw clipboard JSON
//! (`{"type":"excalidraw/clipboard","elements":[...],"files":{}}`).
//!
//! Pasting follows Excalidraw's `duplicateElement` / `bindElementsToFramesAfterDuplication`
//! idea: fresh ids and seeds, `containerId`, `boundElements` and bindings
//! remapped among the pasted elements, references to anything else dropped.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::binding::P;
use crate::edit::Editor;
use crate::edit::command::{Command, EditError};
use crate::edit::hit::element_bounds;
use crate::label::label_id;
use crate::schema::{self, BoundElement, Drawing, Element};

/// Paste offset when no position is given, as in Excalidraw's duplicate.
const OFFSET: f64 = 20.0;

fn invalid(m: impl Into<String>) -> EditError {
    EditError::Invalid(m.into())
}

impl Editor {
    /// Clipboard JSON of the selection plus the labels of selected
    /// containers, or `None` when nothing is selected.
    pub fn copy_selection(&self) -> Option<String> {
        let mut ids: Vec<String> = Vec::new();
        for id in &self.selection {
            let live = self.scene.get(id).is_some_and(|e| !e.is_deleted);
            if live && !ids.contains(id) {
                ids.push(id.clone());
            }
            if live
                && let Some(l) = label_id(&self.scene, id)
                && !ids.contains(&l)
            {
                ids.push(l);
            }
        }
        let elements: Vec<Element> = self
            .scene
            .live()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect();
        if elements.is_empty() {
            return None;
        }
        let mut v = schema::to_value(&Drawing {
            elements,
            ..Default::default()
        })
        .ok()?;
        let o = v.as_object_mut()?;
        o.insert("type".into(), json!("excalidraw/clipboard"));
        o.insert("files".into(), json!({}));
        serde_json::to_string(&v).ok()
    }

    /// Copy, then delete the selection (one undo step).
    pub fn cut_selection(&mut self) -> Result<Option<String>, EditError> {
        let json = self.copy_selection();
        if json.is_some() {
            self.delete_selection()?;
        }
        Ok(json)
    }

    /// Copy, then paste offset by (20, 20). Returns the new top-level ids.
    pub fn duplicate_selection(&mut self) -> Result<Vec<String>, EditError> {
        match self.copy_selection() {
            Some(j) => self.paste(&j, None),
            None => Ok(Vec::new()),
        }
    }

    /// Paste Excalidraw clipboard JSON or a plain drawing as one undo step.
    /// The group's bounding-box centre lands on `at`, else it is offset by
    /// (20, 20). Selects and returns the pasted top-level element ids.
    pub fn paste(&mut self, json: &str, at: Option<P>) -> Result<Vec<String>, EditError> {
        let v: Value = serde_json::from_str(json).map_err(|e| invalid(format!("not JSON: {e}")))?;
        if let Some(t) = v.get("type").and_then(Value::as_str)
            && !t.starts_with("excalidraw")
        {
            return Err(invalid(format!("not an Excalidraw clipboard: {t}")));
        }
        let elements = v
            .get("elements")
            .filter(|e| e.is_array())
            .ok_or_else(|| invalid("no elements to paste"))?;
        let doc = json!({ "elements": elements }).to_string();
        let mut els: Vec<Element> = schema::parse(&doc)
            .map_err(|e| invalid(format!("bad elements: {e}")))?
            .elements
            .into_iter()
            .filter(|e| !e.is_deleted)
            .collect();
        if els.is_empty() {
            return Err(invalid("no elements to paste"));
        }

        let (dx, dy) = match at {
            None => (OFFSET, OFFSET),
            Some(c) => {
                let b = els.iter().map(element_bounds).fold(
                    [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
                    |a, b| {
                        [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[2].max(b[2]),
                            a[3].max(b[3]),
                        ]
                    },
                );
                (c[0] - (b[0] + b[2]) / 2.0, c[1] - (b[1] + b[3]) / 2.0)
            }
        };

        let mut map: HashMap<String, String> = HashMap::new();
        for e in &els {
            let mut id = self.ids.next_id();
            while self.scene.get(&id).is_some() || map.values().any(|v| *v == id) {
                id = self.ids.next_id();
            }
            map.insert(e.id.clone(), id);
        }
        let mut groups: HashMap<String, String> = HashMap::new();
        for e in &mut els {
            e.id = map[&e.id].clone();
            e.x += dx;
            e.y += dy;
            e.frame_id = None;
            e.container_id = e.container_id.as_ref().and_then(|c| map.get(c).cloned());
            if let Some(b) = e.bound_elements.as_mut() {
                *b = b
                    .iter()
                    .filter_map(|x| {
                        map.get(&x.id).map(|n| BoundElement {
                            id: n.clone(),
                            kind: x.kind.clone(),
                        })
                    })
                    .collect();
            }
            for b in [&mut e.start_binding, &mut e.end_binding] {
                match b.as_mut().and_then(|b| map.get(&b.element_id).cloned()) {
                    Some(n) => b.as_mut().unwrap().element_id = n,
                    None => *b = None,
                }
            }
            if let Some(g) = e.group_ids.as_mut() {
                for id in g.iter_mut() {
                    let fresh = groups
                        .entry(id.clone())
                        .or_insert_with(|| self.ids.next_id())
                        .clone();
                    *id = fresh;
                }
            }
            for k in ["seed", "versionNonce"] {
                if e.extra.contains_key(k) {
                    e.extra.insert(k.into(), json!(self.ids.next_seed()));
                }
            }
        }
        let top: Vec<String> = els
            .iter()
            .filter(|e| e.container_id.is_none())
            .map(|e| e.id.clone())
            .collect();
        self.execute(Command::Paste { elements: els })?;
        self.end_gesture();
        self.selection = top.clone();
        Ok(top)
    }
}
