//! Move test: pick a real diagram, move the best-connected box, re-route, and
//! render before/after to SVG (and PNG via rsvg-convert when available).
//!
//! cargo run -p glyphdex-draw --example move_test -- <notes-dir> <file-substring> <out-dir> [dx dy]
use std::{path::Path, process::Command};

use glyphdex_draw::{binding, oracle, scene::Scene, svg, vault};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (root, pat, out) = (&a[1], &a[2], Path::new(&a[3]));
    let dx: f64 = a.get(4).map_or(120.0, |v| v.parse().unwrap());
    let dy: f64 = a.get(5).map_or(60.0, |v| v.parse().unwrap());
    std::fs::create_dir_all(out).unwrap();
    let f = vault::find_drawings(Path::new(root))
        .into_iter()
        .find(|p| p.to_string_lossy().contains(pat.as_str()))
        .expect("no matching drawing");
    let mut scene = Scene::new(vault::load(&f).unwrap());

    // Best box: most bound arrows, all of whose ends pass the oracle.
    let results = oracle::check_scene(&scene);
    let ok = |id: &str| {
        results
            .iter()
            .filter(|r| r.arrow_id == id)
            .all(|r| r.err <= 1.0)
    };
    let mut best: Option<(String, usize)> = None;
    for s in scene.live().filter(|e| e.is_bindable()) {
        let arrows: Vec<_> = scene
            .live()
            .filter(|e| {
                e.is_arrow()
                    && [&e.start_binding, &e.end_binding]
                        .into_iter()
                        .flatten()
                        .any(|b| b.element_id == s.id)
            })
            .collect();
        if arrows.iter().all(|e| ok(&e.id)) && best.as_ref().is_none_or(|(_, n)| arrows.len() > *n)
        {
            best = Some((s.id.clone(), arrows.len()));
        }
    }
    let (id, n) = best.expect("no suitable box");
    println!(
        "file {}\nmoving {id} ({n} bound arrows) by ({dx}, {dy})",
        f.display()
    );

    let stem = pat.replace(' ', "_");
    let write = |name: &str, sc: &Scene| {
        let svg_path = out.join(format!("{stem}-{name}.svg"));
        std::fs::write(&svg_path, svg::render(sc)).unwrap();
        let png = svg_path.with_extension("png");
        let st = Command::new("rsvg-convert")
            .args(["-w", "1600", "-o"])
            .arg(&png)
            .arg(&svg_path)
            .status();
        println!(
            "{} {}",
            png.display(),
            if st.is_ok_and(|s| s.success()) {
                ""
            } else {
                "(png failed)"
            }
        );
    };
    write("0-original", &scene);
    // Re-route with NO movement: bound ends must stay put (oracle-clean arrows).
    let before = scene.clone();
    binding::reroute_bound_to(&mut scene, &id);
    let drift = before
        .live()
        .filter(|e| e.is_arrow())
        .map(|e| {
            let (p, q) = (
                binding::global_points(e),
                binding::global_points(scene.get(&e.id).unwrap()),
            );
            p.iter()
                .zip(&q)
                .map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
                .fold(0.0, f64::max)
        })
        .fold(0.0, f64::max);
    println!("max endpoint drift of an unmoved re-route: {drift:.3} px");
    binding::move_element(&mut scene, &id, dx, dy);
    write("1-moved", &scene);
    let s = scene.get(&id).unwrap().clone();
    binding::resize_element(&mut scene, &id, s.width * 1.5, s.height * 1.5);
    write("2-resized", &scene);
}
