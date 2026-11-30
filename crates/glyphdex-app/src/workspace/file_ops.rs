//! Vault file management from the sidebar: delete notes and folders (moved
//! to the macOS Trash, so they can be dragged back out), and create and
//! rename folders. A folder rename moves every note inside it and rewrites
//! the links that pointed at them, like a note rename does.

use std::{path::Path, rc::Rc};

use glyphdex_core::vault::NoteFile;
use gpui_kit::*;

use super::{View, Workspace};
use crate::{note_ops, session::Session};

/// Moves a path to the Trash. Swappable so tests never touch the real Trash.
pub(super) type Trasher = Rc<dyn Fn(&Path) -> Result<(), String>>;

/// The system Trash through `NSFileManager.trashItemAtURL`. The `trash`
/// crate's default asks Finder over AppleScript, which macOS refuses without
/// Automation permission ("privilege violation", -10004). Trade-off: Finder's
/// Put Back may not be offered; the item can still be dragged out of the Trash.
pub(super) fn system_trash() -> Trasher {
    Rc::new(|p: &Path| {
        #[cfg(target_os = "macos")]
        let ctx = {
            use trash::macos::{DeleteMethod, TrashContextExtMacos as _};
            let mut c = trash::TrashContext::new();
            c.set_delete_method(DeleteMethod::NsFileManager);
            c
        };
        #[cfg(not(target_os = "macos"))]
        let ctx = trash::TrashContext::new();
        ctx.delete(p).map_err(|e| e.to_string())
    })
}

/// A menu item's action on the workspace.
type MenuAction = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// What a sidebar row refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Note,
    Folder,
}

