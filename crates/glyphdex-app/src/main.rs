//! glyphdex desktop app.
//!
//! Phase 0: gpui-component window. Phase 1 plugged in: open a vault, search,
//! backlinks. Phase 2: `{canvas: id}` placeholders render the drawing stored in
//! the note's frontmatter, inline, via a `MarkdownPlugin`. Phase 5 (in
//! progress): edit/preview with autosave, wikilink navigation, Home dashboard.
//!
//! Usage: `glyphdex [vault-dir]` (or set `GLYPHDEX_VAULT`). Without a vault the
//! built-in demo note opens (never saved to disk).
//!
//! Editing a note autosaves it into the vault. Point this at a COPY of a vault
//! until you trust it; saves refuse to overwrite a file that changed on disk.

mod agenda;
mod app_assets;
mod canvas;
mod canvas_editor;
#[cfg(test)]
mod canvas_perf;
mod canvas_plugin;
mod canvas_tool;
mod export;
mod home;
mod session;
mod task_edit;
mod theme;
mod workspace;

// Pure note editing, shared with glyphdex-mcp.
use glyphdex_core::{canvas_payload, edit_view, links, note_ops};

use glyphdex_core::Vault;
use gpui_kit::component::Theme;
use gpui_kit::*;

use workspace::Workspace;

fn main() {
    let vault_arg = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("GLYPHDEX_VAULT"))
        .map(std::path::PathBuf::from);

    let app = gpui_kit::application().with_assets(app_assets::AppAssets);
    // Closing the window leaves the app running (macOS convention). The Dock
    // icon, and the menu bar helper's `open`, then send "reopen": bring the
    // window back when there is none.
    let reopen_vault = vault_arg.clone();
    app.on_reopen(move |cx| {
        if cx.windows().is_empty() {
            open_main_window(reopen_vault.as_deref(), cx);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        canvas::fonts::init(cx);
        theme::init(cx);
        // Follow the OS light/dark appearance (requirement R5).
        Theme::sync_system_appearance(None, cx);
        open_main_window(vault_arg.as_deref(), cx);
    });
}

/// Open the Glyphdex window on `vault_path` (the demo note without one).
fn open_main_window(vault_path: Option<&std::path::Path>, cx: &mut App) {
    let vault = match vault_path.map(Vault::open) {
        Some(Ok(vault)) => Some(vault),
        Some(Err(e)) => {
            eprintln!("glyphdex: cannot open the vault ({e}); showing the demo note");
            None
        }
        None => None,
    };
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Glyphdex".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        let index_file = vault.as_ref().and_then(workspace::index_path);
        cx.new(|cx| {
            // Switch live when macOS changes between light and dark.
            cx.observe_window_appearance(window, |_, window, cx| {
                theme::apply(window.appearance().into(), cx);
            })
            .detach();
            Workspace::new(vault, index_file, true, window, cx)
        })
    })
    .expect("failed to open the glyphdex window");
    cx.activate(true);
}

#[cfg(test)]
mod tests {
    use super::workspace::load_note;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    const DEMO_NOTE: &str = include_str!("../assets/demo-note.md");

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
