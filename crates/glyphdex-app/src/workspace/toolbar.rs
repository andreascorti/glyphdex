//! The formatting toolbar of the Edit mode (ADR 0016): buttons for what a
//! writer needs, so nobody has to know Markdown. A fixed bar sits under the
//! tabs; the same commands run from the floating bar over a selection.
//!
//! Every button is one [`FormatCmd`] on the live editor, which applies it as a
//! single undo step through the pure functions of `glyphdex_live::format`.
//! The bar is its own view so it follows the caret: it re-renders whenever
//! the editor does.

use glyphdex_live::format::{Active, ListKind};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::live_editor::{FormatCmd, LiveEditor};
use glyphdex_core::setup::Target;

/// What a button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cmd {
    Format(FormatCmd),
    /// Open the link panel.
    Link,
    /// Insert a drawing (the workspace's own command).
    Drawing,
}

/// The widths below which groups move into the More menu.
const FULL: f32 = 780.0;
const NO_INSERT: f32 = 650.0;
const NO_BLOCKS: f32 = 500.0;

/// The note types of the Callout menu.
const CALLOUTS: [(&str, &str); 3] = [("note", "Note"), ("tip", "Tip"), ("warning", "Warning")];

/// Table sizes of the Table menu, as (columns, body rows).
const TABLES: [(usize, usize); 6] = [(2, 2), (3, 3), (4, 3), (5, 4), (3, 6), (6, 6)];

pub(super) struct FormatToolbar {
    editor: Entity<LiveEditor>,
    ws: WeakEntity<Workspace>,
    /// Width available to the bar; the Workspace sets it each frame.
    pub room: Pixels,
    /// The fixed bar is shown (the setting). The link panel works anyway.
    pub show_bar: bool,
    pub(super) link_open: bool,
    link_existing: bool,
    pub(super) link_text: Entity<InputState>,
    pub(super) link_url: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl FormatToolbar {
    pub fn new(
        editor: Entity<LiveEditor>,
        ws: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let link_text = cx.new(|cx| InputState::new(window, cx).placeholder("Text to show"));
        let link_url = cx.new(|cx| InputState::new(window, cx).placeholder("https://"));
        let subs = vec![
            // Follow the caret: the editor notifies on every move.
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &link_url,
                window,
                |this: &mut Self, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.apply_link(false, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &link_text,
                window,
                |this: &mut Self, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.apply_link(false, window, cx);
                    }
                },
            ),
        ];
        Self {
            editor,
            ws,
            room: px(1200.0),
            show_bar: true,
            link_open: false,
            link_existing: false,
            link_text,
            link_url,
            _subs: subs,
        }
    }

    /// Run one command on the editor.
    pub fn run(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::Format(c) => self.editor.update(cx, |e, cx| e.format(c, window, cx)),
            Cmd::Link => self.open_link(window, cx),
            Cmd::Drawing => {
                if let Some(ws) = self.ws.upgrade() {
                    ws.update(cx, |w, cx| w.insert_drawing(window, cx));
                }
            }
        }
    }

    /// Show the link panel, filled from the link under the caret or the
    /// selected text.
    pub fn open_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, url, existing) = self.editor.read(cx).link_seed();
        self.link_existing = existing;
        self.link_text
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.link_url
            .update(cx, |s, cx| s.set_value(url, window, cx));
        self.link_open = true;
        let h = self.link_url.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.link_open {
            self.link_open = false;
            let h = self.editor.read(cx).focus_handle(cx);
            window.focus(&h, cx);
            cx.notify();
        }
    }

    /// Make the link (`remove`: take it off, keep its text).
    pub(super) fn apply_link(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.link_text.read(cx).value().trim().to_string();
        let url = if remove {
            String::new()
        } else {
            self.link_url.read(cx).value().trim().to_string()
        };
        self.link_open = false;
        self.editor.update(cx, |e, cx| {
            e.format(FormatCmd::Link { label, url }, window, cx)
        });
        cx.notify();
    }

    fn btn(
        &self,
        id: &'static str,
        icon: IconName,
        tip: &str,
        active: bool,
        cmd: Cmd,
        cx: &mut Context<Self>,
    ) -> Button {
        tool_button(id, icon, tip, active, cmd, cx.entity())
    }

    fn sep(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(1.0))
            .h(px(16.0))
            .mx_1()
            .flex_none()
            .bg(cx.theme().border)
    }

    fn heading_button(&self, a: &Active, cx: &mut Context<Self>) -> impl IntoElement {
        heading_menu(a, cx.entity())
    }

    fn callout_button(&self, a: &Active, cx: &mut Context<Self>) -> impl IntoElement {
        let current = a.callout.clone();
        let this = cx.entity();
        Button::new("fmt-callout")
            .icon(Icon::new(IconName::MessageSquareQuote))
            .tooltip("Callout: a highlighted note, tip or warning")
            .ghost()
            .small()
            .selected(current.is_some())
            .dropdown_menu(move |menu, _, _| {
                CALLOUTS.iter().fold(menu, |menu, (kind, name)| {
                    let this = this.clone();
                    let on = current.as_deref() == Some(*kind);
                    menu.item(PopupMenuItem::new(*name).checked(on).on_click(
                        move |_, window, cx| {
                            this.update(cx, |t, cx| {
                                t.run(Cmd::Format(FormatCmd::Callout(kind)), window, cx)
                            })
                        },
                    ))
                })
            })
    }

    fn table_button(&self, a: &Active, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        Button::new("fmt-table")
            .icon(Icon::new(IconName::Table))
            .tooltip("Insert a table")
            .ghost()
            .small()
            .selected(a.table)
            .dropdown_menu(move |menu, _, _| {
                TABLES.iter().fold(menu, |menu, (cols, rows)| {
                    let this = this.clone();
                    let (cols, rows) = (*cols, *rows);
                    menu.item(
                        PopupMenuItem::new(format!("{cols} columns, {rows} rows")).on_click(
                            move |_, window, cx| {
                                this.update(cx, |t, cx| {
                                    t.run(Cmd::Format(FormatCmd::Table(rows, cols)), window, cx)
                                })
                            },
                        ),
                    )
                })
            })
    }

    /// The items of the groups that did not fit, as a More menu.
    fn more_button(
        &self,
        hidden: Vec<(&'static str, Cmd)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let this = cx.entity();
        Button::new("fmt-more")
            .icon(Icon::new(IconName::Ellipsis))
            .tooltip("More formatting")
            .ghost()
            .small()
            .dropdown_menu(move |menu, _, _| {
                hidden.iter().fold(menu, |menu, (label, cmd)| {
                    let this = this.clone();
                    let cmd = cmd.clone();
                    menu.item(PopupMenuItem::new(*label).on_click(move |_, window, cx| {
                        this.update(cx, |t, cx| t.run(cmd.clone(), window, cx))
                    }))
                })
            })
    }

    fn link_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .id("link-panel")
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_link(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .w(px(220.0))
                    .child(Input::new(&self.link_text).small()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.0))
                    .child(Input::new(&self.link_url).small()),
            )
            .child(
                Button::new("link-apply")
                    .label(if self.link_existing {
                        "Update"
                    } else {
                        "Add link"
                    })
                    .primary()
                    .small()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.apply_link(false, window, cx)),
                    ),
            )
            .when(self.link_existing, |d| {
                d.child(
                    Button::new("link-remove")
                        .label("Remove link")
                        .ghost()
                        .small()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.apply_link(true, window, cx)),
                        ),
                )
            })
            .child(
                Button::new("link-cancel")
                    .label("Cancel")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.close_link(window, cx))),
            )
    }
}

