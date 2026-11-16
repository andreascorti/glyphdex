//! The diagram image step shared by both backends: canvas payload to SVG
//! (glyphdex-draw), SVG to PNG (resvg).

use std::fmt::Write;

use glyphdex_draw::{scene::Scene, schema, svg};
use resvg::{tiny_skia, usvg};
use serde_json::Value as Json;

use crate::ExportError;

/// Longest PNG side in pixels; larger scenes are rendered at a lower scale.
const MAX_SIDE: f32 = 4096.0;
/// PNG pixels per SVG unit, for crisp output on high-density screens.
const SCALE: f32 = 2.0;

/// Renders one canvas payload (an Excalidraw scene object) to a standalone
/// SVG. Pasted raster images are baked in as `data:` URLs so the SVG has no
/// sidecars.
pub fn canvas_svg(id: &str, payload: &Json) -> Result<String, ExportError> {
    let bad = |reason: String| ExportError::BadCanvas {
        id: id.to_string(),
        reason,
    };
    let drawing: schema::Drawing =
        serde_json::from_value(payload.clone()).map_err(|e| bad(e.to_string()))?;
    let scene = Scene::new(drawing);
    let mut out = svg::render(&scene);
    for e in scene.live().filter(|e| e.kind == "image") {
        let Some(url) = e
            .file_id
            .as_deref()
            .and_then(|f| payload["files"][f]["dataURL"].as_str())
            .filter(|u| u.starts_with("data:image/") && !u.contains(['"', '<', '>']))
        else {
            continue;
        };
        let angle = if e.angle == 0.0 {
            String::new()
        } else {
            let (cx, cy) = (e.x + e.width / 2.0, e.y + e.height / 2.0);
            format!(r#" transform="rotate({} {cx} {cy})""#, e.angle.to_degrees())
        };
        let mut tag = String::new();
        let _ = write!(
            tag,
            r#"<image href="{url}" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none"{angle}/>"#,
            e.x, e.y, e.width, e.height
        );
        // shortcut: relies on glyphdex-draw's placeholder rect format; when the
        // line is not found the image is appended on top. Upgrade when the
        // renderer draws images itself.
        let needle = format!(
            r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#eef1f5""##,
            e.x, e.y, e.width, e.height
        );
        match out.find(&needle) {
            Some(start) => {
                let end = out[start..].find('\n').map_or(out.len(), |i| start + i);
                out.replace_range(start..end, &tag);
            }
            None => {
                let at = out.rfind("</svg>").unwrap_or(out.len());
                out.insert_str(at, &format!("{tag}\n"));
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct Png {
    pub bytes: Vec<u8>,
    /// Image size in PNG pixels.
    pub width: u32,
    pub height: u32,
    /// Intended display size (SVG units, the size ADF media should declare).
    pub display_width: u32,
    pub display_height: u32,
}

/// Rasterises an SVG to PNG. System fonts and the bundled drawing font are
/// loaded for text labels (usvg ignores the SVG's own `@font-face`).
pub fn svg_to_png(svg: &str) -> Result<Png, ExportError> {
    let err = |e: &dyn std::fmt::Display| ExportError::Raster(e.to_string());
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    opt.fontdb_mut()
        .load_font_data(glyphdex_draw::font::DRAWING_FONT.to_vec());
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| err(&e))?;
    let size = tree.size();
    let scale = SCALE.min(MAX_SIDE / size.width().max(size.height()));
    let (w, h) = (
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    );
    let mut pixmap =
        tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| err(&"empty pixmap"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(Png {
        bytes: pixmap.encode_png().map_err(|e| err(&e))?,
        width: pixmap.width(),
        height: pixmap.height(),
        display_width: size.width().ceil() as u32,
        display_height: size.height().ceil() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Json {
        json!({"type":"excalidraw","version":2,"appState":{},"elements":[
            {"id":"r","type":"rectangle","x":0,"y":0,"width":100,"height":50,"backgroundColor":"#ffc9c9"},
            {"id":"t","type":"text","x":10,"y":10,"width":60,"height":20,"text":"hello","fontSize":16},
            {"id":"i","type":"image","x":200,"y":0,"width":40,"height":40,"fileId":"f1"}],
            "files":{"f1":{"mimeType":"image/png","id":"f1","dataURL":"data:image/png;base64,AAAA"}}})
    }

    #[test]
    fn images_are_baked_in_place_of_the_placeholder() {
        let svg = canvas_svg("d", &scene()).unwrap();
        assert!(svg.contains(r#"<image href="data:image/png;base64,AAAA""#));
        assert!(
            !svg.contains("#eef1f5"),
            "placeholder rect must be replaced"
        );
    }

    fn ink(text_family: i64) -> Vec<u8> {
        let svg = canvas_svg(
            "d",
            &json!({"elements":[{"id":"t","type":"text","x":0,"y":0,"width":200,"height":30,
            "text":"Gateway Service","fontSize":24,"fontFamily":text_family}]}),
        )
        .unwrap();
        svg_to_png(&svg).unwrap().bytes
    }

    #[test]
    fn png_text_uses_the_bundled_font() {
        // Same text, same box: only the family differs, so equal bytes would
        // mean the drawing font was not picked up.
        assert_ne!(ink(1), ink(2));
    }

    #[test]
    fn bad_payload_is_an_error() {
        assert!(canvas_svg("d", &json!({"elements": 3})).is_err());
    }

    #[test]
    fn png_has_signature_and_scaled_size() {
        let svg = canvas_svg(
            "d",
            &json!({"elements":[
            {"id":"r","type":"rectangle","x":0,"y":0,"width":100,"height":50}]}),
        )
        .unwrap();
        let png = svg_to_png(&svg).unwrap();
        assert_eq!(&png.bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(
            (png.width, png.height),
            (png.display_width * 2, png.display_height * 2)
        );
    }
}
