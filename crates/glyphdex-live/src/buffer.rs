//! The editor text, its selection and undo / redo with grouping.
//!
//! All offsets are UTF-8 byte offsets on char boundaries. Every edit is a
//! byte-range replacement, so the app can mirror it into the session.

use std::ops::Range;

/// A pause longer than this starts a new undo group.
pub const GROUP_PAUSE_MS: u64 = 1000;

/// The selection: `anchor` stays, `head` is the caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }
}

/// What kind of edit this is: only typing and deleting coalesce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Delete,
    Other,
}

/// One replacement, as applied: `range` of the old text became `inserted` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub inserted: usize,
}

#[derive(Debug, Clone)]
struct Edit {
    at: usize,
    old: String,
    new: String,
}

#[derive(Debug, Clone)]
struct Group {
    edits: Vec<Edit>,
    before: Selection,
    after: Selection,
    kind: EditKind,
    at_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    text: String,
    sel: Selection,
    undo: Vec<Group>,
    redo: Vec<Group>,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn selection(&self) -> Selection {
        self.sel
    }

    pub fn slice(&self, r: Range<usize>) -> &str {
        &self.text[self.clamp_range(r)]
    }

    /// Replace the whole text (loading a note): history is dropped, the
    /// caret goes to the start.
    pub fn set_text(&mut self, text: &str) {
        self.text = text.to_string();
        self.sel = Selection::default();
        self.undo.clear();
        self.redo.clear();
    }

    fn clamp(&self, mut at: usize) -> usize {
        at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn clamp_range(&self, r: Range<usize>) -> Range<usize> {
        let (a, b) = (r.start.min(r.end), r.start.max(r.end));
        self.clamp(a)..self.clamp(b)
    }

    pub fn set_selection(&mut self, sel: Selection) {
        self.sel = Selection {
            anchor: self.clamp(sel.anchor),
            head: self.clamp(sel.head),
        };
    }

    fn apply(&mut self, at: usize, remove: usize, new: &str) {
        self.text.replace_range(at..at + remove, new);
    }

    /// Replace `range` with `text`; the caret ends after the new text.
    /// `now_ms` is any monotonic clock, passed in so grouping is testable.
    pub fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        now_ms: u64,
    ) -> Change {
        let range = self.clamp_range(range);
        let before = self.sel;
        let edit = Edit {
            at: range.start,
            old: self.text[range.clone()].to_string(),
            new: text.to_string(),
        };
        self.apply(range.start, range.len(), text);
        let after = Selection::caret(range.start + text.len());
        self.sel = after;
        self.redo.clear();
        let coalesce = matches!(kind, EditKind::Typing | EditKind::Delete)
            && self.undo.last().is_some_and(|g| {
                g.kind == kind
                    && now_ms.saturating_sub(g.at_ms) <= GROUP_PAUSE_MS
                    && g.after == before
                    && before.is_empty()
                    && (range.end == before.head || range.start == before.head)
            });
        if coalesce {
            let g = self.undo.last_mut().expect("checked above");
            g.edits.push(edit);
            g.after = after;
            g.at_ms = now_ms;
        } else {
            self.undo.push(Group {
                edits: vec![edit],
                before,
                after,
                kind,
                at_ms: now_ms,
            });
        }
        Change {
            range,
            inserted: text.len(),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undo one group; the changes made, in the order applied.
    pub fn undo(&mut self) -> Option<Vec<Change>> {
        let g = self.undo.pop()?;
        let mut changes = Vec::new();
        for e in g.edits.iter().rev() {
            self.apply(e.at, e.new.len(), &e.old);
            changes.push(Change {
                range: e.at..e.at + e.new.len(),
                inserted: e.old.len(),
            });
        }
        self.sel = g.before;
        self.redo.push(g);
        Some(changes)
    }

    pub fn redo(&mut self) -> Option<Vec<Change>> {
        let g = self.redo.pop()?;
        let mut changes = Vec::new();
        for e in &g.edits {
            self.apply(e.at, e.old.len(), &e.new);
            changes.push(Change {
                range: e.at..e.at + e.old.len(),
                inserted: e.new.len(),
            });
        }
        self.sel = g.after;
        self.undo.push(g);
        Some(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_at_end(b: &mut Buffer, s: &str, t: u64) {
        let at = b.len();
        b.replace(at..at, s, EditKind::Typing, t);
    }

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        let mut b = Buffer::new("");
        for (i, c) in "hello".chars().enumerate() {
            type_at_end(&mut b, &c.to_string(), 100 * i as u64);
        }
        assert_eq!(b.text(), "hello");
        assert!(b.undo().is_some());
        assert_eq!(b.text(), "");
        assert!(!b.can_undo());
        b.redo();
        assert_eq!(b.text(), "hello");
        assert_eq!(b.selection(), Selection::caret(5));
    }

    #[test]
    fn a_pause_starts_a_new_group() {
        let mut b = Buffer::new("");
        type_at_end(&mut b, "a", 0);
        type_at_end(&mut b, "b", 500);
        type_at_end(&mut b, "c", 500 + GROUP_PAUSE_MS + 1);
        b.undo();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn a_caret_jump_starts_a_new_group() {
        let mut b = Buffer::new("");
        type_at_end(&mut b, "ab", 0);
        b.set_selection(Selection::caret(0));
        b.replace(0..0, "x", EditKind::Typing, 10);
        assert_eq!(b.text(), "xab");
        b.undo();
        assert_eq!(b.text(), "ab");
        assert_eq!(b.selection(), Selection::caret(0));
        b.undo();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn a_different_kind_starts_a_new_group() {
        let mut b = Buffer::new("");
        type_at_end(&mut b, "ab", 0);
        b.replace(1..2, "", EditKind::Delete, 10);
        assert_eq!(b.text(), "a");
        b.replace(1..1, "\n", EditKind::Other, 20);
        b.undo();
        assert_eq!(b.text(), "a");
        b.undo();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn repeated_backspace_is_one_group() {
        let mut b = Buffer::new("hello");
        b.set_selection(Selection::caret(5));
        for i in (0..5).rev() {
            b.replace(i..i + 1, "", EditKind::Delete, 10);
        }
        assert_eq!(b.text(), "");
        b.undo();
        assert_eq!(b.text(), "hello");
        assert_eq!(b.selection(), Selection::caret(5));
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut b = Buffer::new("");
        type_at_end(&mut b, "a", 0);
        b.undo();
        assert!(b.can_redo());
        type_at_end(&mut b, "b", 5000);
        assert!(!b.can_redo());
        assert_eq!(b.text(), "b");
    }

    #[test]
    fn offsets_are_clamped_to_char_boundaries() {
        let mut b = Buffer::new("aé");
        b.set_selection(Selection {
            anchor: 2,
            head: 99,
        });
        assert_eq!(b.selection(), Selection { anchor: 1, head: 3 });
        b.replace(2..3, "x", EditKind::Other, 0);
        assert_eq!(b.text(), "ax");
    }

    #[test]
    fn set_text_resets_history() {
        let mut b = Buffer::new("a");
        b.replace(0..1, "b", EditKind::Other, 0);
        b.set_text("fresh");
        assert!(!b.can_undo() && !b.can_redo());
        assert_eq!(b.selection(), Selection::caret(0));
    }

    #[test]
    fn replacing_a_selection_round_trips() {
        let mut b = Buffer::new("one two three");
        b.replace(4..7, "2", EditKind::Other, 0);
        assert_eq!(b.text(), "one 2 three");
        b.undo();
        assert_eq!(b.text(), "one two three");
        b.redo();
        assert_eq!(b.text(), "one 2 three");
    }
}
