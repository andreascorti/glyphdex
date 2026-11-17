//! OKF in the app (plan 17 section 3): the "Knowledge (OKF)" Settings section,
//! the "Mark as verified" command, the "Needs review" view and the trust
//! badge of the open note. The pure parts are in `okf_verify` and `okf_review`.

use chrono::{Local, SecondsFormat};
use glyphdex_core::config::OkfTypeRule;
use glyphdex_core::okf::TrustTier;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::okf_review::{self, ReviewRow, badge_label};
use super::okf_verify::{self, Placed};
use super::{Mode, View, Workspace};
use crate::palette;
use glyphdex_core::config::EditMode;

/// One folder to type rule being edited.
pub(super) struct RuleRow {
    pub(super) folder: Entity<InputState>,
    pub(super) ty: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// The "Needs review" list: filled by a background scan.
#[derive(Default)]
pub(super) struct Review {
    /// `None` until the first scan finishes.
    pub rows: Option<Vec<ReviewRow>>,
    pub scanning: bool,
    task: Option<Task<()>>,
}

/// One folder agents must not read, being edited.
pub(super) struct BlockedRow {
    pub(super) folder: Entity<InputState>,
    _sub: Subscription,
}

pub(super) struct OkfUi {
    pub(super) human: Entity<InputState>,
    pub(super) rules: Vec<RuleRow>,
    pub(super) blocked: Vec<BlockedRow>,
    pub review: Review,
    /// Trust badge of the open note (`None` for plain human notes).
    pub badge: Option<TrustTier>,
    _subs: Vec<Subscription>,
}

impl OkfUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let human = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![commit_on(&human, window, cx)];
        OkfUi {
            human,
            rules: Vec::new(),
            blocked: Vec::new(),
            review: Review::default(),
            badge: None,
            _subs: subs,
        }
    }
}

/// Save the OKF settings when a field is confirmed or loses focus.
fn commit_on(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Subscription {
    cx.subscribe_in(
        input,
        window,
        |this: &mut Workspace, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_okf_settings(cx);
            }
        },
    )
}

