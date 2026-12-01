//! The slim bar at the bottom of a note: save status, trust badge and
//! Verify on the left, the zoom of the Read view on the right.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use std::time::Duration;

use super::{Mode, View, Workspace};
use crate::session::SaveState;

/// Zoom of the Read view: the range; the - and + buttons move it by a tenth.
const ZOOM_MIN: f32 = 0.6;
const ZOOM_MAX: f32 = 3.0;

/// `zoom` moved by `steps` tenths, kept in range and free of float drift.
pub(super) fn stepped_zoom(zoom: f32, steps: i32) -> f32 {
    let tenths = (zoom * 10.0).round() as i32 + steps;
    (tenths as f32 / 10.0).clamp(ZOOM_MIN, ZOOM_MAX)
}

impl Workspace {
    /// Change the Read zoom by `steps` tenths, or back to 100% for `None`.
    pub(super) fn zoom_read(&mut self, steps: Option<i32>, cx: &mut Context<Self>) {
        self.read_zoom = steps.map_or(1.0, |s| stepped_zoom(self.read_zoom, s));
        cx.notify();
    }

    /// The save state as a sign: three pulsing dots while the note is being
    /// edited, a green check once it is saved, words for the rest.
    fn render_save_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let slot = div().id("save-status").flex().items_center().gap_1();
        match &self.session.state {
            SaveState::Dirty => slot
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Saving\u{2026}").build(window, cx)
                })
                .children((0..3usize).map(|i| {
                    div()
                        .size(px(4.0))
                        .rounded_full()
                        .bg(theme.muted_foreground)
                        .with_animation(
                            ("save-dot", i),
                            Animation::new(Duration::from_millis(1200)).repeat(),
                            move |d, t| {
                                // Each dot peaks a third of a cycle after the last.
                                let phase = (t + 1.0 - i as f32 / 3.0).fract();
                                d.opacity(0.25 + 0.75 * (1.0 - phase))
                            },
                        )
                }))
                .into_any_element(),
            SaveState::Saved => slot
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Saved").build(window, cx)
                })
                .child(
                    Icon::new(IconName::Check)
                        .size_4()
                        .text_color(theme.success),
                )
                .into_any_element(),
            SaveState::Clean => slot.into_any_element(),
            SaveState::Conflict | SaveState::Failed(_) => slot
                .text_color(theme.danger)
                .child(self.session.state.label())
                .into_any_element(),
            SaveState::Unsaved => slot.child(self.session.state.label()).into_any_element(),
        }
    }

    /// The bar, only under a note or its drawing.
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let in_note = matches!(self.view, View::Note | View::Canvas);
        // Elsewhere the bar appears only to carry the update chip.
        let chip = self.render_update_chip(cx);
        if !in_note && chip.is_none() {
            return None;
        }
        let theme = cx.theme().clone();
        let note = self.view == View::Note;
        let reading = note && self.mode == Mode::Preview;
        let zoom = (self.read_zoom * 100.0).round() as i32;
        Some(
            div()
                .id("status-bar")
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .h(px(28.0))
                .px_3()
                .flex_none()
                .border_t_1()
                .border_color(theme.sidebar_border)
                .bg(theme.sidebar)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(in_note, |d| d.child(self.render_save_status(cx)))
                        .when(note, |d| {
                            d.children(self.render_trust_badge(cx))
                                .when(self.okf.can_verify, |d| {
                                    d.child(self.render_verify_button(cx))
                                })
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .children(chip)
                        .when(reading, |d| {
                            d.child(
                                div()
                                    .id("zoom-controls")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("zoom-out")
                                            .icon(Icon::new(IconName::Minus))
                                            .tooltip("Zoom out (pinch also works)")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.read_zoom <= ZOOM_MIN + 0.01)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.zoom_read(Some(-1), cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("zoom-reset")
                                            .label(format!("{zoom}%"))
                                            .tooltip("Back to 100%")
                                            .ghost()
                                            .xsmall()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.zoom_read(None, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("zoom-in")
                                            .icon(Icon::new(IconName::Plus))
                                            .tooltip("Zoom in (pinch also works)")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.read_zoom >= ZOOM_MAX - 0.01)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.zoom_read(Some(1), cx)
                                            })),
                                    ),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::stepped_zoom;

    #[test]
    fn zoom_steps_stay_in_range_without_drift() {
        assert_eq!(stepped_zoom(1.0, 1), 1.1);
        assert_eq!(stepped_zoom(1.0, -1), 0.9);
        assert_eq!(stepped_zoom(0.6, -1), 0.6);
        assert_eq!(stepped_zoom(2.95, 1), 3.0);
        assert_eq!(stepped_zoom(3.0, 1), 3.0);
    }
}
