//! Render a drawing to SVG and PNG, with and without the arrow-label gap.
//!
//! cargo run -p glyphdex-draw --example render_png -- <notes-dir> <file-substring> <out-dir>
use std::path::Path;

use glyphdex_draw::{scene::Scene, svg, vault};
use resvg::{tiny_skia, usvg};

fn png(svg_text: &str, out: &Path) {
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg_text, &opt).expect("svg parse");
    let size = tree.size();
    let scale = (1800.0 / size.width()).min(2.0);
    let (w, h) = (
        (size.width() * scale) as u32,
        (size.height() * scale) as u32,
    );
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pm.as_mut(),
    );
    pm.save_png(out).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = Path::new(&a[3]);
    std::fs::create_dir_all(out).unwrap();
    let f = vault::find_drawings(Path::new(&a[1]))
        .into_iter()
        .find(|p| p.to_string_lossy().contains(a[2].as_str()))
        .expect("no matching drawing");
    let scene = Scene::new(vault::load(&f).unwrap());
    for (name, gap) in [("before", false), ("after", true)] {
        let s = svg::render_with(&scene, gap);
        std::fs::write(out.join(format!("{name}.svg")), &s).unwrap();
        png(&s, &out.join(format!("{name}.png")));
        println!("wrote {}/{name}.png", out.display());
    }
}
