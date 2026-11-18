//! Insights (docs/16 feature 8): clusters with names, gaps and missing notes,
//! a meeting timeline and overview numbers, plus the small Home card. The
//! analysis is `glyphdex_graph::insights`; everything here runs off the main
//! thread and nothing writes a note: "Propose as entity" adds one line to the
//! proposal store and "Create note" makes an empty note after a confirmation.

use std::collections::HashSet;
use std::sync::Arc;

use chrono::{Datelike, Local, NaiveDate};
use glyphdex_core::Vault;
use glyphdex_core::vault::NoteFile;
use glyphdex_graph::build::{BuildOptions, build_graph};
use glyphdex_graph::insights::{self, Insights, InsightsOptions};
use glyphdex_graph::lists::orphans_without_meetings;
use glyphdex_graph::model::{Graph, NodeId};
use glyphdex_graph::proposals::{
    Filter, Kind, Origin, ProposalDraft, ProposalStore, Status, validate,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{View, Workspace, okf_review};
use crate::palette;

/// Confidence of a computed entity proposal (above the review floor).
const ENTITY_CONFIDENCE: f32 = 0.6;
/// Evidence sentences are cut to this many characters on screen.
const EVIDENCE_CHARS: usize = 170;
/// Members and orphans listed per group before "and N more".
const LIST_MAX: usize = 60;
/// Below this many notes, notes without links are normal, not news.
const ORPHAN_MIN_NOTES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Tab {
    #[default]
    Clusters,
    Gaps,
    Timeline,
    Overview,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Clusters, Tab::Gaps, Tab::Timeline, Tab::Overview];

    fn label(self) -> &'static str {
        match self {
            Tab::Clusters => "Clusters",
            Tab::Gaps => "Gaps and missing notes",
            Tab::Timeline => "Timeline",
            Tab::Overview => "Overview",
        }
    }
}

/// What a background run produced.
pub(super) struct Computed {
    pub graph: Graph,
    pub ins: Insights,
    /// Entity names that already have a proposal (pending, accepted or rejected).
    pub proposed: HashSet<String>,
}

/// The numbers behind the Home card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HomeCounts {
    pub notes: usize,
    pub orphans: usize,
    pub pending: usize,
    pub review: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CardTarget {
    Orphans,
    Pending,
    Review,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The lines of the Home card, none when there is nothing to say. Orphans only
/// count once the dex has a few notes (a new dex is all orphans).
pub(super) fn card_rows(c: &HomeCounts) -> Vec<(CardTarget, String)> {
    let mut rows = Vec::new();
    if c.notes >= ORPHAN_MIN_NOTES && c.orphans > 0 {
        rows.push((CardTarget::Orphans, plural(c.orphans, "orphan", "orphans")));
    }
    if c.pending > 0 {
        rows.push((
            CardTarget::Pending,
            plural(c.pending, "pending suggestion", "pending suggestions"),
        ));
    }
    if c.review > 0 {
        let n = c.review;
        rows.push((
            CardTarget::Review,
            format!(
                "{n} {} review",
                if n == 1 { "note needs" } else { "notes need" }
            ),
        ));
    }
    rows
}

/// Blocking: reads the notes. Run it off the main thread.
fn home_counts(vault: &Vault, files: &[NoteFile]) -> HomeCounts {
    let graph = build_graph(vault, &BuildOptions::default()).ok();
    let pending = pending_count(vault);
    let review = okf_review::scan(vault, files, Local::now().fixed_offset()).len();
    HomeCounts {
        notes: files.len(),
        orphans: graph.map_or(0, |g| orphans_without_meetings(&g).len()),
        pending,
        review,
    }
}

fn store_exists(vault: &Vault) -> bool {
    vault
        .root()
        .join(".glyphdex/graph/proposals.jsonl")
        .is_file()
}

/// Pending proposals; opening the store creates its folder, so a dex that never
/// had one is left alone.
fn pending_count(vault: &Vault) -> usize {
    if !store_exists(vault) {
        return 0;
    }
    ProposalStore::open(vault.root())
        .and_then(|s| {
            s.list(&Filter {
                status: Some(Status::Pending),
                include_low_confidence: true,
                ..Filter::default()
            })
        })
        .map_or(0, |v| v.len())
}

fn proposed_entities(vault: &Vault) -> HashSet<String> {
    if !store_exists(vault) {
        return HashSet::new();
    }
    ProposalStore::open(vault.root())
        .and_then(|s| {
            s.list(&Filter {
                kind: Some(Kind::Entity),
                include_low_confidence: true,
                ..Filter::default()
            })
        })
        .map(|v| v.into_iter().map(|p| p.target).collect())
        .unwrap_or_default()
}

/// Where the growth snapshot lives: the per-dex cache folder, never the dex
/// and never in tests.
fn cache_dir(vault: &Vault) -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    super::index_path(vault).map(|p| p.with_extension("insights"))
}

