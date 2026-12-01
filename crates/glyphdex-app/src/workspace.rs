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
    config::EditMode,
    index::{Backlink, SearchHit, TaskRow},
    vault::{NoteFile, TreeKind, TreeNode, VaultEvent, VaultWatcher},
};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::*,
    input::{Editor, EditorState, Input, InputEvent, InputState, TextareaState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    text::{MarkdownExtensions, TextView, TextViewState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    agenda::Bucket,
    canvas_editor::{CanvasEditor, CanvasEvent},
    canvas_payload,
    canvas_plugin::{CanvasPlugin, Scenes, load_scenes},
    edit_view::{self, Hidden},
    export::{self, Format},
    home, links,
    live_editor::{self, LiveEditor, LiveEvent},
    note_ops,
    session::{SaveState, Session},
    tabs::Tabs,
    task_edit,
};

mod ai_writer;
mod drawing_viewer;
mod file_ops;
mod find_view;
mod graph_page;
mod home_view;
mod insights_view;
mod live_view;
mod mcp_http;
mod nav_rail;
use glyphdex_core::okf::review as okf_review;
use glyphdex_core::setup::Target;
mod okf_verify;
mod okf_view;
mod outline_view;
mod palette_view;
mod settings_view;
mod setup_view;
mod status_bar;
mod suggestions_view;
mod tab_view;
mod toast;
mod toolbar;
mod tree_view;
mod update_view;
mod weekly_view;

use file_ops::Entry;

gpui_kit::actions!(
    glyphdex,
    [
        NewNote,
        ToggleEditMode,
        InsertDrawing,
        FocusSearch,
        ToggleSidebar,
        GoHome,
        RenameNote,
        NewFolder,
        ExportMarkdown,
        ExportConfluence,
        CopyForConfluence,
        OpenSettings,
        OpenDex,
        OpenPalette,
        NewTab,
        CloseTab,
        NavBack,
        NavForward,
        NextTab,
        PrevTab,
        Find,
        FindReplace,
        FindNext,
        FindPrev,
        RunSetup,
        TakeTour,
        ShowAbout
    ]
);

/// App-wide shortcuts. Call once at start, after `gpui_kit::init`.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("cmd-e", ToggleEditMode, None),
        KeyBinding::new("cmd-shift-d", InsertDrawing, None),
        KeyBinding::new("cmd-o", FocusSearch, None),
        KeyBinding::new("cmd-\\", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-f", FocusSearch, None),
        KeyBinding::new("cmd-shift-h", GoHome, None),
        KeyBinding::new("f2", RenameNote, None),
        KeyBinding::new("cmd-shift-n", NewFolder, None),
        KeyBinding::new("cmd-shift-e", ExportMarkdown, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-k", OpenPalette, None),
        KeyBinding::new("cmd-f", Find, None),
        KeyBinding::new("alt-cmd-f", FindReplace, None),
        KeyBinding::new("cmd-g", FindNext, None),
        KeyBinding::new("cmd-shift-g", FindPrev, None),
        KeyBinding::new("cmd-p", OpenPalette, None),
        KeyBinding::new("cmd-shift-o", OpenDex, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-[", NavBack, None),
        KeyBinding::new("cmd-]", NavForward, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
    ]);
    live_editor::bind_keys(cx);
}

/// The status line after a move or rename: what happened, how many other
/// notes had links rewritten, and which could not be updated.
fn moved_message(what: String, updated: usize, skipped: &[String]) -> String {
    let mut msg = what;
    if updated > 0 {
        msg.push_str(&format!(
            ", links updated in {updated} note{}",
            if updated == 1 { "" } else { "s" }
        ));
    }
    if !skipped.is_empty() {
        msg.push_str(&format!(". Links NOT updated in: {}", skipped.join(", ")));
    }
    msg
}

/// The sidebar and header background: the theme's sidebar colour, fading
/// slightly toward the brand primary at the bottom, so the app chrome reads
/// apart from the white (or ink, in dark mode) working area.
fn chrome_gradient(theme: &gpui_kit::component::Theme) -> Background {
    let top = theme.sidebar;
    let bottom = top.blend(theme.sidebar_primary.opacity(0.07));
    linear_gradient(
        180.,
        linear_color_stop(top, 0.),
        linear_color_stop(bottom, 1.),
    )
}

/// A note being dragged in the sidebar tree.
#[derive(Clone)]
struct DraggedNote {
    rel: String,
    title: String,
}

/// What follows the pointer while a note is dragged.
struct DragChip(String);

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_sm()
            .shadow_md()
            .child(self.0.clone())
    }
}

const DEMO_NOTE: &str = include_str!("../assets/demo-note.md");
const AUTOSAVE_DELAY: Duration = Duration::from_millis(700);
/// Wait after the last change before refreshing the dex-wide counts.
const DEX_REFRESH_DELAY: Duration = Duration::from_millis(1500);
/// How often the file watcher's events are collected (also a debounce).
const WATCH_POLL: Duration = Duration::from_millis(400);
/// The Tasks plugin follows the Obsidian locale; Sunday is inferred (Phase 1 report).
const FIRST_DAY: Weekday = Weekday::Sun;

/// The Glyphdex symbol (`assets/logo/glyphdex-symbol.svg`), exported at 48 px
/// with rsvg-convert and shown at 24 px (retina 2x). Exported at the display
/// size because GPUI renders an SVG image at about 1024 px and then shrinks it,
/// which looks poor at sidebar size.
const BRAND_ICON_PNG: &[u8] = include_bytes!("../assets/brand/glyphdex-symbol-48.png");
const BRAND_ICON_SIZE: f32 = 24.0;
static BRAND_ICON: std::sync::LazyLock<std::sync::Arc<Image>> = std::sync::LazyLock::new(|| {
    std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, BRAND_ICON_PNG.to_vec()))
});

/// The symbol on the setup Welcome screen: 320 px shown at 160 px (retina 2x).
/// Exported at twice the display size, as the others are: GPUI shrinks a large
/// image poorly, and the wordmark PNG rendered badly on Home.
const SETUP_LOGO_PNG: &[u8] = include_bytes!("../assets/brand/glyphdex-symbol-320.png");
const SETUP_LOGO_SIZE: f32 = 160.0;
static SETUP_LOGO: std::sync::LazyLock<std::sync::Arc<Image>> = std::sync::LazyLock::new(|| {
    std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, SETUP_LOGO_PNG.to_vec()))
});

/// The larger symbol at the top of Home: the same export at 112 px, shown at
/// 56 px (retina 2x).
const HOME_LOGO_PNG: &[u8] = include_bytes!("../assets/brand/glyphdex-symbol-112.png");
const HOME_LOGO_SIZE: f32 = 56.0;
static HOME_LOGO: std::sync::LazyLock<std::sync::Arc<Image>> = std::sync::LazyLock::new(|| {
    std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, HOME_LOGO_PNG.to_vec()))
});

/// A note ready to render: body without frontmatter plus its drawings.
pub struct LoadedNote {
    /// Bumped per load so the markdown view and parse cache never go stale.
    pub generation: u64,
    pub title: String,
    pub body: SharedString,
    pub scenes: Scenes,
    pub problems: Vec<String>,
    /// Zero-based source line where `body` starts (after the frontmatter).
    /// Wikilink rewriting never crosses lines, so body line N is source line
    /// `body_line + N`.
    pub body_line: usize,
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
        body_line: task_edit::line_of(source, body_start),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Note,
    Home,
    /// Full-pane editor for one drawing of the open note.
    Canvas,
    /// Dex folder and appearance.
    Settings,
    /// The first-run setup wizard (ADR 0015).
    Setup,
    /// Notes that need a person's review (OKF).
    Review,
    /// The review queue of suggested links (knowledge graph).
    Suggestions,
    /// Clusters, gaps, timeline and overview of the dex.
    Insights,
    /// The weekly update: facts of a week and the written update (ADR 0013).
    Weekly,
    /// The knowledge graph, with the orphans and ghosts lists.
    Graph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preview,
    Edit,
}

/// Where a note's view was left.
#[derive(Clone)]
struct NoteView {
    preview: Point<Pixels>,
    live_scroll: Pixels,
    caret: Option<usize>,
}

pub struct Workspace {
    vault: Option<Vault>,
    index: Option<Index>,
    files: Vec<NoteFile>,
    view: View,
    mode: Mode,
    session: Session,
    /// Open notes as tabs, each with its own back/forward trail.
    tabs: Tabs,
    note: LoadedNote,
    generation: u64,
    editor: Entity<EditorState>,
    /// The block being edited in Live preview, and its text area.
    live: Option<live_view::LiveEdit>,
    live_state: Entity<TextareaState>,
    /// The live preview editor (ADR 0009) and the note text it last held.
    live_editor: Entity<LiveEditor>,
    /// The formatting toolbar and link panel of the Edit mode.
    format_toolbar: Entity<toolbar::FormatToolbar>,
    /// The floating bar over a selection.
    selection_bar: Entity<toolbar::SelectionBar>,
    /// What smart completion offers (ADR 0010), shared by the editors.
    completion: std::rc::Rc<crate::completion::Shared>,
    live_synced: String,
    search: Entity<InputState>,
    results: Vec<SearchHit>,
    /// The highlighted search result (keyboard) and the results' scroll.
    search_sel: usize,
    /// The sidebar (search and tree) is shown; Cmd+\\ folds it away.
    sidebar_open: bool,
    /// The drawing shown in the zoom view over the window.
    viewer: Option<drawing_viewer::DrawingViewer>,
    /// The dex changed (launch, a save, a file op, the watcher): the counts
    /// and lists derived from every note (Needs review, the Home insights,
    /// the graph) are refreshed shortly after, in the background.
    dex_dirty: bool,
    dex_refresh: Option<Task<()>>,
    search_scroll: ScrollHandle,
    query: String,
    backlinks: Vec<Backlink>,
    /// Every task in the vault; the built-in Home classifies them (`agenda`).
    tasks: Vec<TaskRow>,
    /// The Home task filter.
    home_filter: Bucket,
    /// Home's "add a task" field and the due date it will use.
    home_task_input: Entity<InputState>,
    new_task_due: home_view::Due,
    /// A typed due date for the new task; when filled it wins over the chip.
    home_task_date: Entity<InputState>,
    /// The Home task being edited (path, 1-based line) and its fields.
    editing_task: Option<(String, usize)>,
    edit_text: Entity<InputState>,
    edit_due: Entity<InputState>,
    activity: std::collections::BTreeMap<NaiveDate, u32>,
    /// The update shown on the Weekly page (Monday of that week, markdown),
    /// the saved one when there is one (see `refresh_weekly`).
    weekly: Option<(NaiveDate, String)>,
    /// The written update of the week on the Weekly page, when one exists:
    /// it is the report then, and the facts are one click away.
    weekly_written: Option<String>,
    /// The facts are shown under a written update.
    weekly_show_facts: bool,
    /// The week picked on the Weekly page; `None` is the default week.
    weekly_week: Option<NaiveDate>,
    /// The line of the Home card, for the default week.
    weekly_home: Option<weekly_view::HomeLine>,
    /// The About dialog is open.
    about_open: bool,
    notice: Option<String>,
    /// The notice on screen and the serial of its dismiss timer (see `toast`).
    notice_watch: Option<(String, u64)>,
    notice_serial: u64,
    save_task: Option<Task<()>>,
    /// The drawing payload removed from the editor view (see `edit_view`).
    hidden: Option<Hidden>,
    tree: Option<TreeNode>,
    /// The open note's title, editable in place; confirming renames the file.
    title_input: Entity<InputState>,
    /// Root focus, so shortcuts work before anything else has focus.
    focus: FocusHandle,
    /// Reports external changes to the vault; polled by `_watch_task`.
    watcher: Option<VaultWatcher>,
    _watch_task: Option<Task<()>>,
    /// The drawing being edited (canvas id, editor) and its event subscription.
    canvas: Option<(String, Entity<CanvasEditor>, Subscription)>,
    /// Folder paths currently expanded in the sidebar tree.
    expanded: std::collections::HashSet<String>,
    /// The tree row the arrow keys are on, its scroll position, the row to
    /// scroll to on the next draw, and its keyboard focus.
    tree_cursor: Option<String>,
    tree_scroll: ScrollHandle,
    /// Scroll position of the Preview, kept across re-renders of the note.
    preview_scroll: ScrollHandle,
    /// Pinch zoom of the note text in Read mode (1.0 = normal).
    read_zoom: f32,
    /// The Preview's text view state, owned here so the find bar can read its
    /// rendered text and paint matches in it.
    preview_state: Entity<TextViewState>,
    /// The Cmd+F bar, when open.
    find: Option<find_view::Find>,
    /// Window bounds of the rendered note body in the Preview, measured each
    /// frame, so the outline knows where it starts and how tall it is apart
    /// from the blocks the app adds around it.
    outline_panel: crate::outline::Panel,
    /// Scroll movement the section tooltip reacts to.
    scroll_tip: std::cell::RefCell<outline_view::TipState>,
    preview_body: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Where each note was left (scroll and caret), so coming back to a tab
    /// or a note shows it as it was.
    view_memory: std::collections::HashMap<String, NoteView>,
    tree_reveal: std::cell::Cell<Option<String>>,
    tree_focus: FocusHandle,
    /// The folder whose name is being edited in the tree, and its field.
    renaming: Option<String>,
    folder_input: Entity<InputState>,
    /// Where deleted notes and folders go (the system Trash; a temp dir in tests).
    trasher: file_ops::Trasher,
    /// User settings and where they are saved (`None` in tests: never the
    /// user's real file).
    config: glyphdex_core::config::Config,
    config_path: Option<PathBuf>,
    /// Whether this workspace follows external changes (kept when the dex changes).
    watching: bool,
    /// The Cmd+K palette, while open.
    palette: Option<palette_view::Palette>,
    /// OKF settings fields, the "Needs review" list and the trust badge.
    okf: okf_view::OkfUi,
    /// The HTTP MCP server this app hosts (ADR 0012).
    mcp: mcp_http::McpHttpUi,
    /// The written weekly update (ADR 0013).
    ai: ai_writer::AiUi,
    /// The setup wizard, while it is open (ADR 0015).
    setup: Option<glyphdex_core::setup::Wizard>,
    /// The guided tour, while it is running.
    tour: Option<glyphdex_core::setup::Tour>,
    /// Where the user was when the tour started (see `setup_view`).
    tour_resume: Option<setup_view::TourResume>,
    /// The Suggestions view: proposals, filters, this session's accepts.
    sugg: suggestions_view::SuggestUi,
    /// The Insights page and the Home card.
    insights: insights_view::InsightsUi,
    /// The Graph page and the local graph panel.
    graph: graph_page::GraphUi,
    _subscriptions: Vec<Subscription>,
}

#[cfg(test)]
trait CloneParts {
    fn clone_parts(&self) -> (String, Entity<CanvasEditor>);
}

