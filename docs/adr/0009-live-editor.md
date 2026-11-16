# ADR 0009: Own live preview editor on GPUI primitives

Status: accepted (phase 0 gate passed)
Date: 2026-11-16

## Context

ADR 0008 chose block editing because gpui-component 0.9.1 cannot hide syntax, size headings per line or host widgets in an editor (docs/15). The result is not live: the unit is the block. `docs/15-live-preview-plan.md` approved building the editor ourselves.

## Decision

One continuous editor over the note's markdown source, in two layers:

- `glyphdex-live` (no GPUI): `buffer` (text, selection, undo groups), `markdown` (per line kind, styled spans, hidden ranges, glyphs; `scan` is cheap, `spec` analyses one line), `display_map` (source/display mapping and caret stops), `motions`.
- `live_editor` (GPUI): owns the buffer, implements `EntityInputHandler` (typing, IME marked text, `bounds_for_range`), shapes each visible line at its own size with `window.text_system()`, wraps to the pane, paints text, selection, caret, rules and block backgrounds.

Rules that keep the caret honest:

- A line is active (shown raw, markers dimmed) when the selection touches it; fenced blocks and tables are active as a unit.
- The caret is only ever at the edges of hidden syntax. Where several source offsets share one display offset, the line start and end take the outermost one (after `# `, after a closing `**`), elsewhere the first.
- Vertical moves and clicks resolve against the rendered layout of the target line, then the line turns raw; the char under the caret does not change (tested).
- The text stays the single source of truth. The workspace feeds `LiveEvent::Changed` into `Session` through `on_editor_change` with the drawing payload hidden by `edit_view`, like Source. Loading never emits.
- Shaped lines are cached by (line text, state, active, width, theme, composition), with line-relative offsets so equal lines share an entry.

`EditMode::Live` is the new editor, `EditMode::Blocks` the old one (kept until phase 2), `EditMode::Source` unchanged.

## Consequences

- We own caret, selection, IME and undo for the Live flavour; the pure crate carries the tests.
- Inline syntax is per line; the scroll extent is approximate until lines are measured.
- Markdown behaviour (list continuation, indent, clickable checkboxes and links) is phase 2.
