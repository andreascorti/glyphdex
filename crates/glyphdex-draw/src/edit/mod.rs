//! UI-free editing model: hit testing, selection, undoable commands.
//!
//! A host (the GPUI canvas) owns one [`Editor`], feeds it pointer input as
//! scene coordinates, and renders `editor.scene`. Typical drag:
//!
//! ```text
//! editor.select_at(p, tol, false);
//! loop { editor.execute(Command::Move { ids, dx, dy })?; }  // merges
//! editor.end_gesture();                                     // pointer up
//! ```
//!
//! Every `execute`, `undo` and `redo` returns a [`ChangeDescription`] the host
//! can push on a note-wide undo stack.

pub mod clipboard;
pub mod command;
pub mod history;
pub mod hit;
pub mod new;
pub mod style;

use crate::binding::P;
use crate::scene::Scene;
use crate::schema::{Drawing, Element};

pub use command::{Command, EditError, Handle, ZOrder};
pub use history::{ChangeDescription, ChangeKind, History};
pub use new::{IdGen, TextMeasure, estimate_text_size};
pub use style::{FillStyle, Roundness, StrokeStyle, StylePatch, TextAlign};

pub struct Editor {
    pub scene: Scene,
    pub history: History,
    /// Selected element ids, in selection order. Not part of undo history.
    pub selection: Vec<String>,
    pub measure: TextMeasure,
    /// Style applied to newly created shapes, lines, arrows and text, inside
    /// the same create command (one undo step).
    pub default_style: StylePatch,
    ids: IdGen,
}

impl Editor {
    pub fn new(drawing: Drawing) -> Self {
        Self {
            scene: Scene::new(drawing),
            history: History::default(),
            selection: Vec::new(),
            measure: estimate_text_size,
            default_style: StylePatch::default(),
            ids: IdGen::new(0x9E37_79B9_7F4A_7C15),
        }
    }

    /// Reseed the id generator (hosts should seed from entropy).
    pub fn seed_ids(&mut self, seed: u64) {
        self.ids = IdGen::new(seed);
    }

    // ---- hit testing and selection -------------------------------------

    pub fn hit_test(&self, p: P, tol: f64) -> Option<String> {
        hit::hit_test(&self.scene, p, tol)
    }

    /// Click select. `toggle` is the shift modifier; a miss clears the
    /// selection unless toggling.
    pub fn select_at(&mut self, p: P, tol: f64, toggle: bool) -> Option<String> {
        let hit = self.hit_test(p, tol);
        match (&hit, toggle) {
            (Some(id), true) => match self.selection.iter().position(|s| s == id) {
                Some(i) => {
                    self.selection.remove(i);
                }
                None => self.selection.push(id.clone()),
            },
            (Some(id), false) => {
                if !self.selection.contains(id) {
                    self.selection = vec![id.clone()];
                }
            }
            (None, false) => self.selection.clear(),
            (None, true) => {}
        }
        hit
    }

    /// Marquee select: elements fully inside the rectangle. `additive` keeps
    /// the current selection.
    pub fn select_rect(&mut self, a: P, b: P, additive: bool) {
        let inside = hit::in_rect(&self.scene, a, b);
        if !additive {
            self.selection.clear();
        }
        for id in inside {
            if !self.selection.contains(&id) {
                self.selection.push(id);
            }
        }
    }

