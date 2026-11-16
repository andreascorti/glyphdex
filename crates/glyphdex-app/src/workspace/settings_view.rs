//! Settings (Cmd+,): which folder is the dex, and light / dark. Saved in
//! `~/Library/Application Support/Glyphdex/config.json`, shared with the
//! menu bar helper and the MCP server.

use glyphdex_core::{Vault, config::Appearance};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, button::*};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace};

impl Workspace {
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Settings;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Pick a folder with the system dialog, then [`Self::set_dex`].
    pub fn choose_dex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use as dex".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dir) = paths.into_iter().next()
            {
                this.update_in(cx, |ws, window, cx| ws.set_dex(&dir, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Make `dir` the dex: remember it, and reload the window on it (Home).
    pub fn set_dex(&mut self, dir: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let vault = match Vault::open(dir) {
            Ok(v) => v,
            Err(e) => {
                self.notice = Some(format!("Cannot use {} as the dex: {e}", dir.display()));
                cx.notify();
                return;
            }
        };
        self.flush_save(cx);
        let mut config = self.config.clone();
        config.dex = Some(vault.root().to_path_buf());
        let saved = self.save_config(&config);
        crate::remember_dex(vault.root());
        let index_file = super::index_path(&vault);
        let config_path = self.config_path.clone();
        let trasher = self.trasher.clone();
        let watching = self.watching;
        *self = Workspace::new(Some(vault), index_file, watching, window, cx);
        self.config_path = config_path;
        self.config = config;
        self.trasher = trasher;
        self.view = View::Home;
        self.notice = Some(match saved {
            Ok(()) => format!("Dex: {}", dir.display()),
            Err(e) => format!(
                "Opened {}, but the setting was not saved: {e}",
                dir.display()
            ),
        });
        cx.notify();
    }

    fn save_config(&self, config: &glyphdex_core::config::Config) -> std::io::Result<()> {
        match &self.config_path {
            Some(p) => config.save_to(p),
            None => Ok(()),
        }
    }

    pub fn set_appearance(
        &mut self,
        choice: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut config = self.config.clone();
        config.appearance = choice;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Appearance not saved: {e}"));
        }
        self.config = config;
        crate::theme::set_appearance(choice, window.appearance().into(), cx);
        cx.notify();
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let section = |title: &'static str, hint: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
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
                        .child(hint),
                )
        };
        let dex_line = match self.vault_root() {
            Some(p) => p.display().to_string(),
            None => "No dex chosen yet".to_string(),
        };
        let current = self.config.appearance;
        let choice = |id: &'static str, label: &'static str, icon: IconName, a: Appearance| {
            let b = Button::new(id).icon(Icon::new(icon)).label(label).on_click(
                cx.listener(move |this, _, window, cx| this.set_appearance(a, window, cx)),
            );
            if current == a {
                b.primary()
            } else {
                b.outline()
            }
        };
        div()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_8()
            .max_w(px(760.0))
            .child(div().text_3xl().font_weight(FontWeight::BOLD).child("Settings"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section(
                        "Dex",
                        "The folder of markdown notes Glyphdex shows. The menu bar helper and the MCP server use the same dex.",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.muted)
                                    .text_sm()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(dex_line),
                            )
                            .child(
                                Button::new("choose-dex")
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label("Choose\u{2026}")
                                    .primary()
                                    .on_click(cx.listener(|this, _, window, cx| this.choose_dex(window, cx))),
                            )
                            .when_some(self.vault_root().map(|p| p.to_path_buf()), |d, root| {
                                d.child(
                                    Button::new("reveal-dex")
                                        .label("Show in Finder")
                                        .outline()
                                        .on_click(move |_, _, cx| cx.reveal_path(&root)),
                                )
                            }),
                    )
                    .when(self.vault.is_some(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} notes", self.files.len())),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section("Appearance", "System follows the macOS setting."))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(choice("look-system", "System", IconName::Monitor, Appearance::System))
                            .child(choice("look-light", "Light", IconName::Sun, Appearance::Light))
                            .child(choice("look-dark", "Dark", IconName::Moon, Appearance::Dark)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(match &self.config_path {
                        Some(p) => format!("Saved in {}", p.display()),
                        None => "Settings are not saved in this session".to_string(),
                    }),
            )
    }
}
