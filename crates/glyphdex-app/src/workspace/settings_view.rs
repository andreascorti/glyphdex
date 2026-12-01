//! Settings (Cmd+,): which folder is the dex, and light / dark. Saved in
//! `~/Library/Application Support/Glyphdex/config.json`, shared with the
//! menu bar helper and the MCP server.

use glyphdex_core::{
    Vault,
    config::{Appearance, EditMode},
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, button::*};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace};

impl Workspace {
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Settings;
        // A tool installed since launch shows up.
        self.rediscover_ai_tools();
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
                this.update_in(cx, |ws, window, cx| {
                    ws.set_dex(&dir, window, cx);
                    // A folder the user already had: the wizard adds nothing.
                    if let Some(w) = ws.setup.as_mut() {
                        w.set_fresh_dex(false);
                    }
                })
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
        // The wizard and the tour survive the reload that a new dex causes.
        let setup = self.setup.take();
        let tour = self.tour.take();
        // The new workspace starts its own server: free the port first.
        self.stop_mcp_http();
        *self = Workspace::new(Some(vault), index_file, watching, window, cx);
        self.config_path = config_path;
        self.config = config;
        self.okf_sync_inputs(window, cx);
        self.trasher = trasher;
        self.tour = tour;
        self.view = if setup.is_some() {
            View::Setup
        } else {
            View::Home
        };
        self.setup = setup;
        self.notice = Some(match saved {
            Ok(()) => format!("Dex: {}", dir.display()),
            Err(e) => format!(
                "Opened {}, but the setting was not saved: {e}",
                dir.display()
            ),
        });
        cx.notify();
    }

    /// Create a dex from an Obsidian vault: pick the vault, then the new dex
    /// folder, copy (converting Excalidraw embeds, see `crate::import`) off
    /// the main thread, then switch to the new dex.
    pub fn import_obsidian(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick_vault = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Copy this vault".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick_vault.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let name = src
                .file_name()
                .map_or_else(|| "My".to_string(), |n| n.to_string_lossy().into_owned());
            let parent = src
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let Ok(pick_dest) = this.update(cx, |_, cx| {
                cx.prompt_for_new_path(&parent, Some(&format!("{name} dex")))
            }) else {
                return;
            };
            let Ok(Ok(Some(dest))) = pick_dest.await else {
                return;
            };
            this.update(cx, |ws, cx| {
                ws.notice = Some(format!("Creating the dex from {}\u{2026}", src.display()));
                cx.notify();
            })
            .ok();
            let (s2, d2) = (src.clone(), dest.clone());
            let result = cx
                .background_executor()
                .spawn(async move { crate::import::import_obsidian(&s2, &d2) })
                .await;
            this.update_in(cx, |ws, window, cx| match result {
                Ok(report) => {
                    ws.set_dex(&dest, window, cx);
                    if let Some(w) = ws.setup.as_mut() {
                        w.set_fresh_dex(true);
                    }
                    ws.notice = Some(format!(
                        "New dex at {}: {}",
                        dest.display(),
                        report.summary()
                    ));
                    for l in &report.drawings_left {
                        eprintln!("glyphdex: import left {l}");
                    }
                    cx.notify();
                }
                Err(e) => {
                    ws.notice = Some(format!("Could not create the dex: {e}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn save_config(
        &self,
        config: &glyphdex_core::config::Config,
    ) -> std::io::Result<()> {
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

    pub fn set_autocomplete(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut config = self.config.clone();
        config.autocomplete = on;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Autocomplete setting not saved: {e}"));
        }
        self.config = config;
        self.completion.set_enabled(on);
        cx.notify();
    }

    pub fn set_format_toolbar(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut config = self.config.clone();
        config.format_toolbar = on;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Formatting toolbar setting not saved: {e}"));
        }
        self.config = config;
        cx.notify();
    }

    pub fn set_default_edit_mode(
        &mut self,
        mode: EditMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // While editing, this also switches the open note (keeping the caret).
        self.set_edit_mode(mode, window, cx);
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
        let edit_current = self.config.edit_mode;
        let edit_choice =
            |id: &'static str, label: &'static str, m: EditMode| {
                let b = Button::new(id).label(label).on_click(cx.listener(
                    move |this, _, window, cx| this.set_default_edit_mode(m, window, cx),
                ));
                if edit_current == m {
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("import-obsidian")
                                    .icon(Icon::new(IconName::FolderPlus))
                                    .label("Create dex from an Obsidian vault\u{2026}")
                                    .outline()
                                    .on_click(cx.listener(|this, _, window, cx| this.import_obsidian(window, cx))),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Copies the vault into a new folder (the vault is not changed) and turns Excalidraw drawings into Glyphdex drawings."),
                            ),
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
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section(
                        "Editing",
                        "Edit shows the note rendered and shows the markdown only on the line you are on. Markdown is the plain markdown text. Cmd+E opens the one chosen here.",
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(edit_choice("edit-default-live", "Edit", EditMode::Live))
                            .child(edit_choice("edit-default-source", "Markdown", EditMode::Source)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section(
                        "Show formatting toolbar",
                        "A bar of buttons above the note while you edit, and the main ones next to selected text, so you need no Markdown signs. The shortcuts keep working when it is off.",
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("format-toolbar-on")
                                    .label("On")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_format_toolbar(true, cx)
                                    }))
                                    .when_else(
                                        self.config.format_toolbar,
                                        |b| b.primary(),
                                        |b| b.outline(),
                                    ),
                            )
                            .child(
                                Button::new("format-toolbar-off")
                                    .label("Off")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_format_toolbar(false, cx)
                                    }))
                                    .when_else(
                                        !self.config.format_toolbar,
                                        |b| b.primary(),
                                        |b| b.outline(),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section(
                        "Autocomplete",
                        "While you type: notes after [[, headings after #, files after ![[, tags, callout types, code languages and task dates.",
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("autocomplete-on")
                                    .label("On")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_autocomplete(true, cx)
                                    }))
                                    .when_else(
                                        self.config.autocomplete,
                                        |b| b.primary(),
                                        |b| b.outline(),
                                    ),
                            )
                            .child(
                                Button::new("autocomplete-off")
                                    .label("Off")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_autocomplete(false, cx)
                                    }))
                                    .when_else(
                                        !self.config.autocomplete,
                                        |b| b.primary(),
                                        |b| b.outline(),
                                    ),
                            ),
                    ),
            )
            .child(self.render_okf_settings(cx))
            .child(self.render_blocked_folders(cx))
            .child(self.render_mcp_http_settings(cx))
            .child(self.render_ai_settings(cx))
            .child(self.render_update_settings(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("run-setup")
                            .label("Run setup again")
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| this.start_setup(window, cx))),
                    )
                    .child(
                        Button::new("take-tour")
                            .label("Take the tour")
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| this.start_tour(window, cx))),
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
