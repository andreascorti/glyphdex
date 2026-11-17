//! What one line shows, and the mapping between source offsets and display
//! offsets. Caret, selection, hit testing and vertical moves all go through
//! here; this is the code that must never make the caret jump.
//!
//! An active line (the caret or selection touches it) is shown raw: display
//! equals source. An inactive line skips its hidden ranges and shows glyphs
//! in place of replaced ranges.
//!
//! Caret stops: every char boundary of the source line EXCEPT the inside of a
//! hidden or replaced range, so the caret is only ever at the edges of
//! hidden syntax. Several stops can share one display offset (before and
//! after a hidden marker); [`DisplayLine::disp_to_src`] picks one:
//! - at the start or the end of the line: the innermost-outward stop (after
//!   leading markers such as `# `, after trailing ones such as `**`), so
//!   typing there extends the line, not its decoration;
//! - elsewhere: the first stop, before the marker.

use std::ops::Range;

use crate::markdown::{LineKind, LineSpec, Style, style_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Copy,
    Hidden,
    Glyph,
}

#[derive(Debug, Clone)]
struct Piece {
    src: Range<usize>,
    disp: Range<usize>,
    kind: PieceKind,
}

#[derive(Debug, Clone)]
pub struct DisplayLine {
    /// What is shaped and painted.
    pub text: String,
    /// Styles over `text`, covering all of it, in order.
    pub segments: Vec<(Range<usize>, Style)>,
    pieces: Vec<Piece>,
    src: Range<usize>,
    stops: Vec<usize>,
}

fn push_segment(out: &mut Vec<(Range<usize>, Style)>, r: Range<usize>, s: Style) {
    if r.is_empty() {
        return;
    }
    match out.last_mut() {
        Some((lr, ls)) if *ls == s && lr.end == r.start => lr.end = r.end,
        _ => out.push((r, s)),
    }
}

/// What a rendered single-line block shows as text (for the caret and as a
/// fallback while an image loads), `None` for ordinary lines.
pub fn block_label(kind: &LineKind) -> Option<String> {
    match kind {
        LineKind::Canvas { id } => Some(format!("▣ Drawing: {id}")),
        LineKind::Image(i) => Some(format!(
            "▣ {}",
            if i.alt.is_empty() { &i.src } else { &i.alt }
        )),
        LineKind::Embed(name) => Some(format!("embed: {name}")),
        _ => None,
    }
}

/// A line of code: shown as written, every char boundary a caret stop. For
/// text painted outside the markdown pipeline (code blocks).
pub fn identity(line: &str) -> DisplayLine {
    let src = 0..line.len();
    let stops: Vec<usize> = line
        .char_indices()
        .map(|(i, _)| i)
        .chain([line.len()])
        .collect();
    DisplayLine {
        text: line.to_string(),
        segments: vec![(src.clone(), Style::default())],
        pieces: vec![Piece {
            src: src.clone(),
            disp: src.clone(),
            kind: PieceKind::Copy,
        }],
        stops,
        src,
    }
}

/// The display of a line that is drawn as a block by the editor itself (the
/// first line of a rendered code block, table or callout): no text, the
/// caret stops at the edges of the source line.
pub fn placeholder(range: Range<usize>) -> DisplayLine {
    DisplayLine {
        text: String::new(),
        segments: Vec::new(),
        pieces: vec![Piece {
            src: range.clone(),
            disp: 0..0,
            kind: PieceKind::Hidden,
        }],
        stops: vec![range.start, range.end],
        src: range,
    }
}

