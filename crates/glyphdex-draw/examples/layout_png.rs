//! Lay out an intent JSON file and render it to SVG and PNG.
//!
//! cargo run -p glyphdex-draw --example layout_png -- <intent.json> <out-prefix>
use glyphdex_draw::{
    layout::{Intent, layout},
    scene::Scene,
    schema, svg,
};
use resvg::{tiny_skia, usvg};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let intent: Intent = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let scene = layout(&intent).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(format!("{}.excalidraw", a[2]), scene.to_string()).unwrap();
    let svg_text = svg::render(&Scene::new(schema::parse(&scene.to_string()).unwrap()));
    std::fs::write(format!("{}.svg", a[2]), &svg_text).unwrap();
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(&svg_text, &opt).expect("svg parse");
    let size = tree.size();
    let scale = (1600.0 / size.width()).min(1.5);
    let mut pm = tiny_skia::Pixmap::new(
        (size.width() * scale) as u32,
        (size.height() * scale) as u32,
    )
    .unwrap();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pm.as_mut(),
    );
    pm.save_png(format!("{}.png", a[2])).unwrap();
    println!("wrote {}.png", a[2]);
}
