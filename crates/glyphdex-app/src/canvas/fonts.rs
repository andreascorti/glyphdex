//! The drawing font: Fondamento (SIL OFL 1.1, licence next to the font file),
//! bundled so drawings look the same on every machine.
//!
//! Call [`init`] once at app start, before the first canvas paints.
//!
//! Which elements use it, by Excalidraw `fontFamily`: 1 (Virgil), 5
//! (Excalifont), missing or unknown values draw in [`DRAWING_FAMILY`]; 2
//! (normal) stays the system sans and 3 (code) stays monospace. New text keeps
//! `fontFamily` 1, so Excalidraw still shows a hand-drawn font on the same file.

use std::{
    borrow::Cow,
    sync::atomic::{AtomicBool, Ordering},
};

use gpui_kit::{App, SharedString};

/// The one place to change to swap the drawing font (also the file below).
pub const DRAWING_FAMILY: &str = "Fondamento";

static DRAWING_FONT: &[u8] = include_bytes!("../../assets/fonts/fondamento/Fondamento-Regular.ttf");

static REGISTERED: AtomicBool = AtomicBool::new(false);

/// Register the bundled font with the text system. Idempotent: the painter
/// also calls it, so a drawing never paints before the font is there; the app
/// may still call it at start to load the font early.
pub fn init(cx: &mut App) {
    if REGISTERED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Err(e) = cx
        .text_system()
        .add_fonts(vec![Cow::Borrowed(DRAWING_FONT)])
    {
        eprintln!("glyphdex: drawing font not loaded: {e}");
    }
}

/// The font family a text element is painted with.
pub fn family_for(font_family: Option<i64>) -> SharedString {
    match font_family {
        Some(2) => ".SystemUIFont".into(),
        Some(3) => "Menlo".into(),
        _ => DRAWING_FAMILY.into(),
    }
}

/// shortcut: average advance of Fondamento is about 0.47 em (measured over
/// mixed-case words from its hmtx table), not shaped text. Upgrade by
/// measuring with the text system when `TextMeasure` can carry state.
pub fn measure(text: &str, font_size: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.split('\n').collect();
    let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    (
        cols as f64 * font_size * 0.47,
        lines.len() as f64 * font_size * glyphdex_draw::edit::new::LINE_HEIGHT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn hand_drawn_and_unknown_families_use_the_drawing_font() {
        for f in [Some(1), Some(5), Some(99), None] {
            assert_eq!(family_for(f), DRAWING_FAMILY);
        }
        assert_eq!(family_for(Some(3)), "Menlo");
        assert_eq!(family_for(Some(2)), ".SystemUIFont");
    }

    #[test]
    fn the_bundled_font_is_a_truetype_file_with_its_licence() {
        assert_eq!(&DRAWING_FONT[..4], &[0, 1, 0, 0]);
        let lic = include_str!("../../assets/fonts/fondamento/OFL.txt");
        assert!(lic.contains("SIL OPEN FONT LICENSE"));
    }

    #[test]
    fn labels_are_measured_narrower_than_the_default_estimate() {
        let (w, h) = measure("Gateway", 20.0);
        assert!(w < glyphdex_draw::edit::estimate_text_size("Gateway", 20.0).0);
        assert_eq!(h, 25.0);
    }
}
