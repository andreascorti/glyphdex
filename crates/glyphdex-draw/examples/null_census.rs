use glyphdex_draw::vault;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
fn main() {
    let root = std::env::args().nth(1).unwrap();
    let mut m: BTreeMap<(String, String), [usize; 3]> = BTreeMap::new();
    for f in vault::find_drawings(Path::new(&root)) {
        let text = std::fs::read_to_string(&f).unwrap();
        let src = if f.extension().is_some_and(|e| e == "md") {
            vault::json_from_markdown(&text).unwrap()
        } else {
            text
        };
        let v: Value = serde_json::from_str(&src).unwrap();
        for e in v["elements"].as_array().unwrap() {
            let k = e["type"].as_str().unwrap().to_string();
            for key in [
                "frameId",
                "containerId",
                "startBinding",
                "endBinding",
                "boundElements",
                "groupIds",
                "roundness",
                "startArrowhead",
                "endArrowhead",
                "text",
                "points",
            ] {
                let c = m.entry((k.clone(), key.into())).or_default();
                match e.get(key) {
                    None => c[1] += 1,
                    Some(Value::Null) => c[0] += 1,
                    Some(_) => c[2] += 1,
                }
            }
        }
    }
    for ((k, key), c) in m {
        if c[0] > 0 {
            println!(
                "{k:<10} {key:<14} null {} absent {} value {}",
                c[0], c[1], c[2]
            );
        }
    }
}
