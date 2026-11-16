//! The canvas editor's interaction state, UI-free so every gesture is unit
//! tested: tools, camera (pan and zoom), and the pointer state machine that
//! drives `glyphdex_draw::edit::Editor` (select, marquee, move, resize by
//! handle, drag an arrow end with binding, create shapes, lines and arrows).
//!
//! Coordinates: "view" points are pixels relative to the canvas element's
//! top-left corner; "scene" points are drawing coordinates.

use glyphdex_draw::{
    binding::P,
    edit::{Command, Editor, Handle, PREVIEW_ID, StylePatch, hit},
    label::raw_text,
    schema::{Drawing, Element},
};
use gpui_kit::assets::IconName;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Diamond,
    Arrow,
    Line,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 7] = [
        Tool::Select,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Diamond,
        Tool::Arrow,
        Tool::Line,
        Tool::Text,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Diamond => "Diamond",
            Tool::Arrow => "Arrow",
            Tool::Line => "Line",
            Tool::Text => "Text",
        }
    }
    /// Single-key shortcut, as in Excalidraw.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "v",
            Tool::Rectangle => "r",
            Tool::Ellipse => "o",
            Tool::Diamond => "d",
            Tool::Arrow => "a",
            Tool::Line => "l",
            Tool::Text => "t",
        }
    }
    /// Lucide icon shown on the toolbar button.
    pub fn icon(self) -> IconName {
        match self {
            Tool::Select => IconName::MousePointer2,
            Tool::Rectangle => IconName::Square,
            Tool::Ellipse => IconName::Circle,
            Tool::Diamond => IconName::Diamond,
            Tool::Arrow => IconName::MoveUpRight,
            Tool::Line => IconName::Minus,
            Tool::Text => IconName::Type,
        }
    }
    /// Tooltip such as "Rectangle (R)".
    pub fn tooltip(self) -> String {
        format!("{} ({})", self.label(), self.key().to_uppercase())
    }
    pub fn from_key(k: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == k)
    }
}

/// Scene point at the view origin, plus zoom (view pixels per scene unit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

pub const MIN_ZOOM: f64 = 0.1;
pub const MAX_ZOOM: f64 = 8.0;