#[cfg(test)]
impl CloneParts for (String, Entity<CanvasEditor>, Subscription) {
    fn clone_parts(&self) -> (String, Entity<CanvasEditor>) {
        (self.0.clone(), self.1.clone())
    }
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

/// The dex tree, each folder ordered as the sidebar shows it (`mode`).
fn sorted_tree(
    vault: &Vault,
    files: &[NoteFile],
    mode: glyphdex_core::note_order::TreeSort,
) -> Option<TreeNode> {
    use glyphdex_core::note_order::{Created, Order, sort_tree};
    let mut tree = vault.file_tree().ok()?;
    sort_tree(
        &mut tree,
        mode,
        files,
        &Created::load(vault),
        &Order::load(vault),
        vault.root(),
    );
    Some(tree)
}

fn sorted_files(vault: &Vault) -> Vec<NoteFile> {
    let mut files = vault.scan().unwrap_or_default();
    files.sort_by_key(|f| f.rel.to_lowercase());
    files
}

impl Workspace {
    /// `watch`: follow external changes to the vault (off in tests that need
    /// deterministic file contents).
    pub fn new(
        vault: Option<Vault>,
        index_file: Option<PathBuf>,
        watch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .soft_wrap(true)
        });
        let live_state = live_view::new_state(window, cx);
        let live_editor = cx.new(LiveEditor::new);
        let ws_handle = cx.weak_entity();
        let format_toolbar = {
            let editor = live_editor.clone();
            cx.new(|cx| toolbar::FormatToolbar::new(editor, ws_handle, window, cx))
        };
        let selection_bar = {
            let (editor, bar) = (live_editor.clone(), format_toolbar.clone());
            cx.new(|cx| toolbar::SelectionBar::new(editor, bar, cx))
        };
        let completion = crate::completion::Shared::new();
        live_editor.update(cx, |e, _| e.set_completion(completion.clone()));
        editor.update(cx, |e, _| {
            e.lsp_mut().completion_provider =
                Some(std::rc::Rc::new(crate::completion::SourceProvider {
                    shared: completion.clone(),
                }));
            e.lsp_mut().set_completion_highlighter(std::rc::Rc::new(
                gpui_kit::component::input::highlight_characters,
            ));
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search notes…"));
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder(note_ops::UNTITLED));
        let edit_text = cx.new(|cx| InputState::new(window, cx).placeholder("Task"));
        let edit_due = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let home_task_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Add a task to the Inbox, then press Enter")
        });
        let home_task_date = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let folder_input = cx.new(|cx| InputState::new(window, cx));
        let preview_state = cx.new(|cx| TextViewState::markdown("", cx));
        let focus = cx.focus_handle();

        let subscriptions = vec![
            // A new parse of the Preview text: the find bar searches it again.
            cx.observe(&preview_state, |this: &mut Workspace, _, cx| {
                this.find_preview_parsed(cx)
            }),
            live_view::subscribe(&live_state, window, cx),
            cx.subscribe_in(
                &live_editor,
                window,
                |this: &mut Workspace, _, event: &LiveEvent, window, cx| match event {
                    LiveEvent::Changed => this.on_live_editor_changed(cx),
                    LiveEvent::Leave => this.toggle_mode(window, cx),
                    LiveEvent::FindReplace => this.open_find(true, window, cx),
                    LiveEvent::EditLink => {
                        let bar = this.format_toolbar.clone();
                        bar.update(cx, |b, cx| b.open_link(window, cx));
                    }
                    LiveEvent::OpenLink(t) => this.open_live_link(t, window, cx),
                    LiveEvent::OpenDrawing(id) => this.open_canvas(id, window, cx),
                    LiveEvent::ZoomDrawing(id) => this.open_drawing_viewer(id, window, cx),
                    LiveEvent::DeleteDrawing(id) => {
                        this.confirm_delete_drawing(id.clone(), window, cx)
                    }
                },
            ),
            cx.subscribe_in(
                &folder_input,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit_folder_rename(window, cx)
                    }
                    _ => {}
                },
            ),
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
                |this: &mut Workspace, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let q = state.read(cx).value().to_string();
                        this.run_search(q, cx);
                    }
                    // Enter opens the highlighted result in a new tab,
                    // Cmd+Enter in the current one.
                    InputEvent::PressEnter { secondary, .. } => {
                        if let Some(h) = this.results.get(this.search_sel) {
                            let path = h.path.clone();
                            this.open_search_hit(&path, *secondary, window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &edit_text,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_task_edit(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &edit_due,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_task_edit(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &home_task_date,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_inbox_task(window, cx),
                    // The chips show as unselected while a date is typed.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &home_task_input,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.add_inbox_task(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &title_input,
                window,
                |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.commit_title(window, cx);
                        this.focus_body(window, cx);
                    }
                    InputEvent::Blur => this.commit_title(window, cx),
                    _ => {}
                },
            ),
        ];

        let watcher = if watch {
            vault.as_ref().and_then(|v| v.watch().ok())
        } else {
            None
        };
        let watch_task = watcher.is_some().then(|| {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(WATCH_POLL).await;
                    if this
                        .update_in(cx, |ws, window, cx| ws.poll_watcher(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });

        let graph_cache = index_file
            .as_deref()
            .map(crate::graph_view::data::cache_path_for);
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
            // No dex yet: start where one is chosen.
            view: if vault.is_some() {
                View::Home
            } else {
                View::Settings
            },
            mode: Mode::Preview,
            session: Session::open(None, DEMO_NOTE.to_string()),
            tabs: Tabs::default(),
            note: load_note("demo", DEMO_NOTE, 0),
            generation: 0,
            vault,
            index,
            files,
            editor,
            live: None,
            live_state,
            live_editor,
            format_toolbar,
            selection_bar,
            completion,
            live_synced: String::new(),
            search,
            results: Vec::new(),
            search_sel: 0,
            sidebar_open: true,
            viewer: None,
            dex_dirty: true,
            dex_refresh: None,
            search_scroll: ScrollHandle::new(),
            query: String::new(),
            backlinks: Vec::new(),
            tasks: Vec::new(),
            home_filter: Bucket::Today,
            home_task_input,
            new_task_due: home_view::Due::default_for(Bucket::Today),
            home_task_date,
            editing_task: None,
            edit_text,
            edit_due,
            activity: Default::default(),
            weekly: None,
            weekly_week: None,
            weekly_written: None,
            weekly_show_facts: false,
            weekly_home: None,
            notice: None,
            notice_watch: None,
            notice_serial: 0,
            save_task: None,
            hidden: None,
            tree: None,
            title_input,
            focus,
            watcher,
            _watch_task: watch_task,
            canvas: None,
            expanded: Default::default(),
            tree_cursor: None,
            tree_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            read_zoom: 1.0,
            preview_state,
            find: None,
            preview_body: Default::default(),
            outline_panel: Default::default(),
            scroll_tip: Default::default(),
            view_memory: Default::default(),
            tree_reveal: Default::default(),
            tree_focus: cx.focus_handle(),
            renaming: None,
            folder_input,
            trasher: file_ops::system_trash(),
            config: Default::default(),
            config_path: None,
            watching: watch,
            palette: None,
            okf: okf_view::OkfUi::new(window, cx),
            mcp: mcp_http::McpHttpUi::new(window, cx),
            ai: ai_writer::AiUi::new(window, cx),
            setup: None,
            tour: None,
            about_open: false,
            tour_resume: None,
            sugg: suggestions_view::SuggestUi::new(window, cx),
            insights: insights_view::InsightsUi::new(),
            graph: graph_page::GraphUi::new(graph_cache, window, cx),
            _subscriptions: subscriptions,
        };
        ws.tree = ws
            .vault
            .as_ref()
            .and_then(|v| sorted_tree(v, &ws.files, ws.config.tree_sort));
        if !cfg!(test) {
            ws.config_path = glyphdex_core::config::default_path();
            ws.config = glyphdex_core::config::Config::load();
            ws.completion.set_enabled(ws.config.autocomplete);
            ws.restore_tree();
            ws.restart_mcp_http();
            ws.setup_at_launch();
        }
        ws.sync_completion_index();
        ws.okf_sync_inputs(window, cx);
        ws.load_into_editor(DEMO_NOTE.to_string(), window, cx);
        window.focus(&ws.focus, cx);
        ws.refresh_home();
        ws.refresh_home_insights(cx);
        // Follow the app wide update service (ADR 0017).
        if let Some(svc) = cx
            .try_global::<crate::updates::GlobalUpdates>()
            .map(|g| g.0.clone())
        {
            ws._subscriptions
                .push(cx.observe(&svc, |this, _, cx| this.on_update_changed(cx)));
            ws.show_last_install_result(cx);
        }
        ws
    }

    // ----- note lifecycle -------------------------------------------------

    /// Put `text` in the editor and adopt whatever the editor normalizes it to
    /// as the session baseline, so merely opening never marks a note edited.
    fn load_into_editor(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        // The editor never shows the drawing JSON (the user edits drawings on
        // the canvas); it is put back verbatim when the text is saved.
        self.live = None;
        let (view, hidden) = edit_view::split(&text);
        self.hidden = hidden;
        self.editor
            .update(cx, |e, cx| e.set_value(view, window, cx));
        let normalized = self.editor.read(cx).value().to_string();
        self.session
            .rebase(&edit_view::join(&normalized, self.hidden.as_ref()));
    }

    /// Open the note at `index` in the active tab (its trail grows).
    pub fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel) = self.files.get(index).map(|f| f.rel.clone()) else {
            return;
        };
        self.flush_save(cx);
        self.tabs.visit(&rel);
        self.show_note(index, window, cx);
    }

    /// Remember where the open note's view is, before another one replaces it.
    fn remember_view(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.session.rel.clone() else {
            return;
        };
        if self.view != View::Note {
            return;
        }
        let (live_scroll, caret) = if self.live_editor_enabled() {
            let (s, c) = self.live_editor.read(cx).view_state();
            // `live_editor_enter` takes the caret in whole-note coordinates.
            let delta = self.session.text.len() - edit_view::split(&self.session.text).0.len();
            (s, Some(c + delta))
        } else {
            (px(0.0), None)
        };
        self.view_memory.insert(
            rel,
            NoteView {
                preview: self.preview_scroll.offset(),
                live_scroll,
                caret,
            },
        );
    }

    /// Show the note at `index` in the editor. Tabs are the caller's business.
    fn show_note(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel) = self.files.get(index).map(|f| f.rel.clone()) else {
            return;
        };
        self.flush_save(cx);
        self.remember_view(cx);
        self.viewer = None;
        let text = match self.vault.as_ref().map(|v| v.read(&rel)) {
            Some(Ok(t)) => t,
            Some(Err(e)) => format!("Could not read `{rel}`: {e}"),
            None => return,
        };
        self.reveal_in_tree(&rel);
        self.tree_cursor = Some(rel.clone());
        self.scroll_tree_to(&rel);
        self.persist_tree();
        let title = note_ops::stem(&rel).to_string();
        self.session = Session::open(Some(rel.clone()), text.clone());
        self.title_input
            .update(cx, |s, cx| s.set_value(title, window, cx));
        self.load_into_editor(text, window, cx);
        self.view = View::Note;
        self.notice = None;
        // A note seen before comes back where it was left; a new one starts
        // at its top.
        let seen = self.view_memory.get(&rel).cloned();
        self.preview_scroll
            .set_offset(seen.as_ref().map_or(point(px(0.0), px(0.0)), |v| v.preview));
        self.refresh_note();
        if self.live_enabled() {
            self.live_enter(None, window, cx);
        } else if self.live_editor_enabled() {
            self.live_editor_enter(seen.as_ref().and_then(|v| v.caret), window, cx);
            if let Some(v) = &seen {
                self.live_editor
                    .update(cx, |e, cx| e.restore_view(v.live_scroll, cx));
            }
        }
        cx.notify();
    }

    fn refresh_note(&mut self) {
        self.generation += 1;
        let rel = self.session.rel.clone().unwrap_or_else(|| "demo".into());
        self.note = load_note(&rel, &self.session.text, self.generation);
        self.completion.set_current(self.session.rel.clone());
        self.backlinks = match (&self.index, &self.session.rel) {
            (Some(ix), Some(rel)) => ix.backlinks(rel).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.refresh_okf_badge();
    }

    fn refresh_home(&mut self) {
        self.activity = home::activity_by_day(&self.files);
        if let Some(ix) = &self.index {
            self.tasks = ix.tasks().unwrap_or_default();
        }
        // Generic tasks from the hidden Inbox file sit beside the ones in notes.
        if let Some(v) = &self.vault {
            self.tasks.extend(glyphdex_core::inbox::task_rows(v));
        }
        self.refresh_weekly();
        self.sync_completion_index();
        self.refresh_suggestion_count();
    }

    /// The dex snapshot behind smart completion follows the notes and tags.
    fn sync_completion_index(&mut self) {
        let tags = self
            .index
            .as_ref()
            .and_then(|ix| ix.all_tags().ok())
            .unwrap_or_default();
        let root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        self.completion
            .index
            .borrow_mut()
            .set_dex(root, &self.files, tags);
    }

    fn set_home_filter(&mut self, b: Bucket, cx: &mut Context<Self>) {
        self.home_filter = b;
        self.new_task_due = home_view::Due::default_for(b);
        cx.notify();
    }

    /// Follow a link; `new_tab` (Cmd+click) opens a note in a new tab, or
    /// focuses the tab that already shows it.
    fn follow_link_in(
        &mut self,
        url: &str,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(enc) = url.strip_prefix(links::SCHEME) {
            let target = links::decode(enc);
            match links::resolve_link(&self.files, &target) {
                Some(i) if new_tab => {
                    let rel = self.files[i].rel.clone();
                    self.open_in_new_tab(&rel, window, cx);
                }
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

    /// Root folder of the open vault.
    pub fn vault_root(&self) -> Option<&std::path::Path> {
        self.vault.as_ref().map(Vault::root)
    }

    /// Show Home (as Cmd+Shift+H), saving pending edits first.
    pub fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.refresh_home();
        self.refresh_home_insights(cx);
        self.view = View::Home;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Open the note at vault path `rel` (from a `glyphdex://` link); a
    /// notice when it is not in the vault (any more).
    pub fn open_note(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        if rel == glyphdex_core::inbox::INBOX_REL {
            // The Inbox is not a note: its tasks are on Home.
            self.go_home(window, cx);
        } else if self.files.iter().any(|f| f.rel == rel) {
            self.open_path(rel, window, cx);
        } else {
            self.go_home(window, cx);
            self.notice = Some(format!("No note at {rel}"));
        }
    }

    /// Open a note found by search (palette, sidebar): in a new tab, or the
    /// tab that already shows it. Anything that is not a note goes the usual way.
    pub fn open_found_note(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_found_note_in(rel, false, window, cx);
    }

    /// As [`Self::open_found_note`]; `here` (Cmd+Enter) opens it in the
    /// current tab instead.
    pub fn open_found_note_in(
        &mut self,
        rel: &str,
        here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !here
            && rel != glyphdex_core::inbox::INBOX_REL
            && self.files.iter().any(|f| f.rel == rel)
        {
            self.open_in_new_tab(rel, window, cx);
        } else {
            self.open_note(rel, window, cx);
        }
    }

    fn open_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.files.iter().position(|f| f.rel == path) {
            self.open(i, window, cx);
        }
    }

    // ----- editing and saving ---------------------------------------------

    fn on_editor_change(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.find_recompute(false, cx);
        }
        let full = edit_view::join(text, self.hidden.as_ref());
        let before = self.session.state.clone();
        if self.session.set_text(&full) {
            self.schedule_save(cx);
            // Typing in the live editor changes nothing the workspace draws
            // except the save label, so skip redrawing it on every key.
            if self.session.state != before || !self.live_editor_enabled() {
                cx.notify();
            }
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
            self.dex_dirty = true;
            // Only this note changed: no walk of the whole dex per autosave.
            if let (Some(ix), Some(v), Some(rel)) = (
                self.index.as_mut(),
                self.vault.as_ref(),
                self.session.rel.clone(),
            ) && let Err(e) = ix.sync_note(v, &rel)
            {
                eprintln!("glyphdex: index update failed: {e}");
            }
            if let Some(v) = &self.vault {
                self.files = sorted_files(v);
                self.tree = sorted_tree(v, &self.files, self.config.tree_sort);
            }
            self.refresh_home();
        }
        cx.notify();
    }

    fn toggle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Preview => {
                self.mode = Mode::Edit;
                match self.config.edit_mode {
                    EditMode::Blocks => self.live_enter(None, window, cx),
                    EditMode::Live => self.live_editor_enter(None, window, cx),
                    EditMode::Source => {
                        self.sync_source_editor(window, cx);
                        let handle = self.editor.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                }
            }
            Mode::Edit => {
                self.flush_save(cx);
                self.live = None;
                self.mode = Mode::Preview;
                self.refresh_note();
                // The editor leaves the tree; keep shortcuts live by
                // handing focus back to the workspace root.
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// Expand every folder above `rel` so the open note is visible.
    fn reveal_in_tree(&mut self, rel: &str) {
        let mut acc = String::new();
        let parts: Vec<&str> = rel.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            self.expanded.insert(acc.clone());
        }
    }

    fn toggle_folder(&mut self, rel: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(rel) {
            self.expanded.insert(rel.to_string());
        }
        self.persist_tree();
        cx.notify();
    }

    /// A checkbox was clicked in the preview. `body_offset` is in the rendered
    /// body; map it to the source line (wikilink rewriting never crosses
    /// lines) and toggle that line.
    fn toggle_task_at(
        &mut self,
        body_offset: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = self.note.body_line + task_edit::line_of(&self.note.body, body_offset);
        self.toggle_open_note_task(line, checked, window, cx);
    }

    /// Toggle zero-based `line` of the open note through the editing session,
    /// so the conflict rule applies and the editor stays in sync. Saves now.
    fn toggle_open_note_task(
        &mut self,
        line: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let today = Local::now().date_naive();
        let Some(new_text) = task_edit::toggle_task(&self.session.text, line, checked, today)
        else {
            self.notice = Some("That checkbox is not a task line in the source".into());
            cx.notify();
            return;
        };
        if self.session.set_text(&new_text) {
            let (view, hidden) = edit_view::split(&new_text);
            self.hidden = hidden;
            self.editor
                .update(cx, |e, cx| e.set_value(view, window, cx));
            self.save_now(cx);
            self.notice = match self.session.state {
                SaveState::Saved | SaveState::Unsaved => None,
                ref s => Some(s.label()),
            };
            self.refresh_note();
        }
        cx.notify();
    }

    /// Toggle a task from the Home. `line` is 1-based (index rows). The open
    /// note goes through its session; any other note is read fresh, changed
    /// on that one line, and written atomically right away.
    pub fn toggle_task_in_file(
        &mut self,
        path: &str,
        line: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line0 = line.saturating_sub(1);
        if self.session.rel.as_deref() == Some(path) {
            self.toggle_open_note_task(line0, checked, window, cx);
            self.refresh_home();
            return;
        }
        let Some(vault) = &self.vault else { return };
        let today = Local::now().date_naive();
        let result = vault.read(path).and_then(|text| {
            task_edit::toggle_task(&text, line0, checked, today)
                .ok_or_else(|| std::io::Error::other("the task line moved; reopen Home"))
                .and_then(|new| vault.write_atomic(path, &new))
        });
        match result {
            Ok(()) => {
                self.notice = None;
                if let Some(ix) = self.index.as_mut()
                    && let Err(e) = ix.sync(vault)
                {
                    eprintln!("glyphdex: index sync failed: {e}");
                }
                self.files = sorted_files(vault);
            }
            Err(e) => self.notice = Some(format!("Could not update {path}: {e}")),
        }
        self.refresh_home();
        cx.notify();
    }

    /// Change the text and due date of the task on 1-based `line` of `path`
    /// (a note or the Inbox), keeping its other markers. The open note is
    /// saved first and reloaded after.
    pub fn edit_task_in_file(
        &mut self,
        path: &str,
        line: usize,
        text: &str,
        due: Option<NaiveDate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(vault) = self.vault.clone() else {
            return false;
        };
        let is_open = self.session.rel.as_deref() == Some(path);
        if is_open {
            self.flush_save(cx);
        }
        let result = vault.read(path).map_err(|e| e.to_string()).and_then(|src| {
            let new = task_edit::edit_task(&src, line.saturating_sub(1), text, due)?;
            vault.write_atomic(path, &new).map_err(|e| e.to_string())?;
            Ok(new)
        });
        match result {
            Ok(new) => {
                self.notice = None;
                if is_open {
                    self.session = Session::open(Some(path.to_string()), new.clone());
                    self.load_into_editor(new, window, cx);
                    self.refresh_note();
                }
                if let Some(ix) = self.index.as_mut()
                    && let Err(e) = ix.sync(&vault)
                {
                    eprintln!("glyphdex: index sync failed: {e}");
                }
                self.files = sorted_files(&vault);
                self.refresh_home();
                cx.notify();
                true
            }
            Err(e) => {
                // Inbox tasks have no note to open: name the file instead.
                let e = if path == glyphdex_core::inbox::INBOX_REL {
                    e.replace(
                        "edit it in its note",
                        "edit it in the Inbox file, .glyphdex/inbox.md in your dex folder",
                    )
                } else {
                    e
                };
                self.notice = Some(e);
                cx.notify();
                false
            }
        }
    }

    /// Open the drawing `id` of the open note in the canvas editor.
    pub fn open_canvas(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let drawing = canvas_payload::read_payload(&self.session.text, id)
            .and_then(|v| glyphdex_draw::schema::parse(&v.to_string()).ok());
        let Some(drawing) = drawing else {
            self.notice = Some(format!("Drawing `{id}` could not be loaded"));
            cx.notify();
            return;
        };
        self.flush_save(cx);
        let editor = cx.new(|cx| CanvasEditor::new(drawing, window, cx));
        let canvas_id = id.to_string();
        let sub = cx.subscribe_in(
            &editor,
            window,
            move |this: &mut Workspace, _, event: &CanvasEvent, window, cx| match event {
                CanvasEvent::Changed(json) => this.on_canvas_changed(&canvas_id, json, cx),
                CanvasEvent::Done => this.close_canvas(window, cx),
                CanvasEvent::Discard => this.discard_new_drawing(window, cx),
            },
        );
        editor.update(cx, |e, cx| e.focus(window, cx));
        self.canvas = Some((id.to_string(), editor, sub));
        self.view = View::Canvas;
        self.notice = None;
        cx.notify();
    }

    /// Write the edited drawing into the note's frontmatter and autosave.
    fn on_canvas_changed(&mut self, id: &str, json: &str, cx: &mut Context<Self>) {
        match canvas_payload::replace_payload(&self.session.text, id, json) {
            Some(full) => {
                if self.session.set_text(&full) {
                    // The source editor shows the note without the payload;
                    // its hidden copy must follow, or the next keystroke in
                    // Edit mode would write the old drawing back.
                    let (_, hidden) = edit_view::split(&full);
                    self.hidden = hidden;
                    self.schedule_save(cx);
                }
            }
            None => {
                self.notice =
                    Some("The drawing could not be written back safely; it was not saved".into());
            }
        }
        cx.notify();
    }

    pub fn close_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.canvas = None;
        self.live = None;
        self.view = View::Note;
        self.mode = Mode::Preview;
        self.refresh_note();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ----- new note, rename, move, insert drawing, file watcher --------------

    /// Folder new notes go to: the open note's folder, else the vault root.
    fn new_note_folder(&self) -> String {
        self.session
            .rel
            .as_deref()
            .map_or_else(String::new, |r| note_ops::folder_of(r).to_string())
    }

    /// Create an "Untitled" note next to the open note, open it, and put the
    /// caret in its title so the user names it by typing (Cmd+N).
    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.new_note_folder();
        self.new_note_in(&folder, window, cx);
    }

    /// Create an "Untitled" note in `folder` ("" for the root) and name it
    /// from its title, as [`Self::new_note`].
    pub fn new_note_in(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.notice = Some("Choose your dex in Settings to create notes".into());
            cx.notify();
            return;
        };
        let folder = folder.to_string();
        let existing = self.files.iter().map(|f| f.rel.as_str());
        let rel = match note_ops::new_note_rel(existing, &folder, note_ops::UNTITLED) {
            Ok(rel) => rel,
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
                return;
            }
        };
        if let Err(e) = vault.write_atomic(&rel, "") {
            self.notice = Some(format!("Could not create {rel}: {e}"));
            cx.notify();
            return;
        }
        glyphdex_core::note_order::record_created_now(&vault, &rel);
        self.rescan_vault(&vault);
        self.open_path(&rel, window, cx);
        if self.mode == Mode::Preview {
            self.toggle_mode(window, cx);
        }
        self.focus_title(window, cx);
        cx.notify();
    }

    /// Put the caret in the note title with the name selected (F2).
    pub fn focus_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Note || self.session.rel.is_none() {
            return;
        }
        let h = self.title_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        self.title_input
            .update(cx, |s, cx| s.select_all(window, cx));
    }

    fn reset_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .session
            .rel
            .as_deref()
            .map_or_else(String::new, |r| note_ops::stem(r).to_string());
        self.title_input
            .update(cx, |s, cx| s.set_value(name, window, cx));
    }

    /// The title was confirmed (Enter or focus left it): rename the file.
    pub fn commit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel) = self.session.rel.clone() else {
            return;
        };
        let typed = self.title_input.read(cx).value().to_string();
        if typed.trim() == note_ops::stem(&rel) {
            return;
        }
        let existing = self.files.iter().map(|f| f.rel.as_str());
        match note_ops::rename_rel(existing, &rel, &typed) {
            Ok(new) if new != rel => self.relocate(&rel, &new, window, cx),
            Ok(_) => {}
            Err(e) => {
                self.notice = Some(e);
                self.reset_title(window, cx);
                cx.notify();
            }
        }
    }

    /// Move a note into `folder` ("" for the vault root), from a drag and drop.
    pub fn move_note(
        &mut self,
        rel: &str,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        eprintln!("glyphdex: move {rel:?} -> folder {folder:?}");
        let existing = self.files.iter().map(|f| f.rel.as_str());
        match note_ops::move_rel(existing, rel, folder) {
            Ok(new) if new != rel => self.relocate(rel, &new, window, cx),
            Ok(_) => {}
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
            }
        }
    }

    /// Move a note into the archive, keeping its folder under `Archive`.
    pub fn archive_note(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        if glyphdex_core::archive::is_archived(rel) {
            return;
        }
        self.notice = None;
        self.move_note(
            rel,
            &glyphdex_core::archive::archive_folder(rel),
            window,
            cx,
        );
        if self
            .notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Moved to"))
        {
            self.notice = Some(format!("Archived \u{201c}{}\u{201d}", note_ops::stem(rel)));
        }
    }

    /// Move a note out of the archive, back to the folder it came from.
    pub fn restore_note(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !glyphdex_core::archive::is_archived(rel) {
            return;
        }
        self.notice = None;
        self.move_note(
            rel,
            &glyphdex_core::archive::restore_folder(rel),
            window,
            cx,
        );
        if self
            .notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Moved to"))
        {
            self.notice = Some(format!("Restored \u{201c}{}\u{201d}", note_ops::stem(rel)));
        }
    }

    /// Rename or move `old` to `new` (vault paths) and rewrite every wikilink
    /// that pointed at it, in all notes, including the moved note itself.
    fn relocate(&mut self, old: &str, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        // Pending edits go to disk first so nothing is lost or overwritten.
        self.flush_save(cx);
        let open_has_unsaved = self.session.needs_save();
        let was_open = self.session.rel.as_deref() == Some(old);
        let files_before = self.files.clone();

        let (from, to) = match (vault.resolve(old), vault.resolve(new)) {
            (Ok(a), Ok(b)) => (a, b),
            _ => {
                self.notice = Some(format!("Cannot move {old} to {new}"));
                cx.notify();
                return;
            }
        };
        let case_only = old.to_lowercase() == new.to_lowercase();
        if to.exists() && !case_only {
            self.notice = Some(format!("{new} already exists"));
            cx.notify();
            return;
        }
        let moved = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::rename(&from, &to));
        if let Err(e) = moved {
            self.notice = Some(format!("Could not rename {old}: {e}"));
            cx.notify();
            return;
        }
        if was_open {
            self.session.rel = Some(new.to_string());
        }

        let moves = [(old.to_string(), new.to_string())];
        let (updated, skipped) =
            self.relink_vault(&moves, &files_before, open_has_unsaved, window, cx);

        self.rescan_vault(&vault);
        if was_open {
            self.reveal_in_tree(new);
            self.reset_title(window, cx);
        }
        self.refresh_note();
        let what = if note_ops::folder_of(old) == note_ops::folder_of(new) {
            format!("Renamed to \u{201c}{}\u{201d}", note_ops::stem(new))
        } else {
            let place = note_ops::folder_of(new);
            format!(
                "Moved to {}",
                if place.is_empty() {
                    "the dex root"
                } else {
                    place
                }
            )
        };
        self.notice = Some(moved_message(what, updated, &skipped));
        eprintln!("glyphdex: {}", self.notice.as_deref().unwrap_or(""));
        cx.notify();
    }

    /// Export the open note: pick a destination folder, then [`Self::export_to`].
    pub fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::Note | View::Canvas) || self.session.rel.is_none() {
            self.notice = Some("Open a note to export it".into());
            cx.notify();
            return;
        }
        self.flush_save(cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("Export {}", format.label()).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dest) = paths.into_iter().next()
            {
                this.update(cx, |ws, cx| ws.export_to(&dest, format, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Put the open note on the clipboard as HTML the Confluence editor turns
    /// into native content when pasted, diagrams included as PNG images.
    pub fn copy_for_confluence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::Note | View::Canvas) || self.session.rel.is_none() {
            self.notice = Some("Open a note to copy it".into());
            cx.notify();
            return;
        }
        self.flush_save(cx);
        let built = export::confluence_html(
            &self.session.text,
            note_ops::stem(self.session.rel.as_deref().unwrap_or_default()),
        );
        let (html, warnings) = match built {
            Ok(b) => b,
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
                return;
            }
        };
        let summary = export::copy_summary(&warnings);
        self.notice = Some("Copying for Confluence\u{2026}".into());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let copied = cx
                .background_executor()
                .spawn(async move { export::copy_html(&html) })
                .await;
            this.update(cx, |ws, cx| {
                ws.notice = Some(match copied {
                    Ok(()) => summary,
                    Err(e) => e,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Write the open note, as saved, into a folder inside `dest` and show
    /// it in Finder.
    pub fn export_to(&mut self, dest: &std::path::Path, format: Format, cx: &mut Context<Self>) {
        let Some(rel) = self.session.rel.clone() else {
            return;
        };
        let vault_root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let result = export::export_note(
            &self.session.text,
            note_ops::stem(&rel),
            format,
            dest,
            vault_root.as_deref(),
        );
        self.notice = Some(match result {
            Ok(done) => {
                // The headless test platform has no Finder to reveal in.
                #[cfg(not(test))]
                cx.reveal_path(&done.dir);
                done.summary(format)
            }
            Err(e) => e,
        });
        cx.notify();
    }

    /// Export the whole dex as an OKF bundle: pick a destination folder, then
    /// [`Self::export_okf_to`].
    pub fn export_okf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.is_none() {
            self.notice = Some("Open a dex to export it".into());
            cx.notify();
            return;
        }
        self.flush_save(cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Export OKF bundle".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dest) = paths.into_iter().next()
            {
                this.update(cx, |ws, cx| ws.export_okf_to(&dest, cx)).ok();
            }
        })
        .detach();
    }

    /// Write the dex as an OKF bundle into a folder inside `dest`, on a
    /// background thread, and show it in Finder.
    pub fn export_okf_to(&mut self, dest: &std::path::Path, cx: &mut Context<Self>) {
        let Some(root) = self.vault.as_ref().map(|v| v.root().to_path_buf()) else {
            return;
        };
        let dest = dest.to_path_buf();
        let rules = self.config.okf_type_rules();
        self.notice = Some("Exporting OKF bundle\u{2026}".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let now = chrono::Local::now().fixed_offset();
            let result = cx
                .background_executor()
                .spawn(async move { glyphdex_export::okf::export_okf(&root, &dest, &rules, now) })
                .await;
            this.update(cx, |ws, cx| {
                ws.notice = Some(match result {
                    Ok(report) => {
                        // The headless test platform has no Finder to reveal in.
                        #[cfg(not(test))]
                        cx.reveal_path(&report.dir);
                        export::okf_summary(&report)
                    }
                    Err(e) => e.to_string(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Ask, then remove drawing `id` from the open note.
    pub fn confirm_delete_drawing(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Delete this drawing?",
            Some("It is removed from the note. Undo is not available yet."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |ws, window, cx| ws.delete_drawing(&id, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Remove drawing `id` (payload and `{canvas: id}` line) and save.
    pub fn delete_drawing(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(out) = glyphdex_core::canvas_payload::remove_drawing(&self.session.text, id)
        else {
            self.notice = Some(format!("Could not delete drawing `{id}`"));
            cx.notify();
            return;
        };
        if self.session.set_text(&out) {
            let (view, hidden) = edit_view::split(&out);
            self.hidden = hidden;
            self.editor
                .update(cx, |e, cx| e.set_value(view, window, cx));
            self.save_now(cx);
            self.refresh_note();
        }
        if matches!(&self.canvas, Some((open, _, _)) if open == id) {
            self.canvas = None;
            self.view = View::Note;
        }
        self.notice = Some("Drawing deleted".into());
        cx.notify();
    }

    /// Add an empty drawing to the open note (after the cursor line in Edit
    /// mode, at the end in Preview) and open it in the canvas editor.
    pub fn insert_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Note {
            return;
        }
        let cursor = match (self.mode, self.config.edit_mode) {
            (Mode::Edit, EditMode::Blocks) => self.live_caret_in_view(cx),
            (Mode::Edit, EditMode::Live) => Some(self.live_editor.read(cx).caret()),
            (Mode::Edit, EditMode::Source) => Some(self.editor.read(cx).cursor()),
            _ => None,
        };
        let Some((full, id)) = note_ops::insert_drawing(&self.session.text, cursor) else {
            self.notice =
                Some("Could not add a drawing: the note's frontmatter is not valid YAML".into());
            cx.notify();
            return;
        };
        if self.session.set_text(&full) {
            self.live = None;
            let (view, hidden) = edit_view::split(&full);
            self.hidden = hidden;
            self.editor
                .update(cx, |e, cx| e.set_value(view, window, cx));
            self.save_now(cx);
            self.refresh_note();
        }
        self.open_canvas(&id, window, cx);
        if let Some((_, editor, _)) = &self.canvas {
            editor.update(cx, |e, cx| e.set_discardable(true, cx));
        }
    }

    /// Throw away the drawing being edited: it is removed from the note, and
    /// the view goes back to where the note was.
    fn discard_new_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _, _)) = &self.canvas else {
            return;
        };
        let id = id.clone();
        self.delete_drawing(&id, window, cx);
        self.notice = None;
        self.live = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Files, tree, index and Home after the vault changed on disk.
    /// Refresh what is derived from the whole dex, once things settle: one
    /// pass for a burst of saves or watcher events. Called while rendering.
    fn dex_refresh_check(&mut self, cx: &mut Context<Self>) {
        if !self.dex_dirty {
            return;
        }
        self.dex_dirty = false;
        // Replacing the task restarts the wait: a debounce.
        self.dex_refresh = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEX_REFRESH_DELAY).await;
            this.update(cx, |ws, cx| {
                ws.dex_refresh = None;
                ws.scan_review(cx);
                ws.refresh_home_insights(cx);
                ws.refresh_suggestion_count();
                ws.graph_vault_changed(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn rescan_vault(&mut self, vault: &Vault) {
        self.dex_dirty = true;
        self.completion.index.borrow_mut().invalidate_attachments();
        self.files = sorted_files(vault);
        self.tree = sorted_tree(vault, &self.files, self.config.tree_sort);
        let files = &self.files;
        self.tabs.prune(|p| files.iter().any(|f| f.rel == p));
        if let Some(ix) = self.index.as_mut()
            && let Err(e) = ix.sync(vault)
        {
            eprintln!("glyphdex: index sync failed: {e}");
        }
        self.refresh_home();
    }

    fn poll_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.watcher else { return };
        let events: Vec<VaultEvent> = w.events.try_iter().collect();
        if !events.is_empty() {
            self.handle_vault_events(&events, window, cx);
        }
    }

    /// React to external changes: refresh the vault views, and reload the open
    /// note when it changed on disk, unless the user has unsaved edits (then
    /// keep them; saving is refused anyway since the file is not ours any
    /// more). The app's own saves are recognised and ignored.
    pub fn handle_vault_events(
        &mut self,
        events: &[VaultEvent],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.rescan_vault(&vault);
        self.graph_vault_changed(cx);
        let Some(rel) = self.session.rel.clone() else {
            cx.notify();
            return;
        };
        let touched = events.iter().any(|e| match e {
            VaultEvent::Changed(r) | VaultEvent::Removed(r) => *r == rel,
        });
        if touched {
            match vault.read(&rel) {
                Ok(disk) => {
                    let ours = disk == self.session.text || disk == self.session.disk_text();
                    if !ours {
                        let busy =
                            self.session.state == SaveState::Dirty || self.view == View::Canvas;
                        if busy {
                            self.notice = Some(
                                "This note changed on disk. Your unsaved edits are kept and \
                                 will not overwrite it."
                                    .into(),
                            );
                        } else {
                            self.session = Session::open(Some(rel.clone()), disk.clone());
                            self.load_into_editor(disk, window, cx);
                            self.refresh_note();
                            self.notice = Some("Reloaded: the note changed on disk".into());
                        }
                    }
                }
                Err(_) => {
                    self.notice = Some("This note was deleted or moved on disk".into());
                }
            }
        }
        cx.notify();
    }

    /// Empty the sidebar search box; the folder tree shows again.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.run_search(String::new(), cx);
    }

    /// Open a sidebar search result, then reset the search so the tree
    /// shows where the note is.
    fn open_search_hit(
        &mut self,
        path: &str,
        here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_found_note_in(path, here, window, cx);
        self.clear_search(window, cx);
    }

    /// Up / Down in the search box: move the highlighted result.
    fn move_search_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.results.len() as isize;
        if n == 0 {
            return;
        }
        self.search_sel = (self.search_sel as isize + by).rem_euclid(n) as usize;
        self.search_scroll.scroll_to_item(self.search_sel);
        cx.notify();
    }

    fn run_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.results = match (&self.index, query.trim().is_empty()) {
            (Some(ix), false) => ix.search(&query, 40).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.query = query;
        self.search_sel = 0;
        cx.notify();
    }

    // ----- rendering --------------------------------------------------------

    /// Visible tree rows (depth, node) in display order, honouring `expanded`.
    fn tree_rows(&self) -> Vec<(usize, &TreeNode)> {
        fn walk<'a>(
            n: &'a TreeNode,
            depth: usize,
            expanded: &std::collections::HashSet<String>,
            out: &mut Vec<(usize, &'a TreeNode)>,
        ) {
            for c in &n.children {
                out.push((depth, c));
                if c.kind == TreeKind::Dir && expanded.contains(&c.rel) {
                    walk(c, depth + 1, expanded, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(root) = &self.tree {
            walk(root, 0, &self.expanded, &mut out);
        }
        // The archive is its own tree below the notes, closed until opened.
        if let Some(at) = out
            .iter()
            .position(|(d, n)| *d == 0 && n.rel == glyphdex_core::archive::ARCHIVE_DIR)
        {
            let end = out[at + 1..]
                .iter()
                .position(|(d, _)| *d == 0)
                .map_or(out.len(), |i| at + 1 + i);
            let archive: Vec<_> = out.drain(at..end).collect();
            out.extend(archive);
        }
        out
    }

    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ws = cx.entity();
        let accent = theme.accent;
        let mut list = div()
            .id("search-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.search_scroll);

        if self.query.trim().is_empty() {
            // The folder tree: see `tree_view`.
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
                let picked = i == self.search_sel;
                list = list.child(
                    div()
                        .id(("hit", i))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .when(picked, |d| d.bg(theme.accent))
                        .hover(|d| d.bg(theme.accent))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            this.open_search_hit(&path, ev.modifiers().platform, window, cx)
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_sm()
                                .child(h.title.clone())
                                .when(glyphdex_core::archive::is_archived(&h.path), |d| {
                                    d.child(
                                        Icon::new(IconName::Archive)
                                            .size_3p5()
                                            .text_color(theme.muted_foreground),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("Archived"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(h.snippet.clone()),
                        ),
                );
            }
        }

        let root_menu = file_ops::row_menu(ws.clone(), String::new(), Entry::Folder);
        // Folders: where am I, and fold everything away.
        let tools = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .id("vault-root")
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .text_xs()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme.muted_foreground)
                    // Drop a note here to move it to the dex root.
                    .drag_over::<DraggedNote>(move |st, _, _, _| st.bg(accent))
                    .on_drop(cx.listener(|this, d: &DraggedNote, window, cx| {
                        this.move_note(&d.rel, "", window, cx);
                    }))
                    .child(match &self.vault {
                        Some(v) => format!(
                            "{} \u{b7} {} notes",
                            v.root().file_name().map_or_else(
                                || "Dex".to_string(),
                                |n| n.to_string_lossy().into_owned()
                            ),
                            self.files.len()
                        ),
                        None => "demo note (no dex: choose one in Settings)".to_string(),
                    })
                    .context_menu(root_menu),
            )
            .child(
                div()
                    .flex()
                    .gap_0p5()
                    .child(
                        Button::new("reveal-note")
                            .icon(Icon::new(IconName::LocateFixed))
                            .tooltip("Show the open note in the tree")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.reveal_active(cx))),
                    )
                    .child(self.render_sort_button(cx))
                    .child(
                        Button::new("collapse-all")
                            .icon(Icon::new(IconName::ListCollapse))
                            .tooltip("Collapse all folders")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                    ),
            );
        let ring = self.tour_target() == Some(Target::Sidebar);
        div()
            .w(px(300.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .when(ring, |d| d.border_2().border_color(theme.primary))
            .border_r_1()
            .border_color(theme.sidebar_border)
            .bg(chrome_gradient(&theme))
            .text_color(theme.sidebar_foreground)
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .rounded_md()
                            .border_2()
                            .border_color(if self.tour_target() == Some(Target::Search) {
                                theme.primary
                            } else {
                                theme.primary.opacity(0.0)
                            })
                            // Esc empties the box and brings the folder tree back.
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                if this.query.is_empty() {
                                    return;
                                }
                                match ev.keystroke.key.as_str() {
                                    "escape" => this.clear_search(window, cx),
                                    "down" => this.move_search_selection(1, cx),
                                    "up" => this.move_search_selection(-1, cx),
                                    _ => return,
                                }
                                cx.stop_propagation();
                            }))
                            .child(Input::new(&self.search).cleanable(true)),
                    )
                    .child(
                        Button::new("new-note")
                            .icon(Icon::new(IconName::FilePlus))
                            .tooltip("New note (Cmd+N)")
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx))),
                    )
                    .child(
                        Button::new("new-folder")
                            .icon(Icon::new(IconName::FolderPlus))
                            .tooltip("New folder (Cmd+Shift+N)")
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                let parent = this.new_note_folder();
                                this.new_folder(&parent, window, cx)
                            })),
                    ),
            )
            .child(tools)
            .child(if self.query.trim().is_empty() {
                self.render_tree(window, cx).into_any_element()
            } else {
                list.into_any_element()
            })
    }

    /// The note title, editable in place: confirm with Enter, Esc reverts.
    fn render_title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = div().px_8().pt_6().pb_1();
        if self.session.rel.is_none() {
            return row
                .child(
                    div()
                        .text_3xl()
                        .font_weight(FontWeight::BOLD)
                        .child(self.note.title.clone()),
                )
                .into_any_element();
        }
        row.on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                this.reset_title(window, cx);
                window.focus(&this.focus, cx);
                cx.stop_propagation();
            }
        }))
        .child(
            // Input's default single-line box is 20px of line height inside a
            // fixed field height: right for 14px text, clips a 30px title.
            Input::new(&self.title_input)
                .appearance(false)
                .text_3xl()
                .font_weight(FontWeight::BOLD)
                .line_height(relative(1.3))
                .h(px(44.0))
                .px_0()
                .py_0(),
        )
        .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // The tour outlines the element a step is about.
        let ring = |t: Target| {
            div()
                .rounded_md()
                .border_2()
                .border_color(if self.tour_target() == Some(t) {
                    theme.primary
                } else {
                    theme.primary.opacity(0.0)
                })
        };
        let title = match self.view {
            View::Home => "Home".to_string(),
            View::Settings => "Settings".to_string(),
            View::Setup => "Setup".to_string(),
            View::Review => "Needs review".to_string(),
            View::Suggestions => "Suggestions".to_string(),
            View::Insights => "Insights".to_string(),
            View::Weekly => "Weekly update".to_string(),
            View::Graph => "Graph".to_string(),
            View::Note | View::Canvas => String::new(),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        Button::new("toggle-sidebar")
                            .icon(Icon::new(if self.sidebar_open {
                                IconName::PanelLeftClose
                            } else {
                                IconName::PanelLeftOpen
                            }))
                            .tooltip(if self.sidebar_open {
                                "Hide the sidebar (Cmd+\\)"
                            } else {
                                "Show the sidebar (Cmd+\\)"
                            })
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_open = !this.sidebar_open;
                                cx.notify();
                            })),
                    )
                    .child(match self.render_breadcrumb(cx) {
                        Some(crumbs) => crumbs,
                        None => div()
                            .text_sm()
                            .child(
                                if self.session.rel.is_none()
                                    && matches!(self.view, View::Note | View::Canvas)
                                {
                                    "Demo note".to_string()
                                } else {
                                    title
                                },
                            )
                            .into_any_element(),
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.view == View::Note, |d| {
                        d.children(self.render_archived_banner(cx))
                    })
                    .when(self.view == View::Note, |d| {
                        let ws = cx.entity();
                        d.child(
                            Button::new("export")
                                .icon(Icon::new(IconName::FileOutput))
                                .label("Export")
                                .tooltip("Export a copy outside the dex (Cmd+Shift+E: markdown)")
                                .ghost()
                                .dropdown_menu(move |menu, _, _| {
                                    let item = |format: Format| {
                                        let ws = ws.clone();
                                        PopupMenuItem::new(format!("{}\u{2026}", format.label()))
                                            .on_click(move |_, window, cx| {
                                                ws.update(cx, |w, cx| w.export(format, window, cx))
                                            })
                                    };
                                    menu.item(item(Format::Markdown))
                                        .item(item(Format::Confluence))
                                        .item({
                                            let ws = ws.clone();
                                            PopupMenuItem::new("Copy for Confluence").on_click(
                                                move |_, window, cx| {
                                                    ws.update(cx, |w, cx| {
                                                        w.copy_for_confluence(window, cx)
                                                    })
                                                },
                                            )
                                        })
                                }),
                        )
                        .child(
                            ring(Target::InsertDrawing).child(
                                Button::new("insert-drawing")
                                    .icon(Icon::new(IconName::ImagePlus))
                                    .label("Drawing")
                                    .tooltip("Insert a drawing (Cmd+Shift+D)")
                                    .ghost()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.insert_drawing(window, cx);
                                    })),
                            ),
                        )
                        .when(self.mode == Mode::Edit, |d| {
                            let mode = self.config.edit_mode;
                            let flavour = |id: &'static str,
                                           label: &'static str,
                                           on: bool,
                                           m: EditMode| {
                                let b = Button::new(id).label(label).small().on_click(cx.listener(
                                    move |this, _, window, cx| this.set_edit_mode(m, window, cx),
                                ));
                                if on { b.primary() } else { b.ghost() }
                            };
                            d.child(
                                ring(Target::ModeSwitch)
                                    .flex()
                                    .gap_1()
                                    .child(flavour(
                                        "edit-source",
                                        "Markdown",
                                        mode == EditMode::Source,
                                        EditMode::Source,
                                    ))
                                    .child(flavour(
                                        "edit-live",
                                        "Edit",
                                        mode == EditMode::Live,
                                        EditMode::Live,
                                    ))
                                    .when(mode == EditMode::Blocks, |d| {
                                        d.child(flavour(
                                            "edit-blocks",
                                            "Blocks",
                                            true,
                                            EditMode::Blocks,
                                        ))
                                    }),
                            )
                        })
                        .child(
                            ring(Target::ModeToggle).child(
                                Button::new("toggle-mode")
                                    .label(if self.mode == Mode::Edit {
                                        "Read"
                                    } else {
                                        "Edit"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_mode(window, cx);
                                    })),
                            ),
                        )
                    }),
            )
    }

    /// The markdown extensions of the rendered note: drawings with their
    /// Edit / Delete buttons.
    fn markdown_extensions(&self, cx: &mut Context<Self>) -> MarkdownExtensions {
        let this = cx.entity();
        let opener = this.clone();
        MarkdownExtensions::default()
            .plugin(
                CanvasPlugin::new(self.note.scenes.clone())
                    .on_open(std::sync::Arc::new(
                        move |id: &str, window: &mut Window, cx: &mut App| {
                            let id = id.to_string();
                            opener.update(cx, |ws, cx| ws.open_canvas(&id, window, cx));
                        },
                    ))
                    .on_zoom(std::sync::Arc::new({
                        let ws = this.clone();
                        move |id: &str, window: &mut Window, cx: &mut App| {
                            let id = id.to_string();
                            ws.update(cx, |ws, cx| ws.open_drawing_viewer(&id, window, cx));
                        }
                    }))
                    .on_delete(std::sync::Arc::new({
                        let ws = this.clone();
                        move |id: &str, window: &mut Window, cx: &mut App| {
                            let id = id.to_string();
                            ws.update(cx, |ws, cx| ws.confirm_delete_drawing(id, window, cx));
                        }
                    })),
            )
            .parser_revision(self.note.generation + 1)
    }

    /// Focus the note body in whichever editing flavour is on.
    pub(super) fn focus_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live_enabled() {
            if self.live.is_none() {
                self.live_enter(None, window, cx);
            }
            let h = self.live_state.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        } else if self.live_editor_enabled() {
            let h = self.live_editor.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        } else {
            let h = self.editor.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        }
    }

    fn render_preview(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let n = &self.note;
        let this = cx.entity();
        let extensions = self.markdown_extensions(cx);
        // One view per note, kept across edits: a new id would remount the
        // view, drop its laid-out height for a frame and so reset the scroll.
        // The parser revision (in the extensions) re-parses on every change.
        self.preview_state
            .update(cx, |s, cx| s.set_text(&n.body, cx));
        let scroll = self.preview_scroll.clone();
        let view = TextView::new(&self.preview_state)
            .markdown_extensions(extensions)
            // The find bar reveals a match: scroll the note to it.
            .on_reveal(move |b, window, _| {
                let vp = scroll.bounds();
                if b.top() >= vp.top() + px(24.0) && b.bottom() <= vp.bottom() - px(24.0) {
                    return;
                }
                let want = vp.top() + vp.size.height * 0.4;
                let mut off = scroll.offset();
                off.y = (off.y + want - b.top()).clamp(-scroll.max_offset().y, px(0.0));
                scroll.set_offset(off);
                window.refresh();
            })
            .selectable(true)
            .on_link_click({
                let this = this.clone();
                move |url, event, window, cx| {
                    let url = url.to_string();
                    let new_tab = event.modifiers().platform;
                    this.update(cx, |ws, cx| ws.follow_link_in(&url, new_tab, window, cx));
                }
            })
            .on_task_toggle(move |event, window, cx| {
                let (start, checked) = (event.marker_range().start, event.checked());
                this.update(cx, |ws, cx| ws.toggle_task_at(start, checked, window, cx));
            });

        let measured = self.preview_body.clone();
        let mut col = div().max_w(px(crate::canvas_plugin::READING_WIDTH)).child(
            div()
                .relative()
                .text_size(theme.font_size * self.read_zoom)
                .child(view)
                .child(
                    // `inset_0`: an absolute child without an offset sits where
                    // it would in the flow, i.e. below the view, not over it.
                    canvas(move |b, _, _| measured.set(b), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                ),
        );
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
        if let Some(local) = self.render_local_graph(cx) {
            col = col.child(local);
        }
        // The scroll area and, over it, an overlay scrollbar bound to the same
        // handle that remembers the position per tab. Hidden until the note
        // scrolls or the pointer reaches it.
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("preview")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.preview_scroll)
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        this.read_zoom = (this.read_zoom * (1.0 + ev.delta)).clamp(0.6, 3.0);
                        cx.notify();
                    }))
                    .p_8()
                    .child(col),
            )
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.preview_scroll)
                        .id("preview-scrollbar")
                        .mode(ScrollbarMode::Hover)
                        .viewport_from_layout(),
                ),
            )
            .children(self.render_section_tip(window, cx))
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::input::Enter;
        div()
            .flex_1()
            .min_h_0()
            .p_4()
            // The completion menu of the component leaves Enter marked as
            // not handled, so the key would also insert a line break after
            // accepting. Route Enter to the open menu here and stop it.
            .capture_action(cx.listener(|this, a: &Enter, window, cx| {
                if Enter::is_primary(a) && this.editor.read(cx).completion_menu_state().open {
                    let a = a.clone();
                    let taken = this
                        .editor
                        .update(cx, |e, cx| e.route_overlay_action(Box::new(a), window, cx));
                    if taken {
                        cx.stop_propagation();
                    }
                }
            }))
            .child(Editor::new(&self.editor).bordered(false).h(relative(1.0)))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.live_check(cx);
        self.live_editor_check(cx);
        self.graph_check(cx);
        self.notice_check(cx);
        self.dex_refresh_check(cx);
        self.graph_fit_first(window);
        self.find_check(cx);
        let theme = cx.theme().clone();
        let palette = self.render_palette(cx);
        let body = match (self.view, self.mode) {
            (View::Home, _) => self.render_home(cx).into_any_element(),
            (View::Settings, _) => self.render_settings(cx).into_any_element(),
            (View::Setup, _) => self.render_setup(cx).into_any_element(),
            (View::Review, _) => self.render_review(cx).into_any_element(),
            (View::Suggestions, _) => self.render_suggestions(cx).into_any_element(),
            (View::Insights, _) => self.render_insights(cx).into_any_element(),
            (View::Weekly, _) => self.render_weekly_page(cx).into_any_element(),
            (View::Graph, _) => self.render_graph_page(cx).into_any_element(),
            (View::Note, Mode::Preview) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.render_title(cx))
                        .child(self.render_preview(window, cx))
                        .children(self.render_find(cx)),
                )
                .children(self.render_outline(window, cx))
                .into_any_element(),
            (View::Note, Mode::Edit) if self.config.edit_mode == EditMode::Blocks => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.render_title(cx))
                .child(self.render_live(cx))
                .into_any_element(),
            (View::Note, Mode::Edit) if self.config.edit_mode == EditMode::Live => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.render_title(cx))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .child(self.live_editor.clone())
                                .children(self.render_selection_bar())
                                .children(self.render_section_tip(window, cx)),
                        )
                        .children(self.render_find(cx)),
                )
                .children(self.render_outline(window, cx))
                .into_any_element(),
            (View::Note, Mode::Edit) => div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.render_title(cx))
                .child(self.render_editor(cx))
                .children(self.render_find(cx))
                .into_any_element(),
            (View::Canvas, _) => match &self.canvas {
                Some((_, editor, _)) => div()
                    .flex_1()
                    .min_h_0()
                    .child(editor.clone())
                    .into_any_element(),
                None => self.render_preview(window, cx).into_any_element(),
            },
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .relative()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NewNote, window, cx| this.new_note(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleEditMode, window, cx| {
                if this.view == View::Note {
                    this.toggle_mode(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &InsertDrawing, window, cx| this.insert_drawing(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.sidebar_open = true;
                let h = this.search.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                this.search.update(cx, |s, cx| s.select_all(window, cx));
            }))
            .on_action(cx.listener(|this, _: &GoHome, window, cx| {
                this.go_home(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(false, window, cx)))
            .on_action(
                cx.listener(|this, _: &FindReplace, window, cx| this.open_find(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FindNext, window, cx| this.find_step(1, window, cx)))
            .on_action(cx.listener(|this, _: &FindPrev, window, cx| this.find_step(-1, window, cx)))
            // Cmd+F inside the editor is the input's own Search action, which
            // an input that is not `searchable` passes on: it is ours.
            .on_action(
                cx.listener(|this, _: &gpui_kit::component::input::Search, window, cx| {
                    this.open_find(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_tab(this.tabs.active(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &NavBack, window, cx| this.nav_back(window, cx)))
            .on_action(cx.listener(|this, _: &NavForward, window, cx| this.nav_forward(window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle_tab(-1, window, cx)))
            .on_action(cx.listener(|this, _: &RenameNote, window, cx| this.focus_title(window, cx)))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenDex, window, cx| this.choose_dex(window, cx)))
            .on_action(cx.listener(|this, _: &RunSetup, window, cx| this.start_setup(window, cx)))
            .on_action(cx.listener(|this, _: &TakeTour, window, cx| this.start_tour(window, cx)))
            .on_action(cx.listener(|this, _: &ShowAbout, _, cx| this.open_about(cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.tour.is_none() {
                    return;
                }
                // The arrows are the tour's only while the window itself has
                // the focus, not a text field or the editor.
                let own = this.focus.is_focused(window);
                match ev.keystroke.key.as_str() {
                    "escape" => this.end_tour(window, cx),
                    "right" if own => this.tour_next(window, cx),
                    "left" if own => this.tour_back(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ExportMarkdown, window, cx| {
                this.export(Format::Markdown, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExportConfluence, window, cx| {
                this.export(Format::Confluence, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyForConfluence, window, cx| {
                this.copy_for_confluence(window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewFolder, window, cx| {
                let parent = this.new_note_folder();
                this.new_folder(&parent, window, cx)
            }))
            .bg(theme.background)
            .text_color(theme.foreground)
            .children((self.view != View::Setup).then(|| self.render_nav_rail(cx)))
            .children(
                (self.sidebar_open && self.view != View::Setup)
                    .then(|| self.render_sidebar(window, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(self.render_tab_strip(window, cx))
                    .child(self.render_header(cx))
                    .children(self.render_format_toolbar(window, cx))
                    .child(body)
                    .children(self.render_status_bar(cx)),
            )
            .children(self.render_drawing_viewer(cx))
            .children(self.render_update_dialog(cx))
            .children(self.render_about_dialog(cx))
            .children(palette)
            .children(self.render_tour(cx))
            .children(self.render_toast(cx))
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

    mod find_tests;
    mod graph_view_tests;
    mod insights_view_tests;
    mod move_to_tests;
    mod okf_view_tests;
    mod setup_tests;
    mod suggestions_view_tests;
    mod toolbar_tests;
    mod update_tests;
    mod weekly_view_tests;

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
        setup_with(cx, name, notes, false)
    }

    fn setup_with(
        cx: &mut TestAppContext,
        name: &str,
        notes: &[(&str, &str)],
        watch: bool,
    ) -> Fixture {
        let dir = tempdir(name);
        for (rel, text) in notes {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            fs::write(p, text).expect("seed note");
        }
        let vault = Vault::open(&dir).expect("open vault");
        cx.update(gpui_kit::init);
        cx.update(bind_keys);
        let (window, ws) = cx.update(|cx| {
            let mut ws = None;
            let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let e = cx.new(|cx| Workspace::new(Some(vault), None, watch, window, cx));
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
            ws.follow_link_in("glyphdex-note:b", false, window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("sub/b.md"));
            assert_eq!(ws.backlinks.len(), 1, "a links to b");
            assert_eq!(ws.backlinks[0].source_path, "a.md");
            ws.follow_link_in("glyphdex-note:nowhere", false, window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("sub/b.md"), "stays put");
            assert!(ws.notice.as_deref().unwrap_or("").contains("nowhere"));
        });
    }

    #[gpui_kit::test]
    fn editor_hides_drawing_json_but_saves_it_back(cx: &mut TestAppContext) {
        let note = "---\ntitle: T\ncanvases:\n  d: {\"elements\":[]}\n---\n{canvas: d}\nbody\n";
        let f = setup(cx, "hidejson", &[("n.md", note)]);
        with_ws(cx, &f, |ws, _, _| ws.config.edit_mode = EditMode::Source);
        with_ws(cx, &f, |ws, window, cx| ws.open(0, window, cx));
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, cx| {
            let shown = ws.editor.read(cx).value().to_string();
            assert!(
                !shown.contains("elements"),
                "editor must not show drawing JSON: {shown}"
            );
            assert!(
                shown.contains("title: T") && shown.contains("{canvas: d}"),
                "{shown}"
            );
            assert_eq!(
                ws.session.state,
                SaveState::Clean,
                "hiding the payload is not an edit"
            );
        });
        // Edit the body: go to the end of the document, then type.
        type_text(cx, &f, "");
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "more");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            "---\ntitle: T\ncanvases:\n  d: {\"elements\":[]}\n---\n{canvas: d}\nbody\nmore",
            "the body edit is saved and the drawing payload is kept verbatim in place"
        );
    }

    #[gpui_kit::test]
    fn ticking_a_checkbox_writes_the_done_date_and_unticking_removes_it(cx: &mut TestAppContext) {
        let note =
            "---\ntitle: T\n---\nIntro with [[a link]]\n- [ ] first\n- [ ] second 📅 2026-12-01\n";
        let f = setup(cx, "tick", &[("t.md", note)]);
        let today = Local::now().date_naive();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            // Offset of the second checkbox in the rendered body (frontmatter
            // removed, wikilink rewritten), exactly what the preview reports.
            let body = ws.note.body.to_string();
            let at = body.find("[ ] second").expect("second task in body");
            ws.toggle_task_at(at, true, window, cx);
        });
        cx.run_until_parked();
        let after = fs::read_to_string(f.dir.join("t.md")).unwrap();
        assert_eq!(
            after,
            format!(
                "---\ntitle: T\n---\nIntro with [[a link]]\n- [ ] first\n- [x] second 📅 2026-12-01 ✅ {today}\n"
            ),
            "only the clicked task changed, saved at once"
        );
        with_ws(cx, &f, |ws, window, cx| {
            let body = ws.note.body.to_string();
            let at = body.find("[x] second").expect("ticked task in body");
            ws.toggle_task_at(at, false, window, cx);
            assert!(ws.notice.is_none(), "{:?}", ws.notice);
        });
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(f.dir.join("t.md")).unwrap(), note);
    }

    #[gpui_kit::test]
    fn ticking_a_checkbox_in_the_preview_keeps_its_scroll(cx: &mut TestAppContext) {
        let mut note: String = (0..300).map(|i| format!("Paragraph {i}\n\n")).collect();
        note.push_str("- [ ] the task\n\nend\n");
        let f = setup(cx, "tickscroll", &[("t.md", &note), ("u.md", &note)]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("t.md", window, cx);
            assert_eq!(ws.mode, Mode::Preview);
        });
        for _ in 0..3 {
            draw(cx, &f);
        }
        let handle = with_ws(cx, &f, |ws, _, _| ws.preview_scroll.clone());
        handle.set_offset(point(px(0.0), px(-3000.0)));
        draw(cx, &f);
        let before = handle.offset().y;
        assert!(before < px(-1000.0), "scrolled down: {before:?}");
        with_ws(cx, &f, |ws, window, cx| {
            let at = ws.note.body.find("[ ] the task").expect("task");
            ws.toggle_task_at(at, true, window, cx);
        });
        for _ in 0..4 {
            draw(cx, &f);
        }
        assert!(
            fs::read_to_string(f.dir.join("t.md"))
                .unwrap()
                .contains("- [x] the task"),
            "ticked"
        );
        assert_eq!(handle.offset().y, before, "the preview did not jump");
        // Opening another note starts it at its top.
        with_ws(cx, &f, |ws, window, cx| ws.open_path("u.md", window, cx));
        draw(cx, &f);
        assert_eq!(handle.offset().y, px(0.0), "a new note starts at the top");
    }

    /// Note names of tree folder `rel` ("" for the root), in shown order.
    fn tree_notes(ws: &Workspace, rel: &str) -> Vec<String> {
        ws.shown_notes(rel)
    }

    #[gpui_kit::test]
    fn the_tree_sorts_by_name_date_or_hand(cx: &mut TestAppContext) {
        use glyphdex_core::note_order::{Created, Order, TreeSort};
        let f = setup(
            cx,
            "treesort",
            &[
                ("b.md", ""),
                ("a.md", ""),
                ("c.md", ""),
                ("F/x.md", ""),
                ("F/y.md", ""),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            let v = ws.vault.clone().unwrap();
            let mut c = Created::default();
            c.set("c.md", 100);
            c.set("a.md", 200);
            c.set("b.md", 300);
            c.save(&v).unwrap();
            assert_eq!(tree_notes(ws, ""), ["a.md", "b.md", "c.md"], "by name");
            ws.set_tree_sort(TreeSort::Created, cx);
            assert_eq!(tree_notes(ws, ""), ["c.md", "a.md", "b.md"], "oldest first");

            // By hand: dragging starts from what is shown, nothing else moves.
            ws.set_tree_sort(TreeSort::Manual, cx);
            ws.drop_note_before("b.md", "a.md", window, cx);
            assert_eq!(tree_notes(ws, ""), ["b.md", "a.md", "c.md"]);
            // A note from another folder moves in, above the target.
            ws.drop_note_before("F/y.md", "a.md", window, cx);
            assert!(f.dir.join("y.md").exists());
            assert_eq!(tree_notes(ws, ""), ["b.md", "y.md", "a.md", "c.md"]);
            assert_eq!(tree_notes(ws, "F"), ["x.md"]);
            // A rename keeps the place, and the date.
            ws.relocate("y.md", "why.md", window, cx);
            assert_eq!(tree_notes(ws, ""), ["b.md", "why.md", "a.md", "c.md"]);
            ws.relocate("a.md", "F/a.md", window, cx);
            assert_eq!(Created::load(&v).get("F/a.md"), Some(200));
            assert_eq!(Order::load(&v).folder(""), ["b.md", "why.md", "c.md"]);
            // Back to names: the hand-made order is kept for later.
            ws.set_tree_sort(TreeSort::Name, cx);
            assert_eq!(tree_notes(ws, ""), ["b.md", "c.md", "why.md"]);
            ws.set_tree_sort(TreeSort::Manual, cx);
            assert_eq!(tree_notes(ws, ""), ["b.md", "why.md", "c.md"]);
        });
    }

    #[gpui_kit::test]
    fn a_new_note_records_its_creation_date(cx: &mut TestAppContext) {
        use glyphdex_core::note_order::{Created, TreeSort};
        let f = setup(cx, "treesort-rec", &[("a.md", ""), ("b.md", "")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_tree_sort(TreeSort::Created, cx);
            let v = ws.vault.clone().unwrap();
            ws.new_note(window, cx);
            assert!(
                Created::load(&v).get("Untitled.md").is_some(),
                "a new note gets its date"
            );
            assert_eq!(
                tree_notes(ws, "").last().map(String::as_str),
                Some("Untitled.md"),
                "the newest note is last"
            );
        });
    }

    #[gpui_kit::test]
    fn the_sidebar_is_a_folder_tree(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "tree",
            &[
                ("top.md", "x\n"),
                ("Area/one.md", "x\n"),
                ("Area/Sub/two.md", "x\n"),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            let names = |ws: &Workspace| -> Vec<String> {
                ws.tree_rows()
                    .iter()
                    .map(|(d, n)| format!("{d}:{}", n.name))
                    .collect()
            };
            assert_eq!(
                names(ws),
                ["0:Area", "0:top.md"],
                "folders start collapsed, first"
            );
            ws.toggle_folder("Area", cx);
            assert_eq!(names(ws), ["0:Area", "1:Sub", "1:one.md", "0:top.md"]);
            ws.toggle_folder("Area", cx);
            assert_eq!(names(ws), ["0:Area", "0:top.md"]);
            ws.open_path("Area/Sub/two.md", window, cx);
            assert_eq!(
                names(ws),
                ["0:Area", "1:Sub", "2:two.md", "1:one.md", "0:top.md"],
                "opening a note reveals its folders"
            );
        });
    }

    #[gpui_kit::test]
    fn home_checkboxes_update_any_note_and_the_home(cx: &mut TestAppContext) {
        let today = Local::now().date_naive();
        let f = setup(
            cx,
            "hometick",
            &[
                ("open.md", "- [ ] open note task\n"),
                (
                    "Area/other.md",
                    "# Other\n\n> [!todo]\n> - [ ] callout task 📅 2020-01-01\n",
                ),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("open.md", window, cx);
            ws.view = View::Home;
            ws.refresh_home();
            let c = crate::agenda::counts(&ws.tasks, today, FIRST_DAY);
            assert_eq!((c[0], c[4]), (1, 1), "one overdue, one without date");

            // A note that is NOT open: read fresh, one line changed, written.
            ws.toggle_task_in_file("Area/other.md", 4, true, window, cx);
            assert!(ws.notice.is_none(), "{:?}", ws.notice);
            // The open note: goes through its session.
            ws.toggle_task_in_file("open.md", 1, true, window, cx);
            assert_eq!(ws.session.state, SaveState::Saved);

            let c = crate::agenda::counts(&ws.tasks, today, FIRST_DAY);
            assert_eq!(
                (c[0], c[4], c[5]),
                (0, 0, 2),
                "both moved to Done, Home refreshed"
            );
        });
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.dir.join("Area/other.md")).unwrap(),
            format!("# Other\n\n> [!todo]\n> - [x] callout task 📅 2020-01-01 ✅ {today}\n")
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("open.md")).unwrap(),
            format!("- [x] open note task ✅ {today}\n")
        );
        // And back.
        with_ws(cx, &f, |ws, window, cx| {
            ws.toggle_task_in_file("Area/other.md", 4, false, window, cx);
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("Area/other.md")).unwrap(),
            "# Other\n\n> [!todo]\n> - [ ] callout task 📅 2020-01-01\n"
        );
    }

    #[gpui_kit::test]
    fn home_filters_switch_and_render(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "filters",
            &[("a.md", "- [ ] x\n- [ ] y 📅 2020-01-01\n")],
        );
        with_ws(cx, &f, |ws, _, cx| {
            assert_eq!(ws.view, View::Home);
            for b in crate::agenda::Bucket::ALL {
                ws.set_home_filter(b, cx);
                assert_eq!(ws.home_filter, b);
            }
        });
        // Render the Home once per filter: must not panic.
        cx.run_until_parked();
    }

    const DRAWING_NOTE: &str = "---\ntitle: D\ncanvases:\n  d: {\"type\":\"excalidraw\",\"elements\":[{\"id\":\"b\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":100,\"height\":50,\"angle\":0,\"isDeleted\":false,\"backgroundColor\":\"#a5d8ff\",\"strokeColor\":\"#1e1e1e\"}],\"appState\":{}}\n---\n{canvas: d}\n\nprose\n";

    fn box_x(text: &str) -> f64 {
        let v = crate::canvas_payload::read_payload(text, "d").expect("payload");
        v["elements"][0]["x"].as_f64().expect("x")
    }

    /// A note with one drawing 2000 units wide.
    const WIDE_DRAWING_NOTE: &str = "---\ntitle: W\ncanvases:\n  d: {\"type\":\"excalidraw\",\"elements\":[{\"id\":\"b\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":2000,\"height\":400,\"angle\":0,\"isDeleted\":false,\"backgroundColor\":\"#a5d8ff\",\"strokeColor\":\"#1e1e1e\"}],\"appState\":{}}\n---\n{canvas: d}\n\nprose\n";

    #[gpui_kit::test]
    fn a_wide_drawing_fits_a_narrow_window_in_the_preview(cx: &mut TestAppContext) {
        let dir = tempdir("narrow");
        fs::write(dir.join("w.md"), WIDE_DRAWING_NOTE).unwrap();
        let vault = Vault::open(&dir).expect("open vault");
        cx.update(gpui_kit::init);
        cx.update(bind_keys);
        let (window, ws) = cx.update(|cx| {
            let mut ws = None;
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(900.0), px(700.0)),
                ))),
                ..Default::default()
            };
            let w = gpui_kit::open_window(opts, cx, |window, cx| {
                let e = cx.new(|cx| Workspace::new(Some(vault), None, false, window, cx));
                ws = Some(e.clone());
                e
            })
            .expect("open test window");
            (w.0, ws.expect("workspace built"))
        });
        let f = Fixture { dir, window, ws };
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            assert_eq!(ws.mode, Mode::Preview);
        });
        for _ in 0..3 {
            draw(cx, &f);
        }
        let mut v = VisualTestContext::from_window(f.window, cx);
        let d = v.debug_bounds("canvas-d").expect("the drawing is drawn");
        assert!(
            d.right() <= px(900.0),
            "the drawing stays inside the window: {d:?}"
        );
        assert!(d.size.width > px(100.0), "and is still drawn: {d:?}");
        let (w, h) = (f32::from(d.size.width), f32::from(d.size.height));
        assert!((h - w / 5.0).abs() < 2.0, "no blank band below it: {d:?}");
    }

    #[gpui_kit::test]
    fn the_zoom_view_zooms_fits_and_closes(cx: &mut TestAppContext) {
        let f = setup(cx, "viewer", &[("n.md", DRAWING_NOTE)]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.open_drawing_viewer("d", window, cx);
            assert!(ws.viewer.is_some());
        });
        draw(cx, &f);
        let fit = with_ws(cx, &f, |ws, _, _| ws.viewer.as_ref().unwrap().zoom()).expect("laid out");
        cx.simulate_keystrokes(f.window, "=");
        draw(cx, &f);
        let z = with_ws(cx, &f, |ws, _, _| ws.viewer.as_ref().unwrap().zoom()).unwrap();
        assert!(z > fit, "zoomed in: {z} > {fit}");
        cx.simulate_keystrokes(f.window, "0");
        draw(cx, &f);
        let z = with_ws(cx, &f, |ws, _, _| ws.viewer.as_ref().unwrap().zoom()).unwrap();
        assert!((z - fit).abs() < 1e-9, "fit again");
        cx.simulate_keystrokes(f.window, "escape");
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.viewer.is_none(), "Esc closed it");
            assert_eq!(ws.view, View::Note);
        });
    }

    #[gpui_kit::test]
    fn the_zoom_button_in_the_live_editor_opens_the_zoom_view(cx: &mut TestAppContext) {
        let f = open_editor(cx, "viewer-live", DRAWING_NOTE);
        let ed = with_ws(cx, &f, |ws, _, _| ws.live_editor.clone());
        cx.update(|cx| ed.update(cx, |_, cx| cx.emit(LiveEvent::ZoomDrawing("d".into()))));
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.viewer.as_ref().map(|v| v.id.as_str()), Some("d"))
        });
    }

    #[gpui_kit::test]
    fn canvas_edits_are_written_into_the_note(cx: &mut TestAppContext) {
        let f = setup(cx, "canvas", &[("n.md", DRAWING_NOTE)]);
        with_ws(cx, &f, |ws, _, _| ws.config.edit_mode = EditMode::Source);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.open_canvas("d", window, cx);
            assert_eq!(ws.view, View::Canvas);
            let (_, editor) = ws.canvas.as_ref().expect("canvas open").clone_parts();
            editor.update(cx, |e, cx| {
                e.ctl.cam = crate::canvas_tool::Camera::default();
                let o = e.ctl.pointer_down([10.0, 10.0], false, 1);
                e.apply(o, window, cx);
                let o = e.ctl.pointer_move([50.0, 30.0], false);
                e.apply(o, window, cx);
                let o = e.ctl.pointer_up([50.0, 30.0]);
                e.apply(o, window, cx);
            });
        });
        cx.run_until_parked();
        after_autosave_delay(cx);
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert_eq!(box_x(&saved), 40.0, "the moved box is saved in the payload");
        assert!(
            saved.ends_with("---\n{canvas: d}\n\nprose\n"),
            "prose untouched: {saved}"
        );
        assert!(
            saved.starts_with("---\ntitle: D\ncanvases:\n  d: {"),
            "{saved}"
        );

        // Editing the note text afterwards must keep the NEW drawing.
        with_ws(cx, &f, |ws, window, cx| ws.close_canvas(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "");
        type_text(cx, &f, "");
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "more");
        cx.run_until_parked();
        after_autosave_delay(cx);
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(saved.ends_with("prose\nmore"), "{saved}");
        assert_eq!(box_x(&saved), 40.0, "the text edit kept the edited drawing");
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Note));
    }

    #[gpui_kit::test]
    fn the_canvas_answers_real_mouse_events(cx: &mut TestAppContext) {
        let f = setup(cx, "mouse", &[("n.md", DRAWING_NOTE)]);
        let editor = with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.open_canvas("d", window, cx);
            ws.canvas.as_ref().expect("open").clone_parts().1
        });
        cx.run_until_parked();
        // Let the first paint record the canvas bounds, then fit.
        cx.update_window(f.window, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
        let (b, cam) = cx.update(|cx| {
            let e = editor.read(cx);
            (e.canvas_bounds(), e.ctl.cam)
        });
        assert!(
            f32::from(b.size.width) > 0.0,
            "the canvas was painted and measured"
        );
        // Window position of scene point (s) through the editor camera.
        let at = |s: [f64; 2]| {
            point(
                b.origin.x + px(((s[0] - cam.x) * cam.zoom) as f32),
                b.origin.y + px(((s[1] - cam.y) * cam.zoom) as f32),
            )
        };
        let (from, to) = (at([20.0, 20.0]), at([60.0, 40.0]));
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        after_autosave_delay(cx);
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        let x = box_x(&saved);
        assert!(
            (x - 40.0).abs() < 0.01,
            "dragging with the mouse moved the box by 40: x = {x}"
        );
    }

    fn set_title(cx: &mut TestAppContext, f: &Fixture, title: &str) {
        let title = title.to_string();
        with_ws(cx, f, move |ws, window, cx| {
            ws.title_input
                .update(cx, |s, cx| s.set_value(title, window, cx));
            ws.commit_title(window, cx);
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn new_note_starts_untitled_and_is_named_from_its_title(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "newnote",
            &[("Area/a.md", "a\n"), ("Area/Idea.md", "x\n")],
        );
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Area/a.md", window, cx);
            ws.new_note(window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("Area/Untitled.md"));
            assert_eq!(ws.mode, Mode::Edit);
            assert_eq!(ws.title_input.read(cx).value().as_ref(), "Untitled");
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("Area/Untitled.md")).unwrap(),
            ""
        );

        // A clashing name is refused and the title reverts.
        set_title(cx, &f, "Idea");
        with_ws(cx, &f, |ws, _, cx| {
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("already exists")
            );
            assert_eq!(ws.title_input.read(cx).value().as_ref(), "Untitled");
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("Area/Idea.md")).unwrap(),
            "x\n"
        );

        set_title(cx, &f, "Plans");
        assert!(f.dir.join("Area/Plans.md").exists());
        assert!(!f.dir.join("Area/Untitled.md").exists());
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some("Area/Plans.md"));
            assert!(ws.files.iter().any(|n| n.rel == "Area/Plans.md"));
        });
    }

    #[gpui_kit::test]
    fn renaming_from_the_title_updates_links_everywhere(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "rename",
            &[
                ("Plan.md", "Self link [[Plan#Top]]\n"),
                ("a.md", "see [[Plan]] and [[Plan|the plan]]\n"),
                ("b/c.md", "- [ ] read [[Plan]]\n"),
                ("untouched.md", "no links\n"),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| ws.open_path("Plan.md", window, cx));
        set_title(cx, &f, "Roadmap");
        let read = |p: &str| fs::read_to_string(f.dir.join(p)).unwrap();
        assert!(!f.dir.join("Plan.md").exists());
        assert_eq!(read("Roadmap.md"), "Self link [[Roadmap#Top]]\n");
        assert_eq!(read("a.md"), "see [[Roadmap]] and [[Roadmap|the plan]]\n");
        assert_eq!(read("b/c.md"), "- [ ] read [[Roadmap]]\n");
        assert_eq!(read("untouched.md"), "no links\n");
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some("Roadmap.md"));
            assert_eq!(
                ws.session.text, "Self link [[Roadmap#Top]]\n",
                "open note follows"
            );
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("links updated in 2 notes")
            );
        });
    }

    #[gpui_kit::test]
    fn moving_a_note_keeps_title_links_and_rewrites_path_links(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "move",
            &[
                ("Inbox/Idea.md", "idea\n"),
                ("Projects/p.md", "x\n"),
                ("ref.md", "[[Idea]] and [[Inbox/Idea]]\n"),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            ws.move_note("Inbox/Idea.md", "Projects", window, cx)
        });
        assert!(f.dir.join("Projects/Idea.md").exists());
        assert!(!f.dir.join("Inbox/Idea.md").exists());
        assert_eq!(
            fs::read_to_string(f.dir.join("ref.md")).unwrap(),
            "[[Idea]] and [[Projects/Idea]]\n"
        );
        // To the vault root, and a clash is refused.
        with_ws(cx, &f, |ws, window, cx| {
            ws.move_note("Projects/Idea.md", "", window, cx);
            assert!(ws.files.iter().any(|n| n.rel == "Idea.md"));
        });
        fs::write(f.dir.join("Projects/Idea.md"), "other\n").unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.rescan_vault(&ws.vault.clone().unwrap());
            ws.move_note("Idea.md", "Projects", window, cx);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("already has a note")
            );
        });
        assert_eq!(fs::read_to_string(f.dir.join("Idea.md")).unwrap(), "idea\n");
    }

    #[gpui_kit::test]
    fn dragging_a_note_onto_a_folder_moves_it(cx: &mut TestAppContext) {
        let f = setup(cx, "dnd", &[("note.md", "n\n"), ("Dest/keep.md", "k\n")]);
        cx.run_until_parked();
        cx.update_window(f.window, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
        // Find the rows' on-screen positions from the rendered tree.
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        let note = vcx.debug_bounds("tree-note.md").map(|b| b.center());
        let dest = vcx.debug_bounds("tree-Dest").map(|b| b.center());
        let (note, dest) = (
            note.expect("note row rendered"),
            dest.expect("Dest row rendered"),
        );
        vcx.simulate_mouse_down(note, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            point(note.x + px(5.0), note.y + px(5.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(dest, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(dest, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(f.dir.join("Dest/note.md").exists(), "dropped into Dest");
    }

    #[gpui_kit::test]
    fn dropping_on_a_note_in_an_open_folder_moves_into_that_folder(cx: &mut TestAppContext) {
        let f = setup(cx, "dnd2", &[("note.md", "n\n"), ("Dest/keep.md", "k\n")]);
        with_ws(cx, &f, |ws, _, cx| {
            ws.expanded.insert("Dest".into());
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(f.window, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        let note = vcx.debug_bounds("tree-note.md").expect("note row").center();
        let keep = vcx
            .debug_bounds("tree-Dest/keep.md")
            .expect("keep row")
            .center();
        vcx.simulate_mouse_down(note, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            point(note.x + px(5.0), note.y + px(5.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(keep, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(keep, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(
            f.dir.join("Dest/note.md").exists(),
            "dropped next to keep.md"
        );
    }

    #[gpui_kit::test]
    fn dragging_a_note_onto_another_reorders_in_manual_mode(cx: &mut TestAppContext) {
        let f = setup(cx, "dnd3", &[("a.md", ""), ("b.md", ""), ("c.md", "")]);
        with_ws(cx, &f, |ws, _, cx| {
            ws.set_tree_sort(glyphdex_core::note_order::TreeSort::Manual, cx)
        });
        cx.run_until_parked();
        cx.update_window(f.window, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        let c = vcx.debug_bounds("tree-c.md").expect("c row").center();
        let a = vcx.debug_bounds("tree-a.md").expect("a row").center();
        vcx.simulate_mouse_down(c, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            point(c.x + px(5.0), c.y - px(5.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(a, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(a, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(tree_notes(ws, ""), ["c.md", "a.md", "b.md"]);
        });
        assert!(
            fs::read_to_string(f.dir.join(".glyphdex/order.json"))
                .unwrap()
                .contains("c.md")
        );
    }

    #[gpui_kit::test]
    fn dragging_in_name_order_switches_to_manual_from_what_is_shown(cx: &mut TestAppContext) {
        use glyphdex_core::note_order::{Order, TreeSort};
        let f = setup(cx, "dnd4", &[("a.md", ""), ("b.md", ""), ("c.md", "")]);
        with_ws(cx, &f, |ws, _, _| {
            // A stale hand-made order from earlier must not leak in.
            let v = ws.vault.clone().unwrap();
            let mut o = Order::default();
            let all: Vec<String> = ["c.md", "b.md", "a.md"].map(String::from).to_vec();
            o.place("", &all, "c.md", None);
            o.save(&v).unwrap();
            assert_eq!(ws.config.tree_sort, TreeSort::Name);
        });
        cx.run_until_parked();
        cx.update_window(f.window, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(f.window, cx);
        let c = vcx.debug_bounds("tree-c.md").expect("c row").center();
        let b = vcx.debug_bounds("tree-b.md").expect("b row").center();
        vcx.simulate_mouse_down(c, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            point(c.x + px(5.0), c.y - px(5.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(b, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(b, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.config.tree_sort, TreeSort::Manual);
            assert_eq!(
                tree_notes(ws, ""),
                ["a.md", "c.md", "b.md"],
                "from the name order shown"
            );
        });
    }

    #[gpui_kit::test]
    fn keyboard_shortcuts(cx: &mut TestAppContext) {
        let f = setup(cx, "keys", &[("a.md", "a\n")]);
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-n");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some("Untitled.md"), "Cmd+N");
            assert_eq!(ws.mode, Mode::Edit);
        });
        // Typing goes into the title; Enter renames and moves to the body.
        cx.simulate_input(f.window, "Shortcuts");
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        assert!(
            f.dir.join("Shortcuts.md").exists(),
            "named by typing the title"
        );
        cx.simulate_keystrokes(f.window, "cmd-e");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.mode, Mode::Preview, "Cmd+E")
        });
        cx.simulate_keystrokes(f.window, "cmd-shift-h");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Home, "Cmd+Shift+H")
        });
        with_ws(cx, &f, |ws, window, cx| ws.open_path("a.md", window, cx));
        cx.simulate_keystrokes(f.window, "cmd-shift-d");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Canvas, "Cmd+Shift+D")
        });
        // Leaving the drawing must not strand focus: shortcuts still fire.
        with_ws(cx, &f, |ws, window, cx| ws.close_canvas(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-shift-h");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Home, "after the canvas")
        });
    }

    /// Route deletes into `<vault>-trash/` so tests never touch the real Trash.
    fn fake_trash(cx: &mut TestAppContext, f: &Fixture) -> PathBuf {
        let bin = f.dir.with_extension("trash");
        fs::create_dir_all(&bin).expect("trash dir");
        let to = bin.clone();
        with_ws(cx, f, move |ws, _, _| {
            ws.trasher = std::rc::Rc::new(move |p: &std::path::Path| {
                let name = p.file_name().expect("name");
                fs::rename(p, to.join(name)).map_err(|e| e.to_string())
            });
        });
        bin
    }

    #[gpui_kit::test]
    fn deleting_the_open_note_trashes_it_and_goes_home(cx: &mut TestAppContext) {
        let f = setup(cx, "delnote", &[("a.md", "a\n"), ("b.md", "see [[a]]\n")]);
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("a.md", window, cx);
            ws.delete_entry("a.md", Entry::Note, window, cx);
            assert_eq!(ws.view, View::Home);
            assert_eq!(ws.session.rel, None, "no note open");
            assert!(ws.files.iter().all(|n| n.rel != "a.md"));
            assert!(ws.notice.as_deref().unwrap_or("").contains("Trash"));
        });
        assert!(!f.dir.join("a.md").exists());
        assert!(bin.join("a.md").exists(), "recoverable");
        // Links to it stay as written (they become unresolved, as in Obsidian).
        assert_eq!(
            fs::read_to_string(f.dir.join("b.md")).unwrap(),
            "see [[a]]\n"
        );
        let _ = fs::remove_dir_all(bin);
    }

    #[gpui_kit::test]
    fn deleting_a_folder_asks_first_and_takes_its_notes(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "deldir",
            &[
                ("Old/a.md", "a\n"),
                ("Old/s/b.md", "b\n"),
                ("keep.md", "k\n"),
            ],
        );
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Old/s/b.md", window, cx);
            ws.confirm_delete("Old".into(), Entry::Folder, window, cx);
        });
        cx.run_until_parked();
        assert!(
            f.dir.join("Old").exists(),
            "nothing happens before the answer"
        );
        cx.simulate_prompt_answer("Move to Trash");
        cx.run_until_parked();
        assert!(!f.dir.join("Old").exists());
        assert!(bin.join("Old/s/b.md").exists());
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Home, "the open note was inside");
            let rels: Vec<&str> = ws.files.iter().map(|n| n.rel.as_str()).collect();
            assert_eq!(rels, ["keep.md"]);
        });
        let _ = fs::remove_dir_all(bin);
    }

    #[gpui_kit::test]
    fn deleting_a_linked_note_asks_what_becomes_of_its_links(cx: &mut TestAppContext) {
        let notes = [
            ("Plan.md", "p\n"),
            ("b.md", "see [[Plan]] and [[Plan|the plan]].\n"),
            ("c.md", "- [ ] read [[Plan]] today\n"),
            ("d.md", "nothing here\n"),
        ];
        // Plain text: the prompt names the notes, the links keep their words.
        let f = setup(cx, "delplain", &notes);
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("b.md", window, cx);
            ws.confirm_delete("Plan.md".into(), Entry::Note, window, cx)
        });
        cx.run_until_parked();
        assert!(f.dir.join("Plan.md").exists(), "nothing before the answer");
        cx.simulate_prompt_answer("Keep as plain text");
        cx.run_until_parked();
        assert!(bin.join("Plan.md").exists());
        assert_eq!(
            fs::read_to_string(f.dir.join("b.md")).unwrap(),
            "see Plan and the plan.\n"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("c.md")).unwrap(),
            "- [ ] read Plan today\n"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("d.md")).unwrap(),
            "nothing here\n"
        );
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(
                ws.session.text, "see Plan and the plan.\n",
                "the open note follows"
            );
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("plain text in 2 notes")
            );
        });
        let _ = fs::remove_dir_all(bin);

        // Remove: the links are taken out of the text.
        let f = setup(cx, "delremove", &notes);
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.confirm_delete("Plan.md".into(), Entry::Note, window, cx)
        });
        cx.run_until_parked();
        cx.simulate_prompt_answer("Remove the links");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.dir.join("b.md")).unwrap(),
            "see and.\n"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("c.md")).unwrap(),
            "- [ ] read today\n"
        );
        let _ = fs::remove_dir_all(bin);

        // Cancel: nothing changes anywhere.
        let f = setup(cx, "delcancel2", &notes);
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.confirm_delete("Plan.md".into(), Entry::Note, window, cx)
        });
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(f.dir.join("Plan.md").exists());
        assert_eq!(
            fs::read_to_string(f.dir.join("b.md")).unwrap(),
            "see [[Plan]] and [[Plan|the plan]].\n"
        );
        let _ = fs::remove_dir_all(bin);
    }

    #[gpui_kit::test]
    fn deleting_a_folder_rewrites_only_links_from_outside_it(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "deldirlinks",
            &[
                ("Old/a.md", "to [[b]]\n"),
                ("Old/b.md", "b\n"),
                ("keep.md", "see [[a]] and [[keep]]\n"),
            ],
        );
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.confirm_delete("Old".into(), Entry::Folder, window, cx)
        });
        cx.run_until_parked();
        cx.simulate_prompt_answer("Keep as plain text");
        cx.run_until_parked();
        assert!(bin.join("Old/a.md").exists());
        assert_eq!(
            fs::read_to_string(bin.join("Old/a.md")).unwrap(),
            "to [[b]]\n",
            "trashed notes untouched"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("keep.md")).unwrap(),
            "see a and [[keep]]\n"
        );
        let _ = fs::remove_dir_all(bin);
    }

    #[gpui_kit::test]
    fn cancelling_the_delete_prompt_keeps_the_note(cx: &mut TestAppContext) {
        let f = setup(cx, "delcancel", &[("a.md", "a\n")]);
        let bin = fake_trash(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.confirm_delete("a.md".into(), Entry::Note, window, cx)
        });
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(f.dir.join("a.md").exists());
        let _ = fs::remove_dir_all(bin);
    }

    #[gpui_kit::test]
    fn a_new_folder_appears_in_the_tree_and_is_named_by_typing(cx: &mut TestAppContext) {
        let f = setup(cx, "newdir", &[("Area/a.md", "a\n")]);
        with_ws(cx, &f, |ws, window, cx| ws.new_folder("Area", window, cx));
        cx.run_until_parked();
        assert!(f.dir.join("Area/New folder").is_dir());
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.renaming.as_deref(), Some("Area/New folder"));
            assert!(
                ws.tree_rows()
                    .iter()
                    .any(|(_, n)| n.rel == "Area/New folder"),
                "visible while empty"
            );
        });
        // The name field has focus with the name selected: typing replaces it.
        cx.simulate_input(f.window, "Projects");
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        assert!(f.dir.join("Area/Projects").is_dir());
        assert!(!f.dir.join("Area/New folder").exists());
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.renaming, None));
    }

    #[gpui_kit::test]
    fn escape_cancels_a_folder_rename(cx: &mut TestAppContext) {
        let f = setup(cx, "dirEsc", &[("Area/a.md", "a\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.start_folder_rename("Area", window, cx)
        });
        cx.run_until_parked();
        cx.simulate_input(f.window, "Nope");
        cx.simulate_keystrokes(f.window, "escape");
        cx.run_until_parked();
        assert!(f.dir.join("Area/a.md").exists());
        assert!(!f.dir.join("Nope").exists());
    }

    #[gpui_kit::test]
    fn renaming_a_folder_moves_its_notes_and_rewrites_path_links(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "dirmv",
            &[
                ("Old/a.md", "[[Old/s/b]]\n"),
                ("Old/s/b.md", "b\n"),
                ("top.md", "[[a]] and [[Old/a|the a]] and [[Old/s/b]]\n"),
            ],
        );
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Old/a.md", window, cx);
            ws.expanded.insert("Old/s".into());
            ws.rename_folder("Old", "New", window, cx);
            assert_eq!(
                ws.session.rel.as_deref(),
                Some("New/a.md"),
                "open note follows"
            );
            assert!(ws.expanded.contains("New/s"), "expansion follows");
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("links updated in 1 note")
            );
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("top.md")).unwrap(),
            "[[a]] and [[New/a|the a]] and [[New/s/b]]\n"
        );
        assert_eq!(
            fs::read_to_string(f.dir.join("New/a.md")).unwrap(),
            "[[New/s/b]]\n"
        );
        assert!(!f.dir.join("Old").exists());
        // A taken name is refused and nothing moves.
        fs::create_dir_all(f.dir.join("Taken")).unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.rename_folder("New", "Taken", window, cx);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("already exists")
            );
        });
        assert!(f.dir.join("New/a.md").exists());
    }

    #[gpui_kit::test]
    fn exporting_an_okf_bundle_writes_outside_the_vault_only(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "export-okf",
            &[("Plan.md", "# Plan\n\nhello [[Plan]]\n")],
        );
        let out = tempdir("export-okf-out");
        with_ws(cx, &f, |ws, _window, cx| ws.export_okf_to(&out, cx));
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _window, _cx| {
            let n = ws.notice.clone().unwrap_or_default();
            assert!(n.starts_with("Exported OKF bundle"), "{n}");
            assert!(n.contains("1 notes") && n.contains("0 violations"), "{n}");
        });
        let bundle = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
        assert!(bundle.to_string_lossy().ends_with(" (okf)"));
        assert!(
            fs::read_to_string(bundle.join("Plan.md"))
                .unwrap()
                .contains("[Plan](/Plan.md)")
        );
        assert!(bundle.join("index.md").exists() && bundle.join("log.md").exists());
        with_ws(cx, &f, |ws, _window, cx| {
            let inside = ws.vault.as_ref().unwrap().root().to_path_buf();
            ws.export_okf_to(&inside, cx);
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _window, _cx| {
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("outside the dex")
            );
        });
        let in_vault: Vec<_> = fs::read_dir(&f.dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            in_vault,
            [std::ffi::OsString::from("Plan.md")],
            "vault untouched"
        );
        let _ = fs::remove_dir_all(out);
    }

    #[gpui_kit::test]
    fn exporting_writes_outside_the_vault_only(cx: &mut TestAppContext) {
        let f = setup(cx, "export", &[("Plan.md", "# Plan\n\nhello\n")]);
        let out = tempdir("export-out");
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Plan.md", window, cx);
            ws.export_to(&out, Format::Markdown, cx);
            assert!(ws.notice.as_deref().unwrap_or("").starts_with("Exported"));
            let inside = ws.vault.as_ref().unwrap().root().to_path_buf();
            ws.export_to(&inside, Format::Markdown, cx);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("outside the dex")
            );
        });
        assert!(out.join("Plan (markdown)/Plan.md").exists());
        let in_vault: Vec<_> = fs::read_dir(&f.dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            in_vault,
            [std::ffi::OsString::from("Plan.md")],
            "vault untouched"
        );
        let _ = fs::remove_dir_all(out);
    }

    #[gpui_kit::test]
    fn choosing_another_dex_reloads_on_its_notes(cx: &mut TestAppContext) {
        let f = setup(cx, "dexA", &[("a.md", "a\n")]);
        let other = tempdir("dexB");
        fs::write(other.join("b.md"), "b\n").unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("a.md", window, cx);
            ws.set_dex(&other, window, cx);
            assert_eq!(ws.view, View::Home);
            let rels: Vec<&str> = ws.files.iter().map(|n| n.rel.as_str()).collect();
            assert_eq!(rels, ["b.md"]);
            assert_eq!(ws.session.rel, None, "the old note is closed");
            assert_eq!(ws.config_path, None, "tests never write the real settings");
            ws.set_dex(std::path::Path::new("/no/such/dex"), window, cx);
            assert!(ws.notice.as_deref().unwrap_or("").contains("Cannot use"));
            assert_eq!(ws.files.len(), 1, "a bad folder changes nothing");
        });
        let _ = fs::remove_dir_all(other);
    }

    #[gpui_kit::test]
    fn without_a_dex_the_app_opens_on_settings(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(bind_keys);
        let (window, ws) = cx.update(|cx| {
            let mut ws = None;
            let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let e = cx.new(|cx| Workspace::new(None, None, false, window, cx));
                ws = Some(e.clone());
                e
            })
            .unwrap();
            (w.0, ws.unwrap())
        });
        cx.update_window(window, |_, _, cx| {
            assert_eq!(ws.read(cx).view, View::Settings);
        })
        .unwrap();
        cx.simulate_keystrokes(window, "cmd-n");
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            assert!(
                ws.read(cx)
                    .notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("Settings")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn cmd_k_finds_a_note_by_fuzzy_title_and_by_text(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "palette",
            &[
                ("Nevio/001 Cockpit.md", "# Cockpit\n\nmicro frontends\n"),
                ("Generic tasks.md", "ask about the zebra rollout\n"),
            ],
        );
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-k");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.palette.is_some(), "Cmd+K opens it")
        });
        cx.simulate_input(f.window, "cokpit");
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.palette.is_none(), "Enter closes it");
            assert_eq!(ws.session.rel.as_deref(), Some("Nevio/001 Cockpit.md"));
        });
        // Text inside a note, picked with the arrow keys.
        cx.simulate_keystrokes(f.window, "cmd-k");
        cx.simulate_input(f.window, "zebra");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            let p = ws.palette.as_ref().unwrap();
            assert!(
                matches!(&p.items[0], crate::palette::Item::Content { rel, .. } if rel == "Generic tasks.md")
            );
        });
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some("Generic tasks.md"))
        });
        // Commands, and Esc.
        cx.simulate_keystrokes(f.window, "cmd-k");
        cx.simulate_input(f.window, ">settings");
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.view, View::Settings));
        cx.simulate_keystrokes(f.window, "cmd-k");
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "escape");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.palette.is_none(), "Esc closes it")
        });
    }

    #[gpui_kit::test]
    fn a_drawing_can_be_deleted_from_the_preview(cx: &mut TestAppContext) {
        let f = setup(cx, "deldraw", &[("n.md", "# T\n\nfirst\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.insert_drawing(window, cx);
            ws.close_canvas(window, cx);
            assert_eq!(ws.mode, Mode::Preview);
            ws.confirm_delete_drawing("drawing".into(), window, cx);
        });
        cx.run_until_parked();
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert_eq!(saved, "# T\n\nfirst\n", "back to the note as it was");
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.note.scenes.is_empty());
            assert_eq!(ws.mode, Mode::Preview, "no trip through Edit");
        });
    }

    #[gpui_kit::test]
    fn the_tree_follows_the_open_note_and_remembers_its_folders(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "treeux",
            &[
                ("top.md", "x\n"),
                ("Area/one.md", "x\n"),
                ("Area/Sub/two.md", "x\n"),
                ("Other/three.md", "x\n"),
            ],
        );
        let cfg = f.dir.with_extension("cfg.json");
        with_ws(cx, &f, |ws, window, cx| {
            ws.config_path = Some(cfg.clone());
            ws.open_path("Area/Sub/two.md", window, cx);
            assert_eq!(ws.tree_cursor.as_deref(), Some("Area/Sub/two.md"));
            // Folders left open are saved for the next launch.
            let saved = glyphdex_core::config::Config::load_from(&cfg).unwrap();
            assert_eq!(saved.tree_expanded, ["Area", "Area/Sub"]);
            // Open another folder by hand, then fold all but the open note's path.
            ws.toggle_folder("Other", cx);
            assert!(ws.expanded.contains("Other"));
            ws.collapse_all(cx);
            let mut open: Vec<_> = ws.expanded.iter().cloned().collect();
            open.sort();
            assert_eq!(
                open,
                ["Area", "Area/Sub"],
                "the path to the open note stays"
            );
            // A crumb opens its folder in the tree, even from a collapsed state.
            ws.expanded.clear();
            ws.reveal_folder("Area/Sub", cx);
            assert!(ws.expanded.contains("Area") && ws.expanded.contains("Area/Sub"));
            assert_eq!(ws.tree_cursor.as_deref(), Some("Area/Sub"));
            // Next launch: the saved folders come back, vanished ones do not.
            let mut c = glyphdex_core::config::Config::load_from(&cfg).unwrap();
            c.tree_expanded = vec!["Area".into(), "Gone".into()];
            ws.config = c;
            ws.expanded.clear();
            ws.restore_tree();
            assert_eq!(ws.expanded.iter().cloned().collect::<Vec<_>>(), ["Area"]);
        });
        let _ = fs::remove_file(cfg);
    }

    #[gpui_kit::test]
    fn arrow_keys_walk_the_tree(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "treekeys",
            &[
                ("Area/one.md", "x\n"),
                ("Area/two.md", "x\n"),
                ("top.md", "x\n"),
            ],
        );
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            window.focus(&ws.tree_focus, cx);
        });
        let cursor = |cx: &mut TestAppContext| with_ws(cx, &f, |ws, _, _| ws.tree_cursor.clone());
        cx.simulate_keystrokes(f.window, "down");
        assert_eq!(
            cursor(cx).as_deref(),
            Some("top.md"),
            "from the first row (Area) down"
        );
        cx.simulate_keystrokes(f.window, "up right");
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.expanded.contains("Area"), "right opens a folder");
        });
        cx.simulate_keystrokes(f.window, "right");
        assert_eq!(
            cursor(cx).as_deref(),
            Some("Area/one.md"),
            "right again goes inside"
        );
        cx.simulate_keystrokes(f.window, "left");
        assert_eq!(
            cursor(cx).as_deref(),
            Some("Area"),
            "left climbs to the parent"
        );
        cx.simulate_keystrokes(f.window, "left");
        with_ws(cx, &f, |ws, _, _| assert!(!ws.expanded.contains("Area")));
        cx.simulate_keystrokes(f.window, "end enter");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(
                ws.session.rel.as_deref(),
                Some("top.md"),
                "enter opens a note"
            );
        });
    }

    #[gpui_kit::test]
    fn the_header_shows_the_path_of_the_open_note(cx: &mut TestAppContext) {
        let f = setup(cx, "crumbs", &[("Area/Sub/two.md", "x\n")]);
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Area/Sub/two.md", window, cx)
        });
        with_ws(cx, &f, |ws, _, cx| {
            assert!(
                ws.render_breadcrumb(cx).is_some(),
                "a note in a folder has a path"
            );
            ws.expanded.clear();
            ws.reveal_folder("Area", cx);
            assert!(
                ws.expanded.contains("Area"),
                "a crumb opens its folder in the tree"
            );
        });
    }

    #[gpui_kit::test]
    fn generic_tasks_added_on_home_live_in_a_hidden_inbox_beside_note_tasks(
        cx: &mut TestAppContext,
    ) {
        let today = Local::now().date_naive();
        let f = setup(
            cx,
            "inbox",
            &[(
                "n.md",
                &format!("# N\n\n- [ ] in a note \u{1f4c5} {today}\n"),
            )],
        );
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.go_home(window, cx);
            let c = crate::agenda::counts(&ws.tasks, today, FIRST_DAY);
            assert_eq!(c[1], 1, "the task written in a note is still reported");
            // Focus the field and type through the real input path.
            let h = ws.home_task_input.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        });
        cx.simulate_input(f.window, "Call  Marine");
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();

        let hidden = f.dir.join(".glyphdex/inbox.md");
        let saved = fs::read_to_string(&hidden).expect("the inbox file");
        assert!(
            saved.ends_with(&format!("- [ ] Call Marine \u{1f4c5} {today}\n")),
            "{saved}"
        );
        // It is not a note: not in the list, the tree or the scan.
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md"))
                .unwrap()
                .matches("Call")
                .count(),
            0
        );
        with_ws(cx, &f, |ws, window, cx| {
            assert_eq!(ws.files.len(), 1);
            assert!(
                ws.tree_rows()
                    .iter()
                    .all(|(_, n)| !n.rel.starts_with(".glyphdex"))
            );
            let c = crate::agenda::counts(&ws.tasks, today, FIRST_DAY);
            assert_eq!(c[1], 2, "today now holds both");
            assert_eq!(
                ws.home_task_input.read(cx).value().as_ref(),
                "",
                "field cleared"
            );
            assert!(ws.notice.is_none());
            // The default date follows the list being viewed.
            ws.set_home_filter(Bucket::NoDate, cx);
            assert_eq!(ws.new_task_due, home_view::Due::None);
            ws.set_home_filter(Bucket::Today, cx);
            assert_eq!(ws.new_task_due, home_view::Due::Today);
            // A typed date wins over the chip; a bad one keeps the text.
            ws.home_task_input
                .update(cx, |s, cx| s.set_value("dated", window, cx));
            ws.home_task_date
                .update(cx, |s, cx| s.set_value("soon", window, cx));
            ws.add_inbox_task(window, cx);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("must look like")
            );
            assert_eq!(ws.home_task_input.read(cx).value().as_ref(), "dated");
            ws.home_task_date
                .update(cx, |s, cx| s.set_value("2027-01-04", window, cx));
            ws.add_inbox_task(window, cx);
            let t = ws.tasks.iter().find(|t| t.description == "dated").unwrap();
            assert_eq!(t.due, NaiveDate::from_ymd_opt(2027, 1, 4));
            assert_eq!(ws.home_task_date.read(cx).value().as_ref(), "");
            // And it edits like any other task.
            let (p, l) = (t.path.clone(), t.line);
            assert!(ws.edit_task_in_file(
                &p,
                l,
                "dated",
                NaiveDate::from_ymd_opt(2027, 1, 5),
                window,
                cx
            ));
        });
    }

    #[gpui_kit::test]
    fn inbox_tasks_can_be_ticked_and_deleted_from_home(cx: &mut TestAppContext) {
        let today = Local::now().date_naive();
        let f = setup(cx, "inbox2", &[("n.md", "# N\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.new_task_due = home_view::Due::Tomorrow;
            for t in ["first", "second"] {
                ws.home_task_input
                    .update(cx, |s, cx| s.set_value(t, window, cx));
                ws.add_inbox_task(window, cx);
            }
            assert_eq!(ws.tasks.len(), 2);
            let rel = glyphdex_core::inbox::INBOX_REL;
            assert!(ws.tasks.iter().all(|t| t.path == rel));
            // Ticking uses the same path as any note: `[x]` and a done date.
            let line = ws.tasks[0].line;
            ws.toggle_task_in_file(rel, line, true, window, cx);
            assert!(
                ws.tasks
                    .iter()
                    .find(|t| t.line == line)
                    .is_some_and(|t| !t.open)
            );
            let text = fs::read_to_string(ws.vault_root().unwrap().join(rel)).unwrap();
            assert!(text.contains("- [x] first"), "{text}");
            assert!(text.contains(&format!("\u{2705} {today}")), "{text}");
            // Deleting removes only that line.
            ws.delete_inbox_task(line, cx);
            let text = fs::read_to_string(ws.vault_root().unwrap().join(rel)).unwrap();
            assert!(!text.contains("first") && text.contains("second"), "{text}");
            assert_eq!(ws.tasks.len(), 1);
            // A stale line number never deletes something else.
            ws.delete_inbox_task(99, cx);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("Could not delete")
            );
            assert_eq!(ws.tasks.len(), 1);
            // The Inbox is not a note: opening its path just shows Home.
            ws.open_note(rel, window, cx);
            assert_eq!(ws.view, View::Home);
        });
    }

    #[gpui_kit::test]
    fn tabs_hold_notes_and_each_keeps_its_own_trail(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "tabs",
            &[("a.md", "# A\n"), ("b.md", "# B\n"), ("c.md", "# C\n")],
        );
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("a.md", window, cx);
            ws.open_path("b.md", window, cx);
            assert_eq!(ws.tabs.len(), 1, "navigating reuses the tab");
            ws.nav_back(window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("a.md"));
            ws.nav_forward(window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("b.md"));
            // A second tab with its own trail.
            ws.open_in_new_tab("c.md", window, cx);
            assert_eq!((ws.tabs.len(), ws.tabs.active()), (2, 1));
            assert_eq!(ws.session.rel.as_deref(), Some("c.md"));
            ws.switch_tab(0, window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("b.md"));
            ws.nav_back(window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("a.md"));
            // A note opens once: Cmd+T on it makes no second tab.
            ws.new_tab(window, cx);
            assert_eq!(ws.tabs.len(), 2);
            // Closing the active tab shows a neighbour; the last close goes Home.
            ws.close_tab(ws.tabs.active(), window, cx);
            assert_eq!(ws.tabs.len(), 1);
            assert_eq!(ws.view, View::Note);
            ws.close_tab(0, window, cx);
            assert!(ws.tabs.is_empty());
            assert_eq!(ws.view, View::Home);
        });
    }

    #[gpui_kit::test]
    fn a_found_note_opens_in_a_new_tab_or_focuses_its_tab(cx: &mut TestAppContext) {
        let f = setup(cx, "found", &[("a.md", "# A\n"), ("b.md", "# B\n")]);
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_found_note("a.md", window, cx);
            ws.open_found_note("b.md", window, cx);
            assert_eq!(ws.tabs.paths().collect::<Vec<_>>(), ["a.md", "b.md"]);
            ws.open_found_note("a.md", window, cx);
            assert_eq!((ws.tabs.len(), ws.tabs.active()), (2, 0));
            assert_eq!(ws.session.rel.as_deref(), Some("a.md"));
        });
    }

    #[gpui_kit::test]
    fn tabs_follow_renames_and_drop_deleted_notes(cx: &mut TestAppContext) {
        let f = setup(cx, "tabsmove", &[("a.md", "# A\n"), ("b.md", "# B\n")]);
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("a.md", window, cx);
            ws.open_in_new_tab("b.md", window, cx);
            ws.relocate("a.md", "z.md", window, cx);
            assert_eq!(ws.tabs.paths().collect::<Vec<_>>(), ["z.md", "b.md"]);
            let vault = ws.vault.clone().unwrap();
            std::fs::remove_file(vault.resolve("z.md").unwrap()).unwrap();
            ws.rescan_vault(&vault);
            assert_eq!(ws.tabs.paths().collect::<Vec<_>>(), ["b.md"]);
        });
    }

    #[gpui_kit::test]
    fn home_tasks_can_be_edited_in_the_inbox_and_in_notes(cx: &mut TestAppContext) {
        // Due today, so the task is in the list Home shows first.
        let today = Local::now().date_naive();
        let f = setup(
            cx,
            "taskedit",
            &[(
                "n.md",
                &format!("# N\n\n- [ ] in a note \u{23eb} \u{1f4c5} {today}\n- [ ] other\n"),
            )],
        );
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.go_home(window, cx);
            ws.home_task_input
                .update(cx, |s, cx| s.set_value("generic", window, cx));
            ws.new_task_due = home_view::Due::None;
            ws.add_inbox_task(window, cx);
            // Edit the note's task: open the editor, type through the real fields.
            let (path, line) = {
                let t = ws
                    .tasks
                    .iter()
                    .find(|t| t.description == "in a note")
                    .unwrap();
                (t.path.clone(), t.line)
            };
            ws.start_task_edit(&path, line, window, cx);
            assert_eq!(ws.edit_text.read(cx).value().as_ref(), "in a note");
            assert_eq!(ws.edit_due.read(cx).value().as_ref(), today.to_string());
        });
        // Draw the editor row so its fields can take the typed text.
        cx.update_window(f.window, |_, w, _| w.refresh()).unwrap();
        cx.run_until_parked();
        cx.simulate_input(f.window, " (updated)");
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        let note = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert_eq!(
            note,
            format!("# N\n\n- [ ] in a note (updated) \u{23eb} \u{1f4c5} {today}\n- [ ] other\n"),
            "only the text changed; priority and date are kept"
        );
        with_ws(cx, &f, |ws, window, cx| {
            assert!(
                ws.editing_task.is_none(),
                "Enter saved and closed the editor"
            );
            assert!(
                ws.tasks
                    .iter()
                    .any(|t| t.description == "in a note (updated)")
            );
            // A bad date keeps the editor open and changes nothing.
            let t = ws
                .tasks
                .iter()
                .find(|t| t.description == "other")
                .unwrap()
                .clone();
            ws.start_task_edit(&t.path, t.line, window, cx);
            ws.edit_due
                .update(cx, |s, cx| s.set_value("soon", window, cx));
            ws.save_task_edit(window, cx);
            assert!(ws.editing_task.is_some());
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("must look like")
            );
            // A good date is added to a task that had none.
            ws.edit_due
                .update(cx, |s, cx| s.set_value("2026-12-01", window, cx));
            ws.save_task_edit(window, cx);
            assert!(ws.editing_task.is_none());
            // The Inbox task is edited the same way and can lose its text safely.
            let g = ws
                .tasks
                .iter()
                .find(|t| t.description == "generic")
                .unwrap()
                .clone();
            assert_eq!(g.path, glyphdex_core::inbox::INBOX_REL);
            assert!(ws.edit_task_in_file(&g.path, g.line, "generic task", None, window, cx));
            assert!(!ws.edit_task_in_file(&g.path, g.line, "   ", None, window, cx));
            ws.cancel_task_edit(window, cx);
        });
        let note = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(
            note.ends_with("- [ ] other \u{1f4c5} 2026-12-01\n"),
            "{note}"
        );
        let inbox = fs::read_to_string(f.dir.join(".glyphdex/inbox.md")).unwrap();
        assert!(inbox.ends_with("- [ ] generic task\n"), "{inbox}");
    }

    #[gpui_kit::test]
    fn editing_a_task_of_the_open_note_reloads_it(cx: &mut TestAppContext) {
        let f = setup(cx, "taskedit2", &[("n.md", "# N\n\n- [ ] open one\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("n.md", window, cx);
            ws.go_home(window, cx);
            let t = ws.tasks[0].clone();
            assert!(ws.edit_task_in_file(
                &t.path,
                t.line,
                "renamed",
                NaiveDate::from_ymd_opt(2026, 12, 24),
                window,
                cx
            ));
            assert_eq!(
                ws.session.text,
                "# N\n\n- [ ] renamed \u{1f4c5} 2026-12-24\n"
            );
            assert_eq!(ws.session.state, SaveState::Clean);
        });
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            "# N\n\n- [ ] renamed \u{1f4c5} 2026-12-24\n"
        );
    }

    #[gpui_kit::test]
    fn open_tasks_move_to_the_inbox_with_a_backup(cx: &mut TestAppContext) {
        let note = "- [x] done \u{2705} 2025-01-01\n- [ ] still to do \u{1f4c5} 2026-11-19\n";
        let f = setup(cx, "movetasks", &[("Generic tasks.md", note)]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("Generic tasks.md", window, cx);
            ws.confirm_move_open_tasks("Generic tasks.md".into(), window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.dir.join("Generic tasks.md")).unwrap(),
            note,
            "nothing before the answer"
        );
        cx.simulate_prompt_answer("Move to Inbox");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.dir.join("Generic tasks.md")).unwrap(),
            "- [x] done \u{2705} 2025-01-01\n"
        );
        let inbox = fs::read_to_string(f.dir.join(".glyphdex/inbox.md")).unwrap();
        assert!(
            inbox.ends_with("- [ ] still to do \u{1f4c5} 2026-11-19\n"),
            "{inbox}"
        );
        let backups: Vec<_> = fs::read_dir(f.dir.join(".glyphdex/backup"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(backups[0].path()).unwrap(), note);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(
                ws.session.text, "- [x] done \u{2705} 2025-01-01\n",
                "the open note follows"
            );
            assert!(ws.tasks.iter().any(
                |t| t.path == glyphdex_core::inbox::INBOX_REL && t.description == "still to do"
            ));
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("Moved 1 open task")
            );
        });
    }

    #[gpui_kit::test]
    fn insert_drawing_adds_an_empty_canvas_and_opens_it(cx: &mut TestAppContext) {
        let f = setup(cx, "insdraw", &[("n.md", "# Title\n\nfirst\nsecond\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.insert_drawing(window, cx);
            assert_eq!(ws.view, View::Canvas, "the new drawing opens in the editor");
            assert_eq!(ws.session.state, SaveState::Saved, "saved at once");
        });
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(saved.starts_with("---\ncanvases:\n  drawing: {"), "{saved}");
        assert!(saved.ends_with("second\n\n{canvas: drawing}\n"), "{saved}");
        // Back in the note: Edit mode never shows the payload.
        with_ws(cx, &f, |ws, window, cx| {
            ws.close_canvas(window, cx);
            ws.toggle_mode(window, cx);
            let shown = ws.editor.read(cx).value().to_string();
            assert!(
                !shown.contains("elements") && shown.contains("{canvas: drawing}"),
                "{shown}"
            );
        });
    }

    #[gpui_kit::test]
    fn discarding_a_new_drawing_leaves_the_note_as_it_was(cx: &mut TestAppContext) {
        let note = "# Title\n\nfirst\nsecond\n";
        let f = setup(cx, "discard", &[("n.md", note)]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.insert_drawing(window, cx);
            assert_eq!(ws.view, View::Canvas);
            ws.discard_new_drawing(window, cx);
            assert_eq!(ws.view, View::Note, "back in the note");
            assert!(ws.canvas.is_none());
            assert_eq!(ws.session.text, note, "no drawing, no payload");
        });
        assert_eq!(fs::read_to_string(f.dir.join("n.md")).unwrap(), note);
    }

    #[gpui_kit::test]
    fn insert_drawing_in_edit_mode_goes_after_the_cursor_line(cx: &mut TestAppContext) {
        let f = setup(cx, "inscur", &[("n.md", "first\nsecond\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx); // Edit; the caret starts at offset 0
            ws.insert_drawing(window, cx);
        });
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(
            saved.contains("first\n\n{canvas: drawing}\n\nsecond\n"),
            "{saved}"
        );
    }

    #[gpui_kit::test]
    fn external_changes_reload_a_clean_note_and_never_clobber_edits(cx: &mut TestAppContext) {
        let f = setup(cx, "extchg", &[("n.md", "v1\n"), ("other.md", "o\n")]);
        let changed = |rel: &str| vec![VaultEvent::Changed(rel.to_string())];
        with_ws(cx, &f, |ws, window, cx| ws.open_path("n.md", window, cx));

        // 1. Clean note changed elsewhere: reloaded.
        fs::write(f.dir.join("n.md"), "v2 from elsewhere\n").unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.handle_vault_events(&changed("n.md"), window, cx);
            assert_eq!(ws.session.text, "v2 from elsewhere\n");
            assert_eq!(ws.session.state, SaveState::Clean);
            assert!(ws.notice.as_deref().unwrap_or("").contains("Reloaded"));
        });

        // 2. Our own save is not mistaken for an external change.
        type_text(cx, &f, "mine ");
        after_autosave_delay(cx);
        with_ws(cx, &f, |ws, window, cx| {
            ws.notice = None;
            ws.handle_vault_events(&changed("n.md"), window, cx);
            assert!(ws.notice.is_none(), "own write ignored: {:?}", ws.notice);
            assert_eq!(ws.session.text, "mine v2 from elsewhere\n");
        });

        // 3. Unsaved edits are kept and the external version is not overwritten.
        type_text(cx, &f, "more ");
        fs::write(f.dir.join("n.md"), "v3 from elsewhere\n").unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.handle_vault_events(&changed("n.md"), window, cx);
            assert!(
                ws.session.text.contains("more "),
                "edits kept: {:?}",
                ws.session.text
            );
            assert_eq!(ws.session.state, SaveState::Dirty);
            assert!(
                ws.notice
                    .as_deref()
                    .unwrap_or("")
                    .contains("changed on disk")
            );
        });
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            "v3 from elsewhere\n"
        );

        // 4. A new file elsewhere shows up in the tree.
        fs::write(f.dir.join("fresh.md"), "x\n").unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.handle_vault_events(&changed("fresh.md"), window, cx);
            assert!(ws.files.iter().any(|n| n.rel == "fresh.md"));
        });
    }

    #[gpui_kit::test]
    fn the_real_file_watcher_picks_up_a_new_note(cx: &mut TestAppContext) {
        let f = setup_with(cx, "watch", &[("a.md", "a\n")], true);
        cx.run_until_parked();
        fs::write(f.dir.join("from-finder.md"), "hi\n").unwrap();
        // FSEvents delivers on its own thread with real latency: wait for it,
        // then let the poll task run on the test clock.
        let mut seen = false;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(100));
            cx.executor().advance_clock(WATCH_POLL);
            cx.run_until_parked();
            seen = with_ws(cx, &f, |ws, _, _| {
                ws.files.iter().any(|n| n.rel == "from-finder.md")
            });
            if seen {
                break;
            }
        }
        assert!(seen, "the watcher reported the new note within 6 s");
    }

    #[gpui_kit::test]
    fn the_search_box_resets_after_opening_a_result_and_on_escape(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "searchreset",
            &[("g.md", "gateway notes\n"), ("h.md", "other\n")],
        );
        cx.run_until_parked();
        let type_query = |cx: &mut TestAppContext| {
            with_ws(cx, &f, |ws, window, cx| {
                ws.search
                    .update(cx, |s, cx| s.set_value("gateway", window, cx));
                let q = ws.search.read(cx).value().to_string();
                ws.run_search(q, cx);
                assert_eq!(ws.results.len(), 1);
            });
        };
        type_query(cx);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_search_hit("g.md", false, window, cx);
            assert_eq!(ws.session.rel.as_deref(), Some("g.md"));
            assert!(ws.query.is_empty() && ws.results.is_empty());
            assert_eq!(ws.search.read(cx).value().as_ref(), "");
        });
        // Esc in the box clears it too.
        type_query(cx);
        with_ws(cx, &f, |ws, window, cx| {
            let h = ws.search.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        });
        cx.simulate_keystrokes(f.window, "escape");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, cx| {
            assert!(ws.query.is_empty(), "Esc cleared the query");
            assert_eq!(ws.search.read(cx).value().as_ref(), "");
        });
    }

    #[gpui_kit::test]
    fn search_results_are_navigated_with_the_keyboard(cx: &mut TestAppContext) {
        let f = setup(
            cx,
            "searchkeys",
            &[
                ("x.md", "# X\n"),
                ("g1.md", "gateway one\n"),
                ("g2.md", "gateway two\n"),
            ],
        );
        cx.run_until_parked();
        let focus_and_search = |cx: &mut TestAppContext| {
            with_ws(cx, &f, |ws, window, cx| {
                ws.search
                    .update(cx, |s, cx| s.set_value("gateway", window, cx));
                let q = ws.search.read(cx).value().to_string();
                ws.run_search(q, cx);
                let h = ws.search.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                assert_eq!(ws.results.len(), 2);
            });
        };
        with_ws(cx, &f, |ws, window, cx| ws.open_path("x.md", window, cx));
        focus_and_search(cx);
        cx.simulate_keystrokes(f.window, "down");
        let second = with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.search_sel, 1);
            ws.results[1].path.clone()
        });
        // Enter opens the highlighted result in a new tab.
        cx.simulate_keystrokes(f.window, "enter");
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some(second.as_str()));
            assert_eq!(ws.tabs.len(), 2);
            assert!(ws.query.is_empty(), "the search reset");
        });
        // Cmd+Enter opens it in the current tab.
        focus_and_search(cx);
        let first = with_ws(cx, &f, |ws, _, _| ws.results[0].path.clone());
        cx.simulate_keystrokes(f.window, "cmd-enter");
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.tabs.len(), 2, "no new tab");
            assert_eq!(ws.session.rel.as_deref(), Some(first.as_str()));
        });
    }

    #[gpui_kit::test]
    fn the_sidebar_folds_away_and_search_brings_it_back(cx: &mut TestAppContext) {
        let f = setup(cx, "sidebar", &[("a.md", "# A\n")]);
        draw(cx, &f);
        let mut v = VisualTestContext::from_window(f.window, cx);
        assert!(v.debug_bounds("tree-a.md").is_some(), "the sidebar shows");
        drop(v);
        cx.simulate_keystrokes(f.window, "cmd-\\");
        draw(cx, &f);
        with_ws(cx, &f, |ws, _, _| assert!(!ws.sidebar_open));
        let mut v = VisualTestContext::from_window(f.window, cx);
        assert!(v.debug_bounds("tree-a.md").is_none(), "folded away");
        drop(v);
        cx.simulate_keystrokes(f.window, "cmd-o");
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.sidebar_open, "search reopens it")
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
            let c = crate::agenda::counts(&ws.tasks, today, FIRST_DAY);
            assert_eq!(c[0], 1, "the dated task is overdue");
            assert_eq!(c[4], 1, "the undated task has no date");
            assert_eq!(ws.view, View::Home, "a vault opens on Home");
        });
    }

    // ----- Live preview -----------------------------------------------------

    const LIVE_NOTE: &str = "---\ntitle: T\ncanvases:\n  d: {\"elements\":[]}\n---\n# Title\n\nfirst **bold** para\n\n- [ ] task\n\n{canvas: d}\n\nlast para\n";

    fn live_text(cx: &mut TestAppContext, f: &Fixture) -> Option<String> {
        with_ws(cx, f, |ws, _, cx| {
            ws.live
                .as_ref()
                .map(|_| ws.live_state.read(cx).value().to_string())
        })
    }

    fn edit_block(cx: &mut TestAppContext, f: &Fixture, needle: &str) {
        let needle = needle.to_string();
        with_ws(cx, f, |ws, window, cx| {
            let at = ws.session.text.find(&needle).expect("block text");
            assert!(ws.live_activate(at, Some(0), window, cx));
        });
        cx.run_until_parked();
    }

    /// A note open in the block editor (the old Live flavour, ADR 0008).
    fn open_live(cx: &mut TestAppContext, name: &str, note: &str) -> Fixture {
        let f = setup(cx, name, &[("n.md", note)]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.config.edit_mode = EditMode::Blocks;
            ws.open(0, window, cx)
        });
        cx.run_until_parked();
        f
    }

    #[gpui_kit::test]
    fn the_block_editor_edits_one_block(cx: &mut TestAppContext) {
        let f = open_live(cx, "live1", LIVE_NOTE);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.config.edit_mode, EditMode::Blocks);
        });
        type_text(cx, &f, "");
        // Entering Edit puts the caret at the start of the first block.
        assert_eq!(live_text(cx, &f).as_deref(), Some("# Title"));
        cx.simulate_input(f.window, "My ");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            LIVE_NOTE.replace("# Title", "My # Title"),
            "typing edits the block and nothing else"
        );
        // Another block: only its source shows, markers included.
        edit_block(cx, &f, "first **bold** para");
        assert_eq!(live_text(cx, &f).as_deref(), Some("first **bold** para"));
        cx.simulate_input(f.window, ">> ");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            LIVE_NOTE
                .replace("# Title", "My # Title")
                .replace("first **bold**", ">> first **bold**"),
        );
    }

    #[gpui_kit::test]
    fn live_preview_never_shows_the_drawing_payload_and_keeps_it(cx: &mut TestAppContext) {
        let f = open_live(cx, "live2", LIVE_NOTE);
        type_text(cx, &f, "");
        for needle in ["# Title", "first", "- [ ]", "last para"] {
            edit_block(cx, &f, needle);
            let shown = live_text(cx, &f).unwrap();
            assert!(
                !shown.contains("elements") && !shown.contains("canvases"),
                "{shown}"
            );
        }
        // Neither the frontmatter nor a drawing line is an editable block.
        with_ws(cx, &f, |ws, window, cx| {
            assert!(!ws.live_activate(0, None, window, cx), "frontmatter");
            let at = ws.session.text.find("{canvas: d}").unwrap();
            assert!(!ws.live_activate(at, None, window, cx), "drawing");
        });
        edit_block(cx, &f, "last para");
        with_ws(cx, &f, |ws, _, cx| {
            ws.live_state
                .update(cx, |s, cx| s.set_selected_range(9..9, cx))
        });
        cx.simulate_input(f.window, "!");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            LIVE_NOTE.replace("last para", "last para!"),
            "the payload is saved back verbatim"
        );
    }

    #[gpui_kit::test]
    fn opening_blocks_and_switching_flavours_never_rewrite_a_note(cx: &mut TestAppContext) {
        let f = open_live(cx, "live3", LIVE_NOTE);
        type_text(cx, &f, "");
        for needle in ["# Title", "first", "- [ ]", "last para"] {
            edit_block(cx, &f, needle);
        }
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Source, window, cx)
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Blocks, window, cx)
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| ws.toggle_mode(window, cx));
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(fs::read_to_string(f.dir.join("n.md")).unwrap(), LIVE_NOTE);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Clean);
            assert_eq!(ws.mode, Mode::Preview);
        });
    }

    #[gpui_kit::test]
    fn switching_flavours_keeps_the_text_and_the_caret(cx: &mut TestAppContext) {
        let f = open_live(cx, "live4", LIVE_NOTE);
        type_text(cx, &f, "");
        edit_block(cx, &f, "first **bold** para");
        with_ws(cx, &f, |ws, _, cx| {
            ws.live_state
                .update(cx, |s, cx| s.set_selected_range(6..6, cx))
        });
        cx.simulate_input(f.window, "X");
        cx.run_until_parked();
        let expected = LIVE_NOTE.replace("first **", "first X**");
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Source, window, cx)
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, cx| {
            let view = ws.editor.read(cx).value().to_string();
            assert!(!view.contains("elements"), "source view hides the payload");
            assert_eq!(edit_view::join(&view, ws.hidden.as_ref()), expected);
            let caret = ws.editor.read(cx).cursor();
            assert_eq!(&view[..caret], &view[..view.find("**bold").unwrap()]);
        });
        cx.simulate_input(f.window, "Y");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Blocks, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(live_text(cx, &f).as_deref(), Some("first XY**bold** para"));
        with_ws(cx, &f, |ws, _, cx| {
            assert_eq!(ws.live_state.read(cx).cursor(), 8, "caret after XY");
            assert_eq!(ws.session.text, expected.replace("X**", "XY**"));
        });
    }

    #[gpui_kit::test]
    fn live_keys_move_between_blocks_and_escape_leaves(cx: &mut TestAppContext) {
        let f = open_live(cx, "live5", LIVE_NOTE);
        type_text(cx, &f, "");
        cx.simulate_keystrokes(f.window, "down");
        cx.run_until_parked();
        assert_eq!(live_text(cx, &f).as_deref(), Some("first **bold** para"));
        cx.simulate_keystrokes(f.window, "down down");
        cx.run_until_parked();
        assert_eq!(
            live_text(cx, &f).as_deref(),
            Some("last para"),
            "the drawing is skipped"
        );
        cx.simulate_keystrokes(f.window, "up");
        cx.run_until_parked();
        assert_eq!(live_text(cx, &f).as_deref(), Some("- [ ] task"));
        cx.simulate_keystrokes(f.window, "escape");
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.mode, Mode::Preview));
    }

    #[gpui_kit::test]
    fn live_preview_adds_a_paragraph_after_a_trailing_drawing(cx: &mut TestAppContext) {
        let note = "---\ncanvases:\n  d: {\"elements\":[]}\n---\nhello\n\n{canvas: d}\n";
        let f = open_live(cx, "live6", note);
        type_text(cx, &f, "");
        with_ws(cx, &f, |ws, window, cx| ws.live_activate_tail(window, cx));
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            note,
            "an empty new paragraph changes nothing"
        );
        cx.simulate_input(f.window, "after");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            fs::read_to_string(f.dir.join("n.md")).unwrap(),
            format!("{note}\nafter")
        );
    }

    #[gpui_kit::test]
    fn live_preview_ticks_tasks_by_the_source_line(cx: &mut TestAppContext) {
        let f = open_live(cx, "live7", LIVE_NOTE);
        type_text(cx, &f, "");
        with_ws(cx, &f, |ws, window, cx| {
            let start = ws.session.text.find("- [ ] task").unwrap();
            ws.live_toggle_task(start, 2, true, window, cx);
            assert!(ws.live.is_none());
        });
        cx.run_until_parked();
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(saved.contains("- [x] task"), "{saved}");
    }

    #[gpui_kit::test]
    fn the_edit_view_learns_drawings_added_under_it(cx: &mut TestAppContext) {
        let f = setup(cx, "scenes", &[("n.md", "# T\n\nhello\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.set_edit_mode(EditMode::Live, window, cx);
            ws.toggle_mode(window, cx);
            assert!(ws.live_editor_enabled());
            assert!(ws.note.scenes.is_empty());
            ws.session.set_text(DRAWING_NOTE);
            ws.live_editor_check(cx);
            assert!(
                ws.note.scenes.contains_key("d"),
                "the drawing is known, so it is drawn and not shown as {{canvas: d}}"
            );
        });
    }

    #[gpui_kit::test]
    fn the_flavour_is_remembered_in_the_config(cx: &mut TestAppContext) {
        let f = open_live(cx, "live8", LIVE_NOTE);
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Source, window, cx);
            assert_eq!(ws.config.edit_mode, EditMode::Source);
            assert!(ws.config_path.is_none(), "tests never write real settings");
            ws.toggle_mode(window, cx);
            assert!(ws.live.is_none(), "Source flavour: no live block");
        });
        cx.run_until_parked();
        let shown = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string());
        assert!(shown.contains("first **bold**"));
    }

    #[gpui_kit::test]
    fn live_edits_after_a_drawing_change_keep_the_new_drawing(cx: &mut TestAppContext) {
        let f = open_live(cx, "live9", DRAWING_NOTE);
        type_text(cx, &f, "");
        assert_eq!(live_text(cx, &f).as_deref(), Some("prose"));
        let moved = DRAWING_NOTE.replace("\"x\":0", "\"x\":40");
        with_ws(cx, &f, |ws, _, cx| {
            let json = canvas_payload::read_payload(&moved, "d")
                .unwrap()
                .to_string();
            ws.on_canvas_changed("d", &json, cx);
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert!(ws.live.is_none(), "the note changed under the block")
        });
        edit_block(cx, &f, "prose");
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "more");
        cx.run_until_parked();
        after_autosave_delay(cx);
        let saved = fs::read_to_string(f.dir.join("n.md")).unwrap();
        assert!(
            saved.ends_with("---\n{canvas: d}\n\nprosemore\n"),
            "{saved}"
        );
        assert_eq!(box_x(&saved), 40.0, "the text edit kept the edited drawing");
    }

    // ----- the live editor (ADR 0009) ---------------------------------------

    const EDIT_NOTE: &str = "---\ntitle: T\ncanvases:\n  d: {\"elements\":[]}\n---\n# Title\n\nfirst **bold** para\n\n- [ ] task\n\nlast é line\n";

    /// A note open in the live editor (the default flavour), in Edit mode.
    fn open_editor(cx: &mut TestAppContext, name: &str, note: &str) -> Fixture {
        let f = setup(cx, name, &[("n.md", note)]);
        with_ws(cx, &f, |ws, window, cx| {
            assert_eq!(ws.config.edit_mode, EditMode::Live, "the default flavour");
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        f
    }

    fn editor_text(cx: &mut TestAppContext, f: &Fixture) -> String {
        with_ws(cx, f, |ws, _, cx| {
            ws.live_editor.read(cx).text().to_string()
        })
    }

    fn editor_caret(cx: &mut TestAppContext, f: &Fixture) -> usize {
        with_ws(cx, f, |ws, _, cx| ws.live_editor.read(cx).caret())
    }

    fn saved(f: &Fixture) -> String {
        fs::read_to_string(f.dir.join("n.md")).unwrap()
    }

    #[gpui_kit::test]
    fn live_editor_types_through_the_input_path_and_saves_exact_bytes(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le1", EDIT_NOTE);
        // The editor shows the note without the drawing payload.
        let shown = editor_text(cx, &f);
        assert!(!shown.contains("elements"), "{shown}");
        assert!(
            shown.starts_with("---\ntitle: T\n---\n# Title\n"),
            "{shown}"
        );
        // Type at the very start of the body, then edit mid-note with keys.
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "end");
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "next ");
        cx.simulate_keystrokes(f.window, "backspace");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(
            saved(&f),
            format!("{}end\nnext", EDIT_NOTE),
            "typing, Enter and Backspace give exactly these bytes, payload intact"
        );
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Saved)
        });
    }

    #[gpui_kit::test]
    fn live_editor_deletes_and_replaces_by_grapheme_word_and_selection(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le2", "one two three\nsecond é\n");
        cx.simulate_keystrokes(f.window, "alt-right alt-right");
        cx.simulate_input(f.window, "2");
        assert_eq!(editor_text(cx, &f), "one two2 three\nsecond é\n");
        cx.simulate_keystrokes(f.window, "alt-backspace");
        assert_eq!(editor_text(cx, &f), "one  three\nsecond é\n");
        // Select the first line with shift+cmd-right from its start.
        cx.simulate_keystrokes(f.window, "cmd-left shift-cmd-right");
        cx.simulate_input(f.window, "A");
        assert_eq!(editor_text(cx, &f), "A\nsecond é\n");
        // `é` is one grapheme: one backspace removes it whole.
        cx.simulate_keystrokes(f.window, "cmd-down up cmd-right backspace");
        assert_eq!(editor_text(cx, &f), "A\nsecond \n");
        cx.simulate_keystrokes(f.window, "cmd-a");
        cx.simulate_input(f.window, "Z");
        assert_eq!(editor_text(cx, &f), "Z");
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "Z");
    }

    #[gpui_kit::test]
    fn live_editor_format_shortcuts_toggle_bold_italic_and_headings(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le-fmt", "plain word\n");
        cx.simulate_keystrokes(f.window, "cmd-up shift-alt-right");
        cx.simulate_keystrokes(f.window, "cmd-b");
        assert_eq!(editor_text(cx, &f), "**plain** word\n");
        cx.simulate_keystrokes(f.window, "cmd-b");
        assert_eq!(editor_text(cx, &f), "plain word\n", "bold toggles off");
        cx.simulate_keystrokes(f.window, "cmd-i");
        assert_eq!(editor_text(cx, &f), "*plain* word\n");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "plain word\n", "one undo step");
        cx.simulate_keystrokes(f.window, "cmd-2");
        assert_eq!(editor_text(cx, &f), "## plain word\n");
        cx.simulate_keystrokes(f.window, "cmd-2");
        assert_eq!(editor_text(cx, &f), "plain word\n");
    }

    #[gpui_kit::test]
    fn live_editor_list_quote_and_code_shortcuts_are_one_undo_step_each(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le-fmt2", "one\ntwo\n");
        cx.simulate_keystrokes(f.window, "cmd-up shift-down shift-end");
        cx.simulate_keystrokes(f.window, "shift-cmd-8");
        assert_eq!(editor_text(cx, &f), "- one\n- two\n");
        cx.simulate_keystrokes(f.window, "shift-cmd-7");
        assert_eq!(editor_text(cx, &f), "1. one\n2. two\n");
        cx.simulate_keystrokes(f.window, "shift-cmd-9");
        assert_eq!(editor_text(cx, &f), "- [ ] one\n- [ ] two\n");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "1. one\n2. two\n", "one undo step");
        cx.simulate_keystrokes(f.window, "shift-cmd-7");
        cx.simulate_keystrokes(f.window, "shift-cmd-.");
        assert_eq!(editor_text(cx, &f), "> one\n> two\n");
        cx.simulate_keystrokes(f.window, "alt-cmd-c");
        assert!(
            editor_text(cx, &f).contains("```\n"),
            "{}",
            editor_text(cx, &f)
        );
    }

    #[gpui_kit::test]
    fn live_editor_undo_groups_typing_and_redo_restores(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le3", "base\n");
        cx.simulate_input(f.window, "abc");
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "def");
        assert_eq!(editor_text(cx, &f), "abc\ndefbase\n");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "abc\nbase\n", "typing is one group");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "abcbase\n", "Enter is its own group");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "base\n");
        cx.simulate_keystrokes(f.window, "cmd-shift-z");
        assert_eq!(editor_text(cx, &f), "abcbase\n");
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "abcbase\n");
    }

    #[gpui_kit::test]
    fn live_editor_copy_cut_paste_use_plain_text(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le4", "alpha beta\n");
        cx.simulate_keystrokes(f.window, "shift-alt-right cmd-c");
        cx.simulate_keystrokes(f.window, "cmd-down cmd-v");
        assert_eq!(editor_text(cx, &f), "alpha beta\nalpha");
        cx.simulate_keystrokes(f.window, "shift-alt-left cmd-x");
        assert_eq!(editor_text(cx, &f), "alpha beta\n");
        cx.simulate_keystrokes(f.window, "cmd-v");
        assert_eq!(editor_text(cx, &f), "alpha beta\nalpha");
    }

    #[gpui_kit::test]
    fn live_editor_ime_composition_has_no_offset_drift(cx: &mut TestAppContext) {
        // Hidden markers (`# `, `**`) sit before and after the caret line.
        let f = open_editor(cx, "le5", "# Head\n\nsome **bold** é\n\n**tail**\n");
        let at = "# Head\n\nsome **bold** é".len();
        with_ws(cx, &f, |ws, window, cx| {
            ws.live_editor.update(cx, |ed, cx| {
                ed.set_caret_for_test(at, cx);
                // The platform composes 'ni' -> 'に' -> '日本'.
                ed.replace_and_mark_text_in_range(None, "n", Some(1..1), window, cx);
                let m = ed.marked_text_range(window, cx).expect("marked");
                assert_eq!(m.end - m.start, 1);
                ed.replace_and_mark_text_in_range(Some(m), "に", Some(1..1), window, cx);
                let m = ed.marked_text_range(window, cx).expect("marked");
                ed.replace_and_mark_text_in_range(Some(m), "日本", Some(2..2), window, cx);
                let m = ed.marked_text_range(window, cx).expect("marked");
                assert_eq!(m.len(), 2, "two UTF-16 units");
                // The UTF-16 range of the composition is right after `é`.
                let before: usize = "# Head\n\nsome **bold** é".encode_utf16().count();
                assert_eq!(m.start, before);
                ed.replace_text_in_range(Some(m), "日本", window, cx);
                assert!(ed.marked_text_range(window, cx).is_none());
            });
        });
        cx.run_until_parked();
        assert_eq!(
            editor_text(cx, &f),
            "# Head\n\nsome **bold** é日本\n\n**tail**\n"
        );
        assert_eq!(editor_caret(cx, &f), at + "日本".len());
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "# Head\n\nsome **bold** é日本\n\n**tail**\n");
    }

    #[gpui_kit::test]
    fn live_editor_vertical_moves_never_land_inside_hidden_syntax(cx: &mut TestAppContext) {
        let f = open_editor(
            cx,
            "le6",
            "# Head\n\nsome **bold** text\n- [ ] item\nlast\n",
        );
        cx.simulate_keystrokes(f.window, "cmd-right");
        let text = editor_text(cx, &f);
        let mut seen = Vec::new();
        for _ in 0..6 {
            cx.simulate_keystrokes(f.window, "down");
            seen.push(editor_caret(cx, &f));
        }
        for c in &seen {
            assert!(text.is_char_boundary(*c), "{c}");
            // Never between the two stars of `**`, nor inside `- [ ]`.
            let inside = |needle: &str| {
                let s = text.find(needle).unwrap();
                *c > s && *c < s + needle.len()
            };
            assert!(!inside("**bold**") || *c >= text.find("**bold**").unwrap() + 2);
            assert!(!inside("- [ ] "), "caret {c} inside the task marker");
        }
        assert_eq!(
            *seen.last().unwrap(),
            text.len(),
            "Down on the last line goes to the end"
        );
        for _ in 0..8 {
            cx.simulate_keystrokes(f.window, "up");
        }
        assert_eq!(
            editor_caret(cx, &f),
            0,
            "Up on the first line goes to the start"
        );
    }

    #[gpui_kit::test]
    fn live_editor_open_close_and_flavour_switches_write_nothing(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le7", EDIT_NOTE);
        for mode in [
            EditMode::Source,
            EditMode::Blocks,
            EditMode::Live,
            EditMode::Source,
            EditMode::Live,
        ] {
            with_ws(cx, &f, |ws, window, cx| ws.set_edit_mode(mode, window, cx));
            cx.run_until_parked();
        }
        cx.simulate_keystrokes(f.window, "left right escape");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(saved(&f), EDIT_NOTE);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Clean);
            assert_eq!(ws.mode, Mode::Preview, "Escape leaves to Preview");
        });
    }

    #[gpui_kit::test]
    fn live_editor_keeps_text_and_caret_across_flavours(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le8", EDIT_NOTE);
        cx.simulate_keystrokes(f.window, "cmd-down up");
        let want = with_ws(cx, &f, |ws, _, cx| {
            let e = ws.live_editor.read(cx);
            e.text()[..e.caret()].to_string()
        });
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Source, window, cx)
        });
        cx.run_until_parked();
        let in_source = with_ws(cx, &f, |ws, _, cx| {
            let v = ws.editor.read(cx).value().to_string();
            v[..ws.editor.read(cx).cursor()].to_string()
        });
        assert_eq!(in_source, want, "same text before the caret in Source");
        cx.simulate_input(f.window, "S");
        with_ws(cx, &f, |ws, window, cx| {
            ws.set_edit_mode(EditMode::Live, window, cx)
        });
        cx.run_until_parked();
        assert!(
            editor_text(cx, &f).contains("S"),
            "Source edit shows in Live"
        );
        cx.simulate_input(f.window, "L");
        after_autosave_delay(cx);
        let out = saved(&f);
        assert!(
            out.contains("canvases:\n  d: {\"elements\":[]}"),
            "payload kept"
        );
        assert!(out.contains("SL"), "{out}");
    }

    #[gpui_kit::test]
    fn live_editor_follows_the_note_when_it_changes_under_it(cx: &mut TestAppContext) {
        let f = open_editor(cx, "le9", "one\ntwo\n");
        cx.simulate_keystrokes(f.window, "down");
        let caret = editor_caret(cx, &f);
        with_ws(cx, &f, |ws, window, cx| {
            ws.session.set_text("one\nTWO\nthree\n");
            cx.notify();
            let _ = window;
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "left");
        assert_eq!(editor_text(cx, &f), "one\nTWO\nthree\n");
        assert_eq!(editor_caret(cx, &f), caret - 1);
    }

    /// Per-keystroke cost of the live editor (typing through the input path,
    /// layout and paint of the test window). Run in debug on purpose:
    /// `PERF_SOURCE=1` runs the same loop in the Source editor for comparison.
    /// `GLYPHDEX_PERF_FILE=<note> cargo test -p glyphdex-app -- --ignored --nocapture perf_live`
    #[gpui_kit::test]
    #[ignore]
    fn perf_live_editor_keystroke(cx: &mut TestAppContext) {
        let synthetic: String = (0..1700)
            .map(|i| match i % 6 {
                0 => format!("## Heading {i}\n"),
                1 => format!("Some **bold** and *italic* text with a [[link|alias]] number {i}, long enough to wrap onto a second row when the pane is narrow.\n"),
                2 => format!("- [ ] task {i} #tag\n"),
                3 => "\n".to_string(),
                4 => format!("> quote {i}\n"),
                _ => format!("1. item {i}\n"),
            })
            .collect();
        let table: String = std::iter::once("| name | role | score |\n|:--|:-:|--:|\n".to_string())
            .chain((0..400).map(|i| format!("| row {i} | **bold** `c` [[l]] | {i} |\n")))
            .collect();
        let code: String = std::iter::once("```rust\n".to_string())
            .chain((0..800).map(|i| format!("    let value_{i}: u32 = {i}; // comment {i}\n")))
            .chain(["```\n".to_string()])
            .collect();
        let blocks = format!(
            "intro paragraph\n\n{table}\n> [!note] A callout\n> with a body\n\n{code}\nthe paragraph typed in\n"
        );
        let mut notes = vec![
            ("syn.md".to_string(), synthetic),
            ("blocks.md".to_string(), blocks.clone()),
        ];
        if let Some(p) = std::env::var_os("GLYPHDEX_PERF_FILE") {
            notes.push(("real.md".into(), fs::read_to_string(p).expect("perf file")));
        }
        // `PERF_POPUP=1`: 700 more notes in the dex and, after the plain loop,
        // a loop with the completion popup open (typing and deleting a letter
        // in `[[no`).
        let popup_mode = std::env::var_os("PERF_POPUP").is_some();
        let extra: Vec<(String, String)> = if popup_mode {
            (0..700)
                .map(|i| {
                    (
                        format!("Folder {}/note {i} about things.md", i % 20),
                        "x\n".into(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        for (name, text) in notes {
            let mut files: Vec<(&str, &str)> = vec![(name.as_str(), text.as_str())];
            files.extend(extra.iter().map(|(n, t)| (n.as_str(), t.as_str())));
            let f = setup(cx, "perf", &files);
            with_ws(cx, &f, |ws, window, cx| {
                if std::env::var_os("PERF_SOURCE").is_some() {
                    ws.config.edit_mode = EditMode::Source;
                }
                let at = ws.files.iter().position(|f| f.rel == name).expect("note");
                ws.open(at, window, cx);
                ws.toggle_mode(window, cx);
            });
            cx.run_until_parked();
            // Middle of the note, so scrolling and caret lines are real. The
            // blocks note is typed in at its last paragraph, below a table and
            // a 800-line code block (both drawn).
            if name == "blocks.md" {
                cx.simulate_keystrokes(f.window, "cmd-down up end");
            } else {
                cx.simulate_keystrokes(f.window, "down down down down down down down down");
            }
            cx.run_until_parked();
            // Steady state: the first frames after opening measure the lines
            // off screen (a 2 ms budget per frame); typing comes after that.
            if std::env::var_os("PERF_SOURCE").is_none() {
                for _ in 0..2000 {
                    if with_ws(cx, &f, |ws, _, cx| ws.live_editor.read(cx).measured()) {
                        break;
                    }
                    cx.update_window(f.window, |_, window, _| window.refresh())
                        .unwrap();
                    cx.run_until_parked();
                }
            }
            let n = 40;
            let t = std::time::Instant::now();
            for _ in 0..n {
                cx.simulate_input(f.window, "x");
                cx.run_until_parked();
            }
            let per = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            eprintln!(
                "PERF {name}: {} KB, {per:.2} ms per keystroke",
                text.len() / 1024
            );
            if popup_mode {
                cx.simulate_keystrokes(f.window, "enter");
                // Without a popup: the same letter and Backspace in prose.
                cx.simulate_input(f.window, "no");
                let t = std::time::Instant::now();
                for _ in 0..n / 2 {
                    cx.simulate_input(f.window, "t");
                    cx.run_until_parked();
                    cx.simulate_keystrokes(f.window, "backspace");
                    cx.run_until_parked();
                }
                let base = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
                eprintln!("PERF-NOPOPUP {name}: {base:.2} ms per keystroke (letter + Backspace)");
                cx.simulate_keystrokes(f.window, "backspace backspace");
                cx.simulate_input(f.window, "[[no");
                cx.run_until_parked();
                let open = popup(cx, &f).is_some();
                let t = std::time::Instant::now();
                for _ in 0..n / 2 {
                    cx.simulate_input(f.window, "t");
                    cx.run_until_parked();
                    cx.simulate_keystrokes(f.window, "backspace");
                    cx.run_until_parked();
                }
                let per = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
                eprintln!(
                    "PERF-POPUP {name}: popup open={open}, {per:.2} ms per keystroke (700 notes)"
                );
            }
        }
    }

    // ----- the live editor, phase 2 -----------------------------------------

    fn draw(cx: &mut TestAppContext, f: &Fixture) {
        cx.update_window(f.window, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
    }

    fn live_editor(cx: &mut TestAppContext, f: &Fixture) -> Entity<LiveEditor> {
        with_ws(cx, f, |ws, _, _| ws.live_editor.clone())
    }

    /// Open `note` in the live editor with the caret at the end (so every
    /// line before it is rendered) and drawn once.
    fn open_drawn(cx: &mut TestAppContext, name: &str, files: &[(&str, &str)]) -> Fixture {
        let f = setup(cx, name, files);
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-down");
        draw(cx, &f);
        draw(cx, &f);
        f
    }

    #[gpui_kit::test]
    fn switching_tabs_keeps_each_notes_scroll_and_a_note_opens_once(cx: &mut TestAppContext) {
        let long: String = (0..400).map(|i| format!("line {i}\n")).collect();
        let f = open_drawn(cx, "tabscroll", &[("a.md", &long), ("b.md", &long)]);
        let ed = live_editor(cx, &f);
        cx.simulate_keystrokes(f.window, "cmd-up");
        for _ in 0..20 {
            cx.simulate_keystrokes(f.window, "pagedown");
            draw(cx, &f);
        }
        let a_scroll = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert!(a_scroll > px(100.0), "scrolled down: {a_scroll:?}");
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_in_new_tab("b.md", window, cx);
        });
        for _ in 0..3 {
            draw(cx, &f);
        }
        let b_scroll = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert!(b_scroll < a_scroll, "the other note starts at its top");
        // Selecting a note that is open in another tab focuses that tab.
        with_ws(cx, &f, |ws, window, cx| {
            ws.open_path("a.md", window, cx);
            assert_eq!(ws.tabs.len(), 2, "no second copy of a.md");
            assert_eq!(ws.tabs.active(), 0);
            assert_eq!(ws.session.rel.as_deref(), Some("a.md"));
        });
        for _ in 0..3 {
            draw(cx, &f);
        }
        let back = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert_eq!(back, a_scroll, "a.md is where it was left");
    }

    #[gpui_kit::test]
    fn the_live_editor_scrollbar_handle_scrolls_and_the_outline_follows(cx: &mut TestAppContext) {
        let mut note = String::from("# Top\n");
        for i in 0..300 {
            note.push_str(&format!("line {i}\n"));
            if i == 150 {
                note.push_str("## Middle\n");
            }
        }
        let f = open_drawn(cx, "outline1", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        let mirror = cx.update(|cx| ed.read(cx).mirror());
        let (_, max) = mirror.scroll_and_max();
        assert!(max > px(500.0), "content is taller than the view: {max:?}");
        // What a thumb drag does: set the offset through the handle.
        use gpui_kit::component::scroll::ScrollbarHandle as _;
        mirror.set_offset(point(px(0.0), px(-200.0)));
        draw(cx, &f);
        assert_eq!(cx.update(|cx| ed.read(cx).scroll_for_test()), px(200.0));
        // The heading offsets come from the laid out lines.
        let hs = crate::outline::headings(&note);
        let mid = mirror.line_top(hs[1].line).expect("laid out");
        assert!(mid > px(1000.0), "{mid:?}");
        // Clicking the outline entry scrolls the editor there.
        with_ws(cx, &f, |ws, _, cx| ws.scroll_note_to(f32::from(mid), cx));
        draw(cx, &f);
        let got = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert!(
            (f32::from(got) - (f32::from(mid) - 8.0)).abs() < 1.0,
            "{got:?}"
        );
    }

    /// Eight sections of thirty paragraphs, and a note linking to it so the
    /// page carries a "Linked from" block the markdown does not contain.
    fn sectioned_note() -> String {
        let mut note = String::from("---\ntitle: Long\ntags: [a]\n---\n\n");
        for s in 0..8 {
            note.push_str(&format!("## Section {s}\n\n"));
            note.push_str("```rust\nlet a = 1;\n# not a heading\n```\n\n- one\n- two\n\n");
            for i in 0..30 {
                note.push_str(&format!("Paragraph {s}-{i}\n\n"));
            }
        }
        note
    }

    /// The spy's view of the page: the active heading and whether the tooltip
    /// is up, read after a frame.
    fn spy_now(cx: &mut TestAppContext, f: &Fixture) -> (Option<usize>, Option<String>, bool) {
        with_ws(cx, f, |ws, _, cx| {
            let s = ws.outline_spy(cx).expect("spy");
            let at = crate::outline::active(&s.offsets, s.scroll, s.max_scroll);
            let tip = {
                let t = ws.scroll_tip.borrow();
                let now = std::time::Instant::now();
                match (t.burst(), t.last()) {
                    (Some(b), Some(l)) => {
                        crate::outline::tip_alpha((now - b).as_secs_f32(), (now - l).as_secs_f32())
                            > 0.0
                    }
                    _ => false,
                }
            };
            (at, at.map(|i| s.headings[i].text.clone()), tip)
        })
    }

    /// Scroll to `y`, drawing a frame after a short pause, the way a wheel
    /// delivers several events.
    fn scroll_with(cx: &mut TestAppContext, f: &Fixture, set: &dyn Fn(&mut TestAppContext, f32)) {
        for y in [900.0, 1000.0, 1100.0] {
            set(cx, y);
            draw(cx, f);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }

    #[gpui_kit::test]
    fn preview_spy_follows_the_scroll_and_the_tooltip_fades(cx: &mut TestAppContext) {
        let note = sectioned_note();
        let f = setup(
            cx,
            "spy-preview",
            &[("n.md", &note), ("m.md", "see [[n]]\n")],
        );
        with_ws(cx, &f, |ws, window, cx| ws.open_path("n.md", window, cx));
        for _ in 0..3 {
            draw(cx, &f);
        }
        let handle = with_ws(cx, &f, |ws, _, _| ws.preview_scroll.clone());
        assert_eq!(spy_now(cx, &f).0, None, "above the first heading");
        // Scroll to the middle of the fourth section.
        let offsets = with_ws(cx, &f, |ws, _, cx| ws.outline_spy(cx).unwrap().offsets);
        let mid = (offsets[3] + offsets[4]) / 2.0;
        assert!(
            offsets[3] > 1000.0 && offsets[3] < offsets[4],
            "{offsets:?}"
        );
        let h = handle.clone();
        scroll_with(cx, &f, &move |_, y| {
            h.set_offset(point(px(0.0), px(-(mid - 200.0 + y / 10.0))))
        });
        let (at, text, tip) = spy_now(cx, &f);
        assert_eq!(text.as_deref(), Some("Section 3"), "active {at:?}");
        assert!(tip, "the tooltip is up while the note scrolls");
        std::thread::sleep(std::time::Duration::from_millis(1400));
        draw(cx, &f);
        assert!(!spy_now(cx, &f).2, "the tooltip faded out");
        // A real wheel event reaches the tooltip without any help from us.
        cx.update_window(f.window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: point(px(700.0), px(500.0)),
                    delta: ScrollDelta::Pixels(point(px(0.0), px(-300.0))),
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(60));
        draw(cx, &f);
        assert!(spy_now(cx, &f).2, "a wheel event raises the tooltip");
    }

    #[gpui_kit::test]
    fn live_editor_spy_follows_the_scroll_and_the_tooltip_fades(cx: &mut TestAppContext) {
        let note = sectioned_note();
        let f = open_drawn(cx, "spy-live", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        let mirror = cx.update(|cx| ed.read(cx).mirror());
        use gpui_kit::component::scroll::ScrollbarHandle as _;
        let offsets = with_ws(cx, &f, |ws, _, cx| ws.outline_spy(cx).unwrap().offsets);
        assert!(
            offsets[3] > 1000.0 && offsets[3] < offsets[4],
            "{offsets:?}"
        );
        let mid = (offsets[3] + offsets[4]) / 2.0;
        let m = mirror.clone();
        scroll_with(cx, &f, &move |_, y| {
            m.set_offset(point(px(0.0), px(-(mid - 200.0 + y / 10.0))))
        });
        let (at, text, tip) = spy_now(cx, &f);
        assert_eq!(text.as_deref(), Some("Section 3"), "active {at:?}");
        assert!(tip, "the tooltip is up while the note scrolls");
        std::thread::sleep(std::time::Duration::from_millis(1400));
        draw(cx, &f);
        assert!(!spy_now(cx, &f).2, "the tooltip faded out");
        // A real wheel event reaches the tooltip without any help from us.
        cx.update_window(f.window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: point(px(700.0), px(500.0)),
                    delta: ScrollDelta::Pixels(point(px(0.0), px(-300.0))),
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(60));
        draw(cx, &f);
        assert!(spy_now(cx, &f).2, "a wheel event raises the tooltip");
    }

    #[gpui_kit::test]
    fn the_outline_is_collapsed_by_default_and_takes_no_room(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "outline2", &[("n.md", "# A\ntext\n## B\nmore\n")]);
        with_ws(cx, &f, |ws, window, cx| {
            assert!(!ws.outline_panel.open);
            assert!(
                ws.render_outline(window, cx).is_none(),
                "no panel, no handle"
            );
            ws.outline_panel.toggle();
            ws.outline_panel.toggle();
            assert!(ws.render_outline(window, cx).is_none());
        });
    }

    #[gpui_kit::test]
    fn live_editor_enter_tab_and_backspace_follow_the_list(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "le10", &[("n.md", "- one\n")]);
        cx.simulate_keystrokes(f.window, "up end enter");
        cx.simulate_input(f.window, "two");
        cx.simulate_keystrokes(f.window, "tab enter");
        cx.simulate_input(f.window, "deep");
        assert_eq!(editor_text(cx, &f), "- one\n  - two\n  - deep\n");
        // Shift+Tab outdents; Enter on an empty item ends the list.
        cx.simulate_keystrokes(f.window, "shift-tab enter enter");
        cx.simulate_input(f.window, "para");
        assert_eq!(editor_text(cx, &f), "- one\n  - two\n- deep\npara\n");
        // Backspace right after a marker removes it; one undo puts it back.
        cx.simulate_keystrokes(f.window, "up home right right backspace");
        assert_eq!(editor_text(cx, &f), "- one\n  - two\ndeep\npara\n");
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "- one\n  - two\n- deep\npara\n");
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "- one\n  - two\n- deep\npara\n");
    }

    #[gpui_kit::test]
    fn live_editor_numbers_tasks_and_quotes_continue(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "le11", &[("n.md", "1. a\n- [x] t\n> q\n")]);
        cx.simulate_keystrokes(f.window, "cmd-up end enter");
        cx.simulate_input(f.window, "b");
        cx.simulate_keystrokes(f.window, "down end enter");
        cx.simulate_input(f.window, "u");
        cx.simulate_keystrokes(f.window, "down end enter");
        cx.simulate_input(f.window, "r");
        assert_eq!(
            editor_text(cx, &f),
            "1. a\n2. b\n- [x] t\n- [ ] u\n> q\n> r\n"
        );
    }

    #[gpui_kit::test]
    fn live_editor_enter_keeps_a_crlf_file_crlf(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "le12", &[("n.md", "- one\r\nplain\r\n")]);
        cx.simulate_keystrokes(f.window, "cmd-up end enter");
        cx.simulate_input(f.window, "two");
        cx.simulate_keystrokes(f.window, "down end enter");
        cx.simulate_input(f.window, "x");
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "- one\r\n- two\r\nplain\r\nx\r\n");
    }

    #[gpui_kit::test]
    fn clicking_a_rendered_checkbox_toggles_the_task_like_the_preview(cx: &mut TestAppContext) {
        let note = "intro\n- [ ] one\n- plain bullet\n- [x] two \u{2705} 2020-01-01\n\nend\n";
        let f = open_drawn(cx, "le13", &[("n.md", note)]);
        let ed = live_editor(cx, &f);
        let caret = cx.update(|cx| ed.read(cx).caret());
        let click = |cx: &mut TestAppContext, at: Point<Pixels>| {
            let mut v = VisualTestContext::from_window(f.window, cx);
            v.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            v.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
            cx.run_until_parked();
        };
        // Tick the first task: [x] and today's done date, caret untouched.
        let p = cx
            .update(|cx| ed.read(cx).checkbox_point_for_test(1))
            .expect("checkbox drawn");
        click(cx, p);
        let today = Local::now().date_naive();
        assert_eq!(
            editor_text(cx, &f),
            note.replace("- [ ] one", &format!("- [x] one \u{2705} {today}"))
        );
        let moved = cx.update(|cx| ed.read(cx).caret());
        assert_eq!(
            moved,
            caret + format!(" \u{2705} {today}").len(),
            "the caret keeps its place in the text"
        );
        // One undo step puts it back.
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), note);
        // Unticking the other one removes its done date.
        draw(cx, &f);
        let p = cx
            .update(|cx| ed.read(cx).checkbox_point_for_test(3))
            .expect("checkbox drawn");
        click(cx, p);
        assert_eq!(
            editor_text(cx, &f),
            note.replace("- [x] two \u{2705} 2020-01-01", "- [ ] two")
        );
        after_autosave_delay(cx);
        assert_eq!(
            saved(&f),
            note.replace("- [x] two \u{2705} 2020-01-01", "- [ ] two")
        );
    }

    #[gpui_kit::test]
    fn ticking_a_checkbox_far_from_the_caret_keeps_the_view_in_place(cx: &mut TestAppContext) {
        let mut note: String = (0..400).map(|i| format!("line {i}\n")).collect();
        note.push_str("- [ ] the task\nend\n");
        let f = open_drawn(cx, "le13b", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        // Scroll to the end, with the caret left at the top of the note.
        cx.simulate_keystrokes(f.window, "cmd-up");
        draw(cx, &f);
        for _ in 0..40 {
            cx.simulate_keystrokes(f.window, "pagedown");
            draw(cx, &f);
        }
        for _ in 0..30 {
            draw(cx, &f);
        }
        cx.update(|cx| ed.update(cx, |e, cx| e.set_caret_for_test(0, cx)));
        draw(cx, &f);
        let before = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert!(before > px(100.0), "scrolled down: {before:?}");
        let p = cx
            .update(|cx| ed.read(cx).checkbox_point_for_test(400))
            .expect("the task is on screen");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        for _ in 0..4 {
            draw(cx, &f);
        }
        assert!(editor_text(cx, &f).contains("- [x] the task"), "ticked");
        let after = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert_eq!(after, before, "the view did not jump to the caret");
    }

    #[gpui_kit::test]
    fn a_bullet_is_not_clickable_and_a_click_on_it_places_the_caret(cx: &mut TestAppContext) {
        let note = "intro\n- plain bullet\n\nend\n";
        let f = open_drawn(cx, "le14", &[("n.md", note)]);
        let ed = live_editor(cx, &f);
        let at = note.find("plain").unwrap();
        let p = cx
            .update(|cx| ed.read(cx).point_for_test(at))
            .expect("drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(editor_text(cx, &f), note);
        let caret = cx.update(|cx| ed.read(cx).caret());
        assert!(
            caret >= at - 2 && caret <= at + 3,
            "caret {caret} near the text"
        );
    }

    #[gpui_kit::test]
    fn cmd_click_opens_a_wikilink_and_a_plain_click_only_places_the_caret(cx: &mut TestAppContext) {
        let a = "see [[b]] and [[Missing]] and [web](https://example.com/x)\n\nend\n";
        let f = open_drawn(cx, "le15", &[("a.md", a), ("b.md", "the b note\n")]);
        let ed = live_editor(cx, &f);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::<LiveEvent>::new()));
        let _sub = cx.update(|cx| {
            let events = events.clone();
            cx.subscribe(&ed, move |_, e: &LiveEvent, _| {
                events.borrow_mut().push(e.clone())
            })
        });
        let at_b = a.find("[[b]]").unwrap() + 2;
        let p = cx
            .update(|cx| ed.read(cx).point_for_test(at_b))
            .expect("drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        // Plain click: caret only.
        v.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert!(events.borrow().is_empty(), "{:?}", events.borrow());
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.rel.as_deref(), Some("a.md"))
        });
        // Cmd+click on the web link: an event with the address.
        draw(cx, &f);
        let at_w = a.find("web]").unwrap();
        cx.simulate_keystrokes(f.window, "cmd-down");
        draw(cx, &f);
        let pw = cx
            .update(|cx| ed.read(cx).point_for_test(at_w))
            .expect("drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(pw, MouseButton::Left, Modifiers::command());
        v.simulate_mouse_up(pw, MouseButton::Left, Modifiers::command());
        cx.run_until_parked();
        assert_eq!(
            events.borrow().last(),
            Some(&LiveEvent::OpenLink(
                glyphdex_live::markdown::LinkTarget::Url("https://example.com/x".into())
            ))
        );
        // Cmd+click on the wikilink opens that note.
        draw(cx, &f);
        let pb = cx
            .update(|cx| ed.read(cx).point_for_test(at_b))
            .expect("drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(pb, MouseButton::Left, Modifiers::command());
        v.simulate_mouse_up(pb, MouseButton::Left, Modifiers::command());
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(
                ws.session.rel.as_deref(),
                Some("b.md"),
                "the wikilink opened its note"
            );
            assert_eq!(ws.tabs.len(), 2, "in a new tab, a.md stays open");
            assert_eq!(ws.tabs.paths().collect::<Vec<_>>(), ["a.md", "b.md"]);
        });
        assert_eq!(editor_text(cx, &f), "the b note\n");
    }

    #[gpui_kit::test]
    fn the_pointer_is_a_hand_over_a_link_only_while_cmd_is_held(cx: &mut TestAppContext) {
        let a = "see [[b]] and plain\n\nend\n";
        let f = open_drawn(cx, "le22", &[("a.md", a), ("b.md", "b\n")]);
        let ed = live_editor(cx, &f);
        let on_link = cx
            .update(|cx| ed.read(cx).point_for_test(a.find("[[b]]").unwrap() + 2))
            .expect("drawn");
        let off_link = cx
            .update(|cx| ed.read(cx).point_for_test(a.find("plain").unwrap()))
            .expect("drawn");
        let hover = |cx: &mut TestAppContext| cx.update(|cx| ed.read(cx).link_hover_for_test());
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_move(on_link, None, Modifiers::default());
        assert!(!hover(cx), "no Cmd: the I-beam");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_move(on_link, None, Modifiers::command());
        assert!(hover(cx), "Cmd over a link: the hand");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_move(off_link, None, Modifiers::command());
        assert!(!hover(cx), "Cmd over plain text: the I-beam");
    }

    #[gpui_kit::test]
    fn a_wrapped_list_item_hangs_its_text(cx: &mut TestAppContext) {
        let long = "word ".repeat(120);
        let note = format!("intro\n\n- {long}\n1. {long}\n- [ ] {long}\n\nend\n");
        let f = open_drawn(cx, "le16", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        for li in [2, 3, 4] {
            let (indent, start, inside, left, rows) = cx
                .update(|cx| ed.read(cx).hang_probe_for_test(li))
                .expect("line drawn and wrapped");
            assert!(rows >= 2, "line {li} wraps");
            assert!(
                f32::from(indent) > 4.0,
                "line {li} has a marker width: {indent:?}"
            );
            assert_eq!(
                inside, start,
                "line {li}: the text of the wrapped row starts at the indent"
            );
            assert_eq!(
                left, start,
                "line {li}: left of the indent is the row start"
            );
        }
    }

    #[gpui_kit::test]
    fn inline_markers_hide_across_a_line_break_in_the_live_editor(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "le17", &[("n.md", "a **bold\nstill** b\n\nend\n")]);
        let ed = live_editor(cx, &f);
        let shown = cx.update(|cx| ed.read(cx).shown_lines_for_test());
        assert_eq!(shown[..2], ["a bold".to_string(), "still b".to_string()]);
    }

    #[gpui_kit::test]
    fn page_keys_move_by_a_viewport_and_keep_the_caret_in_view(cx: &mut TestAppContext) {
        let note: String = (0..300).map(|i| format!("line {i}\n")).collect();
        let f = open_drawn(cx, "le18", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        cx.simulate_keystrokes(f.window, "cmd-up");
        draw(cx, &f);
        cx.simulate_keystrokes(f.window, "pagedown");
        draw(cx, &f);
        let first = cx.update(|cx| ed.read(cx).caret());
        let line = note[..first].matches('\n').count();
        assert!((8..120).contains(&line), "one page down is line {line}");
        assert!(
            cx.update(|cx| ed.read(cx).scroll_for_test()) > px(0.0),
            "the view followed"
        );
        cx.simulate_keystrokes(f.window, "pagedown pageup");
        draw(cx, &f);
        let back = cx.update(|cx| ed.read(cx).caret());
        assert_eq!(back, first, "page up undoes page down");
        cx.simulate_keystrokes(f.window, "shift-pagedown");
        let sel = cx.update(|cx| ed.read(cx).selection_for_test());
        assert!(sel.anchor == first && sel.head > first);
    }

    #[gpui_kit::test]
    fn dragging_past_the_bottom_edge_scrolls_and_extends_the_selection(cx: &mut TestAppContext) {
        let note: String = (0..300).map(|i| format!("line {i}\n")).collect();
        let f = open_drawn(cx, "le19", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        cx.simulate_keystrokes(f.window, "cmd-up");
        draw(cx, &f);
        let b = cx
            .update(|cx| ed.read(cx).bounds_for_test())
            .expect("bounds");
        let start = cx
            .update(|cx| ed.read(cx).point_for_test(0))
            .expect("drawn");
        let outside = point(start.x + px(20.0), b.bottom() + px(30.0));
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
        for _ in 0..30 {
            draw(cx, &f);
        }
        let scrolled = cx.update(|cx| ed.read(cx).scroll_for_test());
        assert!(
            scrolled > px(100.0),
            "the view scrolled by itself: {scrolled:?}"
        );
        let sel = cx.update(|cx| ed.read(cx).selection_for_test());
        let lines = note[..sel.head].matches('\n').count();
        assert!(lines > 10, "the selection follows the scroll: line {lines}");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    }

    #[gpui_kit::test]
    fn the_caret_blinks_when_idle_and_is_solid_after_input(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "le20", &[("n.md", "text\n")]);
        let ed = live_editor(cx, &f);
        assert!(cx.update(|cx| ed.read(cx).caret_visible()));
        // An inactive window does not blink (the caret is not drawn there).
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            assert!(cx.update(|cx| ed.read(cx).caret_visible()));
        }
        cx.update_window(f.window, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        // Idle: it toggles every 500 ms.
        let mut seen = std::collections::HashSet::new();
        for _ in 0..6 {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            seen.insert(cx.update(|cx| ed.read(cx).caret_visible()));
        }
        assert_eq!(seen.len(), 2, "it was both on and off while idle");
        // Typing makes it solid, and it stays so while keys keep coming.
        cx.simulate_input(f.window, "x");
        assert!(cx.update(|cx| ed.read(cx).caret_visible()));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert!(
            cx.update(|cx| ed.read(cx).caret_visible()),
            "solid right after typing"
        );
    }

    #[gpui_kit::test]
    fn live_editor_typing_in_a_big_note_keeps_the_rest_intact(cx: &mut TestAppContext) {
        // The slot bookkeeping after an edit must not scramble other lines:
        // type in the middle of a long note and compare the drawn lines with
        // a fresh editor on the same text.
        let note: String = (0..200)
            .map(|i| match i % 4 {
                0 => format!("## H{i}\n"),
                1 => format!("para **b{i}** and [[l{i}]]\ncontinued *i{i}*\n"),
                2 => format!("- [ ] t{i}\n"),
                _ => "\n".into(),
            })
            .collect();
        let f = open_drawn(cx, "le21", &[("n.md", &note)]);
        let ed = live_editor(cx, &f);
        cx.simulate_keystrokes(f.window, "cmd-up");
        for _ in 0..40 {
            cx.simulate_keystrokes(f.window, "down");
        }
        cx.simulate_input(f.window, "ZZ");
        cx.simulate_keystrokes(f.window, "enter backspace");
        for _ in 0..4 {
            draw(cx, &f);
        }
        let live = cx.update(|cx| ed.read(cx).shown_lines_for_test());
        let text = editor_text(cx, &f);
        // A fresh Workspace on the final text shows the same lines.
        let g = open_drawn(cx, "le21b", &[("n.md", &text)]);
        let ed2 = live_editor(cx, &g);
        cx.simulate_keystrokes(g.window, "cmd-up");
        for _ in 0..40 {
            cx.simulate_keystrokes(g.window, "down");
        }
        for _ in 0..4 {
            draw(cx, &g);
        }
        let fresh = cx.update(|cx| ed2.read(cx).shown_lines_for_test());
        // The last row may differ (the two scrolled by a few pixels).
        let k = live.len().min(fresh.len()) - 1;
        assert!(k > 20);
        assert_eq!(live[..k], fresh[..k]);
    }

    /// Every note of a vault opens in the live editor without being touched:
    /// the editor text, joined with the hidden payload, is the file; nothing
    /// is marked edited or written; drawing and analysing every line does not
    /// panic. Run on a COPY of a vault:
    /// `GLYPHDEX_VAULT=/path cargo test -p glyphdex-app -- --ignored every_real_note_opens_unchanged`
    #[gpui_kit::test]
    #[ignore]
    fn every_real_note_opens_unchanged_in_the_live_editor(cx: &mut TestAppContext) {
        let Some(root) = std::env::var_os("GLYPHDEX_VAULT") else {
            return;
        };
        let vault = Vault::open(&root).expect("open vault");
        let n = sorted_files(&vault).len();
        assert!(n > 0);
        cx.update(gpui_kit::init);
        cx.update(bind_keys);
        let (window, ws) = cx.update(|cx| {
            let mut ws = None;
            let w = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let e = cx.new(|cx| Workspace::new(Some(vault), None, false, window, cx));
                ws = Some(e.clone());
                e
            })
            .expect("open test window");
            (w.0, ws.expect("workspace built"))
        });
        let f = Fixture {
            dir: std::env::temp_dir().join("glyphdex-unused"),
            window,
            ws,
        };
        for i in 0..n {
            let (rel, disk) = with_ws(cx, &f, |ws, window, cx| {
                ws.open(i, window, cx);
                ws.toggle_mode(window, cx);
                let rel = ws.session.rel.clone().expect("a file");
                let disk = ws.vault.as_ref().unwrap().read(&rel).unwrap();
                (rel, disk)
            });
            cx.run_until_parked();
            for _ in 0..3 {
                draw(cx, &f);
            }
            // Move through the note, so lines turn raw and rendered.
            cx.simulate_keystrokes(f.window, "pagedown pagedown cmd-down cmd-up");
            draw(cx, &f);
            with_ws(cx, &f, |ws, _, cx| {
                let view = ws.live_editor.read(cx).text().to_string();
                assert_eq!(
                    edit_view::join(&view, ws.hidden.as_ref()),
                    disk,
                    "{rel}: the editor text is not the file"
                );
                assert_eq!(ws.session.text, disk, "{rel}: the session changed");
                assert_eq!(ws.session.state, SaveState::Clean, "{rel}");
            });
        }
        eprintln!("live editor opened {n} notes unchanged");
    }

    // ----- the live editor, phase 3 (blocks) --------------------------------

    const BLOCK_NOTE: &str = "intro\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nlet x = 1;\nlet y = 2;\n```\n\n> [!note] T\n> body\n\nlast\n";

    fn caret_line(cx: &mut TestAppContext, f: &Fixture) -> usize {
        let (text, caret) = with_ws(cx, f, |ws, _, cx| {
            let e = ws.live_editor.read(cx);
            (e.text().to_string(), e.caret())
        });
        text[..caret].matches('\n').count()
    }

    fn kinds(cx: &mut TestAppContext, f: &Fixture) -> Vec<(usize, &'static str)> {
        let ed = live_editor(cx, f);
        cx.update(|cx| ed.read(cx).lines_for_test())
            .into_iter()
            .map(|(i, k, _, _)| (i, k))
            .collect()
    }

    fn kind_of(cx: &mut TestAppContext, f: &Fixture, line: usize) -> &'static str {
        kinds(cx, f)
            .into_iter()
            .find(|(i, _)| *i == line)
            .map_or("offscreen", |(_, k)| k)
    }

    #[gpui_kit::test]
    fn blocks_render_when_the_caret_is_outside_and_flip_raw_when_it_enters(
        cx: &mut TestAppContext,
    ) {
        let f = open_drawn(cx, "bl1", &[("n.md", BLOCK_NOTE)]);
        // Caret at the end: the table, the code and the callout are drawn.
        for (line, want) in [
            (2, "block"),
            (3, "member"),
            (4, "member"),
            (6, "block"),
            (7, "member"),
            (9, "member"),
            (11, "block"),
            (12, "member"),
            (14, "text"),
        ] {
            assert_eq!(
                kind_of(cx, &f, line),
                want,
                "line {line} with the caret at the end"
            );
        }
        // Down from the blank line above the table enters it at its header.
        cx.simulate_keystrokes(f.window, "cmd-up down down");
        draw(cx, &f);
        assert_eq!(caret_line(cx, &f), 2);
        for line in 2..=4 {
            assert_eq!(
                kind_of(cx, &f, line),
                "text",
                "the table is raw at line {line}"
            );
        }
        assert_eq!(kind_of(cx, &f, 6), "block", "the other blocks stay drawn");
        // Moving through it stays inside, then leaves and it is drawn again.
        cx.simulate_keystrokes(f.window, "down down");
        assert_eq!(caret_line(cx, &f), 4);
        cx.simulate_keystrokes(f.window, "down");
        draw(cx, &f);
        assert_eq!(caret_line(cx, &f), 5);
        assert_eq!(kind_of(cx, &f, 2), "block");
        // Down into the code lands on its first code line, not on the fence.
        cx.simulate_keystrokes(f.window, "down");
        draw(cx, &f);
        assert_eq!(caret_line(cx, &f), 7);
        assert_eq!(
            kind_of(cx, &f, 6),
            "text",
            "the fences show while the caret is inside"
        );
        // Up into the callout from below lands on its last line.
        cx.simulate_keystrokes(f.window, "cmd-down up up up");
        draw(cx, &f);
        assert_eq!(caret_line(cx, &f), 12);
        assert_eq!(kind_of(cx, &f, 11), "text");
        // Up into the code from below lands on its last code line.
        cx.simulate_keystrokes(
            f.window,
            "cmd-up down down down down down down down down down",
        );
        assert_eq!(caret_line(cx, &f), 10);
        cx.simulate_keystrokes(f.window, "up");
        assert_eq!(caret_line(cx, &f), 8);
        // None of this was an edit.
        assert_eq!(editor_text(cx, &f), BLOCK_NOTE);
        after_autosave_delay(cx);
        assert_eq!(saved(&f), BLOCK_NOTE);
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Clean)
        });
    }

    #[gpui_kit::test]
    fn clicking_a_rendered_block_puts_the_caret_in_it_and_shows_its_source(
        cx: &mut TestAppContext,
    ) {
        let f = open_drawn(cx, "bl2", &[("n.md", BLOCK_NOTE)]);
        let ed = live_editor(cx, &f);
        let p = cx
            .update(|cx| ed.read(cx).block_point_for_test(6))
            .expect("code drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        draw(cx, &f);
        let line = caret_line(cx, &f);
        assert!(
            (7..=8).contains(&line),
            "the caret is on a code line: {line}"
        );
        assert_eq!(kind_of(cx, &f, 6), "text", "the code block is raw now");
        assert_eq!(editor_text(cx, &f), BLOCK_NOTE);
        // Select all: every block is raw, and copying gives the whole text.
        cx.simulate_keystrokes(f.window, "cmd-a cmd-c");
        draw(cx, &f);
        for line in [2, 6, 11] {
            assert_eq!(
                kind_of(cx, &f, line),
                "text",
                "line {line} under a selection"
            );
        }
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some(BLOCK_NOTE)
        );
    }

    #[gpui_kit::test]
    fn typing_below_a_table_saves_exact_bytes(cx: &mut TestAppContext) {
        let note = "| a | b |\n|---|---|\n| 1 | 2 |\n\npara\n";
        let f = open_drawn(cx, "bl3", &[("n.md", note)]);
        cx.simulate_keystrokes(f.window, "cmd-down up end");
        cx.simulate_input(f.window, "!");
        after_autosave_delay(cx);
        assert_eq!(saved(&f), "| a | b |\n|---|---|\n| 1 | 2 |\n\npara!\n");
        // The table was never reformatted.
        assert_eq!(kind_of(cx, &f, 0), "block");
    }

    #[gpui_kit::test]
    fn tab_moves_between_table_cells_and_format_table_is_only_on_request(cx: &mut TestAppContext) {
        let note = "| a | b |\n|---|---|\n| 1 | 2 |\n\nend\n";
        let f = open_drawn(cx, "bl4", &[("n.md", note)]);
        cx.simulate_keystrokes(f.window, "cmd-up");
        assert_eq!(editor_caret(cx, &f), 0);
        cx.simulate_keystrokes(f.window, "tab");
        assert_eq!(editor_caret(cx, &f), 6, "from a to b");
        cx.simulate_keystrokes(f.window, "tab");
        assert_eq!(
            editor_caret(cx, &f),
            note.find('1').unwrap(),
            "to the next row, over the delimiter"
        );
        cx.simulate_keystrokes(f.window, "shift-tab");
        assert_eq!(editor_caret(cx, &f), 6);
        // Typing in a cell does not reformat the table.
        cx.simulate_input(f.window, "long");
        assert_eq!(
            editor_text(cx, &f),
            "| a | longb |\n|---|---|\n| 1 | 2 |\n\nend\n"
        );
        // On request: Cmd+Alt+F pads the pipes; one undo step.
        cx.simulate_keystrokes(f.window, "cmd-alt-f");
        assert_eq!(
            editor_text(cx, &f),
            "| a   | longb |\n| --- | ----- |\n| 1   | 2     |\n\nend\n"
        );
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(
            editor_text(cx, &f),
            "| a | longb |\n|---|---|\n| 1 | 2 |\n\nend\n"
        );
    }

    #[gpui_kit::test]
    fn a_foldable_callout_folds_and_unfolds_on_a_click_on_its_title(cx: &mut TestAppContext) {
        let note = "> [!note]- Folded\n> line one\n> line two\n\nend\n";
        let f = open_drawn(cx, "bl5", &[("n.md", note)]);
        let ed = live_editor(cx, &f);
        let height = |cx: &mut TestAppContext| {
            cx.update(|cx| ed.read(cx).lines_for_test())
                .into_iter()
                .find(|(i, _, _, _)| *i == 0)
                .map(|(_, _, t, h)| (t, h))
                .unwrap()
        };
        let (top, folded_h) = height(cx);
        let click_title = |cx: &mut TestAppContext, top: Pixels| {
            let p = cx.update(|cx| ed.read(cx).block_point_for_test(0)).unwrap();
            let at = point(p.x, top + px(16.0));
            let mut v = VisualTestContext::from_window(f.window, cx);
            v.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            v.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
            cx.run_until_parked();
            draw(cx, &f);
        };
        click_title(cx, top);
        let (top, open_h) = height(cx);
        assert!(
            open_h > folded_h + px(20.0),
            "unfolded is taller: {open_h:?} vs {folded_h:?}"
        );
        assert_eq!(
            kind_of(cx, &f, 0),
            "block",
            "a click on the title is not a caret move"
        );
        click_title(cx, top);
        assert_eq!(height(cx).1, folded_h, "folded again");
        assert_eq!(editor_text(cx, &f), note, "folding never changes the text");
    }

    #[gpui_kit::test]
    fn the_copy_button_of_a_code_block_copies_its_code(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "bl6", &[("n.md", BLOCK_NOTE)]);
        let ed = live_editor(cx, &f);
        let p = cx.update(|cx| ed.read(cx).block_point_for_test(6)).unwrap();
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_move(p, None, Modifiers::default());
        cx.run_until_parked();
        draw(cx, &f);
        let hot = cx.update(|cx| ed.read(cx).hot_for_test());
        assert_eq!(hot.len(), 1, "the copy button shows on hover");
        let c = hot[0].center();
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(c, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(c, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("let x = 1;\nlet y = 2;")
        );
        assert_eq!(
            kind_of(cx, &f, 6),
            "block",
            "the button click did not enter the block"
        );
    }

    fn drawing_note() -> &'static str {
        DRAWING_NOTE
    }

    #[gpui_kit::test]
    fn a_drawing_is_stepped_over_and_deleting_it_asks_first(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "bl7", &[("n.md", drawing_note())]);
        // The editor shows the drawing, not the payload or the placeholder.
        assert_eq!(kind_of(cx, &f, 3), "canvas");
        assert!(!editor_text(cx, &f).contains("elements"));
        // Down and Right step over it; so do Up and Left.
        cx.simulate_keystrokes(f.window, "cmd-up down down");
        assert_eq!(caret_line(cx, &f), 2);
        cx.simulate_keystrokes(f.window, "end right");
        assert_eq!(caret_line(cx, &f), 4, "Right steps over the drawing");
        cx.simulate_keystrokes(f.window, "left");
        assert_eq!(caret_line(cx, &f), 2, "Left steps back over it");
        cx.simulate_keystrokes(f.window, "down");
        assert_eq!(caret_line(cx, &f), 4, "Down steps over it");
        cx.simulate_keystrokes(f.window, "up");
        assert_eq!(caret_line(cx, &f), 2, "Up steps over it");
        assert_eq!(kind_of(cx, &f, 3), "canvas", "the caret never entered it");
        // Backspace right after it asks; Cancel keeps everything.
        cx.simulate_keystrokes(f.window, "down backspace");
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        after_autosave_delay(cx);
        assert_eq!(saved(&f), drawing_note(), "cancelled: nothing changed");
        // Delete (the key) right before it asks too, and Delete removes it.
        cx.simulate_keystrokes(f.window, "up end delete");
        cx.run_until_parked();
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        after_autosave_delay(cx);
        let out = saved(&f);
        assert!(
            !out.contains("canvases") && !out.contains("{canvas: d}"),
            "{out}"
        );
        assert!(out.contains("prose") && out.contains("title: D"), "{out}");
        let ed = live_editor(cx, &f);
        assert!(
            !cx.update(|cx| ed.read(cx).text().to_string())
                .contains("{canvas")
        );
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.session.state, SaveState::Saved)
        });
    }

    #[gpui_kit::test]
    fn edit_drawing_opens_the_canvas_from_its_button_and_a_double_click(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "bl8", &[("n.md", drawing_note())]);
        let ed = live_editor(cx, &f);
        let hot = cx.update(|cx| ed.read(cx).hot_for_test());
        assert_eq!(hot.len(), 1, "the drawing's buttons");
        // The first button is "Edit drawing".
        let at = point(hot[0].left() + px(20.0), hot[0].center().y);
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        v.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Canvas, "the button opened it")
        });
        with_ws(cx, &f, |ws, window, cx| {
            ws.close_canvas(window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        draw(cx, &f);
        // A double click on the drawing itself.
        let p = cx
            .update(|cx| ed.read(cx).block_point_for_test(3))
            .expect("drawn");
        let mut v = VisualTestContext::from_window(f.window, cx);
        v.simulate_event(MouseDownEvent {
            position: p,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.run_until_parked();
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.view, View::Canvas, "the double click opened it")
        });
    }

    #[gpui_kit::test]
    fn images_are_found_by_name_across_folders_and_drawn_at_their_width(cx: &mut TestAppContext) {
        let note = "![[icon.png|100]]\n\nend\n![[nope.png]]\n\n![[Other note]]\n";
        let f = setup(cx, "bl9", &[("notes/n.md", note)]);
        fs::create_dir_all(f.dir.join("assets/deep")).unwrap();
        fs::write(f.dir.join("assets/deep/icon.png"), BRAND_ICON_PNG).unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-down");
        let ed = live_editor(cx, &f);
        // The file loads in the background; draw until it is there.
        for _ in 0..200 {
            draw(cx, &f);
            if cx.update(|cx| ed.read(cx).image_size_for_test(0)).is_some() {
                break;
            }
            cx.executor().advance_clock(Duration::from_millis(20));
        }
        let size = cx
            .update(|cx| ed.read(cx).image_size_for_test(0))
            .expect("the image was drawn");
        assert_eq!(f32::from(size.width), 100.0, "|100 is honoured");
        assert_eq!(f32::from(size.height), 100.0, "the icon is square");
        // A missing file and a note embed are muted text lines.
        assert_eq!(kind_of(cx, &f, 3), "text");
        assert_eq!(kind_of(cx, &f, 5), "text");
        // The caret on the line shows the source.
        cx.simulate_keystrokes(f.window, "cmd-up");
        draw(cx, &f);
        assert_eq!(kind_of(cx, &f, 0), "text");
        assert_eq!(editor_text(cx, &f), note);
        after_autosave_delay(cx);
        assert_eq!(fs::read_to_string(f.dir.join("notes/n.md")).unwrap(), note);
    }

    // ----- smart completion (ADR 0010) ----------------------------------------

    fn saved_a(f: &Fixture) -> String {
        fs::read_to_string(f.dir.join("a.md")).unwrap()
    }

    fn popup(cx: &mut TestAppContext, f: &Fixture) -> Option<(Vec<String>, usize)> {
        let ed = live_editor(cx, f);
        cx.update(|cx| ed.read(cx).popup_for_test())
    }

    fn popup_first(cx: &mut TestAppContext, f: &Fixture) -> Option<String> {
        popup(cx, f).and_then(|(items, _)| items.first().cloned())
    }

    const DEX: [(&str, &str); 4] = [
        ("a.md", "start\n"),
        (
            "Project plan.md",
            "# Goals\n## Risks and issues\ntext #roadmap #roadmap/q1\n",
        ),
        ("Weekly project review.md", "x #tagone\n"),
        ("Unrelated.md", "y #tagone #tagtwo\n"),
    ];

    #[gpui_kit::test]
    fn typing_wikilink_brackets_offers_notes_and_enter_inserts_the_closed_link(
        cx: &mut TestAppContext,
    ) {
        let f = open_drawn(cx, "ac1", &DEX);
        cx.simulate_input(f.window, "[[proj");
        draw(cx, &f);
        let (items, sel) = popup(cx, &f).expect("the popup opened");
        assert_eq!(items, ["Project plan", "Weekly project review"]);
        assert_eq!(sel, 0);
        // Enter takes the first one: `[[Project plan]]`, the caret after the brackets.
        cx.simulate_keystrokes(f.window, "enter");
        let text = editor_text(cx, &f);
        assert_eq!(text, "start\n[[Project plan]]");
        assert_eq!(editor_caret(cx, &f), text.len(), "caret after ]]");
        assert!(popup(cx, &f).is_none(), "the popup closed");
        after_autosave_delay(cx);
        assert_eq!(saved_a(&f), "start\n[[Project plan]]", "exact bytes");
        // One undo gives back what was typed.
        cx.simulate_keystrokes(f.window, "cmd-z");
        assert_eq!(editor_text(cx, &f), "start\n[[proj");
        assert!(popup(cx, &f).is_none(), "undo does not open the popup");
    }

    #[gpui_kit::test]
    fn typing_due_on_a_task_offers_dates_and_inserts_the_emoji(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "ac-due", &DEX);
        cx.simulate_input(f.window, "- [ ] call Anna due");
        draw(cx, &f);
        let (items, _) = popup(cx, &f).expect("the date popup opened");
        assert_eq!(items[0], "\u{1f4c5} Today");
        assert!(items.iter().any(|i| i.ends_with("Tomorrow")));
        cx.simulate_keystrokes(f.window, "down enter");
        let tomorrow = Local::now().date_naive() + chrono::Duration::days(1);
        assert_eq!(
            editor_text(cx, &f),
            format!("start\n- [ ] call Anna \u{1f4c5} {tomorrow}")
        );
        after_autosave_delay(cx);
        assert!(saved_a(&f).ends_with(&format!("\u{1f4c5} {tomorrow}")));
    }

    #[gpui_kit::test]
    fn down_selects_and_a_closing_bracket_that_exists_is_not_doubled(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "ac2", &DEX);
        cx.simulate_input(f.window, "[[proj]]");
        cx.simulate_keystrokes(f.window, "left left");
        draw(cx, &f);
        assert!(popup(cx, &f).is_none(), "moving the caret does not open it");
        cx.simulate_input(f.window, "e");
        let (items, _) = popup(cx, &f).expect("typing inside brackets opens it");
        assert_eq!(items[0], "Project plan");
        cx.simulate_keystrokes(f.window, "down");
        assert_eq!(popup(cx, &f).unwrap().1, 1);
        cx.simulate_keystrokes(f.window, "enter");
        assert_eq!(editor_text(cx, &f), "start\n[[Weekly project review]]");
        assert_eq!(
            editor_caret(cx, &f),
            "start\n[[Weekly project review]]".len()
        );
        // Tab accepts too; up wraps.
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "[[proj");
        cx.simulate_keystrokes(f.window, "up");
        assert_eq!(
            popup(cx, &f).unwrap().1,
            1,
            "up from the first wraps to the last"
        );
        cx.simulate_keystrokes(f.window, "tab");
        assert!(editor_text(cx, &f).ends_with("[[Weekly project review]]"));
    }

    #[gpui_kit::test]
    fn escape_closes_without_a_change_and_a_closing_bracket_ends_the_context(
        cx: &mut TestAppContext,
    ) {
        let f = open_drawn(cx, "ac3", &DEX);
        cx.simulate_input(f.window, "[[proj");
        assert!(popup(cx, &f).is_some());
        cx.simulate_keystrokes(f.window, "escape");
        assert!(popup(cx, &f).is_none());
        with_ws(cx, &f, |ws, _, _| {
            assert_eq!(ws.mode, Mode::Edit, "Esc closed the popup only")
        });
        assert_eq!(editor_text(cx, &f), "start\n[[proj");
        // It stays closed while typing in the same link ...
        cx.simulate_input(f.window, "e");
        assert!(popup(cx, &f).is_none(), "dismissed for this link");
        // ... and Esc without a popup leaves editing, as before.
        cx.simulate_keystrokes(f.window, "escape");
        with_ws(cx, &f, |ws, _, _| assert_eq!(ws.mode, Mode::Preview));
        // A closing bracket ends it.
        with_ws(cx, &f, |ws, window, cx| ws.toggle_mode(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "\n[[proj");
        assert!(popup(cx, &f).is_some());
        cx.simulate_input(f.window, "]");
        assert!(popup(cx, &f).is_none());
        // Backspace past the trigger closes it.
        cx.simulate_input(f.window, "\n[[p");
        assert!(popup(cx, &f).is_some());
        cx.simulate_keystrokes(f.window, "backspace backspace backspace");
        assert!(popup(cx, &f).is_none());
    }

    #[gpui_kit::test]
    fn headings_tags_embeds_callouts_languages_and_dates_each_have_a_popup(
        cx: &mut TestAppContext,
    ) {
        let f = setup(cx, "ac4", &DEX);
        fs::write(f.dir.join("shot.png"), BRAND_ICON_PNG).unwrap();
        fs::create_dir_all(f.dir.join("assets")).unwrap();
        fs::write(f.dir.join("assets/diagram.png"), BRAND_ICON_PNG).unwrap();
        with_ws(cx, &f, |ws, window, cx| {
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-down");
        let ed = live_editor(cx, &f);
        let reset = |cx: &mut TestAppContext| {
            // Clear the line: a fresh context each time.
            cx.simulate_keystrokes(f.window, "shift-cmd-left backspace");
        };
        let _ = &ed;
        // Tags: those already used, by count.
        cx.simulate_input(f.window, "#ta");
        let (items, _) = popup(cx, &f).expect("tag popup");
        assert_eq!(items, ["tagone", "tagtwo"], "most used first");
        cx.simulate_keystrokes(f.window, "enter");
        assert_eq!(editor_text(cx, &f), "start\n#tagone");
        // Not for a heading marker or an issue number.
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "# Head");
        assert!(popup(cx, &f).is_none());
        cx.simulate_input(f.window, " #1");
        assert!(popup(cx, &f).is_none());
        reset(cx);
        // Headings of another note (read in the background).
        cx.simulate_input(f.window, "[[Project plan#");
        let mut got = None;
        for _ in 0..200 {
            cx.executor().advance_clock(Duration::from_millis(70));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            got = popup(cx, &f);
            if got.as_ref().is_some_and(|(items, _)| !items.is_empty()) {
                break;
            }
        }
        let (items, _) = got.expect("heading popup after the read");
        assert_eq!(items, ["Goals", "Risks and issues"]);
        cx.simulate_input(f.window, "ris");
        cx.simulate_keystrokes(f.window, "enter");
        assert!(editor_text(cx, &f).ends_with("[[Project plan#Risks and issues]]"));
        cx.simulate_keystrokes(f.window, "enter");
        // Headings of the current note.
        cx.simulate_input(f.window, "# Mine\n[[#");
        assert_eq!(popup_first(cx, &f).as_deref(), Some("Mine"));
        cx.simulate_keystrokes(f.window, "escape");
        reset(cx);
        // Embeds: images first, the shortest name that is unambiguous.
        cx.simulate_input(f.window, "![[");
        let (items, _) = popup(cx, &f).expect("embed popup");
        assert!(
            items[..2].contains(&"shot.png".to_string())
                && items[..2].contains(&"diagram.png".to_string()),
            "{items:?}"
        );
        cx.simulate_input(f.window, "diag");
        cx.simulate_keystrokes(f.window, "enter");
        assert!(
            editor_text(cx, &f).ends_with("![[diagram.png]]"),
            "{}",
            editor_text(cx, &f)
        );
        cx.simulate_keystrokes(f.window, "enter");
        // Callout types.
        cx.simulate_input(f.window, "> [!wa");
        assert_eq!(popup_first(cx, &f).as_deref(), Some("warning"));
        cx.simulate_keystrokes(f.window, "enter");
        assert!(editor_text(cx, &f).ends_with("> [!warning]"));
        cx.simulate_keystrokes(f.window, "enter enter");
        // Code fence languages.
        cx.simulate_input(f.window, "```ru");
        assert_eq!(popup_first(cx, &f).as_deref(), Some("rust"));
        cx.simulate_keystrokes(f.window, "enter");
        assert!(editor_text(cx, &f).ends_with("```rust"));
        // Nothing inside the code block that follows.
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "[[proj #ta > [!wa");
        assert!(popup(cx, &f).is_none(), "no popup inside fenced code");
    }

    #[gpui_kit::test]
    fn the_date_popup_offers_today_tomorrow_and_filters_by_digits(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "ac5", &[("a.md", "- [ ] write\n")]);
        cx.simulate_keystrokes(f.window, "cmd-up end");
        cx.simulate_input(f.window, " 📅");
        let (items, _) = popup(cx, &f).expect("date popup");
        assert_eq!(
            items,
            [
                "Today",
                "Tomorrow",
                "Next Monday",
                "In a week",
                "In a month"
            ]
        );
        cx.simulate_keystrokes(f.window, "down enter");
        let tomorrow = (Local::now().date_naive() + chrono::Days::new(1)).format("%Y-%m-%d");
        assert_eq!(editor_text(cx, &f), format!("- [ ] write 📅 {tomorrow}\n"));
        after_autosave_delay(cx);
        assert_eq!(saved_a(&f), format!("- [ ] write 📅 {tomorrow}\n"));
        // Typing digits filters.
        cx.simulate_keystrokes(f.window, "end");
        cx.simulate_input(f.window, " ⏳ ");
        assert!(popup(cx, &f).is_some());
        let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
        cx.simulate_input(f.window, &today[..7]);
        let (items, _) = popup(cx, &f).expect("filtered");
        assert!(items.contains(&"Today".to_string()), "{items:?}");
        // Not on a line that is not a task.
        cx.simulate_keystrokes(f.window, "escape end enter enter");
        cx.simulate_input(f.window, "plain 📅");
        assert!(popup(cx, &f).is_none());
    }

    #[gpui_kit::test]
    fn autocomplete_off_means_no_popup_anywhere(cx: &mut TestAppContext) {
        let f = open_drawn(cx, "ac6", &DEX);
        with_ws(cx, &f, |ws, _, cx| ws.set_autocomplete(false, cx));
        with_ws(cx, &f, |ws, _, _| {
            assert!(!ws.config.autocomplete && !ws.completion.enabled());
            assert!(ws.config_path.is_none(), "tests never write real settings");
        });
        cx.simulate_input(f.window, "[[proj #ta");
        assert!(popup(cx, &f).is_none());
        cx.simulate_keystrokes(f.window, "enter");
        assert_eq!(
            editor_text(cx, &f),
            "start\n[[proj #ta\n",
            "Enter is a plain Enter"
        );
        with_ws(cx, &f, |ws, _, cx| ws.set_autocomplete(true, cx));
        cx.simulate_input(f.window, "[[proj");
        assert!(popup(cx, &f).is_some());
    }

    #[gpui_kit::test]
    fn frontmatter_tags_complete_in_the_list(cx: &mut TestAppContext) {
        let f = open_drawn(
            cx,
            "ac7",
            &[("a.md", "---\ntags:\n  - \n---\nbody\n"), DEX[2], DEX[3]],
        );
        cx.simulate_keystrokes(f.window, "cmd-up down down end");
        cx.simulate_input(f.window, "tag");
        assert_eq!(
            popup(cx, &f).map(|p| p.0),
            Some(vec!["tagone".to_string(), "tagtwo".to_string()])
        );
        cx.simulate_keystrokes(f.window, "down enter");
        assert_eq!(editor_text(cx, &f), "---\ntags:\n  - tagtwo\n---\nbody\n");
    }

    #[gpui_kit::test]
    fn typing_then_undoing_everything_returns_the_original_bytes(cx: &mut TestAppContext) {
        let original = "start\n";
        let f = open_drawn(cx, "ac8", &DEX);
        cx.simulate_input(f.window, "[[proj");
        cx.simulate_keystrokes(f.window, "enter enter");
        cx.simulate_input(f.window, "#ta");
        cx.simulate_keystrokes(f.window, "enter enter");
        cx.simulate_input(f.window, "- [ ] t 📅");
        cx.simulate_keystrokes(f.window, "down enter enter");
        cx.simulate_input(f.window, "> [!no");
        cx.simulate_keystrokes(f.window, "enter");
        assert_ne!(editor_text(cx, &f), original);
        for _ in 0..60 {
            cx.simulate_keystrokes(f.window, "cmd-z");
        }
        assert_eq!(editor_text(cx, &f), original);
        after_autosave_delay(cx);
        assert_eq!(saved_a(&f), original, "the file is what it was");
        // Opening and closing notes still writes nothing.
        with_ws(cx, &f, |ws, window, cx| ws.toggle_mode(window, cx));
        after_autosave_delay(cx);
        assert_eq!(saved_a(&f), original);
    }

    #[gpui_kit::test]
    fn the_source_editor_completes_wikilinks_through_the_completion_provider(
        cx: &mut TestAppContext,
    ) {
        let f = setup(cx, "ac9", &DEX);
        with_ws(cx, &f, |ws, window, cx| {
            ws.config.edit_mode = EditMode::Source;
            ws.open(0, window, cx);
            ws.toggle_mode(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "cmd-down");
        cx.simulate_input(f.window, "[[proj");
        cx.run_until_parked();
        // The menu is hosted by the frame after the one that sees it open.
        draw(cx, &f);
        draw(cx, &f);
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        let shown = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string());
        assert_eq!(shown, "start\n[[Project plan]]");
        let caret = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).cursor());
        assert_eq!(caret, shown.len(), "caret after the closing brackets");
        after_autosave_delay(cx);
        assert_eq!(saved_a(&f), "start\n[[Project plan]]");
        // The closing brackets that exist are not doubled.
        cx.simulate_keystrokes(f.window, "enter");
        cx.simulate_input(f.window, "[[]]");
        cx.simulate_keystrokes(f.window, "left left");
        cx.simulate_input(f.window, "weekly");
        cx.run_until_parked();
        cx.simulate_keystrokes(f.window, "enter");
        cx.run_until_parked();
        let shown = with_ws(cx, &f, |ws, _, cx| ws.editor.read(cx).value().to_string());
        assert_eq!(shown, "start\n[[Project plan]]\n[[Weekly project review]]");
    }

    #[test]
    fn home_logo_is_a_png_twice_its_display_size() {
        let b = HOME_LOGO_PNG;
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
        let dim = |o: usize| u32::from_be_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((dim(16), dim(20)), (112, 112), "IHDR width and height");
        assert_eq!(dim(16) as f32, HOME_LOGO_SIZE * 2.0);
    }

    #[test]
    fn setup_logo_is_a_png_twice_its_display_size() {
        let b = SETUP_LOGO_PNG;
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
        let dim = |o: usize| u32::from_be_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((dim(16), dim(20)), (320, 320));
        assert_eq!(dim(16) as f32, SETUP_LOGO_SIZE * 2.0);
    }

    #[test]
    fn brand_icon_is_a_48px_png_twice_its_display_size() {
        let b = BRAND_ICON_PNG;
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
        let dim = |o: usize| u32::from_be_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((dim(16), dim(20)), (48, 48), "IHDR width and height");
        assert_eq!(
            dim(16) as f32,
            BRAND_ICON_SIZE * 2.0,
            "retina 2x of the display size"
        );
    }
}