    pub fn select_all(&mut self) {
        self.selection = self
            .scene
            .live()
            .filter(|e| e.container_id.is_none())
            .map(|e| e.id.clone())
            .collect();
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    fn prune_selection(&mut self) {
        let scene = &self.scene;
        self.selection
            .retain(|id| scene.get(id).is_some_and(|e| !e.is_deleted));
    }

    // ---- commands -------------------------------------------------------

    /// Run a command through the history. Errors leave the scene untouched.
    pub fn execute(&mut self, cmd: Command) -> Result<Option<ChangeDescription>, EditError> {
        let measure = self.measure;
        let (r, d) = self
            .history
            .execute(&mut self.scene, cmd.label(), cmd.merge_key(), |s| {
                cmd.apply(s, measure)
            });
        r?;
        self.prune_selection();
        Ok(d)
    }

    /// Pointer up: the next command starts a new history entry.
    pub fn end_gesture(&mut self) {
        self.history.end_gesture();
    }

    pub fn undo(&mut self) -> Option<ChangeDescription> {
        let d = self.history.undo(&mut self.scene);
        self.prune_selection();
        d
    }

    pub fn redo(&mut self) -> Option<ChangeDescription> {
        let d = self.history.redo(&mut self.scene);
        self.prune_selection();
        d
    }

    // ---- conveniences over commands --------------------------------------

    pub fn move_selection(
        &mut self,
        dx: f64,
        dy: f64,
    ) -> Result<Option<ChangeDescription>, EditError> {
        let ids = self.selection.clone();
        self.execute(Command::Move { ids, dx, dy })
    }

    pub fn delete_selection(&mut self) -> Result<Option<ChangeDescription>, EditError> {
        let ids = std::mem::take(&mut self.selection);
        let r = self.execute(Command::Delete { ids });
        self.end_gesture();
        r
    }

    pub fn reorder_selection(
        &mut self,
        op: ZOrder,
    ) -> Result<Option<ChangeDescription>, EditError> {
        let ids = self.selection.clone();
        self.execute(Command::Reorder { ids, op })
    }

    /// Create `rectangle`, `ellipse` or `diamond`, and select it.
    pub fn create_shape(
        &mut self,
        kind: &str,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) -> Result<String, EditError> {
        let (id, seed) = (self.ids.next_id(), self.ids.next_seed());
        let mut e = new::new_shape(id.clone(), seed, kind, x, y, w, h);
        style::patch_new_element(&mut e, &self.default_style, self.measure);
        self.create(e)
    }

    /// Create a `line` or `arrow`; an arrow binds to shapes under its ends.
    pub fn create_linear(&mut self, kind: &str, from: P, to: P) -> Result<String, EditError> {
        let (id, seed) = (self.ids.next_id(), self.ids.next_seed());
        let mut e = new::new_linear(id.clone(), seed, kind, from, to);
        style::patch_new_element(&mut e, &self.default_style, self.measure);
        self.create(e)
    }

    /// Create free text at `(x, y)`.
    pub fn create_text(&mut self, x: f64, y: f64, text: &str) -> Result<String, EditError> {
        let (id, seed) = (self.ids.next_id(), self.ids.next_seed());
        let mut e = new::new_text(id.clone(), seed, x, y, text, None, self.measure);
        style::patch_new_element(&mut e, &self.default_style, self.measure);
        self.create(e)
    }

    fn create(&mut self, element: Element) -> Result<String, EditError> {
        let id = element.id.clone();
        self.execute(Command::Create {
            element: Box::new(element),
        })?;
        self.end_gesture();
        self.selection = vec![id.clone()];
        Ok(id)
    }

    /// Add a label to a shape or arrow; returns the label id.
    pub fn add_label(&mut self, container_id: &str, text: &str) -> Result<String, EditError> {
        let (label_id, seed) = (self.ids.next_id(), self.ids.next_seed());
        self.execute(Command::AddLabel {
            container_id: container_id.into(),
            label_id: label_id.clone(),
            seed,
            text: text.into(),
        })?;
        self.end_gesture();
        Ok(label_id)
    }

    pub fn set_text(
        &mut self,
        id: &str,
        text: &str,
    ) -> Result<Option<ChangeDescription>, EditError> {
        self.execute(Command::SetText {
            id: id.into(),
            text: text.into(),
        })
    }

    /// Drag one end of an arrow (merges until [`Self::end_gesture`]).
    pub fn drag_arrow_end(
        &mut self,
        id: &str,
        start: bool,
        to: P,
    ) -> Result<Option<ChangeDescription>, EditError> {
        self.execute(Command::MoveArrowEnd {
            id: id.into(),
            start,
            to,
        })
    }

    /// Apply a style to the selection (one undo step).
    pub fn set_style(
        &mut self,
        patch: &StylePatch,
    ) -> Result<Option<ChangeDescription>, EditError> {
        let ids = self.selection.clone();
        let r = self.execute(Command::SetStyle {
            ids,
            patch: patch.clone(),
        });
        self.end_gesture();
        r
    }

    /// The style value shared by every selected element a property applies
    /// to; `None` for a field when they differ or it does not apply.
    pub fn selection_style(&self) -> StylePatch {
        style::selection_style(&self.scene, &self.selection)
    }

    pub fn resize(
        &mut self,
        id: &str,
        handle: Handle,
        dx: f64,
        dy: f64,
        keep_aspect: bool,
    ) -> Result<Option<ChangeDescription>, EditError> {
        self.execute(Command::Resize {
            id: id.into(),
            handle,
            dx,
            dy,
            keep_aspect,
        })
    }
}
