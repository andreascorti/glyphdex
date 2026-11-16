//! The live preview editor (ADR 0009): one continuous editor over the note's
//! markdown source in which the syntax is hidden on every line except the
//! ones the caret or selection touch.
//!
//! The pure parts (text buffer, undo, line analysis, source/display mapping,
//! motions) are in `glyphdex-live` and unit tested there. This module is the
//! GPUI side: it owns the buffer, implements the platform text input
//! (typing, IME composition), shapes and paints the visible lines
//! ([`element`], [`layout`]) and turns keys and the mouse into edits.
//!
//! Every edit emits [`LiveEvent::Changed`]; the workspace feeds the text into
//! the `Session` exactly like the Source editor. Loading text never emits.

mod element;
mod layout;

use std::{collections::HashMap, ops::Range, rc::Rc, time::Instant};

use glyphdex_live::{
    buffer::{Buffer, EditKind, Selection},
    markdown::{self, LineInfo},
    motions,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use layout::{Cached, Look};

gpui_kit::actions!(
    live_editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteToLineStart,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        LineStart,
        LineEnd,
        SelectLineStart,
        SelectLineEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        SelectAll,
        Newline,
        Undo,
        Redo,
        Copy,
        Cut,
        Paste,
        Leave,
        ShowCharacterPalette,
    ]
);

pub const CONTEXT: &str = "LiveEditor";

/// Keys of the live editor. Call once at start, after `gpui_kit::init`.
pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("alt-backspace", DeleteWordLeft, c),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("shift-alt-left", SelectWordLeft, c),
        KeyBinding::new("shift-alt-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", LineStart, c),
        KeyBinding::new("cmd-right", LineEnd, c),
        KeyBinding::new("home", LineStart, c),
        KeyBinding::new("end", LineEnd, c),
        KeyBinding::new("shift-cmd-left", SelectLineStart, c),
        KeyBinding::new("shift-cmd-right", SelectLineEnd, c),
        KeyBinding::new("shift-home", SelectLineStart, c),
        KeyBinding::new("shift-end", SelectLineEnd, c),
        KeyBinding::new("cmd-up", DocStart, c),
        KeyBinding::new("cmd-down", DocEnd, c),
        KeyBinding::new("shift-cmd-up", SelectDocStart, c),
        KeyBinding::new("shift-cmd-down", SelectDocEnd, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("enter", Newline, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("shift-cmd-z", Redo, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("escape", Leave, c),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, c),
    ]);
}

/// What the editor tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveEvent {
    /// The text changed through typing, a command or undo (never on load).
    Changed,
    /// Escape: leave editing.
    Leave,
}

impl EventEmitter<LiveEvent> for LiveEditor {}

/// Where the last frame put the lines, for hit testing and the IME window.
struct Snapshot {
    /// Left edge of the text column.
    x0: Pixels,
    /// Visible lines: index, top in window coordinates, shaped layout.
    lines: Vec<(usize, Pixels, Rc<Cached>)>,
}

pub struct LiveEditor {
    focus: FocusHandle,
    buf: Buffer,
    infos: Vec<LineInfo>,
    /// IME composition, as a source range.
    marked: Option<Range<usize>>,
    cache: HashMap<u64, Rc<Cached>>,
    scroll: Pixels,
    scroll_to_caret: bool,
    /// Remembered x for Up / Down across lines of different length.
    goal_x: Option<Pixels>,
    snapshot: Option<Snapshot>,
    /// Text column width of the last frame.
    width: Pixels,
    selecting: bool,
    /// The word (or line, `true`) a double (triple) click started from.
    unit: Option<(Range<usize>, bool)>,
    started: Instant,
}

