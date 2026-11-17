//! Rendered blocks of the live editor: fenced code, tables and callouts.
//!
//! A block is laid out once into [`Part`]s (quads and shaped text with their
//! place inside the block), cached with the first line of its unit. The other
//! lines of the unit take no room while the block is rendered. Every text
//! part knows which source offset its display offset 0 stands for, so a click
//! in a block puts the caret at the source position under the pointer, and
//! the block turns raw there.

use std::rc::Rc;

use glyphdex_live::{
    blocks::{self, Align, CalloutKind},
    display_map, highlight,
    markdown::LineInfo,
};
use gpui_kit::*;

use super::layout::{self, Cached, Env, Look, line_height_for};

pub enum Part {
    Quad {
        rect: Bounds<Pixels>,
        color: Hsla,
        radius: Pixels,
        border: Option<Hsla>,
    },
    Text {
        origin: Point<Pixels>,
        size: Size<Pixels>,
        c: Rc<Cached>,
        /// Source offset (from the start of the unit) of display offset 0.
        src: usize,
    },
}

#[derive(Default)]
pub struct BlockLayout {
    pub parts: Vec<Part>,
    pub height: Pixels,
    /// Code: what the copy button copies.
    pub copy: Option<String>,
    /// Callout: the title row; a click folds or unfolds the body.
    pub fold: Option<Bounds<Pixels>>,
}

impl BlockLayout {
    /// Paint with the top-left corner of the block at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        // Only what is inside the visible area: a 800-line code block is one
        // block, but a frame paints a screenful of it.
        let visible = window.content_mask().bounds;
        for p in &self.parts {
            let rect = match p {
                Part::Quad { rect, .. } => *rect,
                Part::Text { origin, size, .. } => Bounds::new(*origin, *size),
            };
            let at = Bounds::new(origin + rect.origin, rect.size);
            if at.bottom() < visible.top() || at.top() > visible.bottom() {
                continue;
            }
            match p {
                Part::Quad {
                    rect,
                    color,
                    radius,
                    border,
                } => {
                    let b = Bounds::new(origin + rect.origin, rect.size);
                    let (w, bc) = match border {
                        Some(c) => (px(1.0), *c),
                        None => (px(0.0), transparent_black()),
                    };
                    window.paint_quad(quad(b, *radius, *color, w, bc, BorderStyle::Solid));
                }
                Part::Text { origin: o, c, .. } => c.paint(origin + *o, window, cx),
            }
        }
    }

    /// The source offset (from the start of the unit) under `p`, relative to
    /// the top-left of the block.
    pub fn hit(&self, p: Point<Pixels>) -> usize {
        let mut best: Option<(f32, usize)> = None;
        for part in &self.parts {
            let Part::Text {
                origin,
                size,
                c,
                src,
            } = part
            else {
                continue;
            };
            let dx = (origin.x - p.x)
                .max(p.x - (origin.x + size.width))
                .max(px(0.0));
            let dy = (origin.y - p.y)
                .max(p.y - (origin.y + size.height))
                .max(px(0.0));
            let d = f32::from(dx) * 1.0 + f32::from(dy) * 4.0;
            if best.is_none_or(|(bd, _)| d < bd) {
                let local = point(p.x - origin.x, p.y - origin.y);
                let off = c.display.disp_to_src(c.index_for(local));
                best = Some((d, src + off));
            }
        }
        best.map_or(0, |(_, o)| o)
    }
}

fn text_run(len: usize, font: &Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn wrapped(
    window: &mut Window,
    text: &str,
    size: Pixels,
    runs: &[TextRun],
    width: Pixels,
) -> WrappedLine {
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_string()),
            size,
            runs,
            Some(width),
            None,
        )
        .ok()
        .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
        .unwrap_or_default()
}

/// Text of one style, shaped on its own (labels, icons).
fn label(
    window: &mut Window,
    text: &str,
    size: Pixels,
    font: &Font,
    color: Hsla,
    bold: bool,
    width: Pixels,
) -> Cached {
    let mut f = font.clone();
    if bold {
        f.weight = FontWeight::BOLD;
    }
    let runs = [text_run(text.len(), &f, color)];
    let w = wrapped(window, text, size, &runs, width);
    Cached::text(display_map::identity(text), w, line_height_for(size))
}

