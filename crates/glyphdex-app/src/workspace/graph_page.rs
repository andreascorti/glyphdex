//! The Graph page (docs/integrations/16-knowledge-graph-plan, features 1 to 3): the whole dex as a graph, the
//! local graph and related notes next to a note's backlinks, and the orphans
//! and ghosts lists. The graph, its layout and the lists are computed off the
//! main thread; the pure parts are in `graph_view`.

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use glyphdex_core::vault::VaultEvent;
use glyphdex_graph::{
    accept::accept_related,
    build::BuildOptions,
    lists::{self, GhostRow},
    model::{Graph, NodeId, NodeKind},
    proposals::title_of,
    similar::Similarity,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Mode, View, Workspace};
use crate::canvas_tool::Camera;
use crate::graph_view::{
    data::{self, Filters, PageData},
    geometry::{self, Dir, P, Viewport},
    paint::{self, Paint},
    scene::{self, SceneInput},
    style::{self, ColorMode},
};
use crate::{links, note_ops, palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Graph,
    Orphans,
    Ghosts,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// Dragging the background.
    Pan {
        last: P,
        moved: bool,
    },
    /// Pressed on a node; becomes a drag (and pins it) after a few pixels.
    Node {
        index: usize,
        down: P,
        moved: bool,
    },
}

pub(super) struct OrphanRow {
    pub path: String,
    pub title: String,
    pub folder: String,
}

/// The "Link to..." picker of one orphan.
pub(super) struct Picker {
    pub source: String,
    input: Entity<InputState>,
    pub items: Vec<String>,
    _sub: Subscription,
}

/// The local graph of the open note.
pub(super) struct Local {
    pub key: (String, usize),
    pub data: PageData,
}

pub(super) enum Sim {
    Idle,
    Building,
    Ready(Arc<Similarity>),
}

pub(super) struct GraphUi {
    pub tab: Tab,
    /// Build options (toolbar toggles that change the node set).
    pub folders: bool,
    pub tags: bool,
    pub ghosts: bool,
    /// View filters (they hide nodes, they do not rebuild).
    pub filters: Filters,
    pub color: ColorMode,
    pub data: Option<PageData>,
    /// Visible nodes and drawn edges under the current filters.
    pub vis: Vec<bool>,
    pub vis_edges: Vec<usize>,
    building: bool,
    stale: bool,
    task: Option<Task<()>>,
    cache_file: Option<PathBuf>,
    pub cam: Camera,
    pub(super) fitted: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pub hovered: Option<usize>,
    pub selected: Option<usize>,
    drag: Drag,
    pub search: Entity<InputState>,
    pub focus: FocusHandle,
    pub folder_menu: bool,
    /// No neighbours following a dragged node. Off unless
    /// `GLYPHDEX_REDUCE_MOTION` is set (there is no app setting yet).
    pub reduced_motion: bool,
    /// The graph of note content (no folder edges): lists and local graph.
    pub(super) content: Option<Arc<Graph>>,
    content_stale: bool,
    content_loading: bool,
    content_task: Option<Task<()>>,
    pub orphans: Vec<OrphanRow>,
    pub ghost_rows: Vec<GhostRow>,
    pub picker: Option<Picker>,
    pub local_depth: usize,
    pub(super) local: Option<Local>,
    local_pending: Option<(String, usize)>,
    local_task: Option<Task<()>>,
    pub(super) local_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) sim: Sim,
    sim_task: Option<Task<()>>,
    _sub: Subscription,
}

impl GraphUi {
    pub(super) fn new(
        cache_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> GraphUi {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a note"));
        let sub = cx.subscribe_in(
            &search,
            window,
            |this: &mut Workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.graph_search(false, window, cx),
                InputEvent::PressEnter { .. } => this.graph_search(true, window, cx),
                _ => {}
            },
        );
        GraphUi {
            tab: Tab::Graph,
            folders: true,
            tags: true,
            ghosts: true,
            filters: Filters::default(),
            color: ColorMode::Folder,
            data: None,
            vis: Vec::new(),
            vis_edges: Vec::new(),
            building: false,
            stale: false,
            task: None,
            cache_file,
            cam: Camera::default(),
            fitted: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            hovered: None,
            selected: None,
            drag: Drag::None,
            search,
            focus: cx.focus_handle().tab_stop(true),
            folder_menu: false,
            reduced_motion: std::env::var_os("GLYPHDEX_REDUCE_MOTION")
                .is_some_and(|v| v != "0" && !v.is_empty()),
            content: None,
            content_stale: false,
            content_loading: false,
            content_task: None,
            orphans: Vec::new(),
            ghost_rows: Vec::new(),
            picker: None,
            local_depth: 1,
            local: None,
            local_pending: None,
            local_task: None,
            local_bounds: Rc::new(Cell::new(Bounds::default())),
            sim: Sim::Idle,
            sim_task: None,
            _sub: sub,
        }
    }

    pub(super) fn viewport(&self) -> Viewport {
        let b = self.bounds.get();
        Viewport {
            w: f64::from(f32::from(b.size.width)),
            h: f64::from(f32::from(b.size.height)),
        }
    }
}

