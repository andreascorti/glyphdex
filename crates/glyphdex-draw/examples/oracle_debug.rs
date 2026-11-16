use glyphdex_draw::{binding::*, oracle, scene::Scene, vault};
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let root = &a[1];
    let pat = &a[2];
    for f in vault::find_drawings(Path::new(root)) {
        if !f.to_string_lossy().contains(pat.as_str()) {
            continue;
        }
        let sc = Scene::new(vault::load(&f).unwrap());
        for ar in sc.live().filter(|e| e.is_arrow()) {
            let pts = global_points(ar);
            for start in [true, false] {
                let Some(b) = (if start {
                    &ar.start_binding
                } else {
                    &ar.end_binding
                }) else {
                    continue;
                };
                let Some(s) = sc.get(&b.element_id) else {
                    continue;
                };
                let (edge, adj) = if start {
                    (0, 1)
                } else {
                    (pts.len() - 1, pts.len() - 2)
                };
                let got = bound_edge_point(s, b, pts[adj]);
                let err = (got[0] - pts[edge][0]).hypot(got[1] - pts[edge][1]);
                let cause = oracle::check_scene(&sc)
                    .into_iter()
                    .find(|r| r.arrow_id == ar.id && r.start == start)
                    .map(|r| oracle::primary_cause(&r))
                    .unwrap_or("");
                if err > 1.0 && cause.starts_with(a.get(3).map_or("", |s| s.as_str())) {
                    println!(
                        "CAUSE {cause} dist_stored={:.2}",
                        distance_to_shape(s, pts[edge])
                    );
                    println!(
                        "{} start={start} err={err:.1} npts={} stored={:?} got={:?}\n   shape {} {} x={} y={} w={} h={} ang={} | bind focus={:.3} gap={:.2} | adj={:?}  arrow ang={} roundness={:?} elbowed={:?} updated={:?} ver={:?}",
                        ar.id,
                        pts.len(),
                        pts[edge],
                        got,
                        s.kind,
                        s.id,
                        s.x,
                        s.y,
                        s.width,
                        s.height,
                        s.angle,
                        b.focus,
                        b.gap,
                        pts[adj],
                        ar.angle,
                        ar.roundness,
                        ar.elbowed,
                        ar.extra.get("updated"),
                        ar.extra.get("version")
                    );
                }
            }
        }
    }
}
