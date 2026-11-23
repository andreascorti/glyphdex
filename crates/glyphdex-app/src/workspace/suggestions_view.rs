//! The Suggestions view (docs/integrations/16-knowledge-graph-plan feature 6): the review queue of proposed
//! links and related notes. The pure parts (finding, filtering, planning an
//! accept, undo on disk) are in `crate::suggestions`; this file holds the
//! state, the actions on the workspace and the drawing.
//!
//! A note that is the open one is changed through the editor session
//! (`apply_note_text`, one undo step there), never behind its back. Any other
//! note is written with `Vault::write_atomic` after planning from its text.

use std::collections::HashSet;

use glyphdex_core::config::EditMode;
use glyphdex_graph::proposals::{Kind, Proposal, ProposalStore, Status};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Mode, View, Workspace, sorted_files};
use crate::palette;
use crate::suggestions::{
    self, Applied, Edit, Group, ListFilter, OriginFilter, Planned, origin_label,
};

/// Rows drawn at once: the list is not virtualised.
/// shortcut: a plain column of rows, fine for hundreds; use a uniform list
/// when a dex produces thousands of pending suggestions.
const MAX_ROWS: usize = 200;

/// Confidence floors the filter cycles through.
const FLOORS: [f32; 4] = [0.0, glyphdex_graph::proposals::CONFIDENCE_FLOOR, 0.6, 0.8];

pub(super) struct SuggestUi {
    /// Every proposal of the store, as of the last reload.
    pub all: Vec<Proposal>,
    pub filter: ListFilter,
    pub group: Group,
    /// Index in the flat, displayed order.
    pub cursor: usize,
    /// Progress text while "Find suggestions" runs.
    pub finding: Option<String>,
    /// The summary of the last run.
    pub summary: Option<String>,
    /// Rows whose proposal no longer applies (shown as stale, not applied).
    pub stale: HashSet<String>,
    /// This session's accepted changes, newest last.
    pub applied: Vec<Applied>,
    batch: usize,
    /// The proposal being edited, and its field.
    pub editing: Option<String>,
    pub edit_input: Entity<InputState>,
    /// "Accept all" waiting for confirmation: the ids it will accept.
    pub confirm_all: Option<Vec<String>>,
    /// "Reject low confidence" waiting for confirmation: the ids it will reject.
    pub confirm_noise: Option<Vec<String>>,
    /// Pending count for the sidebar (`None`: no proposal file yet).
    pub pending: Option<usize>,
    pub focus: FocusHandle,
    task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl SuggestUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let edit_input = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![cx.subscribe_in(
            &edit_input,
            window,
            |this: &mut Workspace, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.sugg_commit_edit(window, cx);
                }
            },
        )];
        SuggestUi {
            all: Vec::new(),
            filter: ListFilter::default(),
            group: Group::Source,
            cursor: 0,
            finding: None,
            summary: None,
            stale: HashSet::new(),
            applied: Vec::new(),
            batch: 0,
            editing: None,
            edit_input,
            confirm_all: None,
            confirm_noise: None,
            pending: None,
            focus: cx.focus_handle(),
            task: None,
            _subs: subs,
        }
    }
}

impl Workspace {
    // ----- state ---------------------------------------------------------------

    pub(super) fn sugg_store(&self) -> Result<ProposalStore, String> {
        let root = self
            .vault
            .as_ref()
            .ok_or("No dex is open")?
            .root()
            .to_path_buf();
        ProposalStore::open(root).map_err(|e| format!("Suggestions store: {e}"))
    }

    /// Re-read the store (after an action, a run, or opening the view).
    pub(super) fn reload_suggestions(&mut self) {
        match self
            .sugg_store()
            .and_then(|s| s.load().map_err(|e| e.to_string()))
        {
            Ok(l) => {
                self.sugg.pending = Some(suggestions::pending_count(&l.proposals));
                self.sugg.all = l.proposals;
            }
            Err(e) => self.notice = Some(e),
        }
        let n = self.sugg_flat().len();
        self.sugg.cursor = self.sugg.cursor.min(n.saturating_sub(1));
    }

