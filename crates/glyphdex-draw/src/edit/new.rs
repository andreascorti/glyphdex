//! Builders for new elements with the fields Excalidraw expects, plus id
//! generation and the default text measurer.

use serde_json::json;

use crate::schema::{Element, Extra};

/// Measures `(width, height)` of text at a font size. The host should supply a
/// real font measurer (backed by its text shaper, so it can carry state); see
/// [`estimate_text_size`].
pub type MeasureFn = dyn Fn(&str, f64) -> (f64, f64);

/// A shareable [`MeasureFn`], as stored by the editor.
pub type TextMeasure = std::sync::Arc<dyn Fn(&str, f64) -> (f64, f64) + Send + Sync>;

/// Excalidraw v0.17.6 line height multiplier.
pub const LINE_HEIGHT: f64 = 1.25;

/// shortcut: width is 0.6 em per character, no real font metrics. Upgrade by
/// passing a measurer backed by the host's text shaper.
pub fn estimate_text_size(text: &str, font_size: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.split('\n').collect();
    let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    (
        cols as f64 * font_size * 0.6,
        lines.len() as f64 * font_size * LINE_HEIGHT,
    )
}

/// Deterministic xorshift id source: 21 chars from the nanoid alphabet.
#[derive(Debug, Clone)]
pub struct IdGen(u64);

impl IdGen {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn next_id(&mut self) -> String {
        const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-";
        (0..21)
            .map(|_| A[(self.next_u64() % 64) as usize] as char)
            .collect()
    }

    pub fn next_seed(&mut self) -> u32 {
        (self.next_u64() >> 33) as u32
    }
}

fn base(id: String, kind: &str, x: f64, y: f64, w: f64, h: f64, seed: u32) -> Element {
    let mut extra = Extra::new();
    for (k, v) in [
        ("roughness", json!(1)),
        ("seed", json!(seed)),
        ("version", json!(1)),
        ("versionNonce", json!(seed.wrapping_mul(2_654_435_761u32))),
        ("updated", json!(1)),
        ("link", json!(null)),
        ("locked", json!(false)),
    ] {
        extra.insert(k.into(), v);
    }
    Element {
        id,
        kind: kind.into(),
        x,
        y,
        width: w,
        height: h,
        group_ids: Some(vec![]),
        bound_elements: Some(vec![]),
        stroke_color: Some("#1e1e1e".into()),
        background_color: Some("transparent".into()),
        fill_style: Some("solid".into()),
        stroke_width: Some(2.0),
        stroke_style: Some("solid".into()),
        opacity: Some(100.0),
        extra,
        ..Default::default()
    }
}

/// Rectangle, ellipse or diamond.
pub fn new_shape(id: String, seed: u32, kind: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
    let mut e = base(id, kind, x, y, w, h, seed);
    e.roundness = Some(match kind {
        "rectangle" => json!({"type": 3}),
        "diamond" => json!({"type": 2}),
        _ => json!(null),
    });
    e
}

/// `line` or `arrow` from `from` to `to` (global coordinates).
pub fn new_linear(id: String, seed: u32, kind: &str, from: [f64; 2], to: [f64; 2]) -> Element {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let mut e = base(id, kind, from[0], from[1], dx.abs(), dy.abs(), seed);
    e.points = Some(vec![[0.0, 0.0], [dx, dy]]);
    e.roundness = Some(json!({"type": 2}));
    e.start_arrowhead = Some(json!(null));
    e.end_arrowhead = Some(if kind == "arrow" {
        json!("arrow")
    } else {
        json!(null)
    });
    e
}

/// Free text (or a label when `container_id` is set), sized by `measure`.
pub fn new_text(
    id: String,
    seed: u32,
    x: f64,
    y: f64,
    text: &str,
    container_id: Option<String>,
    measure: impl Fn(&str, f64) -> (f64, f64),
) -> Element {
    let fs = 20.0;
    let (w, h) = measure(text, fs);
    let mut e = base(id, "text", x, y, w, h, seed);
    e.text = Some(text.to_string());
    e.font_size = Some(fs);
    e.stroke_width = Some(1.0);
    let label = container_id.is_some();
    e.container_id = container_id;
    e.text_align = Some(if label { "center" } else { "left" }.into());
    e.vertical_align = Some(if label { "middle" } else { "top" }.into());
    e.extra.insert("fontFamily".into(), json!(1));
    e.extra.insert("lineHeight".into(), json!(LINE_HEIGHT));
    e.extra.insert("originalText".into(), json!(text));
    e
}
