//! glyphdex desktop app.
//!
//! Phase 0: gpui-component window. Phase 1 plugged in: open a vault, list its
//! notes, render the selected note. Phase 2: `{canvas: id}` placeholders render
//! the drawing stored in the note's frontmatter, inline, via a `MarkdownPlugin`.
//!
//! Usage: `glyphdex [vault-dir]` (or set `GLYPHDEX_VAULT`). Without a vault the
//! built-in demo note opens. The vault is only read, never written, by this
//! build.

mod canvas;
mod canvas_plugin;

use glyphdex_core::{BlockKind, Note, Vault, vault::NoteFile};
use gpui_kit::component::{
    ActiveTheme as _, Theme,
    text::{MarkdownExtensions, TextView},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use canvas_plugin::{CanvasPlugin, Scenes, load_scenes};

const DEMO_NOTE: &str = include_str!("../assets/demo-note.md");

/// A note ready to render: body without frontmatter plus its drawings.
struct LoadedNote {
    /// Bumped per load so the markdown view and parse cache never go stale.
    generation: u64,
    title: String,
    body: SharedString,
    scenes: Scenes,
    problems: Vec<String>,
}

fn load_note(rel: &str, source: &str, generation: u64) -> LoadedNote {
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
    LoadedNote {
        generation,
        title,
        body: note.source()[body_start..].to_string().into(),
        scenes,
        problems,
    }
}

struct Workspace {
    vault: Option<Vault>,
    files: Vec<NoteFile>,
    selected: Option<usize>,
    note: LoadedNote,
    generation: u64,
}

impl Workspace {
    fn demo() -> Self {
        Self {
            vault: None,
            files: Vec::new(),
            selected: None,
            note: load_note("demo", DEMO_NOTE, 0),
            generation: 0,
        }
    }

    fn with_vault(vault: Vault) -> Self {
        let mut files = vault.scan().unwrap_or_default();
        files.sort_by_key(|f| f.rel.to_lowercase());
        let mut ws = Self {
            vault: Some(vault),
            files,
            selected: None,
            note: load_note("demo", DEMO_NOTE, 0),
            generation: 0,
        };
        if !ws.files.is_empty() {
            ws.open(0);
        }
        ws
    }

    fn open(&mut self, index: usize) {
        let (Some(vault), Some(file)) = (&self.vault, self.files.get(index)) else {
            return;
        };
        self.generation += 1;
        let rel = file.rel.clone();
        self.note = match vault.read(&rel) {
            Ok(src) => load_note(&rel, &src, self.generation),
            Err(e) => LoadedNote {
                generation: self.generation,
                title: rel.clone(),
                body: format!("Could not read `{rel}`: {e}").into(),
                scenes: Scenes::default(),
                problems: Vec::new(),
            },
        };
        self.selected = Some(index);
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let n = &self.note;

        let extensions = MarkdownExtensions::default()
            .plugin(CanvasPlugin::new(n.scenes.clone()))
            .parser_revision(n.generation + 1);
        let note_view = TextView::markdown(format!("note-{}", n.generation), n.body.clone())
            .markdown_extensions(extensions)
            .selectable(true);

        let mut sidebar = div()
            .id("sidebar")
            .w(px(300.0))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border)
            .p_2()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(match &self.vault {
                        Some(v) => format!("{} notes · {}", self.files.len(), v.root().display()),
                        None => "demo note (no vault)".to_string(),
                    }),
            );
        for (i, f) in self.files.iter().enumerate() {
            let selected = self.selected == Some(i);
            sidebar = sidebar.child(
                div()
                    .id(("note", i))
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .text_sm()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(selected, |d| {
                        d.bg(theme.accent).text_color(theme.accent_foreground)
                    })
                    .hover(|d| d.bg(theme.accent))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open(i);
                        cx.notify();
                    }))
                    .child(f.rel.clone()),
            );
        }

        let mut main = div()
            .id("note-pane")
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .p_8()
            .child(
                div()
                    .max_w(px(920.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(n.title.clone()),
                    )
                    .child(note_view),
            );
        if !n.problems.is_empty() {
            main = main.child(
                div()
                    .mt_4()
                    .text_sm()
                    .text_color(rgb(0xd1242f))
                    .child(n.problems.join("\n")),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(sidebar)
            .child(main)
    }
}

fn main() {
    let vault_arg = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("GLYPHDEX_VAULT"));

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        // Follow the OS light/dark appearance (requirement R5).
        Theme::sync_system_appearance(None, cx);

        let workspace = match vault_arg.map(Vault::open) {
            Some(Ok(vault)) => Workspace::with_vault(vault),
            Some(Err(e)) => {
                eprintln!("glyphdex: cannot open the vault ({e}); showing the demo note");
                Workspace::demo()
            }
            None => Workspace::demo(),
        };

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Glyphdex".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| workspace))
            .expect("failed to open the glyphdex window");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    #[test]
    fn demo_note_loads_its_drawing_and_hides_the_payload() {
        let n = load_note("demo", DEMO_NOTE, 0);
        assert!(n.problems.is_empty(), "{:?}", n.problems);
        let arch = n.scenes.get("arch").expect("demo drawing `arch`");
        assert_eq!(arch.live().count(), 12);
        assert!(
            n.body.contains("{canvas: arch}"),
            "placeholder stays in the prose"
        );
        assert!(
            !n.body.contains("\"elements\""),
            "payload must not leak into the prose"
        );
        assert_eq!(n.title, "Welcome to glyphdex");
    }
}
