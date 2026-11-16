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
