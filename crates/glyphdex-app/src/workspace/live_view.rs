//! Live preview editing (ADR 0008): the note is shown rendered, block by
//! block; the block being edited is a plain text area holding that block's
//! markdown source. Every change goes straight into the `Session` (autosave,
//! atomic write, conflict refusal) as `prefix + block + suffix`, so text
//! outside the block, the frontmatter and the drawing payload are never
//! touched, and an unedited note is never rewritten.

use std::hash::{Hash as _, Hasher as _};

use glyphdex_core::{Note, config::EditMode};
use gpui_kit::component::{
    ActiveTheme as _,
    input::{Escape, InputEvent, MoveDown, MoveUp, Textarea, TextareaState},
    text::TextView,
};
use gpui_kit::*;

use super::{Mode, View, Workspace};
use crate::{
    edit_view, links,
    live_preview::{self, Block, Kind},
    task_edit,
};

/// The block being edited, as the text around it.
pub(super) struct LiveEdit {
    /// The note up to the start of the block (for the tail: the whole note
    /// and the line breaks that make the new paragraph).
    prefix: String,
    /// The note after the block's last line (its line break and the rest).
    suffix: String,
    /// Length of the line break and blank lines that follow the block.
    term_len: usize,
    /// A new paragraph after the last block: an empty one changes nothing.
    tail: bool,
    /// The note when editing began.
    original: String,
    /// What the text area held after loading (it may normalize line endings).
    synced: String,
    /// False until the user changes the text: merely opening a block never
    /// rewrites the note.
    touched: bool,
}

impl LiveEdit {
    fn compose(&self, block: &str) -> String {
        if self.tail && block.trim().is_empty() {
            return self.original.clone();
        }
        format!("{}{block}{}", self.prefix, self.suffix)
    }
}

pub(super) fn new_state(window: &mut Window, cx: &mut Context<Workspace>) -> Entity<TextareaState> {
    cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 400))
}

pub(super) fn subscribe(
    state: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Subscription {
    cx.subscribe_in(
        state,
        window,
        |this: &mut Workspace, state, event: &InputEvent, _window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                this.on_live_change(&text, cx);
            }
        },
    )
}

