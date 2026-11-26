# ADR 0014: Find and replace in a note

Status: accepted

> Naming note: the views are now called Read (was Preview), Edit (was Live / Live preview) and Markdown (was Source) in the UI. This text keeps the original names; code identifiers and config values (`live`, `source`) are unchanged.

## Context

Cmd+F had no meaning in a note. The Source editor's own search panel is off (the input is not `searchable`), the Live editor is our own element, and the Preview is a read-only rendered text view. One feature has to work in all three and look the same.

## Decision

One bar at the top right of the note area (`workspace/find_view.rs`), driven by pure logic in `glyphdex_live::find` (match finding, case, whole word, regex, `$1` expansion, splicing the edits; unit tested).

- **Preview** searches the rendered text, the string the text view copies, so markdown markers, link targets and fence lines are not text and never match. Matches are painted with the text view's range highlights and the current one is revealed through `reveal_range` and `on_reveal` (it scrolls the note's own scroll handle). The text view state is now owned by the workspace instead of being keyed by note id.
- **Live editor** searches the note source and keeps the matches that show as text when no line is being edited (`LiveEditor::visible_matches`, built on the same display map that renders the lines). The editor paints them under the text and centres the current one.
- **Source editor** searches the source (everything counts) and paints range decorations; the current match is also the selection, which scrolls it into view.
- **Replace** exists in the two editors. Replace replaces the current match and moves on. Replace all is one replacement from the first match to the last (`find::splice`), so it is one undo step and does not move the scroll. **Replace all changes exactly the matches the bar counts**, in every view: the "n of m" is what it will change. `$1` and `${name}` expand only with the regular expression toggle on, by the `regex` crate's rules: `$1abc` is the group named `1abc` (empty), so write `${1}abc`; `$$` is a dollar sign. A replace whose ranges went stale is refused (`splice` checks bounds and char boundaries) and changes nothing.
- **Keys.** Cmd+F opens (a selection of one line is the query), Enter / Shift+Enter and Cmd+G / Cmd+Shift+G step, Esc closes and gives focus back, Cmd+Opt+F opens the replace row. In the Live editor Cmd+Opt+F still formats a table when the caret is in one, and opens replace otherwise. In Preview the replace chevron and Cmd+Opt+F are live: they switch the note to the configured edit mode (as Cmd+E does), keep the query, options and current match, open the replace row and focus the bar, without scrolling. The same commands are in the Edit menu and the Cmd+K palette.

## Limits

- In the Live editor a line being edited shows its source, so a match in its hidden syntax is visible there but not counted. Replace all in the Live editor therefore leaves those matches alone, while in the Source editor everything is counted and replaced. Closing the bar or switching view clears the highlights in all three views.
- Matches inside tables, callouts and images of the Live editor are counted by their source text; the editor paints them only where it lays that text out.
- Matches in the Preview that fall in inline objects (drawings, images) are not painted.
- The bar does not exist in the legacy Blocks flavour.
- At most 20,000 matches are kept, so a pattern like `.` cannot freeze the UI.
