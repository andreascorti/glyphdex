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
mod app_menu;
mod canvas;
mod canvas_editor;
#[cfg(test)]
mod canvas_perf;
mod canvas_plugin;
mod canvas_tool;
mod clean;
mod completion;
mod export;
mod graph_view;
mod home;
mod import;
mod live_editor;
mod live_preview;
mod menubar_launch;
mod outline;
mod palette;
mod session;
mod suggestions;
mod tabs;
mod task_edit;
mod theme;
mod tree_nav;
mod updates;
mod workspace;

// Pure note editing, shared with glyphdex-mcp.
use glyphdex_core::{canvas_payload, edit_view, links, note_ops};

use glyphdex_core::Vault;
use gpui_kit::component::Theme;
use gpui_kit::*;

use workspace::Workspace;

fn main() {
    // `glyphdex --import <obsidian vault> <new dex folder>`: create a dex
    // without opening a window (the same as Settings, Create dex from vault).
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // `glyphdex --clean <dex> [--apply]`: apply the safe suggestions.
    if args.get(1).is_some_and(|a| a == "--clean") {
        std::process::exit(clean::main(&args));
    }
    if args.get(1).is_some_and(|a| a == "--import") {
        let (Some(src), Some(dest)) = (args.get(2), args.get(3)) else {
            eprintln!("usage: glyphdex --import <obsidian vault> <new dex folder>");
            std::process::exit(2);
        };
        match import::import_obsidian(std::path::Path::new(src), std::path::Path::new(dest)) {
            Ok(r) => {
                println!("{}", r.summary());
                for l in &r.drawings_left {
                    println!("  left: {l}");
                }
                return;
            }
            Err(e) => {
                eprintln!("glyphdex: import failed: {e}");
                std::process::exit(1);
            }
        }
    }
    // The dex: a path argument, else GLYPHDEX_DEX / GLYPHDEX_VAULT, else Settings.
    let config = glyphdex_core::config::Config::load();
    let vault_arg = glyphdex_core::config::resolve_dex(
        std::env::args_os().nth(1).map(std::path::PathBuf::from),
        &config,
    );
    let appearance = config.appearance;

    let app = gpui_kit::application().with_assets(app_assets::AppAssets);
    // Closing the window leaves the app running (macOS convention). The Dock
    // icon then sends "reopen": bring the window back when there is none.
    app.on_reopen(|cx| {
        if live_window(cx).is_none() {
            let vault = LAST_VAULT.with(|v| v.borrow().clone());
            open_main_window(vault.as_deref(), cx);
        }
    });
    // `glyphdex://open?...` links (the menu bar helper's task cards). The
    // callback has no app context, so links are queued and handled by a
    // short poll on the main thread.
    let queue: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let incoming = queue.clone();
    app.on_open_urls(move |urls| {
        if let Ok(mut q) = incoming.lock() {
            q.extend(urls);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        workspace::bind_keys(cx);
        canvas::fonts::init(cx);
        theme::init(cx);
        // Follow the OS light/dark appearance (requirement R5), unless
        // Settings picked one.
        Theme::sync_system_appearance(None, cx);
        theme::set_appearance(appearance, cx.window_appearance().into(), cx);
        app_menu::install(cx);
        menubar_launch::ensure_running();
        // The update service lives for the whole app (ADR 0017).
        let updates = cx.new(|cx| {
            let mut service = updates::UpdateService::new(&config);
            service.start(cx);
            service
        });
        cx.set_global(updates::GlobalUpdates(updates));
        // A launch from a link opens the link's vault instead of the demo.
        let first_link = queue.lock().ok().and_then(|q| q.first().cloned());
        let link_vault = first_link
            .as_deref()
            .and_then(glyphdex_core::open_url::parse)
            .and_then(|r| r.vault)
            .map(std::path::PathBuf::from);
        open_main_window(vault_arg.or(link_vault).as_deref(), cx);
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let urls: Vec<String> = queue
                    .lock()
                    .map(|mut q| std::mem::take(&mut *q))
                    .unwrap_or_default();
                if !urls.is_empty() {
                    cx.update(|cx| handle_links(&urls, cx));
                }
            }
        })
        .detach();
    });
}

thread_local! {
    /// The main window and its workspace, for links and reopen.
    static MAIN: std::cell::RefCell<Option<(AnyWindowHandle, WeakEntity<Workspace>)>> =
        const { std::cell::RefCell::new(None) };
    /// The vault the last window showed, reopened from the Dock.
    static LAST_VAULT: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The dex the window shows now (Settings changed it): reopening from the
/// Dock and links without a dex use it.
pub fn remember_dex(root: &std::path::Path) {
    LAST_VAULT.with(|v| *v.borrow_mut() = Some(root.to_path_buf()));
}

/// The main window when it is still open.
fn live_window(cx: &App) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
    let (handle, ws) = MAIN.with(|m| m.borrow().clone())?;
    let ws = ws.upgrade()?;
    cx.windows().contains(&handle).then_some((handle, ws))
}

/// Show what `glyphdex://open` links ask for: the vault (opening a window,
/// or replacing one showing another vault), then the note or Home.
fn handle_links(urls: &[String], cx: &mut App) {
    for u in urls {
        eprintln!("glyphdex: link {u}");
    }
    for req in urls
        .iter()
        .filter_map(|u| glyphdex_core::open_url::parse(u))
    {
        let wanted = req.vault.as_deref().map(std::path::Path::new);
        let same_vault = |ws: &Entity<Workspace>, cx: &App| match (wanted, ws.read(cx).vault_root())
        {
            (None, _) => true,
            (Some(w), Some(r)) => w.canonicalize().ok() == r.canonicalize().ok(),
            (Some(_), None) => false,
        };
        let target = match live_window(cx) {
            Some((h, ws)) if same_vault(&ws, cx) => Some((h, ws)),
            Some((h, _)) => {
                h.update(cx, |_, window, _| window.remove_window()).ok();
                None
            }
            None => None,
        };
        let (handle, ws) = match target {
            Some(t) => t,
            None => {
                let vault = wanted
                    .map(std::path::Path::to_path_buf)
                    .or_else(|| LAST_VAULT.with(|v| v.borrow().clone()));
                open_main_window(vault.as_deref(), cx);
                match live_window(cx) {
                    Some(t) => t,
                    None => continue,
                }
            }
        };
        handle
            .update(cx, |_, window, cx| {
                ws.update(cx, |ws, cx| match req.note.as_deref() {
                    _ if req.settings => ws.open_settings(window, cx),
                    _ if req.review => ws.open_review(window, cx),
                    _ if req.updates => ws.show_updates(cx),
                    Some(note) => ws.open_note(note, window, cx),
                    None => ws.go_home(window, cx),
                });
                window.activate_window();
            })
            .ok();
        cx.activate(true);
    }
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
    LAST_VAULT.with(|v| *v.borrow_mut() = vault.as_ref().map(|v| v.root().to_path_buf()));
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Glyphdex".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        let index_file = vault.as_ref().and_then(workspace::index_path);
        cx.new(|cx| {
            // Switch live when macOS changes between light and dark.
            cx.observe_window_appearance(window, |_, window, cx| {
                theme::system_changed(window.appearance().into(), cx);
            })
            .detach();
            Workspace::new(vault, index_file, true, window, cx)
        })
    })
    .expect("failed to open the glyphdex window");
    MAIN.with(|m| *m.borrow_mut() = Some((opened.0, opened.1.downgrade())));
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
