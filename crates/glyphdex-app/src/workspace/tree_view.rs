//! The sidebar folder tree: icons and indent guides, the path to the open
//! note lit up, note counts per folder, keyboard navigation, scrolling to the
//! open note, and the clickable path in the header. The folders you leave
//! open are remembered between launches.

use std::collections::HashSet;

use glyphdex_core::vault::{TreeKind, TreeNode};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, input::Input, menu::ContextMenuExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use glyphdex_core::note_order::{Created, Order, TreeSort};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};

use super::{DragChip, DraggedNote, Entry, View, Workspace, file_ops, note_ops};
use crate::tree_nav::{self, Action, Key, Row};

/// Height of a tree row, and the horizontal step per nesting level.
const ROW_H: f32 = 28.0;
const INDENT: f32 = 16.0;
const PAD: f32 = 6.0;

impl Workspace {
    /// Visible rows as plain data, for keyboard navigation.
    fn nav_rows(&self) -> Vec<Row> {
        self.tree_rows()
            .into_iter()
            .map(|(depth, n)| Row {
                depth,
                rel: n.rel.clone(),
                is_dir: n.kind == TreeKind::Dir,
            })
            .collect()
    }

    /// Remember the open folders in the settings file (when they changed).
    pub(super) fn persist_tree(&mut self) {
        let mut open: Vec<String> = self.expanded.iter().cloned().collect();
        open.sort();
        if open == self.config.tree_expanded {
            return;
        }
        self.config.tree_expanded = open;
        if let Some(p) = &self.config_path
            && let Err(e) = self.config.save_to(p)
        {
            eprintln!("glyphdex: open folders not saved: {e}");
        }
    }

    /// Start from the folders left open last time (only those that exist).
    pub(super) fn restore_tree(&mut self) {
        let Some(root) = &self.tree else { return };
        fn dirs(n: &TreeNode, out: &mut HashSet<String>) {
            for c in &n.children {
                if c.kind == TreeKind::Dir {
                    out.insert(c.rel.clone());
                    dirs(c, out);
                }
            }
        }
        let mut existing = HashSet::new();
        dirs(root, &mut existing);
        self.expanded = self
            .config
            .tree_expanded
            .iter()
            .filter(|p| existing.contains(*p))
            .cloned()
            .collect();
    }

    /// Scroll the tree to `rel` on the next draw ("" = the top).
    pub(super) fn scroll_tree_to(&self, rel: &str) {
        self.tree_reveal.set(Some(rel.to_string()));
    }

    /// Open the folders above the open note, scroll to it and light it up.
    pub fn reveal_active(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.session.rel.clone() else {
            return;
        };
        if !self.query.is_empty() {
            self.query.clear();
            self.results.clear();
        }
        self.reveal_in_tree(&rel);
        self.tree_cursor = Some(rel.clone());
        self.scroll_tree_to(&rel);
        self.persist_tree();
        cx.notify();
    }

