//! The element that lays out and paints the visible lines of a
//! [`LiveEditor`].
//!
//! Heights of lines never shaped are estimated; lines near the viewport are
//! always shaped, and the rest are shaped within a small time budget per
//! frame, so scrolling converges on exact heights without a stall.
//!
//! shortcut: a long note's scroll bar position is approximate until every
//! line has been measured (a few frames after opening); upgrade by measuring
//! on a background thread or storing heights per line.

use std::{ops::Range, rc::Rc, time::Instant};

use glyphdex_live::markdown::{self, LineKind};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::{
    LiveEditor, Snapshot,
    layout::{self, Cached, Look},
};

/// Horizontal padding around the text column, and its widest size (the same
/// as the preview).
const PAD_X: f32 = 32.0;
const MAX_WIDTH: f32 = 920.0;
const PAD_TOP: f32 = 16.0;
/// Room below the last line so the end of a note can scroll up and be clicked.
const PAD_BOTTOM: f32 = 160.0;
/// Time spent per frame shaping lines that are not on screen.
const MEASURE_BUDGET_MS: u128 = 2;

pub struct LiveElement {
    pub editor: Entity<LiveEditor>,
}

struct VisLine {
    idx: usize,
    /// Top in window coordinates.
    top: Pixels,
    cached: Rc<Cached>,
    selection: Vec<Bounds<Pixels>>,
}

pub struct Frame {
    look: Look,
    x0: Pixels,
    width: Pixels,
    lines: Vec<VisLine>,
    caret: Option<Bounds<Pixels>>,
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
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let look = &frame.look;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for l in &frame.lines {
                let c = &l.cached;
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
                for r in &l.selection {
                    window.paint_quad(fill(*r, look.selection));
                }
                let origin = point(frame.x0, l.top + c.pad_top);
                c.wrapped
                    .paint_background(origin, c.line_height, TextAlign::Left, None, window, cx)
                    .ok();
                c.wrapped
                    .paint(origin, c.line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if focus.is_focused(window)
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
                lines,
            });
        });
    }
}

