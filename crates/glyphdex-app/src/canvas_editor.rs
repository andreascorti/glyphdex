//! The canvas editor view: a full-pane editor for one drawing of a note.
//!
//! Input (pointer, scroll, keys) goes to the UI-free [`CanvasCtl`]; this view
//! only paints and translates events. Every change emits
//! [`CanvasEvent::Changed`] with the drawing JSON; the workspace writes it into
//! the note (frontmatter payload) and autosaves. A drag emits it once, on
//! release, never per pointer move.
//!
//! Text is edited in place: an input is laid over the element (shape label,
//! arrow label or free text); Enter or a click elsewhere commits, Escape
//! cancels. What is typed is drawn by the painter itself, in the drawing: the
//! same font, size, colour, alignment and wrapping as the committed text, with
//! a caret on top. A label grows its shape on every keystroke (arrows bound to
//! it follow) and free text resizes, all as a preview that is not saved and
//! not in the undo history; commit records the edit as one undo step. The
//! input that receives the keys is invisible. Enter always commits (there is no
//! newline key; long labels wrap at the shape width), and the caret moves with
//! the keyboard, not by clicking in the text.
//!
//! Mouse: drag to draw with a shape tool, click to select, drag to move,
//! handles to resize, drag an arrow end onto a shape to bind it, drag on empty
//! space for a marquee, double-click to edit text or a label.
//! Scroll pans, Cmd or Ctrl + scroll zooms. Keys: V R O D A L T pick tools,
//! Delete removes, Cmd+Z / Cmd+Shift+Z undo and redo, Esc deselects.

use std::{cell::Cell, rc::Rc};

use glyphdex_draw::{
    edit::{Roundness, StrokeStyle, StylePatch},
    schema::Drawing,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::*,
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    canvas::{Mapper, paint_mapped_except},
    canvas_tool::{Camera, CanvasCtl, Caret, Drag, EditBox, Outcome, TextTarget, Tool},
};

/// Which colour a custom pick changes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ColorTarget {
    Stroke,
    Background,
}

pub enum CanvasEvent {
    /// The drawing changed; the payload is its one-line JSON.
    Changed(String),
    /// The user is done editing.
    Done,
    /// The user threw a new drawing away: it must not stay in the note.
    Discard,
}

impl EventEmitter<CanvasEvent> for CanvasEditor {}

pub struct CanvasEditor {
    pub ctl: CanvasCtl,
    /// Canvas element bounds from the last paint, to map window points.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    text_input: Entity<InputState>,
    text_target: Option<TextTarget>,
    /// Where the edit started, for the caret while there is no text yet.
    text_anchor: Option<EditBox>,
    /// The next editor opens with a character the user just typed.
    typed_first: bool,
    stroke_picker: Entity<ColorPickerState>,
    fill_picker: Entity<ColorPickerState>,
    /// A custom colour picked but not yet applied: it lands as one undo step
    /// when the picker closes, not once per slider movement.
    pending_color: Option<(ColorTarget, String)>,
    fitted: bool,
    /// Last pointer position over the canvas (view space), for paste.
    last_pointer: Option<[f64; 2]>,
    /// A drawing just created: the toolbar offers Discard.
    discardable: bool,
    _subscriptions: Vec<Subscription>,
}

const ACCENT: u32 = 0x1677c9;

/// Shown at the bottom-left while a single element is selected.
const HINT: &str = "Double-click a shape or press Enter to write in it";

