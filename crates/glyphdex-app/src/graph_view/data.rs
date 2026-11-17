//! What the graph page shows, computed off the main thread: the graph, its
//! settled layout (reused from a per-dex cache when the node set is the same),
//! the numbers painting needs, the read only proposals, and the view filters.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use glyphdex_core::Vault;
use glyphdex_graph::build::{BuildOptions, build_graph};
use glyphdex_graph::layout::{Layout, LayoutCache, LayoutOptions, node_key};
use glyphdex_graph::metrics::Metrics;
use glyphdex_graph::model::{EdgeKind, Graph, NodeKind};
use glyphdex_graph::proposals::{Filter, Kind, ProposalStore, Status as ProposalStatus};

use super::geometry::degree_ranks;

/// The graph, laid out, with what the painter and the filters need.
pub struct PageData {
    pub graph: Graph,
    pub layout: Layout,
    /// Label propagation community per node (for the community colour mode).
    pub community: Vec<u32>,
    /// Edges per node that are neither folder nor tag edges (ADR 0011).
    pub link_degree: Vec<u32>,
    /// Link and embed edges pointing at the node.
    pub backlinks: Vec<u32>,
    /// Degree (all edges) rank, 0 = most connected, for label level of detail.
    pub rank: Vec<usize>,
    /// First segment of the node's folder, "" at the root and for non-notes.
    pub top_folder: Vec<String>,
    /// First tag node adjacent to a note, for the tag colour mode.
    pub first_tag: Vec<Option<usize>>,
    /// Sorted distinct top level folders of the notes.
    pub folders: Vec<String>,
    /// Pending link and related proposals as node index pairs (read only).
    pub proposed: Vec<(usize, usize)>,
    /// True when every position came from the cache, so nothing was simulated.
    pub from_cache: bool,
}

pub fn top_level(folder: &str) -> &str {
    folder.split('/').next().unwrap_or("")
}

fn is_link_edge(k: EdgeKind) -> bool {
    !matches!(k, EdgeKind::Folder | EdgeKind::Tag)
}

impl PageData {
    /// Lays out and measures `graph`. `cache` seeds the positions; when it
    /// holds every node the layout is not simulated at all. `proposals` are
    /// `(source path, target path)` pairs of pending proposals.
    pub fn from_graph(
        graph: Graph,
        cache: Option<&LayoutCache>,
        proposals: &[(String, String)],
    ) -> PageData {
        let from_cache = !graph.nodes.is_empty()
            && cache.is_some_and(|c| {
                graph
                    .nodes
                    .iter()
                    .all(|n| c.positions.contains_key(&node_key(n)))
            });
        let mut layout = Layout::with_cache(&graph, &LayoutOptions::default(), cache);
        if !from_cache {
            layout.run_until_settled(400, 0.05);
        }
        let metrics = Metrics::compute(&graph);
        let n = graph.nodes.len();
        let mut link_degree = vec![0u32; n];
        let mut backlinks = vec![0u32; n];
        for e in &graph.edges {
            if is_link_edge(e.kind) && e.source != e.target {
                link_degree[e.source.index()] += 1;
                link_degree[e.target.index()] += 1;
            }
            if matches!(e.kind, EdgeKind::Link | EdgeKind::Embed) && e.source != e.target {
                backlinks[e.target.index()] += 1;
            }
        }
        let top_folder: Vec<String> = graph
            .nodes
            .iter()
            .map(|nd| match nd.kind {
                NodeKind::Note => top_level(&nd.folder).to_string(),
                NodeKind::Folder => nd
                    .path
                    .as_deref()
                    .map(|p| top_level(p).to_string())
                    .unwrap_or_default(),
                _ => String::new(),
            })
            .collect();
        let folders: Vec<String> = graph
            .nodes
            .iter()
            .zip(&top_folder)
            .filter(|(nd, f)| nd.kind == NodeKind::Note && !f.is_empty())
            .map(|(_, f)| f.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut first_tag = vec![None; n];
        for e in &graph.edges {
            if e.kind == EdgeKind::Tag {
                let (s, t) = (e.source.index(), e.target.index());
                let (note, tag) = if graph.nodes[t].kind == NodeKind::Tag {
                    (s, t)
                } else {
                    (t, s)
                };
                first_tag[note].get_or_insert(tag);
            }
        }
        let proposed = proposals
            .iter()
            .filter_map(|(s, t)| {
                let (s, t) = (graph.find_by_path(s)?, graph.find_by_path(t)?);
                (s != t).then_some((s.index(), t.index()))
            })
            .collect();
        PageData {
            rank: degree_ranks(&metrics.degree),
            community: metrics.community,
            link_degree,
            backlinks,
            top_folder,
            first_tag,
            folders,
            proposed,
            from_cache,
            layout,
            graph,
        }
    }

    pub fn positions(&self) -> &[(f32, f32)] {
        self.layout.positions()
    }

    /// The cache to save: every node's position by its stable key.
    pub fn cache(&self) -> LayoutCache {
        LayoutCache::from_layout(&self.graph, &self.layout)
    }

    /// Which nodes the current filters show.
    pub fn visible_nodes(&self, f: &Filters) -> Vec<bool> {
        let g = &self.graph;
        let mut vis: Vec<bool> = g
            .nodes
            .iter()
            .enumerate()
            .map(|(i, nd)| {
                let connected = g.degree(nd.id) > 0;
                if f.only_connected && !connected {
                    return false;
                }
                match (&f.folder, nd.kind) {
                    (Some(want), NodeKind::Note | NodeKind::Folder) => self.top_folder[i] == *want,
                    _ => true,
                }
            })
            .collect();
        if f.folder.is_some() {
            // Tags, ghosts and entities stay when a visible note reaches them.
            for (i, nd) in g.nodes.iter().enumerate() {
                if matches!(nd.kind, NodeKind::Tag | NodeKind::Ghost | NodeKind::Entity) && vis[i] {
                    vis[i] = g
                        .adjacent(nd.id)
                        .iter()
                        .any(|&(o, _)| matches!(g.node(o).kind, NodeKind::Note) && vis[o.index()]);
                }
            }
        }
        vis
    }

    /// Indexes into `graph.edges` of the edges drawn: both ends visible.
    pub fn visible_edges(&self, vis: &[bool]) -> Vec<usize> {
        self.graph
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| vis[e.source.index()] && vis[e.target.index()])
            .map(|(i, _)| i)
            .collect()
    }

