# baseline requirements

The unglamorous but MVP-blocking basics, so the MVP definition is honest. Functional behaviors taken from Obsidian and the GitHub editor where they apply.

## Vault and file operations

- Open a folder as a vault. Files are the source of truth.
- File tree in a left pane: create, rename, move (drag or command), delete notes and folders.
- A note is a `.md` file; creating one is creating a file.
- External change handling: a file-watcher detects edits made by another app (or an agent) and reloads; if the note is open and dirty, warn rather than clobber (Obsidian-style conflict handling).
- Crash safety / file recovery: periodic recovery snapshots so an unsaved note survives a crash (Obsidian has this; the user had it enabled).

## Save model

- Autosave by default (Obsidian behavior): edits persist to disk continuously, no explicit save needed.
- Writes are atomic (write-temp-then-rename) so a crash never leaves a half-written note.

## Undo/redo

- One unified undo/redo stack per note spanning text and canvas edits (ED5).
- Standard shortcuts; redo after undo; stack cleared sensibly on note switch.

## Keyboard and navigation

- Quick switcher (Nucleo) to jump to a note by title (S2).
- Global content search (FTS5) with results and snippets (S1).
- Command palette for actions (Obsidian/GitHub-style), keyboard-first.
- Core formatting and navigation shortcuts; shortcuts are listed in-app.

## Appearance and layout

- Light and dark themes, following the OS by default.
- Resizable panes: file tree, editor, and side panels (backlinks, search, outline).
- Tabs or a single-pane history (at least back/forward navigation). Split panes are a nice-to-have, not MVP.
- An outline panel for the current note (heading list), used in the vault.

## Settings

- Preferences stored per vault and/or globally in a plain config file (owned, portable, matches the local-first principle).
- Configurable: theme, default editing mode (live/source), Home note, vault path, hotkeys (hotkey editing can be post-MVP).

## Explicitly not MVP

- Sync, collaboration, mobile, publishing.
- Hover link previews, unlinked mentions, drag-to-reorder blocks, split panes, hotkey remapping UI.
- Graph view (links and backlinks are MVP; the visual graph is post-MVP).

## Decisions

| id | decision |
|---|---|
| R1 | Vault = a folder of `.md` files; full file-tree CRUD; file-watcher reloads external changes with dirty-conflict warning |
| R2 | Autosave by default; atomic writes; crash-recovery snapshots |
| R3 | Unified per-note undo/redo across text and canvas |
| R4 | Quick switcher + global search + command palette, keyboard-first |
| R5 | Light/dark themes following the OS; resizable panes; outline panel; back/forward history |
| R6 | Preferences in a plain per-vault/global config file |