    /// Open `folder` (and the ones above it) in the tree and scroll to it.
    pub fn reveal_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if !folder.is_empty() {
            self.reveal_in_tree(&format!("{folder}/x"));
            self.expanded.insert(folder.to_string());
            self.tree_cursor = Some(folder.to_string());
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.results.clear();
        }
        self.scroll_tree_to(folder);
        self.persist_tree();
        cx.notify();
    }

    /// Order the notes of every folder by `mode`, remembered in Settings.
    pub fn set_tree_sort(&mut self, mode: TreeSort, cx: &mut Context<Self>) {
        self.config.tree_sort = mode;
        if let Some(p) = &self.config_path
            && let Err(e) = self.config.save_to(p)
        {
            eprintln!("glyphdex: tree order not saved: {e}");
        }
        if let Some(v) = &self.vault {
            self.tree = super::sorted_tree(v, &self.files, mode);
        }
        cx.notify();
    }

    /// Names of the notes of `folder`, in the order the tree shows them.
    pub(super) fn shown_notes(&self, folder: &str) -> Vec<String> {
        fn find<'a>(n: &'a TreeNode, rel: &str) -> Option<&'a TreeNode> {
            if n.rel == rel {
                return Some(n);
            }
            n.children
                .iter()
                .filter(|c| c.kind == TreeKind::Dir)
                .find_map(|c| find(c, rel))
        }
        self.tree
            .as_ref()
            .and_then(|t| find(t, folder))
            .map(|f| {
                f.children
                    .iter()
                    .filter(|c| c.kind == TreeKind::Note)
                    .map(|c| c.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Manual order: put note `rel` just above note `target`, moving it into
    /// `target`'s folder first when it lives elsewhere.
    pub fn drop_note_before(
        &mut self,
        rel: &str,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if rel == target {
            return;
        }
        let folder = note_ops::folder_of(target).to_string();
        let mut rel = rel.to_string();
        if note_ops::folder_of(&rel) != folder {
            self.notice = None;
            self.move_note(&rel, &folder, window, cx);
            match self.files.iter().find(|f| {
                note_ops::folder_of(&f.rel) == folder
                    && note_ops::base_name(&f.rel) == note_ops::base_name(&rel)
            }) {
                Some(f) => rel = f.rel.clone(),
                // The move was refused (the notice says why).
                None => return,
            }
        }
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let shown = self.shown_notes(&folder);
        let mut order = Order::load(&vault);
        if self.config.tree_sort != TreeSort::Manual {
            // Reordering from another order: start from what the user sees,
            // and keep the tree in hand-made order from now on.
            order.clear_folder(&folder);
            self.set_tree_sort(TreeSort::Manual, cx);
            self.notice = Some("Notes are now in your own order (change it with \u{2195})".into());
        }
        order.place(
            &folder,
            &shown,
            note_ops::base_name(&rel),
            Some(note_ops::base_name(target)),
        );
        if let Err(e) = order.save(&vault) {
            self.notice = Some(format!("Could not save the order: {e}"));
        }
        self.tree = super::sorted_tree(&vault, &self.files, self.config.tree_sort);
        cx.notify();
    }

    /// A note or folder moved: its creation date and hand-made place follow.
    pub(super) fn remap_note_order(&mut self, old: &str, new: &str) {
        let Some(vault) = &self.vault else { return };
        let mut created = Created::load(vault);
        if created.rename(old, new)
            && let Err(e) = created.save(vault)
        {
            eprintln!("glyphdex: creation dates not updated: {e}");
        }
        let mut order = Order::load(vault);
        if order.rename(old, new)
            && let Err(e) = order.save(vault)
        {
            eprintln!("glyphdex: note order not updated: {e}");
        }
    }

    /// The sort menu in the tree header.
    pub(super) fn render_sort_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = cx.entity();
        let current = self.config.tree_sort;
        Button::new("tree-sort")
            .icon(Icon::new(IconName::ArrowUpDown))
            .tooltip(format!("Order notes: {}", current.label()))
            .ghost()
            .xsmall()
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for mode in TreeSort::ALL {
                    let ws = ws.clone();
                    menu = menu.item(
                        PopupMenuItem::new(mode.label())
                            .checked(mode == current)
                            .on_click(move |_, _, cx| {
                                ws.update(cx, |w, cx| w.set_tree_sort(mode, cx))
                            }),
                    );
                }
                menu
            })
    }

    /// Close every folder except the ones leading to the open note.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        if let Some(rel) = self.session.rel.clone() {
            self.reveal_in_tree(&rel);
        }
        self.persist_tree();
        cx.notify();
    }

    fn tree_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let rows = self.nav_rows();
        let active = self.session.rel.clone();
        let cursor = self.tree_cursor.clone().or(active);
        match tree_nav::step(&rows, &self.expanded, cursor.as_deref(), key) {
            Action::Move(rel) => {
                self.scroll_tree_to(&rel);
                self.tree_cursor = Some(rel);
            }
            Action::Expand(rel) => {
                self.expanded.insert(rel.clone());
                self.tree_cursor = Some(rel);
                self.persist_tree();
            }
            Action::Collapse(rel) => {
                self.expanded.remove(&rel);
                self.tree_cursor = Some(rel);
                self.persist_tree();
            }
            Action::Open(rel) => {
                self.tree_cursor = Some(rel.clone());
                self.open_path(&rel, window, cx);
                window.focus(&self.tree_focus, cx);
            }
            Action::Nothing => return,
        }
        cx.notify();
    }

    /// The scrolling list of folders and notes.
    pub(super) fn render_tree(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ws = cx.entity();
        let accent = theme.accent;
        let rows = self.tree_rows();
        let open_rel = matches!(self.view, View::Note | View::Canvas)
            .then(|| self.session.rel.clone())
            .flatten();
        let trail: HashSet<String> = open_rel
            .as_deref()
            .map(|r| tree_nav::ancestors(r).into_iter().collect())
            .unwrap_or_default();
        let counts = tree_nav::counts(self.files.iter().map(|f| f.rel.as_str()));
        let focused = self.tree_focus.contains_focused(window, cx);

        // Scroll to the row asked for (a note just opened, a crumb clicked).
        if let Some(target) = self.tree_reveal.take() {
            let ix = if target.is_empty() {
                Some(0)
            } else {
                rows.iter().position(|(_, n)| n.rel == target)
            };
            if let Some(ix) = ix {
                self.tree_scroll.scroll_to_item(ix);
            }
        }

        let mut list = div()
            .id("note-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.tree_scroll)
            .track_focus(&self.tree_focus)
            .key_context("Tree")
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control {
                    return;
                }
                let key = match ev.keystroke.key.as_str() {
                    "up" => Key::Up,
                    "down" => Key::Down,
                    "left" => Key::Left,
                    "right" => Key::Right,
                    "enter" => Key::Enter,
                    "home" => Key::Home,
                    "end" => Key::End,
                    "escape" => {
                        window.focus(&this.focus, cx);
                        return;
                    }
                    _ => return,
                };
                this.tree_key(key, window, cx);
                cx.stop_propagation();
            }));

        let manual = self.config.tree_sort == TreeSort::Manual;
        for (i, (depth, node)) in rows.into_iter().enumerate() {
            let rel = node.rel.clone();
            let is_dir = node.kind == TreeKind::Dir;
            let is_open = !is_dir && open_rel.as_deref() == Some(node.rel.as_str());
            let in_trail = is_dir && trail.contains(&node.rel);
            let is_cursor = focused && self.tree_cursor.as_deref() == Some(node.rel.as_str());
            let is_expanded = is_dir && self.expanded.contains(&node.rel);
            let drag = (!is_dir).then(|| DraggedNote {
                rel: node.rel.clone(),
                title: note_ops::stem(&node.rel).to_string(),
            });
            // Dropping on a folder moves into it; on a note, into that
            // note's folder (so open folders accept drops on any row).
            let drop_folder = Some(if is_dir {
                node.rel.clone()
            } else {
                note_ops::folder_of(&node.rel).to_string()
            });
            let name = if is_dir {
                node.name.clone()
            } else {
                node.name
                    .strip_suffix(".md")
                    .unwrap_or(&node.name)
                    .to_string()
            };
            let renaming_this = is_dir && self.renaming.as_deref() == Some(node.rel.as_str());
            let entry = if is_dir { Entry::Folder } else { Entry::Note };
            let count = is_dir.then(|| counts.get(&node.rel).copied().unwrap_or(0));
            let ring = theme.ring;
            // The archive is a tree of its own: set apart below the notes.
            let is_archive_root = is_dir && node.rel == glyphdex_core::archive::ARCHIVE_DIR;

            // One vertical guide per nesting level, lit on the path to the
            // open note so you can see which folders it sits in.
            let mut guides = Vec::new();
            for level in 0..depth {
                let lit =
                    tree_nav::ancestor_at(&node.rel, level).is_some_and(|a| trail.contains(&a));
                guides.push(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(PAD + INDENT * level as f32 + 7.0))
                        .w(px(1.0))
                        .bg(if lit {
                            ring.opacity(0.5)
                        } else {
                            theme.sidebar_border.opacity(0.7)
                        }),
                );
            }

            let row = div()
                .id(("tree", i))
                .debug_selector(|| format!("tree-{}", node.rel))
                .relative()
                .h(px(ROW_H))
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .pl(px(PAD + INDENT * depth as f32))
                .pr_2()
                .rounded_md()
                .text_sm()
                .overflow_hidden()
                .cursor_pointer()
                .children(guides)
                .when(is_archive_root, |d| {
                    d.mt_2().border_t_1().border_color(theme.sidebar_border)
                })
                .when(is_open, |d| {
                    d.bg(theme.sidebar_accent)
                        .text_color(theme.sidebar_accent_foreground)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(in_trail, |d| d.font_weight(FontWeight::MEDIUM))
                .when(is_cursor && !is_open, |d| {
                    d.bg(theme.sidebar_accent.opacity(0.6))
                })
                .when(is_cursor, |d| d.border_1().border_color(ring.opacity(0.6)))
                .hover(|d| d.bg(theme.sidebar_accent))
                // The bar that says "this is the open note".
                .when(is_open, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(5.0))
                            .bottom(px(5.0))
                            .w(px(3.0))
                            .rounded_full()
                            .bg(ring),
                    )
                })
                .when(!renaming_this, |d| {
                    d.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.tree_cursor = Some(rel.clone());
                        if is_dir {
                            this.toggle_folder(&rel, cx);
                        } else if ev.modifiers().platform {
                            // Cmd+click: the note opens in a new tab.
                            this.open_in_new_tab(&rel, window, cx);
                        } else {
                            this.open_path(&rel, window, cx);
                        }
                        window.focus(&this.tree_focus, cx);
                    }))
                })
                .when_some(drag, |d, payload| {
                    d.on_drag(payload, |p: &DraggedNote, _, _, cx| {
                        cx.new(|_| DragChip(p.title.clone()))
                    })
                })
                .when_some(drop_folder, |d, folder| {
                    // A note dropped on a note of its own folder (or on any
                    // note in Manual order) goes just above it, a line shows
                    // where; otherwise the note moves into the folder.
                    let target = (!is_dir).then(|| node.rel.clone());
                    let reorders = move |dragged: &str, target: &Option<String>| {
                        target.as_deref().is_some_and(|t| {
                            manual || note_ops::folder_of(t) == note_ops::folder_of(dragged)
                        })
                    };
                    let over_target = target.clone();
                    d.drag_over::<DraggedNote>(move |st, n, _, _| {
                        if reorders(&n.rel, &over_target) {
                            st.border_t_2().border_color(ring)
                        } else {
                            st.bg(accent)
                        }
                    })
                    .on_drop(cx.listener(
                        move |this, n: &DraggedNote, window, cx| match &target {
                            Some(t) if reorders(&n.rel, &target) => {
                                this.drop_note_before(&n.rel, t, window, cx)
                            }
                            _ => this.move_note(&n.rel, &folder, window, cx),
                        },
                    ))
                })
                // Disclosure arrow (folders) or a spacer that keeps names aligned.
                .child(if is_dir {
                    Icon::new(if is_expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size_3p5()
                    .text_color(theme.muted_foreground)
                    .into_any_element()
                } else {
                    div().w(px(14.0)).flex_none().into_any_element()
                })
                .child(
                    Icon::new(match (is_dir, is_expanded) {
                        _ if is_archive_root => IconName::Archive,
                        (true, true) => IconName::FolderOpen,
                        (true, false) => IconName::Folder,
                        _ => IconName::FileText,
                    })
                    .size_4()
                    .text_color(if in_trail || is_open {
                        ring
                    } else {
                        theme.muted_foreground
                    }),
                )
                .map(|d| {
                    if renaming_this {
                        d.on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "escape" {
                                this.cancel_folder_rename(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().flex_1().child(Input::new(&self.folder_input).small()))
                    } else {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .when(is_dir && !in_trail, |d| {
                                    d.text_color(theme.muted_foreground)
                                })
                                .child(name),
                        )
                        .children(count.filter(|c| *c > 0).map(|c| {
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground.opacity(0.8))
                                .child(c.to_string())
                        }))
                    }
                });
            list = list.child(row.context_menu(file_ops::row_menu(
                ws.clone(),
                node.rel.clone(),
                entry,
            )));
        }
        list
    }

    /// "Archived" and a Restore button in the header while the open note is in
    /// the archive. It sits in the header, so the note below never shifts.
    pub(super) fn render_archived_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rel = self.session.rel.clone()?;
        if !glyphdex_core::archive::is_archived(&rel) {
            return None;
        }
        let theme = cx.theme().clone();
        // Amber, the theme's warning colour: "this note is not in the tree".
        let tone = theme.warning;
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .pl_2()
                .pr_0p5()
                .py_0p5()
                .rounded_md()
                .bg(tone.opacity(0.15))
                .text_color(tone)
                .child(Icon::new(IconName::Archive).size_3p5().text_color(tone))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Archived"),
                )
                .child(
                    Button::new("restore-archived")
                        .label("Restore")
                        .tooltip("Move the note back out of the archive")
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.restore_note(&rel, window, cx)
                        })),
                )
                .into_any_element(),
        )
    }

    /// The path of the open note in the header: every folder is a link that
    /// opens that folder in the tree.
    pub(super) fn render_breadcrumb(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rel = self.session.rel.clone()?;
        if !matches!(self.view, View::Note | View::Canvas) {
            return None;
        }
        let theme = cx.theme().clone();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .overflow_hidden()
            .text_sm();
        let crumb = |id: SharedString, label: String, target: String, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_1()
                .rounded_sm()
                .max_w(px(180.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .hover(|d| d.bg(theme.sidebar_accent).text_color(theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| this.reveal_folder(&target, cx)))
                .child(label)
        };
        let sep = || {
            Icon::new(IconName::ChevronRight)
                .size_3()
                .text_color(theme.muted_foreground.opacity(0.7))
        };
        bar = bar.child(crumb("crumb-root".into(), "Dex".into(), String::new(), cx));
        for (n, folder) in tree_nav::ancestors(&rel).into_iter().enumerate() {
            let label = folder.rsplit('/').next().unwrap_or(&folder).to_string();
            bar = bar
                .child(sep())
                .child(crumb(format!("crumb-{n}").into(), label, folder, cx));
        }
        let mut title = note_ops::stem(&rel).to_string();
        if let (View::Canvas, Some((id, _, _))) = (self.view, &self.canvas) {
            title = format!("{title} \u{b7} drawing {id}");
        }
        Some(
            bar.child(sep())
                .child(
                    div()
                        .px_1()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .into_any_element(),
        )
    }
}
