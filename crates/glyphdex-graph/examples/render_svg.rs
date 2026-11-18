//! Phase 0 spike: render the explicit graph of a dex to SVG and PNG.
//!
//! cargo run --release -p glyphdex-graph --example render_svg -- \
//!   <dex> <out-prefix> [--folders on|off] [--color folder|kind] [--size degree|fixed]

use std::fmt::Write;
use std::time::Instant;

use glyphdex_core::Vault;
use glyphdex_graph::build::{BuildOptions, build_graph};
use glyphdex_graph::layout::{Layout, LayoutOptions};
use glyphdex_graph::lists::orphans;
use glyphdex_graph::metrics::Metrics;
use glyphdex_graph::model::{EdgeKind, NodeKind};

const PALETTE: &[&str] = &[
    "#4e79a7", "#f28e2b", "#e15759", "#76b7b2", "#59a14f", "#edc948", "#b07aa1", "#ff9da7",
    "#9c755f", "#86bc86", "#d37295", "#499894",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dex, prefix) = (&args[0], &args[1]);
    let opt = |name: &str, default: &str| -> String {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| default.to_string())
    };
    let folders = opt("--folders", "on") == "on";
    let color_by_folder = opt("--color", "folder") == "folder";
    let size_by_degree = opt("--size", "degree") == "degree";

    let vault = Vault::open(dex).expect("open dex");
    let g = build_graph(
        &vault,
        &BuildOptions {
            include_folders: folders,
            ..BuildOptions::default()
        },
    )
    .expect("build");
    let m = Metrics::compute(&g);
    let t = Instant::now();
    let mut layout = Layout::new(&g, &LayoutOptions::default());
    let iters = layout.run_until_settled(400, 0.05);
    let ms = t.elapsed().as_millis();
    let notes = g.nodes.iter().filter(|n| n.kind == NodeKind::Note).count();
    println!(
        "folders={folders}: nodes {} edges {} components {} communities {} orphans {}/{notes} layout {iters} iters {ms} ms",
        g.nodes.len(),
        g.edges.len(),
        m.component_count,
        m.community_count,
        orphans(&g).len(),
    );

    let pos = layout.positions();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pos {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let (w, h) = (1600.0f32, 1200.0f32);
    let pad = 40.0;
    let s = ((w - 2.0 * pad) / (x1 - x0).max(1.0)).min((h - 2.0 * pad) / (y1 - y0).max(1.0));
    let tx = |x: f32| pad + (x - x0) * s + (w - 2.0 * pad - (x1 - x0) * s) / 2.0;
    let ty = |y: f32| pad + (y - y0) * s + (h - 2.0 * pad - (y1 - y0) * s) / 2.0;

    let mut top: Vec<String> = Vec::new();
    for n in &g.nodes {
        let t = n.folder.split('/').next().unwrap_or("").to_string();
        if !top.contains(&t) {
            top.push(t);
        }
    }
    top.sort();
    let colour = |i: usize| -> &str {
        let n = &g.nodes[i];
        match n.kind {
            NodeKind::Ghost => "#bbbbbb",
            NodeKind::Tag => "#9467bd",
            NodeKind::Folder if !color_by_folder => "#555555",
            _ if color_by_folder => {
                let key = if n.kind == NodeKind::Folder {
                    n.path
                        .as_deref()
                        .unwrap_or("")
                        .split('/')
                        .next()
                        .unwrap_or("")
                } else {
                    n.folder.split('/').next().unwrap_or("")
                };
                let k = top.iter().position(|t| t == key).unwrap_or(0);
                PALETTE[k % PALETTE.len()]
            }
            _ => "#4e79a7",
        }
    };

    let mut svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'>\
         <rect width='100%' height='100%' fill='#fafafa'/>\n"
    );
    for e in &g.edges {
        let (a, b) = (pos[e.source.index()], pos[e.target.index()]);
        let (stroke, op, wd) = match e.kind {
            EdgeKind::Folder => ("#888", 0.25, 0.6),
            EdgeKind::Tag => ("#9467bd", 0.35, 0.7),
            _ => ("#222", 0.7, 1.1),
        };
        let _ = writeln!(
            svg,
            "<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{stroke}' stroke-opacity='{op}' stroke-width='{wd}'/>",
            tx(a.0),
            ty(a.1),
            tx(b.0),
            ty(b.1)
        );
    }
    for i in 0..g.nodes.len() {
        let r = if size_by_degree {
            (2.5 + 1.6 * (m.degree[i] as f32).sqrt()).min(16.0)
        } else {
            4.0
        };
        let _ = writeln!(
            svg,
            "<circle cx='{:.1}' cy='{:.1}' r='{r:.1}' fill='{}' fill-opacity='0.9' stroke='#fff' stroke-width='0.5'/>",
            tx(pos[i].0),
            ty(pos[i].1),
            colour(i)
        );
    }
    for (id, d) in m.top_hubs(12) {
        let n = g.node(id);
        let p = pos[id.index()];
        let label = n.label.replace('&', "&amp;").replace('<', "&lt;");
        let _ = writeln!(
            svg,
            "<text x='{:.1}' y='{:.1}' font-size='12' font-family='Helvetica, Arial, sans-serif' fill='#111'>{label} ({d})</text>",
            tx(p.0) + 6.0,
            ty(p.1) - 6.0
        );
    }
    svg.push_str("</svg>\n");

    std::fs::write(format!("{prefix}.svg"), &svg).unwrap();
    let mut opts = resvg::usvg::Options::default();
    opts.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(&svg, &opts).expect("svg");
    let mut pix = resvg::tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pix.as_mut(),
    );
    pix.save_png(format!("{prefix}.png")).unwrap();
}
