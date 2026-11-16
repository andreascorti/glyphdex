# ADR 0008: Live preview is block editing on the existing editor stack

Status: accepted
Date: 2026-11-16

## Context

Edit today is raw markdown (`Editor`). The ask is Obsidian's Live Preview as a second flavour: the note looks rendered while you edit, the syntax shows where the caret is. Source stays, Live preview becomes the default, Cmd+E opens the last-used flavour (saved in `config.json` as `edit_mode`).

## What gpui-component 0.9.1 offers (read in the crate sources)

- `TextDecoration` is a `HighlightStyle` over a byte range: colour, weight, italic, background, underline. No font size, no hiding or zero-width text, so `#`, `**` and `[[` cannot be concealed and headings cannot get bigger. `RangeDecoration` only paints frames/fills.
- `InlineToken` replaces a range with one atomic element; it models mentions, not styled spans, and its text must equal the source range.
- `text::editor_host` lets an external editor render a block tree with per-leaf geometry. It is a rendering seam: caret, selection, IME and undo would all be ours (the multi-week cost ADR 0007 avoided).
- `TextView` renders markdown (our `CanvasPlugin` included), `Textarea` is an auto-growing multi-line input with IME, undo and selection.

## Options

a. Decorated source editor (Obsidian's model). Not feasible at good quality: markers can only be dimmed, not hidden, and there is no heading size, no bullets or checkboxes, no inline drawing widget. It would be syntax highlighting, not a preview.
b. Block editing. The body is cut into blocks (paragraph, list, heading, fenced code, drawing line). Every block renders with `TextView` and the same plugin, links and checkboxes as Preview. Clicking a block swaps that one block for a `Textarea` with its markdown; arrows, Enter and typing are the text area's.
c. Own editor on `editor_host`. Best result, but a text editor to write and maintain.

## Decision

b. It reuses the renderer and the input we already trust, keeps drawings rendered with Edit / Delete, and is robust.

Mechanics (`live_preview.rs`, `workspace/live_view.rs`): block ranges tile the body exactly. The edited text is `prefix + block + suffix` pushed straight into `Session`, so autosave, atomic write and conflict refusal are unchanged, and the frontmatter (with the `canvases:` payload) is never shown or touched. Opening a block or switching flavour writes nothing until the text really differs. Esc leaves to Preview; Up / Down at the first / last row move to the neighbouring text block (drawings are skipped); clicking below the text edits the end of the note, or starts a new paragraph after a trailing drawing.

## Consequences / limits vs Obsidian

- The unit is the block, not the line: the whole paragraph or list shows its markers while the caret is in it, and a big list is one block.
- Clicking puts the caret at the end of the block (no click-to-offset mapping yet); Backspace at a block start does not merge blocks; Enter does not continue lists.
- The frontmatter is not editable in Live (use Source); a `{canvas: id}` line is edited only through its drawing buttons.
- The editing block uses the text area's (smaller) font, not the rendered type size.
- Switching flavour keeps text and caret (the caret goes to the block holding it).
