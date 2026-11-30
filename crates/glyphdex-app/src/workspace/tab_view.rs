//! Tabs of open notes: the strip above the note, and the actions behind it
//! (new tab, close, switch, back and forward inside a tab). The editor is
//! single: showing another tab saves the open note and loads that one.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::ContextMenuExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace, file_ops, note_ops};

/// Widest a tab gets before its name is cut.
const TAB_MAX_W: f32 = 180.0;

impl Workspace {
    /// Show the note at vault path `rel` without touching the tabs.
    fn show_path(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        match self.files.iter().position(|f| f.rel == rel) {
            Some(i) => self.show_note(i, window, cx),
            None => {
                self.notice = Some(format!("No note at {rel}"));
                cx.notify();
            }
        }
    }

    /// Open `rel` in a new tab beside the active one.
    pub fn open_in_new_tab(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files.iter().any(|f| f.rel == rel) {
            return;
        }
        self.flush_save(cx);
        self.tabs.open_new(rel);
        self.show_path(rel, window, cx);
    }

    /// Cmd+T: a note is open in one tab only, so the open note cannot get a
    /// second one; say so instead of doing nothing.
    pub fn new_tab(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.notice =
            Some("A note opens in one tab only: pick another note to open it in a new tab".into());
        cx.notify();
    }

    pub fn switch_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        if let Some(rel) = self.tabs.switch(i) {
            self.show_path(&rel, window, cx);
        }
    }

    pub fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        if let Some(rel) = self.tabs.cycle(step) {
            self.show_path(&rel, window, cx);
        }
    }

    pub fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        self.flush_save(cx);
        let was_active = i == self.tabs.active();
        match self.tabs.close(i) {
            Some(rel) => self.show_path(&rel, window, cx),
            None if was_active && self.tabs.is_empty() => self.go_home(window, cx),
            None => cx.notify(),
        }
    }

    /// One note back in the active tab.
    pub fn nav_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        if let Some(rel) = self.tabs.back() {
            self.show_path(&rel, window, cx);
        }
    }

    /// One note forward in the active tab.
    pub fn nav_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        if let Some(rel) = self.tabs.forward() {
            self.show_path(&rel, window, cx);
        }
    }

    /// The row of tabs with back and forward buttons; `None` before the
    /// first note is opened.
    pub(super) fn render_tab_strip(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.tabs.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let showing = matches!(self.view, View::Note | View::Canvas);
        let nav = |id: &'static str, icon: IconName, enabled: bool, back: bool| {
            Button::new(id)
                .icon(Icon::new(icon))
                .ghost()
                .xsmall()
                .disabled(!enabled)
                .tooltip(if back {
                    "Back in this tab (Cmd+[)"
                } else {
                    "Forward in this tab (Cmd+])"
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if back {
                        this.nav_back(window, cx)
                    } else {
                        this.nav_forward(window, cx)
                    }
                }))
        };
        let mut strip = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(nav(
                "tab-back",
                IconName::ArrowLeft,
                self.tabs.can_back(),
                true,
            ))
            .child(nav(
                "tab-forward",
                IconName::ArrowRight,
                self.tabs.can_forward(),
                false,
            ));
        let ws = cx.entity();
        for (i, rel) in self.tabs.paths().enumerate() {
            let menu = file_ops::row_menu(ws.clone(), rel.to_string(), file_ops::Entry::Note);
            let active = showing && i == self.tabs.active();
            let title = note_ops::stem(rel).to_string();
            strip = strip.child(
                div()
                    .id(("tab-box", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .max_w(px(TAB_MAX_W))
                    .rounded_md()
                    .text_sm()
                    .when(active, |d| {
                        d.bg(theme.sidebar_accent)
                            .text_color(theme.sidebar_accent_foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| {
                        d.hover(|d| d.bg(theme.sidebar_accent.opacity(0.6)))
                    })
                    .child(
                        div()
                            .id(("tab", i))
                            .cursor_pointer()
                            .pl_2()
                            .py_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.switch_tab(i, window, cx)
                            }))
                            // Middle click closes, as in a browser.
                            .on_mouse_up(
                                MouseButton::Middle,
                                cx.listener(move |this, _, window, cx| {
                                    this.close_tab(i, window, cx)
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(("tab-close", i))
                            .cursor_pointer()
                            .flex_none()
                            .p_1()
                            .mx_1()
                            .rounded_sm()
                            .hover(|d| d.bg(theme.sidebar_border))
                            .child(Icon::new(IconName::X).small())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_tab(i, window, cx)
                            })),
                    )
                    .context_menu(menu),
            );
        }
        // Pushed to the right end: the outline toggle.
        strip = strip
            .child(div().flex_1())
            .children(self.render_outline_toggle(window, cx));
        Some(strip.into_any_element())
    }
}
