//! The written weekly update (ADR 0013): the Settings section that turns it
//! on, and the panel on the Weekly page that previews what is sent,
//! runs the user's AI command-line tool, and shows the editable answer.
//!
//! Nothing runs on its own: a run starts from "Write with …", then "Send".
//! The answer becomes the week's report: it is saved in the dex's hidden
//! reports folder when it arrives and again when the user saves or copies an
//! edit.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::NaiveDate;
use glyphdex_ai::{Found, Provider};
use glyphdex_core::report::{self, Material, Source};
use glyphdex_mcp::privacy::Privacy;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Textarea, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use crate::home;

/// How long a tool may take to answer.
const TIMEOUT: Duration = Duration::from_secs(240);

pub(super) enum Stage {
    Idle,
    /// What would be sent, waiting for "Send".
    Confirm(Material),
    Running,
    /// The written update is open in the text area.
    Editing,
    Failed(String),
}

pub(super) struct AiUi {
    /// The supported tools installed on this Mac (found at launch and when
    /// Settings opens).
    pub found: Vec<Found>,
    stage: Stage,
    /// The week the panel is about.
    week: Option<NaiveDate>,
    pub text: Entity<TextareaState>,
    cancel: Option<Arc<AtomicBool>>,
    task: Option<Task<()>>,
}

impl AiUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            found: glyphdex_ai::discover(),
            stage: Stage::Idle,
            week: None,
            text: cx.new(|cx| TextareaState::new(window, cx).rows(14)),
            cancel: None,
            task: None,
        }
    }
}

impl Workspace {
    /// The tool chosen in Settings, when it is installed.
    fn ai_tool(&self) -> Option<Found> {
        let p = Provider::parse(self.config.ai_writer.as_deref()?)?;
        self.ai.found.iter().find(|f| f.provider == p).cloned()
    }

    pub(super) fn rediscover_ai_tools(&mut self) {
        self.ai.found = glyphdex_ai::discover();
    }

    pub fn set_ai_writer(&mut self, provider: Option<Provider>, cx: &mut Context<Self>) {
        let mut config = self.config.clone();
        config.ai_writer = provider.map(|p| p.id().to_string());
        if let Err(e) = self.save_config(&config) {
            self.notice = Some(format!("AI writing setting not saved: {e}"));
        }
        self.config = config;
        self.ai_close(cx);
    }