pub(super) struct InsightsUi {
    pub tab: Tab,
    pub data: Option<Arc<Computed>>,
    pub computing: bool,
    /// The cluster whose members are listed.
    pub open_cluster: Option<usize>,
    /// The missing note whose mentioning notes are listed.
    pub open_missing: Option<String>,
    /// A missing note waiting for "Create note" to be confirmed.
    pub confirm_create: Option<String>,
    pub home: HomeCounts,
    task: Option<Task<()>>,
    home_task: Option<Task<()>>,
}

impl InsightsUi {
    pub fn new() -> Self {
        InsightsUi {
            tab: Tab::default(),
            data: None,
            computing: false,
            open_cluster: None,
            open_missing: None,
            confirm_create: None,
            home: HomeCounts::default(),
            task: None,
            home_task: None,
        }
    }
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(EVIDENCE_CHARS).collect();
    if t.chars().count() < s.chars().count() {
        format!("{}\u{2026}", t.trim_end())
    } else {
        t
    }
}

fn month_name(year: i32, month: u32) -> String {
    NaiveDate::from_ymd_opt(year, month, 1)
        .map_or_else(String::new, |d| d.format("%B %Y").to_string())
}

impl Workspace {
    // ----- opening and computing ------------------------------------------------

    pub fn open_insights(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Insights;
        window.focus(&self.focus, cx);
        self.compute_insights(cx);
        cx.notify();
    }

    pub(super) fn open_insights_tab(
        &mut self,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insights.tab = tab;
        self.open_insights(window, cx);
    }

