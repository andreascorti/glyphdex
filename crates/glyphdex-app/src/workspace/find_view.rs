//! Cmd+F find and replace for the open note (ADR 0014), in Preview, the Live
//! editor and the Source editor.
//!
//! One bar at the top right of the note area. The match logic is pure and
//! lives in `glyphdex_live::find`; this file drives the three views:
//!
//! - Preview searches the *rendered* text (what the reader sees, no markdown
//!   markers) and paints through the text view's range highlights.
//! - The Live editor searches the source and keeps the matches that show as
//!   text when no line is being edited (`LiveEditor::visible_matches`).
//! - The Source editor searches the source and paints range decorations.
//!
//! Replace exists in the two editors only; it is one undo step.

use std::ops::Range;

use glyphdex_core::config::EditMode;
use glyphdex_live::find::{self, Options, Query};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _,
    button::*,
    input::{
        Input, InputEvent, InputState, RangeDecoration, RangeDecorationCollection,
        RangeDecorationStyle,
    },
    text::RenderedText,
};
use gpui_kit::*;

use super::{Mode, View, Workspace};

/// Highlights: the accent sky blue, amber for the current match.
const MATCH: u32 = 0x52B1F75C;
const CURRENT: u32 = 0xF5A623B0;

/// Which view the bar searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Preview,
    Live,
    Source,
}

/// What a search was made for; a change recomputes the matches.
type Key = (Option<String>, Target, u64, usize);

pub(super) struct Find {
    pub(super) query: Entity<InputState>,
    pub(super) replacement: Entity<InputState>,
    opts: Options,
    pub(super) replace_open: bool,
    matches: Vec<Range<usize>>,
    pub(super) cur: Option<usize>,
    error: Option<String>,
    key: Option<Key>,
    /// The rendered text the Preview matches index.
    searched: Option<RenderedText>,
    /// Source editor decorations of the matches.
    deco: Option<RangeDecorationCollection>,
    /// Where the next current match is looked for from (after a replace).
    anchor: Option<usize>,
    _subs: Vec<Subscription>,
}