/// Build the display of the line `spec` of `text`.
pub fn build(text: &str, spec: &LineSpec, active: bool) -> DisplayLine {
    let src = spec.range.clone();
    // Replaced ranges, in source order.
    #[derive(Clone)]
    enum Ev<'a> {
        Hide,
        Glyph(&'a str),
    }
    let mut events: Vec<(Range<usize>, Ev)> = Vec::new();
    if !active {
        events.extend(spec.hidden.iter().map(|h| (h.clone(), Ev::Hide)));
        events.extend(
            spec.glyphs
                .iter()
                .map(|g| (g.range.clone(), Ev::Glyph(g.text.as_str()))),
        );
        if block_label(&spec.kind).is_some() {
            events.clear();
        }
    }
    events.sort_by_key(|(r, _)| r.start);
    let canvas_label = if active {
        None
    } else {
        block_label(&spec.kind)
    };

    let mut d = DisplayLine {
        text: String::new(),
        segments: Vec::new(),
        pieces: Vec::new(),
        src: src.clone(),
        stops: Vec::new(),
    };
    let marker = |at: usize| {
        active
            && (spec.hidden.iter().any(|h| h.contains(&at))
                || spec.glyphs.iter().any(|g| g.range.contains(&at)))
    };
    let copy = |d: &mut DisplayLine, r: Range<usize>| {
        if r.is_empty() {
            return;
        }
        let start = d.text.len();
        d.text.push_str(&text[r.clone()]);
        d.pieces.push(Piece {
            src: r.clone(),
            disp: start..d.text.len(),
            kind: PieceKind::Copy,
        });
        // Split at every span edge inside the piece.
        let mut cuts: Vec<usize> = vec![r.start, r.end];
        for s in &spec.spans {
            cuts.extend([s.range.start, s.range.end]);
        }
        if active {
            for h in spec
                .hidden
                .iter()
                .chain(spec.glyphs.iter().map(|g| &g.range))
            {
                cuts.extend([h.start, h.end]);
            }
        }
        cuts.retain(|c| r.start <= *c && *c <= r.end);
        cuts.sort_unstable();
        cuts.dedup();
        for w in cuts.windows(2) {
            let mut st = style_at(spec, w[0]);
            st.marker = marker(w[0]);
            push_segment(
                &mut d.segments,
                start + w[0] - r.start..start + w[1] - r.start,
                st,
            );
        }
    };
    if let Some(label) = canvas_label {
        d.text = label;
        d.pieces.push(Piece {
            src: src.clone(),
            disp: 0..d.text.len(),
            kind: PieceKind::Glyph,
        });
        push_segment(
            &mut d.segments,
            0..d.text.len(),
            Style {
                dim: true,
                ..Style::default()
            },
        );
        d.stops = d.compute_stops(text);
        return d;
    }
    let mut at = src.start;
    for (r, ev) in events {
        copy(&mut d, at..r.start);
        let pos = d.text.len();
        match ev {
            Ev::Hide => d.pieces.push(Piece {
                src: r.clone(),
                disp: pos..pos,
                kind: PieceKind::Hidden,
            }),
            Ev::Glyph(g) => {
                d.text.push_str(g);
                d.pieces.push(Piece {
                    src: r.clone(),
                    disp: pos..d.text.len(),
                    kind: PieceKind::Glyph,
                });
                push_segment(&mut d.segments, pos..d.text.len(), style_at(spec, r.start));
            }
        }
        at = r.end;
    }
    copy(&mut d, at..src.end);
    d.stops = d.compute_stops(text);
    d
}

impl DisplayLine {
    /// The source range this line covers.
    pub fn source(&self) -> Range<usize> {
        self.src.clone()
    }

    /// Display offset of source offset `off` (clamped to the line). Inside a
    /// hidden or replaced range it collapses to the range's display start.
    pub fn src_to_disp(&self, off: usize) -> usize {
        let off = off.clamp(self.src.start, self.src.end);
        for p in &self.pieces {
            if p.src.start <= off && off <= p.src.end {
                return match p.kind {
                    PieceKind::Copy => p.disp.start + off - p.src.start,
                    PieceKind::Hidden => p.disp.start,
                    PieceKind::Glyph if off == p.src.end => p.disp.end,
                    PieceKind::Glyph => p.disp.start,
                };
            }
        }
        0
    }

    /// The replaced ranges: (source range, display range) of every glyph.
    pub fn glyph_ranges(&self) -> Vec<(Range<usize>, Range<usize>)> {
        self.pieces
            .iter()
            .filter(|p| p.kind == PieceKind::Glyph)
            .map(|p| (p.src.clone(), p.disp.clone()))
            .collect()
    }

    /// The display range of the glyph strictly containing `d`.
    fn glyph_containing(&self, d: usize) -> Option<Range<usize>> {
        self.pieces
            .iter()
            .find(|p| p.kind == PieceKind::Glyph && p.disp.start < d && d < p.disp.end)
            .map(|p| p.disp.clone())
    }