fn hash_of(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Workspace {
    pub(super) fn live_enabled(&self) -> bool {
        self.view == View::Note
            && self.mode == Mode::Edit
            && self.config.edit_mode == EditMode::Blocks
    }

    fn body_start(&self) -> usize {
        task_edit::line_start(&self.session.text, self.note.body_line)
            .unwrap_or(self.session.text.len())
    }

    /// Drop the edit when the note changed under it (reload, drawing, rename).
    pub(super) fn live_check(&mut self, cx: &App) {
        let ok = self.live.as_ref().is_none_or(|l| {
            l.compose(self.live_state.read(cx).value().as_ref()) == self.session.text
        });
        if !ok {
            self.live = None;
        }
    }

    fn on_live_change(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if !live.touched && text == live.synced {
            return;
        }
        live.touched = true;
        let full = live.compose(text);
        if self.session.set_text(&full) {
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// Edit the block holding `offset` (a byte offset in the note) with the
    /// caret `caret` bytes into it (`None`: at its end). False if that is not
    /// an editable block.
    pub(super) fn live_activate(
        &mut self,
        offset: usize,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = self.session.text.clone();
        let blocks = live_preview::split(&text, self.body_start());
        let Some(b) = live_preview::block_at(&blocks, offset).map(|i| &blocks[i]) else {
            return false;
        };
        if b.kind != Kind::Text {
            return false;
        }
        self.live = Some(LiveEdit {
            prefix: text[..b.range.start].to_string(),
            suffix: text[b.content_end..].to_string(),
            term_len: b.range.end - b.content_end,
            tail: false,
            original: text.clone(),
            synced: String::new(),
            touched: false,
        });
        self.live_load(b.content(&text), caret, window, cx);
        true
    }

    /// Edit a new, empty paragraph after the last block.
    pub(super) fn live_activate_tail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.session.text.clone();
        let pad = live_preview::tail_pad(&text);
        self.live = Some(LiveEdit {
            prefix: format!("{text}{pad}"),
            suffix: String::new(),
            term_len: 0,
            tail: true,
            original: text,
            synced: String::new(),
            touched: false,
        });
        self.live_load("", None, window, cx);
    }

    fn live_load(
        &mut self,
        content: &str,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.live_state.clone();
        state.update(cx, |s, cx| s.set_value(content.to_string(), window, cx));
        let synced = state.read(cx).value().to_string();
        let mut at = caret.unwrap_or(synced.len()).min(synced.len());
        while !synced.is_char_boundary(at) {
            at -= 1;
        }
        if let Some(l) = self.live.as_mut() {
            l.synced = synced;
        }
        state.update(cx, |s, cx| {
            s.set_selected_range(at..at, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Start editing when Edit opens: the first block, or a new paragraph in
    /// an empty note.
    pub(super) fn live_enter(
        &mut self,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.live_check(cx);
        let bs = self.body_start();
        let first = {
            let blocks = live_preview::split(&self.session.text, bs);
            blocks
                .iter()
                .find(|b| b.kind == Kind::Text)
                .map(|b| b.range.start)
        };
        let offset = at.unwrap_or_else(|| first.unwrap_or(bs)).max(bs);
        let caret = Some(at.map_or(0, |a| a.saturating_sub(self.block_start_of(a))));
        if !self.live_activate(offset, caret, window, cx) {
            self.live_activate_tail(window, cx);
        }
    }

    fn block_start_of(&self, offset: usize) -> usize {
        let blocks = live_preview::split(&self.session.text, self.body_start());
        live_preview::block_at(&blocks, offset).map_or(0, |i| blocks[i].range.start)
    }

    /// The caret as a byte offset in the whole note.
    pub(super) fn live_caret(&self, cx: &App) -> Option<usize> {
        let live = self.live.as_ref()?;
        let at = self.live_state.read(cx).cursor();
        Some(live.prefix.len() + at)
    }

    /// Switch between the editing flavours while editing, keeping the caret.
    pub fn set_edit_mode(&mut self, mode: EditMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.edit_mode == mode {
            return;
        }
        let editing = self.view == View::Note && self.mode == Mode::Edit;
        // The caret as an offset in the whole note, from the flavour we leave.
        let caret = if !editing {
            None
        } else {
            match self.config.edit_mode {
                EditMode::Blocks => self.live_caret(cx),
                EditMode::Live => {
                    let view_len = edit_view::split(&self.session.text).0.len();
                    let delta = self.session.text.len().saturating_sub(view_len);
                    Some(self.live_editor.read(cx).caret() + delta)
                }
                EditMode::Source => {
                    let view_len = self.editor.read(cx).value().len();
                    let delta = self.session.text.len().saturating_sub(view_len);
                    Some(self.editor.read(cx).cursor() + delta)
                }
            }
        };
        let mut config = self.config.clone();
        config.edit_mode = mode;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Editing mode not saved: {e}"));
        }
        self.config = config;
        if editing {
            self.refresh_note();
            match mode {
                EditMode::Blocks => {
                    self.live_enter(caret, window, cx);
                }
                EditMode::Live => {
                    self.live = None;
                    self.live_editor_enter(caret, window, cx);
                }
                EditMode::Source => {
                    self.live = None;
                    self.sync_source_editor(window, cx);
                    let delta = {
                        let view_len = edit_view::split(&self.session.text).0.len();
                        self.session.text.len().saturating_sub(view_len)
                    };
                    let at = caret.map_or(0, |c| c.saturating_sub(delta));
                    self.editor.update(cx, |e, cx| {
                        e.set_selected_range(at..at, cx);
                        e.focus(window, cx);
                    });
                }
            }
        }
        cx.notify();
    }

    // ----- the live editor (ADR 0009) ------------------------------------------

    pub(super) fn live_editor_enabled(&self) -> bool {
        self.view == View::Note
            && self.mode == Mode::Edit
            && self.config.edit_mode == EditMode::Live
    }

    /// Show the note in the live editor, the caret at offset `caret` of the
    /// whole note (`None`: the start), and focus it.
    pub(super) fn live_editor_enter(
        &mut self,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (view, hidden) = edit_view::split(&self.session.text);
        let delta = self.session.text.len().saturating_sub(view.len());
        self.hidden = hidden;
        let at = caret.map_or(0, |c| c.saturating_sub(delta)).min(view.len());
        self.live_editor.update(cx, |e, cx| e.load(&view, at, cx));
        self.live_synced = self.session.text.clone();
        self.live_env(cx);
        let h = self.live_editor.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// Cmd+click on a link in the live editor: a wikilink opens that note, a
    /// web address opens in the browser.
    pub(super) fn open_live_link(
        &mut self,
        target: &glyphdex_live::markdown::LinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glyphdex_live::markdown::LinkTarget;
        let url = match target {
            LinkTarget::Wiki(t) => format!("{}{}", links::SCHEME, links::encode(t)),
            LinkTarget::Url(u) => u.clone(),
        };
        // Cmd+click is the only way to follow a link here: a new tab.
        self.follow_link_in(&url, true, window, cx);
    }

    /// The editor changed the text: into the session, like the Source editor.
    pub(super) fn on_live_editor_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.live_editor.read(cx).text().to_string();
        self.on_editor_change(&text, cx);
        self.live_synced = self.session.text.clone();
    }

    /// Reload the editor when the note changed under it (a reload from disk,
    /// a rename, a drawing edit), keeping the caret where it was.
    pub(super) fn live_editor_check(&mut self, cx: &mut Context<Self>) {
        if !self.live_editor_enabled() || self.live_synced == self.session.text {
            return;
        }
        let (view, hidden) = edit_view::split(&self.session.text);
        self.hidden = hidden;
        // The drawings come from the note's payloads: re-read them, or a
        // drawing added or changed under the editor shows as `{canvas: id}`.
        self.refresh_note();
        let at = self.live_editor.read(cx).caret().min(view.len());
        self.live_editor.update(cx, |e, cx| e.load(&view, at, cx));
        self.live_synced = self.session.text.clone();
        self.live_env(cx);
    }

    /// Tell the live editor what the open note provides: its drawings and
    /// the dex its images live in.
    fn live_env(&mut self, cx: &mut Context<Self>) {
        let scenes = self.note.scenes.clone();
        let dex = self.vault_root().map(std::path::Path::to_path_buf);
        let note_dir = match (&dex, &self.session.rel) {
            (Some(d), Some(rel)) => d
                .join(rel)
                .parent()
                .map_or_else(|| d.clone(), |p| p.to_path_buf()),
            (Some(d), None) => d.clone(),
            _ => std::path::PathBuf::new(),
        };
        self.live_editor
            .update(cx, |e, cx| e.set_env(scenes, dex.as_deref(), &note_dir, cx));
    }

    /// Put the session text in the Source editor (it is not kept in step
    /// while the Live preview edits).
    pub(super) fn sync_source_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (view, hidden) = edit_view::split(&self.session.text);
        if self.editor.read(cx).value().as_ref() == view {
            self.hidden = hidden;
            return;
        }
        self.hidden = hidden;
        self.editor
            .update(cx, |e, cx| e.set_value(view, window, cx));
    }

    /// The caret as an offset in the Source editor's text, for inserting a
    /// drawing after the caret line.
    pub(super) fn live_caret_in_view(&self, cx: &App) -> Option<usize> {
        let at = self.live_caret(cx)?;
        let view_len = edit_view::split(&self.session.text).0.len();
        Some(at.saturating_sub(self.session.text.len().saturating_sub(view_len)))
    }

    /// Up / Down at the first / last row of the block moves to the next
    /// editable block. True when the key was used.
    fn live_nav(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(live) = self.live.as_ref() else {
            return false;
        };
        let state = self.live_state.read(cx);
        let value = state.value();
        let at = state.cursor().min(value.len());
        // Only on the first / last visual row.
        let on_edge = match state.cursor_layout() {
            Some((cursor, line_height)) => {
                let bounds = state.input_bounds();
                if down {
                    cursor.bottom() + line_height * 0.5 >= bounds.bottom()
                } else {
                    cursor.top() - line_height * 0.5 <= bounds.top()
                }
            }
            None => {
                if down {
                    !value[at..].contains('\n')
                } else {
                    !value[..at].contains('\n')
                }
            }
        };
        if !on_edge {
            return false;
        }
        let start = live.prefix.len();
        let end = start + value.len() + live.term_len;
        let text = self.session.text.clone();
        let blocks = live_preview::split(&text, self.body_start());
        let target = if down {
            live_preview::next_text(&blocks, end)
        } else {
            live_preview::prev_text(&blocks, start)
        };
        let Some(b) = target else {
            return false;
        };
        let caret = if down { Some(0) } else { None };
        self.live_activate(b.range.start, caret, window, cx)
    }

    pub(super) fn on_live_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "escape" => {
                self.toggle_mode(window, cx);
                true
            }
            "up" => self.live_nav(false, window, cx),
            "down" => self.live_nav(true, window, cx),
            _ => false,
        }
    }

    /// A task checkbox of the rendered block starting at `block_start`.
    pub(super) fn live_toggle_task(
        &mut self,
        block_start: usize,
        offset: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = task_edit::line_of(&self.session.text, block_start)
            + task_edit::line_of(&self.live_block_text(block_start), offset);
        self.live = None;
        self.toggle_open_note_task(line, checked, window, cx);
    }

    fn live_block_text(&self, start: usize) -> String {
        let blocks = live_preview::split(&self.session.text, self.body_start());
        blocks
            .iter()
            .find(|b| b.range.start == start)
            .map(|b| b.content(&self.session.text).to_string())
            .unwrap_or_default()
    }

    // ----- rendering --------------------------------------------------------

    fn live_block(
        &self,
        text: &str,
        links: &[glyphdex_core::note::WikiLink],
        key: usize,
        b: &Block,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match b.kind {
            Kind::Blank => return div().into_any_element(),
            Kind::Canvas | Kind::Text => {}
        }
        let content = b.content(text);
        let source = links::rewrite_wikilinks(content, b.range.start, links);
        let id = format!("lb-{key}-{:x}", hash_of(&source));
        let this = cx.entity();
        let (start, md_start) = (b.range.start, b.range.start);
        let view = TextView::markdown(id, SharedString::from(source))
            .markdown_extensions(self.markdown_extensions(cx))
            .selectable(true)
            .on_link_click({
                let this = this.clone();
                move |url, event, window, cx| {
                    let url = url.to_string();
                    let new_tab = event.modifiers().platform;
                    this.update(cx, |ws, cx| ws.follow_link_in(&url, new_tab, window, cx));
                }
            })
            .on_task_toggle({
                let this = this.clone();
                move |event, window, cx| {
                    let (at, checked) = (event.marker_range().start, event.checked());
                    this.update(cx, |ws, cx| {
                        ws.live_toggle_task(md_start, at, checked, window, cx)
                    });
                }
            });
        let wrap = div().id(("live-block", key)).child(view);
        if b.kind == Kind::Canvas {
            return wrap.into_any_element();
        }
        wrap.cursor_text()
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                // A drag selects text; only a click edits.
                let moved = match ev {
                    ClickEvent::Mouse(m) => {
                        let d = m.up.position - m.down.position;
                        d.x.abs().max(d.y.abs())
                    }
                    _ => px(0.0),
                };
                if moved < px(4.0) {
                    this.live_activate(start, None, window, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn render_live(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let text = self.session.text.clone();
        let bs = self.body_start();
        let links = if text.contains("[[") {
            Note::parse(&text).links
        } else {
            Vec::new()
        };
        let (before, active, after) = match &self.live {
            Some(l) => {
                let block_len = self.live_state.read(cx).value().len();
                let a_start = if l.tail && self.live_state.read(cx).value().trim().is_empty() {
                    text.len()
                } else {
                    l.prefix.len()
                };
                let a_end = (a_start + block_len + l.term_len).min(text.len());
                let before = live_preview::split(&text[..a_start], bs);
                let after = live_preview::split(&text, a_end);
                (before, true, after)
            }
            None => (live_preview::split(&text, bs), false, Vec::new()),
        };
        let mut col = div()
            .max_w(px(crate::canvas_plugin::READING_WIDTH))
            .flex()
            .flex_col()
            .gap_1();
        let mut key = 0;
        for b in &before {
            col = col.child(self.live_block(&text, &links, key, b, cx));
            key += 1;
        }
        if active {
            col = col.child(
                div()
                    .id("live-editor")
                    .my_1()
                    .pl_3()
                    .border_l_2()
                    .border_color(theme.link)
                    .child(
                        Textarea::new(&self.live_state)
                            .appearance(false)
                            .bordered(false),
                    ),
            );
        }
        for b in &after {
            col = col.child(self.live_block(&text, &links, key, b, cx));
            key += 1;
        }
        // Below the last block: click to write a new paragraph.
        col = col.child(
            div()
                .id("live-tail")
                .min_h(px(120.0))
                .cursor_text()
                .on_click(cx.listener(|this, _, window, cx| this.live_click_tail(window, cx))),
        );
        if let Some(notice) = &self.notice {
            col = col.child(
                div()
                    .mt_3()
                    .text_sm()
                    .text_color(rgb(0xd1242f))
                    .child(notice.clone()),
            );
        }
        div()
            .id("live")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_8()
            // Actions run before key listeners, so these are caught as the
            // actions the text area is about to receive.
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.on_live_key("up", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.on_live_key("down", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.on_live_key("escape", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(col)
    }

    /// Click below the text: edit the end of the last block, or a new
    /// paragraph when the note ends with a drawing.
    fn live_click_tail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let blocks = live_preview::split(&self.session.text, self.body_start());
        match blocks.last() {
            Some(b) if b.kind == Kind::Text => {
                self.live_activate(b.range.start, None, window, cx);
            }
            _ => self.live_activate_tail(window, cx),
        }
    }
}
