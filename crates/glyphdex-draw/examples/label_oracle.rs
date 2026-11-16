//! Arrow-label oracle: recompute every stored arrow label position.
//!
//! cargo run -p glyphdex-draw --example label_oracle -- <notes-dir>
use std::{collections::BTreeMap, path::Path};

use glyphdex_draw::{label, scene::Scene, vault};

fn main() {
    let root = std::env::args().nth(1).expect("vault dir");
    for reroute in [false, true] {
        let (mut total, mut pass) = (0, 0);
        let mut by_tag: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut fails = Vec::new();
        for f in vault::find_drawings(Path::new(&root)) {
            let sc = Scene::new(vault::load(&f).unwrap());
            for r in label::check_scene(&sc, reroute) {
                total += 1;
                let ok = r.err <= 1.0;
                pass += usize::from(ok);
                for t in &r.tags {
                    let e = by_tag.entry(t.clone()).or_default();
                    e.0 += 1;
                    e.1 += usize::from(ok);
                }
                if !ok {
                    fails.push((f.file_name().unwrap().to_string_lossy().into_owned(), r));
                }
            }
        }
        println!(
            "\n== reroute={reroute}: {pass}/{total} within 1px ({:.2}%)",
            100.0 * pass as f64 / total.max(1) as f64
        );
        for (t, (n, p)) in &by_tag {
            println!("  {t:<16} {n:>4} {p:>4}");
        }
        let b = |lo: f64, hi: f64| {
            fails
                .iter()
                .filter(|(_, r)| r.err > lo && r.err <= hi)
                .count()
        };
        println!(
            "  failure buckets: 1-3px {} | 3-10px {} | 10-50px {} | >50px {}",
            b(1.0, 3.0),
            b(3.0, 10.0),
            b(10.0, 50.0),
            b(50.0, f64::MAX)
        );
        let mut causes: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, r) in &fails {
            *causes.entry(label::primary_cause(r)).or_default() += 1;
        }
        println!("  failures by cause: {causes:#?}");
        fails.sort_by(|a, b| a.1.err.total_cmp(&b.1.err));
        fails.retain(|(_, r)| r.err < 50.0);
        for (f, r) in fails.iter().rev().take(14) {
            println!("  FAIL {:>8.2}px {f} {} {:?}", r.err, r.arrow_id, r.tags);
        }
    }
}
