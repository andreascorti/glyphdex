//! The outline panel at the right of a note: its headings, the one the reader
//! is at highlighted (scrollspy), a click scrolls to it. The logic is in
//! [`crate::outline`]; this is where the scroll state and the screen meet.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, button::*};
use gpui_kit::prelude::FluentBuilder as _;
use std::time::Instant;

use gpui_kit::*;

use super::{Mode, Workspace};
use crate::outline::{self, Heading};

/// Panel width.
const PANEL_W: f32 = 220.0;
/// Narrower windows than this leave the outline out.
const MIN_WINDOW_W: f32 = 1100.0;
/// Height of the section tooltip.
const TIP_H: f32 = 30.0;
/// A heading scrolled to sits this far below the top edge.
const TOP_GAP: f32 = 8.0;

/// What the panel shows: the headings, where each sits, and the scroll state.
pub(super) struct Spy {
    pub(super) headings: Vec<Heading>,
    pub(super) offsets: Vec<f32>,
    pub(super) scroll: f32,
    pub(super) max_scroll: f32,
    /// Height of the visible part of the note.
    pub(super) view_h: f32,
}

/// Scroll movement seen by the section tooltip.
#[derive(Default)]
pub(super) struct TipState {
    rel: Option<String>,
    offset: f32,
    burst: Option<Instant>,
    last: Option<Instant>,
}

#[cfg(test)]
impl TipState {
    pub(super) fn burst(&self) -> Option<Instant> {
        self.burst
    }
    pub(super) fn last(&self) -> Option<Instant> {
        self.last
    }
}

impl Workspace {
    pub(super) fn outline_spy(&self, cx: &App) -> Option<Spy> {
        if self.live_editor_enabled() {
            let ed = self.live_editor.read(cx);
            let headings = outline::headings(ed.text());
            let mirror = ed.mirror();
            use gpui_kit::component::scroll::ScrollbarHandle as _;
            let offsets = headings
                .iter()
                .map(|h| mirror.line_top(h.line).map_or(0.0, f32::from))
                .collect();
            let (scroll, max) = mirror.scroll_and_max();
            return Some(Spy {
                headings,
                offsets,
                scroll: scroll.into(),
                max_scroll: max.into(),
                view_h: mirror.viewport_bounds().size.height.into(),
            });
        }
        if self.mode != Mode::Preview {
            return None;
        }
        let headings = outline::headings(&self.session.text);
        let max: f32 = self.preview_scroll.max_offset().y.into();
        // Measured bounds of the body, not of the whole content: the page also
        // holds blocks the note does not contain (linked from, local graph).
        let body = self.preview_body.get();
        let content_top = f32::from(self.preview_scroll.bounds().origin.y)
            + f32::from(self.preview_scroll.offset().y);
        let leading = (f32::from(body.origin.y) - content_top).max(0.0);
        let offsets = outline::placed_offsets(
            &self.session.text,
            &headings,
            leading,
            f32::from(body.size.height),
        );
        Some(Spy {
            headings,
            offsets,
            scroll: (-f32::from(self.preview_scroll.offset().y)).max(0.0),
            max_scroll: max,
            view_h: self.preview_scroll.bounds().size.height.into(),
        })
    }

