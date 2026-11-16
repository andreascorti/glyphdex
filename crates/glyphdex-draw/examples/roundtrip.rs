//! Serialize every drawing, reload, compare element lists (numbers by value).
//!
//! cargo run -p glyphdex-draw --example roundtrip -- <notes-dir>
use std::path::Path;

use glyphdex_draw::{schema, vault};
use serde_json::Value;

fn main() {
    let root = std::env::args().nth(1).expect("vault dir");
    let (mut ok, mut bad) = (0, 0);
    for f in vault::find_drawings(Path::new(&root)) {
        let text = std::fs::read_to_string(&f).unwrap();
        let src = if f.extension().is_some_and(|e| e == "md") {
            vault::json_from_markdown(&text).unwrap()
        } else {
            text
        };
        let orig: Value = serde_json::from_str(&src).unwrap();
        let d = schema::parse(&src).unwrap();
        let back = schema::to_json(&d).unwrap();
        let reloaded: Value = serde_json::from_str(&back).unwrap();
        let (a, b) = (&orig["elements"], &reloaded["elements"]);
        match schema::first_diff(a, b, "elements") {
            None => ok += 1,
            Some(d) => {
                bad += 1;
                println!("DIFF {}: {d}", f.file_name().unwrap().to_string_lossy());
            }
        }
    }
    println!("round trip: {ok} identical, {bad} differ");
}