fn dist(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl Workspace {
    // ----- opening, building, refreshing ----------------------------------

    /// Show the Graph page (sidebar row, palette command "Open graph").
    pub fn open_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(cx);
        self.view = View::Graph;
        window.focus(&self.graph.focus, cx);
        cx.notify();
    }

    /// Called by the vault watcher path: everything derived from the notes is
    /// stale. The page rebuilds when it is shown (warm started from the cached
    /// positions, so it moves little), the panels when they are next drawn.
    pub(super) fn graph_vault_changed(&mut self, cx: &mut Context<Self>) {
        self.graph.stale = true;
        self.graph.content_stale = true;
        self.graph.local = None;
        self.graph.local_pending = None;
        if self.view == View::Graph {
            self.graph_check(cx);
        }
    }

    /// Start whatever the current view needs and does not have (idempotent;
    /// called while rendering).
    pub(super) fn graph_check(&mut self, cx: &mut Context<Self>) {
        if self.vault.is_none() {
            return;
        }
        if self.view == View::Graph {
            if self.graph.tab == Tab::Graph {
                if self.graph.data.is_none() || self.graph.stale {
                    self.graph_build(cx);
                }
            } else if self.graph.content.is_none() || self.graph.content_stale {
                self.graph_content_build(cx);
            }
        }
        if self.view == View::Note && self.mode == Mode::Preview && self.session.rel.is_some() {
            if self.graph.content.is_none() || self.graph.content_stale {
                self.graph_content_build(cx);
            } else if let Some(rel) = self.session.rel.clone() {
                let key = (rel, self.graph.local_depth);
                let have = self.graph.local.as_ref().is_some_and(|l| l.key == key);
                if !have && self.graph.local_pending.as_ref() != Some(&key) {
                    self.graph_local_build(key, cx);
                }
            }
            if matches!(self.graph.sim, Sim::Idle) {
                self.graph_similarity_build(cx);
            }
        }
    }

    /// Build the page graph and its layout off the main thread.
    pub(super) fn graph_build(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if self.graph.building {
            self.graph.stale = true;
            return;
        }
        self.graph.building = true;
        self.graph.stale = false;
        let opts = BuildOptions {
            include_folders: self.graph.folders,
            include_tags: self.graph.tags,
            include_ghosts: self.graph.ghosts,
            hide_noise_ghosts: true,
        };
        let cache = self.graph.cache_file.clone();
        self.graph.task = Some(cx.spawn(async move |this, cx| {
            let built = cx
                .background_executor()
                .spawn(async move { data::build_page(&vault, &opts, cache.as_deref()) })
                .await;
            this.update(cx, |ws, cx| ws.graph_built(built, cx)).ok();
        }));
        cx.notify();
    }

    fn graph_built(&mut self, built: std::io::Result<PageData>, cx: &mut Context<Self>) {
        self.graph.building = false;
        match built {
            Ok(d) => {
                let selected = self
                    .graph
                    .selected
                    .and_then(|i| self.graph.data.as_ref()?.graph.nodes.get(i)?.path.clone());
                self.graph.data = Some(d);
                self.graph.selected = selected.and_then(|p| {
                    let d = self.graph.data.as_ref()?;
                    d.graph.find_by_path(&p).map(NodeId::index)
                });
                self.graph.hovered = None;
                self.graph.drag = Drag::None;
                self.graph_refresh_visible();
            }
            Err(e) => {
                // An empty page, not a retry on every frame.
                self.notice = Some(format!("Could not build the graph: {e}"));
                self.graph.data = Some(PageData::from_graph(Graph::default(), None, &[]));
                self.graph.selected = None;
                self.graph_refresh_visible();
            }
        }
        if self.graph.stale {
            self.graph_build(cx);
        }
        cx.notify();
    }

    /// Recompute the visible nodes and edges after the data or a filter changed.
    pub(super) fn graph_refresh_visible(&mut self) {
        match &self.graph.data {
            Some(d) => {
                self.graph.vis = d.visible_nodes(&self.graph.filters);
                self.graph.vis_edges = d.visible_edges(&self.graph.vis);
                if self.graph.selected.is_some_and(|i| !self.graph.vis[i]) {
                    self.graph.selected = None;
                }
                if self.graph.hovered.is_some_and(|i| !self.graph.vis[i]) {
                    self.graph.hovered = None;
                }
            }
            None => {
                self.graph.vis.clear();
                self.graph.vis_edges.clear();
            }
        }
    }

    /// The graph of note content for the lists and the local graph.
    fn graph_content_build(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if self.graph.content_loading {
            return;
        }
        self.graph.content_loading = true;
        self.graph.content_stale = false;
        self.graph.content_task = Some(cx.spawn(async move |this, cx| {
            let built = cx
                .background_executor()
                .spawn(async move { data::content_graph(&vault) })
                .await;
            this.update(cx, |ws, cx| {
                ws.graph.content_loading = false;
                match built {
                    Ok(g) => {
                        ws.graph.orphans = lists::loose_orphans(&g)
                            .into_iter()
                            .filter_map(|id| {
                                let n = g.node(id);
                                let path = n.path.clone()?;
                                Some(OrphanRow {
                                    title: n.label.clone(),
                                    folder: n.folder.clone(),
                                    path,
                                })
                            })
                            .collect();
                        ws.graph.orphans.sort_by_key(|o| o.path.to_lowercase());
                        ws.graph.ghost_rows = lists::ghosts(&g);
                        ws.graph.content = Some(Arc::new(g));
                        ws.graph.local = None;
                        ws.graph.local_pending = None;
                    }
                    Err(e) => {
                        // Empty lists, not a retry on every frame.
                        ws.notice = Some(format!("Could not read the notes: {e}"));
                        ws.graph.content = Some(Arc::new(Graph::default()));
                        ws.graph.orphans.clear();
                        ws.graph.ghost_rows.clear();
                    }
                }
                if ws.graph.content_stale {
                    ws.graph_content_build(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn graph_local_build(&mut self, key: (String, usize), cx: &mut Context<Self>) {
        let Some(g) = self.graph.content.clone() else {
            return;
        };
        self.graph.local_pending = Some(key.clone());
        let k = key.clone();
        self.graph.local_task = Some(cx.spawn(async move |this, cx| {
            let data = cx
                .background_executor()
                .spawn(async move { data::local_page(&g, &k.0, k.1) })
                .await;
            this.update(cx, |ws, cx| {
                if ws.graph.local_pending.as_ref() == Some(&key) {
                    ws.graph.local = data.map(|data| Local { key, data });
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Related notes need the text of every note: built once per session, when
    /// the first note panel is drawn.
    fn graph_similarity_build(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.graph.sim = Sim::Building;
        self.graph.sim_task = Some(cx.spawn(async move |this, cx| {
            let sim = cx
                .background_executor()
                .spawn(async move { Similarity::build(&vault) })
                .await;
            this.update(cx, |ws, cx| {
                ws.graph.sim = Sim::Ready(Arc::new(sim));
                cx.notify();
            })
            .ok();
        }));
    }

    // ----- filters and toggles --------------------------------------------

    /// Folders, tags and ghosts change the node set: rebuild (positions of
    /// nodes that stay come from the cache).
    pub(super) fn graph_toggle_layer(&mut self, which: Layer, cx: &mut Context<Self>) {
        match which {
            Layer::Folders => self.graph.folders = !self.graph.folders,
            Layer::Tags => self.graph.tags = !self.graph.tags,
            Layer::Ghosts => self.graph.ghosts = !self.graph.ghosts,
        }
        self.graph_build(cx);
    }

    pub(super) fn graph_set_only_connected(&mut self, on: bool, cx: &mut Context<Self>) {
        self.graph.filters.only_connected = on;
        self.graph_refresh_visible();
        cx.notify();
    }

    pub(super) fn graph_set_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.graph.filters.folder = folder;
        self.graph.folder_menu = false;
        self.graph_refresh_visible();
        self.graph_fit_now();
        cx.notify();
    }

    pub(super) fn graph_cycle_color(&mut self, cx: &mut Context<Self>) {
        self.graph.color = self.graph.color.next();
        cx.notify();
    }

    pub(super) fn graph_toggle_folder_menu(&mut self, cx: &mut Context<Self>) {
        self.graph.folder_menu = !self.graph.folder_menu;
        cx.notify();
    }

    pub(super) fn graph_set_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.graph.local_depth = depth;
        cx.notify();
    }

    pub(super) fn graph_set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.graph.tab = tab;
        self.graph.picker = None;
        self.graph.folder_menu = false;
        cx.notify();
    }

    // ----- camera and selection ------------------------------------------

    /// Fit all visible nodes (the `0` key). Needs the drawn size.
    pub(super) fn graph_fit_now(&mut self) {
        let vp = self.graph.viewport();
        if let Some(d) = &self.graph.data
            && vp.w > 0.0
            && vp.h > 0.0
        {
            self.graph.cam = geometry::fit_camera(d.positions(), &self.graph.vis, vp);
            self.graph.fitted = true;
        }
    }

    /// First draw of a graph: fit it once the drawn size is known.
    pub(super) fn graph_fit_first(&mut self, window: &mut Window) {
        let g = &self.graph;
        if self.view == View::Graph && g.tab == Tab::Graph && g.data.is_some() && !g.fitted {
            if g.viewport().w > 0.0 {
                self.graph_fit_now();
            } else {
                window.request_animation_frame();
            }
        }
    }

    /// Open the note of node `i` (a note node only).
    pub(super) fn graph_open_node(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .graph
            .data
            .as_ref()
            .and_then(|d| d.graph.nodes.get(i))
            .filter(|n| n.kind == NodeKind::Note)
            .and_then(|n| n.path.clone());
        if let Some(p) = path {
            self.open_found_note(&p, window, cx);
        }
    }

    /// Search box: select the best title match and bring it to the centre.
    /// `commit` (Enter) also hands the keyboard to the graph.
    pub(super) fn graph_search(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let q = self.graph.search.read(cx).value().to_string();
        if q.trim().is_empty() {
            return;
        }
        let Some(d) = &self.graph.data else { return };
        let Some(&hit) = d.search(&q, &self.graph.vis).first() else {
            return;
        };
        let pos = d.positions()[hit];
        self.graph.selected = Some(hit);
        let vp = self.graph.viewport();
        if vp.w > 0.0 {
            self.graph.cam = geometry::center_on(self.graph.cam, pos, vp);
        }
        if commit {
            window.focus(&self.graph.focus, cx);
        }
        cx.notify();
    }

    // ----- pointer and keyboard (called by the page's handlers) -----------

    fn graph_view_pt(&self, pos: Point<Pixels>) -> P {
        let b = self.graph.bounds.get();
        [
            f64::from(f32::from(pos.x - b.origin.x)),
            f64::from(f32::from(pos.y - b.origin.y)),
        ]
    }

    fn graph_hit(&self, at: P) -> Option<usize> {
        let d = self.graph.data.as_ref()?;
        let zoom = self.graph.cam.zoom;
        geometry::hit_test(
            d.positions(),
            &self.graph.vis,
            |i| geometry::screen_radius(d.link_degree[i], zoom),
            self.graph.cam,
            at,
        )
    }

    pub(super) fn graph_pointer_down(
        &mut self,
        at: P,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.graph.folder_menu = false;
        match self.graph_hit(at) {
            Some(i) => {
                self.graph.selected = Some(i);
                if clicks >= 2 {
                    self.graph.drag = Drag::None;
                    self.graph_open_node(i, window, cx);
                } else {
                    self.graph.drag = Drag::Node {
                        index: i,
                        down: at,
                        moved: false,
                    };
                }
            }
            None => {
                self.graph.drag = Drag::Pan {
                    last: at,
                    moved: false,
                }
            }
        }
        cx.notify();
    }

    pub(super) fn graph_pointer_move(&mut self, at: P, pressed: bool, cx: &mut Context<Self>) {
        match self.graph.drag {
            Drag::Pan { last, moved } if pressed => {
                self.graph.cam.pan_view(at[0] - last[0], at[1] - last[1]);
                self.graph.drag = Drag::Pan {
                    last: at,
                    moved: moved || dist(at, last) > 0.0,
                };
            }
            Drag::Node { index, down, moved } if pressed => {
                if moved || dist(at, down) > 3.0 {
                    let world = geometry::to_world(self.graph.cam, at);
                    let calm = self.graph.reduced_motion;
                    if let Some(d) = &mut self.graph.data {
                        d.layout.pin(NodeId(index as u32), world);
                        if !calm {
                            // The neighbours follow a little (no animation loop).
                            d.layout.step(3);
                        }
                    }
                    self.graph.drag = Drag::Node {
                        index,
                        down,
                        moved: true,
                    };
                }
            }
            Drag::None => {
                let h = self.graph_hit(at);
                if h == self.graph.hovered {
                    return;
                }
                self.graph.hovered = h;
            }
            // The button went up outside the window: end the drag.
            _ => self.graph.drag = Drag::None,
        }
        cx.notify();
    }

    pub(super) fn graph_pointer_up(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.graph.drag, Drag::None) {
            Drag::Pan { moved: false, .. } => self.graph.selected = None,
            Drag::Node { moved: true, .. } => self.graph_save_cache(cx),
            _ => return,
        }
        cx.notify();
    }

    /// Keep the positions the user dragged (written off the main thread).
    fn graph_save_cache(&mut self, cx: &mut Context<Self>) {
        if let (Some(path), Some(d)) = (self.graph.cache_file.clone(), &self.graph.data) {
            let cache = d.cache();
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = data::save_cache(&path, &cache) {
                        eprintln!("glyphdex: graph layout not cached: {e}");
                    }
                })
                .detach();
        }
    }

    pub(super) fn graph_zoom(&mut self, at: P, factor: f64, cx: &mut Context<Self>) {
        self.graph.cam.zoom_at(at, factor);
        cx.notify();
    }

    fn graph_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dir = match ev.keystroke.key.as_str() {
            "left" => Some(Dir::Left),
            "right" => Some(Dir::Right),
            "up" => Some(Dir::Up),
            "down" => Some(Dir::Down),
            _ => None,
        };
        match ev.keystroke.key.as_str() {
            "0" => {
                self.graph_fit_now();
                cx.notify();
            }
            "escape" => {
                if self.graph.folder_menu {
                    self.graph.folder_menu = false;
                } else {
                    self.graph.selected = None;
                }
                cx.notify();
            }
            "enter" => match self.graph.selected {
                Some(i) => self.graph_open_node(i, window, cx),
                None => return,
            },
            _ if dir.is_some() => {
                if let Some(d) = dir {
                    self.graph_move_selection(d, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Arrow keys: to the nearest neighbour of the selection in that
    /// direction, else the nearest visible node that way. With nothing
    /// selected, the most connected visible note.
    pub(super) fn graph_move_selection(&mut self, dir: Dir, cx: &mut Context<Self>) {
        let Some(d) = &self.graph.data else { return };
        let vis = &self.graph.vis;
        let next = match self.graph.selected {
            None => (0..d.graph.nodes.len())
                .filter(|&i| vis[i] && d.graph.nodes[i].kind == NodeKind::Note)
                .min_by_key(|&i| d.rank[i]),
            Some(from) => {
                let nbrs: Vec<usize> = d
                    .graph
                    .adjacent(d.graph.nodes[from].id)
                    .iter()
                    .map(|(o, _)| o.index())
                    .filter(|&o| vis[o])
                    .collect();
                geometry::nearest_in_direction(d.positions(), from, nbrs, dir).or_else(|| {
                    geometry::nearest_in_direction(
                        d.positions(),
                        from,
                        (0..vis.len()).filter(|&i| vis[i]),
                        dir,
                    )
                })
            }
        };
        if next.is_some() {
            self.graph.selected = next;
            cx.notify();
        }
    }

    // ----- orphans and ghosts: the actions --------------------------------

    /// "Link to...": open the note picker for orphan `source`.
    pub(super) fn graph_open_picker(
        &mut self,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Link to which note?"));
        let src = source.to_string();
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Workspace, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = state.read(cx).value().to_string();
                    this.graph_picker_query(&q, cx);
                }
                InputEvent::PressEnter { .. } => {
                    let first = this
                        .graph
                        .picker
                        .as_ref()
                        .and_then(|p| p.items.first().cloned());
                    if let Some(t) = first {
                        this.graph_pick(&t, window, cx);
                    }
                }
                _ => {}
            },
        );
        let h = input.read(cx).focus_handle(cx);
        self.graph.picker = Some(Picker {
            source: src,
            input,
            items: Vec::new(),
            _sub: sub,
        });
        self.graph_picker_query("", cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// The picker's list: the palette's fuzzy title matching, notes only.
    pub(super) fn graph_picker_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(source) = self.graph.picker.as_ref().map(|p| p.source.clone()) else {
            return;
        };
        let mut recent: Vec<&glyphdex_core::vault::NoteFile> = self.files.iter().collect();
        recent.sort_by_key(|f| std::cmp::Reverse(f.mtime_ns));
        let notes: Vec<String> = recent.iter().map(|f| f.rel.clone()).collect();
        let items: Vec<String> = palette::results(query, &notes, &[])
            .into_iter()
            .filter_map(|it| match it {
                palette::Item::Note { rel } if rel != source => Some(rel),
                _ => None,
            })
            .collect();
        if let Some(p) = &mut self.graph.picker {
            p.items = items;
        }
        cx.notify();
    }

    /// Insert `[[target]]` in the `## Related` section of `source`, through
    /// `accept_related` and an atomic write. Nothing else in the file changes.
    pub(super) fn graph_pick(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.graph.picker.take().map(|p| p.source) else {
            return;
        };
        self.graph_link(&source, target, window, cx);
    }

    pub(super) fn graph_link(
        &mut self,
        source: &str,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.flush_save(cx);
        let title = title_of(target).to_string();
        // `[[title]]` must reach the note we mean.
        let resolves =
            links::resolve_link(&self.files, &title).is_some_and(|i| self.files[i].rel == target);
        if !resolves {
            self.notice = Some(format!(
                "Another note is also called \u{201c}{title}\u{201d}; rename one first"
            ));
            cx.notify();
            return;
        }
        let text = match vault.read(source) {
            Ok(t) => t,
            Err(e) => {
                self.notice = Some(format!("Could not read {source}: {e}"));
                cx.notify();
                return;
            }
        };
        let updated = accept_related(&text, &title, None);
        if updated == text {
            self.notice = Some(format!("{source} already links to {title}"));
            cx.notify();
            return;
        }
        if let Err(e) = vault.write_atomic(source, &updated) {
            self.notice = Some(format!("Could not write {source}: {e}"));
            cx.notify();
            return;
        }
        self.handle_vault_events(&[VaultEvent::Changed(source.to_string())], window, cx);
        self.notice = Some(format!("Linked {source} to {title}"));
        cx.notify();
    }

    /// "Create note" for a ghost: a new empty note named like the target.
    pub(super) fn graph_create_ghost(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let existing = self.files.iter().map(|f| f.rel.as_str());
        let rel = match note_ops::new_note_rel(existing, "", name) {
            Ok(r) => r,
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
        self.graph_vault_changed(cx);
        self.open_path(&rel, window, cx);
        cx.notify();
    }

    /// Click in the local graph panel: go to the note under the pointer.
    pub(super) fn graph_local_click(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = self.graph.local_bounds.get();
        let at = [
            f64::from(f32::from(pos.x - b.origin.x)),
            f64::from(f32::from(pos.y - b.origin.y)),
        ];
        let vp = Viewport {
            w: f64::from(f32::from(b.size.width)),
            h: f64::from(f32::from(b.size.height)),
        };
        let Some(l) = &self.graph.local else { return };
        let d = &l.data;
        let vis = vec![true; d.graph.nodes.len()];
        let cam = geometry::fit_camera(d.positions(), &vis, vp);
        let hit = geometry::hit_test(
            d.positions(),
            &vis,
            |i| geometry::screen_radius(d.link_degree[i], cam.zoom),
            cam,
            at,
        );
        let path = hit
            .filter(|&i| d.graph.nodes[i].kind == NodeKind::Note)
            .and_then(|i| d.graph.nodes[i].path.clone());
        if let Some(p) = path {
            self.open_found_note(&p, window, cx);
        }
    }

    // ----- rendering ------------------------------------------------------

    fn graph_paint(&self, d: &PageData, scene: scene::Scene, dark: bool, cx: &App) -> Paint {
        let theme = cx.theme();
        let slots = scene
            .nodes
            .iter()
            .map(|n| style::slot(self.graph.color, d, n.index))
            .collect();
        let labels = scene
            .nodes
            .iter()
            .map(|n| {
                n.label
                    .then(|| SharedString::from(d.graph.nodes[n.index].label.clone()))
            })
            .collect();
        Paint {
            scene,
            slots,
            labels,
            dark,
            background: theme.background,
            foreground: theme.foreground,
            accent: theme.primary,
        }
    }

    pub(super) fn render_graph_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.render_graph_toolbar(cx))
            .when_some(self.notice.clone(), |d, n| {
                d.child(
                    div()
                        .px_4()
                        .py_1()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(n),
                )
            })
            .child(match self.graph.tab {
                Tab::Graph => self.render_graph_canvas(cx).into_any_element(),
                Tab::Orphans => self.render_orphans(cx).into_any_element(),
                Tab::Ghosts => self.render_ghosts(cx).into_any_element(),
            })
    }

    fn render_graph_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &self.graph;
        let tab = |id: &'static str, label: String, t: Tab, cx: &mut Context<Self>| {
            Button::new(id)
                .label(label)
                .ghost()
                .small()
                .selected(g.tab == t)
                .on_click(cx.listener(move |this, _, _, cx| this.graph_set_tab(t, cx)))
        };
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            Button::new(id).label(label).ghost().small().selected(on)
        };
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(tab("graph-tab-graph", "Graph".into(), Tab::Graph, cx))
            .child(tab(
                "graph-tab-orphans",
                format!("Orphans ({})", g.orphans.len()),
                Tab::Orphans,
                cx,
            ))
            .child(tab(
                "graph-tab-ghosts",
                format!("Ghosts ({})", g.ghost_rows.len()),
                Tab::Ghosts,
                cx,
            ));
        if g.tab != Tab::Graph {
            return row;
        }
        let folder_label = g
            .filters
            .folder
            .clone()
            .unwrap_or_else(|| "All folders".to_string());
        row.child(div().w(px(180.0)).child(Input::new(&g.search)))
            .child(
                toggle("graph-folders", "Folders", g.folders)
                    .tooltip("Draw folders as edges")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.graph_toggle_layer(Layer::Folders, cx)),
                    ),
            )
            .child(
                toggle("graph-tags", "Tags", g.tags)
                    .tooltip("Show tags")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.graph_toggle_layer(Layer::Tags, cx)),
                    ),
            )
            .child(
                toggle("graph-ghosts", "Ghosts", g.ghosts)
                    .tooltip("Show unresolved links")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.graph_toggle_layer(Layer::Ghosts, cx)),
                    ),
            )
            .child(
                toggle(
                    "graph-connected",
                    "Only connected",
                    g.filters.only_connected,
                )
                .tooltip("Hide notes with no edge")
                .on_click(cx.listener(|this, _, _, cx| {
                    let on = !this.graph.filters.only_connected;
                    this.graph_set_only_connected(on, cx)
                })),
            )
            .child(
                Button::new("graph-color")
                    .label(g.color.label())
                    .ghost()
                    .small()
                    .tooltip("Change what colours the nodes")
                    .on_click(cx.listener(|this, _, _, cx| this.graph_cycle_color(cx))),
            )
            .child(
                Button::new("graph-folder")
                    .label(folder_label)
                    .icon(Icon::new(IconName::ChevronDown))
                    .ghost()
                    .small()
                    .tooltip("Show one top level folder")
                    .on_click(cx.listener(|this, _, _, cx| this.graph_toggle_folder_menu(cx))),
            )
            .child(
                Button::new("graph-fit")
                    .icon(Icon::new(IconName::Maximize))
                    .ghost()
                    .small()
                    .tooltip("Fit the graph (0)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.graph_fit_now();
                        cx.notify();
                    })),
            )
            .when_some(g.data.as_ref(), |d, data| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} nodes, {} edges",
                            g.vis.iter().filter(|v| **v).count(),
                            g.vis_edges.len() + data.proposed.len()
                        )),
                )
            })
    }

    fn render_graph_canvas(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &self.graph;
        let area = div()
            .id("graph-area")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .bg(theme.background)
            .track_focus(&g.focus)
            .on_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.graph_key(ev, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.graph.focus, cx);
                    let at = this.graph_view_pt(ev.position);
                    this.graph_pointer_down(at, ev.click_count, window, cx);
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = f64::from(f32::from(ev.delta.pixel_delta(px(16.0)).y));
                let at = this.graph_view_pt(ev.position);
                this.graph_zoom(at, (1.0 + dy * 0.01).clamp(0.5, 2.0), cx);
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                let at = this.graph_view_pt(ev.position);
                this.graph_zoom(at, (1.0 + f64::from(ev.delta)).clamp(0.5, 2.0), cx);
            }));
        let Some(d) = &g.data else {
            return area.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if g.building {
                        "Building the graph\u{2026}"
                    } else {
                        "Nothing to show yet"
                    }),
            );
        };
        let vp = g.viewport();
        let vp = if vp.w > 0.0 {
            vp
        } else {
            Viewport {
                w: 4000.0,
                h: 4000.0,
            }
        };
        let scene = scene::build_scene(&SceneInput {
            data: d,
            visible: &g.vis,
            edges: &g.vis_edges,
            cam: g.cam,
            viewport: vp,
            hovered: g.hovered,
            selected: g.selected,
        });
        let frame = self.graph_paint(d, scene, theme.is_dark(), cx);
        let bounds_cell = g.bounds.clone();
        let entity = cx.entity();
        let surface = canvas(
            move |bounds, _, _| bounds_cell.set(bounds),
            move |bounds, (), window, cx| {
                paint::paint(&frame, bounds, window, cx);
                // Moves and releases are tracked window-wide so a drag keeps
                // working when the pointer leaves the graph.
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let at = [
                            f64::from(f32::from(ev.position.x - bounds.origin.x)),
                            f64::from(f32::from(ev.position.y - bounds.origin.y)),
                        ];
                        let pressed = ev.pressed_button == Some(MouseButton::Left);
                        e.update(cx, |this, cx| this.graph_pointer_move(at, pressed, cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        e.update(cx, |this, cx| this.graph_pointer_up(cx));
                    }
                });
            },
        )
        .size_full();
        area.child(surface)
            .when(g.building, |a| {
                a.child(
                    div()
                        .absolute()
                        .bottom_3()
                        .left_3()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Updating the layout\u{2026}"),
                )
            })
            .children(self.render_graph_card(d, cx))
            .children(self.render_folder_menu(d, cx))
    }

    /// The card of the selected node: title, folder, degree, backlinks, Open.
    fn render_graph_card(&self, d: &PageData, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme().clone();
        let i = self.graph.selected?;
        let n = d.graph.nodes.get(i)?;
        let place = match n.kind {
            NodeKind::Note | NodeKind::Folder if !n.folder.is_empty() => n.folder.clone(),
            NodeKind::Note => "Dex root".to_string(),
            NodeKind::Tag => "Tag".to_string(),
            NodeKind::Ghost => "Unresolved link".to_string(),
            NodeKind::Folder => "Folder".to_string(),
            NodeKind::Entity => "Entity".to_string(),
        };
        let degree = d.graph.degree(n.id);
        let backlinks = d.backlinks[i];
        let is_note = n.kind == NodeKind::Note;
        let (linked, more) = card_notes(d, i, CARD_NOTES);
        Some(
            div()
                .id("graph-card")
                .absolute()
                .top_3()
                .right_3()
                .w(px(240.0))
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("graph-card-title")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        // A note's title opens the note.
                        .when(is_note, |t| {
                            t.cursor_pointer()
                                .text_color(theme.primary)
                                .hover(|h| h.underline())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.graph_open_node(i, window, cx)
                                }))
                        })
                        .child(n.label.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(place),
                )
                .child(
                    div()
                        .text_xs()
                        .child(format!("{degree} connections, {backlinks} backlinks")),
                )
                .when(!linked.is_empty(), |c| {
                    c.child(
                        div()
                            .id("graph-card-notes")
                            .mt_1()
                            .max_h(px(220.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if is_note { "Connected notes" } else { "Notes" }),
                            )
                            .children(linked.iter().map(|(j, label)| {
                                let j = *j;
                                div()
                                    .id(("graph-card-note", j))
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .cursor_pointer()
                                    .hover(|h| h.bg(theme.sidebar_accent))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.graph_open_node(j, window, cx)
                                    }))
                                    .child(label.clone())
                            }))
                            .when(more > 0, |l| {
                                l.child(
                                    div()
                                        .px_1()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("and {more} more")),
                                )
                            }),
                    )
                })
                .when(is_note, |c| {
                    c.child(
                        div().mt_1().child(
                            Button::new("graph-card-open")
                                .label("Open")
                                .small()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.graph_open_node(i, window, cx)
                                })),
                        ),
                    )
                }),
        )
    }

    fn render_folder_menu(&self, d: &PageData, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.graph.folder_menu {
            return None;
        }
        let theme = cx.theme().clone();
        let mut menu = div()
            .id("graph-folder-menu")
            .absolute()
            .top_1()
            .right_3()
            .w(px(220.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                div()
                    .id("graph-folder-all")
                    .px_2()
                    .py_1()
                    .text_sm()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|x| x.bg(theme.sidebar_accent))
                    .on_click(cx.listener(|this, _, _, cx| this.graph_set_folder(None, cx)))
                    .child("All folders"),
            );
        for (k, f) in d.folders.iter().enumerate() {
            let name = f.clone();
            menu = menu.child(
                div()
                    .id(("graph-folder-opt", k))
                    .px_2()
                    .py_1()
                    .text_sm()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|x| x.bg(theme.sidebar_accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.graph_set_folder(Some(name.clone()), cx)
                    }))
                    .child(f.clone()),
            );
        }
        Some(menu)
    }

    fn render_orphans(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &self.graph;
        let mut list = div()
            .id("graph-orphans")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4();
        list = list.child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .pb_2()
                .child(if g.content.is_none() {
                    "Reading the notes\u{2026}".to_string()
                } else {
                    format!(
                        "{} notes with no link to or from another note. Nothing changes until you choose a target.",
                        g.orphans.len()
                    )
                }),
        );
        if let Some(p) = &g.picker {
            let mut pick = div()
                .id("graph-picker")
                .mb_3()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_sm()
                        .pb_1()
                        .child(format!("Link {} to:", note_ops::stem(&p.source))),
                )
                .child(Input::new(&p.input));
            for (k, rel) in p.items.iter().enumerate() {
                let (title, folder) = palette::title_and_folder(rel);
                let target = rel.clone();
                pick = pick.child(
                    div()
                        .id(("graph-pick", k))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|x| x.bg(theme.accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.graph_pick(&target, window, cx)
                        }))
                        .child(div().text_sm().child(title.to_string()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(folder),
                        ),
                );
            }
            pick = pick.child(
                div().mt_1().child(
                    Button::new("graph-pick-cancel")
                        .label("Cancel")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.graph.picker = None;
                            cx.notify();
                        })),
                ),
            );
            list = list.child(pick);
        }
        for (k, o) in g.orphans.iter().enumerate() {
            let (open, link) = (o.path.clone(), o.path.clone());
            list = list.child(
                div()
                    .id(("graph-orphan", k))
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(o.title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(o.folder.clone()),
                            ),
                    )
                    .child(
                        Button::new(("graph-orphan-open", k))
                            .label("Open")
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_found_note(&open, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("graph-orphan-link", k))
                            .label("Link to\u{2026}")
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.graph_open_picker(&link, window, cx)
                            })),
                    ),
            );
        }
        list
    }

    fn render_ghosts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &self.graph;
        let mut list = div()
            .id("graph-ghosts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4();
        list = list.child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .pb_2()
                .child(if g.content.is_none() {
                    "Reading the notes\u{2026}".to_string()
                } else {
                    format!(
                        "{} link targets that are not notes. Numbers and file names are left out.",
                        g.ghost_rows.len()
                    )
                }),
        );
        for (k, row) in g.ghost_rows.iter().enumerate() {
            let name = row.target.clone();
            let by = row
                .referenced_by
                .iter()
                .take(3)
                .map(|p| note_ops::stem(p).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let more = row.referenced_by.len().saturating_sub(3);
            list = list.child(
                div()
                    .id(("graph-ghost", k))
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(format!(
                                "{} ({})",
                                row.target,
                                row.referenced_by.len()
                            )))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                if more > 0 {
                                    format!("{by} and {more} more")
                                } else {
                                    by
                                },
                            )),
                    )
                    .child(
                        Button::new(("graph-ghost-create", k))
                            .label("Create note")
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.graph_create_ghost(&name, window, cx)
                            })),
                    ),
            );
        }
        list
    }

    /// The local graph and related notes under a note's backlinks (preview).
    pub(super) fn render_local_graph(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme().clone();
        let rel = self.session.rel.clone()?;
        let g = &self.graph;
        let depth_btn = |id: &'static str, n: usize, cx: &mut Context<Self>| {
            Button::new(id)
                .label(n.to_string())
                .ghost()
                .small()
                .selected(g.local_depth == n)
                .tooltip(if n == 1 {
                    "Notes linked directly to this one"
                } else {
                    "Also the notes linked to those (two links away)"
                })
                .on_click(cx.listener(move |this, _, _, cx| this.graph_set_depth(n, cx)))
        };
        let mut panel = div()
            .id("graph-local")
            .mt_6()
            .pt_3()
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Local graph"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Links away"),
                    )
                    .child(depth_btn("graph-depth-1", 1, cx))
                    .child(depth_btn("graph-depth-2", 2, cx)),
            );
        match &g.local {
            Some(l) if l.key == (rel.clone(), g.local_depth) && l.data.graph.nodes.len() > 1 => {
                let d = &l.data;
                let b = g.local_bounds.get();
                let vp = Viewport {
                    w: f64::from(f32::from(b.size.width)).max(300.0),
                    h: 200.0,
                };
                let vis = vec![true; d.graph.nodes.len()];
                let cam = geometry::fit_camera(d.positions(), &vis, vp);
                let edges: Vec<usize> = (0..d.graph.edges.len()).collect();
                let mut scene = scene::build_scene(&SceneInput {
                    data: d,
                    visible: &vis,
                    edges: &edges,
                    cam,
                    viewport: vp,
                    hovered: None,
                    selected: Some(0),
                });
                // Name the note and its direct neighbours, however far out.
                let near: Vec<usize> = d
                    .graph
                    .adjacent(NodeId(0))
                    .iter()
                    .map(|(o, _)| o.index())
                    .collect();
                for n in &mut scene.nodes {
                    n.label = n.index == 0 || near.contains(&n.index);
                }
                let frame = self.graph_paint(d, scene, theme.is_dark(), cx);
                let cell = g.local_bounds.clone();
                let surface = canvas(
                    move |bounds, _, _| cell.set(bounds),
                    move |bounds, (), window, cx| paint::paint(&frame, bounds, window, cx),
                )
                .size_full();
                panel = panel.child(
                    div()
                        .id("graph-local-canvas")
                        .h(px(200.0))
                        .mt_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                this.graph_local_click(ev.position, window, cx)
                            }),
                        )
                        .child(surface),
                );
            }
            Some(l) if l.key.0 == rel && l.data.graph.nodes.len() <= 1 => {
                panel = panel.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .py_1()
                        .child("No links yet."),
                );
            }
            _ => {
                panel = panel.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .py_1()
                        .child("Computing\u{2026}"),
                );
            }
        }
        // Related notes (text similarity), lazily.
        panel = panel.child(
            div()
                .mt_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Related notes"),
        );
        match &g.sim {
            Sim::Ready(s) => {
                let rows = s.related(&rel, 6);
                if rows.is_empty() {
                    panel = panel.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .py_1()
                            .child("Nothing similar enough."),
                    );
                }
                for (k, (path, _score)) in rows.into_iter().enumerate() {
                    let (title, folder) = palette::title_and_folder(&path);
                    let (title, open) = (title.to_string(), path.clone());
                    panel = panel.child(
                        div()
                            .id(("graph-related", k))
                            .py_1()
                            .cursor_pointer()
                            .hover(|d| d.text_color(theme.link))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_found_note(&open, window, cx)
                            }))
                            .child(div().text_sm().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(folder),
                            ),
                    );
                }
            }
            _ => {
                panel = panel.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .py_1()
                        .child("Computing\u{2026}"),
                );
            }
        }
        Some(panel)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layer {
    Folders,
    Tags,
    Ghosts,
}

/// How many neighbouring notes the card of a selected node lists.
pub(super) const CARD_NOTES: usize = 12;

/// The notes node `i` touches (a note's neighbours, a folder's or tag's notes),
/// sorted by title, at most `max`, and how many more there are. The card lists
/// them so each can be opened from there.
pub(super) fn card_notes(d: &PageData, i: usize, max: usize) -> (Vec<(usize, String)>, usize) {
    let Some(n) = d.graph.nodes.get(i) else {
        return (Vec::new(), 0);
    };
    let mut linked: Vec<(usize, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &(other, _) in d.graph.adjacent(n.id) {
        let j = other.index();
        let m = &d.graph.nodes[j];
        if j != i && m.kind == NodeKind::Note && seen.insert(j) {
            linked.push((j, m.label.clone()));
        }
    }
    linked.sort_by_key(|(_, label)| label.to_lowercase());
    let more = linked.len().saturating_sub(max);
    linked.truncate(max);
    (linked, more)
}