fn text_part(origin: Point<Pixels>, c: Cached, src: usize) -> Part {
    let size = size(c.text_width().max(px(1.0)), c.height);
    Part::Text {
        origin,
        size,
        c: Rc::new(c),
        src,
    }
}

const CODE_PAD_X: f32 = 12.0;
const CODE_PAD_Y: f32 = 8.0;

/// A fenced code block: inset background, language label, highlighted lines.
pub fn code(
    window: &mut Window,
    look: &Look,
    unit: &str,
    infos: &[LineInfo],
    width: Pixels,
) -> Option<BlockLayout> {
    let fence = blocks::parse_fence(unit, infos, 0..infos.len())?;
    let body = &unit[fence.body.clone()];
    let toks = highlight::tokens(&fence.lang, body);
    let msize = look.size * 0.92;
    let lh = line_height_for(msize);
    let inner = width - px(CODE_PAD_X * 2.0);
    let header = if fence.lang.is_empty() {
        px(0.0)
    } else {
        lh * 0.95
    };
    let mut parts = vec![Part::Quad {
        rect: Bounds::new(point(px(0.0), px(0.0)), size(width, px(0.0))),
        color: look.code_bg,
        radius: px(6.0),
        border: None,
    }];
    let mut y = px(CODE_PAD_Y);
    if !fence.lang.is_empty() {
        let c = label(
            window,
            &fence.lang,
            look.size * 0.75,
            &look.font,
            look.muted,
            false,
            inner,
        );
        parts.push(text_part(point(px(CODE_PAD_X), y), c, 0));
        y += header;
    }
    for line in &fence.lines {
        let text = &unit[line.clone()];
        let mut runs: Vec<TextRun> = Vec::new();
        let mut at = 0;
        let base = line.start - fence.body.start;
        let push = |len: usize, color: Hsla, runs: &mut Vec<TextRun>| {
            if len > 0 {
                runs.push(text_run(len, &look.mono, color));
            }
        };
        for (r, t) in toks
            .iter()
            .filter(|(r, _)| r.end > base && r.start < base + text.len())
        {
            let (a, b) = (
                r.start.max(base) - base,
                r.end.min(base + text.len()) - base,
            );
            push(a.saturating_sub(at), look.fg, &mut runs);
            push(b - a.max(at), look.token_color(*t), &mut runs);
            at = b;
        }
        push(text.len() - at, look.fg, &mut runs);
        let w = if text.is_empty() {
            WrappedLine::default()
        } else {
            wrapped(window, text, msize, &runs, inner)
        };
        let c = Cached::text(display_map::identity(text), w, lh);
        let h = c.height;
        parts.push(text_part(point(px(CODE_PAD_X), y), c, line.start));
        y += h;
    }
    if fence.lines.is_empty() {
        y += lh;
    }
    let height = y + px(CODE_PAD_Y);
    if let Part::Quad { rect, .. } = &mut parts[0] {
        rect.size.height = height;
    }
    Some(BlockLayout {
        parts,
        height,
        copy: Some(body.to_string()),
        fold: None,
    })
}

const CELL_PAD_X: f32 = 10.0;
const CELL_PAD_Y: f32 = 5.0;
const MIN_COL: f32 = 44.0;