impl CanvasEditor {
    pub fn new(drawing: Drawing, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text_input = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe_in(
            &text_input,
            window,
            |this: &mut CanvasEditor, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::PressEnter { .. } => this.commit_text(window, cx),
                    // Typing updates the drawing live.
                    InputEvent::Change => this.preview_text(cx),
                    _ => {}
                }
            },
        );
        let mut ctl = CanvasCtl::new(drawing);
        ctl.editor.measure = crate::canvas::fonts::measurer(cx);
        let stroke_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let fill_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let mut subs = vec![sub];
        for (picker, target) in [
            (&stroke_picker, ColorTarget::Stroke),
            (&fill_picker, ColorTarget::Background),
        ] {
            subs.push(cx.subscribe_in(
                picker,
                window,
                move |this: &mut CanvasEditor, picker, event: &ColorPickerEvent, window, cx| {
                    let ColorPickerEvent::Change(Some(c)) = event else {
                        return;
                    };
                    let open = picker.read(cx).is_open();
                    this.color_picked(target, hsla_to_hex(*c), open, window, cx);
                },
            ));
            subs.push(cx.observe_in(picker, window, |this, picker, window, cx| {
                if !picker.read(cx).is_open() {
                    this.commit_color(window, cx);
                }
            }));
        }
        Self {
            stroke_picker,
            fill_picker,
            pending_color: None,
            discardable: false,
            ctl,
            bounds: Rc::new(Cell::new(Bounds::default())),
            focus: cx.focus_handle(),
            text_input,
            text_target: None,
            text_anchor: None,
            typed_first: false,
            fitted: false,
            last_pointer: None,
            _subscriptions: subs,
        }
    }

    /// Canvas bounds recorded by the last paint (tests drive real pointer
    /// events through them).
    #[cfg(test)]
    pub fn canvas_bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn view_pt(&self, p: Point<Pixels>) -> [f64; 2] {
        let b = self.bounds.get();
        [
            f64::from(f32::from(p.x - b.origin.x)),
            f64::from(f32::from(p.y - b.origin.y)),
        ]
    }

    /// React to a controller outcome.
    pub fn apply(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Redraw => {}
            Outcome::Changed => self.emit_changed(cx),
            Outcome::EditText { target, current } => {
                // Existing text is selected so typing replaces it; a first
                // typed character stays and the caret goes after it.
                let select = !current.is_empty() && !self.typed_first;
                self.typed_first = false;
                self.text_anchor = self.ctl.edit_box(&target);
                self.text_target = Some(target);
                self.text_input.update(cx, |s, cx| {
                    s.set_value(current, window, cx);
                    if select {
                        s.select_all(window, cx);
                    }
                });
                self.preview_text(cx);
                // Focus after the press has been dispatched: the canvas area
                // takes the focus back on mouse-down (its own focus handle),
                // which would leave the editor deaf to typing.
                let h = self.text_input.read(cx).focus_handle(cx);
                window.defer(cx, move |window, cx| window.focus(&h, cx));
            }
        }
        cx.notify();
    }

    pub fn emit_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(json) = self.ctl.to_json() {
            cx.emit(CanvasEvent::Changed(json));
        }
    }

    /// Show the text typed so far in the drawing.
    fn preview_text(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = &self.text_target {
            let text = self.text_input.read(cx).value();
            self.ctl.preview_text(target, &text);
        }
        cx.notify();
    }

    fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.text_target.take() else {
            return;
        };
        self.text_anchor = None;
        let text = self.text_input.read(cx).value().to_string();
        let out = self.ctl.commit_text(&target, &text);
        self.focus(window, cx);
        self.apply(out, window, cx);
    }

    /// The picker reported a colour. While it is open (slider drags) the
    /// colour is only remembered; a palette click closes it in the same step
    /// and applies at once.
    fn color_picked(
        &mut self,
        target: ColorTarget,
        hex: String,
        picker_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_color = Some((target, hex));
        if !picker_open {
            self.commit_color(window, cx);
        }
    }

    /// Apply the custom colour picked so far (one undo step).
    fn commit_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((target, hex)) = self.pending_color.take() else {
            return;
        };
        let patch = match target {
            ColorTarget::Stroke => StylePatch {
                stroke_color: Some(hex),
                ..Default::default()
            },
            ColorTarget::Background => StylePatch {
                background_color: Some(hex),
                ..Default::default()
            },
        };
        self.style(patch, window, cx);
        self.focus(window, cx);
    }

    fn cancel_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_target = None;
        self.ctl.cancel_text();
        self.focus(window, cx);
        cx.notify();
    }

    /// Commit a text edit in progress before another action runs.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_color(window, cx);
        if self.text_target.is_some() {
            self.commit_text(window, cx);
        }
    }

    /// Finish a drag whose pointer-up never arrived (released outside the
    /// window), persisting it if it changed the scene.
    fn finish_dangling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let o = self.ctl.finish_dangling_drag();
        if o == Outcome::Changed {
            self.apply(o, window, cx);
        }
    }

    /// Offer Discard in the toolbar (a drawing that was just created).
    pub fn set_discardable(&mut self, on: bool, cx: &mut Context<Self>) {
        self.discardable = on;
        cx.notify();
    }

    /// Leave without keeping the drawing.
    fn discard(&mut self, cx: &mut Context<Self>) {
        cx.emit(CanvasEvent::Discard);
    }

    /// Commit everything and leave the editor.
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(window, cx);
        self.finish_dangling(window, cx);
        // Always hand over the final drawing: a no-op downstream when unchanged.
        self.emit_changed(cx);
        cx.emit(CanvasEvent::Done);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(json) = self.ctl.copy() {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
        }
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (json, out) = self.ctl.cut();
        if let Some(json) = json {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
        }
        self.apply(out, window, cx);
    }

    /// Paste at the pointer when it is over the canvas, else offset.
    pub fn paste_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let (w, h) = (
            f64::from(f32::from(b.size.width)),
            f64::from(f32::from(b.size.height)),
        );
        let at = self
            .last_pointer
            .filter(|p| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w && p[1] <= h);
        let out = self.ctl.paste(text, at);
        self.apply(out, window, cx);
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        self.paste_text(&text, window, cx);
    }

    pub fn style(&mut self, patch: StylePatch, window: &mut Window, cx: &mut Context<Self>) {
        let out = self.ctl.apply_style(&patch);
        self.apply(out, window, cx);
    }

    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.ctl.tool = tool;
        self.ctl.editor.clear_selection();
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f64, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let center = [
            f64::from(f32::from(b.size.width)) / 2.0,
            f64::from(f32::from(b.size.height)) / 2.0,
        ];
        self.ctl.cam.zoom_at(center, factor);
        cx.notify();
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let (w, h) = (
            f64::from(f32::from(b.size.width)),
            f64::from(f32::from(b.size.height)),
        );
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.ctl.cam = match self.ctl.scene_bounds() {
            Some(sb) => Camera::fit(sb, w, h),
            None => Camera::default(),
        };
        self.fitted = true;
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = ev.keystroke.key.as_str();
        if self.text_target.is_some() {
            // Typing goes to the in-place input; only Escape is ours.
            if k == "escape" {
                self.cancel_text(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let m = ev.keystroke.modifiers;
        let cmd = m.platform || m.control;
        if !cmd && !m.alt {
            let typed = ev
                .keystroke
                .key_char
                .as_deref()
                .filter(|c| c.chars().all(|ch| !ch.is_control()));
            let start = if k == "enter" {
                self.ctl.edit_selected()
            } else {
                typed.and_then(|c| self.ctl.type_into_fresh_shape(c))
            };
            if let Some(out) = start {
                self.typed_first = k != "enter";
                cx.stop_propagation();
                self.apply(out, window, cx);
                return;
            }
        }
        let out = match (k, cmd, m.shift) {
            ("z", true, false) => self.ctl.undo(),
            ("z", true, true) | ("y", true, _) => self.ctl.redo(),
            ("a", true, _) => {
                self.ctl.editor.select_all();
                Outcome::Redraw
            }
            ("c", true, false) => {
                self.copy(cx);
                Outcome::Redraw
            }
            ("x", true, false) => {
                cx.stop_propagation();
                self.cut(window, cx);
                return;
            }
            ("v", true, false) => {
                cx.stop_propagation();
                self.paste(window, cx);
                return;
            }
            ("d", true, false) => self.ctl.duplicate(),
            ("backspace" | "delete", false, _) => self.ctl.delete_selection(),
            ("escape", _, _) => {
                self.ctl.editor.clear_selection();
                self.ctl.tool = Tool::Select;
                Outcome::Redraw
            }
            (key, false, false) => match Tool::from_key(key) {
                Some(t) => {
                    self.set_tool(t, cx);
                    Outcome::Redraw
                }
                None => return,
            },
            _ => return,
        };
        cx.stop_propagation();
        self.apply(out, window, cx);
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border);
        for t in Tool::ALL {
            bar = bar.child(
                Button::new(SharedString::from(format!("tool-{}", t.key())))
                    .icon(Icon::new(t.icon()))
                    .tooltip(t.tooltip())
                    .small()
                    .when(self.ctl.tool == t, |b| b.primary())
                    .when(self.ctl.tool != t, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settle(window, cx);
                        this.set_tool(t, cx);
                        this.focus(window, cx);
                    })),
            );
        }
        let can_undo = self.ctl.editor.history.can_undo();
        let can_redo = self.ctl.editor.history.can_redo();
        let has_sel = !self.ctl.editor.selection.is_empty();
        bar.child(div().w(px(12.0)))
            .child(
                Button::new("undo")
                    .icon(Icon::new(IconName::Undo2))
                    .tooltip("Undo (Cmd+Z)")
                    .ghost()
                    .small()
                    .disabled(!can_undo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settle(window, cx);
                        let o = this.ctl.undo();
                        this.apply(o, window, cx);
                    })),
            )
            .child(
                Button::new("redo")
                    .icon(Icon::new(IconName::Redo2))
                    .tooltip("Redo (Cmd+Shift+Z)")
                    .ghost()
                    .small()
                    .disabled(!can_redo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settle(window, cx);
                        let o = this.ctl.redo();
                        this.apply(o, window, cx);
                    })),
            )
            .child(
                Button::new("delete")
                    .icon(Icon::new(IconName::Trash))
                    .tooltip("Delete (Backspace)")
                    .ghost()
                    .small()
                    .disabled(!has_sel)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settle(window, cx);
                        let o = this.ctl.delete_selection();
                        this.apply(o, window, cx);
                    })),
            )
            .child(
                Button::new("copy")
                    .icon(Icon::new(IconName::Copy))
                    .tooltip("Copy (Cmd+C)")
                    .ghost()
                    .small()
                    .disabled(!has_sel)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settle(window, cx);
                        this.copy(cx);
                    })),
            )
            .child(
                Button::new("paste")
                    .icon(Icon::new(IconName::ClipboardPaste))
                    .tooltip("Paste (Cmd+V)")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.settle(window, cx);
                        this.paste(window, cx);
                    })),
            )
            .child(div().w(px(12.0)))
            .child(
                Button::new("zoom-out")
                    .icon(Icon::new(IconName::ZoomOut))
                    .tooltip("Zoom out")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / 1.25, cx))),
            )
            .child(
                div()
                    .w(px(52.0))
                    .text_center()
                    .text_sm()
                    .child(format!("{:.0}%", self.ctl.cam.zoom * 100.0)),
            )
            .child(
                Button::new("zoom-in")
                    .icon(Icon::new(IconName::ZoomIn))
                    .tooltip("Zoom in")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.25, cx))),
            )
            .child(
                Button::new("fit")
                    .icon(Icon::new(IconName::Maximize))
                    .tooltip("Fit to view")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
            .child(div().flex_1())
            .when(self.discardable, |d| {
                d.child(
                    Button::new("discard")
                        .icon(Icon::new(IconName::Trash))
                        .label("Discard")
                        .tooltip("Throw this drawing away")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                )
            })
            .child(
                Button::new("done")
                    .label("Done")
                    .primary()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
            )
    }

    /// Discoverability: how to write in the selected shape.
    fn render_hint(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.text_target.is_some() || self.ctl.single_selected().is_none() {
            return None;
        }
        Some(
            div()
                .id("canvas-hint")
                .absolute()
                .left(px(12.0))
                .bottom(px(10.0))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(HINT),
        )
    }

    /// The input that receives the keys while text is edited. It is invisible:
    /// the text, its wrapping and the caret are drawn by the canvas (see the
    /// module docs). It sits where the text starts so the input method's
    /// candidate window opens next to it.
    fn render_inline_editor(&self) -> Option<impl IntoElement> {
        let anchor = self.text_anchor.as_ref()?;
        let z = self.ctl.cam.zoom;
        let [x, y] = self.ctl.cam.to_view([anchor.rect[0], anchor.rect[1]]);
        let font = (anchor.font_size * z) as f32;
        Some(
            div()
                .id("inline-text-editor")
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(px(font * 8.0))
                .h(px(font * 1.25))
                .opacity(0.0)
                // A press on the text must not commit it (the canvas commits
                // on any other press).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Input::new(&self.text_input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .px_0()
                        .py_0(),
                ),
        )
    }

    /// Caret and selection of the text being typed.
    fn caret(&self, cx: &App) -> Option<Caret> {
        let (target, anchor) = (self.text_target.as_ref()?, self.text_anchor.as_ref()?);
        let input = self.text_input.read(cx);
        Some(self.ctl.caret(
            target,
            anchor,
            &input.value(),
            input.cursor(),
            input.selected_range(),
        ))
    }
}