/// Selection rectangles inside one shaped line: source range `sel` of the
/// line starting at `line_start`, `extend` when the selection also covers the
/// line break.
fn selection_rects(
    c: &Cached,
    sel: Range<usize>,
    x0: Pixels,
    top: Pixels,
    width: Pixels,
    extend: bool,
) -> Vec<Bounds<Pixels>> {
    let lh = c.line_height;
    let (d0, d1) = (
        c.display.src_to_disp(sel.start),
        c.display.src_to_disp(sel.end),
    );
    let (Some(p0), Some(p1)) = (
        c.wrapped.position_for_index(d0, lh),
        c.wrapped.position_for_index(d1, lh),
    ) else {
        return Vec::new();
    };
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
    fn estimate(&self, i: usize, look: &Look, width: Pixels) -> Pixels {
        layout::estimate_height(self.infos[i].range.len(), look, width)
    }

    /// Lay out the frame: scroll, shape what is visible, place caret and
    /// selection.
    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Frame {
        let look = Look::from_theme(cx.theme());
        let width = (bounds.size.width - px(PAD_X * 2.0)).clamp(px(120.0), px(MAX_WIDTH));
        self.width = width;
        let x0 = bounds.left() + px(PAD_X);
        let n = self.infos.len();
        let sel = self.buf.selection();
        let active = markdown::active_lines(&self.infos, sel.range());
        let keys: Vec<u64> = (0..n)
            .map(|i| {
                layout::key(
                    self.buf.text(),
                    &self.infos[i],
                    active[i],
                    width,
                    &look,
                    self.marked.as_ref(),
                )
            })
            .collect();
        let viewport = bounds.size.height - px(PAD_TOP);

        let tops = |ed: &Self| -> Vec<Pixels> {
            let mut t = Vec::with_capacity(n + 1);
            let mut y = px(0.0);
            for (i, key) in keys.iter().enumerate() {
                t.push(y);
                y += ed
                    .cache
                    .get(key)
                    .map_or_else(|| ed.estimate(i, &look, width), |c| c.height);
            }
            t.push(y);
            t
        };
        let shape = |ed: &mut Self, i: usize, window: &mut Window| -> Rc<Cached> {
            if let Some(c) = ed.cache.get(&keys[i]) {
                return c.clone();
            }
            let c = Rc::new(layout::shape(
                window,
                &look,
                ed.buf.text(),
                &ed.infos[i],
                active[i],
                width,
                ed.marked.as_ref(),
            ));
            if ed.cache.len() > 4000 {
                ed.cache.clear();
            }
            ed.cache.insert(keys[i], c.clone());
            c
        };

        // Keep the caret in view.
        if self.scroll_to_caret {
            let li = markdown::line_at(&self.infos, sel.head);
            let c = shape(self, li, window);
            let t = tops(self);
            let local = sel.head - self.infos[li].range.start;
            let y = c
                .wrapped
                .position_for_index(c.display.src_to_disp(local), c.line_height)
                .map_or(px(0.0), |p| p.y);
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
            let settled = (0..li).all(|i| self.cache.contains_key(&keys[i]));
            if settled {
                self.scroll_to_caret = false;
            } else {
                window.request_animation_frame();
            }
        }

        // Shape what is on screen; shaping corrects heights, so repeat until
        // the visible range is stable.
        let (mut t, mut first, mut last);
        let mut rounds = 0;
        loop {
            t = tops(self);
            let max_scroll = (t[n] + px(PAD_BOTTOM) - viewport).max(px(0.0));
            self.scroll = self.scroll.clamp(px(0.0), max_scroll);
            first = t[1..].partition_point(|b| *b <= self.scroll).min(n - 1);
            last = first;
            while last + 1 < n && t[last + 1] < self.scroll + viewport {
                last += 1;
            }
            let missing: Vec<usize> = (first..=last)
                .filter(|i| !self.cache.contains_key(&keys[*i]))
                .collect();
            rounds += 1;
            if missing.is_empty() || rounds > 6 {
                break;
            }
            for i in missing {
                shape(self, i, window);
            }
        }

        // Measure the rest within a budget so heights become exact.
        let started = Instant::now();
        let mut left = false;
        'measure: for d in 1..n {
            for i in [first.checked_sub(d), (last + d < n).then_some(last + d)]
                .into_iter()
                .flatten()
            {
                if self.cache.contains_key(&keys[i]) {
                    continue;
                }
                if started.elapsed().as_millis() >= MEASURE_BUDGET_MS {
                    left = true;
                    break 'measure;
                }
                shape(self, i, window);
            }
        }
        if left {
            window.request_animation_frame();
        }

        // Place the visible lines.
        let origin_y = bounds.top() + px(PAD_TOP) - self.scroll;
        let mut lines = Vec::new();
        let mut caret = None;
        for i in first..=last {
            let Some(c) = self.cache.get(&keys[i]).cloned() else {
                continue;
            };
            let info = &self.infos[i];
            let top = origin_y + t[i];
            let mut selection = Vec::new();
            if !sel.is_empty() {
                let r = sel.range();
                let (a, b) = (r.start.max(info.range.start), r.end.min(info.range.end));
                let covers_break = r.end > info.range.end && r.start <= info.range.end;
                if a < b || (covers_break && r.start <= info.range.end) {
                    let ls = info.range.start;
                    let (a, b) = (a.min(b) - ls, b - ls);
                    selection = selection_rects(&c, a..b, x0, top, width, covers_break);
                }
            } else if (info.range.start..=info.range.end).contains(&sel.head) {
                let d = c.display.src_to_disp(sel.head - info.range.start);
                if let Some(p) = c.wrapped.position_for_index(d, c.line_height) {
                    caret = Some(Bounds::new(
                        point(x0 + p.x, top + c.pad_top + p.y),
                        size(px(1.5), c.line_height),
                    ));
                }
            }
            lines.push(VisLine {
                idx: i,
                top,
                cached: c,
                selection,
            });
        }
        Frame {
            look,
            x0,
            width,
            lines,
            caret,
        }
    }
}
