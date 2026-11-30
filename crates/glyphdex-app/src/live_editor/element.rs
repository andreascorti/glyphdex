//! The element that lays out and paints the visible lines of a
//! [`LiveEditor`].
//!
//! Heights of lines never shaped are estimated; lines near the viewport are
//! always shaped, and the rest are shaped within a small time budget per
//! frame, so scrolling converges on exact heights without a stall. A line's
//! measured height lives in its [`Slot`](super::Slot) and survives edits that
//! do not touch it.
//!
//! shortcut: a long note's scroll bar position is approximate until every
//! line has been measured (a few frames after opening); upgrade by measuring
//! on a background thread.

use std::{ops::Range, rc::Rc, time::Instant};

use glyphdex_live::markdown::{self, LineKind};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;

use super::{
    BLINK, LiveEditor, LiveEvent, Slot, Snapshot,
    layout::{self, Cached, Ext, Look},
};

/// Horizontal padding around the text column, and its widest size (the same
/// as the preview).
const PAD_X: f32 = 32.0;
const MAX_WIDTH: f32 = crate::canvas_plugin::READING_WIDTH;
const PAD_TOP: f32 = 16.0;
/// Room below the last line so the end of a note can scroll up and be clicked.
const PAD_BOTTOM: f32 = 160.0;
/// Time spent per frame shaping lines that are not on screen (ms).
/// Find bar highlights: the accent sky blue, and amber for the current match.
const FIND_MATCH: Rgba = Rgba {
    r: 0.322,
    g: 0.694,
    b: 0.969,
    a: 0.32,
};
const FIND_CURRENT: Rgba = Rgba {
    r: 0.96,
    g: 0.65,
    b: 0.14,
    a: 0.62,
};
const MEASURE_BUDGET_MS: u128 = 1;

pub struct LiveElement {
    pub editor: Entity<LiveEditor>,
}

struct VisLine {
    idx: usize,
    /// Top in window coordinates.
    top: Pixels,
    cached: Rc<Cached>,
    selection: Vec<Bounds<Pixels>>,
    /// The find bar's matches on this line, the current one flagged.
    found: Vec<(Bounds<Pixels>, bool)>,
    /// Buttons drawn over the line (a drawing's, a code block's copy).
    overlay: Vec<AnyElement>,
}

pub struct Frame {
    look: Look,
    x0: Pixels,
    width: Pixels,
    lines: Vec<VisLine>,
    caret: Option<Bounds<Pixels>>,
    hot: Vec<Bounds<Pixels>>,
    /// The completion popup, painted over everything.
    popup: Option<AnyElement>,
}

