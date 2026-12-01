//! First-run setup wizard and guided tour (ADR 0015). The steps and the tour
//! list are pure state in `glyphdex_core::setup`; this file draws them and
//! calls the same settings code as the Settings page.

use glyphdex_core::config::{Appearance, EditMode};
use glyphdex_core::setup::{
    Advance, Go, Step, Target, Tour, Wizard, mark_existing_user, show_at_launch,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, button::*};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{DEMO_NOTE, Mode, View, Workspace};
use crate::session::Session;

/// The example note the tour shows. It lives only in memory (a session with
/// no path), so it is never written, indexed or searched: nothing of it can
/// stay in a dex.
const TOUR_NOTE: &str = include_str!("../../assets/tour-note.md");

/// Where the user was when the tour started, so it can put them back.
#[derive(Debug, Clone)]
pub(super) struct TourResume {
    view: View,
    mode: Mode,
    rel: Option<String>,
    edit_mode: EditMode,
    /// The example note replaced the open note.
    example_shown: bool,
}

/// The note a finished setup opens in the dex.
const WELCOME_REL: &str = "Welcome to Glyphdex.md";

impl Workspace {
    /// At launch: the wizard replaces the Settings page on a first run.
    pub(super) fn setup_at_launch(&mut self) {
        let configured = self.config.dex.is_some();
        if show_at_launch(self.vault.is_some(), configured, self.config.setup_done) {
            self.setup = Some(Wizard::new());
            self.view = View::Setup;
        } else if mark_existing_user(configured, self.config.setup_done) {
            // Someone who set up a dex before the wizard existed.
            self.mark_setup_done();
        }
    }