/// One icon button that runs `cmd` on the toolbar `bar`.
fn tool_button(
    id: &'static str,
    icon: IconName,
    tip: &str,
    active: bool,
    cmd: Cmd,
    bar: Entity<FormatToolbar>,
) -> Button {
    Button::new(id)
        .icon(Icon::new(icon))
        .tooltip(tip.to_string())
        .ghost()
        .small()
        .selected(active)
        .on_click(move |_, window, cx| {
            bar.update(cx, |t, cx| t.run(cmd.clone(), window, cx));
        })
}

/// The Paragraph / Heading dropdown, showing the level at the caret.
fn heading_menu(a: &Active, bar: Entity<FormatToolbar>) -> impl IntoElement {
    let label = a
        .heading
        .map_or("Paragraph".to_string(), |n| format!("Heading {n}"));
    let current = a.heading.map_or(0, usize::from);
    Button::new("fmt-heading")
        .label(label)
        .icon(Icon::new(IconName::ChevronDown))
        .tooltip("Paragraph or heading (Cmd+1 to 3 for headings)")
        .ghost()
        .small()
        .dropdown_menu(move |menu, _, _| {
            (0..=4usize).fold(menu, |menu, level| {
                let bar = bar.clone();
                let name = if level == 0 {
                    "Paragraph".to_string()
                } else {
                    format!("Heading {level}")
                };
                menu.item(PopupMenuItem::new(name).checked(current == level).on_click(
                    move |_, window, cx| {
                        bar.update(cx, |t, cx| {
                            t.run(Cmd::Format(FormatCmd::Heading(level)), window, cx)
                        })
                    },
                ))
            })
        })
}

/// The floating bar over a text selection (the inline subset of the toolbar).
pub(super) struct SelectionBar {
    editor: Entity<LiveEditor>,
    bar: Entity<FormatToolbar>,
    /// Shown at all: Edit mode with the toolbar setting on.
    pub enabled: bool,
    _sub: Subscription,
}

