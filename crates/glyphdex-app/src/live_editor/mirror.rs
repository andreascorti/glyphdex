//! The live editor paints its own lines and keeps its own scroll offset, so the
//! stock scrollbar cannot read a `ScrollHandle`. This handle mirrors the offset
//! and content size each frame, and takes thumb drags back through `pending`.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::*;

#[derive(Default)]
struct State {
    bounds: Bounds<Pixels>,
    scroll: Pixels,
    content: Pixels,
    /// A scroll offset set by the scrollbar, not yet taken by the editor.
    pending: Option<Pixels>,
    /// Top of every source line, as of the last frame.
    tops: Vec<Pixels>,
}

#[derive(Clone, Default)]
pub struct ScrollMirror(Rc<RefCell<State>>);

impl ScrollMirror {
    /// Editor side: publish this frame's geometry.
    pub(super) fn publish(
        &self,
        bounds: Bounds<Pixels>,
        scroll: Pixels,
        content: Pixels,
        tops: &[Pixels],
    ) {
        let mut s = self.0.borrow_mut();
        s.bounds = bounds;
        s.scroll = scroll;
        s.content = content;
        s.tops.clear();
        s.tops.extend_from_slice(tops);
    }

    /// Editor side: a scroll offset the scrollbar asked for, once.
    pub(super) fn take_pending(&self) -> Option<Pixels> {
        self.0.borrow_mut().pending.take()
    }

    /// Top of source line `line`, if the editor has laid it out.
    pub fn line_top(&self, line: usize) -> Option<Pixels> {
        self.0.borrow().tops.get(line).copied()
    }

    /// Scroll offset and the furthest it can go.
    pub fn scroll_and_max(&self) -> (Pixels, Pixels) {
        let s = self.0.borrow();
        (s.scroll, (s.content - s.bounds.size.height).max(px(0.0)))
    }

    /// Ask the editor to scroll to `y` at its next frame.
    pub fn scroll_to(&self, y: Pixels) {
        self.0.borrow_mut().pending = Some(y.max(px(0.0)));
    }
}

impl ScrollbarHandle for ScrollMirror {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(0.0), -self.0.borrow().scroll)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut s = self.0.borrow_mut();
        s.scroll = -offset.y;
        s.pending = Some((-offset.y).max(px(0.0)));
    }

    fn content_size(&self) -> Size<Pixels> {
        let s = self.0.borrow();
        size(s.bounds.size.width, s.content)
    }
}
