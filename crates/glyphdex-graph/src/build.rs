//! Builds the explicit graph of a vault: wikilinks, embeds, tags, folders
//! and unresolved targets as ghosts. Resolution reuses
//! `glyphdex_core::links::resolve_link`; links inside code are already
//! excluded by the note parser.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;

use glyphdex_core::{Vault, links::resolve_link, note::Note, vault::NoteFile};

use crate::model::{Edge, EdgeKind, Graph, Node, NodeId, NodeKind};

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub include_folders: bool,
    pub include_tags: bool,
    pub include_ghosts: bool,
    /// Drop ghosts that are empty, purely numeric or look like a file
    /// (`[[1]]`, `[[Pasted image.png]]`).
    pub hide_noise_ghosts: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            include_folders: true,
            include_tags: true,
            include_ghosts: true,
            hide_noise_ghosts: true,
        }
    }
}

pub fn build_graph(vault: &Vault, opts: &BuildOptions) -> io::Result<Graph> {
    let files = vault.scan()?;
    let mut notes = Vec::with_capacity(files.len());
    for f in &files {
        notes.push(Note::parse(&vault.read(&f.rel)?));
    }
    Ok(build_from_notes(&files, &notes, opts))
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(p, _)| p)
}

const FILE_EXTS: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "svg",
    "webp",
    "bmp",
    "pdf",
    "mp3",
    "mp4",
    "mov",
    "wav",
    "webm",
    "excalidraw",
    "canvas",
    "base",
];