impl SelectionBar {
    pub fn new(
        editor: Entity<LiveEditor>,
        bar: Entity<FormatToolbar>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            bar,
            enabled: true,
            _sub: sub,
        }
    }
}

impl Render for SelectionBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ed = self.editor.read(cx);
        let anchor = ed.selection_anchor().filter(|_| self.enabled);
        let a = ed.active_formats();
        let hidden =
            anchor.is_none() || a.code_block.is_some() || a.table || self.bar.read(cx).link_open;
        let Some((x, y, line, width)) = anchor.filter(|_| !hidden) else {
            return div().into_any_element();
        };
        const W: f32 = 330.0;
        const H: f32 = 38.0;
        let left = x.min(width - px(W + 8.0)).max(px(8.0));
        // Above the selection; below it when there is no room.
        let top = if y < px(H + 8.0) {
            y + line + px(6.0)
        } else {
            y - px(H + 6.0)
        };
        let bar = self.bar.clone();
        let b = |id, icon, tip: &str, on, cmd| tool_button(id, icon, tip, on, cmd, bar.clone());
        div()
            .id("selection-bar")
            .absolute()
            .left(left)
            .top(top)
            .h(px(H))
            .flex()
            .items_center()
            .gap_0p5()
            .px_1()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .occlude()
            // A press on the bar must not move the editor's selection.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(heading_menu(&a, bar.clone()))
            .child(b(
                "sel-bold",
                IconName::Bold,
                "Bold (Cmd+B)",
                a.bold,
                Cmd::Format(FormatCmd::Bold),
            ))
            .child(b(
                "sel-italic",
                IconName::Italic,
                "Italic (Cmd+I)",
                a.italic,
                Cmd::Format(FormatCmd::Italic),
            ))
            .child(b(
                "sel-strike",
                IconName::Strikethrough,
                "Strikethrough (Shift+Cmd+X)",
                a.strike,
                Cmd::Format(FormatCmd::Strike),
            ))
            .child(b(
                "sel-code",
                IconName::Code,
                "Inline code (Shift+Cmd+C)",
                a.code,
                Cmd::Format(FormatCmd::Code),
            ))
            .child(b(
                "sel-link",
                IconName::Link,
                "Link (Shift+Cmd+K)",
                a.link,
                Cmd::Link,
            ))
            .into_any_element()
    }
}

