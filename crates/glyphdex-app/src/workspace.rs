//! The glyphdex window: vault sidebar with search, note pane (preview or
//! markdown source editor with autosave), backlinks, wikilink navigation and
//! the Home dashboard.
//!
//! Safety: saving goes through `Session`, which refuses to overwrite a file
//! that changed on disk and never writes when nothing changed.

use std::{path::PathBuf, time::Duration};

use chrono::{Local, NaiveDate, Weekday};
use glyphdex_core::{
    BlockKind, Index, Note, Vault,
    index::{Backlink, SearchHit, TaskBuckets, TaskRow},
    vault::NoteFile,
};
use gpui_kit::component::{
    ActiveTheme as _,
    button::*,
    input::{Editor, EditorState, Input, InputEvent, InputState},
    text::{MarkdownExtensions, TextView},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    canvas_plugin::{CanvasPlugin, Scenes, load_scenes},
    home::{self, WEEKS},
    links,
    session::{SaveState, Session},
};

const DEMO_NOTE: &str = include_str!("../assets/demo-note.md");
const AUTOSAVE_DELAY: Duration = Duration::from_millis(700);
/// The Tasks plugin follows the Obsidian locale; Sunday is inferred (Phase 1 report).
const FIRST_DAY: Weekday = Weekday::Sun;

/// A note ready to render: body without frontmatter plus its drawings.
pub struct LoadedNote {
    /// Bumped per load so the markdown view and parse cache never go stale.
    pub generation: u64,
    pub title: String,
    pub body: SharedString,
    pub scenes: Scenes,
    pub problems: Vec<String>,
}

pub fn load_note(rel: &str, source: &str, generation: u64) -> LoadedNote {
    let note = Note::parse(source);
    // The frontmatter holds drawing payloads (A-prime); it is not shown as prose.
    let body_start = note
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Frontmatter)
        .map_or(0, |b| b.span.end);
    let (scenes, problems) = load_scenes(&note);
    let title = note
        .frontmatter
        .as_ref()
        .and_then(|f| f.title.clone())
        .unwrap_or_else(|| rel.to_string());
    let body = links::rewrite_wikilinks(&source[body_start..], body_start, &note.links);
    LoadedNote {
        generation,
        title,
        body: body.into(),
        scenes,
        problems,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Note,
    Home,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preview,
    Edit,
}

pub struct Workspace {
    vault: Option<Vault>,
    index: Option<Index>,
    files: Vec<NoteFile>,
    view: View,
    mode: Mode,
    session: Session,
    note: LoadedNote,
    generation: u64,
    editor: Entity<EditorState>,
    search: Entity<InputState>,
    results: Vec<SearchHit>,
    query: String,
    backlinks: Vec<Backlink>,
    buckets: TaskBuckets,
    activity: std::collections::BTreeMap<NaiveDate, u32>,
    notice: Option<String>,
    save_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Where the search index lives: a per-vault file in the user cache dir, never
/// inside the vault.
pub fn index_path(vault: &Vault) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let home = std::env::var_os("HOME")?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    vault.root().hash(&mut h);
    let dir = PathBuf::from(home).join("Library/Caches/glyphdex");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("index-{:016x}.sqlite", h.finish())))
}

fn sorted_files(vault: &Vault) -> Vec<NoteFile> {
    let mut files = vault.scan().unwrap_or_default();
    files.sort_by_key(|f| f.rel.to_lowercase());
    files
}

