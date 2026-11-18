//! The Cmd+K palette: one box to jump to a note (fuzzy title), find text in
//! notes (full-text index) or run a command (`>` for commands only).
//! Up/Down move, Enter opens, Esc closes; clicking an item opens it too.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace};
use crate::export::Format;
use crate::palette::{self, Command, Item};

/// What the box is for: finding things, or picking the folder to move a note to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Purpose {
    Go,
    MoveTo(String),
    /// Naming a new note in this folder; nothing exists until Enter.
    NewNote(String),
}

pub(super) struct Palette {
    pub(super) purpose: Purpose,
    pub(super) input: Entity<InputState>,
    pub(super) items: Vec<Item>,
    selected: usize,
    _sub: Subscription,
}

impl Workspace {
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search notes, or type > for commands")
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Workspace, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.update_palette(&q, cx);
                }
                InputEvent::PressEnter { .. } => this.activate_palette(None, window, cx),
                _ => {}
            },
        );
        let h = input.read(cx).focus_handle(cx);
        self.palette = Some(Palette {
            purpose: Purpose::Go,
            input,
            items: Vec::new(),
            selected: 0,
            _sub: sub,
        });
        self.update_palette("", cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// Every folder of the dex in tree order, the dex root first (`""`).
    pub(super) fn folder_paths(&self) -> Vec<String> {
        fn walk(n: &glyphdex_core::vault::TreeNode, out: &mut Vec<String>) {
            for c in &n.children {
                if c.kind == glyphdex_core::vault::TreeKind::Dir {
                    out.push(c.rel.clone());
                    walk(c, out);
                }
            }
        }
        let mut out = vec![String::new()];
        if let Some(t) = &self.tree {
            walk(t, &mut out);
        }
        out
    }

    /// The "Move to..." picker for note `rel`: type to filter the folders,
    /// Enter or a click moves the note there.
    pub fn open_move_to(&mut self, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.is_none() {
            return;
        }
        self.palette = None;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Move to which folder?"));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Workspace, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.update_palette(&q, cx);
                }
                InputEvent::PressEnter { .. } => this.activate_palette(None, window, cx),
                _ => {}
            },
        );
        let h = input.read(cx).focus_handle(cx);
        self.palette = Some(Palette {
            purpose: Purpose::MoveTo(rel),
            input,
            items: Vec::new(),
            selected: 0,
            _sub: sub,
        });
        self.update_palette("", cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// The "New note" box: type the title, Enter creates the note in `folder`.
    pub(super) fn open_new_note_prompt(
        &mut self,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette = None;
        let place = if folder.is_empty() {
            "the dex root".to_string()
        } else {
            folder.clone()
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(format!("Title of the new note in {place}"))
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.activate_palette(None, window, cx),
                _ => {}
            },
        );
        let h = input.read(cx).focus_handle(cx);
        self.palette = Some(Palette {
            purpose: Purpose::NewNote(folder),
            input,
            items: Vec::new(),
            selected: 0,
            _sub: sub,
        });
        window.focus(&h, cx);
        cx.notify();
    }

    /// Why `name` cannot be a new note in `folder`; `None` when it can, or
    /// when nothing is typed yet.
    fn new_note_problem(&self, folder: &str, name: &str) -> Option<String> {
        if name.trim().is_empty() {
            return None;
        }
        let existing = self.files.iter().map(|f| f.rel.as_str());
        match glyphdex_core::note_ops::new_note_rel(existing, folder, name) {
            Err(e) => Some(e),
            Ok(rel) => {
                let wanted =
                    glyphdex_core::note_ops::new_note_rel(std::iter::empty(), folder, name).ok()?;
                (rel != wanted)
                    .then(|| format!("\u{201c}{}\u{201d} already exists here", name.trim()))
            }
        }
    }

    pub fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn update_palette(&mut self, query: &str, cx: &mut Context<Self>) {
        if let Some(Purpose::MoveTo(rel)) = self.palette.as_ref().map(|p| p.purpose.clone()) {
            let here = rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            let items = palette::folder_results(query, &self.folder_paths(), &here);
            if let Some(p) = &mut self.palette {
                p.items = items;
                p.selected = 0;
            }
            cx.notify();
            return;
        }
        let mut recent: Vec<&glyphdex_core::vault::NoteFile> = self.files.iter().collect();
        recent.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns));
        let notes: Vec<String> = recent.iter().map(|f| f.rel.clone()).collect();
        let q = query.trim();
        let content: Vec<(String, String)> = match &self.index {
            Some(ix) if !q.is_empty() && !q.starts_with('>') => ix
                .search(q, 20)
                .unwrap_or_default()
                .into_iter()
                .map(|h| (h.path, h.snippet))
                .collect(),
            _ => Vec::new(),
        };
        if let Some(p) = &mut self.palette {
            p.items = palette::results(query, &notes, &content);
            p.selected = 0;
        }
        cx.notify();
    }

    fn move_palette(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.palette
            && !p.items.is_empty()
        {
            let n = p.items.len() as isize;
            p.selected = ((p.selected as isize + by).rem_euclid(n)) as usize;
            cx.notify();
        }
    }

    /// Open the selected item (or item `index`), closing the palette.
    pub(super) fn activate_palette(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Palette {
            purpose: Purpose::NewNote(folder),
            input,
            ..
        }) = &self.palette
        {
            let (folder, name) = (folder.clone(), input.read(cx).value().to_string());
            if !name.trim().is_empty() && self.new_note_problem(&folder, &name).is_none() {
                self.close_palette(window, cx);
                self.create_note(&folder, &name, window, cx);
            }
            return;
        }
        let Some(item) = self
            .palette
            .as_ref()
            .and_then(|p| p.items.get(index.unwrap_or(p.selected)).cloned())
        else {
            return;
        };
        let purpose = self.palette.as_ref().map(|p| p.purpose.clone());
        self.close_palette(window, cx);
        match item {
            Item::Note { rel } | Item::Content { rel, .. } => self.open_note(&rel, window, cx),
            Item::Command(c) => self.run_command(c, window, cx),
            Item::Folder { path } => {
                if let Some(Purpose::MoveTo(rel)) = purpose {
                    self.notice = None;
                    self.move_note(&rel, &path, window, cx);
                    if self.notice.is_none() {
                        let (title, _) = palette::title_and_folder(&rel);
                        self.notice = Some(format!(
                            "Moved \u{201c}{title}\u{201d} to {}",
                            if path.is_empty() {
                                "the dex root"
                            } else {
                                &path
                            }
                        ));
                        cx.notify();
                    }
                }
            }
        }
    }

    fn run_command(&mut self, c: Command, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            Command::NewNote => self.new_note(window, cx),
            Command::NewFolder => {
                let parent = self.new_note_folder();
                self.new_folder(&parent, window, cx);
            }
            Command::InsertDrawing => self.insert_drawing(window, cx),
            Command::Home => self.go_home(window, cx),
            Command::Settings => self.open_settings(window, cx),
            Command::ChooseDex => self.choose_dex(window, cx),
            Command::ImportObsidian => self.import_obsidian(window, cx),
            Command::ExportMarkdown => self.export(Format::Markdown, window, cx),
            Command::ExportConfluence => self.export(Format::Confluence, window, cx),
            Command::ExportOkf => self.export_okf(window, cx),
            Command::MarkVerified => self.mark_verified(window, cx),
            Command::NeedsReview => self.open_review(window, cx),
            Command::ReviewSuggestions => self.open_suggestions(window, cx),
            Command::FindSuggestions => self.find_suggestions(window, cx),
            Command::Insights => self.open_insights(window, cx),
            Command::OpenGraph => self.open_graph(window, cx),
            Command::MoveNote => match self.session.rel.clone() {
                Some(rel) if self.view == View::Note => self.open_move_to(rel, window, cx),
                _ => {
                    self.notice = Some("Open a note to move it".into());
                    cx.notify();
                }
            },
            Command::ToggleEdit => {
                if self.view == View::Note {
                    self.toggle_mode(window, cx);
                }
            }
        }
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette.as_ref()?;
        let moving = matches!(p.purpose, Purpose::MoveTo(_));
        let naming = match &p.purpose {
            Purpose::NewNote(folder) => {
                let name = p.input.read(cx).value().to_string();
                Some((self.new_note_problem(folder, &name), name.trim().is_empty()))
            }
            _ => None,
        };
        let theme = cx.theme().clone();
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(px(420.0))
            .overflow_y_scroll()
            .py_1();
        let mut last_group = "";
        for (i, item) in p.items.iter().enumerate() {
            if item.group() != last_group {
                last_group = item.group();
                list = list.child(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(last_group),
                );
            }
            let selected = i == p.selected;
            let (icon, title, sub, right): (IconName, String, Option<AnyElement>, String) =
                match item {
                    Item::Note { rel } => {
                        let (t, folder) = palette::title_and_folder(rel);
                        (IconName::FileText, t.to_string(), None, folder)
                    }
                    Item::Content { rel, snippet } => {
                        let (t, folder) = palette::title_and_folder(rel);
                        let (text, ranges) = palette::snippet_highlights(snippet);
                        let bold = HighlightStyle {
                            font_weight: Some(FontWeight::BOLD),
                            color: Some(theme.foreground),
                            ..Default::default()
                        };
                        let styled = StyledText::new(text)
                            .with_highlights(ranges.into_iter().map(|r| (r, bold)));
                        (
                            IconName::Search,
                            t.to_string(),
                            Some(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(styled)
                                    .into_any_element(),
                            ),
                            folder,
                        )
                    }
                    Item::Folder { path } => {
                        let (name, parent) = match path.rsplit_once('/') {
                            Some((d, n)) => (n.to_string(), d.replace('/', " / ")),
                            None if path.is_empty() => ("Dex root".to_string(), String::new()),
                            None => (path.clone(), String::new()),
                        };
                        (IconName::Folder, name, None, parent)
                    }
                    Item::Command(c) => (
                        IconName::ChevronRight,
                        c.label().to_string(),
                        None,
                        c.shortcut().to_string(),
                    ),
                };
            list = list.child(
                div()
                    .id(("palette-item", i))
                    .debug_selector(move || format!("palette-{i}"))
                    .mx_1()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(theme.accent).text_color(theme.accent_foreground)
                    })
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_palette(Some(i), window, cx)
                    }))
                    .child(Icon::new(icon).text_color(theme.muted_foreground))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                            .children(sub),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(220.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(right),
                    ),
            );
        }
        if let Some((problem, empty)) = &naming {
            let (text, warn) = match problem {
                Some(e) => (e.clone(), true),
                None if *empty => (
                    "Type a title, then press Enter to create the note".to_string(),
                    false,
                ),
                None => ("Press Enter to create the note".to_string(), false),
            };
            list = list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_sm()
                    .text_color(if warn {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(text),
            );
        } else if p.items.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Nothing found"),
            );
        }
        let hint = |k: &'static str, what: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(theme.border)
                        .child(k),
                )
                .child(what)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(gpui_kit::black().opacity(0.25))
                .flex()
                .justify_center()
                .pt(px(96.0))
                // Clicking outside the panel closes it.
                .id("palette-backdrop")
                .on_click(cx.listener(|this, _, window, cx| this.close_palette(window, cx)))
                .child(
                    div()
                        .id("palette")
                        .w(px(640.0))
                        .h_auto()
                        .max_h(px(560.0))
                        .flex()
                        .flex_col()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .overflow_hidden()
                        // Keep clicks inside from reaching the backdrop.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            match ev.keystroke.key.as_str() {
                                "down" => this.move_palette(1, cx),
                                "up" => this.move_palette(-1, cx),
                                "escape" => this.close_palette(window, cx),
                                _ => return,
                            }
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(
                                    Icon::new(if naming.is_some() {
                                        IconName::FilePlus
                                    } else {
                                        IconName::Search
                                    })
                                    .text_color(theme.muted_foreground),
                                )
                                .child(
                                    div().flex_1().child(Input::new(&p.input).appearance(false)),
                                ),
                        )
                        .child(list)
                        .child(
                            div()
                                .flex()
                                .gap_4()
                                .px_3()
                                .py_1p5()
                                .border_t_1()
                                .border_color(theme.border)
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(hint("\u{2191}\u{2193}", "move"))
                                .child(hint(
                                    "\u{21b5}",
                                    if naming.is_some() {
                                        "create"
                                    } else if moving {
                                        "move here"
                                    } else {
                                        "open"
                                    },
                                ))
                                .when(!moving && naming.is_none(), |d| {
                                    d.child(hint(">", "commands"))
                                })
                                .child(hint("esc", "close")),
                        ),
                )
                .into_any_element(),
        )
    }
}
