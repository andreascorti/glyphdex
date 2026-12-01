//! The in-app update surfaces (ADR 0015): the chip in the status bar, the
//! dialog it opens, and the Updates section of Settings. The state itself is
//! the app wide `UpdateService`; this file only shows it and forwards clicks.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::updates::{self, GlobalUpdates, NoteBlock, Panel, Prefs, Rich, Status, UpdateService};

/// What Glyphdex is, in one line, for the About dialog.
const ABOUT_TAGLINE: &str = "A local-first notes app for macOS. Plain markdown files, drawings inside notes, tasks on Home.";

/// The texts of the update surfaces for one state.
pub(super) struct UpdateSummary {
    pub status: Status,
    /// The status bar chip, `None` when hidden.
    pub chip: Option<updates::Chip>,
    /// The chip tooltip.
    pub tip: Option<String>,
    /// "Version x. ..." for About and Settings.
    pub line: String,
    /// The running version.
    pub current: String,
    /// What the update dialog shows (notes included), `None` with no update.
    pub panel: Option<Panel>,
}

impl Workspace {
    fn update_service(&self, cx: &App) -> Option<Entity<UpdateService>> {
        cx.try_global::<GlobalUpdates>().map(|g| g.0.clone())
    }

    /// Follow the service: quit when it asked to (the installer is waiting),
    /// otherwise redraw. Saves first, so no edit is lost to the swap.
    pub(super) fn on_update_changed(&mut self, cx: &mut Context<Self>) {
        let quit = self
            .update_service(cx)
            .is_some_and(|s| s.read(cx).quit_requested);
        if quit {
            self.flush_save(cx);
            cx.quit();
        }
        cx.notify();
    }

    /// Say once, at the first window, what the last install did.
    pub(super) fn show_last_install_result(&mut self, cx: &mut Context<Self>) {
        let Some(svc) = self.update_service(cx) else {
            return;
        };
        let result = svc.update(cx, |s, _| s.last_install.take());
        if let Some(r) = result {
            self.notice = Some(if r.ok {
                format!("Updated to {}", r.version)
            } else {
                format!("Update to {} failed: {}", r.version, r.message)
            });
        }
    }

    /// Push the update settings of the config to the service.
    fn push_update_prefs(&self, cx: &mut Context<Self>) {
        if let Some(svc) = self.update_service(cx) {
            let prefs = Prefs::from_config(&self.config);
            svc.update(cx, |s, cx| s.set_prefs(prefs, cx));
        }
    }

