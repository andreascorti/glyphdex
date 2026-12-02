# live preview: plan for the real thing

The shipped Live mode (ADR 0008) edits one block at a time: click a paragraph and it turns into raw markdown in a text area. It is not live. This plan replaces it with Obsidian-style live preview: one continuous editor where markdown syntax is hidden everywhere except on the line the caret is on, headings are large, checkboxes and drawings sit in the text.

## Why we have to build it

Checked in the gpui-component 0.9.1 sources (2026-11-16):

| need | what the editor offers | enough? |
|---|---|---|
| hide `**`, `#`, `[[ ]]` off the caret line | folds hide whole lines only (`FoldRange { start_line, end_line }`) | no |
| | inline tokens replace a range but always render a non-empty pill | no |
| bigger headings | decorations set colour, weight, style, background, underline, no size | no |
| checkbox / drawing widgets in the text | none | no |

Forking the component's editor means owning about 17k lines (`base/state.rs` alone is 13k) and diverging from upstream. Asking upstream for conceal and per-line size is worth filing, but we cannot wait on it.

So: a focused `LiveEditor` element of our own, on GPUI primitives that are solid and already used by the component itself: text shaping and wrapping (`window.text_system()`), the platform input handler for typing and IME (`EntityInputHandler`), and painting. Source mode keeps the component's `Editor`.

## Design

- **One source of truth:** the note's markdown text (the drawing payload stays hidden through `edit_view`, saves go through `Session` as today). The editor never stores a second model.
- **Line styling:** a markdown pass (pulldown-cmark, already a dependency) turns each source line into styled runs plus "hidden" ranges and widgets. Lines the caret or selection touch are shown raw; all others are rendered. Code fences and tables count as one unit.
- **Display map:** per line, a mapping between source byte offsets and display x positions that skips hidden ranges. Caret, selection, mouse hits and up/down movement all go through it. This is the heart of the work and is pure Rust, unit tested.
- **Layout:** each line is shaped at its own size (headings 1.6 to 1.1 em) and wrapped to the pane width. Only visible lines are laid out; layouts are cached by (line text, active, width).
- **Widgets:** task checkbox (click toggles), bullet and number glyphs, horizontal rule, `{canvas: id}` as a drawing block with Edit and Delete, later images and callouts.

## Phases

| phase | scope | done when |
|---|---|---|
| 0 spike (3 days) | element renders a real note with hidden markers and sized headings; caret, typing, IME, backspace; display map with tests | typing in `AI in Design Systems.md` looks live and saves byte-correct text; go or no-go |
| 1 editor basics (1 week) | selection (shift and mouse drag, double and triple click), word and line moves, undo/redo with grouping, copy/cut/paste, select all, scrolling, visible-line layout | all keyboard and mouse basics behave like a normal text editor; a 15 KB note types without lag |
| 2 markdown behaviour (4 days) | Enter continues lists, tasks and quotes (numbers increment), Enter on an empty item ends the list, Tab and Shift+Tab indent, click toggles tasks, Cmd+click opens links and wikilinks | the Obsidian list and task habits work |
| 3 blocks (4 days) | drawings inline with Edit and Delete, code blocks with highlighting, tables rendered off the caret, callouts, embeds when image support lands | a converted Obsidian note reads like Obsidian |
| 4 polish (3 days) | caret blink, IME window placement, selection colours in both themes, find (Cmd+F), accessibility labels | daily use without surprises |

Total: about 4 weeks of focused work. The block-editing Live mode stays as the fallback until phase 2 passes, then it is removed.

## Risks

- **IME and macOS text input:** the platform handler works, but composing (accents, Japanese) needs careful offset mapping. Covered in the spike.
- **Display map bugs** (caret jumping when markers hide): contained by testing it as pure code before any UI.
- **Performance on long notes:** visible-line layout and caching from phase 1, measured on the largest real notes.

## Not in scope

Collaborative editing, spell check, vim mode.

## Status (2026-11-16, branch `feat-live-editor`)

- **Phase 0: go.** `crates/glyphdex-live` (pure: buffer, undo, markdown line analysis, display map, list rules, motions) and `crates/glyphdex-app/src/live_editor/` (GPUI element, input handler). See ADR 0009.
- **Phase 1: done.** Selection (keys, shift+click, drag, double and triple click), word and line moves, undo/redo with grouping, copy/cut/paste, select all, wheel scrolling, Page Up/Down, drag past the edge scrolls, caret blink (solid while typing, still when the window is inactive).
- **Phase 2: done.** Enter continues lists, tasks (new ones unchecked), numbers (incrementing) and quotes, keeping indentation and the file's line ending; Enter on an empty item ends the list; Backspace right after a marker removes it; Tab and Shift+Tab indent and outdent the item or the selected lines (the unit follows the note: tab, or the smallest indentation its nested items use, else 2 spaces); wrapped items hang. Clicking a rendered checkbox ticks it with the Preview's done-date convention (`task_edit`), one undo step. Cmd+click opens a wikilink's note or a web address (hand cursor while Cmd is over a link). Inline syntax is parsed per paragraph, so bold or code across a line break is hidden correctly.
- **Performance:** a keystroke re-analyses the lines it touches and their paragraph (slots survive edits); blocks are laid out once and only the visible part of a block is painted. Debug test harness, steady state, same session as the Source editor: 7.7 ms on a 52 KB synthetic note (Source 7.9), 8.2 ms on the 11 KB `Generic tasks.md` (Source 10.6), 9.1 ms on a 49 KB note with a 400-row table, a callout and an 800-line code block typed in below them (Source 9.1). The harness itself costs about 6 ms.
- **Phase 3: done** (see ADR 0009, Blocks). Drawings, fenced code, tables, callouts and images draw rendered when the caret is outside them and raw when it is inside; drawings have Edit / Delete buttons and a double click; code has a language label, highlighting and a copy button; tables are a grid (alignment, bold header); callouts are tinted boxes with an icon, a title and fold markers (click the title to fold); images resolve like Obsidian (note folder, dex root, else by name, shallowest first) and honour `|width`. Cmd+Alt+F formats a raw table on request. Not in this phase: mermaid, math, footnotes, embeds of other notes (drawn as a muted `embed: Name` line), editing inside a rendered table, remote images (drawn as a muted line with the alt text).
- **Wiring:** Live is the new editor, `blocks` is the old one ("Live (blocks, old)" in Settings), Source is unchanged. The block editor goes after the next phase.
- **Known limits:** bullets are glyphs, not clickable; a note with one huge line (100 KB of embedded data) was not measured for typing speed; markdown lazy continuation after a quote is not joined; reference-style links (`[a][b]`) are not links.
- **Autocomplete (branch `feat-autocomplete`, ADR 0010):** popups for `[[` (notes, by title with the folder dimmed, recent first), `[[Note#` and `[[#` (headings), `![[` (images with a thumbnail, drawings, notes), `[text](` (relative paths), `#tag`, `> [!` (callout types), the language after an opening fence, dates after a task emoji and the front matter `tags:` list; in the Live editor and the Source editor, on by default, with a switch in Settings. Never in fenced or inline code. Accepting is one undo step; the closing `]]` is added or not doubled.