/// What the paint pass needs, captured at render time.
struct Frame {
    cam: Camera,
    selection_bounds: Vec<[f64; 4]>,
    handles: Vec<[f64; 2]>,
    ends: Option<([f64; 2], [f64; 2])>,
    drag: Drag,
    caret: Option<Caret>,
}

fn stroke_rect(m: &Mapper, b: [f64; 4], color: Hsla, window: &mut Window) {
    let mut pb = PathBuilder::stroke(px(1.5)).dash_array(&[px(5.0), px(4.0)]);
    pb.move_to(m.pt([b[0], b[1]]));
    pb.line_to(m.pt([b[2], b[1]]));
    pb.line_to(m.pt([b[2], b[3]]));
    pb.line_to(m.pt([b[0], b[3]]));
    pb.close();
    if let Ok(p) = pb.build() {
        window.paint_path(p, color);
    }
}

fn paint_overlay(f: &Frame, m: &Mapper, window: &mut Window) {
    let accent: Hsla = rgb(ACCENT).into();
    let pad = 4.0 / f.cam.zoom;
    for b in &f.selection_bounds {
        stroke_rect(
            m,
            [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad],
            accent,
            window,
        );
    }
    let r = 4.0;
    for h in &f.handles {
        let c = m.pt(*h);
        let bounds = Bounds::new(
            point(c.x - px(r), c.y - px(r)),
            size(px(2.0 * r), px(2.0 * r)),
        );
        window.paint_quad(quad(
            bounds,
            px(1.0),
            gpui_kit::white(),
            px(1.5),
            accent,
            BorderStyle::Solid,
        ));
    }
    if let Some((a, b)) = f.ends {
        for p in [a, b] {
            let c = m.pt(p);
            let bounds = Bounds::new(
                point(c.x - px(r + 1.0), c.y - px(r + 1.0)),
                size(px(2.0 * r + 2.0), px(2.0 * r + 2.0)),
            );
            window.paint_quad(quad(
                bounds,
                px(r + 1.0),
                gpui_kit::white(),
                px(1.5),
                accent,
                BorderStyle::Solid,
            ));
        }
    }
    if let Some(c) = &f.caret {
        let mut sel = accent;
        sel.a = 0.25;
        for b in &c.selection {
            let bounds = Bounds::from_corners(m.pt([b[0], b[1]]), m.pt([b[2], b[3]]));
            window.paint_quad(gpui_kit::fill(bounds, sel));
        }
        let bounds = Bounds::from_corners(m.pt([c.x, c.y]), m.pt([c.x, c.y + c.h]));
        let w = px(1.5);
        let bounds = Bounds::new(
            point(bounds.origin.x - w / 2.0, bounds.origin.y),
            size(w, bounds.size.height),
        );
        window.paint_quad(gpui_kit::fill(bounds, accent));
    }
    match &f.drag {
        Drag::Marquee { from, to, .. } => {
            let b = [
                from[0].min(to[0]),
                from[1].min(to[1]),
                from[0].max(to[0]),
                from[1].max(to[1]),
            ];
            let mut fill = accent;
            fill.a = 0.08;
            let tl = m.pt([b[0], b[1]]);
            let br = m.pt([b[2], b[3]]);
            window.paint_quad(gpui_kit::fill(Bounds::from_corners(tl, br), fill));
            stroke_rect(m, b, accent, window);
        }
        Drag::Create { kind, from, to } => match kind {
            Tool::Arrow | Tool::Line => {
                let mut pb = PathBuilder::stroke(px(2.0));
                pb.move_to(m.pt(*from));
                pb.line_to(m.pt(*to));
                if let Ok(p) = pb.build() {
                    window.paint_path(p, accent);
                }
            }
            _ => {
                let b = [
                    from[0].min(to[0]),
                    from[1].min(to[1]),
                    from[0].max(to[0]),
                    from[1].max(to[1]),
                ];
                stroke_rect(m, b, accent, window);
            }
        },
        _ => {}
    }
}

