//! The built-in Home: glyphdex's own dashboard, not a note and not the
//! Obsidian Tasks query blocks. Responsive: widgets wrap and the activity
//! heatmap scales with the available width.
//!
//! Widgets: today header, one stat card per task bucket (click to filter),
//! the task list for the selected bucket grouped by note with real
//! checkboxes, the activity heatmap, and recently edited notes.

use std::sync::{Arc, LazyLock};

use chrono::Local;
use gpui_kit::component::{ActiveTheme as _, checkbox::Checkbox};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{FIRST_DAY, Workspace};
use crate::{
    agenda::{self, Bucket},
    home,
};

/// Wordmark rasters (1024x280), embedded because the app has no asset loader.
/// Decoded once, not per frame. `LIGHT` has dark lettering for light themes.
const WORDMARK_W: f32 = 1024.0;
const WORDMARK_H: f32 = 280.0;
const WORDMARK_LIGHT_PNG: &[u8] = include_bytes!("../../assets/brand/glyphdex-wordmark.png");
const WORDMARK_DARK_PNG: &[u8] = include_bytes!("../../assets/brand/glyphdex-wordmark-dark.png");
static WORDMARK_LIGHT: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        WORDMARK_LIGHT_PNG.to_vec(),
    ))
});
static WORDMARK_DARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        WORDMARK_DARK_PNG.to_vec(),
    ))
});

/// The brand wordmark for the current theme, 40 px tall, aspect ratio kept.
fn wordmark(dark: bool) -> impl IntoElement {
    const H: f32 = 40.0;
    let image = if dark {
        &WORDMARK_DARK
    } else {
        &WORDMARK_LIGHT
    };
    img(Arc::clone(image))
        .h(px(H))
        .w(px(H * WORDMARK_W / WORDMARK_H))
        .max_w_full()
}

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

impl Workspace {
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

        let mut list = self.card(cx).flex_1().min_w(px(460.0)).child(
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
            list = list.child(
                div()
                    .id(("task-note", g))
                    .mt_3()
                    .mb_1()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme.link))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_path(&open, window, cx)),
                    )
                    .child(agenda::note_title(path).to_string()),
            );
            for t in tasks {
                let (path, line) = (t.path.clone(), t.line);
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
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_path(&rel, window, cx)),
                    )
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
                            .child(div().mb_3().child(wordmark(theme.is_dark())))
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
                    )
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

#[cfg(test)]
mod tests {
    use super::{WORDMARK_DARK_PNG, WORDMARK_H, WORDMARK_LIGHT_PNG, WORDMARK_W};

    fn dims(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        let be = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
        (be(16), be(20))
    }

    #[test]
    fn wordmarks_are_pngs_with_expected_size() {
        for png in [WORDMARK_LIGHT_PNG, WORDMARK_DARK_PNG] {
            assert_eq!(dims(png), (WORDMARK_W as u32, WORDMARK_H as u32));
        }
    }
}
