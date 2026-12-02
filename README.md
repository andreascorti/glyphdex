<p align="center">
  <img src="assets/logo/glyphdex-symbol-256.png" alt="Glyphdex logo" width="128" height="128">
</p>

<h1 align="center">Glyphdex</h1>

<p align="center">
  <a href="https://github.com/andreascorti/glyphdex/actions/workflows/ci.yml"><img src="https://github.com/andreascorti/glyphdex/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

A local-first notes app for macOS, written in Rust on [GPUI](https://www.gpui.rs) with [gpui-component](https://github.com/longbridge/gpui-component). It replaces Obsidian for one person's real use: markdown notes with hand-drawn diagrams inside them, tasks gathered on a Home dashboard, wikilinks, search, a knowledge graph, and agents that can write notes through MCP.

Your notes stay plain markdown files in a folder (the **dex**). They open in Obsidian too, and nothing needs a server or an account.

## What it does

- **Notes.** Three views: Read (rendered, read-only), Edit (rendered, you type in place; the markdown syntax shows only on the line you are editing) and Markdown (the raw text). Cmd+E toggles Read and Edit. Edit has a formatting toolbar under the tabs, and a small bar over selected text, so no Markdown signs are needed (Settings: Show formatting toolbar). Edits autosave. Wikilinks with autocomplete, backlinks, and renames that update every link.
- **Inline drawings.** Boxes-and-arrows diagrams sit inside the note and are edited on a canvas. They are Excalidraw-compatible, and the import converts the drawings of an Obsidian vault.
- **Tasks and Home.** Tasks written in any note (Obsidian Tasks syntax, `📅` due, `⏫` priority) are gathered on Home in buckets: overdue, today, this week, later. Home also has an activity heatmap. You can tick tasks or edit their text and date from Home. In a note, type `due` after a task to pick its due date (`scheduled` and `start` work too). Generic tasks that belong to no note go in a hidden Inbox: add them on Home with a due chip (Today, Tomorrow, In a week, No date) or any typed date.
- **Finding things.** A sidebar folder tree that can be ordered by name, date created, date modified or by hand. Full-text search. A Cmd+K palette for notes, text and commands. Tabs, each with back and forward.
- **Knowledge graph.** A graph of the whole dex and of each note's neighbours, plus orphans and ghosts (links to notes that do not exist). Suggested links (unlinked mentions, similar notes, agent proposals) are reviewed in a queue. Nothing is written until you accept. An Insights page shows clusters, gaps and a meeting timeline.
- **Export.** Markdown + SVG or Confluence for the open note, and an [OKF](https://github.com/GoogleCloudPlatform/open-knowledge-format) bundle of the whole dex from the command palette.
- **Menu bar helper.** Shows today's and overdue task counts and lets you tick tasks. It starts with the app.
- **First run.** With no dex yet, a three-step setup (welcome, dex, appearance) opens, then Finish (which adds a welcome note only to a dex the wizard just created), Take a tour (an outlined walk through the app, with an in-memory example note for the edit modes and drawings; it returns you to where you were) or the optional Advanced setup (AI writing, MCP server, menu bar helper). Run it again from Settings, the Help menu or the palette; the tour is under Help and the palette too. See [ADR 0015](docs/adr/0015-setup-wizard-and-tour.md).
- **MCP server.** An assistant can read, search and create notes, tasks and drawings, and propose graph links.

## How it works

### The dex on disk

A dex is a folder of `.md` files, and the files are the source of truth. A drawing is stored as JSON in the note's frontmatter (`canvases: <id>: {...}`). The body has a `{canvas: <id>}` line where the drawing appears. The prose therefore stays readable in any editor.

What Glyphdex adds lives in a hidden `.glyphdex/` folder inside the dex. Obsidian, the tree and search all ignore it:

| Path | What it holds |
|---|---|
| `.glyphdex/inbox.md` | Generic tasks created on Home, as ordinary task lines |
| `.glyphdex/backup/` | Copies of a note taken before its open tasks are moved to the Inbox |
| `.glyphdex/created.json` | Real creation dates of notes. Copying a folder resets the file dates, so they are kept here |
| `.glyphdex/order.json` | The hand-made order of notes in each folder |
| `.glyphdex/graph/` | Link proposals and the agent mapping state |
| `.glyphdex/okf/` | OKF provenance for notes, so human notes are never rewritten |

Outside the dex:
- Settings are in `~/Library/Application Support/Glyphdex/config.json`. The app, the menu bar helper and the MCP server share them.
- The search index is a SQLite FTS5 file in `~/Library/Caches/glyphdex/`. It can be deleted at any time and is rebuilt.

### Safety rules

- Every write is atomic: a temp file, then a rename.
- A note that changed on disk while you edited it is never overwritten. Your edits are kept and the app says so.
- Deleting a note or folder moves it to the macOS Trash. When other notes link to it, you are asked whether their links become plain text or are removed.
- Agents and the suggestion queue only propose. A note changes only when you accept, and every accept can be undone.

### Crates

| Crate | Role |
|---|---|
| `glyphdex-core` | Note model, vault, SQLite index, tasks, Inbox, settings, tree order, OKF. No UI |
| `glyphdex-draw` | The drawing engine: Excalidraw schema, connector binding, editing commands, SVG, intent-to-diagram layout. No UI |
| `glyphdex-live` | The pure core of the live editor: buffer and undo, markdown per line, lists, completion |
| `glyphdex-graph` | The knowledge graph: build, metrics, layout, mentions, similar notes, proposals, insights |
| `glyphdex-export` | Markdown + SVG, Confluence (ADF) and OKF bundle export |
| `glyphdex-app` | The GPUI app: window, editor, canvas, Home, tree, graph pages, palette |
| `glyphdex-menubar` | The macOS menu bar helper (AppKit), a separate small process |
| `glyphdex-mcp` | The MCP server: over stdio as a binary, over local HTTP inside the app |
| `glyphdex-update` | In-app updates: signed manifest, download, unpack, and the installer helper |

Most logic sits in pure modules with unit tests, and the app wiring is covered by headless UI tests. The design and the decisions behind it are in `docs/`: start with `docs/00-overview.md`, then the ADRs in `docs/adr/`.

## Build and run

Requirements: macOS 13+ and Xcode command line tools. The Rust toolchain is pinned in `rust-toolchain.toml` (1.100.0), so rustup installs it on the first build.

```bash
# Build Glyphdex.app with its menu bar helper nested in the app bundle
scripts/bundle-macos.sh            # release; pass "debug" for a debug build
scripts/build-dmg-macos.sh         # release; creates a DMG under target/distribution/

# Optional: build the helper as a separate .app bundle
scripts/bundle-menubar-macos.sh

# Run on a dex (or with no argument: the dex chosen in Settings)
./target/bundle/Glyphdex.app/Contents/MacOS/glyphdex ~/path/to/dex
```

`Glyphdex.app` starts its bundled menu bar helper automatically. Build the separate helper bundle only when you want to launch it on its own.

The DMG script creates a drag-and-drop image with an Applications shortcut. The DMG is a build artifact, not a source file to commit; attach versioned DMGs to GitHub Releases. For public distribution, set `DEVELOPER_ID_APPLICATION` to a Developer ID Application identity, then notarize and staple the DMG.

To release, run the "Release macOS DMGs" workflow from `main` (Actions tab, Run workflow). It works out the next version from the conventional commits since the last release (`feat` bumps minor, a breaking change bumps minor before 1.0 and major after, anything else bumps patch; you can force `patch`, `minor` or `major`). It builds Intel and Apple Silicon DMGs on native macOS runners with that version, then commits `chore(release): v<version>` to `main`, tags it and attaches the DMGs with a `SHA256SUMS.txt` to a GitHub Release. If `main` moves while the run is in progress, nothing is released and you run it again. This needs `main` to accept pushes from GitHub Actions, so a branch protection rule that requires pull requests would block it.

Builds are currently ad-hoc signed, so macOS shows a Gatekeeper warning on first launch: right-click the app and choose Open. Configure Developer ID signing and notarization before distributing builds broadly.

To start from an Obsidian vault, use Settings, then "Create dex from an Obsidian vault". The vault is only read. Everything is copied into a new folder, drawings are converted, and creation dates are kept. From the terminal:

```bash
glyphdex --import <obsidian vault> <new dex folder>
glyphdex --clean <dex> [--apply]   # apply the safe link suggestions; dry run without --apply
```

### Updates

Glyphdex updates itself from GitHub Releases. It checks at launch and once a day; a quiet "Update available" chip appears in the status bar, and it opens the release notes with Install and restart or Skip this version. The new version is downloaded, checked against our signing key, and swapped in with one restart; if it does not start, the old one is put back. Settings, Updates switches the check off, turns on automatic download and a macOS notification, and has Check now. About Glyphdex (app menu or palette) shows the version, the update line and a Check now button, plus Show when a version is on offer, which opens the update dialog with the release notes; the menu bar helper shows the same update line and a click on it opens the update dialog or About. Nothing about you is sent. How it works, how to create the signing key and how to release: [docs/20-updates.md](docs/20-updates.md) and [ADR 0017](docs/adr/0017-in-app-updates.md).

### MCP server

The app can serve MCP itself, with nothing to build or install. Open Settings, MCP server (HTTP), turn it on and press Copy config. Paste the block into your assistant's MCP settings. It works while Glyphdex is running, listens on `127.0.0.1` only, and every request needs the token in the config (`docs/adr/0012-mcp-over-local-http.md`).

```json
{ "mcpServers": { "glyphdex": { "type": "http", "url": "http://127.0.0.1:47615/mcp", "headers": { "Authorization": "Bearer <token>" } } } }
```

Or run the stdio binary, which also works without the app:

```bash
cargo build --release -p glyphdex-mcp
```

Add it to your assistant's MCP settings:

```json
{ "mcpServers": { "glyphdex": { "command": "/path/to/target/release/glyphdex-mcp", "args": ["--dex", "/path/to/dex"] } } }
```

Options:
- `--read-only`: no writes.
- `--blocked-folder <path>`: hide a folder from agents. Folders can also be hidden in Settings, under Knowledge.

The tools are `list_notes`, `read_note`, `search_notes`, `create_note`, `append_section`, `add_task`, `insert_drawing`, the `graph_*` tools and the `okf_*` tools. The running app picks up changes through its file watcher. To have agents map the whole dex, follow `scripts/graph-mapping/README.md`.

## Shortcuts

| Keys | Action |
|---|---|
| Cmd+K / Cmd+P | Palette: notes, text, `>` for commands. Enter opens a note in a new tab, Cmd+Enter in the current one |
| Cmd+N, Cmd+Shift+N | New note, new folder |
| Cmd+E | Toggle read / edit |
| Cmd+F | Find in the note (Read, Edit and Markdown). Enter / Shift+Enter or Cmd+G / Cmd+Shift+G step through matches, Esc closes; Aa, W and .* toggle case, whole word and regular expression |
| Cmd+Opt+F | Find and replace (editors only; Replace all changes the matches counted and is one undo step; with regex on, `$1` works, write `${1}abc` before text). In a raw table of the Edit view it pads the pipes instead; use the Edit menu or Cmd+K there |
| Cmd+Shift+D | Insert a drawing. A drawing's Zoom button opens it full window: pinch or Cmd+scroll to zoom, drag to move, `0` fits, Esc closes |
| Cmd+O / Cmd+Shift+F | Focus the sidebar search (Esc clears it). Up / Down pick a result, Enter opens it in a new tab, Cmd+Enter in the current one |
| Cmd+Shift+H | Home |
| Cmd+\\ | Hide or show the sidebar (the header button does the same; Cmd+O brings it back) |
| Cmd+W | Close tab. Cmd+click a note or a link opens it in a new tab; a note opens in one tab only, selecting it again focuses that tab |
| Cmd+[, Cmd+] | Back, forward in the tab |
| Ctrl+Tab, Ctrl+Shift+Tab | Next, previous tab |
| F2 | Rename the note |
| Cmd+B, Cmd+I | Bold, italic (toggle; on a bare caret the word is wrapped) |
| Cmd+Shift+X, Cmd+Shift+C | Strikethrough, inline code |
| Cmd+Shift+K | Link: opens the link panel (address and text) in Edit mode |
| Cmd+Shift+8, Cmd+Shift+7, Cmd+Shift+9 | Bulleted, numbered, task list on the selected lines (again to clear) |
| Cmd+Shift+., Opt+Cmd+C | Quote, code block |
| Cmd+1, Cmd+2, Cmd+3 | Heading 1, 2, 3 on the line (again to clear) |
| Cmd+Shift+E | Export as markdown + SVG |
| Cmd+, | Settings |
| Cmd+Shift+O | Choose the dex |

## Development

Run the checks in order before every commit:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests never touch your settings or your dex: they use temporary folders and no config file. When you try a build by hand, give it a scratch `HOME` so your real settings stay untouched.

## Licence

Source-available, not open source.

Glyphdex is source-available under the Functional Source License (FSL-1.1-ALv2), see [LICENSE](LICENSE). You can use, copy, modify and redistribute it for any Permitted Purpose, which includes internal use, but not for a Competing Use. See the Competing Use definition in the [LICENSE](LICENSE) for the exact terms. Each version converts to an Apache 2.0 future licence on the second anniversary of its release, so old releases become Apache 2.0 after two years. Third party components and their licences are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

### Trademark

The name Glyphdex and the Glyphdex logo are trademarks of the author. Please rename a fork or modified version and do not use the logo. This is a request that relies on trademark law, it is not a term of the licence, and the licence is unchanged by it.