    /// Visible nodes that satisfy a search of titles, best first (the
    /// palette's matcher).
    pub fn search(&self, query: &str, vis: &[bool]) -> Vec<usize> {
        let notes: Vec<(usize, &str)> = self
            .graph
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, nd)| vis[*i] && nd.kind == NodeKind::Note)
            .filter_map(|(i, nd)| nd.path.as_deref().map(|p| (i, p)))
            .collect();
        let paths: Vec<String> = notes.iter().map(|(_, p)| (*p).to_string()).collect();
        crate::palette::results(query, &paths, &[])
            .into_iter()
            .filter_map(|it| match it {
                crate::palette::Item::Note { rel } => {
                    notes.iter().find(|(_, p)| *p == rel).map(|(i, _)| *i)
                }
                _ => None,
            })
            .collect()
    }
}

/// The view filters: they hide nodes, they do not rebuild the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filters {
    pub only_connected: bool,
    /// Show only notes under this top level folder.
    pub folder: Option<String>,
}

impl Default for Filters {
    fn default() -> Self {
        Filters {
            only_connected: true,
            folder: None,
        }
    }
}

/// Where the layout of this dex is cached: next to the search index (same
/// per dex hash), `index-<hash>.sqlite` becoming `graph-<hash>.json`.
pub fn cache_path_for(index_file: &Path) -> PathBuf {
    let name = index_file
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.replacen("index-", "graph-", 1))
        .unwrap_or_else(|| "graph".into());
    index_file.with_file_name(format!("{name}.json"))
}

pub fn load_cache(path: &Path) -> Option<LayoutCache> {
    LayoutCache::from_json(&std::fs::read_to_string(path).ok()?)
}

/// Saves `fresh` over what the file holds: positions of nodes that are not in
/// the current graph (a toggled off folder layer) are kept. Atomic.
pub fn save_cache(path: &Path, fresh: &LayoutCache) -> io::Result<()> {
    let mut merged = load_cache(path).unwrap_or_default();
    merged.positions.extend(fresh.positions.clone());
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, merged.to_json())?;
    std::fs::rename(tmp, path)
}

