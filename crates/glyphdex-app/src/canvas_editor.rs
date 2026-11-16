//! The canvas editor view: a full-pane editor for one drawing of a note.
//!
//! Input (pointer, scroll, keys) goes to the UI-free [`CanvasCtl`]; this view
//! only paints and translates events. Every change emits
//! [`CanvasEvent::Changed`] with the drawing JSON; the workspace writes it into
//! the note (frontmatter payload) and autosaves.
//!
//! Mouse: drag to draw with a shape tool, click to select, drag to move,
//! handles to resize, drag an arrow end onto a shape to bind it, drag on empty
//! space for a marquee, double-click to edit text or a label.
//! Scroll pans, Cmd or Ctrl + scroll zooms. Keys: V R O D A L T pick tools,
//! Delete removes, Cmd+Z / Cmd+Shift+Z undo and redo, Esc deselects.

use std::{cell::Cell, rc::Rc};

use glyphdex_draw::schema::Drawing;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::*,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    canvas::{Mapper, paint_mapped},
    canvas_tool::{Camera, CanvasCtl, Drag, Outcome, TextTarget, Tool},
};

pub enum CanvasEvent {
    /// The drawing changed; the payload is its one-line JSON.
    Changed(String),
    /// The user is done editing.
    Done,
}

impl EventEmitter<CanvasEvent> for CanvasEditor {}

pub struct CanvasEditor {
    pub ctl: CanvasCtl,
    /// Canvas element bounds from the last paint, to map window points.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    text_input: Entity<InputState>,
    text_target: Option<TextTarget>,
    fitted: bool,
    _subscriptions: Vec<Subscription>,
}

const ACCENT: u32 = 0x2563eb;

impl CanvasEditor {
    pub fn new(drawing: Drawing, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type, then Enter to apply"));
        let sub = cx.subscribe_in(
            &text_input,
            window,
            |this: &mut CanvasEditor, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_text(window, cx);
                }
            },
        );
        Self {
            ctl: CanvasCtl::new(drawing),
            bounds: Rc::new(Cell::new(Bounds::default())),
            focus: cx.focus_handle(),
            text_input,
            text_target: None,
            fitted: false,
            _subscriptions: vec![sub],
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
                self.text_target = Some(target);
                self.text_input
                    .update(cx, |s, cx| s.set_value(current, window, cx));
                let h = self.text_input.read(cx).focus_handle(cx);
                window.focus(&h, cx);
            }
        }
        cx.notify();
    }

    pub fn emit_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(json) = self.ctl.to_json() {
            cx.emit(CanvasEvent::Changed(json));
        }
    }

    fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.text_target.take() else {
            return;
        };
        let text = self.text_input.read(cx).value().to_string();
        let out = self.ctl.commit_text(&target, &text);
        self.focus(window, cx);
        self.apply(out, window, cx);
    }

    fn cancel_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_target = None;
        self.focus(window, cx);
        cx.notify();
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
        let m = ev.keystroke.modifiers;
        let cmd = m.platform || m.control;
        let out = match (k, cmd, m.shift) {
            ("z", true, false) => self.ctl.undo(),
            ("z", true, true) | ("y", true, _) => self.ctl.redo(),
            ("a", true, _) => {
                self.ctl.editor.select_all();
                Outcome::Redraw
            }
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
                    .label(format!("{} {}", t.label(), t.key().to_uppercase()))
                    .small()
                    .when(self.ctl.tool == t, |b| b.primary())
                    .on_click(cx.listener(move |this, _, window, cx| {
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
                    .label("Undo")
                    .small()
                    .disabled(!can_undo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let o = this.ctl.undo();
                        this.apply(o, window, cx);
                    })),
            )
            .child(
                Button::new("redo")
                    .label("Redo")
                    .small()
                    .disabled(!can_redo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let o = this.ctl.redo();
                        this.apply(o, window, cx);
                    })),
            )
            .child(
                Button::new("delete")
                    .label("Delete")
                    .small()
                    .disabled(!has_sel)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let o = this.ctl.delete_selection();
                        this.apply(o, window, cx);
                    })),
            )
            .child(div().w(px(12.0)))
            .child(
                Button::new("zoom-out")
                    .label("−")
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
                    .label("+")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.25, cx))),
            )
            .child(
                Button::new("fit")
                    .label("Fit")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("done")
                    .label("Done")
                    .primary()
                    .small()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CanvasEvent::Done))),
            )
    }

    fn render_text_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let what = match &self.text_target {
            Some(TextTarget::NewText(_)) => "New text",
            Some(TextTarget::NewLabel(_)) => "New label",
            _ => "Edit text",
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.cancel_text(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().text_sm().child(what))
            .child(div().flex_1().child(Input::new(&self.text_input)))
            .child(
                Button::new("text-apply")
                    .label("Apply")
                    .small()
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.commit_text(window, cx))),
            )
            .child(
                Button::new("text-cancel")
                    .label("Cancel")
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_text(window, cx))),
            )
    }
}

/// What the paint pass needs, captured at render time.
struct Frame {
    scene: glyphdex_draw::scene::Scene,
    cam: Camera,
    selection_bounds: Vec<[f64; 4]>,
    handles: Vec<[f64; 2]>,
    ends: Option<([f64; 2], [f64; 2])>,
    drag: Drag,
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

        let ctl = &self.ctl;
        let frame = Frame {
            scene: ctl.editor.scene.clone(),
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
        };
        let bounds_cell = self.bounds.clone();
        let entity = cx.entity();

        let surface = canvas(
            move |bounds, _, _| bounds_cell.set(bounds),
            move |bounds, (), window, cx| {
                let m = Mapper::camera(bounds, frame.cam.x, frame.cam.y, frame.cam.zoom);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_mapped(&frame.scene, &m, window, cx);
                    paint_overlay(&frame, &m, window);
                });
                // Moves and releases are tracked window-wide so a drag keeps
                // working when the pointer leaves the canvas.
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| {
                            if this.ctl.drag != Drag::None {
                                let v = this.view_pt(ev.position);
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
            .when(self.text_target.is_some(), |d| {
                d.child(self.render_text_bar(cx))
            })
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
                    .child(surface),
            )
    }
}
