//! The live preview editor (ADR 0009): one continuous editor over the note's
//! markdown source in which the syntax is hidden on every line except the
//! ones the caret or selection touch.
//!
//! The pure parts (text buffer, undo, line analysis, source/display mapping,
//! list behaviour, motions) are in `glyphdex-live` and unit tested there. This
//! module is the GPUI side: it owns the buffer, implements the platform text
//! input (typing, IME composition), shapes and paints the visible lines
//! ([`element`], [`layout`]) and turns keys and the mouse into edits.
//!
//! Every edit emits [`LiveEvent::Changed`]; the workspace feeds the text into
//! the `Session` exactly like the Source editor. Loading text never emits.
//!
//! Per-line state ([`Slot`]) survives edits: an edit replaces the slots of the
//! lines it touched (and their paragraph) and keeps the rest, so a keystroke
//! costs the lines around the caret, not the note.

mod block_layout;
mod element;
mod images;
mod layout;
mod mirror;
mod popup;

use std::{
    collections::HashMap,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use glyphdex_live::{
    blocks,
    buffer::{Buffer, Change, EditKind, Selection},
    complete,
    format::{self, ListKind},
    lists::{self, TextEdit},
    markdown::{self, LineInfo, LineKind, LinkTarget, State},
    motions,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::*;

use layout::{Cached, Env, Look};
use popup::Popup;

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
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        SelectAll,
        FormatTable,
        Bold,
        Italic,
        Strike,
        InlineCode,
        Heading1,
        Heading2,
        Heading3,
        BulletList,
        NumberedList,
        TaskList,
        QuoteBlock,
        CodeBlock,
        InsertLink,
        Newline,
        Indent,
        Outdent,
        Undo,
        Redo,
        Copy,
        Cut,
        Paste,
        Leave,
        ShowCharacterPalette,
    ]
);

/// The text revision and selection an [`format::Active`] was computed for.
type ActiveKey = ((u64, Range<usize>), format::Active);

/// A command of the formatting toolbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatCmd {
    Bold,
    Italic,
    Strike,
    Code,
    /// 0 is a paragraph.
    Heading(usize),
    List(ListKind),
    Quote,
    Callout(&'static str),
    CodeBlock,
    Rule,
    Table(usize, usize),
    Mermaid,
    Link {
        label: String,
        url: String,
    },
    Wikilink,
    Indent,
    Outdent,
}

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
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("shift-pageup", SelectPageUp, c),
        KeyBinding::new("shift-pagedown", SelectPageDown, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-alt-f", FormatTable, c),
        KeyBinding::new("cmd-b", Bold, c),
        KeyBinding::new("cmd-i", Italic, c),
        KeyBinding::new("shift-cmd-x", Strike, c),
        KeyBinding::new("shift-cmd-c", InlineCode, c),
        KeyBinding::new("cmd-1", Heading1, c),
        KeyBinding::new("cmd-2", Heading2, c),
        KeyBinding::new("cmd-3", Heading3, c),
        KeyBinding::new("shift-cmd-8", BulletList, c),
        KeyBinding::new("shift-cmd-7", NumberedList, c),
        KeyBinding::new("shift-cmd-9", TaskList, c),
        KeyBinding::new("shift-cmd-.", QuoteBlock, c),
        KeyBinding::new("alt-cmd-c", CodeBlock, c),
        KeyBinding::new("shift-cmd-k", InsertLink, c),
        KeyBinding::new("enter", Newline, c),
        KeyBinding::new("tab", Indent, c),
        KeyBinding::new("shift-tab", Outdent, c),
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
    /// Cmd+click on a link.
    OpenLink(LinkTarget),
    /// Edit the drawing with this id (its button, or a double click).
    OpenDrawing(String),
    /// The drawing's Zoom button: show it in the zoom view.
    ZoomDrawing(String),
    /// Backspace or Delete next to a drawing: ask to delete it.
    DeleteDrawing(String),
    /// Cmd+Opt+F outside a table: open the find bar with the replace row.
    FindReplace,
    /// Cmd+Shift+K: ask for a link address (the toolbar shows its popover).
    EditLink,
}

impl EventEmitter<LiveEvent> for LiveEditor {}

/// Blink period of the caret; it stays solid for this long after any input.
const BLINK: Duration = Duration::from_millis(500);

/// Where the last frame put the lines, for hit testing and the IME window.
struct Snapshot {
    /// Left edge of the text column.
    x0: Pixels,
    /// The editor's bounds.
    bounds: Bounds<Pixels>,
    /// Visible lines: index, top in window coordinates, shaped layout.
    lines: Vec<(usize, Pixels, Rc<Cached>)>,
    /// Where buttons drawn over the text are (clicks there are theirs).
    hot: Vec<Bounds<Pixels>>,
}

/// What is known about one line of the text.
#[derive(Clone, Default)]
struct Slot {
    /// Measured height; `None` until the line was shaped (or after anything
    /// that changes how it looks).
    height: Option<Pixels>,
    /// The shaped line, kept for the lines on screen only.
    shaped: Option<Rc<Cached>>,
}

/// A point of the text under the pointer.
struct Hit {
    line: usize,
    cached: Rc<Cached>,
    /// Relative to the line's text origin.
    local: Point<Pixels>,
    /// Source offset (a caret stop).
    src: usize,
    /// Display offset of the nearest character edge.
    disp: usize,
}

pub struct LiveEditor {
    /// Scroll geometry for the scrollbar and the outline.
    mirror: mirror::ScrollMirror,
    focus: FocusHandle,
    buf: Buffer,
    infos: Vec<LineInfo>,
    slots: Vec<Slot>,
    /// Lines shown raw in the last frame.
    active: Range<usize>,
    /// Lines on screen in the last frame.
    visible: Range<usize>,
    /// Some line may not be measured yet.
    unmeasured: bool,
    /// Width and look the slots were shaped for.
    laid: (Pixels, u64),
    /// IME composition, as a source range.
    marked: Option<Range<usize>>,
    prev_marked_line: Option<usize>,
    /// Shaped lines by content, so equal lines and undo are free.
    cache: HashMap<u64, Rc<Cached>>,
    scroll: Pixels,
    scroll_to_caret: bool,
    /// Remembered x for Up / Down across lines of different length.
    goal_x: Option<Pixels>,
    snapshot: Option<Snapshot>,
    /// Text column width and viewport height of the last frame.
    width: Pixels,
    viewport: Pixels,
    selecting: bool,
    /// The word (or line, `true`) a double (triple) click started from.
    unit: Option<(Range<usize>, bool)>,
    started: Instant,
    last_mouse: Option<Point<Pixels>>,
    cmd_down: bool,
    link_hover: bool,
    blink_on: bool,
    blink_task: Option<Task<()>>,
    /// Blink periods since the last input.
    idle_ticks: u32,
    /// What the note around the text provides (drawings, image files).
    env: Env,
    /// Callouts folded or unfolded by a click, by the hash of their text.
    folds: HashMap<u64, bool>,
    /// The line of the code block under the pointer (its copy button shows).
    hover_code: Option<usize>,
    /// What the completion popup lists (ADR 0010) and the dex behind it.
    shared: Option<Rc<crate::completion::Shared>>,
    popup: Option<Popup>,
    /// The start of a context closed with Esc: it stays closed until the
    /// caret leaves that context.
    dismissed: Option<usize>,
    /// The edit being made may open the popup (typing, Backspace; not undo,
    /// paste or an accepted completion).
    open_ok: bool,
    retry: Option<Task<()>>,
    /// The matches of the find bar (source ranges) and the current one.
    find: Vec<Range<usize>>,
    find_cur: Option<usize>,
    /// A source offset to bring into the middle of the view on the next frame.
    reveal: Option<usize>,
    /// Bumped on every text change: keys the toolbar's [`format::Active`] cache.
    rev: u64,
    active_cache: std::cell::RefCell<Option<ActiveKey>>,
}

