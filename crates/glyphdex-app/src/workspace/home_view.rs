//! The built-in Home: glyphdex's own dashboard, not a note and not the
//! Obsidian Tasks query blocks. Responsive: widgets wrap and the activity
//! heatmap scales with the available width.
//!
//! Widgets: today header, one stat card per task bucket (click to filter),
//! the task list for the selected bucket grouped by note with real
//! checkboxes, the activity heatmap, and recently edited notes.

use chrono::{Days, Local, NaiveDate};
use glyphdex_core::inbox::{self, INBOX_REL, INBOX_TITLE};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::Input,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{FIRST_DAY, Workspace};
use crate::{
    agenda::{self, Bucket},
    home,
};

/// A theme colour from a `0xRRGGBB` value with an alpha.
fn tint(hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(hex).into();
    c.a = alpha;
    c
}

fn relative_age(mtime_ns: i64, now: chrono::DateTime<Local>) -> String {
    let secs = (now.timestamp() - mtime_ns.div_euclid(1_000_000_000)).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// The due date a task added from Home gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Today,
    Tomorrow,
    InAWeek,
    None,
}

impl Due {
    pub const ALL: [Due; 4] = [Due::Today, Due::Tomorrow, Due::InAWeek, Due::None];

    pub fn label(self) -> &'static str {
        match self {
            Due::Today => "Today",
            Due::Tomorrow => "Tomorrow",
            Due::InAWeek => "In a week",
            Due::None => "No date",
        }
    }

    pub fn date(self, today: NaiveDate) -> Option<NaiveDate> {
        match self {
            Due::Today => Some(today),
            Due::Tomorrow => today.checked_add_days(Days::new(1)),
            Due::InAWeek => today.checked_add_days(Days::new(7)),
            Due::None => None,
        }
    }

    /// The date that makes a new task show up in the list you are looking at.
    pub fn default_for(b: Bucket) -> Due {
        match b {
            Bucket::Overdue | Bucket::Today => Due::Today,
            Bucket::ThisWeek => Due::Tomorrow,
            Bucket::Later => Due::InAWeek,
            Bucket::NoDate | Bucket::Done => Due::None,
        }
    }
}