impl Workspace {
    /// Notes inside folder `dir` (any depth).
    fn notes_under(&self, dir: &str) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| note_ops::rebase(&f.rel, dir, dir).is_some())
            .map(|f| f.rel.clone())
            .collect()
    }

    fn open_is_under(&self, dir: &str) -> bool {
        self.session
            .rel
            .as_deref()
            .is_some_and(|r| note_ops::rebase(r, dir, dir).is_some())
    }

    /// Ask first, then move a note or folder to the Trash.
    pub(super) fn confirm_delete(
        &mut self,
        rel: String,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, detail) = match entry {
            Entry::Note => (
                note_ops::stem(&rel).to_string(),
                "You can drag it back out of the Trash.".to_string(),
            ),
            Entry::Folder => {
                let n = self.notes_under(&rel).len();
                (
                    note_ops::base_name(&rel).to_string(),
                    format!(
                        "The folder and everything in it ({n} note{}) go to the Trash. \
                         You can drag it back out of the Trash.",
                        if n == 1 { "" } else { "s" }
                    ),
                )
            }
        };
        eprintln!("glyphdex: confirm delete {rel:?} ({entry:?})");
        let targets = match entry {
            Entry::Note => vec![rel.clone()],
            Entry::Folder => self.notes_under(&rel),
        };
        let linking = self.notes_linking_to(&targets);
        if !linking.is_empty() {
            self.confirm_delete_linked(rel, entry, name, &linking, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Move \u{201c}{name}\u{201d} to the Trash?"),
            Some(&detail),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let a = answer.await;
            eprintln!("glyphdex: delete prompt answered {a:?}");
            if a == Ok(0) {
                this.update_in(cx, |ws, window, cx| {
                    ws.delete_entry(&rel, entry, window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Notes outside `targets` that link to one of them, with how many links.
    fn notes_linking_to(&self, targets: &[String]) -> Vec<(String, usize)> {
        let Some(vault) = &self.vault else {
            return Vec::new();
        };
        self.files
            .iter()
            .filter(|f| !targets.contains(&f.rel))
            .filter_map(|f| {
                let text = vault.read(&f.rel).ok()?;
                let n = note_ops::count_links_to(&text, &self.files, targets);
                (n > 0).then(|| (f.rel.clone(), n))
            })
            .collect()
    }

    /// The delete prompt when other notes link here: say so, and let the user
    /// choose what becomes of those links.
    fn confirm_delete_linked(
        &mut self,
        rel: String,
        entry: Entry,
        name: String,
        linking: &[(String, usize)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let links: usize = linking.iter().map(|(_, n)| n).sum();
        let mut names: Vec<&str> = linking.iter().map(|(r, _)| note_ops::stem(r)).collect();
        names.sort_unstable();
        let shown = if names.len() > 5 {
            format!("{}, and {} more", names[..5].join(", "), names.len() - 5)
        } else {
            names.join(", ")
        };
        let what = if entry == Entry::Folder {
            "its notes"
        } else {
            "it"
        };
        let detail = format!(
            "{n} note{s} link{v} to {what} ({links} link{ls}): {shown}.\n\n\
             Keep as plain text: [[{name}]] becomes {name}.\n\
             Remove the links: the links are taken out of the text.\n\n\
             The {kind} goes to the Trash; you can drag it back out.",
            n = linking.len(),
            s = if linking.len() == 1 { "" } else { "s" },
            v = if linking.len() == 1 { "s" } else { "" },
            ls = if links == 1 { "" } else { "s" },
            kind = if entry == Entry::Folder {
                "folder"
            } else {
                "note"
            },
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Move \u{201c}{name}\u{201d} to the Trash?"),
            Some(&detail),
            &["Keep as plain text", "Remove the links", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let how = match answer.await {
                Ok(0) => note_ops::Unlink::PlainText,
                Ok(1) => note_ops::Unlink::Remove,
                _ => return,
            };
            this.update_in(cx, |ws, window, cx| {
                ws.delete_and_unlink(&rel, entry, how, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Move `rel` to the Trash, then rewrite the links other notes had to it
    /// (`how`). The links change only once the delete succeeded.
    pub(super) fn delete_and_unlink(
        &mut self,
        rel: &str,
        entry: Entry,
        how: note_ops::Unlink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let files_before = self.files.clone();
        let targets = match entry {
            Entry::Note => vec![rel.to_string()],
            Entry::Folder => self.notes_under(rel),
        };
        self.delete_entry(rel, entry, window, cx);
        if vault.resolve(rel).is_ok_and(|p| p.exists()) {
            return; // the delete failed; its notice says why
        }
        let mut updated = 0;
        let mut failed = Vec::new();
        for f in files_before.iter().filter(|f| !targets.contains(&f.rel)) {
            let Ok(text) = vault.read(&f.rel) else {
                continue;
            };
            let Some(out) = note_ops::unlink_many(&text, &files_before, &targets, how) else {
                continue;
            };
            match vault.write_atomic(&f.rel, &out) {
                Ok(()) => {
                    updated += 1;
                    if self.session.rel.as_deref() == Some(f.rel.as_str()) {
                        self.session = Session::open(Some(f.rel.clone()), out.clone());
                        self.load_into_editor(out, window, cx);
                        self.refresh_note();
                    }
                }
                Err(_) => failed.push(note_ops::stem(&f.rel).to_string()),
            }
        }
        self.rescan_vault(&vault);
        let name = match entry {
            Entry::Note => note_ops::stem(rel),
            Entry::Folder => note_ops::base_name(rel),
        };
        let notes = format!("{updated} note{}", if updated == 1 { "" } else { "s" });
        let mut msg = match how {
            note_ops::Unlink::PlainText => format!(
                "Moved \u{201c}{name}\u{201d} to the Trash; its links are plain text in {notes}"
            ),
            note_ops::Unlink::Remove => format!(
                "Moved \u{201c}{name}\u{201d} to the Trash; its links were removed from {notes}"
            ),
        };
        if !failed.is_empty() {
            msg.push_str(&format!(". Not updated: {}", failed.join(", ")));
        }
        self.notice = Some(msg);
        cx.notify();
    }

    /// Ask, then move the open tasks of note `rel` into the Inbox.
    pub(super) fn confirm_move_open_tasks(
        &mut self,
        rel: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_save(cx);
        let n = vault
            .read(&rel)
            .ok()
            .and_then(|t| glyphdex_core::inbox::take_open_tasks(&t))
            .map_or(0, |(_, lines)| {
                lines
                    .iter()
                    .filter(|l| glyphdex_core::Note::parse(l).tasks.len() == 1)
                    .count()
            });
        if n == 0 {
            self.notice = Some(format!(
                "\u{201c}{}\u{201d} has no open tasks",
                note_ops::stem(&rel)
            ));
            cx.notify();
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            &format!(
                "Move {n} open task{} to the Inbox?",
                if n == 1 { "" } else { "s" }
            ),
            Some(&format!(
                "They are taken out of \u{201c}{}\u{201d} and added to the Inbox on Home. A copy of the note is kept in .glyphdex/backup first.",
                note_ops::stem(&rel)
            )),
            &["Move to Inbox", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |ws, window, cx| ws.move_open_tasks(&rel, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Move the open tasks of note `rel` into the Inbox, now.
    pub(super) fn move_open_tasks(
        &mut self,
        rel: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_save(cx);
        let today = chrono::Local::now().date_naive();
        match glyphdex_core::inbox::move_open_tasks(&vault, rel, today) {
            Ok(0) => self.notice = Some("No open tasks to move".into()),
            Ok(n) => {
                if self.session.rel.as_deref() == Some(rel)
                    && let Ok(text) = vault.read(rel)
                {
                    self.session = Session::open(Some(rel.to_string()), text.clone());
                    self.load_into_editor(text, window, cx);
                    self.refresh_note();
                }
                self.rescan_vault(&vault);
                self.notice = Some(format!(
                    "Moved {n} open task{} to the Inbox. A copy of the note is in .glyphdex/backup",
                    if n == 1 { "" } else { "s" }
                ));
            }
            Err(e) => self.notice = Some(format!("Could not move the tasks: {e}")),
        }
        cx.notify();
    }

    /// Move a note or folder to the Trash, now. The open note is closed first
    /// when it is (inside) what goes, after saving pending edits.
    pub(super) fn delete_entry(
        &mut self,
        rel: &str,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_save(cx);
        let path = match vault.resolve(rel) {
            Ok(p) if p.exists() && p != vault.root() => p,
            _ => {
                self.notice = Some(format!("{rel} no longer exists"));
                cx.notify();
                return;
            }
        };
        let closes_open = match entry {
            Entry::Note => self.session.rel.as_deref() == Some(rel),
            Entry::Folder => self.open_is_under(rel),
        };
        eprintln!("glyphdex: trashing {}", path.display());
        if let Err(e) = (self.trasher)(&path) {
            eprintln!("glyphdex: trash failed: {e}");
            self.notice = Some(format!("Could not move {rel} to the Trash: {e}"));
            cx.notify();
            return;
        }
        if closes_open {
            self.canvas = None;
            self.session = Session::open(None, String::new());
            self.view = View::Home;
            window.focus(&self.focus, cx);
        }
        if entry == Entry::Folder {
            self.expanded
                .retain(|e| e != rel && note_ops::rebase(e, rel, rel).is_none());
        }
        self.rescan_vault(&vault);
        let name = match entry {
            Entry::Note => note_ops::stem(rel),
            Entry::Folder => note_ops::base_name(rel),
        };
        self.notice = Some(format!("Moved \u{201c}{name}\u{201d} to the Trash"));
        cx.notify();
    }

    /// Create "New folder" inside `parent` ("" for the root) and start naming
    /// it in place.
    pub(super) fn new_folder(&mut self, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.notice = Some("Choose your dex in Settings to create folders".into());
            cx.notify();
            return;
        };
        let exists = |p: &str| vault.resolve(p).is_ok_and(|p| p.exists());
        let rel = match note_ops::new_folder_rel(parent, note_ops::NEW_FOLDER, exists) {
            Ok(r) => r,
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
                return;
            }
        };
        let made = vault.resolve(&rel).and_then(std::fs::create_dir_all);
        if let Err(e) = made {
            self.notice = Some(format!("Could not create {rel}: {e}"));
            cx.notify();
            return;
        }
        self.rescan_vault(&vault);
        if !parent.is_empty() {
            self.reveal_in_tree(&format!("{parent}/x"));
        }
        self.start_folder_rename(&rel, window, cx);
    }

    /// Show the name field on folder row `rel`, with the name selected.
    pub(super) fn start_folder_rename(
        &mut self,
        rel: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming = Some(rel.to_string());
        let name = note_ops::base_name(rel).to_string();
        self.folder_input.update(cx, |s, cx| {
            s.set_value(name, window, cx);
            s.select_all(window, cx);
        });
        let h = self.folder_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub(super) fn cancel_folder_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// The folder name was confirmed (Enter or focus left the field).
    pub(super) fn commit_folder_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.renaming.take() else {
            return;
        };
        let typed = self.folder_input.read(cx).value().to_string();
        self.rename_folder(&old, &typed, window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Rename folder `old` to `name` and rewrite links to every note inside.
    pub(super) fn rename_folder(
        &mut self,
        old: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let exists = |p: &str| vault.resolve(p).is_ok_and(|p| p.exists());
        let new = match note_ops::rename_folder_rel(old, name, exists) {
            Ok(n) if n == old => return,
            Ok(n) => n,
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
                return;
            }
        };
        let what = format!(
            "Renamed folder to \u{201c}{}\u{201d}",
            note_ops::base_name(&new)
        );
        self.move_folder(old, &new, what, window, cx);
    }

    /// Archive folder `dir` (with everything in it) under `Archive`.
    pub fn archive_folder(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        if dir.is_empty() || glyphdex_core::archive::is_archived(dir) {
            return;
        }
        let new = glyphdex_core::archive::archive_dir(dir);
        let what = format!(
            "Archived folder \u{201c}{}\u{201d}",
            note_ops::base_name(dir)
        );
        self.move_folder_checked(dir, &new, what, window, cx);
    }

    /// Move folder `dir` out of the archive, back to where it came from.
    pub fn restore_folder(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new) = glyphdex_core::archive::restore_dir(dir) else {
            return;
        };
        let what = format!(
            "Restored folder \u{201c}{}\u{201d}",
            note_ops::base_name(dir)
        );
        self.move_folder_checked(dir, &new, what, window, cx);
    }

    /// [`Self::move_folder`] after checking that the destination is free.
    fn move_folder_checked(
        &mut self,
        old: &str,
        new: &str,
        what: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken = self
            .vault
            .as_ref()
            .and_then(|v| v.resolve(new).ok())
            .is_some_and(|p| p.exists());
        if taken {
            self.notice = Some(format!("{new} already exists"));
            cx.notify();
            return;
        }
        self.move_folder(old, new, what, window, cx);
    }

    /// Move folder `old` to `new` (vault paths, the parent of `new` is made
    /// when missing) and rewrite links to every note inside; `what` is the
    /// start of the notice.
    fn move_folder(
        &mut self,
        old: &str,
        new: &str,
        what: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let new = new.to_string();
        self.flush_save(cx);
        let open_has_unsaved = self.session.needs_save();
        let files_before = self.files.clone();
        let renamed = match (vault.resolve(old), vault.resolve(&new)) {
            (Ok(a), Ok(b)) => b
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(a, b)),
            _ => Err(std::io::Error::other("outside the dex")),
        };
        if let Err(e) = renamed {
            self.notice = Some(format!("Could not move {old}: {e}"));
            cx.notify();
            return;
        }
        let moves: Vec<(String, String)> = files_before
            .iter()
            .filter_map(|f| Some((f.rel.clone(), note_ops::rebase(&f.rel, old, &new)?)))
            .collect();
        if let Some(open) = self.session.rel.clone()
            && let Some(moved) = note_ops::rebase(&open, old, &new)
        {
            self.session.rel = Some(moved);
        }
        self.expanded = self
            .expanded
            .drain()
            .map(|e| {
                if e == old {
                    new.clone()
                } else {
                    note_ops::rebase(&e, old, &new).unwrap_or(e)
                }
            })
            .collect();
        // The folder's own hand-made order follows it.
        self.remap_note_order(old, &new);
        let (updated, skipped) =
            self.relink_vault(&moves, &files_before, open_has_unsaved, window, cx);
        self.rescan_vault(&vault);
        self.refresh_note();
        self.notice = Some(super::moved_message(what, updated, &skipped));
        cx.notify();
    }

    /// Put the absolute path of vault entry `rel` (the vault root for `""`)
    /// on the clipboard.
    pub(super) fn copy_full_path(&mut self, rel: &str, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.as_ref() else {
            return;
        };
        let full = if rel.is_empty() {
            vault.root().to_path_buf()
        } else {
            vault.root().join(rel)
        };
        let text = full.to_string_lossy().into_owned();
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.notice = Some(format!("Copied {text}"));
        cx.notify();
    }

    /// Rewrite links after `moves` (old path, new path; files already moved)
    /// in every note of the vault. Returns how many notes outside the moved
    /// set changed, and the notes that could not be updated (the open note
    /// with unsaved edits, write errors).
    pub(super) fn relink_vault(
        &mut self,
        moves: &[(String, String)],
        files_before: &[NoteFile],
        open_has_unsaved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (usize, Vec<String>) {
        for (old, new) in moves {
            self.tabs.remap(old, new);
            self.remap_note_order(old, new);
        }
        let Some(vault) = self.vault.clone() else {
            return (0, Vec::new());
        };
        let mut updated = 0;
        let mut skipped = Vec::new();
        for f in files_before {
            let moved = moves.iter().find(|(o, _)| *o == f.rel);
            let path = moved.map_or_else(|| f.rel.clone(), |(_, n)| n.clone());
            let Ok(text) = vault.read(&path) else {
                continue;
            };
            let Some(out) = note_ops::relink_many(&text, files_before, moves) else {
                continue;
            };
            let is_open = self.session.rel.as_deref() == Some(path.as_str());
            if is_open && open_has_unsaved {
                skipped.push(path);
                continue;
            }
            match vault.write_atomic(&path, &out) {
                Ok(()) => {
                    if moved.is_none() {
                        updated += 1;
                    }
                    if is_open {
                        self.session = Session::open(Some(path.clone()), out.clone());
                        self.load_into_editor(out, window, cx);
                    }
                }
                Err(_) => skipped.push(path),
            }
        }
        (updated, skipped)
    }
}

/// The right-click menu of a sidebar row: a note, a folder, or (`rel == ""`
/// and `Folder`) the vault root line.
pub(super) fn row_menu(
    ws: Entity<Workspace>,
    rel: String,
    entry: Entry,
) -> impl Fn(
    gpui_kit::component::menu::PopupMenu,
    &mut Window,
    &mut Context<gpui_kit::component::menu::PopupMenu>,
) -> gpui_kit::component::menu::PopupMenu
+ 'static {
    use gpui_kit::assets::IconName;
    use gpui_kit::component::{Icon, menu::PopupMenuItem};

    move |menu, _, _| {
        // One click handler per item, each owning its copies.
        let item = |label: &'static str, icon: IconName, f: MenuAction| {
            let ws = ws.clone();
            PopupMenuItem::new(label)
                .icon(Icon::new(icon))
                .on_click(move |_, window, cx| {
                    eprintln!("glyphdex: menu {label}");
                    let f = f.clone();
                    ws.update(cx, |w, cx| f(w, window, cx));
                })
        };
        let r = rel.clone();
        match entry {
            Entry::Note => {
                let (open, newtab, rename, del, tasks, mv, arch, copy) = (
                    r.clone(),
                    r.clone(),
                    r.clone(),
                    r.clone(),
                    r.clone(),
                    r.clone(),
                    r.clone(),
                    r,
                );
                let archived = glyphdex_core::archive::is_archived(&arch);
                menu.item(item(
                    "Open",
                    IconName::FileText,
                    Rc::new(move |w, window, cx| w.open_path(&open, window, cx)),
                ))
                .item(item(
                    "Open in new tab",
                    IconName::Plus,
                    Rc::new(move |w, window, cx| w.open_in_new_tab(&newtab, window, cx)),
                ))
                .item(item(
                    "Copy full path",
                    IconName::Copy,
                    Rc::new(move |w, _, cx| w.copy_full_path(&copy, cx)),
                ))
                .item(item(
                    "Rename",
                    IconName::Pencil,
                    Rc::new(move |w, window, cx| {
                        w.open_path(&rename, window, cx);
                        w.focus_title(window, cx);
                    }),
                ))
                .item(item(
                    "Move to\u{2026}",
                    IconName::FolderOpen,
                    Rc::new(move |w, window, cx| w.open_move_to(mv.clone(), window, cx)),
                ))
                .item(item(
                    if archived {
                        "Restore from archive"
                    } else {
                        "Archive"
                    },
                    IconName::Archive,
                    Rc::new(move |w, window, cx| {
                        if archived {
                            w.restore_note(&arch, window, cx)
                        } else {
                            w.archive_note(&arch, window, cx)
                        }
                    }),
                ))
                .item(item(
                    "Move open tasks to Inbox\u{2026}",
                    IconName::ListChecks,
                    Rc::new(move |w, window, cx| {
                        w.confirm_move_open_tasks(tasks.clone(), window, cx)
                    }),
                ))
                .separator()
                .item(item(
                    "Move to Trash\u{2026}",
                    IconName::Trash,
                    Rc::new(move |w, window, cx| {
                        w.confirm_delete(del.clone(), Entry::Note, window, cx)
                    }),
                ))
            }
            Entry::Folder => {
                let (note_in, folder_in) = (r.clone(), r.clone());
                let menu = menu
                    .item(item(
                        if r.is_empty() {
                            "New note"
                        } else {
                            "New note here"
                        },
                        IconName::FilePlus,
                        Rc::new(move |w, window, cx| w.new_note_in(&note_in, window, cx)),
                    ))
                    .item(item(
                        if r.is_empty() {
                            "New folder"
                        } else {
                            "New folder here"
                        },
                        IconName::FolderPlus,
                        Rc::new(move |w, window, cx| w.new_folder(&folder_in, window, cx)),
                    ));
                let copy = r.clone();
                let menu = menu.item(item(
                    "Copy full path",
                    IconName::Copy,
                    Rc::new(move |w, _, cx| w.copy_full_path(&copy, cx)),
                ));
                if r.is_empty() {
                    return menu;
                }
                let (rename, del, arch) = (r.clone(), r.clone(), r);
                // The archive folder itself is not archived or restored.
                let place = if glyphdex_core::archive::is_archived(&arch) {
                    glyphdex_core::archive::restore_dir(&arch).map(|_| true)
                } else {
                    Some(false)
                };
                let menu = menu.item(item(
                    "Rename",
                    IconName::Pencil,
                    Rc::new(move |w, window, cx| w.start_folder_rename(&rename, window, cx)),
                ));
                let menu = match place {
                    Some(archived) => menu.item(item(
                        if archived {
                            "Restore from archive"
                        } else {
                            "Archive"
                        },
                        IconName::Archive,
                        Rc::new(move |w, window, cx| {
                            if archived {
                                w.restore_folder(&arch, window, cx)
                            } else {
                                w.archive_folder(&arch, window, cx)
                            }
                        }),
                    )),
                    None => menu,
                };
                menu.separator().item(item(
                    "Move to Trash\u{2026}",
                    IconName::Trash,
                    Rc::new(move |w, window, cx| {
                        w.confirm_delete(del.clone(), Entry::Folder, window, cx)
                    }),
                ))
            }
        }
    }
}
