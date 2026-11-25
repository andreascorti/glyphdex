//! The completion popup of the live editor: a list under the caret that never
//! takes focus (the editor keeps the caret and the keys). Up, Down, Enter,
//! Tab and Esc are handled by the editor itself; a click on a row accepts it.

use glyphdex_live::complete::Context;
use gpui_kit::component::Theme;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::LiveEditor;
use crate::completion::{Candidate, Icon, Shared};

pub struct Popup {
    pub ctx: Context,
    pub items: Vec<Candidate>,
    pub selected: usize,
    /// The user moved the selection with Up / Down.
    pub chosen: bool,
    /// Something is still loading: the editor asks again shortly.
    pub loading: bool,
}

pub const ROW_H: f32 = 28.0;
pub const WIDTH: f32 = 420.0;
const PAD: f32 = 4.0;

pub fn height(rows: usize) -> Pixels {
    px(ROW_H * rows as f32 + PAD * 2.0)
}

fn icon_color(icon: Icon, theme: &Theme) -> Hsla {
    match icon {
        Icon::Tag => theme.link,
        Icon::Heading => theme.muted_foreground,
        Icon::Callout | Icon::Code | Icon::Date => theme.primary,
        _ => theme.muted_foreground,
    }
}

/// The popup as an element, `width` wide.
pub fn view(
    popup: &Popup,
    shared: &Shared,
    theme: &Theme,
    ed: &Entity<LiveEditor>,
    width: Pixels,
) -> AnyElement {
    let mut col = div()
        .id("completion-popup")
        .w(width)
        .p(px(PAD))
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_sm()
        .shadow_md();
    for (i, c) in popup.items.iter().enumerate() {
        let hl = HighlightStyle {
            color: Some(theme.primary),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        // Char indices to byte ranges of the label.
        let bytes: Vec<std::ops::Range<usize>> = {
            let idx: Vec<(usize, char)> = c.label.char_indices().collect();
            c.matches
                .iter()
                .filter_map(|m| idx.get(*m).map(|(b, ch)| *b..*b + ch.len_utf8()))
                .collect()
        };
        let label = StyledText::new(SharedString::from(c.label.clone()))
            .with_highlights(bytes.into_iter().map(|r| (r, hl)));
        let ed2 = ed.clone();
        let lead = match (&c.file, c.icon) {
            (Some(rel), Icon::Image) => match shared.abs(rel) {
                Some(path) => div()
                    .w(px(22.0))
                    .h(px(22.0))
                    .flex_none()
                    .rounded_sm()
                    .overflow_hidden()
                    .child(
                        img(path)
                            .w(px(22.0))
                            .h(px(22.0))
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element(),
                None => div().w(px(22.0)).into_any_element(),
            },
            _ => div()
                .w(px(22.0))
                .flex_none()
                .text_center()
                .text_color(icon_color(c.icon, theme))
                .child(c.icon.glyph())
                .into_any_element(),
        };
        col = col.child(
            div()
                .id(("complete-row", i))
                .h(px(ROW_H))
                .px_2()
                .gap_2()
                .flex()
                .items_center()
                .rounded_sm()
                .cursor_pointer()
                .when(i == popup.selected, |d| d.bg(theme.list_active))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    ed2.update(cx, |e, cx| e.accept_completion(i, window, cx));
                    cx.stop_propagation();
                })
                .child(lead)
                .child(div().flex_none().max_w(px(260.0)).truncate().child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(c.detail.clone()),
                ),
        );
    }
    col.into_any_element()
}
