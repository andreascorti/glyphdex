//! Shaping one source line for the live editor: the display text and its
//! styles become GPUI text runs, wrapped to the pane width. The line is
//! analysed inside its paragraph (so `**bold**` across a line break works) but
//! everything in [`Cached`] is relative to the line itself, so equal lines
//! share one entry. Results are cached by (paragraph text, line, state,
//! active, width, theme, composition).
//!
//! List items hang: the marker is shaped on its own and the text wraps at the
//! width left of it, so wrapped rows align with the text, not the bullet.

use std::{
    hash::{Hash as _, Hasher as _},
    ops::Range,
};

use std::{path::PathBuf, rc::Rc, sync::Arc};

use glyphdex_draw::scene::Scene;
use glyphdex_live::{
    display_map::{self, DisplayLine},
    highlight::Token,
    markdown::{self, LineKind, LinkSpan, Style},
};
use gpui_kit::component::Theme;
use gpui_kit::*;

use super::{block_layout::BlockLayout, images::Resolver};
use crate::{
    canvas::{Extent, scene_extent},
    canvas_plugin::Scenes,
};

/// Heading sizes, in em (H1..H6).
const HEADING_EM: [f32; 6] = [1.6, 1.4, 1.25, 1.1, 1.0, 1.0];
/// Line height as a multiple of the font size.
const LEADING: f32 = 1.5;
/// A marker wider than this share of the pane does not hang.
const MAX_HANG: f32 = 0.5;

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
    /// Every run is bold (table headers, callout titles).
    pub bold: bool,
    /// Code colours: keyword, string, comment, number, type, property, tag,
    /// attribute.
    pub tok: [Hsla; 8],
    /// Callout colours: blue, green, amber, red, grey.
    pub callout: [Hsla; 5],
    /// Changes whenever anything above changes: part of the cache key.
    pub key: u64,
}

impl Look {
    /// The colour of a code token.
    pub fn token_color(&self, t: Token) -> Hsla {
        self.tok[match t {
            Token::Keyword => 0,
            Token::String => 1,
            Token::Comment => 2,
            Token::Number => 3,
            Token::Type => 4,
            Token::Property => 5,
            Token::Tag => 6,
            Token::Attribute => 7,
        }]
    }

    pub fn from_theme(theme: &Theme) -> Self {
        let mut look = Look {
            font: font(theme.font_family.clone()),
            mono: font(theme.mono_font_family.clone()),
            size: theme.font_size,
            fg: theme.foreground,
            muted: theme.muted_foreground,
            link: theme.link,
            code_bg: theme.muted.opacity(0.6),
            mark_bg: hsla(0.14, 0.9, 0.55, 0.35),
            selection: theme.selection,
            caret: theme.caret,
            border: theme.border,
            bold: false,
            tok: [
                theme.magenta,
                theme.green,
                theme.muted_foreground,
                theme.yellow,
                theme.cyan,
                theme.blue,
                theme.red,
                theme.yellow,
            ],
            callout: [
                theme.blue,
                theme.green,
                theme.yellow,
                theme.red,
                theme.muted_foreground,
            ],
            key: 0,
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        theme.font_family.hash(&mut h);
        theme.mono_font_family.hash(&mut h);
        f32::from(look.size).to_bits().hash(&mut h);
        for c in look
            .tok
            .iter()
            .chain(look.callout.iter())
            .chain([look.fg, look.muted, look.link, look.code_bg, look.selection].iter())
        {
            for v in [c.h, c.s, c.l, c.a] {
                v.to_bits().hash(&mut h);
            }
        }
        look.key = h.finish();
        look
    }
}

/// A shaped line and what the editor needs to place and paint it. Source
/// offsets inside are relative to the start of the line.
pub struct Cached {
    pub display: DisplayLine,
    pub kind: LineKind,
    /// Links, as source ranges of the line.
    pub links: Vec<LinkSpan>,
    /// The marker of a list item, shaped apart so the text can hang.
    prefix: Option<ShapedLine>,
    /// Bytes of the display text in `prefix`.
    plen: usize,
    /// Where the text starts (the width of the marker), 0 without one.
    indent: Pixels,
    body: WrappedLine,
    pub line_height: Pixels,
    pub pad_top: Pixels,
    pub height: Pixels,
    /// The drawn parts of a rendered code block, table or callout (on the
    /// first line of its unit).
    pub block: Option<Rc<BlockLayout>>,
    /// A drawing or an image painted in place of the text.
    pub ext: Option<Ext>,
    /// Not to be reused next frame (an image may finish loading).
    pub volatile: bool,
    /// A later line of a rendered block: it takes no room.
    pub member: bool,
}

/// What an external block paints.
#[derive(Clone)]
pub enum Ext {
    Canvas {
        id: String,
        scene: Arc<Scene>,
        extent: Extent,
        size: Size<Pixels>,
    },
    Image {
        data: Arc<RenderImage>,
        size: Size<Pixels>,
    },
}

impl Cached {
    /// A later line of a rendered block.
    pub fn member(range: Range<usize>) -> Cached {
        Cached {
            display: display_map::placeholder(range),
            kind: LineKind::Blank,
            links: Vec::new(),
            prefix: None,
            plen: 0,
            indent: px(0.0),
            body: WrappedLine::default(),
            line_height: px(0.0),
            pad_top: px(0.0),
            height: px(0.0),
            block: None,
            ext: None,
            volatile: false,
            member: true,
        }
    }