    /// The icon button at the right end of the tabs row that opens and closes
    /// the outline. `None` when the note has no headings or the window is
    /// too narrow for the panel.
    pub(super) fn render_outline_toggle(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if window.viewport_size().width < px(MIN_WINDOW_W)
            || !matches!(self.view, super::View::Note)
        {
            return None;
        }
        if self.outline_spy(cx)?.headings.is_empty() {
            return None;
        }
        let open = self.outline_panel.open;
        Some(
            Button::new("outline-toggle")
                .icon(Icon::new(IconName::Menu))
                .ghost()
                .xsmall()
                .selected(open)
                .tooltip(if open { "Hide outline" } else { "Show outline" })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.outline_panel.toggle();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The outline, or `None` when there is nothing to show or no room.
    pub(super) fn render_outline(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if window.viewport_size().width < px(MIN_WINDOW_W) {
            return None;
        }
        let spy = self.outline_spy(cx)?;
        if spy.headings.is_empty() {
            return None;
        }
        if !self.outline_panel.open {
            return None;
        }
        let at = outline::active(&spy.offsets, spy.scroll, spy.max_scroll);
        let theme = cx.theme().clone();
        let top = spy.headings.iter().map(|h| h.level).min().unwrap_or(1);
        let rows = spy.headings.iter().enumerate().map(|(i, h)| {
            let on = at == Some(i);
            let y = spy.offsets[i];
            div()
                .id(("outline", i))
                .py_1()
                .pr_2()
                .pl(px(8.0 + 12.0 * f32::from(h.level - top)))
                .text_sm()
                .truncate()
                .cursor_pointer()
                .border_l_2()
                .border_color(if on { theme.link } else { transparent_black() })
                .text_color(if on {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(|d| d.text_color(theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| this.scroll_note_to(y, cx)))
                .child(h.text.clone())
        });
        Some(
            div()
                .id("outline")
                .flex_none()
                .w(px(PANEL_W))
                .h_full()
                .overflow_y_scroll()
                .border_l_1()
                .border_color(theme.border)
                .py_6()
                .child(
                    div()
                        .id("outline-title")
                        .px_3()
                        .pb_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("On this page"),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    /// A small label near the right edge with the section the reader is at,
    /// shown while the note scrolls or the scrollbar is dragged, then faded
    /// out. `None` when the note has no headings or nothing moved lately.
    pub(super) fn render_section_tip(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let spy = self.outline_spy(cx)?;
        let now = Instant::now();
        let reduce = cx.reduce_motion();
        let alpha = {
            let mut t = self.scroll_tip.borrow_mut();
            let rel = self.session.rel.clone();
            if t.rel != rel {
                // Another note or tab: restoring its position is not scrolling.
                *t = TipState {
                    rel,
                    offset: spy.scroll,
                    ..Default::default()
                };
            } else if (t.offset - spy.scroll).abs() > 0.5 {
                t.offset = spy.scroll;
                let live = t.last.is_some_and(|l| {
                    (now - l).as_secs_f32() < outline::TIP_HOLD + outline::TIP_OUT
                });
                if !live || t.burst.is_none() {
                    t.burst = Some(now);
                }
                t.last = Some(now);
            }
            match (t.burst, t.last) {
                (Some(b), Some(l)) => {
                    outline::tip_alpha((now - b).as_secs_f32(), (now - l).as_secs_f32())
                }
                _ => 0.0,
            }
        };
        // The fade is a clock, not an event: keep frames coming while it runs,
        // also at its very first frame, when the label is still invisible.
        let running = self
            .scroll_tip
            .borrow()
            .last
            .is_some_and(|l| (now - l).as_secs_f32() < outline::TIP_HOLD + outline::TIP_OUT);
        if running {
            window.request_animation_frame();
        }
        if spy.headings.is_empty() || alpha <= 0.0 {
            return None;
        }
        let at = outline::active(&spy.offsets, spy.scroll, spy.max_scroll)?;
        let h = &spy.headings[at];
        // The label sits level with the scrollbar thumb.
        let top = outline::tip_top(spy.scroll, spy.max_scroll, spy.view_h, TIP_H);
        let (alpha, slide) = if reduce {
            (1.0, 0.0)
        } else {
            (alpha, 8.0 * (1.0 - alpha))
        };
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(18.0 - slide))
                .max_w(px(280.0))
                .h(px(TIP_H))
                .px_3()
                .flex()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .text_sm()
                .opacity(alpha)
                .truncate()
                .child(h.text.clone())
                .into_any_element(),
        )
    }

    pub(super) fn scroll_note_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let y = (y - TOP_GAP).max(0.0);
        if self.live_editor_enabled() {
            self.live_editor.read(cx).mirror().scroll_to(px(y));
        } else {
            let max: f32 = self.preview_scroll.max_offset().y.into();
            self.preview_scroll
                .set_offset(point(px(0.0), px(-y.min(max))));
        }
        cx.notify();
    }
}