impl IntoElement for LiveElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LiveElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        self.editor
            .update(cx, |ed, cx| ed.prepare(bounds, window, cx))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        let blink_on = self.editor.read(cx).blink_on;
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        // A drag keeps going outside the editor (even outside the window), so
        // it listens at the window, not on the element.
        let ed = self.editor.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                ed.update(cx, |ed, cx| ed.drag_move(e, window, cx));
            }
        });
        let ed = self.editor.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture {
                ed.update(cx, |ed, _| ed.selecting = false);
            }
        });
        let look = &frame.look;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for l in &mut frame.lines {
                let c = l.cached.clone();
                let c = &c;
                let row = Bounds::new(
                    point(frame.x0 - px(10.0), l.top),
                    size(frame.width + px(20.0), c.height),
                );
                match c.kind {
                    LineKind::Code | LineKind::Fence | LineKind::Table => {
                        window.paint_quad(fill(row, look.code_bg));
                    }
                    LineKind::Quote { .. } => {
                        window.paint_quad(fill(
                            Bounds::new(point(frame.x0 - px(12.0), l.top), size(px(3.0), c.height)),
                            look.border,
                        ));
                    }
                    LineKind::Rule if c.display.text.is_empty() => {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(frame.x0, l.top + c.height * 0.5),
                                size(frame.width, px(1.0)),
                            ),
                            look.border,
                        ));
                    }
                    _ => {}
                }
                for (r, cur) in &l.found {
                    window.paint_quad(fill(*r, if *cur { FIND_CURRENT } else { FIND_MATCH }));
                }
                for r in &l.selection {
                    window.paint_quad(fill(*r, look.selection));
                }
                if c.ext.is_none() {
                    c.paint(point(frame.x0, l.top + c.pad_top), window, cx);
                }
                match &c.ext {
                    Some(Ext::Canvas {
                        scene,
                        extent,
                        size,
                        ..
                    }) => {
                        let b =
                            Bounds::new(point(frame.x0, l.top + px(layout::CANVAS_MARGIN)), *size);
                        crate::canvas::paint_scene(scene, *extent, b, window, cx);
                    }
                    Some(Ext::Image { data, size }) => {
                        let b = Bounds::new(point(frame.x0, l.top + px(6.0)), *size);
                        window
                            .paint_image(b, b, Corners::all(px(4.0)), data.clone(), 0, false)
                            .ok();
                    }
                    None => {}
                }
                for o in &mut l.overlay {
                    o.paint(window, cx);
                }
            }
            if let Some(p) = &mut frame.popup {
                p.paint(window, cx);
            }
            if blink_on
                && focus.is_focused(window)
                && window.is_window_active()
                && let Some(caret) = frame.caret
            {
                window.paint_quad(fill(caret, look.caret));
            }
        });
        let lines = frame
            .lines
            .iter()
            .map(|l| (l.idx, l.top, l.cached.clone()))
            .collect();
        self.editor.update(cx, |ed, _| {
            ed.snapshot = Some(Snapshot {
                x0: frame.x0,
                bounds,
                lines,
                hot: std::mem::take(&mut frame.hot),
            });
        });
    }
}

/// Selection rectangles inside one shaped line: source range `sel` of the
/// line, `extend` when the selection also covers the line break.
fn selection_rects(
    c: &Cached,
    sel: Range<usize>,
    x0: Pixels,
    top: Pixels,
    width: Pixels,
    extend: bool,
) -> Vec<Bounds<Pixels>> {
    let lh = c.line_height;
    let p0 = c.pos_for(c.display.src_to_disp(sel.start));
    let p1 = c.pos_for(c.display.src_to_disp(sel.end));
    let mut out = Vec::new();
    let (r0, r1) = ((p0.y / lh) as usize, (p1.y / lh) as usize);
    for row in r0..=r1 {
        let xs = if row == r0 { p0.x } else { px(0.0) };
        let mut xe = if row == r1 { p1.x } else { width };
        if extend && row == r1 {
            xe += px(6.0);
        }
        if xe > xs {
            out.push(Bounds::new(
                point(x0 + xs, top + c.pad_top + lh * row),
                size(xe - xs, lh),
            ));
        }
    }
    out
}

