//! Short messages ("Marked as verified by ...") shown as a toast at the bottom
//! of the window, not as a line inside the note. `Workspace::notice` stays the
//! one place that holds the text; this shows it for a few seconds.

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::Workspace;

/// How long a toast stays.
pub const TOAST_FOR: Duration = Duration::from_secs(5);

impl Workspace {
    /// Called while rendering: when the notice is new, start the timer that
    /// removes it (idempotent for the same text).
    pub(super) fn notice_check(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.notice.clone() else {
            self.notice_watch = None;
            return;
        };
        if self
            .notice_watch
            .as_ref()
            .is_some_and(|(seen, _)| *seen == text)
        {
            return;
        }
        self.notice_serial += 1;
        let serial = self.notice_serial;
        self.notice_watch = Some((text, serial));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_FOR).await;
            this.update(cx, |ws, cx| {
                if ws.notice_watch.as_ref().map(|(_, s)| *s) == Some(serial) {
                    ws.notice = None;
                    ws.notice_watch = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_toast(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let text = self.notice.clone()?;
        let theme = cx.theme().clone();
        Some(
            div()
                .absolute()
                .bottom_6()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .max_w(px(560.0))
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .text_sm()
                        .shadow_lg()
                        .cursor_pointer()
                        // A click dismisses it.
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            this.notice_watch = None;
                            cx.notify();
                        }))
                        .child(text),
                ),
        )
    }
}
