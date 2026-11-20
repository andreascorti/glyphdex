//! The note outline: its headings, and which one the reader is at (scrollspy).
//!
//! Pure functions, no GPUI. The workspace feeds them the note text and the
//! scroll position; where a heading sits on screen comes from the live editor
//! (exact) or from [`estimate_offsets`] (Preview, whose renderer does not
//! report block positions).

/// One heading of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 1 to 6.
    pub level: u8,
    pub text: String,
    /// Zero based source line of the heading.
    pub line: usize,
}

/// Lines that are frontmatter (including both delimiters).
fn frontmatter_end(lines: &[&str]) -> usize {
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return 0;
    }
    lines[1..]
        .iter()
        .position(|l| matches!(l.trim_end(), "---" | "..."))
        .map_or(0, |p| p + 2)
}

fn fence_marker(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn parse_heading(line: &str) -> Option<(u8, String)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &t[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = plain(rest.trim().trim_end_matches('#').trim_end());
    (!text.is_empty()).then_some((hashes as u8, text))
}

/// A heading's visible text: wiki links show their label, markdown links their
/// text, and emphasis, strike, highlight and code marks are dropped.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix("[[")
            && let Some(end) = r.find("]]")
        {
            let inner = &r[..end];
            out.push_str(inner.rsplit('|').next().unwrap_or(inner));
            rest = &r[end + 2..];
            continue;
        }
        if c == '['
            && let Some(m) = rest.find("](")
            && let Some(e) = rest[m..].find(')')
        {
            out.push_str(&rest[1..m]);
            rest = &rest[m + e + 1..];
            continue;
        }
        if let Some(r) = ["**", "__", "~~", "=="]
            .iter()
            .find_map(|m| rest.strip_prefix(m))
        {
            rest = r;
        } else if matches!(c, '`' | '*') {
            rest = &rest[1..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.trim().to_string()
}

/// The headings of `text`, skipping frontmatter and fenced code.
pub fn headings(text: &str) -> Vec<Heading> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate().skip(frontmatter_end(&lines)) {
        match (fence, fence_marker(line)) {
            (None, Some(m)) => fence = Some(m),
            (Some(open), Some(m)) if open == m => fence = None,
            (None, None) => {
                if let Some((level, text)) = parse_heading(line) {
                    out.push(Heading {
                        level,
                        text,
                        line: i,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// Index of the heading the reader is at: the last one whose offset is at or
/// above the top of the viewport (plus a small margin so a heading just
/// scrolled to counts). At the very end of the note the last heading wins,
/// since a short last section can never reach the top. `None` before the first
/// heading.
pub fn active(offsets: &[f32], scroll: f32, max_scroll: f32) -> Option<usize> {
    if offsets.is_empty() {
        return None;
    }
    if max_scroll > 0.0 && scroll >= max_scroll - 1.0 {
        return Some(offsets.len() - 1);
    }
    offsets
        .partition_point(|o| *o <= scroll + MARGIN)
        .checked_sub(1)
}

/// How far below the top edge a heading still counts as reached.
const MARGIN: f32 = 12.0;

/// Where each heading probably sits in a note rendered `total` tall.
///
/// shortcut: Preview's renderer does not report block positions, so heights are
/// guessed from the source (a heading line weighs 3, a blank 0.4, any other 1);
/// images and drawings make it drift. Replace with measured block tops if the
/// renderer ever exposes them.
pub fn estimate_offsets(text: &str, hs: &[Heading], total: f32) -> Vec<f32> {
    let lines: Vec<&str> = text.lines().collect();
    let start = frontmatter_end(&lines);
    let weight = |i: usize| -> f32 {
        if i < start {
            0.0
        } else if lines[i].trim().is_empty() {
            0.4
        } else if parse_heading(lines[i]).is_some() {
            3.0
        } else {
            1.0
        }
    };
    let sum: f32 = (0..lines.len()).map(weight).sum();
    if sum <= 0.0 {
        return vec![0.0; hs.len()];
    }
    let mut before = 0.0;
    let mut at = 0;
    hs.iter()
        .map(|h| {
            while at < h.line.min(lines.len()) {
                before += weight(at);
                at += 1;
            }
            before / sum * total
        })
        .collect()
}

/// Where each heading sits in the scrolled content when the note body starts
/// `leading` below the top (padding, generated blocks above it) and is
/// `body_h` tall. Blocks the app adds below the body (linked from, local
/// graph) do not enter the estimate: they come after every heading.
pub fn placed_offsets(text: &str, hs: &[Heading], leading: f32, body_h: f32) -> Vec<f32> {
    estimate_offsets(text, hs, body_h.max(0.0))
        .into_iter()
        .map(|o| o + leading)
        .collect()
}

/// The outline panel. Collapsed until the reader asks for it; the scrollspy
/// and the section tooltip work either way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Panel {
    pub open: bool,
}

impl Panel {
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }
}

/// Smallest scrollbar thumb, as the scrollbar draws it.
const MIN_THUMB: f32 = 48.0;

/// Top edge of a tooltip `tip_h` tall, centred on the scrollbar thumb of a
/// note scrolled `scroll` of `max_scroll`, seen through a `view_h` tall area.
pub fn tip_top(scroll: f32, max_scroll: f32, view_h: f32, tip_h: f32) -> f32 {
    let content = view_h + max_scroll.max(0.0);
    let thumb = if content > 0.0 {
        (view_h * view_h / content).max(MIN_THUMB).min(view_h)
    } else {
        view_h
    };
    let frac = if max_scroll > 0.0 {
        (scroll / max_scroll).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let centre = frac * (view_h - thumb).max(0.0) + thumb / 2.0;
    (centre - tip_h / 2.0).clamp(0.0, (view_h - tip_h).max(0.0))
}

/// Seconds the section tooltip takes to appear.
pub const TIP_IN: f32 = 0.12;
/// Seconds it stays after the last scroll movement.
pub const TIP_HOLD: f32 = 0.9;
/// Seconds it takes to fade away.
pub const TIP_OUT: f32 = 0.25;

/// Opacity of the section tooltip, `shown` seconds after the scroll burst
/// began and `idle` seconds after the last movement.
pub fn tip_alpha(shown: f32, idle: f32) -> f32 {
    let appear = (shown / TIP_IN).clamp(0.0, 1.0);
    let vanish = 1.0 - ((idle - TIP_HOLD) / TIP_OUT).clamp(0.0, 1.0);
    appear * vanish
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_text_is_the_visible_text_without_markup() {
        let t = "# **Bold** and `code`\n## See [[Note|the note]] and [[Other]]\n### [site](http://x.y) *it*\n";
        let got: Vec<String> = headings(t).into_iter().map(|h| h.text).collect();
        assert_eq!(got, ["Bold and code", "See the note and Other", "site it"]);
    }

    #[test]
    fn finds_atx_headings_and_skips_code_and_frontmatter() {
        let t = "---\n# not a heading\n---\n# One\ntext\n```\n# in code\n```\n## Two ##\n#tag\n####### seven\n";
        let hs = headings(t);
        assert_eq!(
            hs,
            vec![
                Heading {
                    level: 1,
                    text: "One".into(),
                    line: 3
                },
                Heading {
                    level: 2,
                    text: "Two".into(),
                    line: 8
                },
            ]
        );
    }

    #[test]
    fn active_follows_the_scroll_offset() {
        let offs = [0.0, 100.0, 300.0];
        assert_eq!(active(&[], 10.0, 500.0), None);
        assert_eq!(active(&[50.0, 100.0], 10.0, 500.0), None);
        assert_eq!(active(&offs, 0.0, 500.0), Some(0));
        assert_eq!(active(&offs, 95.0, 500.0), Some(1));
        assert_eq!(active(&offs, 100.0, 500.0), Some(1));
        assert_eq!(active(&offs, 299.0, 500.0), Some(2));
    }

    #[test]
    fn the_last_heading_wins_at_the_end_of_the_note() {
        let offs = [0.0, 100.0, 480.0];
        assert_eq!(active(&offs, 400.0, 400.0), Some(2));
        assert_eq!(active(&offs, 399.5, 400.0), Some(2));
        assert_eq!(active(&offs, 200.0, 400.0), Some(1));
    }

    #[test]
    fn estimates_grow_with_the_source_position() {
        let t = "# A\nx\nx\nx\n# B\nx\n";
        let hs = headings(t);
        let o = estimate_offsets(t, &hs, 600.0);
        assert_eq!(o[0], 0.0);
        assert!(o[1] > 200.0 && o[1] < 600.0, "{o:?}");
    }

    #[test]
    fn generated_blocks_shift_and_do_not_stretch_the_offsets() {
        let t = "# A\nx\nx\nx\n# B\nx\n";
        let hs = headings(t);
        let plain = placed_offsets(t, &hs, 0.0, 600.0);
        // A 120 px block above the body moves every heading down by its height.
        let lead = placed_offsets(t, &hs, 120.0, 600.0);
        assert_eq!(lead[0], 120.0);
        assert!((lead[1] - plain[1] - 120.0).abs() < 0.01);
        // A block below the body is not part of `body_h`, so the offsets match
        // the ones of a note without it.
        let trail = placed_offsets(t, &hs, 120.0, 600.0);
        assert_eq!(lead, trail);
        // The active heading follows: with the block above, scrolling to the
        // body start has not reached B, but reaching B's offset does.
        let max = 120.0 + 600.0 + 400.0 - 500.0;
        assert_eq!(active(&lead, 120.0 + 10.0, max), Some(0));
        assert_eq!(active(&lead, lead[1], max), Some(1));
    }

    #[test]
    fn the_panel_starts_collapsed_and_only_toggles() {
        let mut p = Panel::default();
        assert!(!p.open);
        p.toggle();
        assert!(p.open);
        p.toggle();
        assert!(!p.open);
    }

    #[test]
    fn trailing_blocks_do_not_move_headings_and_the_last_one_holds_to_the_end() {
        let t = "# A\nx\nx\n# B\nx\n";
        let hs = headings(t);
        // Body 400 tall below a 100 px header block, then a 300 px graph block.
        let offs = placed_offsets(t, &hs, 100.0, 400.0);
        let max = 100.0 + 400.0 + 300.0 - 500.0;
        assert_eq!(active(&offs, 0.0, max), None, "header block is before A");
        assert_eq!(active(&offs, 100.0, max), Some(0));
        assert_eq!(active(&offs, max, max), Some(1), "graph belongs to B");
        assert!(
            offs[1] < 100.0 + 400.0,
            "B is inside the body, not the graph"
        );
    }

    #[test]
    fn the_tip_follows_the_thumb() {
        // Content twice the view: thumb is half the view.
        let top = |s| tip_top(s, 500.0, 500.0, 30.0);
        assert!((top(0.0) - 110.0).abs() < 0.01, "{}", top(0.0));
        assert!(top(250.0) > top(0.0));
        assert!((top(500.0) - 360.0).abs() < 0.01, "{}", top(500.0));
        // Nothing to scroll: stays inside the view.
        assert!(tip_top(0.0, 0.0, 500.0, 30.0) <= 470.0);
    }

    #[test]
    fn tip_fades_in_holds_and_fades_out() {
        assert_eq!(tip_alpha(0.0, 0.0), 0.0);
        assert!((tip_alpha(TIP_IN / 2.0, 0.0) - 0.5).abs() < 1e-5);
        assert_eq!(tip_alpha(1.0, 0.5), 1.0);
        assert_eq!(tip_alpha(5.0, TIP_HOLD), 1.0);
        assert!(tip_alpha(5.0, TIP_HOLD + TIP_OUT / 2.0) < 0.6);
        assert_eq!(tip_alpha(5.0, TIP_HOLD + TIP_OUT), 0.0);
    }
}
