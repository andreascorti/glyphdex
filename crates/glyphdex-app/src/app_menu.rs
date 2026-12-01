//! The macOS menu bar menus (Glyphdex, File, Edit, View, Window), with the
//! shortcuts shown next to each item. Workspace items dispatch the same
//! actions as the shortcuts; Edit items reach the focused text field.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::*;

use crate::workspace::{
    CloseTab, CopyForConfluence, ExportConfluence, ExportMarkdown, Find, FindNext, FindPrev,
    FindReplace, FocusSearch, GoHome, InsertDrawing, NavBack, NavForward, NewFolder, NewNote,
    NextTab, OpenDex, OpenPalette, OpenSettings, PrevTab, RenameNote, RunSetup, ShowAbout,
    TakeTour, ToggleEditMode,
};

gpui_kit::actions!(
    glyphdex_app,
    [Quit, Hide, HideOthers, ShowAll, Minimize, Zoom]
);

pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        if let Some(w) = cx.active_window() {
            w.update(cx, |_, window, _| window.minimize_window()).ok();
        }
    });
    cx.on_action(|_: &Zoom, cx| {
        if let Some(w) = cx.active_window() {
            w.update(cx, |_, window, _| window.zoom_window()).ok();
        }
    });
    cx.set_menus(vec![
        Menu {
            name: "Glyphdex".into(),
            items: vec![
                MenuItem::action("About Glyphdex", ShowAbout),
                MenuItem::separator(),
                MenuItem::action("Settings\u{2026}", OpenSettings),
                MenuItem::action("Choose Dex\u{2026}", OpenDex),
                MenuItem::separator(),
                MenuItem::action("Hide Glyphdex", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit Glyphdex", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Note", NewNote),
                MenuItem::action("New Folder", NewFolder),
                MenuItem::action("Insert Drawing", InsertDrawing),
                MenuItem::separator(),
                MenuItem::action("Rename Note", RenameNote),
                MenuItem::separator(),
                MenuItem::action("Export as Markdown + SVG\u{2026}", ExportMarkdown),
                MenuItem::action("Export for Confluence\u{2026}", ExportConfluence),
                MenuItem::action("Copy for Confluence", CopyForConfluence),
            ],
            disabled: false,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Go to Anything\u{2026}", OpenPalette),
                MenuItem::action("Find in Note\u{2026}", Find),
                MenuItem::action("Find Next", FindNext),
                MenuItem::action("Find Previous", FindPrev),
                MenuItem::action("Find and Replace\u{2026}", FindReplace),
                MenuItem::separator(),
                MenuItem::action("Search Notes", FocusSearch),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Home", GoHome),
                MenuItem::separator(),
                MenuItem::action("Back", NavBack),
                MenuItem::action("Forward", NavForward),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Previous Tab", PrevTab),
                MenuItem::separator(),
                MenuItem::action("Toggle Read / Edit", ToggleEditMode),
            ],
            disabled: false,
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
            ],
            disabled: false,
        },
        Menu {
            name: "Help".into(),
            items: vec![
                MenuItem::action("Take the Tour", TakeTour),
                MenuItem::action("Run Setup Again\u{2026}", RunSetup),
            ],
            disabled: false,
        },
    ]);
}