/// Pending link and related proposals, read only. A dex without proposals
/// (no `.glyphdex/graph` folder) is never given one by looking.
pub fn load_proposed(root: &Path) -> Vec<(String, String)> {
    if !root.join(".glyphdex").join("graph").is_dir() {
        return Vec::new();
    }
    let Ok(store) = ProposalStore::open(root) else {
        return Vec::new();
    };
    store
        .list(&Filter {
            status: Some(ProposalStatus::Pending),
            ..Filter::default()
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|p| matches!(p.kind, Kind::Link | Kind::Related))
        .map(|p| (p.source, p.target))
        .collect()
}

/// Everything the page needs, built off the main thread.
pub fn build_page(
    vault: &Vault,
    opts: &BuildOptions,
    cache_file: Option<&Path>,
) -> io::Result<PageData> {
    let graph = build_graph(vault, opts)?;
    let cache = cache_file.and_then(load_cache);
    let proposed = load_proposed(vault.root());
    let data = PageData::from_graph(graph, cache.as_ref(), &proposed);
    if !data.from_cache
        && let Some(p) = cache_file
        && let Err(e) = save_cache(p, &data.cache())
    {
        eprintln!("glyphdex: graph layout not cached: {e}");
    }
    Ok(data)
}

/// The graph of note content for the local panel and the lists: links,
/// embeds, tags and ghosts, without folder edges.
pub fn content_graph(vault: &Vault) -> io::Result<Graph> {
    build_graph(
        vault,
        &BuildOptions {
            include_folders: false,
            ..BuildOptions::default()
        },
    )
}

/// The neighbourhood of note `rel` (up to `depth` hops) as a small laid out
/// page whose node 0 is the note. `None` when the note is not in `g`.
pub fn local_page(g: &Graph, rel: &str, depth: usize) -> Option<PageData> {
    let center = g.find_by_path(rel)?;
    let sub = glyphdex_graph::lists::local_graph(g, center, depth);
    let map: std::collections::HashMap<_, _> = sub
        .nodes
        .iter()
        .enumerate()
        .map(|(new, old)| (*old, glyphdex_graph::model::NodeId(new as u32)))
        .collect();
    let nodes = sub
        .nodes
        .iter()
        .map(|old| {
            let mut n = g.node(*old).clone();
            n.id = map[old];
            n
        })
        .collect();
    let edges = sub
        .edges
        .iter()
        .map(|&i| {
            let mut e = g.edges[i].clone();
            e.source = map[&e.source];
            e.target = map[&e.target];
            e
        })
        .collect();
    Some(PageData::from_graph(Graph::new(nodes, edges), None, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphdex_graph::model::{Edge, Node, NodeId};

    #[test]
    fn the_local_page_is_the_neighbourhood_with_the_note_first() {
        let g = sample();
        let one = local_page(&g, "Arch/Sub/b.md", 1).unwrap();
        // b links to a and to the ghost; the folder hub reaches b too.
        let labels: Vec<&str> = one.graph.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels[0], "b");
        assert!(labels.contains(&"a") && labels.contains(&"missing") && labels.contains(&"Arch"));
        assert!(!labels.contains(&"c"));
        let a1 = local_page(&g, "Arch/Sub/a.md", 1).unwrap();
        let a2 = local_page(&g, "Arch/Sub/a.md", 2).unwrap();
        assert_eq!(
            (a1.graph.nodes.len(), a2.graph.nodes.len()),
            (3, 4),
            "depth 2 adds the ghost"
        );
        assert_eq!(one.positions().len(), one.graph.nodes.len());
        assert!(local_page(&g, "nope.md", 1).is_none());
    }

    fn note(i: u32, folder: &str, label: &str) -> Node {
        Node {
            id: NodeId(i),
            kind: NodeKind::Note,
            label: label.into(),
            path: Some(if folder.is_empty() {
                format!("{label}.md")
            } else {
                format!("{folder}/{label}.md")
            }),
            folder: folder.into(),
        }
    }

    /// a, b in "Arch/Sub", c in "Meet", d at the root (orphan), a ghost, a tag,
    /// and the folder nodes "Arch" and "Meet".
    fn sample() -> Graph {
        let mut nodes = vec![
            note(0, "Arch/Sub", "a"),
            note(1, "Arch/Sub", "b"),
            note(2, "Meet", "c"),
            note(3, "", "d"),
        ];
        let mk = |i: u32, kind: NodeKind, label: &str, path: Option<&str>| Node {
            id: NodeId(i),
            kind,
            label: label.into(),
            path: path.map(Into::into),
            folder: String::new(),
        };
        nodes.push(mk(4, NodeKind::Ghost, "missing", None));
        nodes.push(mk(5, NodeKind::Tag, "t", None));
        nodes.push(mk(6, NodeKind::Folder, "Arch", Some("Arch")));
        nodes.push(mk(7, NodeKind::Folder, "Meet", Some("Meet")));
        let e = |s, t, k| Edge::explicit(NodeId(s), NodeId(t), k);
        let edges = vec![
            e(0, 1, EdgeKind::Link),
            e(1, 4, EdgeKind::Link),
            e(2, 5, EdgeKind::Tag),
            e(6, 0, EdgeKind::Folder),
            e(6, 1, EdgeKind::Folder),
            e(7, 2, EdgeKind::Folder),
        ];
        Graph::new(nodes, edges)
    }

    #[test]
    fn link_degree_ignores_folder_and_tag_edges() {
        let d = PageData::from_graph(sample(), None, &[]);
        assert_eq!(d.link_degree[0], 1);
        assert_eq!(d.link_degree[1], 2, "a and the ghost");
        assert_eq!(d.link_degree[2], 0, "only a tag edge");
        assert_eq!(d.link_degree[6], 0, "a folder hub has no link degree");
        assert_eq!(d.backlinks[1], 1);
        assert_eq!(d.backlinks[4], 1);
        assert_eq!(d.folders, vec!["Arch", "Meet"]);
        assert_eq!(d.top_folder[0], "Arch");
        assert_eq!(d.top_folder[6], "Arch");
        assert_eq!(d.first_tag[2], Some(5));
    }

    #[test]
    fn filters_change_the_visible_nodes_and_edges() {
        let d = PageData::from_graph(sample(), None, &[]);
        let all = Filters {
            only_connected: false,
            folder: None,
        };
        let v = d.visible_nodes(&all);
        assert!(v.iter().all(|&b| b));
        assert_eq!(d.visible_edges(&v).len(), 6);

        // Only connected hides the orphan d (no edge at all).
        let v = d.visible_nodes(&Filters::default());
        assert!(!v[3] && v[0] && v[1]);
        assert_eq!(d.visible_edges(&v).len(), 6);

        // One folder: its notes, its hub, and what they reach.
        let f = Filters {
            only_connected: true,
            folder: Some("Arch".into()),
        };
        let v = d.visible_nodes(&f);
        assert_eq!(
            v,
            vec![true, true, false, false, true, false, true, false],
            "a, b, ghost (reached by b) and the Arch hub; not the tag of c"
        );
        let edges = d.visible_edges(&v);
        assert_eq!(edges, vec![0, 1, 3, 4]);
    }

    #[test]
    fn a_graph_built_without_folders_has_fewer_edges() {
        // The same notes, built with and without folder nodes: the toggle is a
        // rebuild, so the edge sets differ by exactly the folder edges.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Arch")).unwrap();
        std::fs::write(dir.path().join("Arch/a.md"), "see [[b]] #t\n").unwrap();
        std::fs::write(dir.path().join("Arch/b.md"), "x\n").unwrap();
        std::fs::write(dir.path().join("c.md"), "x\n").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let with = build_page(&v, &BuildOptions::default(), None).unwrap();
        let without = build_page(
            &v,
            &BuildOptions {
                include_folders: false,
                ..BuildOptions::default()
            },
            None,
        )
        .unwrap();
        let folder_edges = |d: &PageData| {
            d.graph
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Folder)
                .count()
        };
        assert!(folder_edges(&with) > 0);
        assert_eq!(folder_edges(&without), 0);
        assert!(with.graph.edges.len() > without.graph.edges.len());
    }

    #[test]
    fn a_complete_cache_skips_the_simulation_and_keeps_positions() {
        let g = sample();
        let first = PageData::from_graph(g.clone(), None, &[]);
        assert!(!first.from_cache);
        let cache = first.cache();
        let second = PageData::from_graph(g, Some(&cache), &[]);
        assert!(second.from_cache);
        assert_eq!(second.positions(), first.positions());

        // A new node is not in the cache: simulated again.
        let mut g2 = sample();
        g2.nodes.push(note(8, "Meet", "new"));
        g2.reindex();
        assert!(!PageData::from_graph(g2, Some(&cache), &[]).from_cache);
    }

    #[test]
    fn the_cache_file_sits_next_to_the_index_and_merges() {
        let p = cache_path_for(Path::new("/x/Caches/glyphdex/index-00ab.sqlite"));
        assert_eq!(p, Path::new("/x/Caches/glyphdex/graph-00ab.json"));
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("graph-1.json");
        let mut a = LayoutCache::default();
        a.positions.insert("keep.md".into(), (1.0, 2.0));
        a.positions.insert("both.md".into(), (3.0, 4.0));
        save_cache(&f, &a).unwrap();
        let mut b = LayoutCache::default();
        b.positions.insert("both.md".into(), (9.0, 9.0));
        save_cache(&f, &b).unwrap();
        let back = load_cache(&f).unwrap();
        assert_eq!(back.positions["keep.md"], (1.0, 2.0));
        assert_eq!(back.positions["both.md"], (9.0, 9.0));
    }

    #[test]
    fn proposals_are_read_only_and_a_dex_without_any_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_proposed(dir.path()).is_empty());
        assert!(
            !dir.path().join(".glyphdex").exists(),
            "looking creates nothing"
        );
    }

    #[test]
    fn search_finds_visible_notes_by_title() {
        let d = PageData::from_graph(sample(), None, &[]);
        let v = d.visible_nodes(&Filters::default());
        assert_eq!(d.search("c", &v).first(), Some(&2));
        assert!(d.search("zzzz", &v).is_empty());
    }

    /// The scratch copy of the real dex, when present.
    fn copy_dir() -> Option<PathBuf> {
        let p = Path::new(&std::env::var_os("KIROCREW_SCRATCH")?).join("dex-copy");
        p.is_dir().then_some(p)
    }

    fn snapshot(dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, u64>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                snapshot(&p, out);
            } else {
                let mut h: u64 = 0xcbf29ce484222325;
                for b in std::fs::read(&p).unwrap() {
                    h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
                }
                out.insert(p, h);
            }
        }
    }

    /// Builds the page on the dex copy twice (the second from the cache), draws
    /// a frame list, and checks the copy is byte identical afterwards. Prints
    /// the timings (meaningful in release: `cargo test --release ... --nocapture`).
    #[test]
    fn the_dex_copy_page_is_cached_cheap_to_draw_and_read_only() {
        let Some(dir) = copy_dir() else {
            eprintln!("skipped: KIROCREW_SCRATCH/dex-copy not found");
            return;
        };
        let mut before = std::collections::BTreeMap::new();
        snapshot(&dir, &mut before);
        let vault = Vault::open(&dir).unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        let cache = cache_dir.path().join("graph-x.json");

        let t = std::time::Instant::now();
        let first = build_page(&vault, &BuildOptions::default(), Some(&cache)).unwrap();
        let first_ms = t.elapsed().as_millis();
        assert!(!first.from_cache && cache.is_file());
        let t = std::time::Instant::now();
        let second = build_page(&vault, &BuildOptions::default(), Some(&cache)).unwrap();
        let second_ms = t.elapsed().as_millis();
        assert!(second.from_cache, "an unchanged node set reuses the layout");
        assert_eq!(second.positions(), first.positions());
        assert!(first.graph.nodes.len() > 600);

        // One frame's draw list at three zooms, and a pan sweep.
        let f = Filters::default();
        let vis = first.visible_nodes(&f);
        let edges = first.visible_edges(&vis);
        let vp = super::super::geometry::Viewport {
            w: 1200.0,
            h: 800.0,
        };
        let fit = super::super::geometry::fit_camera(first.positions(), &vis, vp);
        let mut worst = 0u128;
        let mut total = 0u128;
        let frames = 200;
        for k in 0..frames {
            let mut cam = fit;
            cam.zoom *= [1.0, 2.5, 6.0][k % 3];
            cam.x += k as f64 * 3.0;
            let t = std::time::Instant::now();
            let sc = super::super::scene::build_scene(&super::super::scene::SceneInput {
                data: &first,
                visible: &vis,
                edges: &edges,
                cam,
                viewport: vp,
                hovered: Some(k % first.graph.nodes.len()),
                selected: None,
            });
            let us = t.elapsed().as_micros();
            worst = worst.max(us);
            total += us;
            assert!(sc.nodes.len() <= first.graph.nodes.len());
        }
        eprintln!(
            "dex copy: {} nodes, {} edges; first build {first_ms} ms, cached build {second_ms} ms; \
             draw list per frame avg {} us, worst {worst} us over {frames} frames",
            first.graph.nodes.len(),
            edges.len(),
            total / frames as u128
        );

        let note = first
            .graph
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Note)
            .and_then(|n| n.path.clone())
            .unwrap();
        let content = content_graph(&vault).unwrap();
        assert!(local_page(&content, &note, 2).is_some());

        let mut after = std::collections::BTreeMap::new();
        snapshot(&dir, &mut after);
        assert_eq!(before, after, "the dex copy must stay byte identical");
    }
}