    /// Valid caret stops, as source offsets (see the module docs).
    pub fn stops(&self) -> &[usize] {
        &self.stops
    }

    fn compute_stops(&self, text: &str) -> Vec<usize> {
        let line = &text[self.src.clone()];
        let inside = |at: usize| {
            self.pieces
                .iter()
                .any(|p| p.kind != PieceKind::Copy && p.src.start < at && at < p.src.end)
        };
        line.char_indices()
            .map(|(i, _)| self.src.start + i)
            .chain([self.src.end])
            .filter(|at| !inside(*at))
            .collect()
    }

    /// The source offset for display offset `d` (a click, or a vertical move
    /// landing on this line); always a caret stop.
    pub fn disp_to_src(&self, d: usize) -> usize {
        let mut d = d.min(self.text.len());
        while !self.text.is_char_boundary(d) {
            d -= 1;
        }
        // A glyph is atomic: inside it, snap to the nearer edge.
        if let Some(g) = self.glyph_containing(d) {
            d = if d - g.start < g.end - d {
                g.start
            } else {
                g.end
            };
        }
        let mut hits = self
            .stops
            .iter()
            .copied()
            .filter(|s| self.src_to_disp(*s) == d);
        let first = hits.next();
        let last = hits.next_back().or(first);
        let outward = d == 0 || d == self.text.len();
        match (first, last) {
            (Some(f), Some(l)) => {
                if outward {
                    l
                } else {
                    f
                }
            }
            _ => self.src.end,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{analyze, scan, spec};

    fn line(text: &str, i: usize, active: bool) -> (DisplayLine, LineSpec) {
        let specs = analyze(text);
        (build(text, &specs[i], active), specs[i].clone())
    }

    #[test]
    fn inactive_line_skips_hidden_and_replaces_glyphs() {
        let (d, _) = line("# Title", 0, false);
        assert_eq!(d.text, "Title");
        let (d, _) = line("- [x] **done** now", 0, false);
        assert_eq!(d.text, "☑ done now");
        let (d, _) = line("- item", 0, false);
        assert_eq!(d.text, "• item");
        let (d, _) = line("{canvas: arch}", 0, false);
        assert_eq!(d.text, "▣ Drawing: arch");
        let (d, _) = line("---x\n***", 1, false);
        assert_eq!(d.text, "");
    }

    #[test]
    fn active_line_is_the_raw_source() {
        let t = "## **a** [[b|c]]";
        let (d, s) = line(t, 0, true);
        assert_eq!(d.text, t);
        for i in 0..=t.len() {
            assert_eq!(d.src_to_disp(i), i);
        }
        assert!(d.segments.iter().any(|(_, st)| st.marker));
        assert!(d.segments.iter().any(|(_, st)| st.bold && !st.marker));
        assert_eq!(d.segments.last().unwrap().0.end, t.len());
        assert!(!s.hidden.is_empty());
    }

    #[test]
    fn segments_cover_the_display_text() {
        for t in [
            "a **b _c_** d",
            "- [ ] x ==y== #t",
            "[l](http://u) z",
            "plain",
        ] {
            for active in [false, true] {
                let (d, _) = line(t, 0, active);
                let mut at = 0;
                for (r, _) in &d.segments {
                    assert_eq!(r.start, at, "{t}");
                    at = r.end;
                }
                assert_eq!(at, d.text.len(), "{t}");
            }
        }
    }

    #[test]
    fn leading_markers_are_skipped_trailing_are_not() {
        // `# T`: a click before T lands after `# `.
        let t = "# T";
        let (d, _) = line(t, 0, false);
        assert_eq!(d.disp_to_src(0), 2);
        assert_eq!(d.disp_to_src(1), 3);
        // `a **b** c`
        let t = "a **b** c";
        let (d, _) = line(t, 0, false);
        assert_eq!(d.text, "a b c");
        assert_eq!(d.disp_to_src(0), 0);
        assert_eq!(d.disp_to_src(2), 2, "before the opening marker");
        assert_eq!(d.disp_to_src(3), 5, "before the closing marker");
        assert_eq!(d.disp_to_src(5), 9);
        // `**b**` alone: start is inside the bold, end is after it.
        let t = "**b**";
        let (d, _) = line(t, 0, false);
        assert_eq!(d.disp_to_src(0), 2);
        assert_eq!(d.disp_to_src(1), 5);
    }

    #[test]
    fn caret_is_never_inside_hidden_syntax() {
        let t = "x **bold** [a](http://u.v) [[W|al]] - [ ] t";
        let (d, s) = line(t, 0, false);
        for &st in d.stops() {
            assert!(
                !s.hidden.iter().any(|h| h.start < st && st < h.end),
                "{st} inside hidden"
            );
        }
        for disp in 0..=d.text.len() {
            if d.text.is_char_boundary(disp) {
                let src = d.disp_to_src(disp);
                assert!(d.stops().contains(&src));
            }
        }
    }

    /// Tiny deterministic generator: no dependency, reproducible.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    fn random_line(r: &mut Rng) -> String {
        const ATOMS: &[&str] = &[
            "a",
            "b",
            " ",
            " ",
            "é",
            "👍",
            "**",
            "*",
            "_",
            "`",
            "~~",
            "[",
            "]",
            "(",
            ")",
            "[[",
            "]]",
            "|",
            "#",
            "# ",
            "- ",
            "- [ ] ",
            "- [x] ",
            "> ",
            "1. ",
            "==",
            "http://x.y",
            "<",
            ">",
            "{canvas: id}",
            "---",
            "\t",
        ];
        let n = 1 + (r.next() % 10) as usize;
        (0..n)
            .map(|_| ATOMS[(r.next() % ATOMS.len() as u64) as usize])
            .collect()
    }

    #[test]
    fn mapping_properties_hold_on_random_lines() {
        let mut rng = Rng(0x9E3779B97F4A7C15);
        for _ in 0..4000 {
            let t = random_line(&mut rng);
            let infos = scan(&t);
            let sp = spec(&t, &infos[0]);
            for active in [false, true] {
                let d = build(&t, &sp, active);
                let stops = d.stops().to_vec();
                assert!(!stops.is_empty(), "{t:?}");
                // display -> source -> display is the identity.
                for disp in 0..=d.text.len() {
                    if !d.text.is_char_boundary(disp) || d.glyph_containing(disp).is_some() {
                        continue;
                    }
                    let s = d.disp_to_src(disp);
                    assert!(
                        t.is_char_boundary(s) && d.source().contains(&s) || s == d.source().end
                    );
                    assert!(
                        stops.contains(&s),
                        "{t:?} active={active} disp={disp} -> {s}"
                    );
                    assert_eq!(d.src_to_disp(s), disp, "{t:?} active={active}");
                }
                // source stops map monotonically and stably.
                let mut last = 0;
                for &s in &stops {
                    let disp = d.src_to_disp(s);
                    assert!(disp >= last, "{t:?} not monotonic");
                    last = disp;
                    assert!(d.text.is_char_boundary(disp), "{t:?}");
                    let s2 = d.disp_to_src(disp);
                    assert_eq!(d.src_to_disp(s2), disp, "{t:?}");
                }
                if active {
                    assert_eq!(d.text, t, "active is raw");
                    assert_eq!(stops.len(), t.chars().count() + 1);
                }
            }
        }
    }

    /// Check one analysed line against the mapping invariants.
    fn check_line(doc: &str, sp: &LineSpec, ctx: &str) {
        let line = &doc[sp.range.clone()];
        for h in &sp.hidden {
            assert!(
                sp.range.start <= h.start && h.end <= sp.range.end,
                "{ctx}: hidden range {h:?} outside the line {:?}",
                sp.range
            );
        }
        for l in &sp.links {
            assert!(
                sp.range.start <= l.range.start && l.range.end <= sp.range.end,
                "{ctx}"
            );
        }
        for active in [false, true] {
            let d = build(doc, sp, active);
            let stops = d.stops().to_vec();
            assert!(!stops.is_empty(), "{ctx}");
            let mut last = 0;
            // `disp_to_src` is linear in the stops: sample the huge lines
            // (a note can hold a 100 KB line of embedded data).
            let step = (stops.len() / 300).max(1);
            for (k, &s) in stops.iter().enumerate() {
                let disp = d.src_to_disp(s);
                assert!(disp >= last, "{ctx}: not monotonic");
                last = disp;
                assert!(d.text.is_char_boundary(disp), "{ctx}");
                if k % step == 0 {
                    assert_eq!(d.src_to_disp(d.disp_to_src(disp)), disp, "{ctx}");
                }
            }
            if active {
                assert_eq!(d.text, line, "{ctx}");
            }
            assert_eq!(
                d.segments.last().map_or(0, |s| s.0.end),
                d.text.len(),
                "{ctx}"
            );
        }
    }

    fn random_doc(r: &mut Rng) -> String {
        const LINES: &[&str] = &[
            "plain text",
            "**bold",
            "still bold** x",
            "*it",
            "it*",
            "`code",
            "code` y",
            "- item",
            "- [ ] task",
            "  - nested",
            "1. one",
            "> quote",
            "> more",
            "# Head",
            "",
            "",
            "---",
            "```",
            "[[Link|a]] and **b**",
            "see [x](http://u.v) z",
            "https://a.b/c",
            "==hi==",
            "| a | b |",
            "|---|---|",
            "~~s~~",
            "text #tag",
            "{canvas: d}",
            "\t- tab",
        ];
        let n = 1 + (r.next() % 12) as usize;
        let mut out = String::new();
        for _ in 0..n {
            out.push_str(LINES[(r.next() % LINES.len() as u64) as usize]);
            out.push_str(if r.next().is_multiple_of(7) {
                "\r\n"
            } else {
                "\n"
            });
        }
        out
    }

    #[test]
    fn paragraph_level_analysis_keeps_the_mapping_invariants() {
        use crate::markdown::{analyze, scan};
        let mut rng = Rng(0xDEADBEEFCAFEF00D);
        for _ in 0..1500 {
            let doc = random_doc(&mut rng);
            let infos = scan(&doc);
            let specs = analyze(&doc);
            assert_eq!(specs.len(), infos.len(), "{doc:?}");
            for (i, sp) in specs.iter().enumerate() {
                assert_eq!(sp.range, infos[i].range, "{doc:?}");
                check_line(&doc, sp, &format!("{doc:?} line {i}"));
            }
        }
    }

    #[test]
    fn block_lines_keep_the_invariants_and_stable_unit_boundaries() {
        use crate::markdown::{State, scan};
        let mut rng = Rng(0xB10C_B10C_1234_5678);
        for _ in 0..1500 {
            let doc = random_doc(&mut rng);
            let infos = scan(&doc);
            let mut i = 0;
            while i < infos.len() {
                let u = infos[i].unit.clone();
                // Units tile the text: every line of a unit names the same unit.
                assert!(u.start == i && u.end > i, "{doc:?}: unit {u:?} at {i}");
                for k in u.clone() {
                    assert_eq!(infos[k].unit, u, "{doc:?}");
                }
                // A table is two rows or more; a callout starts with its header.
                match infos[i].state {
                    State::Table => assert!(u.len() >= 2, "{doc:?}"),
                    State::Callout => assert!(
                        crate::blocks::callout_header(&doc[infos[i].range.clone()]).is_some(),
                        "{doc:?}"
                    ),
                    _ => {}
                }
                // Block parsers agree with the scanner on every unit.
                match infos[i].state {
                    State::FenceOpen => {
                        assert!(
                            crate::blocks::parse_fence(&doc, &infos, u.clone()).is_some(),
                            "{doc:?}"
                        )
                    }
                    State::Table => assert!(
                        crate::blocks::parse_table(&doc, &infos, u.clone()).is_some(),
                        "{doc:?}"
                    ),
                    State::Callout => assert!(
                        crate::blocks::parse_callout(&doc, &infos, u.clone()).is_some(),
                        "{doc:?}"
                    ),
                    _ => {}
                }
                i = u.end;
            }
        }
    }

    #[test]
    fn placeholder_and_identity_displays_map_cleanly() {
        let p = placeholder(10..30);
        assert_eq!(p.text, "");
        assert_eq!(p.stops(), [10, 30]);
        assert_eq!(
            p.disp_to_src(0),
            30,
            "the outermost stop at the end of the empty text"
        );
        assert_eq!(p.src_to_disp(20), 0);
        let id = identity("aé b");
        assert_eq!(id.text, "aé b");
        for (d, _) in "aé b".char_indices() {
            assert_eq!(id.src_to_disp(d), d);
            assert_eq!(id.disp_to_src(d), d);
        }
        assert_eq!(id.stops().len(), 5);
    }

    /// Run on a COPY of a real vault:
    /// `GLYPHDEX_VAULT=/path cargo test -p glyphdex-live -- --ignored every_real_note`
    #[test]
    #[ignore]
    fn every_real_note_analyses_and_maps_cleanly() {
        use crate::markdown::{analyze, scan};
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).expect("read dir").flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "md") {
                    out.push(p);
                }
            }
        }
        let Some(root) = std::env::var_os("GLYPHDEX_VAULT") else {
            return;
        };
        let mut files = Vec::new();
        walk(std::path::Path::new(&root), &mut files);
        assert!(!files.is_empty());
        let mut lines = 0;
        let mut counts = [0usize; 6];
        for f in &files {
            let Ok(doc) = std::fs::read_to_string(f) else {
                continue;
            };
            let infos = scan(&doc);
            let specs = analyze(&doc);
            assert_eq!(specs.len(), infos.len(), "{f:?}");
            for (i, sp) in specs.iter().enumerate() {
                check_line(&doc, sp, &format!("{f:?} line {i}"));
            }
            lines += specs.len();
            // Blocks: every unit parses, code highlights on char boundaries.
            let mut i = 0;
            while i < infos.len() {
                let u = infos[i].unit.clone();
                match infos[i].state {
                    crate::markdown::State::FenceOpen => {
                        let fence = crate::blocks::parse_fence(&doc, &infos, u.clone())
                            .unwrap_or_else(|| panic!("{f:?} fence at line {i}"));
                        let body = &doc[fence.body.clone()];
                        for (r, _) in crate::highlight::tokens(&fence.lang, body) {
                            assert!(body.is_char_boundary(r.start) && body.is_char_boundary(r.end));
                        }
                        counts[0] += 1;
                    }
                    crate::markdown::State::Table => {
                        assert!(
                            crate::blocks::parse_table(&doc, &infos, u.clone()).is_some(),
                            "{f:?}"
                        );
                        counts[1] += 1;
                    }
                    crate::markdown::State::Callout => {
                        assert!(
                            crate::blocks::parse_callout(&doc, &infos, u.clone()).is_some(),
                            "{f:?}"
                        );
                        counts[2] += 1;
                    }
                    crate::markdown::State::Normal => match specs[i].kind {
                        crate::markdown::LineKind::Image(_) => counts[3] += 1,
                        crate::markdown::LineKind::Canvas { .. } => counts[4] += 1,
                        crate::markdown::LineKind::Embed(_) => counts[5] += 1,
                        _ => {}
                    },
                    _ => {}
                }
                i = u.end;
            }
            // The text is never touched by analysing it.
            let mut b = crate::buffer::Buffer::new(&doc);
            assert_eq!(b.text(), doc);
            b.set_text("");
        }
        eprintln!(
            "{} notes, {lines} lines analysed; blocks: {} code, {} tables, {} callouts, {} images, {} drawings, {} other embeds",
            files.len(),
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4],
            counts[5]
        );
    }

    #[test]
    fn caret_does_not_jump_when_a_line_turns_raw() {
        // Gate 3: a caret placed by a click on the rendered line sits before
        // the same character once the line shows its source.
        let doc =
            "# Head **b**\n\n- [ ] task *it* and [[W|x]] end\n> quote ==hi==\nplain `c` text\n";
        let infos = scan(doc);
        for (i, info) in infos.iter().enumerate() {
            let sp = spec(doc, info);
            let inactive = build(doc, &sp, false);
            let active = build(doc, &sp, true);
            for disp in 0..=inactive.text.len() {
                if !inactive.text.is_char_boundary(disp) {
                    continue;
                }
                let src = inactive.disp_to_src(disp);
                // Activating the line: display == source, so the caret is at
                // `src - line start`, before the source char `src`.
                assert_eq!(active.src_to_disp(src), src - info.range.start);
                // And the character after the caret is unchanged when the
                // source char there is not itself syntax.
                let shown_next = inactive.text[disp..].chars().next();
                let src_next = doc[src..info.range.end].chars().next();
                let hidden_here = sp.hidden.iter().any(|h| h.start == src)
                    || sp.glyphs.iter().any(|g| g.range.start == src);
                if !hidden_here {
                    assert_eq!(shown_next, src_next, "line {i} disp {disp}");
                }
            }
        }
    }
}