/// A GFM table as a grid: columns sized to their content (and shrunk to the
/// pane), header in bold, alignment from the delimiter row.
pub fn table(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    look: &Look,
    unit: &str,
    infos: &[LineInfo],
    width: Pixels,
) -> Option<BlockLayout> {
    let t = blocks::parse_table(unit, infos, 0..infos.len())?;
    let hdr = Look {
        bold: true,
        ..look.clone()
    };
    let huge = px(100_000.0);
    let rows: Vec<&Vec<blocks::Cell>> = std::iter::once(&t.header).chain(t.rows.iter()).collect();
    let pad = px(CELL_PAD_X * 2.0);
    // Natural widths first.
    let mut cells: Vec<Vec<Cached>> = rows
        .iter()
        .enumerate()
        .map(|(ri, r)| {
            r.iter()
                .map(|c| {
                    let l = if ri == 0 { &hdr } else { look };
                    layout::shape_inline(window, cx, env, l, &unit[c.text.clone()], huge)
                })
                .collect()
        })
        .collect();
    let natural: Vec<Pixels> = (0..t.cols)
        .map(|c| {
            let w = cells
                .iter()
                .map(|r| r[c].text_width())
                .fold(px(0.0), Pixels::max);
            (w + pad).max(px(MIN_COL))
        })
        .collect();
    let total: Pixels = natural.iter().fold(px(0.0), |a, b| a + *b);
    let widths: Vec<Pixels> = if total <= width {
        natural.clone()
    } else {
        let k = f32::from(width) / f32::from(total);
        let scaled: Vec<Pixels> = natural.iter().map(|w| (*w * k).max(px(MIN_COL))).collect();
        let sum: Pixels = scaled.iter().fold(px(0.0), |a, b| a + *b);
        if sum <= width {
            scaled
        } else {
            vec![width / t.cols as f32; t.cols]
        }
    };
    // Wrap the cells that got less room than they want.
    for (ri, r) in rows.iter().enumerate() {
        for (ci, c) in r.iter().enumerate() {
            if natural[ci] > widths[ci] {
                let l = if ri == 0 { &hdr } else { look };
                cells[ri][ci] = layout::shape_inline(
                    window,
                    cx,
                    env,
                    l,
                    &unit[c.text.clone()],
                    widths[ci] - pad,
                );
            }
        }
    }
    let tw: Pixels = widths.iter().fold(px(0.0), |a, b| a + *b);
    let row_h: Vec<Pixels> = cells
        .iter()
        .map(|r| r.iter().map(|c| c.height).fold(px(0.0), Pixels::max) + px(CELL_PAD_Y * 2.0))
        .collect();
    let height: Pixels = row_h.iter().fold(px(0.0), |a, b| a + *b);
    let mut parts = vec![
        Part::Quad {
            rect: Bounds::new(point(px(0.0), px(0.0)), size(tw, row_h[0])),
            color: look.code_bg,
            radius: px(4.0),
            border: None,
        },
        Part::Quad {
            rect: Bounds::new(point(px(0.0), px(0.0)), size(tw, height)),
            color: transparent_black(),
            radius: px(4.0),
            border: Some(look.border),
        },
    ];
    let mut y = px(0.0);
    for (ri, r) in cells.into_iter().enumerate() {
        if ri > 0 {
            parts.push(Part::Quad {
                rect: Bounds::new(point(px(0.0), y), size(tw, px(1.0))),
                color: look.border,
                radius: px(0.0),
                border: None,
            });
        }
        let mut x = px(0.0);
        for (ci, c) in r.into_iter().enumerate() {
            if ri == 0 && ci > 0 {
                parts.push(Part::Quad {
                    rect: Bounds::new(point(x, px(0.0)), size(px(1.0), height)),
                    color: look.border,
                    radius: px(0.0),
                    border: None,
                });
            } else if ci > 0 {
                parts.push(Part::Quad {
                    rect: Bounds::new(point(x, y), size(px(1.0), row_h[ri])),
                    color: look.border,
                    radius: px(0.0),
                    border: None,
                });
            }
            let inner = widths[ci] - pad;
            let dx = if c.rows() == 1 {
                match t.align[ci] {
                    Align::Right => (inner - c.text_width()).max(px(0.0)),
                    Align::Center => ((inner - c.text_width()) / 2.0).max(px(0.0)),
                    _ => px(0.0),
                }
            } else {
                px(0.0)
            };
            let src = rows[ri][ci].text.start;
            parts.push(text_part(
                point(x + px(CELL_PAD_X) + dx, y + px(CELL_PAD_Y)),
                c,
                src,
            ));
            x += widths[ci];
        }
        y += row_h[ri];
    }
    Some(BlockLayout {
        parts,
        height,
        copy: None,
        fold: None,
    })
}