impl LiveEditor {
    /// The caret blinks while the editor has focus; any input makes it solid.
    fn start_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blink_task.is_some() {
            return;
        }
        self.blink_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let alive = this.update_in(cx, |ed, window, cx| {
                    let focused = ed.focus.is_focused(window) && window.is_window_active();
                    if focused {
                        // Solid for a full period after input, then blink.
                        ed.idle_ticks = ed.idle_ticks.saturating_add(1);
                        if ed.idle_ticks >= 2 {
                            ed.blink_on = !ed.blink_on;
                            cx.notify();
                        }
                    } else if !ed.blink_on {
                        ed.blink_on = true;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// While dragging a selection past the top or bottom edge, scroll and
    /// extend it, a step per frame.
    fn autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let (Some(p), Some(snap)) = (self.last_mouse, self.snapshot.as_ref()) else {
            return;
        };
        let b = snap.bounds;
        let over = if p.y < b.top() {
            b.top() - p.y
        } else if p.y > b.bottom() {
            p.y - b.bottom()
        } else {
            return;
        };
        let step = (over * 0.25).clamp(px(2.0), px(40.0));
        let edge = if p.y < b.top() {
            self.scroll -= step;
            b.top() + px(PAD_TOP)
        } else {
            self.scroll += step;
            b.bottom() - px(2.0)
        };
        if let Some(at) = self.hit(point(p.x, edge)) {
            self.drag_to(at, window, cx);
        }
        self.scroll_to_caret = false;
        window.request_animation_frame();
    }

    /// The completion popup under the caret, or above it near the bottom.
    fn build_popup(
        &self,
        caret: Option<Bounds<Pixels>>,
        bounds: Bounds<Pixels>,
        hot: &mut Vec<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (p, caret) = (self.popup.as_ref()?, caret?);
        let shared = self.shared.as_ref()?;
        if p.items.is_empty() {
            return None;
        }
        let w = px(super::popup::WIDTH).min(bounds.size.width - px(16.0));
        let h = super::popup::height(p.items.len());
        let x = caret
            .left()
            .min(bounds.right() - w - px(8.0))
            .max(bounds.left() + px(8.0));
        let below = caret.bottom() + px(4.0);
        let y = if below + h > bounds.bottom() - px(4.0) {
            (caret.top() - px(4.0) - h).max(bounds.top() + px(4.0))
        } else {
            below
        };
        let theme = cx.theme().clone();
        let mut el = super::popup::view(p, shared, &theme, &cx.entity(), w);
        let at = point(x, y);
        el.layout_as_root(Size::<AvailableSpace>::default(), window, cx);
        el.prepaint_at(at, window, cx);
        hot.push(Bounds::new(at, size(w, h)));
        Some(el)
    }

    fn estimate(&self, i: usize, look: &Look, width: Pixels) -> Pixels {
        layout::estimate_height(self.infos[i].range.len(), look, width)
    }

    fn tops(&self, look: &Look, width: Pixels) -> Vec<Pixels> {
        let mut t = Vec::with_capacity(self.infos.len() + 1);
        let mut y = px(0.0);
        for (i, s) in self.slots.iter().enumerate() {
            t.push(y);
            y += s.height.unwrap_or_else(|| self.estimate(i, look, width));
        }
        t.push(y);
        t
    }

    /// Lay out the frame: scroll, shape what is visible, place caret and
    /// selection.
    pub(super) fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        let look = Look::from_theme(cx.theme());
        let width = (bounds.size.width - px(PAD_X * 2.0)).clamp(px(120.0), px(MAX_WIDTH));
        self.width = width;
        self.viewport = bounds.size.height - px(PAD_TOP);
        let x0 = bounds.left() + px(PAD_X);
        let n = self.infos.len();
        let viewport = self.viewport;
        self.start_blink(window, cx);
        if let Some(y) = self.mirror.take_pending() {
            self.scroll = y;
            self.scroll_to_caret = false;
        }
        self.autoscroll(window, cx);

        self.env.draw = true;
        // What changed since the last frame. Images and drawings are looked
        // at again every frame: a file may have finished loading.
        for i in self.visible.clone() {
            if let Some(s) = self.slots.get_mut(i)
                && s.shaped.as_ref().is_some_and(|c| c.volatile)
            {
                s.shaped = None;
            }
        }
        if self.slots.len() != n || self.laid != (width, look.key) {
            self.reset_slots();
            self.laid = (width, look.key);
        }
        let sel = self.buf.selection();
        let active = markdown::active_range(&self.infos, sel.range());
        if active != self.active {
            let (a, b) = (self.active.clone(), active.clone());
            for i in a.chain(b) {
                if !(self.active.contains(&i) && active.contains(&i))
                    && let Some(s) = self.slots.get_mut(i)
                {
                    *s = Slot::default();
                }
            }
            self.active = active;
            self.unmeasured = true;
        }
        let marked_line = self
            .marked
            .as_ref()
            .map(|m| markdown::line_at(&self.infos, m.start));
        if marked_line != self.prev_marked_line {
            for i in [marked_line, self.prev_marked_line].into_iter().flatten() {
                if let Some(s) = self.slots.get_mut(i) {
                    *s = Slot::default();
                }
            }
            self.prev_marked_line = marked_line;
        }

        // Keep the caret in view.
        if self.scroll_to_caret {
            let li = markdown::line_at(&self.infos, sel.head);
            let c = self.shaped(li, true, &look, width, window, cx);
            let t = self.tops(&look, width);
            let local = sel.head - self.infos[li].range.start;
            let y = c.pos_for(c.display.src_to_disp(local)).y;
            let caret_top = t[li] + c.pad_top + y;
            let caret_bottom = caret_top + c.line_height;
            let margin = px(24.0);
            if caret_top < self.scroll + margin {
                self.scroll = (caret_top - margin).max(px(0.0));
            } else if caret_bottom > self.scroll + viewport - margin {
                self.scroll = caret_bottom - viewport + margin;
            }
            // Heights above the caret may still be estimates: keep following
            // until they are measured.
            if self.slots[..li].iter().all(|s| s.height.is_some()) {
                self.scroll_to_caret = false;
            } else {
                window.request_animation_frame();
            }
        }

        // Bring a find match into view, centred when it was off screen.
        if let Some(at) = self.reveal {
            let at = at.min(self.buf.len());
            let li = markdown::line_at(&self.infos, at);
            let a = self.active.contains(&li);
            let c = self.shaped(li, a, &look, width, window, cx);
            let t = self.tops(&look, width);
            let local = at - self.infos[li].range.start;
            let y = t[li] + c.pad_top + c.pos_for(c.display.src_to_disp(local)).y;
            let (top, bottom) = (y, y + c.line_height);
            let margin = px(24.0);
            if top < self.scroll + margin || bottom > self.scroll + viewport - margin {
                self.scroll = (top - viewport * 0.4).max(px(0.0));
            }
            if self.slots[..li].iter().all(|s| s.height.is_some()) {
                self.reveal = None;
            } else {
                window.request_animation_frame();
            }
        }

        // Shape what is on screen; shaping corrects heights, so repeat until
        // the visible range is stable.
        let (mut t, mut first, mut last);
        let mut rounds = 0;
        loop {
            t = self.tops(&look, width);
            let max_scroll = (t[n] + px(PAD_BOTTOM) - viewport).max(px(0.0));
            self.scroll = self.scroll.clamp(px(0.0), max_scroll);
            first = t[1..].partition_point(|b| *b <= self.scroll).min(n - 1);
            last = first;
            while last + 1 < n && t[last + 1] < self.scroll + viewport {
                last += 1;
            }
            let missing: Vec<usize> = (first..=last)
                .filter(|i| self.slots[*i].shaped.is_none())
                .collect();
            rounds += 1;
            if missing.is_empty() || rounds > 6 {
                break;
            }
            for i in missing {
                let a = self.active.contains(&i);
                self.shaped(i, a, &look, width, window, cx);
            }
        }
        // Lines that left the screen keep their height, not their layout.
        for i in self.visible.clone() {
            if !(first..=last).contains(&i)
                && let Some(s) = self.slots.get_mut(i)
            {
                s.shaped = None;
            }
        }
        self.visible = first..last + 1;
        self.mirror
            .publish(bounds, self.scroll, t[n] + px(PAD_BOTTOM + PAD_TOP), &t);

        // Measure the rest within a budget so heights become exact.
        if self.unmeasured {
            let started = Instant::now();
            let mut left = false;
            'measure: for d in 1..n {
                for i in [first.checked_sub(d), (last + d < n).then_some(last + d)]
                    .into_iter()
                    .flatten()
                {
                    if self.slots[i].height.is_some() {
                        continue;
                    }
                    if started.elapsed().as_millis() >= MEASURE_BUDGET_MS {
                        left = true;
                        break 'measure;
                    }
                    let a = self.active.contains(&i);
                    self.shaped(i, a, &look, width, window, cx);
                    self.slots[i].shaped = None;
                }
            }
            self.unmeasured = left;
            if left {
                window.request_animation_frame();
            }
        }

        // Place the visible lines.
        let origin_y = bounds.top() + px(PAD_TOP) - self.scroll;
        let mut lines = Vec::new();
        let mut hot = Vec::new();
        let mut caret = None;
        for i in first..=last {
            let Some(c) = self.slots[i].shaped.clone() else {
                continue;
            };
            let info = &self.infos[i];
            let top = origin_y + t[i];
            let mut selection = Vec::new();
            if !sel.is_empty() {
                let r = sel.range();
                let (a, b) = (r.start.max(info.range.start), r.end.min(info.range.end));
                let covers_break = r.end > info.range.end && r.start <= info.range.end;
                if a < b || covers_break {
                    let ls = info.range.start;
                    let (a, b) = (a.min(b) - ls, b - ls);
                    selection = selection_rects(&c, a..b, x0, top, width, covers_break);
                }
            } else if (info.range.start..=info.range.end).contains(&sel.head) {
                let d = c.display.src_to_disp(sel.head - info.range.start);
                let p = c.pos_for(d);
                caret = Some(Bounds::new(
                    point(x0 + p.x, top + c.pad_top + p.y),
                    size(px(1.5), c.line_height),
                ));
            }
            let mut found = Vec::new();
            if !self.find.is_empty() && c.ext.is_none() {
                let ls = info.range.start;
                let first = self.find.partition_point(|m| m.end <= ls);
                for (k, m) in self.find.iter().enumerate().skip(first) {
                    if m.start > info.range.end {
                        break;
                    }
                    let (a, b) = (m.start.max(ls), m.end.min(info.range.end));
                    if a < b {
                        let cur = self.find_cur == Some(k);
                        for r in selection_rects(&c, a - ls..b - ls, x0, top, width, false) {
                            found.push((r, cur));
                        }
                    }
                }
            }
            let mut overlay = Vec::new();
            match &c.ext {
                Some(Ext::Canvas { id, size, .. }) => {
                    let at = point(
                        x0,
                        top + px(layout::CANVAS_MARGIN) + size.height + px(layout::CANVAS_GAP),
                    );
                    let (ed, ed2, ed3) = (cx.entity(), cx.entity(), cx.entity());
                    let (id1, id2, id3) = (id.clone(), id.clone(), id.clone());
                    let mut el = div()
                        .flex()
                        .gap_1()
                        .child(
                            Button::new(("edit-drawing", i))
                                .label("Edit drawing")
                                .small()
                                .on_click(move |_, _, cx| {
                                    let id = id1.clone();
                                    ed.update(cx, |_, cx| cx.emit(LiveEvent::OpenDrawing(id)));
                                }),
                        )
                        .child(
                            Button::new(("zoom-drawing", i))
                                .icon(Icon::new(IconName::ZoomIn))
                                .label("Zoom")
                                .small()
                                .ghost()
                                .on_click(move |_, _, cx| {
                                    let id = id3.clone();
                                    ed3.update(cx, |_, cx| cx.emit(LiveEvent::ZoomDrawing(id)));
                                }),
                        )
                        .child(
                            Button::new(("delete-drawing", i))
                                .icon(Icon::new(IconName::Trash))
                                .label("Delete")
                                .small()
                                .ghost()
                                .on_click(move |_, _, cx| {
                                    let id = id2.clone();
                                    ed2.update(cx, |_, cx| cx.emit(LiveEvent::DeleteDrawing(id)));
                                }),
                        )
                        .into_any_element();
                    let sz = el.layout_as_root(Size::<AvailableSpace>::default(), window, cx);
                    el.prepaint_at(at, window, cx);
                    hot.push(Bounds::new(at, sz));
                    overlay.push(el);
                }
                _ => {
                    if self.hover_code == Some(i)
                        && let Some(code) = c.block.as_ref().and_then(|b| b.copy.clone())
                    {
                        let right = x0 + width;
                        let mut el = Button::new(("copy-code", i))
                            .label("Copy")
                            .xsmall()
                            .ghost()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                            })
                            .into_any_element();
                        let sz = el.layout_as_root(Size::<AvailableSpace>::default(), window, cx);
                        let at = point(right - sz.width - px(6.0), top + c.pad_top + px(4.0));
                        el.prepaint_at(at, window, cx);
                        hot.push(Bounds::new(at, sz));
                        overlay.push(el);
                    }
                }
            }
            lines.push(VisLine {
                idx: i,
                top,
                cached: c,
                selection,
                found,
                overlay,
            });
        }
        self.env.draw = false;
        let popup = self.build_popup(caret, bounds, &mut hot, window, cx);
        Frame {
            look,
            x0,
            width,
            lines,
            caret,
            hot,
            popup,
        }
    }
}
