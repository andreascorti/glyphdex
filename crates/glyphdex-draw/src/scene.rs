//! Scene: a drawing plus an id index, the unit binding geometry works on.

use std::collections::HashMap;

use crate::schema::{Drawing, Element};

#[derive(Debug, Clone)]
pub struct Scene {
    pub drawing: Drawing,
    index: HashMap<String, usize>,
}

impl Scene {
    pub fn new(drawing: Drawing) -> Self {
        let index = drawing
            .elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        Self { drawing, index }
    }

    /// Rebuild the id index after `drawing.elements` was edited directly.
    pub fn reindex(&mut self) {
        self.index = self
            .drawing
            .elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
    }

    /// Append an element on top of the z order.
    pub fn push(&mut self, e: Element) {
        self.index.insert(e.id.clone(), self.drawing.elements.len());
        self.drawing.elements.push(e);
    }

    /// Serialize to Excalidraw JSON, unknown fields included.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::schema::to_json(&self.drawing)
    }

    pub fn get(&self, id: &str) -> Option<&Element> {
        self.index.get(id).map(|&i| &self.drawing.elements[i])
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Element> {
        let i = *self.index.get(id)?;
        self.drawing.elements.get_mut(i)
    }

    /// Non-deleted elements in z order.
    pub fn live(&self) -> impl Iterator<Item = &Element> {
        self.drawing.elements.iter().filter(|e| !e.is_deleted)
    }
}
