//! The Weekly update page: the week's facts (done, next week, at risk, worked
//! on), the week picker, "Copy as markdown", and "Write with <tool>" for the
//! written update (ADR 0013). Home only links here, with a one-line card.
//!
//! Opening the page or Home never writes to the dex: the deterministic update
//! is saved on its first copy, the written one on each copy.

use chrono::{Datelike, Days, Local, NaiveDate};
use glyphdex_core::report;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace};
use crate::home;

/// What the Home card says about the default week.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HomeLine {
    pub start: NaiveDate,
    pub done: usize,
    pub next: usize,
    pub at_risk: usize,
    /// A written update exists for that week.
    pub written: bool,
}

impl Workspace {
    /// The week shown on the page: the one picked, else the default.
    fn weekly_start(&self) -> NaiveDate {
        self.weekly_week
            .unwrap_or_else(|| report::default_week(Local::now().date_naive()))
    }

    pub fn open_weekly(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Weekly;
        window.focus(&self.focus, cx);
        self.refresh_weekly();
        cx.notify();
    }

    /// Show another week; the written update of the previous one is dropped.
    pub(super) fn set_weekly_week(&mut self, start: NaiveDate, cx: &mut Context<Self>) {
        self.weekly_week = Some(start);
        self.weekly_show_facts = false;
        self.ai_reset(cx);
        self.refresh_weekly();
        cx.notify();
    }

    /// Recompute the page text and the Home line. A saved copy of a week wins
    /// (it is the record kept when it was shared).
    pub(super) fn refresh_weekly(&mut self) {
        let (Some(v), Some(_)) = (&self.vault, &self.index) else {
            return;
        };
        let start = self.weekly_start();
        let text = report::load(v, start).unwrap_or_else(|| {
            let r = report::compute(&self.files, &self.tasks, start, &home::local_date);
            report::to_markdown(&r)
        });
        self.weekly = Some((start, text));
        self.weekly_written = report::load_written(v, start);
        let home_start = report::default_week(Local::now().date_naive());
        let r = report::compute(&self.files, &self.tasks, home_start, &home::local_date);
        self.weekly_home = Some(HomeLine {
            start: home_start,
            done: r.done.len(),
            next: r.next.len(),
            at_risk: r.at_risk.len(),
            written: report::load_written(v, home_start).is_some(),
        });
    }

    fn copy_weekly_facts(&mut self, start: NaiveDate, text: String, cx: &mut Context<Self>) {
        // Sharing freezes the week: the first copy is kept.
        if let Some(v) = &self.vault {
            let r = report::compute(&self.files, &self.tasks, start, &home::local_date);
            let _ = report::save_once(v, &r);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = Some("Weekly update copied".into());
        cx.notify();
    }

    /// The one-line card on Home, like the Insights card.
    pub(super) fn render_weekly_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let h = self.weekly_home?;
        let theme = cx.theme().clone();
        let mut parts = vec![format!("{} done", h.done)];
        if h.next > 0 {
            parts.push(format!("{} next week", h.next));
        }
        if h.at_risk > 0 {
            parts.push(format!("{} at risk", h.at_risk));
        }
        if h.written {
            parts.push("update written".to_string());
        }
        Some(
            div()
                .id("weekly-home-card")
                .w_full()
                .px_4()
                .py_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .hover(|d| d.bg(theme.accent))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.weekly_week = None;
                    this.open_weekly(window, cx)
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Icon::new(IconName::Calendar))
                        .child("Weekly update"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "Week of {}: {}",
                            h.start.format("%-d %b"),
                            parts.join(", ")
                        )),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_weekly_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let page = div()
            .id("weekly-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_4()
            .max_w(px(820.0));
        let Some((start, text)) = self.weekly.clone() else {
            return page.child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("Choose a dex in Settings first."),
            );
        };
        let this_week = report::monday_of(Local::now().date_naive());
        let busy = self.ai_busy();
        let label = if start == this_week {
            "This week".to_string()
        } else if start + Days::new(7) == this_week {
            "Last week".to_string()
        } else {
            format!("Week {}", start.iso_week().week())
        };
        let picker = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("weekly-prev")
                    .small()
                    .outline()
                    .icon(Icon::new(IconName::ChevronLeft))
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_weekly_week(start - Days::new(7), cx)
                    })),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w(px(90.0))
                    .flex()
                    .justify_center()
                    .child(label),
            )
            .child(
                Button::new("weekly-next")
                    .small()
                    .outline()
                    .icon(Icon::new(IconName::ChevronRight))
                    .disabled(busy || start >= this_week)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_weekly_week(start + Days::new(7), cx)
                    })),
            );
        let write = match self.ai_write_button(start, cx) {
            Some(b) => b.into_any_element(),
            None => Button::new("weekly-ai-setup")
                .small()
                .outline()
                .label("Write with AI\u{2026}")
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                .into_any_element(),
        };
        let written = self.weekly_written.clone();
        let editing = self.ai_editing();
        let mut actions = div().flex().gap_2();
        if written.is_some() && !editing {
            actions = actions.child(
                Button::new("weekly-edit")
                    .small()
                    .outline()
                    .label("Edit")
                    .disabled(busy)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.ai_edit(start, window, cx)),
                    ),
            );
        }
        actions = actions.child(write);
        if !editing {
            let copy_text = written.clone().unwrap_or_else(|| text.clone());
            let is_written = written.is_some();
            actions = actions.child(
                Button::new("weekly-copy")
                    .small()
                    .outline()
                    .label("Copy as markdown")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_written {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            this.notice = Some("Weekly update copied".into());
                            cx.notify();
                        } else {
                            this.copy_weekly_facts(start, copy_text.clone(), cx)
                        }
                    })),
            );
        }
        let facts = markdown_lines(&text, &theme);
        let main: AnyElement = if editing {
            self.render_ai_editor(cx)
        } else if let Some(w) = &written {
            let show = self.weekly_show_facts;
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(markdown_lines(w, &theme))
                .child(
                    div()
                        .id("weekly-facts-toggle")
                        .mt_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme.foreground))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.weekly_show_facts = !this.weekly_show_facts;
                            cx.notify();
                        }))
                        .child(if show {
                            "Hide the facts from your tasks"
                        } else {
                            "Show the facts from your tasks"
                        }),
                )
                .when(show, |d| {
                    d.child(
                        div()
                            .pt_3()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(facts),
                    )
                })
                .into_any_element()
        } else {
            facts.into_any_element()
        };
        page.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(picker)
                .child(actions),
        )
        .children(self.render_ai_panel(cx))
        .child(
            div()
                .p_5()
                .rounded_xl()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(main),
        )
    }
}

/// Simple markdown for the update: `#`, `##`, `- ` items and paragraphs.
fn markdown_lines(text: &str, theme: &gpui_kit::component::Theme) -> Div {
    let mut body = div().flex().flex_col().gap_1();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        body = body.child(if let Some(h) = line.strip_prefix("# ") {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(h.to_string())
        } else if let Some(h) = line
            .strip_prefix("## ")
            .or_else(|| line.strip_prefix("### "))
        {
            div()
                .mt_3()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(h.to_string())
        } else if let Some(i) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            div().text_base().child(format!("\u{2022} {}", plain(i)))
        } else {
            div().text_base().child(plain(line))
        });
    }
    body
}

/// Emphasis marks are dropped: the page shows plain text.
fn plain(s: &str) -> String {
    s.replace("**", "").replace("__", "")
}