/// `2026-11-17T14:35:00+01:00` as shown in a list: the date.
fn short_date(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

impl Workspace {
    // ----- settings -------------------------------------------------------------

    /// Fill the fields from the config (after it is loaded or replaced).
    pub(super) fn okf_sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.config.okf_human_id.clone().unwrap_or_default();
        let placeholder = self.config.okf_human_id();
        self.okf.human.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(id, window, cx);
        });
        let rules = self.config.okf_type_rules.clone();
        self.okf.rules.clear();
        for r in rules {
            self.okf_push_rule(&r.folder, &r.type_, window, cx);
        }
        let blocked = self.config.agent_blocked_folders.clone();
        self.okf.blocked.clear();
        for f in blocked {
            self.push_blocked_folder(&f, window, cx);
        }
    }

    fn push_blocked_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder, e.g. Personal"));
        input.update(cx, |s, cx| s.set_value(folder.to_string(), window, cx));
        let sub = commit_on(&input, window, cx);
        self.okf.blocked.push(BlockedRow {
            folder: input,
            _sub: sub,
        });
    }

    pub fn add_blocked_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.push_blocked_folder("", window, cx);
        cx.notify();
    }

    pub fn remove_blocked_folder(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.okf.blocked.len() {
            self.okf.blocked.remove(i);
            self.commit_okf_settings(cx);
        }
    }

    fn okf_push_rule(
        &mut self,
        folder: &str,
        ty: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = cx.new(|cx| InputState::new(window, cx).placeholder("Folder, e.g. Meetings"));
        let t = cx.new(|cx| InputState::new(window, cx).placeholder("Type, e.g. Meeting"));
        f.update(cx, |s, cx| s.set_value(folder.to_string(), window, cx));
        t.update(cx, |s, cx| s.set_value(ty.to_string(), window, cx));
        let subs = vec![commit_on(&f, window, cx), commit_on(&t, window, cx)];
        self.okf.rules.push(RuleRow {
            folder: f,
            ty: t,
            _subs: subs,
        });
    }

    pub fn add_okf_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.okf_push_rule("", "", window, cx);
        cx.notify();
    }

    pub fn remove_okf_rule(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.okf.rules.len() {
            self.okf.rules.remove(i);
            self.commit_okf_settings(cx);
        }
    }

    /// Read the fields into the config and save it. A rule needs both a
    /// folder and a type; a half filled row stays on screen but is not stored.
    pub fn commit_okf_settings(&mut self, cx: &mut Context<Self>) {
        let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let id = Some(read(&self.okf.human)).filter(|s| !s.is_empty());
        let rules: Vec<OkfTypeRule> = self
            .okf
            .rules
            .iter()
            .map(|r| OkfTypeRule {
                folder: read(&r.folder).trim_matches('/').to_string(),
                type_: read(&r.ty),
            })
            .filter(|r| !r.folder.is_empty() && !r.type_.is_empty())
            .collect();
        let mut blocked: Vec<String> = Vec::new();
        for r in &self.okf.blocked {
            let f = read(&r.folder).trim_matches('/').to_string();
            if !f.is_empty() && !blocked.contains(&f) {
                blocked.push(f);
            }
        }
        if id == self.config.okf_human_id
            && rules == self.config.okf_type_rules
            && blocked == self.config.agent_blocked_folders
        {
            return;
        }
        let mut config = self.config.clone();
        config.okf_human_id = id;
        config.okf_type_rules = rules;
        config.agent_blocked_folders = blocked;
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("Knowledge settings not saved: {e}"));
        }
        self.config = config;
        cx.notify();
    }

    pub(super) fn render_okf_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut rows = div().flex().flex_col().gap_2();
        for (i, r) in self.okf.rules.iter().enumerate() {
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&r.folder).small()))
                    .child(div().text_color(theme.muted_foreground).child("\u{2192}"))
                    .child(div().w(px(220.0)).child(Input::new(&r.ty).small()))
                    .child(
                        Button::new(("okf-rule-remove", i))
                            .icon(Icon::new(IconName::Trash))
                            .tooltip("Remove this rule")
                            .ghost()
                            .small()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove_okf_rule(i, cx)),
                            ),
                    ),
            );
        }
        div()
            .id("okf-settings")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Knowledge (OKF)"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Provenance for notes agents write. Your name is recorded when you mark a note as verified; folder rules give notes a type in the OKF view."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(110.0)).text_sm().child("Human id"))
                    .child(div().w(px(220.0)).child(Input::new(&self.okf.human).small()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Verified as {}", self.config.okf_actor())),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Folder to type rules"),
            )
            .child(rows)
            .child(
                div().flex().child(
                    Button::new("okf-rule-add")
                        .icon(Icon::new(IconName::Plus))
                        .label("Add rule")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.add_okf_rule(window, cx))),
                ),
            )
    }

    /// "Folders agents must not read": hidden from every glyphdex-mcp tool.
    pub(super) fn render_blocked_folders(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut rows = div().flex().flex_col().gap_2();
        for (i, r) in self.okf.blocked.iter().enumerate() {
            rows =
                rows.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&r.folder).small()))
                        .child(
                            Button::new(("blocked-folder-remove", i))
                                .icon(Icon::new(IconName::Trash))
                                .tooltip("Let agents read this folder again")
                                .ghost()
                                .small()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_blocked_folder(i, cx)
                                })),
                        ),
                );
        }
        div()
            .id("blocked-folders")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Folders agents must not read"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Notes in these folders are hidden from the MCP tools: agents cannot list, search, read or change them. Restart the MCP server after a change."),
            )
            .child(rows)
            .child(
                div().flex().child(
                    Button::new("blocked-folder-add")
                        .icon(Icon::new(IconName::Plus))
                        .label("Add folder")
                        .outline()
                        .small()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.add_blocked_folder(window, cx)),
                        ),
                ),
            )
    }

    // ----- mark as verified -------------------------------------------------------

    /// "Mark as verified" for the open note.
    pub fn mark_verified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(rel), Some(vault)) = (self.session.rel.clone(), self.vault.clone()) else {
            self.notice = Some("Open a note to mark it as verified".into());
            cx.notify();
            return;
        };
        if self.view != View::Note {
            self.notice = Some("Open a note to mark it as verified".into());
            cx.notify();
            return;
        }
        self.flush_save(cx);
        if self.session.state == crate::session::SaveState::Conflict {
            self.notice = Some("The note changed on disk; reload it before verifying".into());
            cx.notify();
            return;
        }
        let by = self.config.okf_actor();
        let at = Local::now().to_rfc3339_opts(SecondsFormat::Secs, false);
        match okf_verify::mark_verified(&vault, &rel, &self.session.text, &by, &at) {
            Ok(Placed::Frontmatter(new)) => {
                self.apply_note_text(&new, window, cx);
                self.notice = Some(format!("Marked as verified by {by}"));
            }
            Ok(Placed::Sidecar) => {
                self.notice = Some(format!(
                    "Marked as verified by {by} (recorded beside the note, which is unchanged)"
                ));
            }
            Err(e) => self.notice = Some(format!("Not verified: {e}")),
        }
        self.refresh_okf_badge();
        if self.okf.review.rows.is_some() {
            self.okf.review.rows = None; // stale: the next visit scans again
        }
        cx.notify();
    }

    /// Replace the open note's text as one undo step in the editor that is
    /// showing it, then save it through the session like any other edit.
    pub(super) fn apply_note_text(
        &mut self,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_view = glyphdex_core::edit_view::split(&self.session.text).0;
        let (new_view, hidden) = glyphdex_core::edit_view::split(new);
        self.hidden = hidden;
        match (self.mode, self.config.edit_mode) {
            (Mode::Edit, EditMode::Live) => {
                let (range, text) = okf_verify::minimal_edit(&old_view, &new_view);
                self.live_editor
                    .update(cx, |e, cx| e.replace_range(range, text, window, cx));
                self.on_live_editor_changed(cx);
            }
            (Mode::Edit, EditMode::Source) => {
                self.editor
                    .update(cx, |e, cx| e.replace_all(new_view.clone(), window, cx));
                let text = self.editor.read(cx).value().to_string();
                self.on_editor_change(&text, cx);
            }
            _ => {
                // Preview and the old block editor: reload the view (no undo
                // history to keep there).
                self.live = None;
                self.editor
                    .update(cx, |e, cx| e.set_value(new_view, window, cx));
                self.session.set_text(new);
            }
        }
        self.save_now(cx);
        self.refresh_note();
    }

    // ----- trust badge ----------------------------------------------------------

    /// Recompute the badge of the open note from its text and its sidecar.
    pub(super) fn refresh_okf_badge(&mut self) {
        self.okf.badge = match (&self.vault, &self.session.rel) {
            (Some(v), Some(rel)) => {
                let sc = glyphdex_core::okf::Sidecar::load(v, rel).ok();
                okf_review::badge(&self.session.text, sc.as_ref())
            }
            _ => None,
        };
    }

    /// The small trust badge in the note header, only for notes with trust data.
    pub(super) fn render_trust_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tier = self.okf.badge?;
        let theme = cx.theme().clone();
        let (fg, bg) = match tier {
            TrustTier::Unverified => (theme.muted_foreground, theme.muted),
            TrustTier::MachineConfirmed => (theme.accent_foreground, theme.accent),
            TrustTier::HumanReviewed => (theme.primary_foreground, theme.primary),
        };
        Some(
            div()
                .id("trust-badge")
                .px_2()
                .py_0p5()
                .rounded_full()
                .text_xs()
                .text_color(fg)
                .bg(bg)
                .child(badge_label(tier))
                .into_any_element(),
        )
    }

    // ----- needs review ---------------------------------------------------------

    pub fn open_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Review;
        window.focus(&self.focus, cx);
        self.scan_review(cx);
        cx.notify();
    }

    /// Scan every note and sidecar off the main thread.
    pub(super) fn scan_review(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.okf.review.rows = Some(Vec::new());
            return;
        };
        let files = self.files.clone();
        let now = Local::now().fixed_offset();
        self.okf.review.scanning = true;
        // Replacing the task cancels a scan still running.
        self.okf.review.task = Some(cx.spawn(async move |this, cx| {
            let rows = cx
                .background_executor()
                .spawn(async move { okf_review::scan(&vault, &files, now) })
                .await;
            this.update(cx, |ws, cx| {
                ws.okf.review.rows = Some(rows);
                ws.okf.review.scanning = false;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn render_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = div().flex().flex_col().gap_1();
        let summary = match &self.okf.review.rows {
            None => "Looking through the notes\u{2026}".to_string(),
            Some(rows) if rows.is_empty() => "Nothing needs review.".to_string(),
            Some(rows) => format!("{} notes need review.", rows.len()),
        };
        for (i, r) in self.okf.review.rows.iter().flatten().enumerate() {
            let (title, folder) = palette::title_and_folder(&r.rel);
            let why = r
                .reasons
                .iter()
                .map(|r| r.label())
                .collect::<Vec<_>>()
                .join(", ");
            let who = match (&r.actor, &r.date) {
                (Some(a), Some(d)) => format!("{a}, {}", short_date(d)),
                (Some(a), None) => a.clone(),
                (None, Some(d)) => short_date(d).to_string(),
                (None, None) => String::new(),
            };
            let rel = r.rel.clone();
            list = list.child(
                div()
                    .id(("review-row", i))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.accent))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_note(&rel, window, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().child(title.to_string()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(folder),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .text_xs()
                            .border_1()
                            .border_color(theme.border)
                            .child(why),
                    )
                    .child(
                        div()
                            .w(px(220.0))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(who),
                    ),
            );
        }
        div()
            .id("review")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_4()
            .max_w(px(900.0))
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Needs review"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Drafts, notes past their review date, and notes an agent wrote that nobody verified. {summary}"
                    )),
            )
            .child(list)
    }

    pub(super) fn render_verify_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("mark-verified")
            .label("Verify")
            .tooltip("Mark this note as verified by you")
            .ghost()
            .on_click(cx.listener(|this, _, window, cx| this.mark_verified(window, cx)))
    }

    /// The sidebar entry for the review list.
    pub(super) fn render_review_entry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.okf.review.rows.as_ref().map(Vec::len);
        div()
            .id("needs-review")
            .h(px(28.0))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .when(self.view == View::Review, |d| d.bg(theme.sidebar_accent))
            .hover(|d| d.bg(theme.sidebar_accent))
            .on_click(cx.listener(|this, _, window, cx| this.open_review(window, cx)))
            .child(Icon::new(IconName::ListChecks))
            .child("Needs review")
            .when_some(count.filter(|n| *n > 0), |d, n| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(n.to_string()),
                )
            })
    }
}