impl LiveEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: Buffer::new(""),
            infos: markdown::scan(""),
            marked: None,
            cache: HashMap::new(),
            scroll: px(0.0),
            scroll_to_caret: false,
            goal_x: None,
            snapshot: None,
            width: px(600.0),
            selecting: false,
            unit: None,
            started: Instant::now(),
        }
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    /// The caret (selection head), a byte offset.
    pub fn caret(&self) -> usize {
        self.buf.selection().head
    }

    /// Put the caret at `at` as a click would, without drawing (tests).
    #[cfg(test)]
    pub fn set_caret_for_test(&mut self, at: usize, cx: &mut Context<Self>) {
        self.buf.set_selection(Selection::caret(at));
        cx.notify();
    }

    /// Show `text` with the caret at `caret`. Does not emit [`LiveEvent`]:
    /// loading is never an edit.
    pub fn load(&mut self, text: &str, caret: usize, cx: &mut Context<Self>) {
        self.buf.set_text(text);
        self.buf.set_selection(Selection::caret(caret));
        self.infos = markdown::scan(self.buf.text());
        self.marked = None;
        self.scroll = px(0.0);
        self.scroll_to_caret = true;
        self.goal_x = None;
        cx.notify();
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// After the text changed.
    fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.infos = markdown::scan(self.buf.text());
        self.scroll_to_caret = true;
        self.goal_x = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(LiveEvent::Changed);
        cx.notify();
    }

    fn set_selection(
        &mut self,
        sel: Selection,
        keep_goal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buf.set_selection(sel);
        self.scroll_to_caret = true;
        if !keep_goal {
            self.goal_x = None;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_ms();
        self.buf.replace(range, text, kind, now);
        self.edited(window, cx);
    }

    /// Replace the selection with `text`.
    fn insert(&mut self, text: &str, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        let r = self.buf.selection().range();
        self.replace(r, text, kind, window, cx);
    }

    // ----- movement -----------------------------------------------------------

    /// Move the caret to `to`, extending the selection when `select`.
    fn move_to(&mut self, to: usize, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.buf.selection();
        let s = if select {
            Selection {
                anchor: sel.anchor,
                head: to,
            }
        } else {
            Selection::caret(to)
        };
        self.set_selection(s, false, window, cx);
    }

    fn horizontal(
        &mut self,
        forward: bool,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = self.buf.selection();
        let text = self.buf.text();
        let to = if !select && !sel.is_empty() {
            if forward {
                sel.range().end
            } else {
                sel.range().start
            }
        } else if forward {
            motions::next_boundary(text, sel.head)
        } else {
            motions::prev_boundary(text, sel.head)
        };
        self.move_to(to, select, window, cx);
    }

    fn word(&mut self, forward: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.buf.selection().head;
        let text = self.buf.text();
        let to = if forward {
            motions::next_word(text, head)
        } else {
            motions::prev_word(text, head)
        };
        self.move_to(to, select, window, cx);
    }

    fn line_edge(&mut self, end: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.buf.selection().head;
        let text = self.buf.text();
        let to = if end {
            motions::line_end(text, head)
        } else {
            motions::line_start(text, head)
        };
        self.move_to(to, select, window, cx);
    }

    fn doc_edge(&mut self, end: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if end { self.buf.len() } else { 0 };
        self.move_to(to, select, window, cx);
    }

    /// Up / Down by display row, through wrapped lines and into rendered ones,
    /// keeping the x the move started at.
    fn vertical(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.buf.selection();
        let head = sel.head;
        let li = markdown::line_at(&self.infos, head);
        let look = Look::from_theme(cx.theme());
        let width = self.width;
        // The caret line is active: display == source.
        let cur = self.line(li, true, &look, width, window);
        let local = head - self.infos[li].range.start;
        let lh = cur.line_height;
        let pos = cur
            .wrapped
            .position_for_index(local, lh)
            .unwrap_or_default();
        let gx = *self.goal_x.get_or_insert(pos.x);
        let rows = cur.wrapped.wrap_boundaries().len() + 1;
        let row = (pos.y / lh) as usize;
        let starts: Vec<usize> = self.infos.iter().map(|l| l.range.start).collect();
        let start = |i: usize| starts[i];
        let to = if down {
            if row + 1 < rows {
                start(li) + index_at(&cur, point(gx, cur.pad_top + lh * (row + 1) + lh * 0.5))
            } else if li + 1 < self.infos.len() {
                let next = self.line(li + 1, false, &look, width, window);
                start(li + 1) + index_at(&next, point(gx, next.pad_top + next.line_height * 0.5))
            } else {
                self.buf.len()
            }
        } else if row > 0 {
            start(li) + index_at(&cur, point(gx, cur.pad_top + lh * (row - 1) + lh * 0.5))
        } else if li > 0 {
            let prev = self.line(li - 1, false, &look, width, window);
            let prows = prev.wrapped.wrap_boundaries().len() + 1;
            start(li - 1)
                + index_at(
                    &prev,
                    point(
                        gx,
                        prev.pad_top + prev.line_height * (prows - 1) + prev.line_height * 0.5,
                    ),
                )
        } else {
            0
        };
        let s = if select {
            Selection {
                anchor: sel.anchor,
                head: to,
            }
        } else {
            Selection::caret(to)
        };
        self.set_selection(s, true, window, cx);
    }

    // ----- shaping ------------------------------------------------------------

    /// The shaped line `i`, from the cache or freshly shaped.
    fn line(
        &mut self,
        i: usize,
        active: bool,
        look: &Look,
        width: Pixels,
        window: &mut Window,
    ) -> Rc<Cached> {
        let text = self.buf.text();
        let info = &self.infos[i];
        let k = layout::key(text, info, active, width, look, self.marked.as_ref());
        if let Some(c) = self.cache.get(&k) {
            return c.clone();
        }
        let c = Rc::new(layout::shape(
            window,
            look,
            text,
            info,
            active,
            width,
            self.marked.as_ref(),
        ));
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        self.cache.insert(k, c.clone());
        c
    }

    // ----- hit testing -----------------------------------------------------------

    /// The source offset under window point `p`, using the last frame.
    fn hit(&self, p: Point<Pixels>) -> Option<usize> {
        let snap = self.snapshot.as_ref()?;
        let (idx, top, c) = snap
            .lines
            .iter()
            .find(|(_, top, c)| p.y < *top + c.height)
            .or(snap.lines.last())?;
        let local = point(p.x - snap.x0, (p.y - *top).clamp(px(0.0), c.height));
        let start = self.infos.get(*idx)?.range.start;
        Some(start + index_at(c, local))
    }

    fn selected_text(&self) -> Option<String> {
        let r = self.buf.selection().range();
        (!r.is_empty()).then(|| self.buf.slice(r).to_string())
    }

    // ----- utf16 for the platform ------------------------------------------------

    fn to_utf16(&self, off: usize) -> usize {
        self.buf.text()[..off.min(self.buf.len())]
            .encode_utf16()
            .count()
    }

    fn utf16_to_byte(&self, off: usize) -> usize {
        let mut u = 0;
        for (i, c) in self.buf.text().char_indices() {
            if u >= off {
                return i;
            }
            u += c.len_utf16();
        }
        self.buf.len()
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.utf16_to_byte(r.start)..self.utf16_to_byte(r.end)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }
}