    /// The first line of a rendered block: `layout` is drawn in its place.
    pub fn block(range: Range<usize>, layout: BlockLayout) -> Cached {
        let gap = px(BLOCK_GAP);
        Cached {
            display: display_map::placeholder(range),
            kind: LineKind::Blank,
            links: Vec::new(),
            prefix: None,
            plen: 0,
            indent: px(0.0),
            body: WrappedLine::default(),
            line_height: line_height_for(px(16.0)),
            pad_top: gap,
            height: gap + layout.height + gap,
            block: Some(Rc::new(layout)),
            ext: None,
            volatile: false,
            member: false,
        }
    }

    /// Text shaped on its own (labels, code lines, cells): `display` maps its
    /// offsets to the source.
    pub fn text(display: DisplayLine, body: WrappedLine, line_height: Pixels) -> Cached {
        let rows = body.wrap_boundaries().len() + 1;
        Cached {
            display,
            kind: LineKind::Paragraph,
            links: Vec::new(),
            prefix: None,
            plen: 0,
            indent: px(0.0),
            body,
            line_height,
            pad_top: px(0.0),
            height: line_height * rows,
            block: None,
            ext: None,
            volatile: false,
            member: false,
        }
    }

    /// The width of the text on its widest row, unwrapped.
    pub fn text_width(&self) -> Pixels {
        self.indent + self.body.unwrapped_layout.width
    }

    /// Rows the line wraps to.
    pub fn rows(&self) -> usize {
        self.body.wrap_boundaries().len() + 1
    }

    /// The hanging indent: where the text of a list item starts.
    #[cfg(test)]
    pub fn indent(&self) -> Pixels {
        self.indent
    }

    /// Where display offset `d` is, relative to the line's text origin.
    pub fn pos_for(&self, d: usize) -> Point<Pixels> {
        match &self.prefix {
            Some(p) if d < self.plen => point(p.x_for_index(d), px(0.0)),
            _ => {
                let r = d.saturating_sub(self.plen);
                let p = self
                    .body
                    .position_for_index(r, self.line_height)
                    .unwrap_or_default();
                point(p.x + self.indent, p.y)
            }
        }
    }

    /// The display offset at `p`, relative to the line's text origin.
    pub fn index_for(&self, p: Point<Pixels>) -> usize {
        if let Some(pre) = &self.prefix
            && p.y < self.line_height
            && p.x < self.indent
        {
            return pre.closest_index_for_x(p.x.max(px(0.0))).min(self.plen);
        }
        let q = point((p.x - self.indent).max(px(0.0)), p.y.max(px(0.0)));
        let i = match self.body.closest_index_for_position(q, self.line_height) {
            Ok(i) | Err(i) => i,
        };
        self.plen + i
    }

    /// The source range of the glyph (checkbox, bullet) under `p`, relative
    /// to the line's text origin, if there is one on the first row.
    pub fn glyph_at(&self, p: Point<Pixels>) -> Option<Range<usize>> {
        if p.y < px(0.0) || p.y >= self.line_height {
            return None;
        }
        self.display
            .glyph_ranges()
            .into_iter()
            .find_map(|(src, disp)| {
                let (a, b) = (self.pos_for(disp.start).x, self.pos_for(disp.end).x);
                (a <= p.x && p.x <= b).then_some(src)
            })
    }