    /// Build what would be sent for the week starting `start` and show it.
    /// Folders hidden from agents are left out of the facts and the notes.
    pub(super) fn ai_prepare(&mut self, start: NaiveDate, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let privacy = Privacy::new(self.config.agent_blocked_folders.clone());
        let files: Vec<_> = self
            .files
            .iter()
            .filter(|f| !privacy.is_blocked(&f.rel))
            .cloned()
            .collect();
        let tasks: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| !privacy.is_blocked(&t.path))
            .cloned()
            .collect();
        let r = report::compute(&files, &tasks, start, &home::local_date);
        let sources: Vec<Source> = r
            .paths
            .iter()
            .filter_map(|rel| {
                let text = vault.read(rel).ok()?;
                Some(Source {
                    title: glyphdex_core::index::title_of(rel).to_string(),
                    body: report::note_body(&text).to_string(),
                })
            })
            .collect();
        self.ai.week = Some(start);
        self.ai.stage = Stage::Confirm(report::ai_material(&r, &sources));
        cx.notify();
    }

    fn ai_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(tool), Stage::Confirm(m)) = (self.ai_tool(), &self.ai.stage) else {
            return;
        };
        let prompt = m.prompt.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.ai.cancel = Some(cancel.clone());
        self.ai.stage = Stage::Running;
        self.ai.task = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move { glyphdex_ai::ask(&tool, &prompt, TIMEOUT, &cancel) })
                .await;
            this.update_in(cx, |ws, window, cx| {
                ws.ai.cancel = None;
                match answer {
                    Ok(text) => {
                        ws.store_written(&text);
                        ws.ai.text.update(cx, |t, cx| t.set_value(text, window, cx));
                        ws.ai.stage = Stage::Editing;
                    }
                    Err(glyphdex_ai::Error::Cancelled) => ws.ai.stage = Stage::Idle,
                    Err(e) => ws.ai.stage = Stage::Failed(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn ai_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.ai.cancel {
            c.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// A run, a preview or an answer is on screen.
    pub(super) fn ai_busy(&self) -> bool {
        matches!(
            self.ai.stage,
            Stage::Confirm(_) | Stage::Running | Stage::Editing
        )
    }

    /// Drop the panel (another week was picked): a run in flight is stopped.
    pub(super) fn ai_reset(&mut self, cx: &mut Context<Self>) {
        self.ai_close(cx);
    }

    fn ai_close(&mut self, cx: &mut Context<Self>) {
        self.ai_cancel(cx);
        self.ai.stage = Stage::Idle;
        self.ai.task = None;
        cx.notify();
    }

    /// Keep `text` as the written update of the panel's week.
    fn store_written(&mut self, text: &str) {
        let (Some(v), Some(start)) = (&self.vault, self.ai.week) else {
            return;
        };
        if let Err(e) = report::save_written(v, start, text) {
            self.notice = Some(format!("Written update not saved: {e}"));
        }
        if self.weekly.as_ref().is_some_and(|(s, _)| *s == start) {
            self.weekly_written = Some(text.to_string());
        }
    }

    /// Open the week's written update in the text area.
    pub(super) fn ai_edit(
        &mut self,
        start: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = self.weekly_written.clone() else {
            return;
        };
        self.ai.week = Some(start);
        self.ai
            .text
            .update(cx, |t, cx| t.set_value(text, window, cx));
        self.ai.stage = Stage::Editing;
        cx.notify();
    }

    pub(super) fn ai_editing(&self) -> bool {
        matches!(self.ai.stage, Stage::Editing)
    }

    pub(super) fn ai_save(&mut self, cx: &mut Context<Self>) {
        let text = self.ai.text.read(cx).value().to_string();
        self.store_written(&text);
        self.ai.stage = Stage::Idle;
        cx.notify();
    }

    fn ai_copy(&mut self, cx: &mut Context<Self>) {
        let text = self.ai.text.read(cx).value().to_string();
        self.store_written(&text);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = Some("Weekly update copied".into());
        self.ai.stage = Stage::Idle;
        cx.notify();
    }

    /// The text area and its buttons, shown in place of the report.
    pub(super) fn render_ai_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Check the update and edit it before you send it."),
            )
            .child(Textarea::new(&self.ai.text))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_1()
                    .child(
                        Button::new("ai-copy")
                            .small()
                            .primary()
                            .label("Save and copy")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_copy(cx))),
                    )
                    .child(
                        Button::new("ai-save")
                            .small()
                            .outline()
                            .label("Save")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_save(cx))),
                    )
                    .child(
                        Button::new("ai-discard")
                            .small()
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_close(cx))),
                    ),
            )
            .into_any_element()
    }

    /// "Write with …" for the weekly card header, when a tool is chosen.
    pub(super) fn ai_write_button(
        &self,
        start: NaiveDate,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let tool = self.ai_tool()?;
        let busy = !matches!(self.ai.stage, Stage::Idle | Stage::Failed(_));
        Some(
            Button::new("weekly-ai")
                .small()
                .primary()
                .label(format!(
                    "{} with {}",
                    if self.weekly_written.is_some() {
                        "Rewrite"
                    } else {
                        "Write"
                    },
                    tool.provider.name()
                ))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.ai_prepare(start, cx))),
        )
    }

    /// The panel under the weekly card: preview, progress, answer or error.
    pub(super) fn render_ai_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tool = self.ai_tool()?;
        let theme = cx.theme().clone();
        let name = tool.provider.name();
        let panel = div()
            .mt_4()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .flex()
            .flex_col()
            .gap_2();
        let muted = |s: String| div().text_sm().text_color(theme.muted_foreground).child(s);
        let row = || div().flex().gap_2().mt_1();
        let el = match &self.ai.stage {
            Stage::Idle => return None,
            Stage::Confirm(m) => {
                let mut list = m
                    .included
                    .iter()
                    .take(12)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if m.included.len() > 12 {
                    list.push_str(&format!(" and {} more", m.included.len() - 12));
                }
                panel
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Send this week to {name}?")),
                    )
                    .child(muted(format!(
                        "{name} gets the tasks above and the text of {}: {}.",
                        match m.included.len() {
                            0 => "no notes".to_string(),
                            1 => "1 note".to_string(),
                            n => format!("{n} notes"),
                        },
                        if list.is_empty() { "none" } else { &list }
                    )))
                    .when(m.left_out > 0, |d| {
                        d.child(muted(format!(
                            "{} more left out to keep the request small.",
                            m.left_out
                        )))
                    })
                    .child(muted(format!(
                        "It runs {} with your own account, without tools. Folders hidden from agents are not sent.",
                        tool.path.display()
                    )))
                    .child(
                        row()
                            .child(
                                Button::new("ai-send")
                                    .small()
                                    .primary()
                                    .label("Send")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.ai_send(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("ai-cancel")
                                    .small()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| this.ai_close(cx))),
                            ),
                    )
            }
            Stage::Running => panel
                .child(muted(format!("{name} is writing\u{2026}")))
                .child(
                    row().child(
                        Button::new("ai-stop")
                            .small()
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_close(cx))),
                    ),
                ),
            Stage::Editing => return None,
            Stage::Failed(e) => panel
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(format!("No update: {e}")),
                )
                .child(
                    row().child(
                        Button::new("ai-close")
                            .small()
                            .outline()
                            .label("Close")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_close(cx))),
                    ),
                ),
        };
        Some(el.into_any_element())
    }

    pub(super) fn render_ai_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = self.config.ai_writer.as_deref().and_then(Provider::parse);
        let mut buttons = div().flex().flex_wrap().gap_2().child(
            Button::new("ai-off")
                .label("Off")
                .when_else(current.is_none(), |b| b.primary(), |b| b.outline())
                .on_click(cx.listener(|this, _, _, cx| this.set_ai_writer(None, cx))),
        );
        for f in &self.ai.found {
            let p = f.provider;
            buttons = buttons.child(
                Button::new(SharedString::from(format!("ai-{}", p.id())))
                    .label(p.name())
                    .when_else(current == Some(p), |b| b.primary(), |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ai_writer(Some(p), cx))),
            );
        }
        let status = match (current, self.ai_tool()) {
            (_, Some(t)) => format!("Runs {}", t.path.display()),
            (Some(p), None) => format!("{} is not installed on this Mac", p.name()),
            (None, None) if self.ai.found.is_empty() => {
                "No supported tool found: install Claude Code (claude), Kiro (kiro-cli) or Codex (codex) and sign in."
                    .to_string()
            }
            (None, None) => "Off: Glyphdex sends nothing.".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("AI writing"))
                    .child(
                        div().text_sm().text_color(theme.muted_foreground).child(
                            "Writes your weekly update from the notes you worked on, with an AI tool already installed on this Mac. Glyphdex holds no key and calls no service: the tool uses your own account, so the text of those notes goes to that tool's provider. Each run shows what will be sent and waits for Send. Folders hidden from agents are never sent.",
                        ),
                    ),
            )
            .child(buttons)
            .child(div().text_xs().text_color(theme.muted_foreground).child(status))
    }
}