/// Source offset, relative to the line start, at the line-local point `p` of
/// the shaped line `c`.
fn index_at(c: &Cached, p: Point<Pixels>) -> usize {
    let p = point(p.x.max(px(0.0)), (p.y - c.pad_top).max(px(0.0)));
    let d = match c.wrapped.closest_index_for_position(p, c.line_height) {
        Ok(i) | Err(i) => i,
    };
    c.display.disp_to_src(d)
}

impl Focusable for LiveEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for LiveEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&r));
        Some(self.buf.slice(r).to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let sel = self.buf.selection();
        Some(UTF16Selection {
            range: self.range_to_utf16(&sel.range()),
            reversed: sel.reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.buf.selection().range());
        self.marked = None;
        let kind = if new_text.contains('\n') {
            EditKind::Other
        } else {
            EditKind::Typing
        };
        self.replace(range, new_text, kind, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.buf.selection().range());
        let start = range.start;
        self.replace(range, new_text, EditKind::Typing, window, cx);
        self.marked = (!new_text.is_empty()).then(|| start..start + new_text.len());
        if let Some(sel) = new_selected_range_utf16 {
            let base = self.to_utf16(start);
            let max = new_text.encode_utf16().count();
            let r = self.range_from_utf16(&(base + sel.start.min(max)..base + sel.end.min(max)));
            self.buf.set_selection(Selection {
                anchor: r.start,
                head: r.end,
            });
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range_from_utf16(&range_utf16);
        let snap = self.snapshot.as_ref()?;
        let li = markdown::line_at(&self.infos, r.start);
        let (_, top, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        let ls = self.infos[li].range.start;
        let end = r.end.min(self.infos[li].range.end).max(r.start);
        let d0 = c.display.src_to_disp(r.start - ls);
        let d1 = c.display.src_to_disp(end - ls);
        let p0 = c.wrapped.position_for_index(d0, c.line_height)?;
        let p1 = c.wrapped.position_for_index(d1, c.line_height)?;
        let origin = point(snap.x0 + p0.x, *top + c.pad_top + p0.y);
        let w = if p1.y == p0.y {
            (p1.x - p0.x).max(px(1.0))
        } else {
            px(1.0)
        };
        Some(Bounds::new(origin, size(w, c.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let off = self.hit(p)?;
        Some(self.to_utf16(off))
    }
}

impl Render for LiveEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("live-editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &Backspace, w, cx| this.backspace(w, cx)))
            .on_action(cx.listener(|this, _: &Delete, w, cx| this.delete_forward(w, cx)))
            .on_action(cx.listener(|this, _: &DeleteWordLeft, w, cx| {
                this.delete_back_to(motions::prev_word, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteToLineStart, w, cx| {
                this.delete_back_to(motions::line_start, w, cx)
            }))
            .on_action(cx.listener(|this, _: &Left, w, cx| this.horizontal(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &Right, w, cx| this.horizontal(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &Up, w, cx| this.vertical(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &Down, w, cx| this.vertical(true, false, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectLeft, w, cx| this.horizontal(false, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectRight, w, cx| this.horizontal(true, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectUp, w, cx| this.vertical(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, w, cx| this.vertical(true, true, w, cx)))
            .on_action(cx.listener(|this, _: &WordLeft, w, cx| this.word(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &WordRight, w, cx| this.word(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectWordLeft, w, cx| this.word(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectWordRight, w, cx| this.word(true, true, w, cx)))
            .on_action(
                cx.listener(|this, _: &LineStart, w, cx| this.line_edge(false, false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &LineEnd, w, cx| this.line_edge(true, false, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectLineStart, w, cx| this.line_edge(false, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectLineEnd, w, cx| this.line_edge(true, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &DocStart, w, cx| this.doc_edge(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &DocEnd, w, cx| this.doc_edge(true, false, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectDocStart, w, cx| this.doc_edge(false, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectDocEnd, w, cx| this.doc_edge(true, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectAll, w, cx| {
                let len = this.buf.len();
                this.set_selection(
                    Selection {
                        anchor: 0,
                        head: len,
                    },
                    false,
                    w,
                    cx,
                );
            }))
            .on_action(
                cx.listener(|this, _: &Newline, w, cx| this.insert("\n", EditKind::Other, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Undo, w, cx| this.undo_redo(true, w, cx)))
            .on_action(cx.listener(|this, _: &Redo, w, cx| this.undo_redo(false, w, cx)))
            .on_action(cx.listener(|this, _: &Copy, _w, cx| {
                if let Some(t) = this.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(t));
                }
            }))
            .on_action(cx.listener(|this, _: &Cut, w, cx| {
                if let Some(t) = this.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(t));
                    this.insert("", EditKind::Other, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, w, cx| {
                if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    this.insert(&t, EditKind::Other, w, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &Leave, _w, cx| cx.emit(LiveEvent::Leave)))
            .on_action(cx.listener(|_, _: &ShowCharacterPalette, w, _| w.show_character_palette()))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll(cx.listener(Self::on_wheel))
            .child(element::LiveElement {
                editor: cx.entity(),
            })
    }
}

impl LiveEditor {
    fn undo_redo(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        let done = if undo {
            self.buf.undo().is_some()
        } else {
            self.buf.redo().is_some()
        };
        if done {
            self.edited(window, cx);
        }
    }

    /// Delete the selection, or from `to(text, caret)` back to the caret.
    fn delete_back_to(
        &mut self,
        to: fn(&str, usize) -> usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        let sel = self.buf.selection();
        let from = if sel.is_empty() {
            to(self.buf.text(), sel.head)
        } else {
            sel.range().start
        };
        let end = sel.range().end;
        if from < end {
            self.replace(from..end, "", EditKind::Other, window, cx);
        }
    }

    fn backspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        let sel = self.buf.selection();
        if sel.is_empty() {
            let from = motions::prev_boundary(self.buf.text(), sel.head);
            if from == sel.head {
                return;
            }
            self.replace(from..sel.head, "", EditKind::Delete, window, cx);
        } else {
            self.replace(sel.range(), "", EditKind::Delete, window, cx);
        }
    }

    fn delete_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        let sel = self.buf.selection();
        if sel.is_empty() {
            let to = motions::next_boundary(self.buf.text(), sel.head);
            if to == sel.head {
                return;
            }
            self.replace(sel.head..to, "", EditKind::Delete, window, cx);
        } else {
            self.replace(sel.range(), "", EditKind::Delete, window, cx);
        }
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(at) = self.hit(e.position) else {
            return;
        };
        self.marked = None;
        self.selecting = true;
        self.unit = None;
        let text = self.buf.text();
        match e.click_count {
            2 => {
                let r = motions::select_word(text, at);
                self.unit = Some((r.clone(), false));
                self.set_selection(
                    Selection {
                        anchor: r.start,
                        head: r.end,
                    },
                    false,
                    window,
                    cx,
                );
            }
            n if n >= 3 => {
                let r = motions::select_line(text, at);
                self.unit = Some((r.clone(), true));
                self.set_selection(
                    Selection {
                        anchor: r.start,
                        head: r.end,
                    },
                    false,
                    window,
                    cx,
                );
            }
            _ if e.modifiers.shift => self.move_to(at, true, window, cx),
            _ => self.move_to(at, false, window, cx),
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || !e.dragging() {
            return;
        }
        let Some(at) = self.hit(e.position) else {
            return;
        };
        let sel = self.buf.selection();
        let s = match &self.unit {
            Some((u, by_line)) => {
                let text = self.buf.text();
                let now = if *by_line {
                    motions::select_line(text, at)
                } else {
                    motions::select_word(text, at)
                };
                if now.start < u.start {
                    Selection {
                        anchor: u.end,
                        head: now.start,
                    }
                } else {
                    Selection {
                        anchor: u.start,
                        head: now.end.max(u.end),
                    }
                }
            }
            None => Selection {
                anchor: sel.anchor,
                head: at,
            },
        };
        self.set_selection(s, false, window, cx);
    }

    fn on_wheel(&mut self, e: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let lh = layout::line_height_for(px(16.0));
        let d = e.delta.pixel_delta(lh);
        self.scroll -= d.y;
        self.scroll_to_caret = false;
        cx.notify();
    }
}