    /// Paint the text with its origin at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        if let Some(b) = &self.block {
            return b.paint(origin, window, cx);
        }
        let lh = self.line_height;
        if let Some(p) = &self.prefix {
            p.paint_background(origin, lh, TextAlign::Left, None, window, cx)
                .ok();
            p.paint(origin, lh, TextAlign::Left, None, window, cx).ok();
        }
        let o = point(origin.x + self.indent, origin.y);
        self.body
            .paint_background(o, lh, TextAlign::Left, None, window, cx)
            .ok();
        self.body
            .paint(o, lh, TextAlign::Left, None, window, cx)
            .ok();
    }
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

/// The cache key of line `k` of paragraph `para`.
pub fn key(
    para: &str,
    k: usize,
    active: bool,
    width: Pixels,
    look: &Look,
    marked: Option<&Range<usize>>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    para.hash(&mut h);
    k.hash(&mut h);
    active.hash(&mut h);
    f32::from(width).to_bits().hash(&mut h);
    look.key.hash(&mut h);
    marked.hash(&mut h);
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
    if st.bold || look.bold || matches!(kind, LineKind::Heading(_)) {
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

/// Cut `runs` at byte `at`: (before, after).
fn split_runs(runs: Vec<TextRun>, at: usize) -> (Vec<TextRun>, Vec<TextRun>) {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let mut pos = 0;
    for r in runs {
        let end = pos + r.len;
        if end <= at {
            a.push(r);
        } else if pos >= at {
            b.push(r);
        } else {
            let mut x = r.clone();
            x.len = at - pos;
            let mut y = r;
            y.len = end - at;
            a.push(x);
            b.push(y);
        }
        pos = end;
    }
    (a, b)
}

/// What the note around a line provides: its drawings and where its images
/// live.
#[derive(Clone, Default)]
pub struct Env {
    pub scenes: Scenes,
    pub images: Option<Rc<Resolver>>,
    /// The folder of the note (images are found relative to it).
    pub note_dir: PathBuf,
    /// Shaping for the screen (an asset that finishes loading redraws the
    /// editor), not for a probe.
    pub draw: bool,
}

/// Space above and below a rendered code block, table or callout.
const BLOCK_GAP: f32 = 4.0;

/// Room around an inline drawing or image.
const BLOCK_MARGIN: f32 = 6.0;
/// Room above and below a drawing, as in Read (`my_3`).
pub const CANVAS_MARGIN: f32 = 12.0;
/// Gap between a drawing and its buttons, as in Read (`gap_1`).
pub const CANVAS_GAP: f32 = 4.0;
/// Height of the buttons under a drawing.
pub const BUTTONS_H: f32 = 30.0;

fn external(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    kind: &LineKind,
    width: Pixels,
) -> Option<(Ext, Pixels)> {
    match kind {
        LineKind::Canvas { id } => {
            let scene = env.scenes.get(id)?.clone();
            // A drawing with nothing in it yet still gets a box to click.
            let extent = scene_extent(&scene).unwrap_or(Extent {
                x0: 0.0,
                y0: 0.0,
                x1: 400.0,
                y1: 80.0,
            });
            let (nw, nh) = (
                extent.width().max(1.0) as f32,
                extent.height().max(1.0) as f32,
            );
            let max = f32::from(width).min(crate::canvas_plugin::MAX_CANVAS_WIDTH);
            let s = crate::canvas_plugin::fit_scale(max, nw);
            let size = gpui_kit::size(px(nw * s), px(nh * s));
            let h = px(CANVAS_MARGIN * 2.0) + size.height + px(CANVAS_GAP) + px(BUTTONS_H);
            Some((
                Ext::Canvas {
                    id: id.clone(),
                    scene,
                    extent,
                    size,
                },
                h,
            ))
        }
        LineKind::Image(img) if !img.remote => {
            let path = env.images.as_ref()?.resolve(&env.note_dir, img)?;
            let res = Resource::Path(Arc::from(path.as_path()));
            let data = if env.draw {
                window.use_asset::<ImgResourceLoader>(&res, cx)
            } else {
                window.get_asset::<ImgResourceLoader>(&res, cx)
            };
            let data = data?.ok()?;
            let natural = data.size(0);
            let (nw, nh) = (natural.width.0 as f32, natural.height.0 as f32);
            if nw < 1.0 || nh < 1.0 {
                return None;
            }
            let (mut w, mut h) = match (img.width, img.height) {
                (Some(w), Some(h)) => (w as f32, h as f32),
                (Some(w), None) => (w as f32, w as f32 * nh / nw),
                _ => (nw, nh),
            };
            let max = f32::from(width);
            if w > max {
                h *= max / w;
                w = max;
            }
            let size = gpui_kit::size(px(w), px(h));
            let height = size.height + px(BLOCK_MARGIN * 2.0);
            Some((Ext::Image { data, size }, height))
        }
        _ => None,
    }
}

/// Shape line `k` of the paragraph text `para`. `marked` is the IME
/// composition (a source range of the line), underlined when `active`.
#[allow(clippy::too_many_arguments)]
pub fn shape(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    look: &Look,
    para: &str,
    k: usize,
    active: bool,
    width: Pixels,
    marked: Option<&Range<usize>>,
) -> Cached {
    let infos = markdown::scan(para);
    let specs = markdown::analyze_run(para, &infos, 0..infos.len());
    let k = k.min(specs.len() - 1);
    let origin = infos[k].range.start;
    let line = &para[infos[k].range.clone()];
    let spec = specs.into_iter().nth(k).expect("line k").rebase(origin);
    shape_spec(window, cx, env, look, line, spec, active, width, marked)
}

/// A line of inline text with no block syntax (a table cell, a callout
/// title).
pub fn shape_inline(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    look: &Look,
    text: &str,
    width: Pixels,
) -> Cached {
    let spec = markdown::spec_inline(text);
    shape_spec(window, cx, env, look, text, spec, false, width, None)
}

#[allow(clippy::too_many_arguments)]
fn shape_spec(
    window: &mut Window,
    cx: &mut App,
    env: &Env,
    look: &Look,
    line: &str,
    spec: markdown::LineSpec,
    active: bool,
    width: Pixels,
    marked: Option<&Range<usize>>,
) -> Cached {
    let display = display_map::build(line, &spec, active);
    let size = font_size_for(&spec.kind, look.size);
    let lh = line_height_for(size);
    let ext = if active {
        None
    } else {
        external(window, cx, env, &spec.kind, width)
    };
    // Images are volatile even while they load or when the file is missing:
    // the file may appear.
    let volatile = ext.is_some() || (!active && matches!(spec.kind, LineKind::Image(_)));

    let mut runs: Vec<TextRun> = Vec::new();
    for (r, st) in &display.segments {
        // The composition is only ever in an active line, where display ==
        // source.
        let mut pieces = vec![(r.clone(), false)];
        if let Some(m) = marked.filter(|_| active) {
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

    // The marker of a list item hangs the text.
    let hang = matches!(
        spec.kind,
        LineKind::Bullet { .. } | LineKind::Ordered { .. } | LineKind::Task { .. }
    );
    let plen = if hang {
        display.src_to_disp(spec.content)
    } else {
        0
    };
    let mut prefix = None;
    let mut indent = px(0.0);
    let mut body_runs = runs.clone();
    let mut body_text = display.text.clone();
    if plen > 0 && plen < display.text.len() {
        let (pr, br) = split_runs(runs, plen);
        let shaped = window.text_system().shape_line(
            SharedString::from(display.text[..plen].to_string()),
            size,
            &pr,
            None,
        );
        if shaped.width() < width * MAX_HANG {
            indent = shaped.width();
            prefix = Some(shaped);
            body_runs = br;
            body_text = display.text[plen..].to_string();
        }
    }
    let plen = if prefix.is_some() { plen } else { 0 };
    let body = window
        .text_system()
        .shape_text(
            SharedString::from(body_text),
            size,
            &body_runs,
            Some(width - indent),
            None,
        )
        .ok()
        .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
        .unwrap_or_default();
    let rows = body.wrap_boundaries().len() + 1;
    let pad_top = match spec.kind {
        LineKind::Heading(1 | 2) => size * 0.5,
        LineKind::Heading(_) => size * 0.3,
        _ => px(0.0),
    };
    let text_height = match (&spec.kind, active) {
        (LineKind::Fence, false) => lh * 0.45,
        _ => lh * rows,
    };
    let (pad_top, text_height) = match &ext {
        Some((_, h)) => (px(0.0), *h),
        None => (pad_top, text_height),
    };
    Cached {
        display,
        kind: spec.kind,
        links: spec.links,
        prefix,
        plen,
        indent,
        body,
        line_height: lh,
        pad_top,
        height: pad_top + text_height,
        block: None,
        ext: ext.map(|(e, _)| e),
        volatile,
        member: false,
    }
}