    /// Analyse the dex off the main thread; a run already going is replaced.
    pub(super) fn compute_insights(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.insights.data = None;
            return;
        };
        self.insights.computing = true;
        self.insights.task = Some(cx.spawn(async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move {
                    let today = Local::now().format("%Y-%m-%d").to_string();
                    let dir = cache_dir(&vault);
                    let cache = dir.as_deref().map(|d| (d, today.as_str()));
                    let (graph, ins) =
                        insights::analyze_vault(&vault, &InsightsOptions::default(), cache).ok()?;
                    Some(Computed {
                        graph,
                        ins,
                        proposed: proposed_entities(&vault),
                    })
                })
                .await;
            this.update(cx, |ws, cx| {
                ws.insights.computing = false;
                ws.insights.data = out.map(Arc::new);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Recount what the Home card says, off the main thread.
    pub(super) fn refresh_home_insights(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            self.insights.home = HomeCounts::default();
            return;
        };
        let files = self.files.clone();
        self.insights.home_task = Some(cx.spawn(async move |this, cx| {
            let counts = cx
                .background_executor()
                .spawn(async move { home_counts(&vault, &files) })
                .await;
            this.update(cx, |ws, cx| {
                ws.insights.home = counts;
                cx.notify();
            })
            .ok();
        }));
    }

    // ----- actions --------------------------------------------------------------

    pub(super) fn set_insights_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.insights.tab = tab;
        self.insights.confirm_create = None;
        cx.notify();
    }

    pub(super) fn toggle_cluster(&mut self, id: usize, cx: &mut Context<Self>) {
        self.insights.open_cluster = (self.insights.open_cluster != Some(id)).then_some(id);
        cx.notify();
    }

    pub(super) fn toggle_missing(&mut self, name: &str, cx: &mut Context<Self>) {
        let same = self.insights.open_missing.as_deref() == Some(name);
        self.insights.open_missing = (!same).then(|| name.to_string());
        cx.notify();
    }

    /// Add an entity proposal for the missing note `name`: one line in the
    /// proposal store, checked like any proposal. No note is touched.
    pub(super) fn propose_entity(&mut self, name: &str, cx: &mut Context<Self>) {
        let (Some(vault), Some(data)) = (self.vault.clone(), self.insights.data.clone()) else {
            return;
        };
        let Some(c) = data.ins.missing_notes.iter().find(|c| c.name == name) else {
            return;
        };
        let draft = ProposalDraft {
            kind: Kind::Entity,
            source: c.evidence_note.clone(),
            target: c.name.clone(),
            evidence: c.evidence.clone(),
            confidence: ENTITY_CONFIDENCE,
            origin: Origin::Computed,
            reason: Some(format!("named in {} notes", c.notes.len())),
        };
        let result = ProposalStore::open(vault.root()).and_then(|store| {
            let view = store.view()?;
            match validate(&vault, &draft, &view) {
                Ok(p) => store.add(&p).map(|added| added.then_some(p)),
                Err(e) => Err(std::io::Error::other(e.to_string())),
            }
        });
        self.notice = Some(match result {
            Ok(Some(_)) => format!("Proposed \u{201c}{name}\u{201d} as an entity"),
            Ok(None) => format!("\u{201c}{name}\u{201d} is already proposed"),
            Err(e) => format!("Could not propose \u{201c}{name}\u{201d}: {e}"),
        });
        if let Some(d) = self.insights.data.clone() {
            let mut proposed = d.proposed.clone();
            if proposed_entities(&vault).contains(name) {
                proposed.insert(name.to_string());
            }
            self.insights.data = Some(Arc::new(Computed {
                graph: d.graph.clone(),
                ins: d.ins.clone(),
                proposed,
            }));
        }
        self.refresh_home_insights(cx);
        cx.notify();
    }

    pub(super) fn ask_create_note(&mut self, name: &str, cx: &mut Context<Self>) {
        self.insights.confirm_create = Some(name.to_string());
        cx.notify();
    }

    pub(super) fn cancel_create_note(&mut self, cx: &mut Context<Self>) {
        self.insights.confirm_create = None;
        cx.notify();
    }

    /// Create an empty note titled `name` at the dex root and open it. Only
    /// after the confirmation row; a clashing title gets a number.
    pub(super) fn create_entity_note(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insights.confirm_create = None;
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let existing = self.files.iter().map(|f| f.rel.as_str());
        let rel = match glyphdex_core::note_ops::new_note_rel(existing, "", name) {
            Ok(rel) => rel,
            Err(e) => {
                self.notice = Some(e);
                cx.notify();
                return;
            }
        };
        if let Err(e) = vault.write_atomic(&rel, "") {
            self.notice = Some(format!("Could not create {rel}: {e}"));
            cx.notify();
            return;
        }
        self.rescan_vault(&vault);
        self.open_path(&rel, window, cx);
        cx.notify();
    }

    // ----- Home card ------------------------------------------------------------

    /// The compact card on Home: only when there is something to say.
    pub(super) fn render_insights_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = card_rows(&self.insights.home);
        if rows.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let mut line = div().flex().flex_wrap().items_center().gap_4();
        for (i, (target, text)) in rows.into_iter().enumerate() {
            line = line.child(
                div()
                    .id(("insights-card", i))
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, window, cx| match target {
                        CardTarget::Review => this.open_review(window, cx),
                        CardTarget::Pending => this.open_suggestions(window, cx),
                        CardTarget::Orphans => this.open_insights_tab(Tab::Overview, window, cx),
                    }))
                    .child(text),
            );
        }
        Some(
            div()
                .id("insights-home-card")
                .w_full()
                .px_4()
                .py_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Icon::new(IconName::Diamond))
                        .child("Insights"),
                )
                .child(line)
                .into_any_element(),
        )
    }

    // ----- sidebar entry --------------------------------------------------------

    // ----- the page -------------------------------------------------------------

    pub(super) fn render_insights(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut tabs = div().flex().items_center().gap_1();
        for (i, tab) in Tab::ALL.into_iter().enumerate() {
            let on = self.insights.tab == tab;
            tabs = tabs.child(
                div()
                    .id(("insights-tab", i))
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .when(on, |d| d.bg(theme.accent).font_weight(FontWeight::SEMIBOLD))
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_insights_tab(tab, cx)))
                    .child(tab.label()),
            );
        }
        let body = match (&self.insights.data, self.insights.computing) {
            (None, true) => note_line("Reading the dex\u{2026}", &theme).into_any_element(),
            (None, false) => {
                note_line("Nothing to analyse: open a dex first.", &theme).into_any_element()
            }
            (Some(d), _) => match self.insights.tab {
                Tab::Clusters => self.render_clusters(d, cx).into_any_element(),
                Tab::Gaps => self.render_gaps(d, cx).into_any_element(),
                Tab::Timeline => self.render_timeline(d, cx).into_any_element(),
                Tab::Overview => self.render_overview(d, cx).into_any_element(),
            },
        };
        div()
            .id("insights")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_4()
            .max_w(px(960.0))
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Insights"),
            )
            .child(tabs)
            .child(body)
    }

    fn render_clusters(&self, d: &Computed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = div().flex().flex_col().gap_1();
        for c in &d.ins.clusters {
            let id = c.id;
            let open = self.insights.open_cluster == Some(id);
            let mut row = div().flex().flex_col().child(
                div()
                    .id(("cluster-row", id))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_cluster(id, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().child(c.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(c.top_terms.join(", ")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} \u{00b7} {} links inside \u{00b7} {} outside",
                                plural(c.members.len(), "note", "notes"),
                                c.internal_edges,
                                c.external_edges
                            )),
                    ),
            );
            if open {
                row = row.child(self.render_member_list(&d.graph, &c.members, "member", cx));
            }
            list = list.child(row);
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(note_line(
                &format!(
                    "{} found by grouping the notes that link or sit together. Click one to see its notes.",
                    plural(d.ins.clusters.len(), "cluster", "clusters")
                ),
                &theme,
            ))
            .child(list)
    }

    /// Clickable note rows (at most [`LIST_MAX`]).
    fn render_member_list(
        &self,
        g: &Graph,
        members: &[NodeId],
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut list = div().flex().flex_col().pl_6().pb_2();
        for (i, &n) in members.iter().take(LIST_MAX).enumerate() {
            let Some(rel) = g.node(n).path.clone() else {
                continue;
            };
            let (title, folder) = palette::title_and_folder(&rel);
            let (title, folder) = (title.to_string(), folder);
            list = list.child(
                div()
                    .id((id, i))
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .text_sm()
                    .hover(|d| d.bg(theme.accent))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_note(&rel, window, cx)),
                    )
                    .child(title)
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(folder),
                    ),
            );
        }
        if members.len() > LIST_MAX {
            list = list.child(note_line(
                &format!("and {} more", members.len() - LIST_MAX),
                &theme,
            ));
        }
        list
    }

    fn render_gaps(&self, d: &Computed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut gaps = div().flex().flex_col().gap_1();
        for (i, gap) in d.ins.cluster_gaps.iter().enumerate() {
            let (a, b) = (&d.ins.clusters[gap.a], &d.ins.clusters[gap.b]);
            gaps = gaps.child(
                div()
                    .id(("gap-row", i))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .child(format!("{}  and  {}", a.name, b.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{:.0}% alike \u{00b7} {}",
                                gap.similarity * 100.0,
                                gap.shared_terms.join(", ")
                            )),
                    ),
            );
        }
        let mut missing = div().flex().flex_col().gap_1();
        for (i, c) in d.ins.missing_notes.iter().enumerate() {
            let name = c.name.clone();
            let proposed = d.proposed.contains(&c.name);
            let confirming = self.insights.confirm_create.as_deref() == Some(c.name.as_str());
            let (n1, n2, n3) = (name.clone(), name.clone(), name.clone());
            let mut actions = div().flex().items_center().gap_1();
            if confirming {
                actions = actions
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Create an empty note \u{201c}{name}\u{201d}?")),
                    )
                    .child(
                        Button::new(("create-yes", i))
                            .label("Create")
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.create_entity_note(&n1, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("create-no", i))
                            .label("Cancel")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_create_note(cx))),
                    );
            } else {
                actions = actions
                    .child(if proposed {
                        Button::new(("propose-entity", i))
                            .label("Proposed")
                            .small()
                            .ghost()
                            .disabled(true)
                    } else {
                        Button::new(("propose-entity", i))
                            .label("Propose as entity")
                            .small()
                            .ghost()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.propose_entity(&n2, cx)),
                            )
                    })
                    .child(
                        Button::new(("create-note", i))
                            .label("Create note")
                            .small()
                            .ghost()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.ask_create_note(&n3, cx)),
                            ),
                    );
            }
            let listed = self.insights.open_missing.as_deref() == Some(c.name.as_str());
            let toggle_name = c.name.clone();
            let mentioning = listed.then(|| {
                let mut l = div().flex().flex_col().pl_6().pb_2();
                for (k, rel) in c.notes.iter().take(LIST_MAX).enumerate() {
                    let rel = rel.clone();
                    let (title, folder) = palette::title_and_folder(&rel);
                    let (title, folder) = (title.to_string(), folder);
                    l = l.child(
                        div()
                            .id(("missing-note", i * 1000 + k))
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .flex()
                            .gap_2()
                            .cursor_pointer()
                            .text_sm()
                            .hover(|d| d.bg(theme.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_note(&rel, window, cx)
                            }))
                            .child(title)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(folder),
                            ),
                    );
                }
                if c.notes.len() > LIST_MAX {
                    l = l.child(note_line(
                        &format!("and {} more", c.notes.len() - LIST_MAX),
                        &theme,
                    ));
                }
                l
            });
            missing = missing.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(("missing-row", i))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.accent))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_missing(&toggle_name, cx)
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_sm().child(format!(
                                        "{}  \u{00b7}  {}",
                                        c.name,
                                        plural(c.notes.len(), "note", "notes")
                                    )))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(short(&c.evidence)),
                                    ),
                            )
                            .child(actions),
                    )
                    .children(mentioning),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(section("Clusters that never link", &theme))
            .child(if d.ins.cluster_gaps.is_empty() {
                note_line(
                    "No two similar clusters are cut off from each other.",
                    &theme,
                )
                .into_any_element()
            } else {
                gaps.into_any_element()
            })
            .child(section("Missing notes", &theme))
            .child(note_line(
                "Names that several notes mention and no note is titled after. Click one to see the notes.",
                &theme,
            ))
            .child(if d.ins.missing_notes.is_empty() {
                note_line("None found.", &theme).into_any_element()
            } else {
                missing.into_any_element()
            })
    }

    fn render_timeline(&self, d: &Computed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let t = &d.ins.timeline;
        let mut out = div().flex().flex_col().gap_3().child(note_line(
            &format!(
                "{} dated, {} without a date. A flag marks a meeting that links to no other note.",
                plural(t.meeting_count(), "meeting", "meetings"),
                t.undated.len()
            ),
            &theme,
        ));
        let mut k: usize = 0;
        for m in &t.months {
            let mut month = div().flex().flex_col().child(
                div()
                    .px_3()
                    .pt_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(
                        "{}  \u{00b7}  {}",
                        month_name(m.year, m.month),
                        plural(m.meetings.len(), "meeting", "meetings")
                    )),
            );
            for meeting in &m.meetings {
                let rel = meeting.path.clone();
                let (title, _) = palette::title_and_folder(&meeting.path);
                month =
                    month.child(
                        div()
                            .id(("meeting-row", k))
                            .px_3()
                            .py_0p5()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .text_sm()
                            .hover(|d| d.bg(theme.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_note(&rel, window, cx)
                            }))
                            .child(
                                div()
                                    .w(px(90.0))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{:02}-{:02}-{:02}",
                                        meeting.date.year(),
                                        meeting.date.month(),
                                        meeting.date.day()
                                    )),
                            )
                            .child(div().flex_1().min_w_0().child(title.to_string()))
                            .when(meeting.no_outgoing_link, |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .rounded_full()
                                        .text_xs()
                                        .border_1()
                                        .border_color(theme.border)
                                        .child("no links"),
                                )
                            }),
                    );
                k += 1;
            }
            out = out.child(month);
        }
        out
    }

    fn render_overview(&self, d: &Computed, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = &d.ins.stats;
        let stat = |label: &str, value: String| {
            div()
                .flex()
                .justify_between()
                .px_3()
                .py_1()
                .text_sm()
                .child(label.to_string())
                .child(div().text_color(theme.muted_foreground).child(value))
        };
        let signed = |n: i64| format!("{n:+}");
        let mut card = div()
            .flex()
            .flex_col()
            .max_w(px(420.0))
            .child(stat("Notes", s.notes.to_string()))
            .child(stat(
                "Notes with no link (meeting notes not counted)",
                format!("{} ({:.0}%)", s.orphans, s.orphan_share * 100.0),
            ))
            .child(stat("Links between notes", s.links.to_string()))
            .child(stat("Links per note", format!("{:.2}", s.link_density)))
            .child(stat("Unresolved link targets", s.ghosts.to_string()))
            .child(stat("Entity proposals", d.proposed.len().to_string()));
        card = card.child(match &d.ins.growth {
            Some(g) => stat(
                &format!("Since {}", g.since),
                format!(
                    "{} notes, {} links, {} orphans",
                    signed(g.notes),
                    signed(g.links),
                    signed(g.orphans)
                ),
            ),
            None => stat("Growth", "tracked from the next day".to_string()),
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(card)
            .child(section(
                "Notes with no link (meeting notes not counted)",
                &theme,
            ))
            .child(self.render_member_list(&d.graph, &d.ins.orphans, "orphan", cx))
    }
}

fn note_line(text: &str, theme: &gpui_kit::component::Theme) -> Div {
    div()
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(text.to_string())
}

fn section(title: &str, theme: &gpui_kit::component::Theme) -> Div {
    div()
        .pt_2()
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .border_b_1()
        .border_color(theme.border)
        .child(title.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings GPUI's `test` macro; these are plain unit tests.
    use std::prelude::v1::test;

    fn counts(notes: usize, orphans: usize, pending: usize, review: usize) -> HomeCounts {
        HomeCounts {
            notes,
            orphans,
            pending,
            review,
        }
    }

    fn texts(c: HomeCounts) -> Vec<String> {
        card_rows(&c).into_iter().map(|(_, t)| t).collect()
    }

    #[test]
    fn the_card_is_silent_on_a_fresh_dex() {
        assert!(texts(counts(0, 0, 0, 0)).is_empty());
        // A new dex is all orphans: not news below the threshold.
        assert!(texts(counts(9, 9, 0, 0)).is_empty());
        // A connected dex has nothing to say either.
        assert!(texts(counts(50, 0, 0, 0)).is_empty());
    }

    #[test]
    fn the_card_names_what_there_is_with_plurals() {
        assert_eq!(texts(counts(10, 1, 0, 0)), ["1 orphan"]);
        assert_eq!(
            texts(counts(100, 40, 3, 1)),
            ["40 orphans", "3 pending suggestions", "1 note needs review"]
        );
        assert_eq!(
            texts(counts(5, 5, 1, 2)),
            ["1 pending suggestion", "2 notes need review"],
            "pending and review show even in a small dex"
        );
        let targets: Vec<CardTarget> = card_rows(&counts(100, 4, 3, 1))
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(
            targets,
            [CardTarget::Orphans, CardTarget::Pending, CardTarget::Review]
        );
    }

    #[test]
    fn evidence_is_cut_on_a_character_boundary() {
        let long = "\u{00e9}".repeat(EVIDENCE_CHARS + 20);
        let s = short(&long);
        assert_eq!(s.chars().count(), EVIDENCE_CHARS + 1);
        assert!(s.ends_with('\u{2026}'));
        assert_eq!(short("brief"), "brief");
        assert_eq!(month_name(2026, 11), "November 2026");
    }
}