    fn change_update_setting(
        &mut self,
        what: &str,
        change: impl FnOnce(&mut glyphdex_core::config::Config),
        cx: &mut Context<Self>,
    ) {
        let mut config = self.config.clone();
        change(&mut config);
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("{what} not saved: {e}"));
        }
        self.config = config;
        self.push_update_prefs(cx);
        cx.notify();
    }

    pub fn set_update_check(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change_update_setting("Update check setting", |c| c.update_check = on, cx);
    }

    pub fn set_update_auto_download(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change_update_setting(
            "Automatic download setting",
            |c| c.update_auto_download = on,
            cx,
        );
    }

    pub fn set_update_notify(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change_update_setting("Notification setting", |c| c.update_notify = on, cx);
    }

    /// Stop offering `version`: remembered in the config.
    pub fn skip_update(&mut self, version: String, cx: &mut Context<Self>) {
        let v = version.clone();
        self.change_update_setting(
            "Skipped version",
            move |c| c.update_skipped_version = Some(v),
            cx,
        );
        if let Some(svc) = self.update_service(cx) {
            svc.update(cx, |s, cx| s.skip(&version, cx));
        }
    }

    pub fn clear_skipped_update(&mut self, cx: &mut Context<Self>) {
        self.change_update_setting("Skipped version", |c| c.update_skipped_version = None, cx);
    }

    pub fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        if let Some(svc) = self.update_service(cx) {
            svc.update(cx, |s, cx| s.begin_check(true, cx));
        }
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        self.flush_save(cx);
        if let Some(svc) = self.update_service(cx) {
            svc.update(cx, |s, cx| s.install_requested(cx));
        }
    }

    /// Show the About dialog.
    pub fn open_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = true;
        cx.notify();
    }

    pub fn close_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = false;
        cx.notify();
    }

    /// Where a click on an update status line leads: the update dialog when a
    /// version is on offer, else About (which shows the state and checks).
    pub fn show_updates(&mut self, cx: &mut Context<Self>) {
        let offered = self
            .update_service(cx)
            .is_some_and(|s| s.read(cx).status.chip().is_some());
        if offered {
            self.show_update_from_about(cx);
        } else {
            self.open_about(cx);
        }
    }

    /// From About: close it and open the update dialog, where Install and
    /// restart lives.
    pub fn show_update_from_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = false;
        self.set_update_dialog(true, cx);
    }

    fn set_update_dialog(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(svc) = self.update_service(cx) {
            svc.update(cx, |s, cx| s.set_dialog(open, cx));
        }
    }

    /// What every update surface shows, worded in one place
    /// (`glyphdex_update::state::StateFile`): the chip, its tooltip, and the
    /// line of About and Settings. The menu bar helper reads the same wording
    /// from the state file the service writes.
    pub(super) fn update_summary(&self, cx: &App) -> UpdateSummary {
        let (status, last_check, enabled, current) = match self.update_service(cx) {
            Some(s) => {
                let s = s.read(cx);
                (s.status.clone(), s.last_check, s.enabled, s.current.clone())
            }
            None => (
                Status::Idle,
                None,
                false,
                env!("CARGO_PKG_VERSION").to_string(),
            ),
        };
        UpdateSummary {
            chip: status.chip(),
            tip: status.headline(last_check),
            line: status.detail(last_check, &current, enabled),
            panel: status.panel(&current),
            current,
            status,
        }
    }

    /// A quiet pill in the status bar that opens the dialog.
    pub(super) fn render_update_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let UpdateSummary { chip, tip, .. } = self.update_summary(cx);
        let chip = chip?;
        let tip: SharedString = tip.unwrap_or_else(|| chip.label.clone()).into();
        let theme = cx.theme().clone();
        let color = if chip.error {
            theme.danger
        } else if chip.urgent {
            theme.primary
        } else {
            theme.muted_foreground
        };
        Some(
            div()
                .id("update-chip")
                .flex()
                .items_center()
                .gap_1p5()
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .text_color(color)
                .hover(|d| d.bg(theme.accent))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .child(div().size(px(6.0)).rounded_full().bg(color))
                .child(chip.label)
                .on_click(cx.listener(|this, _, _, cx| this.set_update_dialog(true, cx)))
                .into_any_element(),
        )
    }

    /// The dialog opened by the chip: the shared panel in a card.
    pub(super) fn render_update_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.update_service(cx)?.read(cx).dialog_open;
        if !open {
            return None;
        }
        let theme = cx.theme().clone();
        let summary = self.update_summary(cx);
        let panel = self.render_update_panel(&summary, cx)?;
        Some(
            div()
                .id("update-dialog-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::hsla(0.0, 0.0, 0.0, 0.35))
                .on_click(cx.listener(|this, _, _, cx| this.set_update_dialog(false, cx)))
                .child(
                    div()
                        .id("update-dialog")
                        .w(px(520.0))
                        .max_h(px(520.0))
                        .p_5()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        // A click inside must not reach the backdrop.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(panel),
                )
                .into_any_element(),
        )
    }

    /// The one component that shows an update: title, text, version, date,
    /// release notes and the choices. The update dialog and About both render
    /// it. Only the update dialog renders it; About and Settings lead to it.
    pub(super) fn render_update_panel(
        &self,
        summary: &UpdateSummary,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let status = &summary.status;
        let Panel {
            title,
            body,
            notes,
            date,
            version,
            detail,
        } = summary.panel.clone()?;
        let failed = matches!(status, Status::Failed { .. });
        let installing = matches!(status, Status::Installing);
        let downloading = matches!(status, Status::Downloading { .. });
        let can_skip = matches!(status, Status::Available(_));
        let ready = matches!(status, Status::ReadyToRestart(_));
        let manual = matches!(status, Status::Manual { .. });

        let primary_label = if failed {
            "Try again"
        } else if ready {
            "Restart now"
        } else {
            "Install and restart"
        };
        let skip_version = version.clone();
        Some(
            div()
                .id("update-panel")
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(body),
                )
                .when_some(detail, |d, detail| {
                    d.child(
                        div()
                            .id("update-detail")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Details: {detail}")),
                    )
                })
                .when(version.is_some() || date.is_some(), |d| {
                    let line = match (&version, &date) {
                        (Some(v), Some(date)) => format!("Version {v}, released {date}"),
                        (Some(v), None) => format!("Version {v}"),
                        (None, date) => format!("Released {}", date.clone().unwrap_or_default()),
                    };
                    d.child(
                        div()
                            .id("update-date")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(line),
                    )
                })
                .when(!notes.is_empty(), |d| {
                    d.child(
                        div()
                            .id("update-notes")
                            .max_h(px(220.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_3()
                            .rounded_md()
                            .bg(theme.muted)
                            .text_sm()
                            .children(notes.into_iter().map(|b| render_note_block(b, &theme))),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .when(can_skip, |d| {
                            d.child(
                                Button::new("update-skip")
                                    .label("Skip this version")
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(v) = skip_version.clone() {
                                            this.skip_update(v, cx);
                                        }
                                    })),
                            )
                        })
                        .child(
                            Button::new("update-later")
                                .label(if installing { "Close" } else { "Later" })
                                .outline()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.set_update_dialog(false, cx)),
                                ),
                        )
                        .when(!manual && !installing, |d| {
                            d.child(
                                Button::new("update-install")
                                    .label(primary_label)
                                    .primary()
                                    .disabled(downloading && self.update_install_queued(cx))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.install_update(cx)),
                                    ),
                            )
                        })
                        .when(manual || failed, |d| {
                            d.child(
                                Button::new("update-release-page")
                                    .label("Open release page")
                                    .when_else(failed, |b| b.outline(), |b| b.primary())
                                    .on_click(|_, _, cx| {
                                        cx.open_url(glyphdex_update::RELEASES_PAGE)
                                    }),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// The About dialog: logo, name, version, what it is, licence, links and
    /// the shared update line. Like Settings it offers Check now, and Show
    /// (only when an update is on offer) which opens the update dialog.
    pub(super) fn render_about_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.about_open {
            return None;
        }
        let theme = cx.theme().clone();
        let summary = self.update_summary(cx);
        let UpdateSummary {
            status,
            line,
            current,
            panel,
            ..
        } = summary;
        let busy = matches!(
            status,
            Status::Checking | Status::Downloading { .. } | Status::Installing
        );
        let has_update = panel.is_some();
        Some(
            div()
                .id("about-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::hsla(0.0, 0.0, 0.0, 0.35))
                .on_click(cx.listener(|this, _, _, cx| this.close_about(cx)))
                .child(
                    div()
                        .id("about-dialog")
                        .w(px(400.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .p_6()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            img(super::HOME_LOGO.clone())
                                .w(px(super::HOME_LOGO_SIZE))
                                .h(px(super::HOME_LOGO_SIZE)),
                        )
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Glyphdex"),
                        )
                        .child(
                            div()
                                .id("about-version")
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(format!("Version {current}")),
                        )
                        .child(div().text_sm().text_center().child(ABOUT_TAGLINE))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("License: {}", env!("CARGO_PKG_LICENSE"))),
                        )
                        .child(
                            Button::new("about-link")
                                .label("github.com/andreascorti/glyphdex")
                                .ghost()
                                .on_click(|_, _, cx| cx.open_url(glyphdex_update::REPO_PAGE)),
                        )
                        .child(
                            div()
                                .id("about-update-line")
                                .mt_2()
                                .text_sm()
                                .text_center()
                                .text_color(theme.muted_foreground)
                                .child(line),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .mt_2()
                                .child(
                                    Button::new("about-check")
                                        .label("Check now")
                                        .when_else(has_update, |b| b.outline(), |b| b.primary())
                                        .disabled(busy)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.check_updates_now(cx)
                                            }),
                                        ),
                                )
                                .when(has_update, |d| {
                                    d.child(
                                        Button::new("about-show").label("Show").primary().on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.show_update_from_about(cx)
                                            }),
                                        ),
                                    )
                                })
                                .child(
                                    Button::new("about-close")
                                        .label("Close")
                                        .outline()
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_about(cx)),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// True when Install and restart was already pressed during a download.
    fn update_install_queued(&self, cx: &App) -> bool {
        self.update_service(cx)
            .is_some_and(|s| s.read(cx).install_queued())
    }

    /// The Updates section of Settings.
    pub(super) fn render_update_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let UpdateSummary { status, line, .. } = self.update_summary(cx);
        let skipped = self.config.update_skipped_version.clone();
        let toggle =
            |id: &'static str, on: bool, set: fn(&mut Workspace, bool, &mut Context<Workspace>)| {
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new((id, 1usize))
                            .label("On")
                            .on_click(cx.listener(move |this, _, _, cx| set(this, true, cx)))
                            .when_else(on, |b| b.primary(), |b| b.outline()),
                    )
                    .child(
                        Button::new((id, 0usize))
                            .label("Off")
                            .on_click(cx.listener(move |this, _, _, cx| set(this, false, cx)))
                            .when_else(!on, |b| b.primary(), |b| b.outline()),
                    )
            };
        let row = |label: &'static str, hint: &'static str| {
            div()
                .flex()
                .flex_col()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hint),
                )
        };
        div()
            .id("update-settings")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Updates"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(
                                "Glyphdex looks for a new version at launch and once a day. A new version is checked against our signing key before it is installed. Nothing about you is sent.",
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("update-check-now")
                            .label("Check now")
                            .outline()
                            .disabled(matches!(
                                status,
                                Status::Checking | Status::Downloading { .. } | Status::Installing
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.check_updates_now(cx))),
                    )
                    .child(
                        div()
                            .id("update-status-line")
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(line),
                    )
                    .when(status.chip().is_some(), |d| {
                        d.child(
                            Button::new("update-show")
                                .label("Show")
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_update_dialog(true, cx)
                                })),
                        )
                    }),
            )
            .child(
                row("Check automatically", "At launch and every 24 hours.").child(toggle(
                    "update-check-auto",
                    self.config.update_check,
                    Workspace::set_update_check,
                )),
            )
            .child(
                row(
                    "Download automatically",
                    "Download a new version as soon as it is found. It is installed only when you restart.",
                )
                .child(toggle(
                    "update-auto-download",
                    self.config.update_auto_download,
                    Workspace::set_update_auto_download,
                )),
            )
            .child(
                row(
                    "Notify me",
                    "Show a macOS notification when a new version is found.",
                )
                .child(toggle(
                    "update-notify",
                    self.config.update_notify,
                    Workspace::set_update_notify,
                )),
            )
            .when_some(skipped, |d, v| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Skipping version {v}."))
                        .child(
                            Button::new("update-unskip")
                                .label("Stop skipping")
                                .ghost()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.clear_skipped_update(cx)),
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}

/// One block of release notes: a heading, a bullet with a dot, or a paragraph,
/// with bold and code marks styled instead of shown as characters.
fn render_note_block(block: NoteBlock, theme: &gpui_kit::component::Theme) -> AnyElement {
    let styled = |rich: Rich| {
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let code = HighlightStyle {
            background_color: Some(theme.accent),
            ..Default::default()
        };
        let mut marks: Vec<_> = rich
            .bold
            .into_iter()
            .map(|r| (r, bold))
            .chain(rich.code.into_iter().map(|r| (r, code)))
            .collect();
        marks.sort_by_key(|(r, _)| r.start);
        StyledText::new(rich.text).with_highlights(marks)
    };
    match block {
        NoteBlock::Heading(level, rich) => div()
            .mt_1()
            .font_weight(FontWeight::SEMIBOLD)
            .when(level == 1, |d| d.text_base())
            .child(styled(rich))
            .into_any_element(),
        NoteBlock::Bullet(rich) => div()
            .flex()
            .gap_2()
            .child(div().child("\u{2022}"))
            .child(div().flex_1().child(styled(rich)))
            .into_any_element(),
        NoteBlock::Paragraph(rich) => div().child(styled(rich)).into_any_element(),
    }
}
