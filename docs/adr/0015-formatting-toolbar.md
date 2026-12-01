# ADR 0015: Formatting toolbar in Edit mode

Status: accepted

## Context

Edit mode hides Markdown signs on the lines you are not on, but a writer still had to know the syntax to make a list, a link or a table. People who do not know Markdown could not format a note.

## Decision

- **Two surfaces, Edit (live) mode only.** A fixed bar under the tabs, and a floating bar that appears over a text selection. Read mode and Markdown mode show neither: Markdown is the advanced mode.
- **Same commands as the shortcuts.** Every button is one `FormatCmd` on the live editor, applied as one `TextEdit`, so it is one undo step. The edits are pure functions in `glyphdex_live::format`, unit tested without a window.
- **Active state.** `active_formats(text, selection)` reads the line and the inline styles at the caret. Buttons highlight for it and the heading dropdown shows the level. The result is cached per text revision and selection.
- **Narrow windows.** The fixed bar moves the insert group, then the block group, then the list group into a More menu as the room shrinks.
- **Link.** A panel under the bar with the address and the text, filled from the link under the caret or the selection, with Remove link. Shortcut Cmd+Shift+K, because Cmd+K is the palette. A link to a note inserts `[[]]` and opens the existing note completion.
- **Table size.** A menu of preset sizes, not a drag grid.
- **Mermaid** inserts a fenced `mermaid` block. Glyphdex shows it as code, not as a diagram.
- **Setting.** `format_toolbar` in `config.json`, on by default, written only when off. Settings has "Show formatting toolbar", the setup wizard asks the same on its Appearance step, and the palette has a toggle. The wizard only writes `config.json`, never a note. The shortcuts and the link panel work when the toolbar is off.
- **Tour.** A step "Formatting toolbar" outlines the bar on the example note, and shows it for that step even when the setting hides it.

## Consequences

- No new dependency. Icons come from the Lucide set already bundled.
- The floating bar needs the editor's last painted layout, so it can trail one frame behind a scroll.
- Numbering of ADRs: 0014 is used twice on main already; this one takes 0015.
