//! Live preview (ADR 0008): the pure part. A note body is cut into blocks
//! (paragraph, list, heading, fenced code, drawing placeholder); the
//! workspace shows every block rendered except the one being edited, which is
//! shown as its markdown source.
//!
//! Safety property, tested: the block ranges tile the body exactly, so
//! `prefix + block + suffix` rebuilds the note byte for byte and an unedited
//! note is never rewritten.

use std::ops::Range;

use crate::canvas_plugin::placeholder_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Prose, list, table, quote, heading, code: edited as source.
    Text,
    /// A `{canvas: id}` line: shown as the drawing, never edited as text.
    Canvas,
    /// Only blank lines (the start of a body).
    Blank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The block and the blank lines after it.
    pub range: Range<usize>,
    /// End of the block's last line, without its line break. What the user
    /// edits is `range.start..content_end`; the rest is kept as it is.
    pub content_end: usize,
    pub kind: Kind,
}

impl Block {
    pub fn content<'a>(&self, text: &'a str) -> &'a str {
        &text[self.range.start..self.content_end]
    }
}

fn is_fence(trimmed: &str) -> bool {
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

fn is_heading(trimmed: &str) -> bool {
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t'])
}

/// Cut `text[body_start..]` into blocks. A block ends at a blank line (outside
/// a fenced code block); headings, fences and drawing placeholders are blocks
/// of their own even without blank lines around them.
pub fn split(text: &str, body_start: usize) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut cur: Option<Block> = None;
    let (mut sealed, mut in_fence) = (false, false);
    let mut start = body_start;
    for line in text[body_start..].split_inclusive('\n') {
        let end = start + line.len();
        let trimmed = line.trim();
        let content_end = start + line.trim_end_matches(['\n', '\r']).len();
        if in_fence {
            if let Some(b) = cur.as_mut() {
                b.range.end = end;
                b.content_end = content_end;
            }
            if is_fence(trimmed) {
                in_fence = false;
                sealed = true;
            }
        } else if trimmed.is_empty() {
            match cur.as_mut() {
                Some(b) => b.range.end = end,
                None => {
                    cur = Some(Block {
                        range: start..end,
                        content_end: start,
                        kind: Kind::Blank,
                    })
                }
            }
            sealed = true;
        } else {
            let canvas = placeholder_id(trimmed).is_some();
            let fence = is_fence(trimmed);
            let heading = is_heading(trimmed);
            if cur.is_some() && (sealed || fence || heading || canvas) {
                blocks.extend(cur.take());
            }
            let b = cur.get_or_insert(Block {
                range: start..start,
                content_end: start,
                kind: if canvas { Kind::Canvas } else { Kind::Text },
            });
            b.range.end = end;
            b.content_end = content_end;
            sealed = heading || canvas;
            in_fence = fence;
        }
        start = end;
    }
    blocks.extend(cur);
    blocks
}

/// Index of the block holding `offset` (the last block for the very end).
pub fn block_at(blocks: &[Block], offset: usize) -> Option<usize> {
    blocks
        .iter()
        .position(|b| offset >= b.range.start && offset < b.range.end)
        .or_else(|| {
            let last = blocks.len().checked_sub(1)?;
            (offset >= blocks[last].range.end).then_some(last)
        })
}

/// The first editable block starting at or after `offset`.
pub fn next_text(blocks: &[Block], offset: usize) -> Option<&Block> {
    blocks
        .iter()
        .find(|b| b.kind == Kind::Text && b.range.start >= offset)
}

/// The last editable block ending at or before `offset`.
pub fn prev_text(blocks: &[Block], offset: usize) -> Option<&Block> {
    blocks
        .iter()
        .rev()
        .find(|b| b.kind == Kind::Text && b.range.end <= offset)
}

/// Line breaks to add after `text` so a new paragraph starts after a blank
/// line.
pub fn tail_pad(text: &str) -> &'static str {
    if text.is_empty() {
        return "";
    }
    match text.bytes().rev().take_while(|b| *b == b'\n').count() {
        0 => "\n\n",
        1 => "\n",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const NOTE: &str = "\n\n# Title\nintro line\nsecond line\n\n- [ ] a\n- [x] b\n\n```rust\nfn x() {\n\n}\n```\ntail\n{canvas: d}\nlast para\nno newline";

    #[test]
    fn blocks_tile_the_body_exactly() {
        for start in [0, 2] {
            let blocks = split(NOTE, start);
            let mut at = start;
            for b in &blocks {
                assert_eq!(b.range.start, at, "{blocks:?}");
                assert!(b.range.start <= b.content_end && b.content_end <= b.range.end);
                at = b.range.end;
            }
            assert_eq!(at, NOTE.len());
        }
        assert!(split("", 0).is_empty());
    }

    #[test]
    fn blocks_are_the_expected_units() {
        let blocks = split(NOTE, 0);
        let shown: Vec<(Kind, &str)> = blocks.iter().map(|b| (b.kind, b.content(NOTE))).collect();
        assert_eq!(
            shown,
            vec![
                (Kind::Blank, ""),
                (Kind::Text, "# Title"),
                (Kind::Text, "intro line\nsecond line"),
                (Kind::Text, "- [ ] a\n- [x] b"),
                (Kind::Text, "```rust\nfn x() {\n\n}\n```"),
                (Kind::Text, "tail"),
                (Kind::Canvas, "{canvas: d}"),
                (Kind::Text, "last para\nno newline"),
            ]
        );
    }

    #[test]
    fn neighbours_skip_drawings_and_blanks() {
        let blocks = split(NOTE, 0);
        let at = |b: Option<&Block>| b.map(|b| b.content(NOTE).to_string());
        let tail = blocks[5].range.end;
        assert_eq!(
            at(next_text(&blocks, tail)).as_deref(),
            Some("last para\nno newline")
        );
        assert_eq!(
            at(prev_text(&blocks, blocks[7].range.start)).as_deref(),
            Some("tail")
        );
        assert_eq!(at(prev_text(&blocks, blocks[1].range.start)), None);
        assert!(next_text(&blocks, NOTE.len()).is_none());
        assert_eq!(block_at(&blocks, NOTE.len()), Some(7));
    }

    #[test]
    fn the_tail_pad_makes_a_blank_line() {
        assert_eq!(tail_pad(""), "");
        assert_eq!(tail_pad("a"), "\n\n");
        assert_eq!(tail_pad("a\n"), "\n");
        assert_eq!(tail_pad("a\n\n"), "");
    }
}