impl Workspace {
    pub fn new(
        vault: Option<Vault>,
        index_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .soft_wrap(true)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search notes…"));

        let subscriptions = vec![
            cx.subscribe_in(
                &editor,
                window,
                |this: &mut Workspace, state, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = state.read(cx).value();
                        this.on_editor_change(text.as_ref(), cx);
                    }
                },
            ),
            cx.subscribe_in(
                &search,
                window,
                |this: &mut Workspace, state, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let q = state.read(cx).value().to_string();
                        this.run_search(q, cx);
                    }
                },
            ),
        ];

        let files = vault.as_ref().map(sorted_files).unwrap_or_default();
        let index = vault.as_ref().and_then(|v| {
            // No file given (tests, or no cache dir): keep the index in memory.
            let mut ix = match index_file {
                Some(p) => Index::open(p).ok()?,
                None => Index::open_in_memory().ok()?,
            };
            if let Err(e) = ix.sync(v) {
                eprintln!("glyphdex: index sync failed: {e}");
            }
            Some(ix)
        });

        let mut ws = Self {
            view: if vault.is_some() {
                View::Home
            } else {
                View::Note
            },
            mode: Mode::Preview,
            session: Session::open(None, DEMO_NOTE.to_string()),
            note: load_note("demo", DEMO_NOTE, 0),
            generation: 0,
            vault,
            index,
            files,
            editor,
            search,
            results: Vec::new(),
            query: String::new(),
            backlinks: Vec::new(),
            buckets: TaskBuckets::default(),
            activity: Default::default(),
            notice: None,
            save_task: None,
            _subscriptions: subscriptions,
        };
        ws.load_into_editor(DEMO_NOTE.to_string(), window, cx);
        ws.refresh_home();
        ws
    }

    // ----- note lifecycle -------------------------------------------------

    /// Put `text` in the editor and adopt whatever the editor normalizes it to
    /// as the session baseline, so merely opening never marks a note edited.
    fn load_into_editor(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |e, cx| e.set_value(text, window, cx));
        let normalized = self.editor.read(cx).value().to_string();
        self.session.rebase(&normalized);
    }

    fn selected_index(&self) -> Option<usize> {
        let rel = self.session.rel.as_deref()?;
        self.files.iter().position(|f| f.rel == rel)
    }

    pub fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel) = self.files.get(index).map(|f| f.rel.clone()) else {
            return;
        };
        self.flush_save(cx);
        let text = match self.vault.as_ref().map(|v| v.read(&rel)) {
            Some(Ok(t)) => t,
            Some(Err(e)) => format!("Could not read `{rel}`: {e}"),
            None => return,
        };
        self.session = Session::open(Some(rel), text.clone());
        self.load_into_editor(text, window, cx);
        self.view = View::Note;
        self.notice = None;
        self.refresh_note();
        cx.notify();
    }

    fn refresh_note(&mut self) {
        self.generation += 1;
        let rel = self.session.rel.clone().unwrap_or_else(|| "demo".into());
        self.note = load_note(&rel, &self.session.text, self.generation);
        self.backlinks = match (&self.index, &self.session.rel) {
            (Some(ix), Some(rel)) => ix.backlinks(rel).unwrap_or_default(),
            _ => Vec::new(),
        };
    }

    fn refresh_home(&mut self) {
        self.activity = home::activity_by_day(&self.files);
        if let Some(ix) = &self.index {
            self.buckets = ix
                .task_buckets(Local::now().date_naive(), FIRST_DAY)
                .unwrap_or_default();
        }
    }

    fn follow_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(enc) = url.strip_prefix(links::SCHEME) {
            let target = links::decode(enc);
            match links::resolve_link(&self.files, &target) {
                Some(i) => self.open(i, window, cx),
                None => {
                    self.notice = Some(format!("No note named \u{201c}{target}\u{201d}"));
                    cx.notify();
                }
            }
        } else {
            cx.open_url(url);
        }
    }

    fn open_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.files.iter().position(|f| f.rel == path) {
            self.open(i, window, cx);
        }
    }

    // ----- editing and saving ---------------------------------------------

    fn on_editor_change(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.session.set_text(text) {
            self.schedule_save(cx);
            cx.notify();
        }
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.session.rel.is_none() {
            return;
        }
        // Replacing the task cancels the previous one: a debounce.
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |ws, cx| ws.save_now(cx)).ok();
        }));
    }

    /// Save immediately if there is anything to save.
    fn flush_save(&mut self, cx: &mut Context<Self>) {
        if self.session.needs_save() && self.session.state == SaveState::Dirty {
            self.save_now(cx);
        }
        self.save_task = None;
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_task = None;
        let saved = *self.session.save(self.vault.as_ref()) == SaveState::Saved;
        if saved {
            if let (Some(ix), Some(v)) = (self.index.as_mut(), self.vault.as_ref())
                && let Err(e) = ix.sync(v)
            {
                eprintln!("glyphdex: index sync failed: {e}");
            }
            if let Some(v) = &self.vault {
                self.files = sorted_files(v);
            }
            self.refresh_home();
        }
        cx.notify();
    }

    fn toggle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Preview => {
                self.mode = Mode::Edit;
                let handle = self.editor.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            Mode::Edit => {
                self.flush_save(cx);
                self.mode = Mode::Preview;
                self.refresh_note();
            }
        }
        cx.notify();
    }

    fn run_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.results = match (&self.index, query.trim().is_empty()) {
            (Some(ix), false) => ix.search(&query, 40).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.query = query;
        cx.notify();
    }

    // ----- rendering --------------------------------------------------------

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let selected = self.selected_index();
        let mut list = div().id("note-list").flex_1().overflow_y_scroll();

        if self.query.trim().is_empty() {
            for (i, f) in self.files.iter().enumerate() {
                list = list.child(
                    div()
                        .id(("note", i))
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .text_sm()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when(self.view == View::Note && selected == Some(i), |d| {
                            d.bg(theme.accent).text_color(theme.accent_foreground)
                        })
                        .hover(|d| d.bg(theme.accent))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.open(i, window, cx)))
                        .child(f.rel.clone()),
                );
            }
        } else if self.results.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No matches"),
            );
        } else {
            for (i, h) in self.results.iter().enumerate() {
                let path = h.path.clone();
                list =
                    list.child(
                        div()
                            .id(("hit", i))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|d| d.bg(theme.accent))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_path(&path, window, cx)
                            }))
                            .child(div().text_sm().child(h.title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(h.snippet.clone()),
                            ),
                    );
            }
        }

        div()
            .w(px(300.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .border_r_1()
            .border_color(theme.border)
            .p_2()
            .child(
                Button::new("home")
                    .label("Home")
                    .when(self.view == View::Home, |b| b.primary())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_home();
                        this.view = View::Home;
                        cx.notify();
                    })),
            )
            .child(Input::new(&self.search))
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(match &self.vault {
                        Some(v) => format!("{} notes · {}", self.files.len(), v.root().display()),
                        None => "demo note (no vault)".to_string(),
                    }),
            )
            .child(list)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let title = match self.view {
            View::Home => "Home".to_string(),
            View::Note => self.note.title.clone(),
        };
        let status = if self.view == View::Note {
            self.session.state.label()
        } else {
            String::new()
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_sm().child(title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    )
                    .when(self.view == View::Note, |d| {
                        d.child(
                            Button::new("toggle-mode")
                                .label(if self.mode == Mode::Edit {
                                    "Preview"
                                } else {
                                    "Edit"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_mode(window, cx);
                                })),
                        )
                    }),
            )
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let n = &self.note;
        let this = cx.entity();
        let extensions = MarkdownExtensions::default()
            .plugin(CanvasPlugin::new(n.scenes.clone()))
            .parser_revision(n.generation + 1);
        let view = TextView::markdown(format!("note-{}", n.generation), n.body.clone())
            .markdown_extensions(extensions)
            .selectable(true)
            .on_link_click(move |url, _event, window, cx| {
                let url = url.to_string();
                this.update(cx, |ws, cx| ws.follow_link(&url, window, cx));
            });

        let mut col = div().max_w(px(920.0)).child(view);
        if let Some(notice) = &self.notice {
            col = col.child(
                div()
                    .mt_3()
                    .text_sm()
                    .text_color(rgb(0xd1242f))
                    .child(notice.clone()),
            );
        }
        if !n.problems.is_empty() {
            col = col.child(
                div()
                    .mt_3()
                    .text_sm()
                    .text_color(rgb(0xd1242f))
                    .child(n.problems.join("\n")),
            );
        }
        if !self.backlinks.is_empty() {
            let mut panel = div()
                .mt_8()
                .pt_3()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Linked from ({})", self.backlinks.len())),
                );
            for (i, b) in self.backlinks.iter().enumerate() {
                let path = b.source_path.clone();
                panel =
                    panel.child(
                        div()
                            .id(("backlink", i))
                            .py_1()
                            .cursor_pointer()
                            .hover(|d| d.text_color(theme.link))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_path(&path, window, cx)
                            }))
                            .child(div().text_sm().child(b.source_title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(b.context.clone()),
                            ),
                    );
            }
            col = col.child(panel);
        }
        div()
            .id("preview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_8()
            .child(col)
    }

    fn render_editor(&self) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .p_4()
            .child(Editor::new(&self.editor).bordered(false).h(relative(1.0)))
    }

    fn task_section(
        &self,
        id: &'static str,
        title: &str,
        rows: &[TaskRow],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut sec = div().mb_4().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{title} ({})", rows.len())),
        );
        if rows.is_empty() {
            return sec
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Nothing"),
                )
                .into_any_element();
        }
        for (g, (path, tasks)) in home::group_by_file(rows).into_iter().enumerate() {
            let open_path = path.to_string();
            sec = sec.child(
                div()
                    .id((id, g))
                    .mt_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme.link))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_path(&open_path, window, cx)
                    }))
                    .child(path.to_string()),
            );
            for t in tasks {
                let due = t.due.map(|d| format!("  📅 {d}")).unwrap_or_default();
                sec = sec.child(
                    div()
                        .pl_3()
                        .text_sm()
                        .child(format!("☐ {}{due}", t.description)),
                );
            }
        }
        sec.into_any_element()
    }

    fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let grid = home::activity_grid(&self.activity, Local::now().date_naive(), FIRST_DAY);
        debug_assert_eq!(grid.len(), WEEKS);
        let mut graph = div().flex().gap(px(2.0));
        for week in grid {
            let mut col = div().flex().flex_col().gap(px(2.0));
            for day in week {
                let cell = div().size(px(10.0)).rounded(px(2.0));
                col = col.child(match day {
                    None => cell,
                    Some(n) => match home::heat_color(n) {
                        Some(c) => cell.bg(rgb(c)),
                        None => cell.bg(theme.muted),
                    },
                });
            }
            graph = graph.child(col);
        }

        let b = &self.buckets;
        div()
            .id("home")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_8()
            .child(
                div()
                    .max_w(px(920.0))
                    .child(div().text_xl().mb_4().child("Home"))
                    .child(
                        div()
                            .text_sm()
                            .mb_2()
                            .child("My productivity (notes modified per day)"),
                    )
                    .child(div().mb_8().child(graph))
                    .child(self.task_section("overdue", "Overdue", &b.overdue, cx))
                    .child(self.task_section("today", "Due today", &b.due_today, cx))
                    .child(self.task_section("week", "This week", &b.this_week, cx))
                    .child(self.task_section("backlog", "TODO", &b.backlog, cx))
                    .child(self.task_section("done", "Done last week", &b.done_last_week, cx)),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = match (self.view, self.mode) {
            (View::Home, _) => self.render_home(cx).into_any_element(),
            (View::Note, Mode::Preview) => self.render_preview(cx).into_any_element(),
            (View::Note, Mode::Edit) => self.render_editor().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.render_header(cx))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod ui_tests {
    //! Headless tests that drive the real `Workspace` view in a test window.
    //! They cover the wiring (editor events, debounce, saves, navigation,
    //! indexing). They do not cover pixels or OS-level IME.
    use std::{fs, path::PathBuf};

    use super::*;
    // `super::*` brings GPUI's `test` macro; its expansion emits `#[test]`,
    // which must be Rust's built-in one.
    use std::prelude::v1::test;

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "glyphdex-ui-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).expect("create temp vault");
        dir
    }

    struct Fixture {
        dir: PathBuf,
        window: AnyWindowHandle,
        ws: Entity<Workspace>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn setup(cx: &mut TestAppContext, name: &str, notes: &[(&str, &str)]) -> Fixture {
        let dir = tempdir(name);
        for (rel, text) in notes {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            fs::write(p, text).expect("seed note");
        }
        let vault = Vault::open(&dir).expect("open vault");
        cx.update(gpui_kit::init);
        let (window, ws) = cx.update(|cx| {
            let mut ws = None;
            let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let e = cx.new(|cx| Workspace::new(Some(vault), None, window, cx));
                ws = Some(e.clone());
                e
            })
            .expect("open test window");
            (w.0, ws.expect("workspace built"))
        });
        Fixture { dir, window, ws }
    }

    fn with_ws<R>(
        cx: &mut TestAppContext,
        f: &Fixture,
        run: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> R {
        cx.update_window(f.window, |_, window, cx| {
            f.ws.update(cx, |ws, cx| run(ws, window, cx))
        })
        .expect("window alive")
    }

    /// Type like a user: enter Edit mode (focuses the editor), then send text
    /// through the window's OS input path. The caret starts at the beginning.
    fn type_text(cx: &mut TestAppContext, f: &Fixture, text: &str) {
        with_ws(cx, f, |ws, window, cx| {
            if ws.mode == Mode::Preview {
                ws.toggle_mode(window, cx);
            }
        });
        cx.run_until_parked();
        cx.simulate_input(f.window, text);
        cx.run_until_parked();
    }

    fn after_autosave_delay(cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn opening_does_not_dirty_and_editing_autosaves(cx: &mut TestAppContext) {
        let f = setup(cx, "autosave", &[("a.md", "hello\n")]);
        with_ws(cx, &f, |ws, window, cx| ws.open(0, window, cx));
        cx.run_until_parked();
        after_autosave_delay(cx);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(
                ws.session.state,
                SaveState::Clean,
                "opening must not mark the note edited"
            );
        });

        type_text(cx, &f, "world ");
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Dirty)
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("a.md")).unwrap(),
            "hello\n",
            "nothing is written before the debounce elapses"
        );

        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("a.md")).unwrap(),
            "world hello\n"
        );
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Saved)
        });
    }

    #[gpui_kit::test]
    fn rapid_edits_collapse_into_one_final_write(cx: &mut TestAppContext) {
        let f = setup(cx, "debounce", &[("a.md", "x\n")]);
        with_ws(cx, &f, |ws, window, cx| ws.open(0, window, cx));
        cx.run_until_parked();
        for chunk in ["1", "2", "3"] {
            type_text(cx, &f, chunk);
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        assert_eq!(
            fs::read_to_string(f.dir.join("a.md")).unwrap(),
            "x\n",
            "still debouncing"
        );
        after_autosave_delay(cx);
        assert_eq!(fs::read_to_string(f.dir.join("a.md")).unwrap(), "123x\n");
    }

    #[gpui_kit::test]
    fn an_external_edit_is_never_overwritten(cx: &mut TestAppContext) {
        let f = setup(cx, "conflict", &[("a.md", "one\n")]);
        with_ws(cx, &f, |ws, window, cx| ws.open(0, window, cx));
        cx.run_until_parked();
        fs::write(f.dir.join("a.md"), "edited elsewhere\n").unwrap();
        type_text(cx, &f, "mine ");
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("a.md")).unwrap(),
            "edited elsewhere\n",
            "the external edit must survive"
        );
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Conflict)
        });
    }

    #[gpui_kit::test]
    fn switching_notes_flushes_pending_edits(cx: &mut TestAppContext) {
        let f = setup(cx, "switch", &[("a.md", "A\n"), ("b.md", "B\n")]);
        with_ws(cx, &f, |ws, window, cx| ws.open(0, window, cx));
        cx.run_until_parked();
        type_text(cx, &f, "edited ");
        // Switch before the debounce fires: the edit must not be lost.
        with_ws(cx, &f, |ws, window, cx| ws.open(1, window, cx));
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.dir.join("a.md")).unwrap(),
            "edited A\n"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("b.md")).unwrap(),
            "B\n",
            "b untouched"
        );
        after_autosave_delay(cx);
        assert_eq!(fs::read_to_string(f.dir.join("b.md")).unwrap(), "B\n");
    }

    #[gpui_kit::test]
    fn wikilinks_navigate_and_unresolved_ones_say_so(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "links",
            &[
                ("a.md", "go to [[b]] or [[nowhere]]\n"),
                ("sub/b.md", "back to [[a]]\n"),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            assert!(
                ws.note.body.contains("](glyphdex-note:b)"),
                "{}",
                ws.note.body
            );
            ws.follow_link("glyphdex-note:b", window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("sub/b.md"));
            assert_eq!(ws.backlinks.len(), 1, "a links to b");
            assert_eq!(ws.backlinks[0].source_path, "a.md");
            ws.follow_link("glyphdex-note:nowhere", window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("sub/b.md"), "stays put");
            assert!(ws.notice.as_deref().unwrap_or("").contains("nowhere"));
        });
    }

    #[gpui_kit::test]
    fn search_and_home_read_the_index(cx: &mut TestAppContext) {
        let today = Local::now().date_naive();
        let past = today - chrono::Days::new(30);
        let note = format!("Gateway notes\n\n- [ ] ship the thing 📅 {past}\n- [ ] someday\n");
        let f = setup(
            cx,
            "index",
            &[("plan.md", &note), ("other.md", "nothing here\n")],
        );
        with_ws(cx, &f, |ws, _, cx| {
            ws.run_search("gatew".into(), cx);
            assert_eq!(ws.results.len(), 1, "prefix search finds the note");
            assert_eq!(ws.results[0].path, "plan.md");
            ws.run_search("   ".into(), cx);
            assert!(ws.results.is_empty());
            ws.refresh_home();
            assert_eq!(ws.buckets.overdue.len(), 1, "the dated task is overdue");
            assert_eq!(ws.buckets.backlog.len(), 1, "the undated task is backlog");
            assert_eq!(ws.view, View::Home, "a vault opens on Home");
        });
    }
}
