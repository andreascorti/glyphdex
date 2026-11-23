# ADR 0009: Own live preview editor on GPUI primitives

Status: accepted (phase 0 gate passed)
Date: 2026-11-16

## Context

ADR 0008 chose block editing because gpui-component 0.9.1 cannot hide syntax, size headings per line or host widgets in an editor (`../history/15-live-preview-plan.md`). The result is not live: the unit is the block. `../history/15-live-preview-plan.md` approved building the editor ourselves.

## Decision

One continuous editor over the note's markdown source, in two layers:

- `glyphdex-live` (no GPUI): `buffer` (text, selection, undo groups), `markdown` (`scan` is cheap; `paragraph` and `analyze_run` give per line kind, styled spans, hidden ranges, glyphs and links, parsing inline syntax over the whole paragraph), `display_map` (source/display mapping and caret stops), `lists` (Enter, Backspace, Tab as pure edits), `motions`.
- `live_editor` (GPUI): owns the buffer, implements `EntityInputHandler` (typing, IME marked text, `bounds_for_range`), shapes each visible line at its own size with `window.text_system()`, wraps to the pane, paints text, selection, caret, rules and block backgrounds.

Rules that keep the caret honest:

- A line is active (shown raw, markers dimmed) when the selection touches it; fenced blocks and tables are active as a unit.
- The caret is only ever at the edges of hidden syntax. Where several source offsets share one display offset, the line start and end take the outermost one (after `# `, after a closing `**`), elsewhere the first.
- Vertical moves and clicks resolve against the rendered layout of the target line, then the line turns raw; the char under the caret does not change (tested).
- The text stays the single source of truth. The workspace feeds `LiveEvent::Changed` into `Session` through `on_editor_change` with the drawing payload hidden by `edit_view`, like Source. Loading never emits.
- Shaped lines are cached by (paragraph text, line, active, width, theme, composition), with line-relative offsets so equal lines share an entry. Each line has a slot (measured height, shaped layout); an edit replaces the slots of the lines it touched and their paragraph and keeps the rest, so a keystroke costs the lines around the caret, not the note.
- A list item hangs: its marker is shaped apart and the text wraps at the width left of it.
- Links are hit-tested in display offsets (the markers around a rendered link are hidden, so the caret stop of a click on its first letter lies before them).
- Drag selection listens at the window, so it keeps working outside the editor; a frame loop scrolls while the pointer is past an edge.

`EditMode::Live` is the new editor, `EditMode::Blocks` the old one (kept until phase 2), `EditMode::Source` unchanged.

## Consequences

- We own caret, selection, IME and undo for the Live flavour; the pure crate carries the tests.
- The scroll extent is approximate until lines are measured.
- Bullet glyphs by depth guess the nesting from the indentation (tab, or 1-4 / 5-8 spaces per level).

## Blocks (phase 3)

A block is a unit of lines the scanner already knows (`glyphdex-live::markdown::scan`): a fenced code block, a GFM table (header, delimiter row, rows), an Obsidian callout (`> [!type]` and the quote lines after it). Drawings (`{canvas: id}`), images and embeds are single lines. The rule is the one of every other line: a unit is drawn when the selection does not touch it, raw (styled, markers dimmed) when it does, and a selection that spans several lines makes everything in it raw.

- **One continuous editor.** A drawn block is the layout of the FIRST line of its unit; the other lines of the unit take no room (height 0). Heights, scrolling, hit testing and selection are the same as for any line. `block_layout.rs` lays out code, tables and callouts into parts (quads and shaped text, each text knowing the source offset of its display offset 0), cached with the unit by (source text, width, theme, fold state). Only the part inside the viewport is painted.
- **The caret never jumps.** A click in a drawn block maps to the source position under the pointer (code: the line and column; table: the cell; callout: the body line), the block turns raw, and the text is unchanged. Down and Up enter a block at its first / last content line (code: not on the fence; table: header / last row); inside a raw block they move line by line.
- **Drawings** are painted by `canvas::paint_scene` from the note's scenes (reloaded when the note changes), scaled to the pane (`MAX_CANVAS_WIDTH`), with Edit and Delete as real buttons over the line. The caret never sits in a drawing: arrows and Up/Down step over it as one unit; Backspace right after it and Delete right before it ask (`confirm_delete_drawing`) instead of eating the placeholder. Double click opens the canvas.
- **Code** uses a hand-written tokenizer (`glyphdex-live::highlight`: rust, ts/js, json, yaml/toml, bash, python, sql, html/xml, css, md), not gpui-component's highlighter: that one needs a tree-sitter grammar per language and an async parse loop, which does not fit a block painted in one go. Lines wrap, indentation is kept. A copy button shows while the pointer is over the block.
- **Tables** size columns to their content and shrink them to the pane (cells wrap); alignment comes from the delimiter row; cells are inline-only text (a cell `# x` is text). Tab / Shift+Tab move between cells in a raw table, Cmd+Alt+F pads the pipes on request. The table is never reformatted by itself.
- **Callouts** map the Obsidian types and aliases to five theme colours (blue, green, amber, red, grey); `+` / `-` set the default fold state, a click on the title toggles it for the session (not saved in the note).
- **Images** (`![[name.png|300]]`, `![alt](path)`) resolve in `images.rs`: a path relative to the note, then the dex root, else the shallowest file of that name; nothing outside the dex. They load through gpui's asset cache (the editor redraws when a file arrives), are drawn at natural size capped to the pane, `|width` honoured. A missing file, a remote address and `![[Note]]` are muted one-line placeholders; nothing is fetched.
- **Volatile lines.** Drawings and images are shaped again every frame they are visible (a file may finish loading); everything else is cached.

Limits: an inline image in the middle of a paragraph shows its source; the SVG size is the rasterised size; deleting a selection that contains a drawing line does not ask (only the Backspace / Delete next to it does).
