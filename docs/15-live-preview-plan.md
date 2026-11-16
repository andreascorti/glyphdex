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
| 0 spike (3 days) | element renders a real note with hidden markers and sized headings; caret, typing, IME, backspace; display map with tests | typing in `AI in Design Factory.md` looks live and saves byte-correct text; go or no-go |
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

- **Phase 0: go.** `crates/glyphdex-live` (pure: buffer, undo, markdown line analysis, display map, motions) and `crates/glyphdex-app/src/live_editor/` (GPUI element, input handler) render a real note with hidden markers and sized headings. Headless tests type through the input path, compose with the IME handler and check saved bytes. See ADR 0009.
- **Phase 1: done except as listed.** Selection (keys, shift+click, drag, double and triple click), word and line moves, undo/redo with grouping, copy/cut/paste, select all, wheel scrolling with the caret kept in view, visible-line layout. Missing: drag-to-scroll past the viewport edge, Page Up/Down, caret blink.
- **Wiring:** Live is the new editor, `blocks` is the old one ("Live (blocks, old)" in Settings), Source is unchanged. The block editor goes after phase 2.
- **Known limits:** inline syntax is parsed per line (bold across a line break stays raw); wrapped list items have no hanging indent; checkboxes and bullets are glyphs, not clickable; tables show raw; the scroll extent is approximate until every line has been measured (a few frames after opening).