impl Render for CanvasEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if !self.fitted {
            if f32::from(self.bounds.get().size.width) > 0.0 {
                self.fit(cx);
            } else {
                // The first paint records the canvas size; fit on the next frame.
                window.request_animation_frame();
            }
        }

        self.sync_pickers(window, cx);
        let ctl = &self.ctl;
        let frame = Frame {
            cam: ctl.cam,
            selection_bounds: ctl
                .editor
                .selection
                .iter()
                .filter_map(|id| ctl.editor.scene.get(id))
                .map(glyphdex_draw::edit::hit::element_bounds)
                .collect(),
            handles: ctl.handles().into_iter().map(|(_, p)| p).collect(),
            ends: ctl.arrow_ends(),
            drag: ctl.drag.clone(),
            caret: self.caret(cx),
        };
        let bounds_cell = self.bounds.clone();
        let entity = cx.entity();

        let surface = canvas(
            move |bounds, _, _| bounds_cell.set(bounds),
            move |bounds, (), window, cx| {
                let m = Mapper::camera(bounds, frame.cam.x, frame.cam.y, frame.cam.zoom);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    // Read the scene in place: no per-frame clone of it.
                    entity.update(cx, |this, cx| {
                        paint_mapped_except(&this.ctl.editor.scene, &m, None, window, cx);
                    });
                    paint_overlay(&frame, &m, window);
                });
                // Moves and releases are tracked window-wide so a drag keeps
                // working when the pointer leaves the canvas.
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| {
                            let v = this.view_pt(ev.position);
                            this.last_pointer = Some(v);
                            if this.ctl.drag != Drag::None {
                                let o = this.ctl.pointer_move(v, ev.modifiers.shift);
                                this.apply(o, window, cx);
                            }
                        });
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        e.update(cx, |this, cx| {
                            if this.ctl.drag != Drag::None {
                                let v = this.view_pt(ev.position);
                                let o = this.ctl.pointer_up(v);
                                this.apply(o, window, cx);
                            }
                        });
                    }
                });
            },
        )
        .size_full();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .id("canvas-area")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .bg(theme.background)
                    .track_focus(&self.focus)
                    .cursor(match self.ctl.tool {
                        Tool::Select => CursorStyle::Arrow,
                        Tool::Text => CursorStyle::IBeam,
                        _ => CursorStyle::Crosshair,
                    })
                    .on_key_down(cx.listener(Self::on_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            // A press outside the in-place editor commits it.
                            this.settle(window, cx);
                            this.finish_dangling(window, cx);
                            this.focus(window, cx);
                            let v = this.view_pt(ev.position);
                            let o = this.ctl.pointer_down(v, ev.modifiers.shift, ev.click_count);
                            this.apply(o, window, cx);
                        }),
                    )
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        let d = ev.delta.pixel_delta(px(16.0));
                        let (dx, dy) = (f64::from(f32::from(d.x)), f64::from(f32::from(d.y)));
                        if ev.modifiers.platform || ev.modifiers.control {
                            let at = this.view_pt(ev.position);
                            this.ctl.cam.zoom_at(at, (1.0 + dy * 0.01).clamp(0.5, 2.0));
                        } else {
                            this.ctl.cam.pan_view(dx, dy);
                        }
                        cx.notify();
                    }))
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        let at = this.view_pt(ev.position);
                        this.ctl
                            .cam
                            .zoom_at(at, f64::from(1.0 + ev.delta).clamp(0.5, 2.0));
                        cx.notify();
                    }))
                    .child(surface)
                    .children(self.render_inline_editor())
                    .children(self.render_style_panel(cx))
                    .children(self.render_hint(cx)),
            )
    }
}

// ---- style panel ---------------------------------------------------------

/// Excalidraw's default palettes.
const STROKES: [&str; 5] = ["#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00"];
const FILLS: [&str; 5] = ["transparent", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];
const WIDTHS: [(f64, &str); 3] = [(1.0, "Thin"), (2.0, "Bold"), (4.0, "Extra bold")];
const FONT_SIZES: [(f64, &str); 4] = [(16.0, "S"), (20.0, "M"), (28.0, "L"), (36.0, "XL")];
const OPACITIES: [f64; 4] = [25.0, 50.0, 75.0, 100.0];

/// `#rrggbb` (lowercase, alpha dropped: opacity is its own style), the
/// format drawings use.
fn hsla_to_hex(c: Hsla) -> String {
    let c = c.to_rgb();
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

/// The selection colour when it is a real colour outside the preset swatches.
fn custom_color<'a>(current: Option<&'a str>, presets: &[&str]) -> Option<&'a str> {
    let c = current?;
    let known = presets.iter().any(|p| p.eq_ignore_ascii_case(c));
    (!known && crate::canvas::parse_color(c).is_some()).then_some(c)
}

fn hex_color(c: &str) -> Option<Hsla> {
    let (r, g, b, a) = crate::canvas::parse_color(c)?;
    let mut h: Hsla = rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into();
    h.a = a;
    Some(h)
}