fn callout_color(look: &Look, k: CalloutKind) -> Hsla {
    use CalloutKind::*;
    look.callout[match k {
        Note | Info | Abstract | Todo => 0,
        Tip | Success | Example => 1,
        Warning | Question => 2,
        Danger | Bug => 3,
        Quote => 4,
    }]
}

fn callout_icon(k: CalloutKind) -> &'static str {
    use CalloutKind::*;
    match k {
        Note => "✎",
        Info => "ⓘ",
        Tip => "✦",
        Warning => "⚠",
        Danger => "✖",
        Success => "✔",
        Question => "?",
        Quote => "❝",
        Abstract => "≡",
        Example => "◈",
        Bug => "✱",
        Todo => "☐",
    }
}

/// An Obsidian callout: a tinted box with icon, title and the body below.
/// `folded` hides the body (the title row stays).
#[allow(clippy::too_many_arguments)]
pub fn callout(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    look: &Look,
    unit: &str,
    infos: &[LineInfo],
    width: Pixels,
    folded: bool,
) -> Option<BlockLayout> {
    let c = blocks::parse_callout(unit, infos, 0..infos.len())?;
    let color = callout_color(look, c.kind);
    let pad_x = px(14.0);
    let pad_y = px(8.0);
    let inner = width - pad_x * 2.0;
    let title_look = Look {
        fg: color,
        bold: true,
        ..look.clone()
    };
    let icon = label(
        window,
        callout_icon(c.kind),
        look.size,
        &look.font,
        color,
        true,
        inner,
    );
    let icon_w = icon.text_width() + px(8.0);
    let title = if c.title.is_empty() {
        label(
            window,
            c.kind.default_title(),
            look.size,
            &look.font,
            color,
            true,
            inner - icon_w,
        )
    } else {
        layout::shape_inline(
            window,
            cx,
            env,
            &title_look,
            &unit[c.title.clone()],
            inner - icon_w,
        )
    };
    let title_h = title.height.max(icon.height);
    let mut parts = vec![
        Part::Quad {
            rect: Bounds::new(point(px(0.0), px(0.0)), size(width, px(0.0))),
            color: color.opacity(0.10),
            radius: px(6.0),
            border: None,
        },
        Part::Quad {
            rect: Bounds::new(point(px(0.0), px(0.0)), size(px(3.0), px(0.0))),
            color,
            radius: px(2.0),
            border: None,
        },
    ];
    parts.push(text_part(point(pad_x, pad_y), icon, 0));
    let tsrc = c.title.start;
    parts.push(text_part(point(pad_x + icon_w, pad_y), title, tsrc));
    if let Some(open) = c.fold {
        let _ = open;
        let open = !folded;
        let chev = label(
            window,
            if open { "▾" } else { "▸" },
            look.size,
            &look.font,
            color,
            true,
            px(40.0),
        );
        let x = width - pad_x - chev.text_width();
        parts.push(text_part(point(x, pad_y), chev, 0));
    }
    let mut y = pad_y + title_h;
    if !folded {
        let synthetic: String = c
            .body
            .iter()
            .map(|r| &unit[r.clone()])
            .collect::<Vec<_>>()
            .join("\n");
        if !c.body.is_empty() {
            y += px(4.0);
        }
        for (k, r) in c.body.iter().enumerate() {
            let line = layout::shape(window, cx, env, look, &synthetic, k, false, inner, None);
            let h = line.height;
            let o = point(pad_x, y + line.pad_top);
            parts.push(text_part(o, line, r.start));
            y += h;
        }
    }
    let height = y + pad_y;
    for p in &mut parts[..2] {
        if let Part::Quad { rect, .. } = p {
            rect.size.height = height;
        }
    }
    let fold = c
        .fold
        .map(|_| Bounds::new(point(px(0.0), px(0.0)), size(width, pad_y + title_h)));
    Some(BlockLayout {
        parts,
        height,
        copy: None,
        fold,
    })
}

/// Analyse a unit's text on its own (its lines start at 0).
pub fn infos_of(unit: &str) -> Vec<LineInfo> {
    glyphdex_live::markdown::scan(unit)
}
