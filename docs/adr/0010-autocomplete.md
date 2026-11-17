# ADR 0010: Smart completion in both editors

Status: accepted
Date: 2026-11-17

## Context

Typing a link in Glyphdex meant knowing the exact title. Obsidian completes `[[`, headings, embeds, tags and more. The two editors share nothing else (the Live editor is ours, the Source editor is gpui-component's `Editor`), so the question was how to get one behaviour in both.

## Decision

Three layers, so the rules are tested once:

1. **Pure core** (`glyphdex-live::complete`, no GPUI). `context_at(text, caret)` says what is being completed (a note, a heading of a note, an embed, a link destination, a tag, a callout type, a fence language, a date, a front matter tag), the byte range of the typed query and the query. `apply(text, ctx, candidate)` gives the edit: it adds the closing `]]` / `)` / `]`, does not double one that is already there, keeps a `|alias` or `#heading` that follows the caret, wraps a path with spaces in `<...>` for markdown links, and returns the caret. Also the candidates that need no dex: dates (with an injected "today"), callout types and aliases, fence languages, headings of a text.
2. **Candidates and ranking** (`glyphdex-app::completion`). `DexIndex` is an in-memory snapshot (note paths and titles with mtimes, tags with counts from `Index::all_tags`, attachment files found by one walk of the dex, headings of other notes read lazily on a thread and cached by (path, mtime)). It follows `refresh_home` (every scan and save). Ranking: title prefix, then fuzzy title, then fuzzy path (nucleo, as the palette), ties by recency then alphabetical, at most 8 results. A title shared by two notes is inserted as its path. Scores are computed without collecting letters; the matched letters are computed for the 8 shown.
3. **One popup per editor.**
   - Live editor: a popup painted under the caret (above near the bottom), which never takes focus. Up/Down move, Enter or Tab accept, Esc closes (and keeps it closed for that link), clicking a row accepts. It opens only on typing and Backspace, never on moving the caret, undo or paste, and not while an IME composition is open. Accepting is one buffer edit of kind "other", so one Cmd+Z gives back what was typed.
   - Source editor: gpui-component's `CompletionProvider`, with the same context and candidates; the replacement is an LSP text edit, so the `]]` that exists is replaced rather than doubled. The component leaves Enter marked as not handled after accepting, which would also insert a line break; the workspace routes Enter to the open menu and stops it.

Never inside fenced code or inline code, an escaped `\[[`, or the alias part of a link; the only trigger inside a fence is the language after the opening fence itself. `[[a|` is free text.

The setting `autocomplete` (default on) is in `config.json` (unknown keys are kept as before) and in Settings; off means no popup and Enter is a plain Enter.

## Consequences

- Lookups are in memory: under 1 ms for 700 notes in a release build; the popup costs about 2 ms per keystroke in the debug test harness.
- The Source menu is the component's: its row layout and match highlighting differ from the Live popup (its highlight needs the query the component gives it, which is only what was typed since the menu opened).
- Block ids (`[[Note#^`), alias text and priority emoji are not completed. Remote images are not looked up.
- Headings of another note appear one keystroke after the first read (the read is on a thread).