impl Workspace {
    /// Add the typed text as a task in the Inbox (hidden file), due as chosen.
    pub fn add_inbox_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.notice = Some("Choose your dex in Settings to add tasks".into());
            cx.notify();
            return;
        };
        let text = self.home_task_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let typed = self.home_task_date.read(cx).value().trim().to_string();
        let due = if typed.is_empty() {
            self.new_task_due.date(Local::now().date_naive())
        } else {
            match NaiveDate::parse_from_str(&typed, "%Y-%m-%d") {
                Ok(d) => Some(d),
                Err(_) => {
                    self.notice = Some(format!(
                        "The date must look like 2026-11-20, not \u{201c}{typed}\u{201d}"
                    ));
                    cx.notify();
                    return;
                }
            }
        };
        match inbox::add_task(&vault, &text, due, None) {
            Ok(_) => {
                self.home_task_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.home_task_date
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.notice = None;
                self.refresh_home();
            }
            Err(e) => self.notice = Some(format!("Could not add the task: {e}")),
        }
        cx.notify();
    }

    /// Open the editor on a Home task: its text and due date in two fields.
    pub fn start_task_edit(
        &mut self,
        path: &str,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tasks.iter().find(|t| t.path == path && t.line == line) else {
            return;
        };
        let (text, due) = (t.description.clone(), t.due.map(|d| d.to_string()));
        self.editing_task = Some((path.to_string(), line));
        self.edit_text
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.edit_due
            .update(cx, |s, cx| s.set_value(due.unwrap_or_default(), window, cx));
        let h = self.edit_text.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub fn cancel_task_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_task.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Save the open task editor: text and date go into the task's line.
    pub fn save_task_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, line)) = self.editing_task.clone() else {
            return;
        };
        let text = self.edit_text.read(cx).value().to_string();
        let due_text = self.edit_due.read(cx).value().to_string();
        let due = match due_text.trim() {
            "" => None,
            d => match NaiveDate::parse_from_str(d, "%Y-%m-%d") {
                Ok(d) => Some(d),
                Err(_) => {
                    self.notice = Some(format!(
                        "The date must look like 2026-11-20, not \u{201c}{d}\u{201d}"
                    ));
                    cx.notify();
                    return;
                }
            },
        };
        if self.edit_task_in_file(&path, line, &text, due, window, cx) {
            self.editing_task = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// The task editor row: text, due date (typed, or a chip), Save, Cancel.
    fn render_task_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let today = Local::now().date_naive();
        let mut chips = div().flex().flex_wrap().items_center().gap_1();
        for (i, (label, due)) in [
            ("Today", Due::Today),
            ("Tomorrow", Due::Tomorrow),
            ("In a week", Due::InAWeek),
            ("No date", Due::None),
        ]
        .into_iter()
        .enumerate()
        {
            let value = due.date(today).map(|d| d.to_string()).unwrap_or_default();
            chips = chips.child(
                div()
                    .id(("edit-due-chip", i))
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .text_xs()
                    .cursor_pointer()
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.muted_foreground)
                    .hover(|c| c.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_due
                            .update(cx, |s, cx| s.set_value(value.clone(), window, cx));
                    }))
                    .child(label),
            );
        }
        div()
            .id("task-editor")
            .my_1()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(theme.ring)
            .bg(theme.accent.opacity(0.4))
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.cancel_task_edit(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Input::new(&self.edit_text))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Due"),
                    )
                    .child(div().w(px(130.0)).child(Input::new(&self.edit_due).small()))
                    .child(chips)
                    .child(div().flex_1())
                    .child(
                        Button::new("task-edit-cancel")
                            .label("Cancel")
                            .small()
                            .ghost()
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.cancel_task_edit(window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("task-edit-save")
                            .label("Save")
                            .small()
                            .primary()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_task_edit(window, cx)),
                            ),
                    ),
            )
    }

    /// Delete the Inbox task on 1-based `line`.
    pub fn delete_inbox_task(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if let Err(e) = inbox::remove_task(&vault, line) {
            self.notice = Some(format!("Could not delete the task: {e}"));
        }
        self.refresh_home();
        cx.notify();
    }

    /// The "add a task" row: a field and the due date it will use.
    fn render_add_task(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let typed = !self.home_task_date.read(cx).value().trim().is_empty();
        let mut chips = div().flex().flex_wrap().items_center().gap_1();
        chips = chips.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .mr_1()
                .child("Due"),
        );
        for (i, d) in Due::ALL.into_iter().enumerate() {
            let on = !typed && self.new_task_due == d;
            chips = chips.child(
                div()
                    .id(("due-chip", i))
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .text_xs()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if on { theme.ring } else { theme.border })
                    .bg(if on { theme.accent } else { theme.background })
                    .text_color(if on {
                        theme.accent_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .hover(|c| c.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.new_task_due = d;
                        this.home_task_date
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }))
                    .child(d.label()),
            );
        }
        // Any other day: typed, and it wins over the chips while filled.
        chips = chips.child(
            div()
                .ml_1()
                .w(px(130.0))
                .child(Input::new(&self.home_task_date).small()),
        );
        div()
            .mb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.home_task_input)))
                    .child(
                        Button::new("add-inbox-task")
                            .icon(Icon::new(IconName::Plus))
                            .label("Add")
                            .primary()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_inbox_task(window, cx)),
                            ),
                    ),
            )
            .child(chips)
    }

    fn card(&self, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
    }

    fn card_title(title: impl Into<SharedString>, cx: &App) -> Div {
        div()
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground)
            .mb_3()
            .child(title.into())
    }

    fn render_stats(&self, counts: &[usize; 6], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut row = div().flex().flex_wrap().gap_3();
        for (i, b) in Bucket::ALL.into_iter().enumerate() {
            let selected = self.home_filter == b;
            row = row.child(
                div()
                    .id(("stat", i))
                    .flex_1()
                    .min_w(px(150.0))
                    .p_4()
                    .rounded_xl()
                    .border_1()
                    .border_color(if selected {
                        rgb(b.color()).into()
                    } else {
                        theme.border
                    })
                    .bg(if selected {
                        tint(b.color(), 0.08)
                    } else {
                        theme.background
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(tint(b.color(), 0.05)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_home_filter(b, cx)))
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if counts[i] > 0 {
                                rgb(b.color()).into()
                            } else {
                                theme.muted_foreground
                            })
                            .child(counts[i].to_string()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(b.label()),
                    ),
            );
        }
        row
    }

    fn render_task_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let today = Local::now().date_naive();
        let b = self.home_filter;
        let rows = agenda::in_bucket(&self.tasks, b, today, FIRST_DAY);
        let this = cx.entity();

        let ring = self.tour_target() == Some(glyphdex_core::setup::Target::HomeTasks);
        let mut list = self
            .card(cx)
            .flex_1()
            .min_w(px(460.0))
            .when(ring, |d| d.border_2().border_color(theme.primary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb_3()
                    .child(div().size(px(10.0)).rounded_full().bg(rgb(b.color())))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} · {}", b.label(), rows.len())),
                    ),
            );
        list = list.child(self.render_add_task(cx));
        if rows.is_empty() {
            return list.child(
                div()
                    .py_6()
                    .text_base()
                    .text_color(theme.muted_foreground)
                    .child("Nothing here."),
            );
        }

        // Group consecutive rows by note, keeping the bucket's date order.
        let mut groups: Vec<(&str, Vec<&glyphdex_core::index::TaskRow>)> = Vec::new();
        for r in rows {
            match groups.iter_mut().find(|(p, _)| *p == r.path) {
                Some((_, v)) => v.push(r),
                None => groups.push((r.path.as_str(), vec![r])),
            }
        }
        for (g, (path, tasks)) in groups.into_iter().enumerate() {
            let open = path.to_string();
            let is_inbox = path == INBOX_REL;
            list = list.child(
                div()
                    .id(("task-note", g))
                    .mt_3()
                    .mb_1()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    // The Inbox is not a note: nothing to open.
                    .when(!is_inbox, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.text_color(theme.link))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_found_note(&open, window, cx)
                            }))
                    })
                    .child(if is_inbox {
                        INBOX_TITLE.to_string()
                    } else {
                        agenda::note_title(path).to_string()
                    }),
            );
            for t in tasks {
                let (path, line) = (t.path.clone(), t.line);
                let inbox_line = (t.path == INBOX_REL).then_some(t.line);
                if self.editing_task.as_ref() == Some(&(t.path.clone(), t.line)) {
                    list = list.child(self.render_task_editor(cx));
                    continue;
                }
                let edit_target = (t.path.clone(), t.line);
                let id = SharedString::from(format!("task-{}-{}", t.path, t.line));
                let due = if b == Bucket::Done {
                    t.done
                        .map(|d| format!("done {}", agenda::relative_label(d, today)))
                } else {
                    agenda::key_date(t).map(|d| agenda::relative_label(d, today))
                };
                let entity = this.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1p5()
                        .px_2()
                        .rounded_md()
                        .hover(|d| d.bg(theme.accent))
                        .child(Checkbox::new(id).checked(!t.open).on_click(
                            move |checked: &bool, window, cx| {
                                let (path, checked) = (path.clone(), *checked);
                                entity.update(cx, |ws, cx| {
                                    ws.toggle_task_in_file(&path, line, checked, window, cx)
                                });
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_base()
                                .when(!t.open, |d| {
                                    d.line_through().text_color(theme.muted_foreground)
                                })
                                .child(t.description.clone()),
                        )
                        .when(t.priority < 3, |d| {
                            d.child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xd1242f))
                                    .child("!".repeat(3 - t.priority as usize)),
                            )
                        })
                        .when_some(due, |d, label| {
                            d.child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .text_xs()
                                    .bg(tint(b.color(), 0.12))
                                    .text_color(rgb(b.color()))
                                    .child(label),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!(
                                "edit-task-{}-{}",
                                edit_target.0, edit_target.1
                            )))
                            .icon(Icon::new(IconName::Pencil))
                            .tooltip("Edit text and date")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.start_task_edit(&edit_target.0, edit_target.1, window, cx)
                                },
                            )),
                        )
                        .when_some(inbox_line, |d, line| {
                            d.child(
                                Button::new(SharedString::from(format!("del-inbox-{line}")))
                                    .icon(Icon::new(IconName::Trash))
                                    .tooltip("Delete this task")
                                    .ghost()
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_inbox_task(line, cx)
                                    })),
                            )
                        }),
                );
            }
        }
        list
    }

    fn render_activity(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let today = Local::now().date_naive();
        let grid = home::activity_grid(&self.activity, today, FIRST_DAY);
        let year_total: u32 = grid.iter().flatten().flatten().sum();
        // Columns share the width; square cells (aspect ratio 1) scale with it.
        let mut heat = div().w_full().flex().gap(px(3.0));
        for week in grid {
            let mut col = div().flex_1().flex().flex_col().gap(px(3.0));
            for day in week {
                let cell = div().w_full().aspect_ratio(1.0).rounded(px(2.0));
                col = col.child(match day {
                    None => cell,
                    Some(n) => match home::heat_color(n) {
                        Some(c) => cell.bg(rgb(c)),
                        None => cell.bg(theme.muted),
                    },
                });
            }
            heat = heat.child(col);
        }
        let mut legend = div()
            .mt_3()
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Less");
        legend = legend.child(div().size(px(11.0)).rounded(px(2.0)).bg(theme.muted));
        for n in [1, 2, 3, 5] {
            if let Some(c) = home::heat_color(n) {
                legend = legend.child(div().size(px(11.0)).rounded(px(2.0)).bg(rgb(c)));
            }
        }
        legend = legend.child("More");

        self.card(cx)
            .child(Self::card_title("Activity", cx))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .mb_3()
                    .child(format!("{year_total} note edits in the last year")),
            )
            .child(heat)
            .child(legend)
    }

    fn render_recent(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = Local::now();
        let mut recent: Vec<_> = self.files.iter().collect();
        recent.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns));
        let mut card = self.card(cx).child(Self::card_title("Recently edited", cx));
        for (i, f) in recent.into_iter().take(8).enumerate() {
            let rel = f.rel.clone();
            card = card.child(
                div()
                    .id(("recent", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1p5()
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_found_note(&rel, window, cx)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_base()
                            .child(agenda::note_title(&f.rel).to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(relative_age(f.mtime_ns, now)),
                    ),
            );
        }
        card
    }

    pub(super) fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let today = Local::now().date_naive();
        let counts = agenda::counts(&self.tasks, today, FIRST_DAY);
        let open_total: usize = counts[..5].iter().sum();
        let headline = today.format("%A %-d %B").to_string();
        let summary = match (counts[0], counts[1]) {
            (0, 0) => format!("{open_total} open tasks, nothing due today."),
            (o, t) => format!("{t} due today, {o} overdue, {open_total} open in total."),
        };

        div()
            .id("home")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .bg(theme.muted.opacity(0.35))
            .child(
                div()
                    .w_full()
                    .px_8()
                    .py_8()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                img(super::HOME_LOGO.clone())
                                    .size(px(super::HOME_LOGO_SIZE))
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .child(
                                        div()
                                            .text_3xl()
                                            .font_weight(FontWeight::BOLD)
                                            .child(headline),
                                    )
                                    .child(
                                        div()
                                            .mt_1()
                                            .text_base()
                                            .text_color(theme.muted_foreground)
                                            .child(summary),
                                    ),
                            ),
                    )
                    .children(self.render_insights_card(cx))
                    .children(self.render_weekly_card(cx))
                    .child(self.render_stats(&counts, cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_6()
                            .child(self.render_task_list(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(360.0))
                                    .flex()
                                    .flex_col()
                                    .gap_6()
                                    .child(self.render_activity(cx))
                                    .child(self.render_recent(cx)),
                            ),
                    ),
            )
    }
}
