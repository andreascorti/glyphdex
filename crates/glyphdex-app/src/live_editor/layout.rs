//! Shaping one source line for the live editor: the display text and its
//! styles become GPUI text runs, wrapped to the pane width. Results are cached
//! by (line text, state, active, width, theme, composition), so a keystroke
//! reshapes only the lines it touched.

use std::{
    hash::{Hash as _, Hasher as _},
    ops::Range,
};

use glyphdex_live::{
    display_map::{self, DisplayLine},
    markdown::{self, LineInfo, LineKind, Style},
};
use gpui_kit::component::Theme;
use gpui_kit::*;

/// Heading sizes, in em (H1..H6).
const HEADING_EM: [f32; 6] = [1.6, 1.4, 1.25, 1.1, 1.0, 1.0];
/// Line height as a multiple of the font size.
const LEADING: f32 = 1.5;

/// Fonts, size and colours, taken from the theme once per frame.
#[derive(Clone)]
pub struct Look {
    pub font: Font,
    pub mono: Font,
    pub size: Pixels,
    pub fg: Hsla,
    pub muted: Hsla,
    pub link: Hsla,
    pub code_bg: Hsla,
    pub mark_bg: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
    pub border: Hsla,
    /// Changes whenever anything above changes: part of the cache key.
    pub key: u64,
}

impl Look {
    pub fn from_theme(theme: &Theme) -> Self {
        let font = font(theme.font_family.clone());
        let mono = font_mono(theme.mono_font_family.clone());
        let size = theme.font_size;
        let mut look = Look {
            font,
            mono,
            size,
            fg: theme.foreground,
            muted: theme.muted_foreground,
            link: theme.link,
            code_bg: theme.muted.opacity(0.6),
            mark_bg: hsla(0.14, 0.9, 0.55, 0.35),
            selection: theme.selection,
            caret: theme.caret,
            border: theme.border,
            key: 0,
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        theme.font_family.hash(&mut h);
        theme.mono_font_family.hash(&mut h);
        f32::from(size).to_bits().hash(&mut h);
        for c in [look.fg, look.muted, look.link, look.code_bg] {
            for v in [c.h, c.s, c.l, c.a] {
                v.to_bits().hash(&mut h);
            }
        }
        look.key = h.finish();
        look
    }
}

fn font_mono(family: SharedString) -> Font {
    font(family)
}

/// A shaped line and what the editor needs to place and paint it. Source
/// offsets inside are relative to the start of the line, so equal lines at
/// different places share one entry.
pub struct Cached {
    pub display: DisplayLine,
    pub kind: LineKind,
    pub wrapped: WrappedLine,
    pub line_height: Pixels,
    pub pad_top: Pixels,
    pub height: Pixels,
}

pub fn font_size_for(kind: &LineKind, base: Pixels) -> Pixels {
    match kind {
        LineKind::Heading(l) => base * HEADING_EM[(*l as usize).clamp(1, 6) - 1],
        _ => base,
    }
}

pub fn line_height_for(size: Pixels) -> Pixels {
    (size * LEADING).round()
}

/// A guess for a line that was never shaped: one row per `width` of text.
pub fn estimate_height(chars: usize, look: &Look, width: Pixels) -> Pixels {
    let lh = line_height_for(look.size);
    let rows = ((chars as f32 * f32::from(look.size) * 0.55) / f32::from(width).max(1.0))
        .ceil()
        .max(1.0);
    lh * rows
}

/// The cache key of a line.
pub fn key(
    text: &str,
    info: &LineInfo,
    active: bool,
    width: Pixels,
    look: &Look,
    marked: Option<&Range<usize>>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text[info.range.clone()].hash(&mut h);
    (info.state as u8).hash(&mut h);
    active.hash(&mut h);
    f32::from(width).to_bits().hash(&mut h);
    look.key.hash(&mut h);
    if let Some(m) = marked {
        (
            m.start.saturating_sub(info.range.start),
            m.end.saturating_sub(info.range.start),
        )
            .hash(&mut h);
    }
    h.finish()
}

fn run_for(len: usize, st: &Style, kind: &LineKind, look: &Look, marked: bool) -> TextRun {
    let mono = st.code
        || matches!(
            kind,
            LineKind::Code | LineKind::Fence | LineKind::Table | LineKind::Frontmatter
        );
    let mut f = if mono {
        look.mono.clone()
    } else {
        look.font.clone()
    };
    if st.bold || matches!(kind, LineKind::Heading(_)) {
        f.weight = FontWeight::BOLD;
    }
    if st.italic {
        f.style = FontStyle::Italic;
    }
    let color = if st.marker || st.dim {
        look.muted
    } else if st.link || st.wikilink || st.tag {
        look.link
    } else {
        look.fg
    };
    let background_color = if st.code {
        Some(look.code_bg)
    } else if st.highlight {
        Some(look.mark_bg)
    } else {
        None
    };
    let underline = if st.link || marked {
        Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(color),
            wavy: false,
        })
    } else {
        None
    };
    let strikethrough = st.strike.then_some(StrikethroughStyle {
        thickness: px(1.0),
        color: Some(color),
    });
    TextRun {
        len,
        font: f,
        color,
        background_color,
        underline,
        strikethrough,
    }
}

/// Shape line `info` of `text`. `marked` is the IME composition (source
/// range), underlined when it is in this line.
pub fn shape(
    window: &mut Window,
    look: &Look,
    text: &str,
    info: &LineInfo,
    active: bool,
    width: Pixels,
    marked: Option<&Range<usize>>,
) -> Cached {
    let line = &text[info.range.clone()];
    let local = LineInfo {
        range: 0..line.len(),
        state: info.state,
        unit: 0..1,
    };
    let spec = markdown::spec(line, &local);
    let display = display_map::build(line, &spec, active);
    let size = font_size_for(&spec.kind, look.size);
    let lh = line_height_for(size);
    // The composition is only ever in an active line, where display == source.
    let mark = marked
        .filter(|_| active)
        .map(|m| m.start.saturating_sub(info.range.start)..m.end.saturating_sub(info.range.start));
    let mut runs: Vec<TextRun> = Vec::new();
    for (r, st) in &display.segments {
        let mut pieces = vec![(r.clone(), false)];
        if let Some(m) = &mark {
            let (a, b) = (m.start.max(r.start), m.end.min(r.end));
            if a < b {
                pieces = vec![(r.start..a, false), (a..b, true), (b..r.end, false)];
            }
        }
        for (p, is_marked) in pieces {
            if !p.is_empty() {
                runs.push(run_for(p.len(), st, &spec.kind, look, is_marked));
            }
        }
    }
    let wrapped = window
        .text_system()
        .shape_text(
            SharedString::from(display.text.clone()),
            size,
            &runs,
            Some(width),
            None,
        )
        .ok()
        .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
        .unwrap_or_default();
    let rows = wrapped.wrap_boundaries().len() + 1;
    let pad_top = match spec.kind {
        LineKind::Heading(1 | 2) => size * 0.5,
        LineKind::Heading(_) => size * 0.3,
        _ => px(0.0),
    };
    let body = match (&spec.kind, active) {
        (LineKind::Fence, false) => lh * 0.45,
        _ => lh * rows,
    };
    Cached {
        display,
        kind: spec.kind,
        wrapped,
        line_height: lh,
        pad_top,
        height: pad_top + body,
    }
}
