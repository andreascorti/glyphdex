# links and backlinks

A core feature (550 `[[wikilinks]]` in the vault) that was unspecified. Functional behaviors taken from Obsidian, which does this well.

## Wikilinks

- `[[Note title]]` links to a note by title. `[[Note title|alias]]` renders the alias.
- `[[Note title#heading]]` links to a heading within a note.
- Standard markdown links `[text](url)` and `[text](relative/path.md)` also work (GitHub behavior).

## Autocomplete (from Obsidian)

- Typing `[[` opens a completion popup of note titles, filtered as you type (fuzzy, reuses the Nucleo matcher from S2).
- Headings offered after `#` inside a link.
- Enter inserts the link; the popup is keyboard-navigable.

## Navigation

- Click or keyboard-activate a link to open the target note.
- Hover preview of the target (Obsidian page-preview) is a nice-to-have, not MVP-blocking.
- Unresolved links (target does not exist) render visibly distinct; activating one creates the note.

## Backlinks (from Obsidian)

- A backlinks panel for the current note lists every note that links to it, with context (the line/snippet around the link).
- Backlinks are computed from the SQLite index (links are indexed per note, see S1), so the panel is a query, not a scan.
- Unlinked mentions (other notes containing this note's title as plain text) are a nice-to-have, not MVP.

## Rename updates links (from Obsidian)

- Renaming a note updates every `[[wikilink]]` that points to it across the vault, automatically.
- This is an index-driven bulk edit: find all referencing notes from the index, rewrite the link text, save. It must be atomic/safe (no partial rename) and covered by the unified undo where feasible.
- Moving a note between folders does not break wikilinks (they resolve by title, not path), but any path-style markdown links are updated.

## Interaction with canvas blocks

Text inside a canvas can contain a note title but is not a live wikilink in MVP (canvas text is drawing content, not markdown). Making in-canvas text link-aware is post-MVP.

## Decisions

| id | decision |
|---|---|
| LN1 | Wikilinks `[[title]]`, `[[title\|alias]]`, `[[title#heading]]`, plus standard markdown links |
| LN2 | `[[` autocomplete popup over note titles (reuses Nucleo), keyboard-navigable |
| LN3 | Click/keyboard navigation; unresolved link creates the note on activation |
| LN4 | Backlinks panel driven by the SQLite link index, with surrounding context |
| LN5 | Rename updates all referencing wikilinks atomically across the vault |
| LN6 | Links resolve by title (folder moves do not break them); path-style links updated on move |