impl CanvasEditor {
    /// One option cell: highlighted when `selected`, applies `patch` on click.
    fn option_cell(
        &self,
        id: SharedString,
        selected: bool,
        tooltip: &'static str,
        content: AnyElement,
        patch: StylePatch,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(if selected {
                rgb(ACCENT).into()
            } else {
                theme.border
            })
            .when(selected, |d| d.bg(theme.accent))
            .hover(|d| d.bg(theme.accent))
            .cursor_pointer()
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.style(patch.clone(), window, cx);
            }))
            .child(content)
    }

    /// Show the selection's custom colour in each picker (not while one is
    /// open: the user is choosing).
    fn sync_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.ctl.panel_style();
        for (state, color) in [
            (
                &self.stroke_picker,
                custom_color(cur.stroke_color.as_deref(), &STROKES),
            ),
            (
                &self.fill_picker,
                custom_color(cur.background_color.as_deref(), &FILLS),
            ),
        ] {
            let Some(want) = color.and_then(hex_color) else {
                continue;
            };
            let (open, have) = {
                let s = state.read(cx);
                (s.is_open(), s.value().map(hsla_to_hex))
            };
            if !open && have.as_deref() != Some(hsla_to_hex(want).as_str()) {
                state.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }

    /// The custom-colour cell: "+" until the selection uses a colour outside
    /// the presets, then a swatch of that colour, highlighted.
    fn picker_cell(
        &self,
        id: &'static str,
        state: &Entity<ColorPickerState>,
        custom: bool,
        tooltip: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(if custom {
                rgb(ACCENT).into()
            } else {
                theme.border
            })
            .when(custom, |d| d.bg(theme.accent))
            .hover(|d| d.bg(theme.accent))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .child(
                ColorPicker::new(state)
                    .small()
                    .when(!custom, |p| p.icon(Icon::new(IconName::Plus))),
            )
    }

    fn panel_row(title: &'static str, cx: &App) -> Div {
        div().flex().flex_col().gap_1().child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(title),
        )
    }

    /// The style panel: shown while something is selected or a drawing tool
    /// is active, like Excalidraw. Choices apply to the selection and to the
    /// next shapes drawn.
    fn render_style_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.ctl.editor.selection.is_empty() && self.ctl.tool == Tool::Select {
            return None;
        }
        if self.text_target.is_some() {
            return None;
        }
        let theme = cx.theme().clone();
        let cur = self.ctl.panel_style();
        let dark = theme.is_dark();
        // Swatches show colours as the canvas paints them in this mode.
        let swatch = |c: &str| -> AnyElement {
            match crate::canvas::display_color(c, 1.0, dark) {
                Some(col) => div()
                    .size(px(18.0))
                    .rounded_sm()
                    .bg(col)
                    .border_1()
                    .border_color(gpui_kit::black().opacity(0.15))
                    .into_any_element(),
                None => div()
                    .size(px(18.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(theme.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("∅")
                    .into_any_element(),
            }
        };

        let mut stroke = div().flex().gap_1();
        for (i, c) in STROKES.into_iter().enumerate() {
            let p = StylePatch {
                stroke_color: Some(c.into()),
                ..Default::default()
            };
            let sel = cur.stroke_color.as_deref() == Some(c);
            stroke = stroke.child(self.option_cell(
                format!("st-stroke-{i}").into(),
                sel,
                "Stroke colour",
                swatch(c),
                p,
                cx,
            ));
        }
        let mut fill = div().flex().gap_1();
        for (i, c) in FILLS.into_iter().enumerate() {
            let p = StylePatch {
                background_color: Some(c.into()),
                ..Default::default()
            };
            let sel = cur.background_color.as_deref() == Some(c);
            fill = fill.child(self.option_cell(
                format!("st-fill-{i}").into(),
                sel,
                "Background",
                swatch(c),
                p,
                cx,
            ));
        }
        let custom_stroke = custom_color(cur.stroke_color.as_deref(), &STROKES);
        let custom_fill = custom_color(cur.background_color.as_deref(), &FILLS);
        stroke = stroke.child(self.picker_cell(
            "st-stroke-custom",
            &self.stroke_picker,
            custom_stroke.is_some(),
            "Custom stroke colour",
            cx,
        ));
        fill = fill.child(self.picker_cell(
            "st-fill-custom",
            &self.fill_picker,
            custom_fill.is_some(),
            "Custom background colour",
            cx,
        ));
        let mut widths = div().flex().gap_1();
        for (i, (w, tip)) in WIDTHS.into_iter().enumerate() {
            let p = StylePatch {
                stroke_width: Some(w),
                ..Default::default()
            };
            let bar = div()
                .w(px(16.0))
                .h(px(w as f32 + 0.5))
                .rounded_full()
                .bg(theme.foreground)
                .into_any_element();
            widths = widths.child(self.option_cell(
                format!("st-w-{i}").into(),
                cur.stroke_width == Some(w),
                tip,
                bar,
                p,
                cx,
            ));
        }
        let mut styles = div().flex().gap_1();
        for (i, (st, glyph, tip)) in [
            (StrokeStyle::Solid, "—", "Solid"),
            (StrokeStyle::Dashed, "- -", "Dashed"),
            (StrokeStyle::Dotted, "···", "Dotted"),
        ]
        .into_iter()
        .enumerate()
        {
            let p = StylePatch {
                stroke_style: Some(st),
                ..Default::default()
            };
            styles = styles.child(self.option_cell(
                format!("st-s-{i}").into(),
                cur.stroke_style == Some(st),
                tip,
                div().text_sm().child(glyph).into_any_element(),
                p,
                cx,
            ));
        }
        let mut edges = div().flex().gap_1();
        for (i, (r, glyph, tip)) in [
            (Roundness::Sharp, "┌", "Sharp"),
            (Roundness::Round, "╭", "Round"),
        ]
        .into_iter()
        .enumerate()
        {
            let p = StylePatch {
                roundness: Some(r),
                ..Default::default()
            };
            edges = edges.child(self.option_cell(
                format!("st-e-{i}").into(),
                cur.roundness == Some(r),
                tip,
                div().text_sm().child(glyph).into_any_element(),
                p,
                cx,
            ));
        }
        let mut fonts = div().flex().gap_1();
        for (i, (size, label)) in FONT_SIZES.into_iter().enumerate() {
            let p = StylePatch {
                font_size: Some(size),
                ..Default::default()
            };
            fonts = fonts.child(self.option_cell(
                format!("st-f-{i}").into(),
                cur.font_size == Some(size),
                "Font size",
                div().text_xs().child(label).into_any_element(),
                p,
                cx,
            ));
        }
        let mut opac = div().flex().gap_1();
        for (i, o) in OPACITIES.into_iter().enumerate() {
            let p = StylePatch {
                opacity: Some(o),
                ..Default::default()
            };
            opac = opac.child(self.option_cell(
                format!("st-o-{i}").into(),
                cur.opacity == Some(o),
                "Opacity",
                div().text_xs().child(format!("{o:.0}")).into_any_element(),
                p,
                cx,
            ));
        }

        Some(
            div()
                .id("style-panel")
                .absolute()
                .top(px(12.0))
                .left(px(12.0))
                .p_3()
                .flex()
                .flex_col()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .shadow_md()
                // Clicks in the panel must not reach the canvas (no deselect).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Self::panel_row("Stroke", cx).child(stroke))
                .child(Self::panel_row("Background", cx).child(fill))
                .child(Self::panel_row("Stroke width", cx).child(widths))
                .child(Self::panel_row("Stroke style", cx).child(styles))
                .child(Self::panel_row("Edges", cx).child(edges))
                .child(Self::panel_row("Font size", cx).child(fonts))
                .child(Self::panel_row("Opacity", cx).child(opac)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_tool::EditBox;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;
    use std::{cell::RefCell, rc::Rc};

    const DEMO: &str = include_str!("../assets/demo-note.md");

    struct Fx {
        window: AnyWindowHandle,
        editor: Entity<CanvasEditor>,
        changed: Rc<RefCell<usize>>,
        _sub: gpui_kit::Subscription,
    }

    fn open(cx: &mut TestAppContext) -> Fx {
        let v = crate::canvas_payload::read_payload(DEMO, "arch").expect("demo drawing");
        let drawing = glyphdex_draw::schema::parse(&v.to_string()).expect("drawing");
        cx.update(gpui_kit::init);
        let (window, editor) = cx.update(|cx| {
            let mut ed = None;
            let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let e = cx.new(|cx| CanvasEditor::new(drawing, window, cx));
                ed = Some(e.clone());
                e
            })
            .expect("open test window");
            (w.0, ed.expect("editor"))
        });
        let changed = Rc::new(RefCell::new(0));
        let n = changed.clone();
        let _sub = cx.update(|cx| {
            cx.subscribe(&editor, move |_, ev: &CanvasEvent, _| {
                if matches!(ev, CanvasEvent::Changed(_)) {
                    *n.borrow_mut() += 1;
                }
            })
        });
        cx.run_until_parked();
        for _ in 0..2 {
            cx.update_window(window, |_, w, _| w.refresh()).unwrap();
            cx.run_until_parked();
        }
        // Scene coordinates equal view coordinates, as in the controller tests.
        cx.update(|cx| editor.update(cx, |e, _| e.ctl.cam = Camera::default()));
        Fx {
            window,
            editor,
            changed,
            _sub,
        }
    }

    fn with_editor<R>(
        cx: &mut TestAppContext,
        f: &Fx,
        run: impl FnOnce(&mut CanvasEditor, &mut Window, &mut Context<CanvasEditor>) -> R,
    ) -> R {
        cx.update_window(f.window, |_, window, cx| {
            f.editor.update(cx, |e, cx| run(e, window, cx))
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn done_saves_a_drag_whose_release_never_arrived(cx: &mut TestAppContext) {
        let f = open(cx);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.pointer_down([300.0, 50.0], false, 1);
            e.apply(o, window, cx);
            let o = e.ctl.pointer_move([360.0, 50.0], false);
            e.apply(o, window, cx);
            // The mouse is released outside the window: no pointer-up.
        });
        cx.run_until_parked();
        assert_eq!(*f.changed.borrow(), 0, "nothing emitted mid-drag");
        with_editor(cx, &f, |e, window, cx| e.done(window, cx));
        cx.run_until_parked();
        assert!(
            *f.changed.borrow() >= 1,
            "Done hands over the moved drawing"
        );
        let x = cx.update(|cx| f.editor.read(cx).ctl.editor.scene.get("g").expect("g").x);
        assert_eq!(x, 340.0);
    }

    #[gpui_kit::test]
    fn a_new_press_after_a_lost_release_persists_the_drag(cx: &mut TestAppContext) {
        let f = open(cx);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.pointer_down([300.0, 50.0], false, 1);
            e.apply(o, window, cx);
            let o = e.ctl.pointer_move([320.0, 50.0], false);
            e.apply(o, window, cx);
            e.finish_dangling(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(*f.changed.borrow(), 1);
    }

    #[gpui_kit::test]
    fn style_and_paste_from_the_view_emit_changes(cx: &mut TestAppContext) {
        let f = open(cx);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.pointer_down([300.0, 50.0], false, 1);
            e.apply(o, window, cx);
            let o = e.ctl.pointer_up([300.0, 50.0]);
            e.apply(o, window, cx);
            e.style(
                StylePatch {
                    background_color: Some("#ffc9c9".into()),
                    ..Default::default()
                },
                window,
                cx,
            );
            let json = e.ctl.copy().expect("copy");
            e.paste_text(&json, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            *f.changed.borrow(),
            2,
            "one for the style, one for the paste"
        );
        let (bg, n) = cx.update(|cx| {
            let ed = &f.editor.read(cx).ctl.editor;
            (
                ed.scene.get("g").and_then(|g| g.background_color.clone()),
                ed.scene.live().count(),
            )
        });
        assert_eq!(bg.as_deref(), Some("#ffc9c9"));
        assert_eq!(n, 14, "12 elements plus the pasted box and its label");
    }

    /// Double-click the Gateway box ("g", labelled "Gateway") at view (300, 50).
    fn double_click_gateway(cx: &mut TestAppContext, f: &Fx) {
        cx.update_window(f.window, |_, window, cx| {
            f.editor.update(cx, |e, cx| {
                let o = e.ctl.pointer_down([300.0, 50.0], false, 2);
                e.apply(o, window, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn set_input(cx: &mut TestAppContext, f: &Fx, text: &str) {
        cx.update_window(f.window, |_, window, cx| {
            f.editor.update(cx, |e, cx| {
                e.text_input
                    .update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
            })
        })
        .unwrap();
    }

    fn label(cx: &mut TestAppContext, f: &Fx) -> String {
        cx.update(|cx| {
            let e = f.editor.read(cx);
            e.ctl
                .editor
                .scene
                .get("tg")
                .and_then(|l| l.text.clone())
                .unwrap_or_default()
        })
    }

    fn editing(cx: &mut TestAppContext, f: &Fx) -> Option<TextTarget> {
        cx.update(|cx| f.editor.read(cx).text_target.clone())
    }

    #[gpui_kit::test]
    fn double_click_opens_the_editor_in_place_and_enter_commits(cx: &mut TestAppContext) {
        let f = open(cx);
        double_click_gateway(cx, &f);
        assert_eq!(editing(cx, &f), Some(TextTarget::Element("tg".into())));
        assert_eq!(
            cx.update(|cx| f.editor.read(cx).text_input.read(cx).value().to_string()),
            "Gateway"
        );
        assert_eq!(
            *f.changed.borrow(),
            0,
            "opening the editor persists nothing"
        );

        set_input(cx, &f, "API Gateway");
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(label(cx, &f), "API Gateway");
        assert_eq!(editing(cx, &f), None);
        assert_eq!(*f.changed.borrow(), 1);
    }

    #[gpui_kit::test]
    fn typing_updates_the_drawing_live_and_enter_commits_one_undo_step(cx: &mut TestAppContext) {
        let f = open(cx);
        let g_height = |cx: &mut TestAppContext| {
            cx.update(|cx| f.editor.read(cx).ctl.editor.scene.get("g").unwrap().height)
        };
        let h0 = g_height(cx);
        double_click_gateway(cx, &f);
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_input("a long label that has to wrap over several lines of text");
        cx.run_until_parked();
        assert!(g_height(cx) > h0, "the box grows while typing");
        assert_eq!(*f.changed.borrow(), 0, "a preview is not saved");
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(*f.changed.borrow(), 1);
        assert!(g_height(cx) > h0);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.undo();
            e.apply(o, window, cx);
        });
        assert_eq!(g_height(cx), h0, "typing was a single undo step");
        assert_eq!(label(cx, &f), "Gateway");
    }

    #[gpui_kit::test]
    fn escape_discards_what_was_typed(cx: &mut TestAppContext) {
        let f = open(cx);
        double_click_gateway(cx, &f);
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_input("something else entirely, long enough to wrap and grow");
        vcx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(label(cx, &f), "Gateway");
        assert_eq!(editing(cx, &f), None);
        assert_eq!(*f.changed.borrow(), 0);
    }

    /// A real double-click at a view point, through the window.
    fn real_double_click(cx: &mut TestAppContext, f: &Fx, x: f32, y: f32) {
        let b = cx.update(|cx| f.editor.read(cx).canvas_bounds());
        let at = point(b.origin.x + px(x), b.origin.y + px(y));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        for n in 1..=2 {
            vcx.simulate_event(MouseDownEvent {
                position: at,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: n,
                first_mouse: false,
            });
            vcx.simulate_event(MouseUpEvent {
                position: at,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: n,
            });
        }
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_real_double_click_then_typing_then_enter_writes_inside_the_shape(cx: &mut TestAppContext) {
        let f = open(cx);
        real_double_click(cx, &f, 300.0, 50.0);
        assert_eq!(editing(cx, &f), Some(TextTarget::Element("tg".into())));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        // The input has the focus: typing replaces the selected old label.
        vcx.simulate_input("API");
        vcx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(label(cx, &f), "API");
        assert_eq!(editing(cx, &f), None);
        assert_eq!(*f.changed.borrow(), 1);
    }

    fn focus_canvas(cx: &mut TestAppContext, f: &Fx) {
        with_editor(cx, f, |e, window, cx| e.focus(window, cx));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn enter_on_a_selected_shape_writes_in_it(cx: &mut TestAppContext) {
        let f = open(cx);
        focus_canvas(cx, &f);
        let b = cx.update(|cx| f.editor.read(cx).canvas_bounds());
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_click(
            point(b.origin.x + px(300.0), b.origin.y + px(50.0)),
            Modifiers::default(),
        );
        assert!(cx.update(|cx| f.editor.update(cx, |e, cx| e.render_hint(cx).is_some())));
        vcx.simulate_keystrokes("enter");
        assert_eq!(editing(cx, &f), Some(TextTarget::Element("tg".into())));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_input("Edge");
        vcx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(label(cx, &f), "Edge");
        assert_eq!(editing(cx, &f), None);
    }

    #[gpui_kit::test]
    fn typing_right_after_drawing_a_box_writes_its_label(cx: &mut TestAppContext) {
        let f = open(cx);
        focus_canvas(cx, &f);
        let b = cx.update(|cx| f.editor.read(cx).canvas_bounds());
        let at = |x: f32, y: f32| point(b.origin.x + px(x), b.origin.y + px(y));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_keystrokes("r");
        // Empty space below the demo drawing.
        vcx.simulate_mouse_down(at(40.0, 500.0), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(at(200.0, 580.0), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(at(200.0, 580.0), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let id = cx.update(|cx| f.editor.read(cx).ctl.editor.selection.clone());
        assert_eq!(id.len(), 1, "the new box is selected");
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_input("API");
        vcx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let text = cx.update(|cx| {
            let ed = &f.editor.read(cx).ctl.editor;
            ed.scene
                .live()
                .find(|e| e.container_id.as_deref() == Some(id[0].as_str()))
                .and_then(|e| e.text.clone())
        });
        assert_eq!(text.as_deref(), Some("API"));
    }

    #[gpui_kit::test]
    fn the_hint_shows_only_for_a_single_selection_outside_editing(cx: &mut TestAppContext) {
        let f = open(cx);
        let shown = |cx: &mut TestAppContext| {
            cx.update(|cx| f.editor.update(cx, |e, cx| e.render_hint(cx).is_some()))
        };
        assert!(!shown(cx), "nothing selected");
        double_click_gateway(cx, &f);
        assert!(!shown(cx), "hidden while editing");
    }

    #[test]
    fn hex_conversion_round_trips() {
        for c in [
            "#000000", "#ffffff", "#1e1e1e", "#e03131", "#12ab9f", "#fe0001",
        ] {
            assert_eq!(hsla_to_hex(hex_color(c).expect("parses")), c);
        }
    }

    #[test]
    fn a_colour_outside_the_presets_is_custom() {
        assert_eq!(custom_color(Some("#123456"), &STROKES), Some("#123456"));
        assert_eq!(custom_color(Some("#E03131"), &STROKES), None, "preset");
        assert_eq!(custom_color(Some("transparent"), &FILLS), None);
        assert_eq!(custom_color(Some("nonsense"), &FILLS), None);
        assert_eq!(custom_color(None, &FILLS), None);
    }

    #[gpui_kit::test]
    fn a_custom_colour_applies_once_when_the_picker_closes(cx: &mut TestAppContext) {
        let f = open(cx);
        let stroke = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                f.editor
                    .read(cx)
                    .ctl
                    .editor
                    .scene
                    .get("g")
                    .and_then(|g| g.stroke_color.clone())
            })
        };
        let original = stroke(cx);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.pointer_down([300.0, 50.0], false, 1);
            e.apply(o, window, cx);
            let o = e.ctl.pointer_up([300.0, 50.0]);
            e.apply(o, window, cx);
            // A slider drag: many colours while the picker is open.
            for c in ["#102030", "#405060", "#123abc"] {
                e.color_picked(ColorTarget::Stroke, c.into(), true, window, cx);
            }
        });
        // The test window's picker is closed, so its observer applies the
        // remembered colour; only the last one counts.
        with_editor(cx, &f, |e, window, cx| e.commit_color(window, cx));
        assert_eq!(stroke(cx).as_deref(), Some("#123abc"));
        assert_eq!(*f.changed.borrow(), 1, "one change for the whole pick");
        // One undo step restores the original colour.
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.undo();
            e.apply(o, window, cx);
        });
        assert_eq!(stroke(cx), original);
        // A palette pick closes the picker at once and applies at once.
        with_editor(cx, &f, |e, window, cx| {
            e.color_picked(ColorTarget::Stroke, "#abcdef".into(), false, window, cx);
        });
        assert_eq!(stroke(cx).as_deref(), Some("#abcdef"));
    }

    #[gpui_kit::test]
    fn the_panel_shows_a_selected_custom_colour_in_the_picker(cx: &mut TestAppContext) {
        let f = open(cx);
        with_editor(cx, &f, |e, window, cx| {
            let o = e.ctl.pointer_down([300.0, 50.0], false, 1);
            e.apply(o, window, cx);
            let o = e.ctl.pointer_up([300.0, 50.0]);
            e.apply(o, window, cx);
            e.style(
                StylePatch {
                    background_color: Some("#13579b".into()),
                    ..Default::default()
                },
                window,
                cx,
            );
            e.sync_pickers(window, cx);
        });
        let shown = cx.update(|cx| {
            f.editor
                .read(cx)
                .fill_picker
                .read(cx)
                .value()
                .map(hsla_to_hex)
        });
        assert_eq!(shown.as_deref(), Some("#13579b"));
    }

    #[gpui_kit::test]
    fn escape_cancels_and_leaves_the_label_alone(cx: &mut TestAppContext) {
        let f = open(cx);
        double_click_gateway(cx, &f);
        set_input(cx, &f, "Something else");
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(editing(cx, &f), None, "escape closes the editor");
        assert_eq!(label(cx, &f), "Gateway");
        assert_eq!(*f.changed.borrow(), 0);
    }

    #[gpui_kit::test]
    fn pressing_elsewhere_on_the_canvas_commits(cx: &mut TestAppContext) {
        let f = open(cx);
        double_click_gateway(cx, &f);
        set_input(cx, &f, "Edge");
        let b = cx.update(|cx| f.editor.read(cx).canvas_bounds());
        // Far from every element, inside the canvas.
        let away = point(
            b.origin.x + px(20.0),
            b.origin.y + px(f32::from(b.size.height) - 20.0),
        );
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_mouse_down(away, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(away, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(label(cx, &f), "Edge");
        assert_eq!(editing(cx, &f), None);
    }

    #[gpui_kit::test]
    fn typing_in_the_editor_does_not_switch_tools(cx: &mut TestAppContext) {
        let f = open(cx);
        double_click_gateway(cx, &f);
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_keystrokes("r");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| f.editor.read(cx).ctl.tool), Tool::Select);
    }

    #[gpui_kit::test]
    fn a_50_move_drag_emits_one_changed_on_release(cx: &mut TestAppContext) {
        let f = open(cx);
        let b = cx.update(|cx| f.editor.read(cx).canvas_bounds());
        let at = |x: f32, y: f32| point(b.origin.x + px(x), b.origin.y + px(y));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_mouse_down(at(300.0, 50.0), MouseButton::Left, Modifiers::default());
        for i in 0..50 {
            vcx.simulate_mouse_move(
                at(300.0 + i as f32, 50.0),
                MouseButton::Left,
                Modifiers::default(),
            );
        }
        assert_eq!(*f.changed.borrow(), 0, "no persistence while dragging");
        vcx.simulate_mouse_up(at(350.0, 50.0), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(*f.changed.borrow(), 1);
    }

    #[test]
    fn the_editor_sits_where_the_text_lives() {
        let v = crate::canvas_payload::read_payload(DEMO, "arch").expect("demo drawing");
        let ctl = CanvasCtl::new(glyphdex_draw::schema::parse(&v.to_string()).expect("drawing"));
        let center = |b: &EditBox| [(b.rect[0] + b.rect[2]) / 2.0, (b.rect[1] + b.rect[3]) / 2.0];
        // Shape label: centred in the Gateway box (x 280..440, y 40..120).
        let b = ctl
            .edit_box(&TextTarget::Element("tg".into()))
            .expect("box");
        assert!(b.centered);
        let c = center(&b);
        assert!(
            (c[0] - 360.0).abs() < 1.0 && (c[1] - 80.0).abs() < 1.0,
            "{c:?}"
        );
        // Free text: starts at its own corner.
        let b = ctl
            .edit_box(&TextTarget::NewText([10.0, 20.0]))
            .expect("box");
        assert!(!b.centered && b.rect[0] == 10.0 && b.rect[1] == 20.0);
        // A new label on an arrow sits at its middle.
        let arrow = ctl
            .editor
            .scene
            .live()
            .find(|e| e.kind == "arrow")
            .map(|e| (e.id.clone(), e.x, e.y, e.points.clone().unwrap_or_default()))
            .expect("an arrow in the demo");
        let b = ctl.edit_box(&TextTarget::NewLabel(arrow.0)).expect("box");
        let (a, z) = (arrow.3[0], arrow.3[arrow.3.len() - 1]);
        let mid = [arrow.1 + (a[0] + z[0]) / 2.0, arrow.2 + (a[1] + z[1]) / 2.0];
        let c = center(&b);
        // Two points: the polyline middle is the segment middle.
        if arrow.3.len() == 2 {
            assert!(
                (c[0] - mid[0]).abs() < 1.0 && (c[1] - mid[1]).abs() < 1.0,
                "{c:?} {mid:?}"
            );
        }
    }
}