impl Camera {
    pub fn to_scene(self, v: P) -> P {
        [self.x + v[0] / self.zoom, self.y + v[1] / self.zoom]
    }
    pub fn to_view(self, s: P) -> P {
        [(s[0] - self.x) * self.zoom, (s[1] - self.y) * self.zoom]
    }
    /// Zoom by `factor` keeping the scene point under `at` (view) fixed.
    pub fn zoom_at(&mut self, at: P, factor: f64) {
        let before = self.to_scene(at);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.x = before[0] - at[0] / self.zoom;
        self.y = before[1] - at[1] / self.zoom;
    }
    pub fn pan_view(&mut self, dx: f64, dy: f64) {
        self.x -= dx / self.zoom;
        self.y -= dy / self.zoom;
    }
    /// Fit scene bounds `[x0,y0,x1,y1]` in a view of `w` by `h` with margin.
    pub fn fit(b: [f64; 4], w: f64, h: f64) -> Camera {
        let margin = 40.0;
        let (sw, sh) = ((b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0));
        let zoom = ((w - 2.0 * margin) / sw)
            .min((h - 2.0 * margin) / sh)
            .clamp(MIN_ZOOM, 2.0);
        Camera {
            x: b[0] - ((w / zoom) - sw) / 2.0,
            y: b[1] - ((h / zoom) - sh) / 2.0,
            zoom,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Drag {
    None,
    Marquee { from: P, to: P, additive: bool },
    Move { last: P },
    Resize { id: String, handle: Handle, last: P },
    ArrowEnd { id: String, start: bool },
    Create { kind: Tool, from: P, to: P },
}

/// Something the host should react to after an input event.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Nothing to persist (selection, camera or preview changed).
    Redraw,
    /// The drawing changed: persist it.
    Changed,
    /// Ask the user for text: a new text element at a scene point, or new
    /// text for an element (shape or arrow label, or a free text element).
    EditText { target: TextTarget, current: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextTarget {
    NewText(P),
    /// Free text element or an existing label, by its own id.
    Element(String),
    /// A shape or arrow with no label yet.
    NewLabel(String),
}

/// Where the in-place text editor sits, in scene units.
#[derive(Debug, Clone, PartialEq)]
pub struct EditBox {
    /// `[x0, y0, x1, y1]`: the area the editor fills.
    pub rect: [f64; 4],
    pub font_size: f64,
    /// Labels are centred in their container; free text starts at its corner.
    pub centered: bool,
}

/// The caret of the text being typed, in scene units.
#[derive(Debug, Clone, PartialEq)]
pub struct Caret {
    pub x: f64,
    /// Top of the caret.
    pub y: f64,
    pub h: f64,
    /// `[x0, y0, x1, y1]` boxes of the selected text.
    pub selection: Vec<[f64; 4]>,
}

/// `(line, column)` in the wrapped text `shown` of the byte offset `cursor` in
/// the typed text `raw`. Wrapping only turns a space into a line break (or
/// keeps a newline), so the two are walked together.
fn locate(raw: &str, shown: &str, cursor: usize) -> (usize, usize) {
    let target = raw
        .get(..cursor)
        .map_or(raw.chars().count(), |p| p.chars().count());
    let mut raw = raw.chars().peekable();
    let (mut seen, mut line, mut col) = (0, 0, 0);
    for ch in shown.chars() {
        if seen >= target {
            break;
        }
        if ch == '\n' {
            if raw.next_if(|c| c.is_whitespace()).is_some() {
                seen += 1;
            }
            (line, col) = (line + 1, 0);
        } else {
            raw.next();
            seen += 1;
            col += 1;
        }
    }
    (line, col)
}

/// Default font size of new text, as in `glyphdex_draw::edit::new`.
const DEFAULT_FONT: f64 = 20.0;
/// An empty or tiny text still gets an editor this wide (scene units).
const MIN_EDIT_W: f64 = 120.0;

/// Handle hit radius in view pixels.
pub const HANDLE_PX: f64 = 7.0;
/// Pointer hit tolerance in view pixels.
const HIT_PX: f64 = 6.0;
/// Drags shorter than this many view pixels count as a click.
const CLICK_PX: f64 = 3.0;

pub struct CanvasCtl {
    pub editor: Editor,
    pub tool: Tool,
    pub cam: Camera,
    pub drag: Drag,
    down_at: Option<P>,
    /// A drag changed the scene since the last pointer-down (persist on up).
    dirty: bool,
    /// The shape just drawn: typing right now starts its label.
    fresh_shape: Option<String>,
}

fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl CanvasCtl {
    pub fn new(drawing: Drawing) -> Self {
        let mut editor = Editor::new(drawing);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64);
        editor.seed_ids(seed | 1);
        editor.measure = std::sync::Arc::new(crate::canvas::fonts::measure);
        Self {
            editor,
            tool: Tool::Select,
            cam: Camera::default(),
            drag: Drag::None,
            down_at: None,
            dirty: false,
            fresh_shape: None,
        }
    }

    /// Enter on a single selected shape, arrow or text: edit its text (the
    /// label is created when missing).
    pub fn edit_selected(&mut self) -> Option<Outcome> {
        let id = self.single_selected()?.id.clone();
        self.fresh_shape = None;
        Some(self.text_target_for(&id))
    }

    /// A printable key right after a shape was drawn starts its label with
    /// that character.
    pub fn type_into_fresh_shape(&mut self, first: &str) -> Option<Outcome> {
        let id = self.fresh_shape.take()?;
        let sel = self.single_selected()?;
        if sel.id != id || sel.kind == "text" {
            return None;
        }
        Some(Outcome::EditText {
            target: TextTarget::NewLabel(id),
            current: first.to_string(),
        })
    }

    fn tol(&self) -> f64 {
        HIT_PX / self.cam.zoom
    }

    /// Bounds of all live elements, for "fit to view".
    pub fn scene_bounds(&self) -> Option<[f64; 4]> {
        let mut out: Option<[f64; 4]> = None;
        for e in self.editor.scene.live() {
            let b = hit::element_bounds(e);
            out = Some(match out {
                None => b,
                Some(o) => [
                    o[0].min(b[0]),
                    o[1].min(b[1]),
                    o[2].max(b[2]),
                    o[3].max(b[3]),
                ],
            });
        }
        out
    }

    /// The single selected element, if exactly one is selected.
    pub fn single_selected(&self) -> Option<&glyphdex_draw::schema::Element> {
        match self.editor.selection.as_slice() {
            [id] => self.editor.scene.get(id),
            _ => None,
        }
    }

    /// The 8 resize handles of the single selected shape, in scene space.
    pub fn handles(&self) -> Vec<(Handle, P)> {
        let Some(e) = self.single_selected() else {
            return Vec::new();
        };
        if matches!(e.kind.as_str(), "arrow" | "line") {
            return Vec::new();
        }
        let [x0, y0, x1, y1] = hit::element_bounds(e);
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        vec![
            (Handle::NW, [x0, y0]),
            (Handle::N, [mx, y0]),
            (Handle::NE, [x1, y0]),
            (Handle::E, [x1, my]),
            (Handle::SE, [x1, y1]),
            (Handle::S, [mx, y1]),
            (Handle::SW, [x0, y1]),
            (Handle::W, [x0, my]),
        ]
    }

    /// Both ends of the single selected arrow or line, in scene space.
    pub fn arrow_ends(&self) -> Option<(P, P)> {
        let e = self.single_selected()?;
        if !matches!(e.kind.as_str(), "arrow" | "line") {
            return None;
        }
        let pts = e.points.as_ref()?;
        let (a, b) = (pts.first()?, pts.last()?);
        Some(([e.x + a[0], e.y + a[1]], [e.x + b[0], e.y + b[1]]))
    }

    pub fn pointer_down(&mut self, view: P, shift: bool, click_count: usize) -> Outcome {
        let s = self.cam.to_scene(view);
        self.down_at = Some(view);
        self.dirty = false;
        self.fresh_shape = None;
        if self.tool != Tool::Select {
            if self.tool == Tool::Text {
                self.drag = Drag::None;
                return Outcome::EditText {
                    target: TextTarget::NewText(s),
                    current: String::new(),
                };
            }
            self.drag = Drag::Create {
                kind: self.tool,
                from: s,
                to: s,
            };
            return Outcome::Redraw;
        }
        // Handles of the current selection win over everything else.
        let r = HANDLE_PX / self.cam.zoom;
        if let Some(e) = self.single_selected() {
            let id = e.id.clone();
            if let Some((h, _)) = self.handles().into_iter().find(|(_, p)| dist(*p, s) <= r) {
                self.drag = Drag::Resize {
                    id,
                    handle: h,
                    last: s,
                };
                return Outcome::Redraw;
            }
            if let Some((a, b)) = self.arrow_ends() {
                let start = dist(a, s) <= r;
                if start || dist(b, s) <= r {
                    self.drag = Drag::ArrowEnd { id, start };
                    return Outcome::Redraw;
                }
            }
        }
        if click_count >= 2 {
            if let Some(id) = self.editor.hit_test(s, self.tol()) {
                self.drag = Drag::None;
                return self.text_target_for(&id);
            }
            return Outcome::EditText {
                target: TextTarget::NewText(s),
                current: String::new(),
            };
        }
        match self.editor.select_at(s, self.tol(), shift) {
            Some(_) if !shift => {
                self.drag = Drag::Move { last: s };
            }
            Some(_) => self.drag = Drag::None,
            None => {
                self.drag = Drag::Marquee {
                    from: s,
                    to: s,
                    additive: shift,
                }
            }
        }
        Outcome::Redraw
    }

    /// What double-clicking element `id` edits.
    fn text_target_for(&mut self, id: &str) -> Outcome {
        let Some(e) = self.editor.scene.get(id).cloned() else {
            return Outcome::Redraw;
        };
        // A label belongs to its container: edit the label itself.
        if e.kind == "text" {
            return Outcome::EditText {
                target: TextTarget::Element(e.id.clone()),
                current: raw_text(&e).to_string(),
            };
        }
        // The container lists its label in `boundElements`; fall back to the
        // label's `containerId` for files where only one side is linked.
        let label = e
            .bound_elements
            .iter()
            .flatten()
            .find(|b| b.kind == "text")
            .and_then(|b| self.editor.scene.get(&b.id))
            .filter(|l| !l.is_deleted)
            .or_else(|| {
                self.editor
                    .scene
                    .live()
                    .find(|l| l.kind == "text" && l.container_id.as_deref() == Some(&e.id))
            });
        match label {
            Some(l) => Outcome::EditText {
                target: TextTarget::Element(l.id.clone()),
                current: raw_text(l).to_string(),
            },
            None => Outcome::EditText {
                target: TextTarget::NewLabel(e.id.clone()),
                current: String::new(),
            },
        }
    }

    pub fn pointer_move(&mut self, view: P, shift: bool) -> Outcome {
        let s = self.cam.to_scene(view);
        match &mut self.drag {
            Drag::None => Outcome::Redraw,
            Drag::Marquee { to, .. } | Drag::Create { to, .. } => {
                *to = s;
                Outcome::Redraw
            }
            Drag::Move { last } => {
                let (dx, dy) = (s[0] - last[0], s[1] - last[1]);
                *last = s;
                self.dirty |= matches!(self.editor.move_selection(dx, dy), Ok(Some(_)));
                Outcome::Redraw
            }
            Drag::Resize { id, handle, last } => {
                let (dx, dy) = (s[0] - last[0], s[1] - last[1]);
                *last = s;
                let (id, handle) = (id.clone(), *handle);
                self.dirty |= matches!(self.editor.resize(&id, handle, dx, dy, shift), Ok(Some(_)));
                Outcome::Redraw
            }
            Drag::ArrowEnd { id, start } => {
                let (id, start) = (id.clone(), *start);
                self.dirty |= matches!(self.editor.drag_arrow_end(&id, start, s), Ok(Some(_)));
                Outcome::Redraw
            }
        }
    }

    pub fn pointer_up(&mut self, view: P) -> Outcome {
        let was_click = self.down_at.is_none_or(|d| dist(d, view) < CLICK_PX);
        self.down_at = None;
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        let out = match drag {
            Drag::Marquee { from, to, additive } => {
                if !was_click {
                    self.editor.select_rect(from, to, additive);
                }
                Outcome::Redraw
            }
            Drag::Create { kind, from, to } => {
                let made = match kind {
                    Tool::Arrow | Tool::Line => {
                        if was_click {
                            None
                        } else {
                            let k = if kind == Tool::Arrow { "arrow" } else { "line" };
                            self.editor.create_linear(k, from, to).ok()
                        }
                    }
                    Tool::Rectangle | Tool::Ellipse | Tool::Diamond => {
                        let k = match kind {
                            Tool::Rectangle => "rectangle",
                            Tool::Ellipse => "ellipse",
                            _ => "diamond",
                        };
                        let (x, y, w, h) = if was_click {
                            (from[0] - 80.0, from[1] - 40.0, 160.0, 80.0)
                        } else {
                            (
                                from[0].min(to[0]),
                                from[1].min(to[1]),
                                (to[0] - from[0]).abs().max(8.0),
                                (to[1] - from[1]).abs().max(8.0),
                            )
                        };
                        self.editor.create_shape(k, x, y, w, h).ok()
                    }
                    Tool::Select | Tool::Text => None,
                };
                if made.is_some() {
                    // Like Excalidraw: back to Select after drawing one shape.
                    self.tool = Tool::Select;
                    self.fresh_shape = made;
                    Outcome::Changed
                } else {
                    Outcome::Redraw
                }
            }
            // Moves only redraw while dragging; persist once, on release.
            Drag::Move { .. } | Drag::Resize { .. } | Drag::ArrowEnd { .. } if self.dirty => {
                Outcome::Changed
            }
            Drag::Move { .. } | Drag::Resize { .. } | Drag::ArrowEnd { .. } | Drag::None => {
                Outcome::Redraw
            }
        };
        self.dirty = false;
        self.editor.end_gesture();
        out
    }

    /// Apply text from the text prompt. Empty text on a new element is a no-op.
    pub fn commit_text(&mut self, target: &TextTarget, text: &str) -> Outcome {
        // Typing was only a preview: the real edit is the one undo step.
        self.editor.end_preview();
        let text = text.trim_end_matches('\n');
        let r = match target {
            TextTarget::NewText(p) => {
                if text.trim().is_empty() {
                    return Outcome::Redraw;
                }
                self.editor.create_text(p[0], p[1], text).map(|_| ())
            }
            TextTarget::NewLabel(container) => {
                if text.trim().is_empty() {
                    return Outcome::Redraw;
                }
                self.editor.add_label(container, text).map(|_| ())
            }
            TextTarget::Element(id) => self.editor.set_text(id, text).map(|_| ()),
        };
        self.editor.end_gesture();
        self.tool = Tool::Select;
        if r.is_ok() {
            Outcome::Changed
        } else {
            Outcome::Redraw
        }
    }

    /// Show `text` as typed so far in the drawing itself: a label grows its
    /// shape (and arrows bound to it follow), free text resizes. Nothing is
    /// recorded in history or saved until [`Self::commit_text`].
    pub fn preview_text(&mut self, target: &TextTarget, text: &str) {
        let text = text.trim_end_matches('\n');
        let blank = text.trim().is_empty();
        let r = match target {
            TextTarget::Element(id) => self.editor.preview(&Command::SetText {
                id: id.clone(),
                text: text.into(),
            }),
            TextTarget::NewLabel(c) if !blank => self.editor.preview_label(c, text),
            TextTarget::NewText(p) if !blank => self.editor.preview_new_text(p[0], p[1], text),
            _ => {
                self.editor.end_preview();
                Ok(())
            }
        };
        if r.is_err() {
            self.editor.end_preview();
        }
    }

    /// Drop the preview (Escape): the drawing is as before the edit.
    pub fn cancel_text(&mut self) {
        self.editor.end_preview();
    }

    /// The text element being typed into, as the painter draws it.
    fn typed_text(&self, target: &TextTarget) -> Option<&Element> {
        let id = match target {
            TextTarget::Element(id) => id,
            _ => PREVIEW_ID,
        };
        self.editor.scene.get(id).filter(|e| !e.is_deleted)
    }

    /// Caret (and selection) of the text being typed, in scene units, laid out
    /// with the same [`TextStyle`](crate::canvas::fonts::TextStyle) as the
    /// painter. `raw` is the typed text, `cursor` and `selected` byte offsets
    /// into it; `anchor` places the caret while there is no text yet.
    pub fn caret(
        &self,
        target: &TextTarget,
        anchor: &EditBox,
        raw: &str,
        cursor: usize,
        selected: std::ops::Range<usize>,
    ) -> Caret {
        let Some(e) = self.typed_text(target) else {
            let h = anchor.font_size * glyphdex_draw::edit::new::LINE_HEIGHT;
            let [x0, y0, x1, y1] = anchor.rect;
            return Caret {
                x: if anchor.centered { (x0 + x1) / 2.0 } else { x0 },
                y: if anchor.centered {
                    (y0 + y1 - h) / 2.0
                } else {
                    y0
                },
                h,
                selection: Vec::new(),
            };
        };
        let style = crate::canvas::fonts::text_style(e);
        let shown = e.text.as_deref().unwrap_or("");
        let lines: Vec<&str> = shown.split('\n').collect();
        let width_of = |l: &str| (self.editor.measure)(l, style.font_size).0;
        let left_of = |lw: f64| match style.align {
            gpui_kit::TextAlign::Center => e.x + (e.width - lw) / 2.0,
            gpui_kit::TextAlign::Right => e.x + e.width - lw,
            _ => e.x,
        };
        let (line, col) = locate(raw, shown, cursor);
        let text = lines.get(line).copied().unwrap_or("");
        let prefix: String = text.chars().take(col).collect();
        // shortcut: only a selection of the whole text is highlighted.
        let all = !selected.is_empty() && selected.start == 0 && selected.end >= raw.len();
        let selection = if all {
            lines
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let (lw, y) = (width_of(l), e.y + style.line_h * i as f64);
                    [left_of(lw), y, left_of(lw) + lw, y + style.line_h]
                })
                .collect()
        } else {
            Vec::new()
        };
        Caret {
            x: left_of(width_of(text)) + width_of(&prefix),
            y: e.y + style.line_h * line as f64,
            h: style.line_h,
            selection,
        }
    }

    /// Geometry for the in-place editor of `target`: a shape label is centred
    /// in the shape, an arrow label at the arrow's middle, free text at its
    /// own position.
    pub fn edit_box(&self, target: &TextTarget) -> Option<EditBox> {
        let around = |c: P, w: f64, h: f64| {
            [
                c[0] - w / 2.0,
                c[1] - h / 2.0,
                c[0] + w / 2.0,
                c[1] + h / 2.0,
            ]
        };
        match target {
            TextTarget::NewText(p) => Some(EditBox {
                rect: [p[0], p[1], p[0] + MIN_EDIT_W, p[1] + DEFAULT_FONT * 1.25],
                font_size: DEFAULT_FONT,
                centered: false,
            }),
            TextTarget::NewLabel(id) => {
                let e = self.editor.scene.get(id)?;
                let h = DEFAULT_FONT * 1.25;
                let rect = if matches!(e.kind.as_str(), "arrow" | "line") {
                    around(linear_middle(e)?, MIN_EDIT_W, h)
                } else {
                    let b = hit::element_bounds(e);
                    let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                    around(c, (b[2] - b[0]).max(MIN_EDIT_W), h)
                };
                Some(EditBox {
                    rect,
                    font_size: DEFAULT_FONT,
                    centered: true,
                })
            }
            TextTarget::Element(id) => {
                let e = self.editor.scene.get(id)?;
                let font_size = e.font_size.unwrap_or(DEFAULT_FONT);
                let h = (font_size * 1.25).max(e.height);
                let centered =
                    e.container_id.is_some() || e.text_align.as_deref() == Some("center");
                let rect = if centered {
                    let c = [e.x + e.width / 2.0, e.y + e.height / 2.0];
                    let w = match e
                        .container_id
                        .as_deref()
                        .and_then(|c| self.editor.scene.get(c))
                    {
                        Some(k) if !matches!(k.kind.as_str(), "arrow" | "line") => {
                            k.width.max(MIN_EDIT_W)
                        }
                        _ => e.width.max(MIN_EDIT_W),
                    };
                    around(c, w, h)
                } else {
                    [e.x, e.y, e.x + e.width.max(MIN_EDIT_W), e.y + h]
                };
                Some(EditBox {
                    rect,
                    font_size,
                    centered,
                })
            }
        }
    }

    pub fn delete_selection(&mut self) -> Outcome {
        match self.editor.delete_selection() {
            Ok(Some(_)) => Outcome::Changed,
            _ => Outcome::Redraw,
        }
    }

    pub fn undo(&mut self) -> Outcome {
        if self.editor.undo().is_some() {
            Outcome::Changed
        } else {
            Outcome::Redraw
        }
    }

    pub fn redo(&mut self) -> Outcome {
        if self.editor.redo().is_some() {
            Outcome::Changed
        } else {
            Outcome::Redraw
        }
    }

    /// The drawing as one-line JSON for the note payload.
    pub fn to_json(&self) -> Option<String> {
        self.editor.scene.to_json().ok()
    }

    // ---- style panel ------------------------------------------------------

    /// What the style panel shows: the shared style of the selection, or the
    /// style new elements will get when nothing is selected.
    pub fn panel_style(&self) -> StylePatch {
        if self.editor.selection.is_empty() {
            self.editor.default_style.clone()
        } else {
            self.editor.selection_style()
        }
    }

    /// Apply one style choice: to the selection (one undo step) and, as in
    /// Excalidraw, to the style of elements created next.
    pub fn apply_style(&mut self, patch: &StylePatch) -> Outcome {
        merge_patch(&mut self.editor.default_style, patch);
        if self.editor.selection.is_empty() {
            return Outcome::Redraw;
        }
        let r = self.editor.set_style(patch);
        self.editor.end_gesture();
        match r {
            Ok(Some(_)) => Outcome::Changed,
            _ => Outcome::Redraw,
        }
    }

    // ---- clipboard ---------------------------------------------------------

    /// Excalidraw clipboard JSON of the selection.
    pub fn copy(&self) -> Option<String> {
        self.editor.copy_selection()
    }

    /// Copy then delete the selection.
    pub fn cut(&mut self) -> (Option<String>, Outcome) {
        match self.editor.cut_selection() {
            Ok(Some(json)) => (Some(json), Outcome::Changed),
            _ => (None, Outcome::Redraw),
        }
    }

    /// Paste clipboard JSON centred at a view point, or offset when `None`.
    /// Text that is not a drawing is pasted as a text element.
    pub fn paste(&mut self, text: &str, at_view: Option<P>) -> Outcome {
        let at = at_view.map(|v| self.cam.to_scene(v));
        self.tool = Tool::Select;
        let ok = match self.editor.paste(text, at) {
            Ok(ids) => !ids.is_empty(),
            Err(_) => {
                // Plain text: drop it as a text element where the pointer is.
                let t = text.trim();
                let p = at.unwrap_or([self.cam.x + 40.0, self.cam.y + 40.0]);
                !t.is_empty() && self.editor.create_text(p[0], p[1], t).is_ok()
            }
        };
        self.editor.end_gesture();
        if ok {
            Outcome::Changed
        } else {
            Outcome::Redraw
        }
    }

    pub fn duplicate(&mut self) -> Outcome {
        let r = self.editor.duplicate_selection();
        self.editor.end_gesture();
        match r {
            Ok(ids) if !ids.is_empty() => Outcome::Changed,
            _ => Outcome::Redraw,
        }
    }

    /// Finish a drag whose pointer-up never arrived (released outside the
    /// window). Returns `Changed` if the unfinished drag modified the scene.
    pub fn finish_dangling_drag(&mut self) -> Outcome {
        if self.drag == Drag::None {
            return Outcome::Redraw;
        }
        let last = self.down_at.unwrap_or([0.0, 0.0]);
        // A far point so it never counts as a click.
        self.pointer_up([last[0] + 1e6, last[1] + 1e6])
    }
}

/// Overlay the `Some` fields of `patch` onto `into`.
fn merge_patch(into: &mut StylePatch, patch: &StylePatch) {
    macro_rules! take {
        ($($f:ident),*) => {$( if patch.$f.is_some() { into.$f = patch.$f.clone(); } )*};
    }
    take!(
        stroke_color,
        background_color,
        fill_style,
        stroke_width,
        stroke_style,
        opacity,
        roundness,
        font_size,
        text_align
    );
}

/// Middle of an arrow or line, along its points.
fn linear_middle(e: &glyphdex_draw::schema::Element) -> Option<P> {
    let pts = e.points.as_ref()?;
    let n = pts.len();
    if n == 0 {
        return None;
    }
    let (a, b) = (pts[(n - 1) / 2], pts[n / 2]);
    Some([e.x + (a[0] + b[0]) / 2.0, e.y + (a[1] + b[1]) / 2.0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_draw::schema;
    use std::prelude::v1::test;

    const DEMO: &str = include_str!("../assets/demo-note.md");

    fn demo_ctl() -> CanvasCtl {
        let v = crate::canvas_payload::read_payload(DEMO, "arch").expect("demo drawing");
        CanvasCtl::new(schema::parse(&v.to_string()).expect("drawing"))
    }

    fn el<'a>(c: &'a CanvasCtl, id: &str) -> &'a schema::Element {
        c.editor.scene.get(id).expect("element")
    }

    #[test]
    fn camera_round_trips_and_zooms_about_the_pointer() {
        let mut cam = Camera {
            x: 10.0,
            y: 20.0,
            zoom: 2.0,
        };
        let v = [50.0, 30.0];
        assert_eq!(cam.to_view(cam.to_scene(v)), v);
        let before = cam.to_scene(v);
        cam.zoom_at(v, 1.5);
        let after = cam.to_scene(v);
        assert!((before[0] - after[0]).abs() < 1e-9 && (before[1] - after[1]).abs() < 1e-9);
        cam.zoom_at(v, 1e9);
        assert_eq!(cam.zoom, MAX_ZOOM);
    }

    #[test]
    fn drag_a_box_moves_it_and_its_label_and_undo_restores() {
        let mut c = demo_ctl();
        let (x0, lx0) = (el(&c, "g").x, el(&c, "tg").x);
        // Gateway box spans x 280..440, y 40..120 at zoom 1.
        assert_eq!(c.pointer_down([300.0, 50.0], false, 1), Outcome::Redraw);
        assert_eq!(c.editor.selection, vec!["g".to_string()]);
        assert_eq!(c.pointer_move([330.0, 70.0], false), Outcome::Redraw);
        assert_eq!(c.pointer_up([330.0, 70.0]), Outcome::Changed);
        assert_eq!(el(&c, "g").x, x0 + 30.0);
        assert_eq!(el(&c, "tg").x, lx0 + 30.0, "the label moves with its box");
        assert_eq!(c.undo(), Outcome::Changed);
        assert_eq!(el(&c, "g").x, x0, "one drag is one undo step");
    }

    #[test]
    fn resize_by_the_corner_handle() {
        let mut c = demo_ctl();
        c.pointer_down([300.0, 50.0], false, 1);
        c.pointer_up([300.0, 50.0]);
        let w0 = el(&c, "g").width;
        // SE handle of g at (440, 120).
        c.pointer_down([440.0, 120.0], false, 1);
        assert!(
            matches!(
                c.drag,
                Drag::Resize {
                    handle: Handle::SE,
                    ..
                }
            ),
            "{:?}",
            c.drag
        );
        c.pointer_move([480.0, 140.0], false);
        c.pointer_up([480.0, 140.0]);
        assert_eq!(el(&c, "g").width, w0 + 40.0);
    }

    #[test]
    fn create_a_rectangle_by_dragging_then_back_to_select() {
        let mut c = demo_ctl();
        let n0 = c.editor.scene.live().count();
        c.tool = Tool::Rectangle;
        c.pointer_down([0.0, 300.0], false, 1);
        c.pointer_move([100.0, 360.0], false);
        assert_eq!(c.pointer_up([100.0, 360.0]), Outcome::Changed);
        assert_eq!(c.editor.scene.live().count(), n0 + 1);
        let id = c.editor.selection[0].clone();
        let r = el(&c, &id);
        assert_eq!(
            (r.kind.as_str(), r.x, r.y, r.width, r.height),
            ("rectangle", 0.0, 300.0, 100.0, 60.0)
        );
        assert_eq!(c.tool, Tool::Select);
    }

    #[test]
    fn a_new_arrow_between_two_boxes_binds_both_ends() {
        let mut c = demo_ctl();
        c.tool = Tool::Arrow;
        // Ends just inside the edges of Client (x 0..160) and Service A
        // (x 560..720). Binding snaps near an outline, as in Excalidraw 0.17;
        // ends deep inside a shape do not bind (inside-binding is deferred).
        c.pointer_down([157.0, 80.0], false, 1);
        c.pointer_move([563.0, 35.0], false);
        assert_eq!(c.pointer_up([563.0, 35.0]), Outcome::Changed);
        let id = c.editor.selection[0].clone();
        let a = el(&c, &id);
        assert_eq!(
            a.start_binding.as_ref().map(|b| b.element_id.as_str()),
            Some("c")
        );
        assert_eq!(
            a.end_binding.as_ref().map(|b| b.element_id.as_str()),
            Some("sa")
        );
    }

    #[test]
    fn marquee_selects_the_boxes_inside() {
        let mut c = demo_ctl();
        c.pointer_down([540.0, -20.0], false, 1);
        c.pointer_move([760.0, 200.0], false);
        c.pointer_up([760.0, 200.0]);
        let mut sel = c.editor.selection.clone();
        sel.sort();
        assert!(
            sel.contains(&"sa".to_string()) && sel.contains(&"sb".to_string()),
            "{sel:?}"
        );
    }

    #[test]
    fn double_click_edits_the_label_and_commit_changes_it() {
        let mut c = demo_ctl();
        let out = c.pointer_down([300.0, 50.0], false, 2);
        let Outcome::EditText { target, current } = out else {
            panic!("expected a text prompt, got {out:?}");
        };
        assert_eq!(target, TextTarget::Element("tg".into()));
        assert_eq!(current, "Gateway");
        assert_eq!(c.commit_text(&target, "API Gateway"), Outcome::Changed);
        assert_eq!(el(&c, "tg").text.as_deref(), Some("API Gateway"));
    }

    #[test]
    fn text_tool_creates_free_text_and_empty_text_is_ignored() {
        let mut c = demo_ctl();
        let n0 = c.editor.scene.live().count();
        c.tool = Tool::Text;
        let Outcome::EditText { target, .. } = c.pointer_down([0.0, 400.0], false, 1) else {
            panic!("text prompt expected");
        };
        assert_eq!(c.commit_text(&target, "   "), Outcome::Redraw);
        assert_eq!(c.editor.scene.live().count(), n0);
        assert_eq!(c.commit_text(&target, "A note"), Outcome::Changed);
        assert_eq!(c.editor.scene.live().count(), n0 + 1);
    }

    #[test]
    fn delete_and_redo_and_json_reparses() {
        let mut c = demo_ctl();
        c.pointer_down([300.0, 50.0], false, 1);
        c.pointer_up([300.0, 50.0]);
        assert_eq!(c.delete_selection(), Outcome::Changed);
        assert!(el(&c, "g").is_deleted);
        c.undo();
        assert!(!el(&c, "g").is_deleted);
        assert_eq!(c.redo(), Outcome::Changed);
        let json = c.to_json().expect("json");
        assert!(!json.contains('\n'));
        assert!(schema::parse(&json).is_ok());
    }

    fn select_gateway(c: &mut CanvasCtl) {
        c.pointer_down([300.0, 50.0], false, 1);
        c.pointer_up([300.0, 50.0]);
        assert_eq!(c.editor.selection, vec!["g".to_string()]);
    }

    #[test]
    fn style_applies_to_the_selection_and_to_new_shapes() {
        use glyphdex_draw::edit::{StrokeStyle, StylePatch};
        let mut c = demo_ctl();
        select_gateway(&mut c);
        let red = StylePatch {
            stroke_color: Some("#e03131".into()),
            ..Default::default()
        };
        assert_eq!(c.apply_style(&red), Outcome::Changed);
        assert_eq!(el(&c, "g").stroke_color.as_deref(), Some("#e03131"));
        assert_eq!(c.panel_style().stroke_color.as_deref(), Some("#e03131"));
        let dashed = StylePatch {
            stroke_style: Some(StrokeStyle::Dashed),
            ..Default::default()
        };
        let before = el(&c, "g").stroke_style.clone();
        c.apply_style(&dashed);
        assert_eq!(el(&c, "g").stroke_style.as_deref(), Some("dashed"));
        c.undo();
        assert_eq!(
            el(&c, "g").stroke_style,
            before,
            "undo restores the previous stroke style"
        );
        assert_eq!(
            el(&c, "g").stroke_color.as_deref(),
            Some("#e03131"),
            "one undo per choice"
        );

        // With nothing selected the choice becomes the style of new shapes.
        c.editor.clear_selection();
        assert_eq!(c.apply_style(&red), Outcome::Redraw);
        c.tool = Tool::Rectangle;
        c.pointer_down([0.0, 300.0], false, 1);
        c.pointer_move([80.0, 340.0], false);
        c.pointer_up([80.0, 340.0]);
        let id = c.editor.selection[0].clone();
        assert_eq!(el(&c, &id).stroke_color.as_deref(), Some("#e03131"));
    }

    #[test]
    fn copy_paste_brings_the_label_along_in_one_undo_step() {
        let mut c = demo_ctl();
        select_gateway(&mut c);
        let n0 = c.editor.scene.live().count();
        let json = c.copy().expect("something to copy");
        assert!(json.contains("excalidraw/clipboard"));
        assert_eq!(c.paste(&json, Some([360.0, 400.0])), Outcome::Changed);
        assert_eq!(c.editor.scene.live().count(), n0 + 2, "box and its label");
        let pasted = c.editor.selection.clone();
        assert!(!pasted.contains(&"g".to_string()), "fresh ids");
        c.undo();
        assert_eq!(c.editor.scene.live().count(), n0, "paste is one undo step");
    }

    #[test]
    fn cut_then_paste_and_duplicate() {
        let mut c = demo_ctl();
        select_gateway(&mut c);
        let n0 = c.editor.scene.live().count();
        let (json, out) = c.cut();
        assert_eq!(out, Outcome::Changed);
        assert_eq!(c.editor.scene.live().count(), n0 - 2);
        c.paste(&json.expect("cut json"), None);
        assert_eq!(c.editor.scene.live().count(), n0);
        assert_eq!(c.duplicate(), Outcome::Changed);
        assert_eq!(c.editor.scene.live().count(), n0 + 2);
    }

    #[test]
    fn pasting_plain_text_makes_a_text_element() {
        let mut c = demo_ctl();
        let n0 = c.editor.scene.live().count();
        assert_eq!(
            c.paste("hello world", Some([10.0, 500.0])),
            Outcome::Changed
        );
        assert_eq!(c.editor.scene.live().count(), n0 + 1);
        assert_eq!(c.paste("   ", None), Outcome::Redraw);
    }

    #[test]
    fn a_drag_released_outside_the_window_is_still_persisted() {
        let mut c = demo_ctl();
        c.pointer_down([300.0, 50.0], false, 1);
        assert_eq!(
            c.pointer_move([340.0, 50.0], false),
            Outcome::Redraw,
            "no save mid-drag"
        );
        // The pointer-up never arrives.
        assert_eq!(c.finish_dangling_drag(), Outcome::Changed);
        assert_eq!(c.drag, Drag::None);
        assert_eq!(
            c.finish_dangling_drag(),
            Outcome::Redraw,
            "nothing left to finish"
        );
    }

    #[test]
    fn fit_contains_the_bounds() {
        let cam = Camera::fit([0.0, 0.0, 720.0, 170.0], 1000.0, 600.0);
        let a = cam.to_view([0.0, 0.0]);
        let b = cam.to_view([720.0, 170.0]);
        assert!(
            a[0] >= 39.0 && b[0] <= 961.0 && a[1] >= 0.0 && b[1] <= 600.0,
            "{a:?} {b:?}"
        );
    }

    // ---- live text -------------------------------------------------------

    const LONG: &str = "a long label that has to wrap over several lines";

    /// A 100 x 40 box with an arrow bound to its bottom edge, from below.
    fn box_with_arrow() -> (CanvasCtl, String, String) {
        let mut c = CanvasCtl::new(Drawing::default());
        let r = c
            .editor
            .create_shape("rectangle", 100.0, 100.0, 100.0, 40.0);
        let r = r.unwrap();
        let a = c
            .editor
            .create_linear("arrow", [150.0, 300.0], [150.0, 137.0]);
        let a = a.unwrap();
        assert!(el(&c, &a).end_binding.is_some(), "arrow bound to the box");
        (c, r, a)
    }

    fn end_y(c: &CanvasCtl, arrow: &str) -> f64 {
        let a = el(c, arrow);
        a.y + a.points.as_ref().unwrap().last().unwrap()[1]
    }

    #[test]
    fn typing_wraps_the_label_grows_the_box_and_arrows_follow() {
        let (mut c, r, a) = box_with_arrow();
        let (h0, y0) = (el(&c, &r).height, end_y(&c, &a));
        let target = TextTarget::NewLabel(r.clone());
        c.preview_text(&target, "hi");
        assert_eq!(el(&c, &r).height, h0, "a short label fits: no growth");
        c.preview_text(&target, LONG);
        let (b, l) = (el(&c, &r), el(&c, PREVIEW_ID));
        assert!(b.height > h0 && b.width == 100.0, "grows in height only");
        assert!(l.text.as_deref().unwrap().contains('\n'), "wrapped");
        assert!(l.width <= 100.0 - 10.0 && l.height + 10.0 <= b.height);
        assert!(end_y(&c, &a) > y0, "the bound arrow follows the box");
        // Typing less again never shrinks below the original size.
        c.preview_text(&target, "x");
        assert_eq!(el(&c, &r).height, h0);
    }

    #[test]
    fn typing_then_committing_is_one_undo_step() {
        let (mut c, r, a) = box_with_arrow();
        let before = (el(&c, &r).clone(), el(&c, &a).clone());
        let target = TextTarget::NewLabel(r.clone());
        for n in 1..=LONG.len() {
            c.preview_text(&target, &LONG[..n]);
        }
        let shown = (el(&c, &r).clone(), el(&c, PREVIEW_ID).clone());
        assert_eq!(c.commit_text(&target, LONG), Outcome::Changed);
        // Nothing jumps on commit: the label is the one that was previewed.
        let label = c.editor.scene.live().find(|e| e.kind == "text").unwrap();
        assert_eq!(
            (label.x, label.y, label.width, label.height),
            (shown.1.x, shown.1.y, shown.1.width, shown.1.height)
        );
        assert_eq!(label.text, shown.1.text);
        assert_eq!(el(&c, &r).height, shown.0.height);
        assert!(c.editor.scene.get(PREVIEW_ID).is_none());
        assert_eq!(c.undo(), Outcome::Changed);
        assert_eq!(*el(&c, &r), before.0, "one undo removes label and growth");
        assert_eq!(*el(&c, &a), before.1);
        assert!(c.editor.scene.live().all(|e| e.kind != "text"));
    }

    #[test]
    fn editing_an_existing_label_keeps_the_text_as_typed_and_escape_restores() {
        let mut c = demo_ctl();
        let (g, tg) = (el(&c, "g").clone(), el(&c, "tg").clone());
        let target = TextTarget::Element("tg".into());
        c.preview_text(&target, LONG);
        assert!(el(&c, "g").height > g.height);
        c.cancel_text();
        assert_eq!((el(&c, "g"), el(&c, "tg")), (&g, &tg));
        // Reopening a wrapped label edits what was typed, not the line breaks.
        c.preview_text(&target, LONG);
        c.commit_text(&target, LONG);
        let Outcome::EditText { current, .. } = c.text_target_for("g") else {
            panic!("text prompt expected");
        };
        assert_eq!(current, LONG);
    }

    #[test]
    fn free_text_resizes_while_typing_and_a_new_one_is_a_preview() {
        let mut c = CanvasCtl::new(Drawing::default());
        let t = c.editor.create_text(10.0, 10.0, "hi").unwrap();
        let w0 = el(&c, &t).width;
        let target = TextTarget::Element(t.clone());
        c.preview_text(&target, "hello world");
        assert!(el(&c, &t).width > w0);
        assert_eq!(el(&c, &t).x, 10.0);
        c.cancel_text();
        assert_eq!(el(&c, &t).width, w0);

        let n = c.editor.scene.live().count();
        let new = TextTarget::NewText([50.0, 60.0]);
        c.preview_text(&new, "abc");
        assert_eq!(c.editor.scene.live().count(), n + 1);
        c.preview_text(&new, "  ");
        assert_eq!(c.editor.scene.live().count(), n, "blank shows nothing");
        c.preview_text(&new, "abc");
        c.commit_text(&new, "abc");
        assert_eq!(c.editor.scene.live().count(), n + 1);
        assert!(c.editor.scene.get(PREVIEW_ID).is_none());
    }

    #[test]
    fn the_caret_follows_the_painters_layout() {
        let mut c = CanvasCtl::new(Drawing::default());
        let anchor = EditBox {
            rect: [50.0, 60.0, 170.0, 85.0],
            font_size: 20.0,
            centered: false,
        };
        let new = TextTarget::NewText([50.0, 60.0]);
        let empty = c.caret(&new, &anchor, "", 0, 0..0);
        assert_eq!((empty.x, empty.y, empty.h), (50.0, 60.0, 25.0));
        c.preview_text(&new, "abc");
        let e = el(&c, PREVIEW_ID).clone();
        let style = crate::canvas::fonts::text_style(&e);
        let end = c.caret(&new, &anchor, "abc", 3, 3..3);
        assert_eq!((end.x, end.y, end.h), (e.x + e.width, e.y, style.line_h));
        assert!(end.selection.is_empty());
        let all = c.caret(&new, &anchor, "abc", 3, 0..3);
        assert_eq!(
            all.selection,
            vec![[e.x, e.y, e.x + e.width, e.y + style.line_h]]
        );
        // At zoom 2 the caret is twice as tall on screen: same style source.
        let cam = Camera {
            zoom: 2.0,
            ..Camera::default()
        };
        let h_px = cam.to_view([0.0, end.h])[1] - cam.to_view([0.0, 0.0])[1];
        assert_eq!(
            h_px,
            2.0 * style.font_size * glyphdex_draw::edit::new::LINE_HEIGHT
        );
    }

    #[test]
    fn the_cursor_is_found_in_wrapped_text() {
        // "aa bb cc" wrapped as "aa\nbb cc": the break replaced a space.
        assert_eq!(locate("aa bb cc", "aa\nbb cc", 1), (0, 1));
        assert_eq!(
            locate("aa bb cc", "aa\nbb cc", 2),
            (0, 2),
            "before the break"
        );
        assert_eq!(locate("aa bb cc", "aa\nbb cc", 3), (1, 0), "after it");
        assert_eq!(locate("aa bb cc", "aa\nbb cc", 8), (1, 5));
        assert_eq!(locate("a\nb", "a\nb", 3), (1, 1), "an explicit newline");
        assert_eq!(locate("", "", 0), (0, 0));
    }
}