    /// Start (or restart) the wizard: Settings "Run setup again", palette.
    pub fn start_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.end_tour(window, cx);
        self.setup = Some(Wizard::new());
        self.view = View::Setup;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn mark_setup_done(&mut self) {
        let mut config = self.config.clone();
        config.setup_done = true;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Setup state not saved: {e}"));
        }
        self.config = config;
    }

    pub(super) fn setup_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_dex = self.vault.is_some();
        let Some(w) = self.setup.as_mut() else {
            return;
        };
        if w.next(has_dex) == Advance::Finished {
            self.setup_finish(window, cx);
        }
        cx.notify();
    }

    /// Leave the wizard without a dex: the app opens as before, on Home.
    pub(super) fn setup_skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_setup_done();
        self.end_tour(window, cx);
        self.setup = None;
        self.go_home(window, cx);
    }

    /// Done: remember it. The welcome note is added only to a dex this wizard
    /// created (a new empty folder or an Obsidian import), never to a folder
    /// the user already had, and never over a note of the same name.
    pub fn setup_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fresh = self.setup.as_ref().is_some_and(Wizard::fresh_dex);
        self.mark_setup_done();
        self.end_tour(window, cx);
        self.setup = None;
        self.go_home(window, cx);
        if let (true, Some(vault)) = (fresh, self.vault.clone()) {
            if !self.files.iter().any(|f| f.rel == WELCOME_REL) {
                if let Err(e) = vault.write_atomic(WELCOME_REL, DEMO_NOTE) {
                    self.notice = Some(format!("Could not create {WELCOME_REL}: {e}"));
                } else {
                    glyphdex_core::note_order::record_created_now(&vault, WELCOME_REL);
                    self.rescan_vault(&vault);
                }
            }
            if self.files.iter().any(|f| f.rel == WELCOME_REL) {
                self.open_path(WELCOME_REL, window, cx);
                self.mode = Mode::Preview;
            }
        }
        cx.notify();
    }

    /// Create a new empty folder and use it as the dex.
    fn create_dex_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let pick = cx.prompt_for_new_path(&home, Some("Glyphdex"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dir))) = pick.await else {
                return;
            };
            this.update_in(cx, |ws, window, cx| {
                // Only a folder that is new or empty counts as created here.
                let empty = std::fs::read_dir(&dir).map_or(true, |mut d| d.next().is_none());
                match std::fs::create_dir_all(&dir) {
                    Ok(()) => {
                        ws.set_dex(&dir, window, cx);
                        if let Some(w) = ws.setup.as_mut() {
                            w.set_fresh_dex(empty);
                        }
                    }
                    Err(e) => {
                        ws.notice = Some(format!("Could not create {}: {e}", dir.display()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    // ----- guided tour -----------------------------------------------------

    /// Start the tour from Help, Settings or the palette. Not while the
    /// wizard is open: its last screen offers the tour.
    pub fn start_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_some() {
            self.notice = Some("Finish or skip the setup first, then take the tour".into());
            cx.notify();
            return;
        }
        self.begin_tour(Tour::new(), window, cx);
    }

    /// "Take a tour" on the wizard's last screen: when it ends the wizard
    /// comes back to that screen.
    pub(super) fn start_tour_from_wizard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_tour(Tour::from_wizard(), window, cx);
    }

    fn begin_tour(&mut self, tour: Tour, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.tour_resume = Some(TourResume {
            view: self.view,
            mode: self.mode,
            rel: self.session.rel.clone(),
            edit_mode: self.config.edit_mode,
            example_shown: false,
        });
        self.tour = Some(tour);
        self.tour_go(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn end_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tour.take() {
            self.tour_restore(window, cx);
            if t.returns_to_wizard() && self.setup.is_some() {
                self.view = View::Setup;
            }
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// The part of the window the current tour step points at, when it has
    /// an element to outline.
    pub(super) fn tour_target(&self) -> Option<Target> {
        self.tour.as_ref().map(|t| t.step().target)
    }

    pub(super) fn tour_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let more = self.tour.as_mut().map(Tour::advance);
        window.focus(&self.focus, cx);
        match more {
            Some(true) => self.tour_go(window, cx),
            Some(false) => self.end_tour(window, cx),
            None => {}
        }
        cx.notify();
    }

    pub(super) fn tour_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tour.as_mut() {
            t.back();
        }
        window.focus(&self.focus, cx);
        self.tour_go(window, cx);
        cx.notify();
    }

    /// Show the page the current step talks about (needs a dex).
    fn tour_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(t), Some(_)) = (&self.tour, &self.vault) else {
            return;
        };
        let go = t.step().go;
        // The sidebar and the rail are hidden behind the wizard.
        if self.view == View::Setup {
            self.view = View::Home;
        }
        self.sidebar_open = true;
        if go.needs_example() {
            self.tour_example(go, window, cx);
            return;
        }
        // Back from the example note to the real app.
        self.tour_leave_example(window, cx);
        match go {
            Go::Home => self.go_home(window, cx),
            Go::Graph => self.open_graph(window, cx),
            Go::Weekly => self.open_weekly(window, cx),
            _ => {}
        }
    }

    /// Show the in-memory example note in the mode the step is about. The
    /// user's saved editing mode is not changed on disk: the switch is made
    /// with the config path off, and put back by `tour_restore`.
    fn tour_example(&mut self, go: Go, window: &mut Window, cx: &mut Context<Self>) {
        use glyphdex_core::setup::Go as G;
        if !self.tour_resume.as_ref().is_some_and(|r| r.example_shown) {
            self.flush_save(cx);
            self.remember_view(cx);
            self.viewer = None;
            if self.mode == Mode::Edit {
                self.toggle_mode(window, cx);
            }
            self.session = Session::open(None, TOUR_NOTE.to_string());
            self.title_input
                .update(cx, |s, cx| s.set_value("Example note", window, cx));
            self.load_into_editor(TOUR_NOTE.to_string(), window, cx);
            self.refresh_note();
            if let Some(r) = self.tour_resume.as_mut() {
                r.example_shown = true;
            }
        }
        self.view = View::Note;
        let (editing, flavour) = match go {
            G::ExampleLive => (true, Some(EditMode::Live)),
            G::ExampleSource => (true, Some(EditMode::Source)),
            _ => (false, None),
        };
        if let Some(m) = flavour {
            self.set_flavour_in_memory(m, window, cx);
        }
        if editing != (self.mode == Mode::Edit) {
            self.toggle_mode(window, cx);
        }
        cx.notify();
    }

    /// Switch the editing flavour without writing `config.json`.
    fn set_flavour_in_memory(&mut self, m: EditMode, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.config_path.take();
        self.set_edit_mode(m, window, cx);
        self.config_path = path;
    }

    /// Drop the example note (if shown) and put the user's note back.
    fn tour_leave_example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.tour_resume.as_mut() else {
            return;
        };
        if !r.example_shown {
            return;
        }
        r.example_shown = false;
        let r = r.clone();
        if self.mode == Mode::Edit {
            self.toggle_mode(window, cx);
        }
        self.config.edit_mode = r.edit_mode;
        let index = r
            .rel
            .as_ref()
            .and_then(|rel| self.files.iter().position(|f| &f.rel == rel));
        match index {
            Some(i) => self.show_note(i, window, cx),
            None => {
                // No note was open: the in-memory demo note, as at launch.
                self.session = Session::open(None, DEMO_NOTE.to_string());
                self.load_into_editor(DEMO_NOTE.to_string(), window, cx);
                self.refresh_note();
            }
        }
        if r.mode == Mode::Edit && index.is_some() {
            self.toggle_mode(window, cx);
        }
    }

    /// The tour is over: remove the example, put back the mode and the place.
    fn tour_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tour_leave_example(window, cx);
        if let Some(r) = self.tour_resume.take() {
            self.config.edit_mode = r.edit_mode;
            self.view = r.view;
            if r.view == View::Home {
                self.refresh_home();
            }
        }
    }

    pub(super) fn render_tour(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tour = self.tour.as_ref()?;
        let theme = cx.theme().clone();
        let step = tour.step();
        let (n, total) = tour.position();
        let last = tour.is_last();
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
                        .id("tour")
                        .w_full()
                        .max_w(px(480.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_center()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("Tour {n} of {total}")),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(step.title),
                        )
                        .child(div().text_sm().child(step.body))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Button::new("tour-close").label("Close").ghost().on_click(
                                    cx.listener(|this, _, window, cx| this.end_tour(window, cx)),
                                ))
                                .child(div().flex_1())
                                .child(
                                    Button::new("tour-back")
                                        .label("Back")
                                        .outline()
                                        .disabled(!tour.can_back())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.tour_back(window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("tour-next")
                                        .label(if last { "Done" } else { "Next" })
                                        .primary()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.tour_next(window, cx)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Esc closes, \u{2190} \u{2192} move."),
                        ),
                )
                .into_any_element(),
        )
    }

    // ----- wizard ----------------------------------------------------------

    pub(super) fn render_setup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let w = self.setup.clone().unwrap_or_default();
        let step = w.step();
        let has_dex = self.vault.is_some();
        let muted = theme.muted_foreground;

        let body: AnyElement = match step {
            Step::Welcome => self.render_setup_welcome(cx).into_any_element(),
            Step::Dex => self.render_setup_dex(cx).into_any_element(),
            Step::Appearance => self.render_setup_appearance(cx).into_any_element(),
            Step::Ai => self.render_setup_ai(cx).into_any_element(),
            Step::Mcp => self.render_setup_mcp(cx).into_any_element(),
            Step::MenuBar => self.render_setup_menubar(cx).into_any_element(),
        };

        let footer = if w.at_choice() {
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .child(
                    Button::new("setup-finish")
                        .label("Finish")
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.setup_finish(window, cx))),
                )
                .child(
                    Button::new("setup-tour")
                        .label("Take a tour")
                        .outline()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_tour_from_wizard(window, cx)
                        })),
                )
                .child(
                    Button::new("setup-advanced")
                        .label("Advanced setup")
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.setup.as_mut() {
                                w.start_advanced();
                            }
                            cx.notify();
                        })),
                )
        } else {
            let last = step == Step::MenuBar;
            let primary = if step.is_advanced() {
                if last { "Finish" } else { "Next" }
            } else {
                "Continue"
            };
            div()
                .flex()
                .justify_center()
                .gap_2()
                .child(
                    Button::new("setup-next")
                        .label(primary)
                        .primary()
                        .disabled(step == Step::Dex && !has_dex)
                        .on_click(cx.listener(|this, _, window, cx| this.setup_next(window, cx))),
                )
                .when(step.is_advanced(), |d| {
                    d.child(
                        Button::new("setup-skip-step")
                            .label("Skip this step")
                            .outline()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.setup_next(window, cx)),
                            ),
                    )
                })
        };

        // Everything is centered in the window, both ways, in a column of
        // limited width. The scroll container does not center itself: the
        // wrapper inside is at least as tall as the window and centers, and
        // grows with a tall step, so the top is always reachable.
        div()
            .id("setup")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(SETUP_MAX_W))
                            .px_8()
                            .py_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_5()
                            .text_center()
                            .when(step != Step::Welcome, |d| {
                                d.child(div().text_xs().text_color(muted).child(format!(
                                    "Step {} of {}",
                                    step.number(),
                                    w.total()
                                )))
                                .child(
                                    div()
                                        .text_3xl()
                                        .font_weight(FontWeight::BOLD)
                                        .child(step.title()),
                                )
                            })
                            .child(body)
                            .child(footer)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(w.can_back(), |d| {
                                        d.child(
                                            Button::new("setup-back")
                                                .label("Back")
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(w) = this.setup.as_mut() {
                                                        w.back();
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("setup-skip")
                                            .label("Skip setup")
                                            .ghost()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.setup_skip(window, cx)
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_setup_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(
                img(super::SETUP_LOGO.clone())
                    .size(px(super::SETUP_LOGO_SIZE))
                    .flex_none(),
            )
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Welcome to Glyphdex"),
            )
            .child(para(
                &theme,
                "Glyphdex is a notes app that keeps everything on your Mac. Your notes are plain Markdown files in a folder you choose. You can draw diagrams inside a note, link notes together, and see your tasks on one page.",
            ))
            .child(para(
                &theme,
                "Setup takes three short steps: pick the folder for your notes, then pick how the app looks. Everything else is optional and can be changed later in Settings.",
            ))
    }

    fn render_setup_dex(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let line = match self.vault_root() {
            Some(p) => format!("Your dex: {}", p.display()),
            None => "No dex chosen yet. Pick one of the three ways.".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(para(
                &theme,
                "The dex is the folder where your notes live. Every note is a plain Markdown file, so you can open them with any other app and nothing is locked in. Glyphdex needs a dex to show anything, so this step comes first.",
            ))
            .child(option(
                &theme,
                Button::new("setup-new-dex")
                    .icon(Icon::new(IconName::FolderPlus))
                    .label("Create a new folder\u{2026}")
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.create_dex_folder(window, cx))),
                "Starts empty. You choose where the folder goes.",
            ))
            .child(option(
                &theme,
                Button::new("setup-pick-dex")
                    .icon(Icon::new(IconName::FolderOpen))
                    .label("Use an existing folder\u{2026}")
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.choose_dex(window, cx))),
                "Opens a folder of Markdown notes as it is. Your files are not changed until you edit a note.",
            ))
            .child(option(
                &theme,
                Button::new("setup-import")
                    .label("Import an Obsidian vault\u{2026}")
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.import_obsidian(window, cx))),
                "Copies the vault into a new folder and turns its Excalidraw drawings into Glyphdex drawings. The original vault is not changed.",
            ))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(line),
            )
    }

    fn render_setup_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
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
        let shown = self.config.format_toolbar;
        let toolbar_choice = |id: &'static str, label: &'static str, on: bool| {
            let b = Button::new(id)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_format_toolbar(on, cx)));
            if shown == on {
                b.primary()
            } else {
                b.outline()
            }
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(para(
                &theme,
                "This changes the colors of the app, not your notes. System follows the macOS setting and switches with it. Light and Dark stay fixed. The change applies at once.",
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(choice("setup-look-system", "System", IconName::Monitor, Appearance::System))
                    .child(choice("setup-look-light", "Light", IconName::Sun, Appearance::Light))
                    .child(choice("setup-look-dark", "Dark", IconName::Moon, Appearance::Dark)),
            )
            .child(para(
                &theme,
                "The formatting toolbar sits above a note while you edit it, with buttons for headings, bold, lists, links and tables, so you do not need to know Markdown. It only changes what the editor shows, never your notes. You can change it later in Settings.",
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(toolbar_choice("setup-toolbar-on", "Show the toolbar", true))
                    .child(toolbar_choice("setup-toolbar-off", "Hide the toolbar", false)),
            )
            .child(para(
                &theme,
                "That is the standard setup. Finish to open your first note, take a short tour of the app, or go on to the optional steps: AI writing, an MCP server and the menu bar helper.",
            ))
    }

    fn render_setup_ai(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = self
            .config
            .ai_writer
            .as_deref()
            .and_then(glyphdex_ai::Provider::parse);
        let mut buttons = div().flex().flex_wrap().justify_center().gap_2().child(
            Button::new("setup-ai-off")
                .label("Off")
                .when_else(current.is_none(), |b| b.primary(), |b| b.outline())
                .on_click(cx.listener(|this, _, _, cx| this.set_ai_writer(None, cx))),
        );
        for f in &self.ai.found {
            let p = f.provider;
            buttons = buttons.child(
                Button::new(SharedString::from(format!("setup-ai-{}", p.id())))
                    .label(p.name())
                    .when_else(current == Some(p), |b| b.primary(), |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ai_writer(Some(p), cx))),
            );
        }
        let status = if self.ai.found.is_empty() {
            "No supported tool found on this Mac. Install Claude Code or Kiro and sign in, then run setup again."
        } else if current.is_some() {
            "On. Nothing is sent until you click Write on the Weekly update page and then Send."
        } else {
            "Off. Glyphdex sends nothing."
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(para(
                &theme,
                "Optional. Glyphdex can write your weekly update, a short summary of what you did, with an AI tool already installed on this Mac. Glyphdex has no key and calls no service itself: the tool uses your own account.",
            ))
            .child(para(
                &theme,
                "Privacy: the text of the notes you worked on goes to that tool's provider. Each run shows what will be sent and waits for your Send. Folders hidden from agents are never sent.",
            ))
            .child(para(
                &theme,
                "Security: the tool runs with no tools, no MCP servers, no project settings and no shell, and no session history is kept (ADR 0013). It runs only when you click, with a time limit and a Cancel button.",
            ))
            .when(
                self.ai.found.iter().any(|f| f.provider.id() == "codex"),
                |d| {
                    d.child(para(
                        &theme,
                        "Codex cannot switch its tools off, so it runs in a read-only sandbox. That is a weaker guarantee than Claude or Kiro.",
                    ))
                },
            )
            .child(buttons)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
    }

    fn render_setup_mcp(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on = self.config.mcp_http;
        let status = match (&self.mcp.running, &self.mcp.error, on) {
            (Some(h), _, _) => format!("Listening on http://{}/mcp", h.addr()),
            (None, Some(e), true) => e.clone(),
            _ => "Off".to_string(),
        };
        let toggle = |id: &'static str, label: &'static str, active: bool| {
            Button::new(id)
                .label(label)
                .when_else(active, |b| b.primary(), |b| b.outline())
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(para(
                &theme,
                "Optional. MCP is how an AI assistant, such as Claude Code or Kiro, can read and search your notes. Turn it on to let an assistant on this Mac use your dex while Glyphdex is running.",
            ))
            .child(para(
                &theme,
                "Security: the server listens on this Mac only, and every request needs a secret token. Folders you hide from agents stay hidden, and Settings has a read-only option. It is off until you turn it on. The token and the config to copy into your assistant are in Settings.",
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        toggle("setup-mcp-on", "On", on).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_enabled(true, cx)),
                        ),
                    )
                    .child(
                        toggle("setup-mcp-off", "Off", !on).on_click(
                            cx.listener(|this, _, _, cx| this.set_mcp_http_enabled(false, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
    }

    fn render_setup_menubar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let found = std::env::current_exe()
            .ok()
            .and_then(|e| crate::menubar_launch::find_helper(&e))
            .is_some();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(para(
                &theme,
                "Optional. The menu bar helper is a small icon at the top of your screen. It shows how many tasks are due today or overdue, and the notes that need review, and lets you tick tasks without opening the app.",
            ))
            .child(para(
                &theme,
                "Glyphdex starts it together with the app, so there is nothing to turn on. It reads the same dex and shows only counts and task titles on this Mac. Nothing leaves your computer.",
            ))
            .child(
                Button::new("setup-menubar-start")
                    .label("Start it now")
                    .outline()
                    .disabled(!found)
                    .on_click(|_, _, _| crate::menubar_launch::ensure_running()),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if found {
                    "Found next to this app."
                } else {
                    "Not found next to this app (a build without the helper)."
                },
            ))
    }
}

/// Widest the wizard column gets.
const SETUP_MAX_W: f32 = 620.0;

/// A short paragraph of explanation.
fn para(theme: &gpui_kit::component::Theme, text: &'static str) -> Div {
    div()
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(text)
}

/// A button with one sentence under it saying what it does.
fn option(theme: &gpui_kit::component::Theme, button: Button, what: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(button)
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(what),
        )
}
