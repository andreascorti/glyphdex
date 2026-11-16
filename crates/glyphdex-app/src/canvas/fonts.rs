//! The drawing font: Fondamento (SIL OFL 1.1), bundled in `glyphdex_draw::font`
//! so drawings look the same on every machine and in exports.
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

use glyphdex_draw::{edit::TextMeasure, schema::Element};
use gpui_kit::{App, Font, SharedString, TextAlign, px};

pub use glyphdex_draw::font::DRAWING_FAMILY;
use glyphdex_draw::font::DRAWING_FONT;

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

/// How the text of one element is drawn. The painter and the live caret both
/// read it, so text being typed is laid out exactly like the committed text.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub family: SharedString,
    /// Scene units (multiply by the zoom for pixels).
    pub font_size: f64,
    pub line_h: f64,
    pub align: TextAlign,
}

pub fn text_style(e: &Element) -> TextStyle {
    let font_size = e.font_size.unwrap_or(16.0);
    TextStyle {
        family: family_for(e.extra.get("fontFamily").and_then(|v| v.as_i64())),
        font_size,
        line_h: font_size * glyphdex_draw::edit::new::LINE_HEIGHT,
        align: match e.text_align.as_deref() {
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            _ => TextAlign::Left,
        },
    }
}

/// A measurer backed by the text system and the drawing font: the sum of the
/// glyph advances, which is what the painter lays out.
///
/// shortcut: no kerning, and every family is measured in the drawing font
/// (fontFamily 2 and 3 are painted in other fonts). Upgrade by shaping the
/// line with the element's own font.
pub fn measurer(cx: &mut App) -> TextMeasure {
    init(cx);
    let sys = cx.text_system().clone();
    let font_id = sys.resolve_font(&Font {
        family: DRAWING_FAMILY.into(),
        ..Default::default()
    });
    std::sync::Arc::new(move |text, font_size| {
        let advance = |l: &str| -> f64 {
            l.chars()
                .map(|ch| {
                    sys.advance(font_id, px(font_size as f32), ch)
                        .map_or(font_size * 0.47, |s| f64::from(f32::from(s.width)))
                })
                .sum()
        };
        let lines: Vec<&str> = text.split('\n').collect();
        (
            lines.iter().map(|l| advance(l)).fold(0.0, f64::max),
            lines.len() as f64 * font_size * glyphdex_draw::edit::new::LINE_HEIGHT,
        )
    })
}

/// shortcut: average advance of Fondamento is about 0.47 em (measured over
/// mixed-case words from its hmtx table), not shaped text. Only the fallback
/// for a controller without a window (tests); see [`measurer`].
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
    fn text_style_is_one_source_for_family_size_line_height_and_alignment() {
        let mut e = Element {
            font_size: Some(20.0),
            text_align: Some("center".into()),
            ..Default::default()
        };
        let s = text_style(&e);
        assert_eq!(
            (s.family.as_ref(), s.font_size, s.line_h),
            (DRAWING_FAMILY, 20.0, 25.0)
        );
        assert_eq!(s.align, TextAlign::Center);
        e.extra.insert("fontFamily".into(), 3.into());
        e.text_align = Some("right".into());
        e.font_size = None;
        let s = text_style(&e);
        assert_eq!((s.family.as_ref(), s.font_size), ("Menlo", 16.0));
        assert_eq!(s.align, TextAlign::Right);
    }

    #[test]
    fn labels_are_measured_narrower_than_the_default_estimate() {
        let (w, h) = measure("Gateway", 20.0);
        assert!(w < glyphdex_draw::edit::estimate_text_size("Gateway", 20.0).0);
        assert_eq!(h, 25.0);
    }

    #[gpui_kit::test]
    fn the_text_system_measurer_scales_with_size_and_lines(cx: &mut gpui_kit::TestAppContext) {
        let m = cx.update(measurer);
        let (w10, _) = m("Gateway", 10.0);
        let (w20, h20) = m("Gateway", 20.0);
        assert!(w10 > 0.0 && (w20 / w10 - 2.0).abs() < 0.05, "{w10} {w20}");
        assert_eq!(h20, 25.0);
        let (wm, hm) = m("Gateway\nab", 20.0);
        assert_eq!(
            (wm, hm),
            (w20, 50.0),
            "the widest line, one height per line"
        );
    }
}