impl Render for FormatToolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let a = self.editor.read(cx).active_formats();
        let room: f32 = self.room.into();
        let show_insert = room >= FULL;
        let show_blocks = room >= NO_INSERT;
        let show_lists = room >= NO_BLOCKS;
        let fmt = |c: FormatCmd| Cmd::Format(c);

        // What the narrow bar moves into the More menu.
        let mut hidden: Vec<(&'static str, Cmd)> = Vec::new();
        if !show_lists {
            hidden.extend([
                ("Bulleted list", fmt(FormatCmd::List(ListKind::Bullet))),
                ("Numbered list", fmt(FormatCmd::List(ListKind::Ordered))),
                ("Task list", fmt(FormatCmd::List(ListKind::Task))),
                ("Indent", fmt(FormatCmd::Indent)),
                ("Outdent", fmt(FormatCmd::Outdent)),
            ]);
        }
        if !show_blocks {
            hidden.extend([
                ("Quote", fmt(FormatCmd::Quote)),
                ("Callout: note", fmt(FormatCmd::Callout("note"))),
                ("Callout: tip", fmt(FormatCmd::Callout("tip"))),
                ("Callout: warning", fmt(FormatCmd::Callout("warning"))),
                ("Code block", fmt(FormatCmd::CodeBlock)),
                ("Divider", fmt(FormatCmd::Rule)),
                ("Table 3 \u{d7} 3", fmt(FormatCmd::Table(3, 3))),
            ]);
        }
        if !show_insert {
            hidden.extend([
                ("Link to a note", fmt(FormatCmd::Wikilink)),
                ("Drawing", Cmd::Drawing),
                ("Mermaid diagram", fmt(FormatCmd::Mermaid)),
            ]);
        }

        let bar = div()
            .id("format-toolbar")
            .flex()
            .items_center()
            .gap_0p5()
            .px_3()
            .py_1()
            .flex_none()
            .overflow_hidden()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(self.heading_button(&a, cx))
            .child(self.sep(cx))
            .child(self.btn(
                "fmt-bold",
                IconName::Bold,
                "Bold (Cmd+B)",
                a.bold,
                fmt(FormatCmd::Bold),
                cx,
            ))
            .child(self.btn(
                "fmt-italic",
                IconName::Italic,
                "Italic (Cmd+I)",
                a.italic,
                fmt(FormatCmd::Italic),
                cx,
            ))
            .child(self.btn(
                "fmt-strike",
                IconName::Strikethrough,
                "Strikethrough (Shift+Cmd+X)",
                a.strike,
                fmt(FormatCmd::Strike),
                cx,
            ))
            .child(self.btn(
                "fmt-code",
                IconName::Code,
                "Inline code (Shift+Cmd+C)",
                a.code,
                fmt(FormatCmd::Code),
                cx,
            ))
            .child(self.btn(
                "fmt-link",
                IconName::Link,
                "Link (Shift+Cmd+K)",
                a.link,
                Cmd::Link,
                cx,
            ))
            .when(show_lists, |d| {
                d.child(self.sep(cx))
                    .child(self.btn(
                        "fmt-bullet",
                        IconName::List,
                        "Bulleted list (Shift+Cmd+8)",
                        a.bullet,
                        fmt(FormatCmd::List(ListKind::Bullet)),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-numbered",
                        IconName::ListOrdered,
                        "Numbered list (Shift+Cmd+7)",
                        a.ordered,
                        fmt(FormatCmd::List(ListKind::Ordered)),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-task",
                        IconName::ListTodo,
                        "Task list (Shift+Cmd+9)",
                        a.task,
                        fmt(FormatCmd::List(ListKind::Task)),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-outdent",
                        IconName::ListIndentDecrease,
                        "Outdent (Shift+Tab)",
                        false,
                        fmt(FormatCmd::Outdent),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-indent",
                        IconName::ListIndentIncrease,
                        "Indent (Tab)",
                        false,
                        fmt(FormatCmd::Indent),
                        cx,
                    ))
            })
            .when(show_blocks, |d| {
                d.child(self.sep(cx))
                    .child(self.btn(
                        "fmt-quote",
                        IconName::TextQuote,
                        "Quote (Shift+Cmd+.)",
                        a.quote && a.callout.is_none(),
                        fmt(FormatCmd::Quote),
                        cx,
                    ))
                    .child(self.callout_button(&a, cx))
                    .child(self.btn(
                        "fmt-codeblock",
                        IconName::SquareCode,
                        "Code block (Opt+Cmd+C)",
                        a.code_block.as_deref() == Some(""),
                        fmt(FormatCmd::CodeBlock),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-rule",
                        IconName::SeparatorHorizontal,
                        "Divider line",
                        false,
                        fmt(FormatCmd::Rule),
                        cx,
                    ))
                    .child(self.table_button(&a, cx))
            })
            .when(show_insert, |d| {
                d.child(self.sep(cx))
                    .child(self.btn(
                        "fmt-wiki",
                        IconName::Brackets,
                        "Link to a note: type to search",
                        a.wikilink,
                        fmt(FormatCmd::Wikilink),
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-drawing",
                        IconName::ImagePlus,
                        "Insert a drawing (Shift+Cmd+D)",
                        false,
                        Cmd::Drawing,
                        cx,
                    ))
                    .child(self.btn(
                        "fmt-mermaid",
                        IconName::Workflow,
                        "Insert a Mermaid diagram",
                        a.code_block.as_deref() == Some("mermaid"),
                        fmt(FormatCmd::Mermaid),
                        cx,
                    ))
            })
            .when(!hidden.is_empty(), |d| {
                d.child(self.sep(cx)).child(self.more_button(hidden, cx))
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .when(self.show_bar, |d| d.child(bar))
            .when(self.link_open, |d| d.child(self.link_panel(cx)))
    }
}

impl Workspace {
    /// The toolbar under the tabs, in the Edit mode of a note only.
    pub(super) fn render_format_toolbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editing = self.view == super::View::Note
            && self.mode == super::Mode::Edit
            && self.config.edit_mode == glyphdex_core::config::EditMode::Live;
        if !editing {
            return None;
        }
        // The window less the navigation rail and the sidebar.
        let taken = 56.0 + if self.sidebar_open { 300.0 } else { 0.0 };
        let room = (window.viewport_size().width - px(taken)).max(px(0.0));
        // The tour shows the bar even when the setting hides it.
        let tour_here = self.tour_target() == Some(Target::FormatToolbar);
        let show = self.config.format_toolbar || tour_here;
        self.format_toolbar.update(cx, |b, _| {
            b.room = room;
            b.show_bar = show;
        });
        self.selection_bar
            .update(cx, |b, _| b.enabled = self.config.format_toolbar);
        let theme = cx.theme().clone();
        let ring = div()
            .border_2()
            .border_color(if tour_here {
                theme.primary
            } else {
                theme.primary.opacity(0.0)
            })
            .child(self.format_toolbar.clone());
        Some(ring.into_any_element())
    }
}

impl Workspace {
    /// The floating bar, to sit over the editor.
    pub(super) fn render_selection_bar(&self) -> Option<AnyElement> {
        (self.mode == super::Mode::Edit).then(|| self.selection_bar.clone().into_any_element())
    }
}