    /// The sidebar count, read without creating the store.
    pub(super) fn refresh_suggestion_count(&mut self) {
        self.sugg.pending = self
            .vault
            .as_ref()
            .and_then(|v| suggestions::pending_on_disk(v.root()));
    }

    /// The rows in displayed order, in their groups (capped at `MAX_ROWS`).
    fn sugg_groups(&self) -> Vec<(String, Vec<Proposal>)> {
        let rows = suggestions::visible(&self.sugg.all, &self.sugg.filter);
        let mut left = MAX_ROWS;
        suggestions::grouped(&rows, self.sugg.group)
            .into_iter()
            .map_while(|(name, v)| {
                if left == 0 {
                    return None;
                }
                let v: Vec<Proposal> = v.into_iter().take(left).cloned().collect();
                left -= v.len();
                Some((name, v))
            })
            .collect()
    }

    pub(super) fn sugg_flat(&self) -> Vec<Proposal> {
        self.sugg_groups()
            .into_iter()
            .flat_map(|(_, v)| v)
            .collect()
    }

    pub(super) fn sugg_current(&self) -> Option<Proposal> {
        self.sugg_flat().into_iter().nth(self.sugg.cursor)
    }

    // ----- opening and finding ---------------------------------------------------

    pub fn open_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Suggestions;
        self.reload_suggestions();
        window.focus(&self.sugg.focus, cx);
        cx.notify();
    }

    /// "Find suggestions": mentions and related notes of the whole dex, off
    /// the main thread, then into the store.
    pub fn find_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_suggestions(window, cx);
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if self.sugg.finding.is_some() {
            return;
        }
        self.sugg.finding = Some("Finding unlinked mentions\u{2026}".into());
        self.sugg.summary = None;
        self.sugg.task = Some(cx.spawn(async move |this, cx| {
            let v = vault.clone();
            let mut drafts = cx
                .background_executor()
                .spawn(async move { suggestions::mention_drafts(&v) })
                .await;
            let progress = |text: &'static str, cx: &mut AsyncApp| {
                this.update(cx, |ws, cx| {
                    ws.sugg.finding = Some(text.into());
                    cx.notify();
                })
                .ok();
            };
            progress("Comparing notes\u{2026}", cx);
            let (v, links) = (vault.clone(), drafts.clone());
            let related = cx
                .background_executor()
                .spawn(async move {
                    suggestions::related_drafts(
                        &v,
                        &links,
                        suggestions::RELATED_PER_NOTE,
                        suggestions::RELATED_MIN_SCORE,
                    )
                })
                .await;
            drafts.extend(related);
            progress("Saving suggestions\u{2026}", cx);
            let root = vault.root().to_path_buf();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let store = ProposalStore::open(root)?;
                    suggestions::store_drafts(&store, drafts)
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.sugg.finding = None;
                ws.sugg.summary = Some(match result {
                    Ok(sum) => sum.to_string(),
                    Err(e) => format!("Find suggestions failed: {e}"),
                });
                ws.reload_suggestions();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    // ----- accepting -------------------------------------------------------------

    /// Write the new text of the open note through the editor session, after
    /// making sure the Live editor shows what the session holds.
    fn sugg_apply_open(&mut self, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Edit && self.config.edit_mode == EditMode::Live {
            let (view, _) = glyphdex_core::edit_view::split(&self.session.text);
            if self.live_editor.read(cx).text() != view {
                let caret = self.live_editor.read(cx).caret().min(view.len());
                self.live_editor
                    .update(cx, |e, cx| e.load(&view, caret, cx));
                self.live_synced = self.session.text.clone();
            }
        }
        self.apply_note_text(new, window, cx);
        self.graph_vault_changed(cx);
    }

    /// After a note other than the open one was written: the file list, the
    /// index, Home and the open note's backlinks follow.
    fn sugg_after_disk_write(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.vault.clone() {
            if let Some(ix) = self.index.as_mut()
                && let Err(e) = ix.sync(&v)
            {
                eprintln!("glyphdex: index sync failed: {e}");
            }
            self.files = sorted_files(&v);
            self.tree = super::sorted_tree(&v, &self.files, self.config.tree_sort);
        }
        self.refresh_home();
        self.refresh_note();
        // The graph page and the local graph panel rebuild on their next draw.
        self.graph_vault_changed(cx);
    }

    /// Accept one proposal. `Ok(true)`: the note changed; `Ok(false)`: it
    /// already had the link. `Err`: the reason it was not applied (the row is
    /// marked stale when the proposal no longer applies).
    fn sugg_accept_one(
        &mut self,
        p: &Proposal,
        edit: &Edit,
        batch: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let vault = self.vault.clone().ok_or("No dex is open")?;
        let store = self.sugg_store()?;
        let open = self.session.rel.as_deref() == Some(p.source.as_str());
        if open && self.session.state == crate::session::SaveState::Conflict {
            return Err("The open note changed on disk; reload it first".into());
        }
        let text = if open {
            self.session.text.clone()
        } else {
            vault.read(&p.source).map_err(|e| e.to_string())?
        };
        let files = vault.scan().map_err(|e| e.to_string())?;
        let mark = |ws: &mut Workspace, why: String| {
            ws.sugg.stale.insert(p.id.clone());
            why
        };
        match suggestions::plan_accept(&files, &text, p, edit) {
            Planned::Stale(why) => Err(mark(
                self,
                format!(
                    "Stale: {why}. Nothing was changed in {}",
                    palette::title_and_folder(&p.source).0
                ),
            )),
            Planned::Unsupported(k) => Err(format!(
                "Accepting {} suggestions is not available here",
                k.as_str()
            )),
            Planned::NoChange => {
                store
                    .set_status(&p.id, Status::Accepted, edit.reason.clone())
                    .map_err(|e| e.to_string())?;
                Ok(false)
            }
            Planned::Change(updated) => {
                if open {
                    self.sugg_apply_open(&updated, window, cx);
                } else {
                    vault
                        .write_atomic(&p.source, &updated)
                        .map_err(|e| e.to_string())?;
                    self.sugg_after_disk_write(cx);
                }
                self.sugg.applied.push(Applied {
                    id: p.id.clone(),
                    source: p.source.clone(),
                    original: text,
                    updated,
                    batch,
                });
                if let Err(e) = store.set_status(&p.id, Status::Accepted, edit.reason.clone()) {
                    self.notice = Some(format!("Applied, but the status was not saved: {e}"));
                }
                Ok(true)
            }
        }
    }

    pub fn sugg_accept(
        &mut self,
        id: &str,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.sugg.all.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.sugg.batch += 1;
        let batch = self.sugg.batch;
        self.notice = match self.sugg_accept_one(&p, &edit, batch, window, cx) {
            Ok(true) => Some(format!(
                "Linked {} to {}. Cmd+Z in this list undoes it",
                palette::title_and_folder(&p.source).0,
                palette::title_and_folder(&p.target).0
            )),
            Ok(false) => Some("The note already had that link".into()),
            Err(e) => Some(e),
        };
        self.sugg.editing = None;
        self.reload_suggestions();
        cx.notify();
    }

    pub fn sugg_reject(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.sugg_store().and_then(|s| {
            s.set_status(id, Status::Rejected, None)
                .map_err(|e| e.to_string())
        }) {
            Ok(_) => self.notice = Some("Rejected. It will not be suggested again".into()),
            Err(e) => self.notice = Some(e),
        }
        self.sugg.editing = None;
        self.reload_suggestions();
        cx.notify();
    }

    /// Skip: leave the row for later and move to the next one.
    pub fn sugg_skip(&mut self, cx: &mut Context<Self>) {
        self.sugg.cursor = (self.sugg.cursor + 1).min(self.sugg_flat().len().saturating_sub(1));
        cx.notify();
    }

    // ----- editing before accepting ---------------------------------------------

    /// What an edit field starts with: the alias of a link (the text as
    /// written, from the highlight), the reason of a related note.
    pub fn sugg_begin_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.sugg.all.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let start = match p.kind {
            Kind::Link => suggestions::highlight(&p).matched,
            _ => p.reason.clone().unwrap_or_default(),
        };
        self.sugg.editing = Some(p.id);
        self.sugg
            .edit_input
            .update(cx, |s, cx| s.set_value(start, window, cx));
        let h = self.sugg.edit_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub fn sugg_cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sugg.editing = None;
        window.focus(&self.sugg.focus, cx);
        cx.notify();
    }

    /// Accept the proposal being edited with the field's text.
    pub fn sugg_commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.sugg.editing.clone() else {
            return;
        };
        let text = self.sugg.edit_input.read(cx).value().trim().to_string();
        let kind = self.sugg.all.iter().find(|p| p.id == id).map(|p| p.kind);
        let value = Some(text).filter(|t| !t.is_empty());
        let edit = match kind {
            Some(Kind::Link) => Edit {
                alias: value,
                reason: None,
            },
            _ => Edit {
                alias: None,
                reason: value,
            },
        };
        self.sugg_accept(&id, edit, window, cx);
        window.focus(&self.sugg.focus, cx);
    }

    // ----- accept all and undo -----------------------------------------------------

    /// The proposals "Accept all in this folder" would accept: the visible,
    /// pending, acceptable rows of the selected folder.
    pub(super) fn sugg_folder_batch(&self) -> Vec<String> {
        if self.sugg.filter.folder.is_none() || self.sugg.filter.status != Status::Pending {
            return Vec::new();
        }
        suggestions::visible(&self.sugg.all, &self.sugg.filter)
            .into_iter()
            .filter(|p| matches!(p.kind, Kind::Link | Kind::Related))
            .map(|p| p.id.clone())
            .collect()
    }

    pub fn sugg_ask_reject_noise(&mut self, cx: &mut Context<Self>) {
        let ids = suggestions::noise(&self.sugg.all);
        self.sugg.confirm_noise = Some(ids).filter(|v| !v.is_empty());
        self.sugg.confirm_all = None;
        cx.notify();
    }

    /// Reject every low confidence suggestion in one write. Rejected pairs are
    /// remembered, so the next "Find suggestions" does not bring them back.
    pub fn sugg_confirm_reject_noise(&mut self, cx: &mut Context<Self>) {
        let Some(ids) = self.sugg.confirm_noise.take() else {
            return;
        };
        match self.sugg_store().and_then(|s| {
            s.set_status_many(&ids, Status::Rejected, None)
                .map_err(|e| e.to_string())
        }) {
            Ok(n) => self.notice = Some(format!("Rejected {n} low confidence suggestions")),
            Err(e) => self.notice = Some(e),
        }
        self.reload_suggestions();
        cx.notify();
    }

    pub fn sugg_ask_accept_all(&mut self, cx: &mut Context<Self>) {
        let ids = self.sugg_folder_batch();
        self.sugg.confirm_all = Some(ids).filter(|v| !v.is_empty());
        cx.notify();
    }

    pub fn sugg_confirm_accept_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ids) = self.sugg.confirm_all.take() else {
            return;
        };
        self.sugg.batch += 1;
        let batch = self.sugg.batch;
        let (mut done, mut stale) = (0, 0);
        let mut first_err: Option<String> = None;
        for id in ids {
            let Some(p) = self.sugg.all.iter().find(|p| p.id == id).cloned() else {
                continue;
            };
            match self.sugg_accept_one(&p, &Edit::default(), batch, window, cx) {
                Ok(_) => done += 1,
                Err(e) => {
                    stale += 1;
                    first_err.get_or_insert(e);
                }
            }
        }
        self.notice = Some(match (stale, first_err) {
            (0, _) => format!("Accepted {done}. \"Undo all from this run\" restores the notes"),
            (n, Some(e)) => format!("Accepted {done}, skipped {n}: {e}"),
            (n, None) => format!("Accepted {done}, skipped {n}"),
        });
        self.reload_suggestions();
        cx.notify();
    }

    /// Put one accepted change back. The open note goes through its editor
    /// session; any other note must still equal what the accept wrote.
    fn sugg_undo_one(
        &mut self,
        a: &Applied,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.session.rel.as_deref() == Some(a.source.as_str()) {
            if self.session.text != a.updated {
                return Err(format!(
                    "{} changed since the suggestion was accepted; left as it is",
                    palette::title_and_folder(&a.source).0
                ));
            }
            self.sugg_apply_open(&a.original, window, cx);
        } else {
            let vault = self.vault.clone().ok_or("No dex is open")?;
            suggestions::undo_on_disk(&vault, a)?;
            self.sugg_after_disk_write(cx);
        }
        // Back in the queue.
        self.sugg_store()?
            .set_status(&a.id, Status::Pending, None)
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Cmd+Z in the list: undo the last accept of this session.
    pub fn sugg_undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.sugg.applied.pop() else {
            self.notice = Some("Nothing to undo in this session".into());
            cx.notify();
            return;
        };
        self.notice = Some(match self.sugg_undo_one(&a, window, cx) {
            Ok(()) => format!(
                "Undid the link in {}",
                palette::title_and_folder(&a.source).0
            ),
            Err(e) => {
                self.sugg.applied.push(a);
                e
            }
        });
        self.sugg.stale.clear();
        self.reload_suggestions();
        cx.notify();
    }

    /// "Undo all from this run": every change of the newest batch (the last
    /// "Accept all", or the last single accept).
    pub fn sugg_undo_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.sugg.applied.last().map(|a| a.batch) else {
            return;
        };
        let (mut undone, mut kept) = (0, 0);
        while self.sugg.applied.last().is_some_and(|a| a.batch == batch) {
            let a = self.sugg.applied.pop().expect("checked");
            match self.sugg_undo_one(&a, window, cx) {
                Ok(()) => undone += 1,
                Err(_) => kept += 1,
            }
        }
        self.notice = Some(if kept == 0 {
            format!("Undid {undone} changes")
        } else {
            format!("Undid {undone}, left {kept} notes that changed since")
        });
        self.sugg.stale.clear();
        self.reload_suggestions();
        cx.notify();
    }

    /// Open the source note with the caret at the evidence.
    pub fn sugg_open_source(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.sugg.all.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.open_found_note(&p.source, window, cx);
        if self.view != View::Note {
            return;
        }
        let at = {
            let ev = glyphdex_graph::proposals::normalize_ws(&p.evidence);
            let first = ev.split(' ').take(4).collect::<Vec<_>>().join(" ");
            self.session.text.find(&first)
        };
        let Some(at) = at else { return };
        if self.mode == Mode::Preview {
            self.toggle_mode(window, cx);
        }
        match self.config.edit_mode {
            EditMode::Live => self.live_editor_enter(Some(at), window, cx),
            EditMode::Source => {
                let (view, _) = glyphdex_core::edit_view::split(&self.session.text);
                let at = at.min(view.len());
                self.editor.update(cx, |e, cx| {
                    e.set_selected_range(at..at, cx);
                    e.focus(window, cx);
                });
            }
            EditMode::Blocks => {}
        }
    }

    // ----- keys ---------------------------------------------------------------------

    fn sugg_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if self.sugg.editing.is_some() {
            if key == "escape" {
                self.sugg_cancel_edit(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let n = self.sugg_flat().len();
        match key {
            "down" if n > 0 => self.sugg.cursor = (self.sugg.cursor + 1).min(n - 1),
            "up" => self.sugg.cursor = self.sugg.cursor.saturating_sub(1),
            "enter" => {
                if let Some(p) = self.sugg_current().filter(|p| p.status == Status::Pending) {
                    self.sugg_accept(&p.id, Edit::default(), window, cx);
                }
            }
            "backspace" => {
                if let Some(p) = self.sugg_current().filter(|p| p.status == Status::Pending) {
                    self.sugg_reject(&p.id, cx);
                }
            }
            "z" if ev.keystroke.modifiers.platform && !ev.keystroke.modifiers.shift => {
                self.sugg_undo_last(window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ----- drawing -------------------------------------------------------------------

    fn chip(
        &self,
        id: &'static str,
        label: String,
        on: bool,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .id(id)
            .px_2()
            .py_0p5()
            .rounded_full()
            .text_xs()
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .when(on, |d| d.bg(theme.accent))
            .hover(|d| d.bg(theme.accent))
            .on_click(cx.listener(move |this, _, _, cx| {
                click(this, cx);
                let n = this.sugg_flat().len();
                this.sugg.cursor = this.sugg.cursor.min(n.saturating_sub(1));
                this.sugg.confirm_all = None;
                cx.notify();
            }))
            .child(label)
    }

    fn render_sugg_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let f = self.sugg.filter.clone();
        let folders = suggestions::folders(&self.sugg.all);
        let kind_label = f.kind.map_or("All kinds", |k| match k {
            Kind::Link => "Links",
            Kind::Related => "Related",
            Kind::Entity => "New notes",
            Kind::Tag => "Tags",
        });
        let origin_label = match f.origin {
            OriginFilter::Any => "Any origin",
            OriginFilter::Computed => "Computed",
            OriginFilter::Agent => "Agents",
        };
        let folder_label = match &f.folder {
            None => "All folders".to_string(),
            Some(d) if d.is_empty() => "Top folder".to_string(),
            Some(d) => d.replace('/', " / "),
        };
        let mut bar = div().flex().flex_wrap().items_center().gap_2();
        for (id, label, status) in [
            ("sugg-tab-pending", "Pending", Status::Pending),
            ("sugg-tab-accepted", "Accepted", Status::Accepted),
            ("sugg-tab-rejected", "Rejected", Status::Rejected),
        ] {
            bar = bar.child(
                self.chip(id, label.into(), f.status == status, cx, move |ws, _| {
                    ws.sugg.filter.status = status
                }),
            );
        }
        bar.child(self.chip(
            "sugg-kind",
            kind_label.into(),
            f.kind.is_some(),
            cx,
            |ws, _| {
                ws.sugg.filter.kind = match ws.sugg.filter.kind {
                    None => Some(Kind::Link),
                    Some(Kind::Link) => Some(Kind::Related),
                    Some(_) => None,
                }
            },
        ))
        .child(self.chip(
            "sugg-origin",
            origin_label.into(),
            f.origin != OriginFilter::Any,
            cx,
            |ws, _| {
                ws.sugg.filter.origin = match ws.sugg.filter.origin {
                    OriginFilter::Any => OriginFilter::Computed,
                    OriginFilter::Computed => OriginFilter::Agent,
                    OriginFilter::Agent => OriginFilter::Any,
                }
            },
        ))
        .child(self.chip(
            "sugg-floor",
            format!("Confidence \u{2265} {}%", (f.floor * 100.0).round()),
            false,
            cx,
            |ws, _| {
                let i = FLOORS
                    .iter()
                    .position(|x| (*x - ws.sugg.filter.floor).abs() < 1e-6);
                ws.sugg.filter.floor = FLOORS[i.map_or(1, |i| (i + 1) % FLOORS.len())];
            },
        ))
        .child(self.chip(
            "sugg-folder",
            folder_label,
            f.folder.is_some(),
            cx,
            move |ws, _| {
                let next = match &ws.sugg.filter.folder {
                    None => folders.first().cloned(),
                    Some(cur) => folders
                        .iter()
                        .position(|d| d == cur)
                        .and_then(|i| folders.get(i + 1).cloned()),
                };
                ws.sugg.filter.folder = next;
            },
        ))
        .child(
            self.chip(
                "sugg-group",
                match self.sugg.group {
                    Group::Source => "Grouped by note",
                    Group::Kind => "Grouped by kind",
                }
                .into(),
                false,
                cx,
                |ws, _| {
                    ws.sugg.group = match ws.sugg.group {
                        Group::Source => Group::Kind,
                        Group::Kind => Group::Source,
                    }
                },
            ),
        )
    }

    fn render_sugg_row(&self, i: usize, p: &Proposal, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (src, _) = palette::title_and_folder(&p.source);
        let (tgt, _) = palette::title_and_folder(&p.target);
        let h = suggestions::highlight(p);
        let stale = self.sugg.stale.contains(&p.id);
        let pending = p.status == Status::Pending;
        let editing = self.sugg.editing.as_deref() == Some(p.id.as_str());
        let can_undo =
            p.status == Status::Accepted && self.sugg.applied.iter().any(|a| a.id == p.id);
        let id = p.id.clone();
        let mut evidence = div()
            .flex()
            .flex_wrap()
            .text_sm()
            .text_color(theme.muted_foreground);
        evidence = evidence.child(h.before.clone());
        if !h.matched.is_empty() {
            evidence = evidence.child(
                div()
                    .px_0p5()
                    .rounded_sm()
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
                    .child(h.matched.clone()),
            );
        }
        evidence = evidence.child(h.after.clone());
        let btn =
            |label: &'static str, key: &'static str| Button::new((key, i)).label(label).small();
        let mut actions = div().flex().items_center().gap_1();
        if pending {
            let (a, e, r, s) = (id.clone(), id.clone(), id.clone(), id.clone());
            let _ = s;
            actions = actions
                .child(btn("Accept", "sugg-accept").primary().on_click(cx.listener(
                    move |this, _, window, cx| this.sugg_accept(&a, Edit::default(), window, cx),
                )))
                .child(btn("Edit", "sugg-edit").outline().on_click(
                    cx.listener(move |this, _, window, cx| this.sugg_begin_edit(&e, window, cx)),
                ))
                .child(
                    btn("Reject", "sugg-reject")
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| this.sugg_reject(&r, cx))),
                )
                .child(btn("Skip", "sugg-skip").ghost().on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.sugg.cursor = i;
                        this.sugg_skip(cx)
                    },
                )));
        }
        if can_undo {
            actions = actions.child(
                btn("Undo", "sugg-undo")
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| this.sugg_undo_last(window, cx))),
            );
        }
        let open_id = id.clone();
        actions = actions.child(btn("Open note", "sugg-open").ghost().on_click(
            cx.listener(move |this, _, window, cx| this.sugg_open_source(&open_id, window, cx)),
        ));
        let reason = p.reason.clone().filter(|r| !r.is_empty());
        div()
            .id(("sugg-row", i))
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(if i == self.sugg.cursor {
                theme.ring
            } else {
                theme.border
            })
            .flex()
            .flex_col()
            .gap_1()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sugg.cursor = i;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{src} \u{2192} {tgt}")),
                    )
                    .child(
                        div()
                            .px_2()
                            .rounded_full()
                            .text_xs()
                            .border_1()
                            .border_color(theme.border)
                            .child(p.kind.as_str()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{}%", (p.confidence * 100.0).round())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(origin_label(&p.origin)),
                    )
                    .when(stale, |d| {
                        d.child(
                            div()
                                .id(("sugg-stale", i))
                                .px_2()
                                .rounded_full()
                                .text_xs()
                                .bg(theme.muted)
                                .child("stale"),
                        )
                    }),
            )
            .child(evidence)
            .when_some(reason, |d, r| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("Reason: {r}")),
                )
            })
            .when(editing, |d| {
                let label = if p.kind == Kind::Link {
                    "Link text (shown for [[Note|text]]); Enter accepts, Esc cancels"
                } else {
                    "Reason written after the link; Enter accepts, Esc cancels"
                };
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(label),
                        )
                        .child(Input::new(&self.sugg.edit_input).small()),
                )
            })
            .child(actions)
    }

    pub(super) fn render_suggestions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let groups = self.sugg_groups();
        let total = suggestions::visible(&self.sugg.all, &self.sugg.filter).len();
        let shown: usize = groups.iter().map(|(_, v)| v.len()).sum();
        let mut list = div().flex().flex_col().gap_2();
        let mut i = 0;
        for (name, rows) in groups {
            list = list.child(
                div()
                    .pt_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{name} ({})", rows.len())),
            );
            for p in rows {
                list = list.child(self.render_sugg_row(i, &p, cx));
                i += 1;
            }
        }
        let batch = self.sugg_folder_batch();
        let noise_n = suggestions::noise(&self.sugg.all).len();
        let status = match (&self.sugg.finding, &self.sugg.summary) {
            (Some(p), _) => p.clone(),
            (None, Some(s)) => s.clone(),
            _ if total == 0 => "No suggestions here. Run \u{201c}Find suggestions\u{201d}.".into(),
            _ => format!("{total} suggestions"),
        };
        let confirm = self.sugg.confirm_all.as_ref().map(|ids| {
            let notes: HashSet<&str> = ids
                .iter()
                .filter_map(|id| self.sugg.all.iter().find(|p| &p.id == id))
                .map(|p| p.source.as_str())
                .collect();
            let folder = self.sugg.filter.folder.clone().unwrap_or_default();
            div()
                .id("sugg-confirm")
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.ring)
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().text_sm().child(format!(
                    "Accept {} suggestions in {}? This edits {} notes. You can undo them all afterwards.",
                    ids.len(),
                    if folder.is_empty() { "the top folder".to_string() } else { folder },
                    notes.len()
                )))
                .child(
                    Button::new("sugg-confirm-yes")
                        .label(format!("Accept {}", ids.len()))
                        .primary()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.sugg_confirm_accept_all(window, cx)
                        })),
                )
                .child(
                    Button::new("sugg-confirm-no")
                        .label("Cancel")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sugg.confirm_all = None;
                            cx.notify();
                        })),
                )
        });
        let confirm_noise = self.sugg.confirm_noise.as_ref().map(|ids| {
            div()
                .id("sugg-confirm-noise")
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.ring)
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().text_sm().child(format!(
                    "Reject {} suggestions scored below 0.7? No note changes, and they will not be suggested again.",
                    ids.len()
                )))
                .child(
                    Button::new("sugg-noise-yes")
                        .label(format!("Reject {}", ids.len()))
                        .primary()
                        .small()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.sugg_confirm_reject_noise(cx)),
                        ),
                )
                .child(
                    Button::new("sugg-noise-no")
                        .label("Cancel")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sugg.confirm_noise = None;
                            cx.notify();
                        })),
                )
        });
        div()
            .id("suggestions-view")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_focus(&self.sugg.focus)
            .on_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.sugg_key(ev, window, cx)),
            )
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(960.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_3xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Suggestions"),
                    )
                    .child(
                        Button::new("sugg-find")
                            .label("Find suggestions")
                            .outline()
                            .small()
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.find_suggestions(window, cx)
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sugg-status")
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
            .child(self.render_sugg_toolbar(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!batch.is_empty(), |d| {
                        d.child(
                            Button::new("sugg-accept-all")
                                .label(format!("Accept all in this folder ({})", batch.len()))
                                .outline()
                                .small()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.sugg_ask_accept_all(cx)),
                                ),
                        )
                    })
                    .when(noise_n > 0, |d| {
                        d.child(
                            Button::new("sugg-reject-noise")
                                .label(format!("Reject low confidence ({noise_n})"))
                                .tooltip("Reject every pending suggestion scored below 0.7")
                                .outline()
                                .small()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.sugg_ask_reject_noise(cx)),
                                ),
                        )
                    })
                    .when(!self.sugg.applied.is_empty(), |d| {
                        d.child(
                            Button::new("sugg-undo-run")
                                .label("Undo all from this run")
                                .outline()
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.sugg_undo_run(window, cx)
                                })),
                        )
                    }),
            )
            .children(confirm)
            .children(confirm_noise)
            .child(list)
            .when(shown < total, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "Showing the first {shown} of {total}. Filter to see the rest."
                        )),
                )
            })
    }
}
