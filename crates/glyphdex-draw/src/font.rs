//! The drawing font: Fondamento Italic (SIL OFL 1.1, licence next to the font file).
//! One copy of the bytes, shared by the app canvas, SVG export and PNG export.
//!
//! Which elements use it, by Excalidraw `fontFamily`: 1 (Virgil), 5
//! (Excalifont), missing or unknown values draw in [`DRAWING_FAMILY`]; 2
//! (normal) is the system sans and 3 (code) is monospace.

/// The one place to change to swap the drawing font (also the file below).
/// Only the italic face is bundled, so every request for the family (normal
/// style in GPUI, usvg and the SVG `@font-face`) resolves to it.
pub const DRAWING_FAMILY: &str = "Fondamento";

pub static DRAWING_FONT: &[u8] = include_bytes!("../assets/fonts/fondamento/Fondamento-Italic.ttf");

/// SIL OFL 1.1 text that ships with [`DRAWING_FONT`].
pub const DRAWING_FONT_LICENCE: &str = include_str!("../assets/fonts/fondamento/OFL.txt");

/// Whether an element's Excalidraw `fontFamily` draws in [`DRAWING_FAMILY`].
pub fn uses_drawing_font(font_family: Option<i64>) -> bool {
    !matches!(font_family, Some(2 | 3))
}

/// CSS `font-family` value for an Excalidraw `fontFamily`.
pub fn css_stack(font_family: Option<i64>) -> &'static str {
    match font_family {
        Some(2) => "Helvetica, Arial, sans-serif",
        Some(3) => "Menlo, Consolas, 'Courier New', monospace",
        _ => "Fondamento, 'Segoe Print', cursive",
    }
}

/// `@font-face` rule with the font inlined as a base64 `data:` URL.
pub fn font_face_css() -> String {
    format!(
        "@font-face{{font-family:'{DRAWING_FAMILY}';src:url(data:font/ttf;base64,{}) format('truetype');}}",
        base64(DRAWING_FONT)
    )
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn the_bundled_font_is_a_truetype_file_with_its_licence() {
        assert_eq!(&DRAWING_FONT[..4], &[0, 1, 0, 0]);
        assert!(DRAWING_FONT_LICENCE.contains("SIL OPEN FONT LICENSE"));
    }

    #[test]
    fn families_map_to_stacks() {
        for f in [Some(1), Some(5), Some(99), None] {
            assert!(uses_drawing_font(f));
            assert!(css_stack(f).starts_with(DRAWING_FAMILY));
        }
        assert!(css_stack(Some(2)).contains("sans-serif"));
        assert!(css_stack(Some(3)).contains("monospace"));
    }
}