impl Find {
    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.matches.len()
    }
    #[cfg(test)]
    pub(super) fn current(&self) -> Option<usize> {
        self.cur
    }
    #[cfg(test)]
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Workspace {
    pub(super) fn find_target(&self) -> Option<Target> {
        if self.view != View::Note {
            return None;
        }
        match (self.mode, self.config.edit_mode) {
            (Mode::Preview, _) => Some(Target::Preview),
            (Mode::Edit, EditMode::Live) => Some(Target::Live),
            (Mode::Edit, EditMode::Source) => Some(Target::Source),
            (Mode::Edit, EditMode::Blocks) => None,
        }
    }

    /// The text the bar searches now.
    fn find_text(&self, target: Target, cx: &App) -> String {
        match target {
            Target::Preview => self
                .preview_state
                .read(cx)
                .rendered_text()
                .as_str()
                .to_string(),
            Target::Live => self.live_editor.read(cx).text().to_string(),
            Target::Source => self.editor.read(cx).value().to_string(),
        }
    }

    fn find_selection(&self, target: Target, cx: &App) -> String {
        match target {
            Target::Preview => self.preview_state.read(cx).selected_text(),
            Target::Live => self.live_editor.read(cx).selection_text().to_string(),
            Target::Source => self.editor.read(cx).selected_value().to_string(),
        }
    }

    fn find_caret(&self, target: Target, cx: &App) -> usize {
        match target {
            Target::Preview => 0,
            Target::Live => self.live_editor.read(cx).caret(),
            Target::Source => self.editor.read(cx).cursor(),
        }
    }

    /// Cmd+F (`replace` false) or Cmd+Opt+F: open the bar, or focus it again,
    /// with the selection as the query.
    pub fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut target) = self.find_target() else {
            return;
        };
        let picked = self.find_selection(target, cx);
        let picked = (!picked.is_empty() && !picked.contains('\n')).then_some(picked);
        // Replace needs an editor: from Preview, switch to the configured
        // edit mode (as Cmd+E does), keeping the query, options and match.
        let from_preview = replace && target == Target::Preview;
        let prev = self.find.as_ref().map(|f| (f.cur, f.matches.len()));
        if from_preview {
            self.toggle_mode(window, cx);
            match self.find_target() {
                Some(t) if t != Target::Preview => target = t,
                _ => return,
            }
        }
        if self.find.is_none() {
            let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
            let subs = vec![cx.subscribe_in(
                &query,
                window,
                |this: &mut Workspace, _, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.find_recompute(true, cx);
                    }
                },
            )];
            self.find = Some(Find {
                query,
                replacement,
                opts: Options::default(),
                replace_open: false,
                matches: Vec::new(),
                cur: None,
                error: None,
                key: None,
                searched: None,
                deco: None,
                anchor: None,
                _subs: subs,
            });
        }
        let editable = target != Target::Preview;
        let Some(f) = self.find.as_mut() else { return };
        if replace && editable {
            f.replace_open = true;
        }
        let q = f.query.clone();
        if let Some(text) = picked {
            q.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let h = q.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        q.update(cx, |s, cx| s.select_all(window, cx));
        // Switching from Preview must not scroll the note.
        self.find_recompute(!from_preview, cx);
        if let Some((Some(cur), _)) = prev.filter(|_| from_preview)
            && let Some(f) = self.find.as_mut()
            && cur < f.matches.len()
        {
            // shortcut: same ordinal, not the same text; the Source editor also
            // counts link targets, so it can drift by those, map by text if needed.
            f.cur = Some(cur);
            self.find_apply(false, cx);
        }
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.find.take() else { return };
        let target = self.find_target();
        self.find_clear_views(&f, cx);
        let handle = match target {
            Some(Target::Live) => self.live_editor.read(cx).focus_handle(cx),
            Some(Target::Source) => self.editor.read(cx).focus_handle(cx),
            _ => self.focus.clone(),
        };
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Remove the highlights from all three views, not only the current one:
    /// a mode switch leaves the old view's highlights behind.
    fn find_clear_views(&mut self, f: &Find, cx: &mut Context<Self>) {
        self.preview_state
            .update(cx, |s, cx| s.clear_range_highlights(cx));
        self.live_editor
            .update(cx, |e, cx| e.set_find(Vec::new(), None, cx));
        if let Some(d) = &f.deco {
            d.clear(cx);
        }
    }

    /// Cmd+G / Cmd+Shift+G (and Enter in the bar): the next or previous match.
    pub fn find_step(&mut self, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            self.open_find(false, window, cx);
            return;
        }
        self.find_recompute(false, cx);
        let Some(f) = self.find.as_mut() else { return };
        f.cur = find::step(f.matches.len(), f.cur, dir);
        self.find_apply(true, cx);
        cx.notify();
    }

    /// Re-run the search over the current text. `reveal` scrolls to the
    /// current match (typing in the bar, stepping), not when the note changed
    /// under it.
    pub(super) fn find_recompute(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let Some(target) = self.find_target() else {
            return;
        };
        let Some(f) = self.find.as_ref() else { return };
        let pattern = f.query.read(cx).value().to_string();
        let opts = f.opts;
        let anchor = f
            .anchor
            .or_else(|| f.cur.and_then(|c| f.matches.get(c)).map(|m| m.start))
            .unwrap_or_else(|| self.find_caret(target, cx));
        let text = self.find_text(target, cx);
        let (matches, error) = match Query::new(&pattern, opts) {
            Ok(q) => {
                let m = q.find_all(&text);
                let m = if target == Target::Live {
                    self.live_editor.read(cx).visible_matches(m)
                } else {
                    m
                };
                (m, None)
            }
            Err(e) => (Vec::new(), Some(e)),
        };
        let searched =
            (target == Target::Preview).then(|| self.preview_state.read(cx).rendered_text());
        let key = self.find_key(target);
        // The view changed (Cmd+E, a flavour switch): the old one still
        // shows its highlights.
        if let Some(f) = self.find.take() {
            if f.key.as_ref().is_some_and(|k| k.1 != target) {
                self.find_clear_views(&f, cx);
            }
            self.find = Some(f);
        }
        let Some(f) = self.find.as_mut() else { return };
        f.cur = find::first_from(&matches, anchor);
        f.anchor = None;
        f.matches = matches;
        f.error = error;
        f.key = Some(key);
        f.searched = searched;
        self.find_apply(reveal, cx);
        cx.notify();
    }

    fn find_key(&self, target: Target) -> Key {
        (
            self.session.rel.clone(),
            target,
            self.generation,
            self.session.text.len(),
        )
    }

    /// Render-time check: the note, the view or the text changed under the
    /// bar (a tab switch, Cmd+E, a reload), so search again.
    pub(super) fn find_check(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.find_target() else {
            return;
        };
        let stale = self
            .find
            .as_ref()
            .is_some_and(|f| f.key.as_ref() != Some(&self.find_key(target)));
        if stale {
            self.find_recompute(false, cx);
        }
    }

    /// The Preview text view parsed new text: search it again.
    pub(super) fn find_preview_parsed(&mut self, cx: &mut Context<Self>) {
        if self.find_target() != Some(Target::Preview) {
            return;
        }
        let now = self.preview_state.read(cx).rendered_text();
        let same = self
            .find
            .as_ref()
            .is_some_and(|f| f.searched.as_ref() == Some(&now));
        if self.find.is_some() && !same {
            self.find_recompute(false, cx);
        }
    }

    /// Paint the matches in the view, and reveal the current one.
    fn find_apply(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let target = self.find_target();
        let Some(f) = self.find.as_ref() else { return };
        let (matches, cur) = (f.matches.clone(), f.cur);
        self.find_paint(target, &matches, cur, reveal, cx);
    }

    fn find_paint(
        &mut self,
        target: Option<Target>,
        matches: &[Range<usize>],
        cur: Option<usize>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) {
        let current = cur.and_then(|c| matches.get(c)).cloned();
        match target {
            Some(Target::Preview) => {
                let hs: Vec<_> = matches
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let c = if cur == Some(i) { CURRENT } else { MATCH };
                        gpui_kit::component::text::RangeHighlight::new(r.clone(), rgba(c))
                    })
                    .collect();
                self.preview_state.update(cx, |s, cx| {
                    if hs.is_empty() {
                        s.clear_range_highlights(cx);
                    } else {
                        // A stale range (the text moved on) is refused; the
                        // next parse searches again.
                        let _ = s.set_range_highlights(hs, cx);
                    }
                    if reveal && let Some(r) = current.clone() {
                        let _ = s.reveal_range(r, cx);
                    }
                });
            }
            Some(Target::Live) => {
                let m = matches.to_vec();
                self.live_editor.update(cx, |e, cx| {
                    e.set_find(m, cur, cx);
                    if reveal && let Some(r) = current.clone() {
                        e.reveal_offset(r.start, cx);
                    }
                });
            }
            Some(Target::Source) => {
                let decos: Vec<RangeDecoration> = matches
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let c = if cur == Some(i) { CURRENT } else { MATCH };
                        RangeDecoration::new(r.clone())
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(rgba(c).into())
                    })
                    .collect();
                let existing = self.find.as_ref().and_then(|f| f.deco.clone());
                match existing {
                    Some(d) => d.set(decos, cx),
                    None => {
                        let d = self
                            .editor
                            .update(cx, |e, cx| e.create_range_decorations_collection(decos, cx));
                        if let Some(f) = self.find.as_mut() {
                            f.deco = Some(d);
                        }
                    }
                }
                if reveal && let Some(r) = current {
                    self.editor.update(cx, |e, cx| e.set_selected_range(r, cx));
                }
            }
            None => {}
        }
    }

    pub(super) fn find_toggle(&mut self, f: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        if let Some(fd) = self.find.as_mut() {
            f(&mut fd.opts);
        }
        self.find_recompute(true, cx);
    }

    /// The current match and its replacement text.
    fn find_current_edit(&self, cx: &App) -> Option<(Range<usize>, String)> {
        let target = self.find_target()?;
        let f = self.find.as_ref()?;
        let range = f.matches.get(f.cur?)?.clone();
        let q = Query::new(&f.query.read(cx).value(), f.opts).ok()?;
        let text = self.find_text(target, cx);
        let new = q.expand(&text, &range, &f.replacement.read(cx).value());
        Some((range, new))
    }

    /// Replace the current match and move on to the next.
    pub fn find_replace_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.find_target().filter(|t| *t != Target::Preview) else {
            return;
        };
        let Some((range, new)) = self.find_current_edit(cx) else {
            return;
        };
        if let Some(f) = self.find.as_mut() {
            f.anchor = Some(range.start + new.len());
        }
        self.find_edit(target, range, &new, window, cx);
        self.find_recompute(true, cx);
    }

    /// Replace every match, as one undo step.
    pub fn find_replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.find_target().filter(|t| *t != Target::Preview) else {
            return;
        };
        let Some(f) = self.find.as_ref() else { return };
        let Ok(q) = Query::new(&f.query.read(cx).value(), f.opts) else {
            return;
        };
        let repl = f.replacement.read(cx).value().to_string();
        let text = self.find_text(target, cx);
        // Only the matches the bar counts (the live editor drops the ones in
        // hidden syntax).
        let edits: Vec<(Range<usize>, String)> = f
            .matches
            .iter()
            .map(|r| (r.clone(), q.expand(&text, r, &repl)))
            .collect();
        let Some((span, new)) = find::splice(&text, &edits) else {
            return;
        };
        if let Some(f) = self.find.as_mut() {
            f.anchor = Some(span.start);
        }
        self.find_edit(target, span, &new, window, cx);
        self.find_recompute(true, cx);
    }

    fn find_edit(
        &mut self,
        target: Target,
        range: Range<usize>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            Target::Live => self
                .live_editor
                .update(cx, |e, cx| e.replace_range(range, new, window, cx)),
            Target::Source => {
                // Keep the view where it is: replacing must not scroll.
                let scroll = self.editor.read(cx).scroll_offset();
                self.editor.update(cx, |e, cx| {
                    e.set_selected_range(range, cx);
                    e.replace(new.to_string(), window, cx);
                    e.set_scroll_offset(scroll, cx);
                });
            }
            Target::Preview => {}
        }
    }

    // ----- the bar --------------------------------------------------------

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let target = self.find_target()?;
        let theme = cx.theme().clone();
        let editable = target != Target::Preview;
        let counter = match &f.error {
            Some(e) => e.clone(),
            None if f.query.read(cx).value().is_empty() => String::new(),
            None => find::counter(f.cur, f.matches.len()),
        };
        let bad =
            f.error.is_some() || (f.matches.is_empty() && !f.query.read(cx).value().is_empty());
        let toggle = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            Button::new(id)
                .label(label)
                .tooltip(tip)
                .xsmall()
                .ghost()
                .selected(on)
        };
        let o = f.opts;
        let row1 = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("find-replace-toggle")
                    .icon(Icon::new(if f.replace_open && editable {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }))
                    .tooltip("Show replace (Cmd+Opt+F)")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.find_target() == Some(Target::Preview) {
                            this.open_find(true, window, cx);
                            return;
                        }
                        if let Some(f) = this.find.as_mut() {
                            f.replace_open = !f.replace_open;
                        }
                        this.find_focus_query(window, cx);
                        cx.notify();
                    })),
            )
            .child(div().w(px(200.0)).child(Input::new(&f.query)))
            .child(
                div()
                    .min_w(px(64.0))
                    .text_xs()
                    .text_color(if bad {
                        rgb(0xd1242f).into()
                    } else {
                        theme.muted_foreground
                    })
                    .child(counter),
            )
            .child(
                toggle("find-case", "Aa", "Match case", o.case_sensitive).on_click(cx.listener(
                    |this, _, _, cx| this.find_toggle(|o| o.case_sensitive = !o.case_sensitive, cx),
                )),
            )
            .child(
                toggle("find-word", "W", "Whole word", o.whole_word).on_click(cx.listener(
                    |this, _, _, cx| this.find_toggle(|o| o.whole_word = !o.whole_word, cx),
                )),
            )
            .child(
                toggle("find-regex", ".*", "Regular expression", o.regex).on_click(
                    cx.listener(|this, _, _, cx| this.find_toggle(|o| o.regex = !o.regex, cx)),
                ),
            )
            .child(
                Button::new("find-prev")
                    .icon(Icon::new(IconName::ChevronUp))
                    .tooltip("Previous match (Shift+Enter, Cmd+Shift+G)")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| this.find_step(-1, window, cx))),
            )
            .child(
                Button::new("find-next")
                    .icon(Icon::new(IconName::ChevronDown))
                    .tooltip("Next match (Enter, Cmd+G)")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| this.find_step(1, window, cx))),
            )
            .child(
                Button::new("find-close")
                    .icon(Icon::new(IconName::X))
                    .tooltip("Close (Esc)")
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        let row2 = (f.replace_open && editable).then(|| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .pl(px(26.0))
                .child(div().w(px(200.0)).child(Input::new(&f.replacement)))
                .child(
                    Button::new("find-replace-one")
                        .label("Replace")
                        .xsmall()
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.find_replace_one(window, cx)),
                        ),
                )
                .child(
                    Button::new("find-replace-all")
                        .label("Replace all")
                        .xsmall()
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.find_replace_all(window, cx)),
                        ),
                )
        });
        Some(
            div()
                .id("find-bar")
                .absolute()
                .top_2()
                .right_6()
                .flex()
                .flex_col()
                .gap_1()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_md()
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    let m = ev.keystroke.modifiers;
                    match ev.keystroke.key.as_str() {
                        "escape" => this.close_find(window, cx),
                        "enter" if !m.platform && !m.alt => {
                            let in_replace = this.find.as_ref().is_some_and(|f| {
                                f.replacement.read(cx).focus_handle(cx).is_focused(window)
                            });
                            if in_replace {
                                this.find_replace_one(window, cx)
                            } else {
                                this.find_step(if m.shift { -1 } else { 1 }, window, cx)
                            }
                        }
                        "g" if m.platform => {
                            this.find_step(if m.shift { -1 } else { 1 }, window, cx)
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(row1)
                .children(row2)
                .into_any_element(),
        )
    }

    fn find_focus_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.find {
            let h = f.query.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        }
    }
}
