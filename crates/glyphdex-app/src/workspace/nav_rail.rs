//! The icon rail on the far left: Home, the graph pages, review queues and
//! Settings, so the sidebar next to it can be only the dex (search and tree).

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use glyphdex_core::setup::Target;

use super::{BRAND_ICON, BRAND_ICON_SIZE, View, Workspace, chrome_gradient};

/// Width of the rail.
pub const RAIL_W: f32 = 52.0;

/// One destination: a view, its icon, its tooltip and an optional count.
struct Item {
    id: &'static str,
    icon: IconName,
    tip: &'static str,
    view: View,
    badge: Option<usize>,
}

impl Workspace {
    fn rail_items(&self) -> Vec<Item> {
        let review = self.okf.review.rows.as_ref().map(Vec::len);
        vec![
            Item {
                id: "rail-graph",
                icon: IconName::Network,
                tip: "Graph",
                view: View::Graph,
                badge: None,
            },
            Item {
                id: "rail-suggestions",
                icon: IconName::MoveUpRight,
                tip: "Suggestions",
                view: View::Suggestions,
                badge: self.sugg.pending,
            },
            Item {
                id: "rail-review",
                icon: IconName::ListChecks,
                tip: "Needs review",
                view: View::Review,
                badge: review,
            },
            Item {
                id: "rail-weekly",
                icon: IconName::Calendar,
                tip: "Weekly update",
                view: View::Weekly,
                badge: None,
            },
            Item {
                id: "rail-insights",
                icon: IconName::Diamond,
                tip: "Insights",
                view: View::Insights,
                badge: None,
            },
        ]
    }

    /// The views the rail leads to, top to bottom (below Home).
    #[cfg(test)]
    pub(super) fn rail_views(&self) -> Vec<View> {
        self.rail_items().into_iter().map(|i| i.view).collect()
    }

    /// Open the destination of a rail item.
    pub(super) fn rail_open(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        match view {
            View::Graph => self.open_graph(window, cx),
            View::Suggestions => self.open_suggestions(window, cx),
            View::Review => self.open_review(window, cx),
            View::Insights => self.open_insights(window, cx),
            View::Weekly => self.open_weekly(window, cx),
            _ => {}
        }
    }

    pub(super) fn render_nav_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let badge = |n: usize| {
            div()
                .absolute()
                .top(px(0.0))
                .right(px(0.0))
                .min_w(px(16.0))
                .h(px(16.0))
                .px_1()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme.primary)
                .text_color(theme.primary_foreground)
                .text_size(px(10.0))
                .child(if n > 99 {
                    "99+".to_string()
                } else {
                    n.to_string()
                })
        };

        let mut rail = div()
            .id("nav-rail")
            .w(px(RAIL_W))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .py_2()
            .border_r_1()
            .border_color(theme.sidebar_border)
            .bg(chrome_gradient(&theme))
            .text_color(theme.sidebar_foreground)
            .child(
                // Home, with the brand mark.
                Button::new("rail-home")
                    .ghost()
                    .selected(self.view == View::Home)
                    .tooltip("Home")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_home();
                        this.refresh_home_insights(cx);
                        this.view = View::Home;
                        cx.notify();
                    }))
                    .child(
                        img(BRAND_ICON.clone())
                            .size(px(BRAND_ICON_SIZE))
                            .flex_none()
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .child(div().w(px(24.0)).h(px(1.0)).my_1().bg(theme.sidebar_border));

        for item in self.rail_items() {
            let view = item.view;
            let on = self.view == view;
            let n = item.badge.filter(|n| *n > 0);
            let ring = matches!(
                (self.tour_target(), view),
                (Some(Target::RailGraph), View::Graph) | (Some(Target::RailWeekly), View::Weekly)
            );
            rail = rail.child(
                div()
                    .relative()
                    .rounded_md()
                    .border_2()
                    .border_color(if ring {
                        theme.primary
                    } else {
                        theme.primary.opacity(0.0)
                    })
                    .child(
                        Button::new(item.id)
                            .icon(Icon::new(item.icon))
                            .tooltip(item.tip)
                            .ghost()
                            .selected(on)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.rail_open(view, window, cx)
                            })),
                    )
                    .when_some(n, |d, n| d.child(badge(n))),
            );
        }

        rail.child(div().flex_1()).child(
            Button::new("rail-settings")
                .icon(Icon::new(IconName::Settings))
                .tooltip("Settings (Cmd+,)")
                .ghost()
                .selected(self.view == View::Settings)
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
        )
    }
}