impl LiveEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: Buffer::new(""),
            infos: markdown::scan(""),
            slots: vec![Slot::default()],
            active: 0..1,
            visible: 0..0,
            unmeasured: true,
            laid: (px(0.0), 0),
            marked: None,
            prev_marked_line: None,
            cache: HashMap::new(),
            scroll: px(0.0),
            scroll_to_caret: false,
            goal_x: None,
            snapshot: None,
            width: px(600.0),
            mirror: Default::default(),
            viewport: px(600.0),
            selecting: false,
            unit: None,
            started: Instant::now(),
            last_mouse: None,
            cmd_down: false,
            link_hover: false,
            blink_on: true,
            blink_task: None,
            idle_ticks: 0,
            env: Env::default(),
            folds: HashMap::new(),
            hover_code: None,
            shared: None,
            popup: None,
            dismissed: None,
            open_ok: false,
            retry: None,
            find: Vec::new(),
            find_cur: None,
            reveal: None,
            rev: 0,
            active_cache: Default::default(),
        }
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    /// The scroll geometry shared with the scrollbar and the outline.
    pub fn mirror(&self) -> mirror::ScrollMirror {
        self.mirror.clone()
    }

    /// The caret (selection head), a byte offset.
    pub fn caret(&self) -> usize {
        self.buf.selection().head
    }

    /// Every line has been measured (the scroll extent is exact).
    #[cfg(test)]
    pub fn measured(&self) -> bool {
        !self.unmeasured
    }

    /// The caret is drawn right now (it blinks).
    #[cfg(test)]
    pub fn caret_visible(&self) -> bool {
        self.blink_on
    }

    /// Put the caret at `at` as a click would, without drawing (tests).
    #[cfg(test)]
    pub fn set_caret_for_test(&mut self, at: usize, cx: &mut Context<Self>) {
        self.buf.set_selection(Selection::caret(at));
        cx.notify();
    }

    #[cfg(test)]
    pub fn select_for_test(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.buf.set_selection(Selection {
            anchor: from,
            head: to,
        });
        cx.notify();
    }

    /// Show `text` with the caret at `caret`. Does not emit [`LiveEvent`]:
    /// loading is never an edit.
    pub fn load(&mut self, text: &str, caret: usize, cx: &mut Context<Self>) {
        self.buf.set_text(text);
        self.buf.set_selection(Selection::caret(caret));
        self.infos = markdown::scan(self.buf.text());
        self.rev += 1;
        self.reset_slots();
        self.marked = None;
        self.scroll = px(0.0);
        self.scroll_to_caret = true;
        self.goal_x = None;
        self.bump();
        cx.notify();
    }

    /// Show the matches of the find bar (source ranges) and mark `cur`.
    pub fn set_find(
        &mut self,
        matches: Vec<Range<usize>>,
        cur: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.find != matches || self.find_cur != cur {
            self.find = matches;
            self.find_cur = cur;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn find_painted(&self) -> usize {
        self.find.len()
    }

    /// The selected text (empty without a selection), for the find bar.
    pub fn selection_text(&self) -> &str {
        self.buf.slice(self.buf.selection().range())
    }

    /// Scroll so that source offset `at` is in view (centred when it is not).
    pub fn reveal_offset(&mut self, at: usize, cx: &mut Context<Self>) {
        self.reveal = Some(at);
        cx.notify();
    }

    /// The matches that show as text when no line is being edited: a match
    /// inside hidden syntax (the `**` of bold, a fence line, a link target)
    /// or inside a drawing or an image is left out, so "n of m" counts only
    /// what the reader can see and highlight.
    pub fn visible_matches(&self, matches: Vec<Range<usize>>) -> Vec<Range<usize>> {
        if matches.is_empty() {
            return matches;
        }
        let text = self.buf.text();
        let specs = markdown::analyze(text);
        let mut out = Vec::with_capacity(matches.len());
        let mut li = 0;
        for m in matches {
            while li > 0 && specs[li].range.start > m.start {
                li -= 1;
            }
            while li + 1 < specs.len() && specs[li].range.end < m.start {
                li += 1;
            }
            let mut ok = false;
            let mut k = li;
            while k < specs.len() && specs[k].range.start < m.end {
                let spec = &specs[k];
                if !matches!(spec.kind, LineKind::Canvas { .. } | LineKind::Image(_)) {
                    let d = glyphdex_live::display_map::build(text, spec, false);
                    ok |=
                        glyphdex_live::find::visible_in_line(&m, &spec.range, |o| d.src_to_disp(o));
                }
                if ok {
                    break;
                }
                k += 1;
            }
            if ok {
                out.push(m);
            }
        }
        out
    }

    /// Where the view is: the scroll offset and the caret (to come back to).
    pub fn view_state(&self) -> (Pixels, usize) {
        (self.scroll, self.buf.selection().head)
    }

    /// Put the view back where [`Self::view_state`] left it, after `load`.
    pub fn restore_view(&mut self, scroll: Pixels, cx: &mut Context<Self>) {
        self.scroll = scroll;
        self.scroll_to_caret = false;
        cx.notify();
    }

    /// What the open note provides: its drawings and where images are found
    /// (`dex` is the dex folder, `note_dir` the folder of the note).
    pub fn set_env(
        &mut self,
        scenes: crate::canvas_plugin::Scenes,
        dex: Option<&std::path::Path>,
        note_dir: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let same_dex = self.env.images.as_ref().map(|r| r.root()) == dex;
        if !same_dex {
            self.env.images = dex.map(|d| Rc::new(images::Resolver::new(d.to_path_buf())));
        }
        self.env.scenes = scenes;
        self.env.note_dir = note_dir.to_path_buf();
        self.reset_slots();
        cx.notify();
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Input happened: the caret is solid for a moment.
    fn bump(&mut self) {
        self.idle_ticks = 0;
        self.blink_on = true;
    }

    fn reset_slots(&mut self) {
        self.slots = vec![Slot::default(); self.infos.len()];
        self.unmeasured = true;
        self.visible = 0..0;
    }

    /// Keep the slots of the lines an edit did not touch. `old` are the lines
    /// before the edit, `range` the replaced range of the old text.
    fn remap_slots(&mut self, old: &[LineInfo], range: &Range<usize>) {
        let old_n = old.len();
        let new_n = self.infos.len();
        if self.slots.len() != old_n {
            return self.reset_slots();
        }
        let first = markdown::line_at(old, range.start).saturating_sub(1);
        let after = markdown::line_at(old, range.end) + 1;
        let suffix = old_n.saturating_sub(after);
        if first + suffix > new_n {
            return self.reset_slots();
        }
        let old_slots = std::mem::take(&mut self.slots);
        let mut slots = Vec::with_capacity(new_n);
        slots.extend_from_slice(&old_slots[..first]);
        slots.extend((first..new_n - suffix).map(|_| Slot::default()));
        for j in 0..suffix {
            let (o, n) = (after + j, new_n - suffix + j);
            let same = old[o].state == self.infos[n].state
                && old[o].unit.len() == self.infos[n].unit.len()
                && old[o].unit.start + n == self.infos[n].unit.start + o;
            slots.push(if same {
                old_slots[o].clone()
            } else {
                Slot::default()
            });
        }
        // The paragraph around the changed lines reads differently too.
        let last = (new_n - suffix).saturating_sub(1).max(first);
        let text = self.buf.text();
        let reach = |i: usize| match self.infos[i].state {
            State::FenceOpen
            | State::FenceBody
            | State::FenceClose
            | State::Table
            | State::Frontmatter => self.infos[i].unit.clone(),
            _ => markdown::paragraph(text, &self.infos, i),
        };
        let a = reach(first.min(new_n - 1)).start;
        let b = reach(last.min(new_n - 1)).end;
        for s in &mut slots[a..b.min(new_n)] {
            *s = Slot::default();
        }
        self.slots = slots;
        self.unmeasured = true;
    }

    /// After the text changed by `changes` (in the order applied).
    fn after_change(&mut self, changes: &[Change], window: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.infos, markdown::scan(self.buf.text()));
        match changes {
            [c] => self.remap_slots(&old, &c.range),
            _ => self.reset_slots(),
        }
        self.rev += 1;
        self.scroll_to_caret = true;
        self.goal_x = None;
        self.bump();
        window.notify_text_input_changed(&self.focus);
        self.refresh_completion(cx);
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
        self.bump();
        window.notify_text_selection_changed(&self.focus);
        self.open_ok = false;
        if self.popup.is_some() {
            self.refresh_completion(cx);
        }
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
        let change = self.buf.replace(range, text, kind, now);
        self.open_ok = matches!(kind, EditKind::Typing | EditKind::Delete);
        self.after_change(&[change], window, cx);
        self.open_ok = false;
    }

    /// Replace the selection with `text`.
    fn insert(&mut self, text: &str, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        let r = self.buf.selection().range();
        self.replace(r, text, kind, window, cx);
    }

    /// One undo step from a pure list edit, then its selection.
    fn apply_edit(&mut self, e: TextEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.replace(e.range, &e.text, EditKind::Other, window, cx);
        self.buf.set_selection(Selection {
            anchor: e.anchor,
            head: e.head,
        });
        window.notify_text_selection_changed(&self.focus);
    }

    /// Replace `range` with `text` as ONE undo step, for a command that edits
    /// the note text (not the user typing). The selection keeps its place in
    /// the text around the edit.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = self.buf.selection();
        let (start, end) = (range.start, range.end);
        let new_end = start + text.len();
        let map = |o: usize| -> usize {
            if o >= end {
                o - (end - start) + text.len()
            } else {
                o.min(new_end)
            }
        };
        self.marked = None;
        self.replace(range, text, EditKind::Other, window, cx);
        self.buf.set_selection(Selection {
            anchor: map(sel.anchor),
            head: map(sel.head),
        });
        window.notify_text_selection_changed(&self.focus);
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
        // A drawing is one unit: the arrow steps over its line.
        let from = markdown::line_at(&self.infos, sel.head);
        let li = markdown::line_at(&self.infos, to);
        let to = if li != from && self.canvas_at(li).is_some() {
            let r = &self.infos[li].range;
            if forward {
                motions::next_boundary(text, r.end)
            } else {
                motions::prev_boundary(text, r.start)
            }
        } else {
            to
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

    /// The caret offset one display row above / below `head`, through wrapped
    /// lines and into rendered ones, keeping the x the move started at.
    fn vertical_from(
        &mut self,
        head: usize,
        down: bool,
        look: &Look,
        window: &mut Window,
        cx: &mut App,
    ) -> usize {
        let width = self.width;
        let li = markdown::line_at(&self.infos, head);
        // The caret line is active: display == source.
        let cur = self.shaped(li, true, look, width, window, cx);
        let ls = self.infos[li].range.start;
        let pos = cur.pos_for(cur.display.src_to_disp(head - ls));
        let lh = cur.line_height;
        let gx = *self.goal_x.get_or_insert(pos.x);
        let rows = cur.rows();
        let row = (pos.y / lh) as usize;
        let n = self.infos.len();
        // Inside the line: the next display row.
        if down && row + 1 < rows {
            return ls + index_at(&cur, point(gx, cur.pad_top + lh * (row + 1) + lh * 0.5));
        }
        if !down && row > 0 {
            return ls + index_at(&cur, point(gx, cur.pad_top + lh * (row - 1) + lh * 0.5));
        }
        // The next line to enter; a drawing is stepped over as one unit.
        let mut t = li;
        loop {
            if down {
                if t + 1 >= n {
                    return self.buf.len();
                }
                t += 1;
            } else {
                if t == 0 {
                    return 0;
                }
                t -= 1;
            }
            if self.canvas_at(t).is_none() {
                break;
            }
        }
        let same_unit = self.infos[t].unit == self.infos[li].unit;
        if !same_unit && self.is_block_line(t) {
            return self.enter_block(t, down);
        }
        let target = self.shaped(t, same_unit, look, width, window, cx);
        let ts = self.infos[t].range.start;
        let y = if down {
            target.pad_top + target.line_height * 0.5
        } else {
            target.pad_top + target.line_height * (target.rows() - 1) + target.line_height * 0.5
        };
        ts + index_at(&target, point(gx, y))
    }

    /// The line a caret enters when it moves into the block holding line `t`
    /// from above (`down`) or below.
    fn enter_block(&self, t: usize, down: bool) -> usize {
        let unit = self.infos[t].unit.clone();
        let line = match self.infos[t].state {
            State::FenceOpen | State::FenceBody | State::FenceClose => {
                let closed = self.infos[unit.end - 1].state == State::FenceClose && unit.len() > 1;
                if down {
                    (unit.start + 1).min(unit.end - 1)
                } else if closed {
                    unit.end - 2
                } else {
                    unit.end - 1
                }
            }
            _ => {
                if down {
                    unit.start
                } else {
                    unit.end - 1
                }
            }
        };
        self.infos[line].range.start
    }

    fn is_block_line(&self, i: usize) -> bool {
        matches!(
            self.infos[i].state,
            State::FenceOpen | State::FenceBody | State::FenceClose | State::Table | State::Callout
        )
    }

    /// The id of the drawing when line `i` is a `{canvas: id}` line.
    fn canvas_at(&self, i: usize) -> Option<String> {
        let info = self.infos.get(i)?;
        if info.state != State::Normal {
            return None;
        }
        match markdown::line_kind(self.buf.text(), info) {
            LineKind::Canvas { id } => Some(id),
            _ => None,
        }
    }

    fn vertical(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !select && self.popup_move(down, cx) {
            return;
        }
        let sel = self.buf.selection();
        let look = Look::from_theme(cx.theme());
        let to = self.vertical_from(sel.head, down, &look, window, cx);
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

    /// Page Up / Page Down: a viewport of rows, minus one for context.
    fn page(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.buf.selection();
        let look = Look::from_theme(cx.theme());
        let lh = layout::line_height_for(look.size);
        let rows = ((self.viewport / lh) as usize).saturating_sub(1).max(1);
        let mut head = sel.head;
        for _ in 0..rows {
            let next = self.vertical_from(head, down, &look, window, cx);
            if next == head {
                break;
            }
            head = next;
        }
        let s = if select {
            Selection {
                anchor: sel.anchor,
                head,
            }
        } else {
            Selection::caret(head)
        };
        let page = lh * rows;
        self.set_selection(s, true, window, cx);
        self.scroll_to_caret = false;
        self.scroll += if down { page } else { -page };
        self.scroll_to_caret = true;
    }

    // ----- shaping ------------------------------------------------------------

    /// The shaped line `i`, as `active` (raw) or rendered. The line's slot
    /// is used when `active` is what the last frame drew.
    fn shaped(
        &mut self,
        i: usize,
        active: bool,
        look: &Look,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Cached> {
        let in_slot = active == self.active.contains(&i);
        if in_slot && let Some(c) = &self.slots[i].shaped {
            return c.clone();
        }
        let in_block = matches!(
            self.infos[i].state,
            State::FenceOpen | State::FenceBody | State::FenceClose | State::Table | State::Callout
        );
        let c = if in_block && !active {
            self.shaped_block(i, look, width, window, cx)
        } else {
            self.shaped_line(i, active, look, width, window, cx)
        };
        if in_slot {
            self.slots[i] = Slot {
                height: Some(c.height),
                shaped: Some(c.clone()),
            };
        }
        c
    }

    fn shaped_line(
        &mut self,
        i: usize,
        active: bool,
        look: &Look,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Cached> {
        let text = self.buf.text();
        // Lines of a fence, table or frontmatter are only meaningful with
        // their whole unit: alone, a body line would read as a paragraph.
        let p = if matches!(
            self.infos[i].state,
            State::FenceOpen
                | State::FenceBody
                | State::FenceClose
                | State::Table
                | State::Frontmatter
        ) {
            self.infos[i].unit.clone()
        } else {
            markdown::paragraph(text, &self.infos, i)
        };
        let (pb, pe) = (
            self.infos[p.start].range.start,
            self.infos[p.end - 1].range.end,
        );
        let para = &text[pb..pe];
        let k = i - p.start;
        let lr = &self.infos[i].range;
        let marked = self
            .marked
            .as_ref()
            .filter(|m| lr.start <= m.start && m.start <= lr.end)
            .map(|m| m.start - lr.start..m.end.min(lr.end) - lr.start);
        let key = layout::key(para, k, active, width, look, marked.as_ref());
        if let Some(c) = self.cache.get(&key) {
            return c.clone();
        }
        let c = Rc::new(layout::shape(
            window,
            cx,
            &self.env,
            look,
            para,
            k,
            active,
            width,
            marked.as_ref(),
        ));
        if !c.volatile {
            if self.cache.len() > 4000 {
                self.cache.clear();
            }
            self.cache.insert(key, c.clone());
        }
        c
    }

    /// A line of a rendered code block, table or callout: the first line
    /// draws the whole block, the others take no room.
    fn shaped_block(
        &mut self,
        i: usize,
        look: &Look,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Cached> {
        let info = &self.infos[i];
        let unit = info.unit.clone();
        if i != unit.start {
            return Rc::new(Cached::member(info.range.clone()));
        }
        let text = self.buf.text();
        let (ub, ue) = (
            self.infos[unit.start].range.start,
            self.infos[unit.end - 1].range.end,
        );
        let utext = &text[ub..ue];
        let state = info.state;
        let leader = info.range.clone();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(utext, &mut h);
        let unit_hash = std::hash::Hasher::finish(&h);
        let folded = (state == State::Callout).then(|| {
            self.folds.get(&unit_hash).copied().unwrap_or_else(|| {
                blocks::callout_header(&text[leader.clone()])
                    .is_some_and(|(_, f, _)| f == Some(false))
            })
        });
        let key = layout::key(
            utext,
            usize::from(folded == Some(true)),
            false,
            width,
            look,
            None,
        ) ^ 0x9E37_79B9_7F4A_7C15;
        if let Some(c) = self.cache.get(&key) {
            return c.clone();
        }
        let local = block_layout::infos_of(utext);
        let built = match state {
            State::FenceOpen | State::FenceBody | State::FenceClose => {
                block_layout::code(window, look, utext, &local, width)
            }
            State::Table => block_layout::table(window, cx, &self.env, look, utext, &local, width),
            _ => block_layout::callout(
                window,
                cx,
                &self.env,
                look,
                utext,
                &local,
                width,
                folded == Some(true),
            ),
        };
        let c = match built {
            Some(b) => Rc::new(Cached::block(leader, b)),
            None => self.shaped_line(i, true, look, width, window, cx),
        };
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        self.cache.insert(key, c.clone());
        c
    }

    // ----- hit testing -----------------------------------------------------------

    /// The line, layout and source offset under window point `p`, using the
    /// last frame.
    fn hit_detail(&self, p: Point<Pixels>) -> Option<Hit> {
        let snap = self.snapshot.as_ref()?;
        let (idx, top, c) = snap
            .lines
            .iter()
            .find(|(_, top, c)| p.y < *top + c.height)
            .or(snap.lines.last())?;
        let below = snap
            .lines
            .last()
            .is_some_and(|(_, t, c)| p.y >= *t + c.height);
        let y_in = (p.y - *top).clamp(px(0.0), c.height);
        let local = point(p.x - snap.x0, y_in - c.pad_top);
        let start = self.infos.get(*idx)?.range.start;
        let disp = c.index_for(point(local.x, local.y.max(px(0.0))));
        let src = if below {
            self.buf.len()
        } else {
            start + index_at(c, point(local.x, y_in))
        };
        Some(Hit {
            line: *idx,
            cached: c.clone(),
            local,
            src,
            disp,
        })
    }

    /// The source offset under window point `p`.
    fn hit(&self, p: Point<Pixels>) -> Option<usize> {
        self.hit_detail(p).map(|h| h.src)
    }

    /// The link under a hit, if the pointer is on its text. Compared in
    /// display offsets: the markers around a rendered link are hidden, so
    /// the caret stop of a click on its first letter is before them.
    fn link_in(&self, h: &Hit) -> Option<LinkTarget> {
        if h.cached.block.is_some() || h.cached.member {
            return None;
        }
        let d = &h.cached.display;
        h.cached
            .links
            .iter()
            .find(|l| {
                d.src_to_disp(l.range.start) <= h.disp && h.disp <= d.src_to_disp(l.range.end)
            })
            .map(|l| l.target.clone())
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

    // ----- test probes -------------------------------------------------------------

    /// Window position of the first row of line `line` at source offset
    /// `off` (a character of the line is drawn there), from the last frame.
    #[cfg(test)]
    pub fn point_for_test(&self, off: usize) -> Option<Point<Pixels>> {
        let snap = self.snapshot.as_ref()?;
        let li = markdown::line_at(&self.infos, off);
        let (_, top, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        let d = c.display.src_to_disp(off - self.infos[li].range.start);
        let p = c.pos_for(d);
        Some(point(
            snap.x0 + p.x + px(2.0),
            *top + c.pad_top + p.y + c.line_height * 0.5,
        ))
    }

    /// Window position of the middle of the checkbox of line `li`.
    #[cfg(test)]
    pub fn checkbox_point_for_test(&self, li: usize) -> Option<Point<Pixels>> {
        let snap = self.snapshot.as_ref()?;
        let (_, top, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        let (_, disp) = c.display.glyph_ranges().into_iter().next()?;
        let (a, b) = (c.pos_for(disp.start).x, c.pos_for(disp.end).x);
        Some(point(
            snap.x0 + (a + b) * 0.5,
            *top + c.pad_top + c.line_height * 0.5,
        ))
    }

    /// For the wrapped list item on line `li`: the hanging indent, the
    /// display offset where its second row starts, the offset a click just
    /// inside the indent of that row gives, one just left of the indent, and
    /// the row count. A hanging item gives equal offsets.
    #[cfg(test)]
    pub fn hang_probe_for_test(&self, li: usize) -> Option<(Pixels, usize, usize, usize, usize)> {
        let snap = self.snapshot.as_ref()?;
        let (_, _, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        let lh = c.line_height;
        let start = (0..=c.display.text.len())
            .rfind(|d| c.display.text.is_char_boundary(*d) && c.pos_for(*d).y < lh)?;
        let ind = c.indent();
        let row2 = lh * 1.5;
        Some((
            ind,
            start,
            c.index_for(point(ind + px(1.0), row2)),
            c.index_for(point(ind - px(6.0), row2)),
            c.rows(),
        ))
    }

    /// The pointer is a hand: Cmd is down over a link (tests).
    #[cfg(test)]
    pub fn link_hover_for_test(&self) -> bool {
        self.link_hover
    }

    /// What each line on screen is drawn as: (line, kind, top, height) with
    /// the kind one of "text", "member" (inside a rendered block), "block",
    /// "canvas", "image".
    #[cfg(test)]
    pub fn lines_for_test(&self) -> Vec<(usize, &'static str, Pixels, Pixels)> {
        self.snapshot.as_ref().map_or_else(Vec::new, |s| {
            s.lines
                .iter()
                .map(|(i, top, c)| {
                    let kind = match (&c.ext, &c.block) {
                        (Some(layout::Ext::Canvas { .. }), _) => "canvas",
                        (Some(layout::Ext::Image { .. }), _) => "image",
                        (_, Some(_)) => "block",
                        _ if c.member => "member",
                        _ => "text",
                    };
                    (*i, kind, *top, c.height)
                })
                .collect()
        })
    }

    /// Window point in the middle of the block drawn for line `li`.
    #[cfg(test)]
    pub fn block_point_for_test(&self, li: usize) -> Option<Point<Pixels>> {
        let snap = self.snapshot.as_ref()?;
        let (_, top, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        Some(point(snap.x0 + px(40.0), *top + c.height * 0.5))
    }

    /// The rectangles of the buttons drawn over the text (tests).
    #[cfg(test)]
    pub fn hot_for_test(&self) -> Vec<Bounds<Pixels>> {
        self.snapshot
            .as_ref()
            .map_or_else(Vec::new, |s| s.hot.clone())
    }

    /// The size an inline image was drawn at (tests).
    #[cfg(test)]
    pub fn image_size_for_test(&self, li: usize) -> Option<Size<Pixels>> {
        let snap = self.snapshot.as_ref()?;
        let (_, _, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        match &c.ext {
            Some(layout::Ext::Image { size, .. }) => Some(*size),
            _ => None,
        }
    }

    /// The selection (tests).
    #[cfg(test)]
    pub fn selection_for_test(&self) -> Selection {
        self.buf.selection()
    }

    /// The scroll offset (tests).
    #[cfg(test)]
    pub fn scroll_for_test(&self) -> Pixels {
        self.scroll
    }

    /// The window position of the bottom edge of the editor (tests).
    #[cfg(test)]
    pub fn bounds_for_test(&self) -> Option<Bounds<Pixels>> {
        self.snapshot.as_ref().map(|s| s.bounds)
    }

    /// Display text of the shaped lines on screen (tests).
    #[cfg(test)]
    pub fn shown_lines_for_test(&self) -> Vec<String> {
        self.snapshot.as_ref().map_or_else(Vec::new, |s| {
            s.lines
                .iter()
                .map(|(_, _, c)| c.display.text.clone())
                .collect()
        })
    }
}

/// Source offset, relative to the line start, at the line-local point `p`
/// (origin at the top of the line, padding included) of the shaped line `c`.
fn index_at(c: &Cached, p: Point<Pixels>) -> usize {
    let p = point(p.x.max(px(0.0)), (p.y - c.pad_top).max(px(0.0)));
    if let Some(b) = &c.block {
        return b.hit(p);
    }
    c.display.disp_to_src(c.index_for(p))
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
        // No popup while a composition is open.
        self.refresh_completion(cx);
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
        let p0 = c.pos_for(c.display.src_to_disp(r.start - ls));
        let p1 = c.pos_for(c.display.src_to_disp(end - ls));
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
            .cursor(if self.link_hover {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .size_full()
            .relative()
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
            .on_action(cx.listener(|this, _: &PageUp, w, cx| this.page(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &PageDown, w, cx| this.page(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, w, cx| this.page(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, w, cx| this.page(true, true, w, cx)))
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
            .on_action(cx.listener(|this, _: &Bold, w, cx| this.wrap_selection("**", w, cx)))
            .on_action(cx.listener(|this, _: &Italic, w, cx| this.wrap_selection("*", w, cx)))
            .on_action(cx.listener(|this, _: &Strike, w, cx| this.wrap_selection("~~", w, cx)))
            .on_action(cx.listener(|this, _: &InlineCode, w, cx| this.wrap_selection("`", w, cx)))
            .on_action(cx.listener(|this, _: &BulletList, w, cx| {
                this.format(FormatCmd::List(ListKind::Bullet), w, cx)
            }))
            .on_action(cx.listener(|this, _: &NumberedList, w, cx| {
                this.format(FormatCmd::List(ListKind::Ordered), w, cx)
            }))
            .on_action(cx.listener(|this, _: &TaskList, w, cx| {
                this.format(FormatCmd::List(ListKind::Task), w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &QuoteBlock, w, cx| this.format(FormatCmd::Quote, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CodeBlock, w, cx| this.format(FormatCmd::CodeBlock, w, cx)),
            )
            .on_action(cx.listener(|_, _: &InsertLink, _, cx| cx.emit(LiveEvent::EditLink)))
            .on_action(cx.listener(|this, _: &Heading1, w, cx| this.heading(1, w, cx)))
            .on_action(cx.listener(|this, _: &Heading2, w, cx| this.heading(2, w, cx)))
            .on_action(cx.listener(|this, _: &Heading3, w, cx| this.heading(3, w, cx)))
            .on_action(cx.listener(|this, _: &Newline, w, cx| this.newline(w, cx)))
            .on_action(cx.listener(|this, _: &FormatTable, w, cx| this.format_table(w, cx)))
            .on_action(cx.listener(|this, _: &Indent, w, cx| this.tab(false, w, cx)))
            .on_action(cx.listener(|this, _: &Outdent, w, cx| this.tab(true, w, cx)))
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
            .on_action(cx.listener(|this, _: &Leave, _w, cx| {
                if !this.popup_dismiss(cx) {
                    cx.emit(LiveEvent::Leave)
                }
            }))
            .on_action(cx.listener(|_, _: &ShowCharacterPalette, w, _| w.show_character_palette()))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _w, cx| {
                this.cmd_down = e.modifiers.platform;
                this.update_link_hover(cx);
            }))
            .on_scroll(cx.listener(Self::on_wheel))
            .child(element::LiveElement {
                editor: cx.entity(),
            })
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.mirror)
                        .id("live-scrollbar")
                        .mode(ScrollbarMode::Hover)
                        .viewport_from_layout(),
                ),
            )
    }
}

impl LiveEditor {
    fn undo_redo(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.close_completion(cx);
        let done = if undo {
            self.buf.undo()
        } else {
            self.buf.redo()
        };
        if let Some(changes) = done {
            self.after_change(&changes, window, cx);
        }
    }

    // ----- completion (ADR 0010) ---------------------------------------------------

    /// Give the editor the dex behind the completion popup.
    pub fn set_completion(&mut self, shared: Rc<crate::completion::Shared>) {
        self.shared = Some(shared);
        self.popup = None;
    }

    /// The completion popup is showing (tests).
    #[cfg(test)]
    pub fn popup_for_test(&self) -> Option<(Vec<String>, usize)> {
        self.popup.as_ref().map(|p| {
            (
                p.items.iter().map(|c| c.label.clone()).collect(),
                p.selected,
            )
        })
    }

    fn close_completion(&mut self, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            self.retry = None;
            cx.notify();
        }
    }

    /// Recompute the popup for the caret: open it when an edit just made a
    /// context (`open_ok`), keep it up to date while it is open, close it
    /// when the context is gone.
    fn refresh_completion(&mut self, cx: &mut Context<Self>) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let sel = self.buf.selection();
        if !shared.enabled() || self.marked.is_some() || !sel.is_empty() {
            return self.close_completion(cx);
        }
        let Some(ctx) = complete::context_at(self.buf.text(), sel.head) else {
            self.dismissed = None;
            return self.close_completion(cx);
        };
        if self.dismissed == Some(ctx.range.start) {
            return self.close_completion(cx);
        }
        self.dismissed = None;
        if self.popup.is_none() && !self.open_ok {
            return;
        }
        let today = chrono::Local::now().date_naive();
        let look = shared.lookup(&ctx, self.buf.text(), today);
        if look.items.is_empty() && !look.loading {
            return self.close_completion(cx);
        }
        let same = self
            .popup
            .as_ref()
            .is_some_and(|p| p.ctx.kind == ctx.kind && p.ctx.range.start == ctx.range.start);
        let selected = match &self.popup {
            Some(p) if same && p.ctx.query == ctx.query => p.selected,
            _ => 0,
        };
        let chosen = same && self.popup.as_ref().is_some_and(|p| p.chosen);
        let loading = look.loading;
        self.popup = (!look.items.is_empty() || loading).then(|| Popup {
            ctx,
            selected: selected.min(look.items.len().saturating_sub(1)),
            chosen,
            items: look.items,
            loading,
        });
        if loading {
            // The headings of another note are being read: ask again.
            self.retry = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                this.update(cx, |ed, cx| {
                    if ed.popup.as_ref().is_some_and(|p| p.loading) {
                        ed.refresh_completion(cx);
                    }
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// Accept candidate `i` of the popup: the typed query (and a `]]` that is
    /// already there) become the candidate, as ONE undo step.
    pub fn accept_completion(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.popup.take() else {
            return;
        };
        self.retry = None;
        let Some(c) = p.items.get(i) else {
            return;
        };
        let edit = complete::apply(self.buf.text(), &p.ctx, &c.insert);
        self.marked = None;
        self.replace(edit.range, &edit.replacement, EditKind::Other, window, cx);
        self.set_selection(Selection::caret(edit.caret_after), false, window, cx);
        self.dismissed = None;
        cx.notify();
    }

    /// Up / Down in the popup. True when it took the key.
    fn popup_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.popup.as_mut().filter(|p| !p.items.is_empty()) else {
            return false;
        };
        let n = p.items.len();
        p.chosen = true;
        p.selected = if down {
            (p.selected + 1) % n
        } else {
            (p.selected + n - 1) % n
        };
        cx.notify();
        true
    }

    /// Enter / Tab in the popup. True when it took the key.
    fn popup_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self
            .popup
            .as_ref()
            .filter(|p| !p.items.is_empty())
            .map(|p| p.selected)
        else {
            return false;
        };
        self.accept_completion(sel, window, cx);
        true
    }

    /// Esc in the popup: close it and keep it closed for this context.
    fn popup_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.popup.as_ref() else {
            return false;
        };
        self.dismissed = Some(p.ctx.range.start);
        self.close_completion(cx);
        true
    }

    /// Enter: continue the list, task or quote; end it on an empty item.
    fn newline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An untouched language list (nothing typed, nothing picked) must not
        // swallow Enter: the block may be meant without highlighting.
        let idle_lang = self.popup.as_ref().is_some_and(|p| {
            p.ctx.kind == complete::Kind::FenceLang && p.ctx.query.is_empty() && !p.chosen
        });
        if idle_lang {
            self.close_completion(cx);
        } else if self.popup_accept(window, cx) {
            return;
        }
        let e = lists::enter(self.buf.text(), &self.infos, self.buf.selection().range());
        self.apply_edit(e, window, cx);
    }

    /// Tab / Shift+Tab: indent or outdent the item or the selected lines.
    fn tab(&mut self, outdent: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !outdent && self.popup_accept(window, cx) {
            return;
        }
        let text = self.buf.text();
        // In a raw table, Tab goes from cell to cell.
        let sel = self.buf.selection();
        let li = markdown::line_at(&self.infos, sel.head);
        if self.infos[li].state == State::Table {
            let unit = self.infos[li].unit.clone();
            if let Some(to) = blocks::table_tab(text, &self.infos, unit, sel.head, outdent) {
                self.move_to(to, false, window, cx);
            }
            return;
        }
        let unit = lists::indent_unit(text, &self.infos);
        if let Some(e) = lists::tab(
            text,
            &self.infos,
            self.buf.selection().range(),
            outdent,
            &unit,
        ) {
            self.apply_edit(e, window, cx);
        }
    }

    /// Cmd+Alt+F in a raw table: pad the cells so the pipes line up. Only on
    /// request; the table is never reformatted by itself.
    fn format_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.buf.selection().head;
        let li = markdown::line_at(&self.infos, head);
        if self.infos[li].state != State::Table {
            // The shortcut is shared with find and replace.
            cx.emit(LiveEvent::FindReplace);
            return;
        }
        let unit = self.infos[li].unit.clone();
        if let Some(e) = blocks::format_table(self.buf.text(), &self.infos, unit, head)
            && self.buf.text()[e.range.clone()] != e.text
        {
            self.apply_edit(e, window, cx);
        }
    }

    /// Cmd+B, Cmd+I and friends: toggle `marker` around the selection (or the
    /// word at the caret) as one undo step.
    fn wrap_selection(&mut self, marker: &str, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.buf.selection().range();
        let e = glyphdex_live::format::toggle_wrap(self.buf.text(), sel, marker);
        self.apply_edit(e, window, cx);
    }

    /// One toolbar command (or its shortcut): ONE undo step, and the editor
    /// keeps the focus.
    pub fn format(&mut self, cmd: FormatCmd, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.buf.text();
        let sel = self.buf.selection().range();
        let head = self.buf.selection().head;
        let wiki = matches!(cmd, FormatCmd::Wikilink);
        let e = match &cmd {
            FormatCmd::Bold => format::toggle_wrap(text, sel, "**"),
            FormatCmd::Italic => format::toggle_wrap(text, sel, "*"),
            FormatCmd::Strike => format::toggle_wrap(text, sel, "~~"),
            FormatCmd::Code => format::toggle_wrap(text, sel, "`"),
            FormatCmd::Heading(level) => format::set_heading(text, head, *level),
            FormatCmd::List(kind) => format::toggle_list(text, sel, *kind),
            FormatCmd::Quote => format::toggle_quote(text, sel),
            FormatCmd::Callout(kind) => format::toggle_callout(text, sel, kind),
            FormatCmd::CodeBlock => format::code_block(text, sel, ""),
            FormatCmd::Rule => format::insert_rule(text, sel),
            FormatCmd::Table(rows, cols) => format::insert_table(text, sel, *rows, *cols),
            FormatCmd::Mermaid => format::insert_mermaid(text, sel),
            FormatCmd::Link { label, url } => format::insert_link(text, sel, label, url),
            FormatCmd::Wikilink => format::insert_wikilink(text, sel),
            FormatCmd::Indent => return self.tab(false, window, cx),
            FormatCmd::Outdent => return self.tab(true, window, cx),
        };
        self.apply_edit(e, window, cx);
        if wiki {
            // Open the note completion inside the new `[[]]`.
            self.open_ok = true;
            self.refresh_completion(cx);
            self.open_ok = false;
        }
        window.focus(&self.focus, cx);
    }

    /// Where the floating bar goes: the start of a non-empty selection as
    /// (left, top, line height, editor width) relative to the editor, or
    /// `None` without a selection, while the mouse is still selecting, or
    /// when the start is out of view.
    pub fn selection_anchor(&self) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let sel = self.buf.selection();
        if sel.is_empty() || self.selecting || self.marked.is_some() {
            return None;
        }
        let snap = self.snapshot.as_ref()?;
        let start = sel.range().start;
        let li = markdown::line_at(&self.infos, start);
        let (_, top, c) = snap.lines.iter().find(|(i, _, _)| *i == li)?;
        let p = c.pos_for(c.display.src_to_disp(start - self.infos[li].range.start));
        Some((
            snap.x0 + p.x - snap.bounds.origin.x,
            *top + c.pad_top + p.y - snap.bounds.origin.y,
            c.line_height,
            snap.bounds.size.width,
        ))
    }

    /// What the caret is in, for the toolbar buttons.
    pub fn active_formats(&self) -> format::Active {
        let key = (self.rev, self.buf.selection().range());
        if let Some((k, a)) = &*self.active_cache.borrow()
            && *k == key
        {
            return a.clone();
        }
        let a = format::active_formats(self.buf.text(), key.1.clone());
        *self.active_cache.borrow_mut() = Some((key, a.clone()));
        a
    }

    /// The link under the selection, or the selected text: what the link
    /// popover starts with, and whether it edits an existing link.
    pub fn link_seed(&self) -> (String, String, bool) {
        let sel = self.buf.selection().range();
        match format::link_at(self.buf.text(), sel.start) {
            Some(l) => (l.label, l.url, true),
            None => (self.buf.text()[sel].to_string(), String::new(), false),
        }
    }

    /// Cmd+1 to Cmd+3: the line becomes a heading of that level, or plain.
    fn heading(&mut self, level: usize, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.buf.selection().head;
        let e = glyphdex_live::format::toggle_heading(self.buf.text(), head, level);
        self.apply_edit(e, window, cx);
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
            // Right after a drawing: ask before eating its placeholder.
            let li = markdown::line_at(&self.infos, sel.head);
            if li > 0
                && sel.head == self.infos[li].range.start
                && let Some(id) = self.canvas_at(li - 1)
            {
                return cx.emit(LiveEvent::DeleteDrawing(id));
            }
            if let Some(e) = lists::backspace(self.buf.text(), &self.infos, sel.head) {
                return self.apply_edit(e, window, cx);
            }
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
            // Right before a drawing: ask before eating its placeholder.
            let li = markdown::line_at(&self.infos, sel.head);
            if li + 1 < self.infos.len()
                && sel.head == self.infos[li].range.end
                && let Some(id) = self.canvas_at(li + 1)
            {
                return cx.emit(LiveEvent::DeleteDrawing(id));
            }
            let to = motions::next_boundary(self.buf.text(), sel.head);
            if to == sel.head {
                return;
            }
            self.replace(sel.head..to, "", EditKind::Delete, window, cx);
        } else {
            self.replace(sel.range(), "", EditKind::Delete, window, cx);
        }
    }

    /// Tick or untick the task on line `li`, as the Preview does (the Tasks
    /// plugin convention in `task_edit`), as one undo step. The selection
    /// stays where it is.
    fn toggle_task(&mut self, li: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.buf.text();
        let r = self.infos[li].range.clone();
        let line = &text[r.clone()];
        let checked = line.contains("[ ]");
        let today = chrono::Local::now().date_naive();
        let Some(new) = crate::task_edit::toggle_task(text, li, checked, today) else {
            return;
        };
        let new_end = r.end + new.len() - text.len();
        let new_line = new[r.start..new_end].to_string();
        let sel = self.buf.selection();
        let delta = new_line.len() as isize - line.len() as isize;
        let r_end = r.end;
        let map = |o: usize| -> usize {
            if o >= r_end {
                (o as isize + delta) as usize
            } else {
                o
            }
        };
        self.marked = None;
        self.replace(r, &new_line, EditKind::Other, window, cx);
        self.buf.set_selection(Selection {
            anchor: map(sel.anchor),
            head: map(sel.head),
        });
        // Ticking is a click on a checkbox, not typing at the caret: the view
        // stays where it is, even when the caret is far above or below it.
        self.scroll_to_caret = false;
        window.notify_text_selection_changed(&self.focus);
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Buttons drawn over the text handle their own clicks.
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.hot.iter().any(|r| r.contains(&e.position)))
        {
            return;
        }
        let Some(h) = self.hit_detail(e.position) else {
            return;
        };
        // A drawing: double click edits it; a single click only focuses.
        if let Some(layout::Ext::Canvas { id, .. }) = &h.cached.ext {
            if e.click_count >= 2 {
                cx.emit(LiveEvent::OpenDrawing(id.clone()));
            }
            return;
        }
        // The title of a foldable callout folds and unfolds it.
        if let Some(b) = &h.cached.block
            && let Some(f) = b.fold
            && f.contains(&point(h.local.x, h.local.y))
            && !self.active.contains(&h.line)
        {
            return self.toggle_fold(h.line, cx);
        }

        self.marked = None;
        // Cmd+click follows a link and leaves the caret alone.
        if e.modifiers.platform
            && let Some(t) = self.link_in(&h)
        {
            cx.emit(LiveEvent::OpenLink(t));
            return;
        }
        // A click on a rendered checkbox ticks it.
        let plain = !e.modifiers.platform && !e.modifiers.shift && e.click_count == 1;
        if plain
            && matches!(h.cached.kind, LineKind::Task { .. })
            && !self.active.contains(&h.line)
            && h.cached.glyph_at(h.local).is_some()
        {
            return self.toggle_task(h.line, window, cx);
        }
        let at = h.src;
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

    /// Fold or unfold the callout whose first line is `line`.
    fn toggle_fold(&mut self, line: usize, cx: &mut Context<Self>) {
        let text = self.buf.text();
        let unit = self.infos[line].unit.clone();
        let utext = &text[self.infos[unit.start].range.start..self.infos[unit.end - 1].range.end];
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(utext, &mut h);
        let key = std::hash::Hasher::finish(&h);
        let by_marker = blocks::callout_header(&text[self.infos[line].range.clone()])
            .is_some_and(|(_, f, _)| f == Some(false));
        let now = self.folds.get(&key).copied().unwrap_or(by_marker);
        self.folds.insert(key, !now);
        self.slots[line] = Slot::default();
        self.unmeasured = true;
        cx.notify();
    }

    fn update_link_hover(&mut self, cx: &mut Context<Self>) {
        let over = self.cmd_down
            && self
                .last_mouse
                .and_then(|p| self.hit_detail(p))
                .is_some_and(|h| self.link_in(&h).is_some());
        if over != self.link_hover {
            self.link_hover = over;
            cx.notify();
        }
    }

    /// Pointer over the editor: remember where, for the link cursor.
    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.last_mouse = Some(e.position);
        self.cmd_down = e.modifiers.platform;
        self.update_link_hover(cx);
        // The copy button of a code block shows while the pointer is over it.
        let over = self.hit_detail(e.position).and_then(|h| {
            let c = &h.cached;
            let top = self
                .snapshot
                .as_ref()?
                .lines
                .iter()
                .find(|(i, _, _)| *i == h.line)?
                .1;
            let inside = e.position.y >= top && e.position.y < top + c.height;
            (inside && c.block.as_ref().is_some_and(|b| b.copy.is_some())).then_some(h.line)
        });
        let hot = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.hot.iter().any(|r| r.contains(&e.position)));
        let over = over.or(if hot { self.hover_code } else { None });
        if over != self.hover_code {
            self.hover_code = over;
            cx.notify();
        }
    }

    /// Any pointer movement in the window (see the element): extends a drag
    /// selection, also past the edges of the editor, where the frame loop
    /// keeps scrolling (`autoscroll`).
    fn drag_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if !e.dragging() {
            self.selecting = false;
            return;
        }
        self.last_mouse = Some(e.position);
        if let Some(at) = self.hit(e.position) {
            self.drag_to(at, window, cx);
        }
        cx.notify();
    }

    /// Extend the drag selection to `at`, by word or line when it began
    /// with a double or triple click.
    fn drag_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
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
        if s != sel {
            self.set_selection(s, false, window, cx);
            // Scrolling follows the pointer, not the caret.
            self.scroll_to_caret = false;
        }
    }

    fn on_wheel(&mut self, e: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let lh = layout::line_height_for(px(16.0));
        let d = e.delta.pixel_delta(lh);
        self.scroll -= d.y;
        self.scroll_to_caret = false;
        cx.notify();
    }
}