/// True for ghost targets that are noise: empty, purely numeric, or a
/// media or attachment file name.
fn is_noise(target: &str) -> bool {
    let t = target.trim();
    t.is_empty()
        || t.chars().all(|c| c.is_ascii_digit())
        || t.rsplit_once('.')
            .is_some_and(|(_, e)| FILE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

enum To {
    Note(usize),
    Ghost(String),
}

/// Pure part of [`build_graph`]: `files` sorted by path, `notes` parallel.
pub fn build_from_notes(files: &[NoteFile], notes: &[Note], opts: &BuildOptions) -> Graph {
    // Pass 1: resolve everything into keyed sets so ids can be assigned in
    // sorted order (stable across runs).
    let mut resolve_cache: HashMap<String, Option<usize>> = HashMap::new();
    let mut links: Vec<(usize, EdgeKind, To)> = Vec::new();
    let mut seen: HashSet<(usize, bool, String)> = HashSet::new();
    let mut ghosts: BTreeMap<String, String> = BTreeMap::new(); // lowercase key -> label
    let mut tags: BTreeSet<String> = BTreeSet::new();
    let mut note_tags: Vec<(usize, String)> = Vec::new();

    for (i, note) in notes.iter().enumerate() {
        for l in &note.links {
            let target = l.target.trim();
            if target.is_empty() {
                continue; // `[[#heading]]`, a link to the same note
            }
            let kind = if l.embed {
                EdgeKind::Embed
            } else {
                EdgeKind::Link
            };
            let hit = *resolve_cache
                .entry(target.to_string())
                .or_insert_with(|| resolve_link(files, target));
            match hit {
                Some(j) if j == i => {}
                Some(j) => {
                    if seen.insert((i, l.embed, format!("n{j}"))) {
                        links.push((i, kind, To::Note(j)));
                    }
                }
                None => {
                    if l.embed
                        || !opts.include_ghosts
                        || (opts.hide_noise_ghosts && is_noise(target))
                    {
                        continue;
                    }
                    let key = target.to_lowercase();
                    if seen.insert((i, l.embed, format!("g{key}"))) {
                        ghosts
                            .entry(key.clone())
                            .or_insert_with(|| target.to_string());
                        links.push((i, kind, To::Ghost(key)));
                    }
                }
            }
        }
        if opts.include_tags {
            let mut mine = BTreeSet::new();
            for t in &note.tags {
                if !t.name.is_empty() && mine.insert(t.name.clone()) {
                    tags.insert(t.name.clone());
                    note_tags.push((i, t.name.clone()));
                }
            }
        }
    }

    let mut folders: BTreeSet<String> = BTreeSet::new();
    if opts.include_folders {
        for f in files {
            let mut p = parent(&f.rel);
            while !p.is_empty() {
                if !folders.insert(p.to_string()) {
                    break;
                }
                p = parent(p);
            }
        }
    }

    // Pass 2: ids. Notes (by path), folders, tags, ghosts.
    let mut nodes: Vec<Node> = Vec::new();
    let mut push = |kind, label: String, path: Option<String>, folder: String| {
        let id = NodeId(nodes.len() as u32);
        nodes.push(Node {
            id,
            kind,
            label,
            path,
            folder,
        });
        id
    };
    let note_ids: Vec<NodeId> = files
        .iter()
        .map(|f| {
            push(
                NodeKind::Note,
                stem(&f.rel).to_string(),
                Some(f.rel.clone()),
                parent(&f.rel).to_string(),
            )
        })
        .collect();
    let folder_ids: BTreeMap<&str, NodeId> = folders
        .iter()
        .map(|f| {
            let label = f.rsplit('/').next().unwrap_or(f).to_string();
            (
                f.as_str(),
                push(
                    NodeKind::Folder,
                    label,
                    Some(f.clone()),
                    parent(f).to_string(),
                ),
            )
        })
        .collect();
    let tag_ids: HashMap<&str, NodeId> = tags
        .iter()
        .map(|t| {
            (
                t.as_str(),
                push(NodeKind::Tag, format!("#{t}"), None, String::new()),
            )
        })
        .collect();
    let ghost_ids: HashMap<&str, NodeId> = ghosts
        .iter()
        .map(|(k, label)| {
            (
                k.as_str(),
                push(NodeKind::Ghost, label.clone(), None, String::new()),
            )
        })
        .collect();

    let mut edges = Vec::new();
    for (i, kind, to) in &links {
        let target = match to {
            To::Note(j) => note_ids[*j],
            To::Ghost(k) => ghost_ids[k.as_str()],
        };
        edges.push(Edge::explicit(note_ids[*i], target, *kind));
    }
    for (i, t) in &note_tags {
        edges.push(Edge::explicit(
            note_ids[*i],
            tag_ids[t.as_str()],
            EdgeKind::Tag,
        ));
    }
    for (i, f) in files.iter().enumerate() {
        if let Some(&fid) = folder_ids.get(parent(&f.rel)) {
            edges.push(Edge::explicit(note_ids[i], fid, EdgeKind::Folder));
        }
    }
    for (f, &fid) in &folder_ids {
        if let Some(&pid) = folder_ids.get(parent(f)) {
            edges.push(Edge::explicit(fid, pid, EdgeKind::Folder));
        }
    }
    Graph::new(nodes, edges)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn dex(files: &[(&str, &str)]) -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        for (rel, body) in files {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let v = Vault::open(dir.path()).unwrap();
        (dir, v)
    }

    fn find(g: &Graph, label: &str) -> NodeId {
        g.nodes.iter().find(|n| n.label == label).unwrap().id
    }

    fn has(g: &Graph, a: &str, b: &str, k: EdgeKind) -> bool {
        let (a, b) = (find(g, a), find(g, b));
        g.edges
            .iter()
            .any(|e| e.source == a && e.target == b && e.kind == k)
    }

    #[test]
    fn builds_links_ghosts_tags_embeds_and_folders() {
        let (_d, v) = dex(&[
            (
                "a.md",
                "---\ntags: [fm]\n---\nSee [[B]] and [[b#Head|alias]] and [[Nowhere]] #topic\n\
                 ![[C]] ![[pic.png]] [[1]] [[Pasted image 1.png]]\n\n\
                 ```\n[[InCode]]\n```\n[[#same]]\n",
            ),
            ("sub/B.md", "back to [[a]] and [[a]]\n"),
            ("sub/deep/C.md", "#topic\n"),
            ("dr.excalidraw.md", "[[Ghosty]]"),
            (".hidden/h.md", "[[a]]"),
        ]);
        let g = build_graph(&v, &BuildOptions::default()).unwrap();
        assert!(has(&g, "a", "B", EdgeKind::Link));
        let a = find(&g, "a");
        let links_from_a = g
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Link && e.source == a)
            .count();
        assert_eq!(links_from_a, 2, "B once (deduped) and Nowhere");
        assert_eq!(
            g.edges
                .iter()
                .filter(|e| e.source == find(&g, "B") && e.kind == EdgeKind::Link)
                .count(),
            1
        );
        assert!(has(&g, "a", "C", EdgeKind::Embed));
        assert!(has(&g, "a", "Nowhere", EdgeKind::Link));
        assert_eq!(g.node(find(&g, "Nowhere")).kind, NodeKind::Ghost);
        for absent in [
            "InCode",
            "1",
            "pic.png",
            "Pasted image 1.png",
            "Ghosty",
            "h",
        ] {
            assert!(g.nodes.iter().all(|n| n.label != absent), "{absent}");
        }
        assert!(has(&g, "a", "#topic", EdgeKind::Tag));
        assert!(has(&g, "a", "#fm", EdgeKind::Tag));
        assert!(has(&g, "C", "#topic", EdgeKind::Tag));
        assert!(has(&g, "B", "sub", EdgeKind::Folder));
        assert!(has(&g, "deep", "sub", EdgeKind::Folder));
        assert!(has(&g, "C", "deep", EdgeKind::Folder));
        assert_eq!(
            g.nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Folder)
                .count(),
            2
        );
        assert!(
            !g.edges
                .iter()
                .any(|e| e.kind == EdgeKind::Folder && e.source == a)
        );
        for (i, n) in g.nodes.iter().enumerate() {
            assert_eq!(n.id.index(), i);
        }
        let g2 = build_graph(&v, &BuildOptions::default()).unwrap();
        assert_eq!(g.nodes, g2.nodes);
        assert_eq!(g.edges, g2.edges);
    }

    #[test]
    fn duplicate_titles_resolve_to_shallowest() {
        let (_d, v) = dex(&[
            ("z.md", "[[dup]]"),
            ("sub/deep/dup.md", "x"),
            ("other/dup.md", "y"),
        ]);
        let g = build_graph(&v, &BuildOptions::default()).unwrap();
        let z = find(&g, "z");
        let e = g
            .edges
            .iter()
            .find(|e| e.source == z && e.kind == EdgeKind::Link)
            .unwrap();
        assert_eq!(g.node(e.target).path.as_deref(), Some("other/dup.md"));
    }

    #[test]
    fn alias_and_heading_resolve_by_target() {
        let (_d, v) = dex(&[("a.md", "[[Big Note#Part|small]]"), ("Big Note.md", "x")]);
        let g = build_graph(&v, &BuildOptions::default()).unwrap();
        assert!(has(&g, "a", "Big Note", EdgeKind::Link));
    }

    #[test]
    fn options_switch_layers_off_and_noise_on() {
        let (_d, v) = dex(&[("d/a.md", "[[Gone]] [[7]] #t"), ("d/b.md", "x")]);
        let g = build_graph(
            &v,
            &BuildOptions {
                include_folders: false,
                include_tags: false,
                include_ghosts: false,
                hide_noise_ghosts: true,
            },
        )
        .unwrap();
        assert_eq!(g.nodes.len(), 2);
        assert!(g.edges.is_empty());
        let g = build_graph(
            &v,
            &BuildOptions {
                hide_noise_ghosts: false,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        assert!(g.nodes.iter().any(|n| n.label == "7"));
        assert!(g.nodes.iter().any(|n| n.label == "Gone"));
    }
}
