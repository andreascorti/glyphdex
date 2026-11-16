use glyphdex_draw::{label, scene::Scene, vault};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = vault::find_drawings(std::path::Path::new(&a[1]))
        .into_iter()
        .find(|p| p.to_string_lossy().contains(&a[2]))
        .unwrap();
    let sc = Scene::new(vault::load(&f).unwrap());
    let ar = sc.get(&a[3]).unwrap();
    println!(
        "arrow x{} y{} pts{:?} rnd{:?} bound{:?} del{}",
        ar.x, ar.y, ar.points, ar.roundness, ar.bound_elements, ar.is_deleted
    );
    for t in sc
        .drawing
        .elements
        .iter()
        .filter(|e| e.container_id.as_deref() == Some(&a[3]))
    {
        println!(
            "text {} x{} y{} w{} h{} del{} {:?} mid{:?}",
            t.id,
            t.x,
            t.y,
            t.width,
            t.height,
            t.is_deleted,
            t.text,
            label::arrow_midpoint(ar)
        );
    }
}
