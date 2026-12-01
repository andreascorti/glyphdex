//! The pure core of the live preview editor (ADR 0009): no UI types, so the
//! caret-jumping class of bugs is caught by unit tests, not by eye.
//!
//! - [`complete`]: where completion applies and what accepting does.
//! - [`buffer`]: the text, the selection and undo/redo with grouping.
//! - [`markdown`]: per line, what the line is and which source ranges are
//!   styled, hidden or replaced when the caret is elsewhere.
//! - [`display_map`]: the mapping between source offsets and what is shown.
//! - [`blocks`]: fenced code, tables, callouts and images, parsed from the source.
//! - [`highlight`]: a small tokenizer for fenced code.
//! - [`format`]: Cmd+B, Cmd+I, headings and the toolbar commands as pure edits.
//! - [`lists`]: Enter, Backspace and Tab in lists and quotes.
//! - [`motions`]: character, word and line movement over the source.

pub mod blocks;
pub mod buffer;
pub mod complete;
pub mod display_map;
pub mod find;
pub mod format;
pub mod highlight;
pub mod lists;
pub mod markdown;
pub mod motions;
