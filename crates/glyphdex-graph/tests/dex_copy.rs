//! Integration test on the scratch copy of the real dex. Skipped when
//! `KIROCREW_SCRATCH/dex-copy` is absent. The sources must stay byte
//! identical.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glyphdex_core::Vault;
use glyphdex_graph::build::{BuildOptions, build_graph};
use glyphdex_graph::layout::{Layout, LayoutOptions};
use glyphdex_graph::lists::{ghosts, orphans};
use glyphdex_graph::metrics::Metrics;
use glyphdex_graph::model::{EdgeKind, NodeKind};

fn copy_dir() -> Option<PathBuf> {
    let p = Path::new(&std::env::var_os("KIROCREW_SCRATCH")?).join("dex-copy");
    p.is_dir().then_some(p)
}

/// Path to FNV hash of the file content, for every file under `dir`.
fn snapshot(dir: &Path, out: &mut BTreeMap<PathBuf, u64>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            snapshot(&p, out);
        } else {
            let mut h: u64 = 0xcbf29ce484222325;
            for b in std::fs::read(&p).unwrap() {
                h = (h ^ b as u64).wrapping_mul(0x100000001b3);
            }
            out.insert(p, h);
        }
    }
}

#[test]
fn dex_copy_graph_invariants() {
    let Some(dir) = copy_dir() else {
        eprintln!("skipped: KIROCREW_SCRATCH/dex-copy not found");
        return;
    };
    let mut before = BTreeMap::new();
    snapshot(&dir, &mut before);

    let vault = Vault::open(&dir).unwrap();
    let t = Instant::now();
    let g = build_graph(&vault, &BuildOptions::default()).unwrap();
    let build_ms = t.elapsed().as_millis();

    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for e in &g.edges {
        *by_kind.entry(format!("{:?}", e.kind)).or_default() += 1;
    }
    let notes = g.nodes.iter().filter(|n| n.kind == NodeKind::Note).count();
    let m = Metrics::compute(&g);
    let orph = orphans(&g);
    let gh = ghosts(&g);
    let t = Instant::now();
    let mut layout = Layout::new(&g, &LayoutOptions::default());
    let iters = layout.run_until_settled(400, 0.05);
    let layout_ms = t.elapsed().as_millis();
    println!(
        "nodes {} (notes {notes}), edges {} {by_kind:?}, components {}, communities {}, \
         orphans {} ({:.0}% of notes), ghosts {}, build {build_ms} ms, layout {iters} iters {layout_ms} ms",
        g.nodes.len(),
        g.edges.len(),
        m.component_count,
        m.community_count,
        orph.len(),
        100.0 * orph.len() as f64 / notes.max(1) as f64,
        gh.len(),
    );

    // invariants
    for (i, n) in g.nodes.iter().enumerate() {
        assert_eq!(n.id.index(), i, "ids are indexes");
    }
    let mut paths: Vec<_> = g.nodes.iter().filter_map(|n| n.path.as_ref()).collect();
    let total = paths.len();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), total, "paths unique");
    for e in &g.edges {
        assert!(e.source.index() < g.nodes.len() && e.target.index() < g.nodes.len());
    }
    assert!(g.edges.iter().any(|e| e.kind == EdgeKind::Link));
    assert_eq!(notes, vault.scan().unwrap().len());
    assert!(
        layout
            .positions()
            .iter()
            .all(|p| p.0.is_finite() && p.1.is_finite())
    );

    let mut after = BTreeMap::new();
    snapshot(&dir, &mut after);
    assert_eq!(before, after, "the dex copy must stay byte identical");
}
