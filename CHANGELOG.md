# Changelog

All notable changes to Glyphdex are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the versions follow [Semantic Versioning](https://semver.org/).

Entries come from the git history and tags of `main`. Each release is cut by the release workflow, which commits `chore(release): vX.Y.Z` and tags it (see `docs/release.md`). Add new entries under Unreleased as work lands, and move them under the new version when a release is cut.

## [Unreleased]

### Added

- The source-available release plan, `docs/21-source-available-release-plan.md`.
- This changelog and the release runbook, `docs/release.md`.
- The source-available licence, FSL-1.1-ALv2 (Functional Source License, Apache 2.0 future licence), with the decision recorded in ADR 0018.
- Contributor and agent docs: `AGENTS.md`, `docs/development.md`, `CONTRIBUTING.md`, `SECURITY.md` and `CODE_OF_CONDUCT.md`.
- Third party notices in `THIRD_PARTY_NOTICES.md` and a licence check with `cargo deny check licenses`.

## [0.2.1] - 2026-12-02

### Changed

- The release workflow builds the DMGs on macOS 26 (Intel) and the Xcode 27 SDK (Apple silicon) runners (#20).

## [0.2.0] - 2026-12-01

### Added

- In app updates: a signed update manifest, a status bar chip and dialog with the release notes, an Updates section in Settings, and the update line in the menu bar helper (#17, ADR 0017).
- A formatting toolbar for Edit mode (#18, ADR 0016).
- A first run setup wizard and a guided tour (#10, ADR 0015).
- Find and replace with Cmd+F (#8, ADR 0014).
- A status bar with the save state, the review state and zoom controls in Read mode (#14).
- Discarding a new drawing so it never stays in the note (#12).
- A right click menu on tabs, Copy full path in the tab and note menus, and pinch zoom for note text in Read mode and for the drawing canvas (#13).
- Codex as an AI writing provider with a read only sandbox (#11).
- An outline toggle at the right end of the tabs row (#11).
- Download links for the DMGs on the GitHub Pages site (#19).

### Changed

- The view modes are renamed Read, Edit and Markdown (#8).
- The whole dex OKF export is removed from the Export menus (#15).
- Release builds upload only the DMG of the version being released (#6).

### Fixed

- Home accepts any due date for Inbox tasks, and tasks with two due markers can be edited again (#16).
- Edit mode shows drawings as Read mode does and re-reads them when the note changes (#13).
- A drawing in a narrow window keeps its aspect ratio, without a blank band, and invisible elements no longer widen a drawing's extent (#13).
- The scroll spy measures the note body where it is, and the section tooltip keeps drawing frames from its first frame (#11).
- A merge resolution that broke the command palette is repaired (dcd9ea5).

## [0.1.0] - 2026-11-25

### Added

- Archiving notes and folders in an Archive folder at the dex root, with Restore, an Archived badge in the note header and on search results (#3).
- A weekly update page written with the user's own AI CLI tool, with a deterministic weekly report, a `weekly_digest` MCP tool, a week picker and a Home link (#4, ADR 0013).
- The menu bar shows notes that need review in its title and menu, with icons that tell tasks and notes to review apart (#2).
- The release version is computed from conventional commits and the bump is committed by the workflow (#5).

### Fixed

- Code block lines keep their layout in the live editor, and Enter skips an idle language list (#2).

## [0.0.1] - 2026-11-24

First tagged release, built from the work of 2026-11-16 to 2026-11-24.

### Added

- A GPUI desktop app with a dex (a folder of Markdown notes), a folder tree, tabs per note with back and forward, a Cmd+K palette for notes, note text and commands, and light and dark themes with a sky blue palette.
- Notes parsed with byte faithful spans, Tasks plugin task syntax and wiki links, with backlinks, autosave with conflict refusal, atomic writes and a file watcher that follows outside changes.
- A SQLite FTS5 search index, sidebar search and search results that open in a new tab.
- A Home page with task agendas by due or scheduled date, filters, working checkboxes, generic tasks kept in a hidden Inbox file, and date completion when typing due, scheduled or start.
- Drawings stored in notes as Excalidraw scenes: an inline canvas, a canvas editor with undoable commands, binding, labels, copy and paste, colour picker, a zoom view, and text drawn in the bundled Fondamento font.
- An intent to canvas layered layout engine in `glyphdex-draw`.
- Export backends for Markdown with SVG, Confluence ADF and Copy for Confluence (HTML with PNG drawings on the clipboard).
- A live preview editor on GPUI primitives with lists, tasks, links, code blocks, tables, callouts and images, plus smart completion in the Live and Source editors (ADR 0008 to 0010).
- An MCP server for notes, tasks, search and drawings, served over stdio and over local HTTP from the app (ADR 0012).
- OKF v0.2 support: provenance on agent written notes, an OKF bundle export, a Needs review view, Mark as verified and trust badges.
- A knowledge graph: graph page, local graph, orphans and ghosts, unlinked mentions, TF IDF related notes, a Suggestions review queue with accept, edit, reject and undo, an Insights page, folders agents must not read, and `glyphdex --clean` with `--reject-low` (ADR 0011).
- A menu bar helper with today and overdue counts, task cards that open their note through `glyphdex://` links, a submenu to mark a task done, and live refresh when the dex changes.
- A navigation rail for Home, Graph, Suggestions, Needs review, Insights and Settings, a note outline with a scroll spy, and a sidebar that hides with Cmd+\.
- Tree ordering by name, date created, date modified or by hand, and a Move to folder picker.
- Settings with a configurable dex, native app menus, creating a dex from an Obsidian vault, and the Glyphdex brand assets and app icon.
- A website and documentation, and a macOS release workflow that builds DMGs.

### Changed

- The violet palette is replaced by sky blue taken from the logo gradient.
- Drawing text uses Fondamento instead of Kalam.
- Notices are toasts, not a red line in the note.
- Deleting a linked note asks whether its links become plain text or are removed.
- The old block editor is removed from Settings, and a saved blocks choice opens Live preview.
- The Recover creation dates menu item and command are removed (the import keeps the dates).

### Fixed

- Ticking a task keeps the scroll position in the Preview and the live editor.
- Tasks inside callouts and blockquotes can be toggled.
- Dragging a note onto any tree row works and reorders in any tree order.
- The window reopens from the Dock or the menu bar after it was closed.
- Trashing goes through NSFileManager instead of Finder AppleScript.
- Drawings fit narrow windows in the preview, and arrow labels clear the line under them on screen as in the SVG export.
- SVG bounds use an arrow's points instead of its width and height box.
- ADF export output is independent of the build, and non link marks around inline code are dropped.
- Verifying a note updates Needs review and the rail count at once, and an agent edit after a review needs review again.

[Unreleased]: https://github.com/andreascorti/glyphdex/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/andreascorti/glyphdex/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/andreascorti/glyphdex/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/andreascorti/glyphdex/compare/v0.0.1...v0.1.0
[0.0.1]: https://github.com/andreascorti/glyphdex/releases/tag/v0.0.1
