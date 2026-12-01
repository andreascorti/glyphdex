# glyphdex

A local-first, AI-native notes app for macOS, written in Rust on GPUI. A lighter, owned replacement for Obsidian that rebuilds only the features that were actually used: markdown notes with inline hand-drawn diagrams, tasks and a Home dashboard, tags, wikilinks and backlinks, full-text search, plus a knowledge graph and agent access through MCP.

For what the app does and how to build and run it, start with the `README.md` at the repository root. This folder holds the design.

## Why

Obsidian is Electron-heavy, drains battery, and ran many plugins that were not needed. A measured inventory of the real vault (`history/01-feature-inventory.md`) showed the handful of features in use. Glyphdex rebuilds those natively and fixes two things Obsidian does awkwardly: drawings were separate attachments, and brainstorming with an assistant ended in copy and paste.

## What makes it different

1. Drawings are inline blocks of a note, not attachments. One file holds prose and diagrams.
2. AI-native. Agents write real Glyphdex notes, tasks and drawings through the MCP server, and propose links the user reviews. Agents never silently rewrite a note.
3. Owned, portable data. Plain markdown on disk, Obsidian compatible. Export flattens to standard markdown with diagrams as SVG, to Confluence, or to an OKF bundle.

## Principles

- Local-first. Files are the source of truth. No server, no account, no sync.
- Lean. Ship only what is used.
- Native quality. GPU-rendered UI, low idle CPU, fast start.
- The note text stays readable. Heavy data (drawing JSON) never mixes with the prose.
- The user's data is never put at risk: atomic writes, a conflict rule instead of overwriting, deletes go to the Trash.

## Document map

Reference (how it works today):

- `02-architecture.md`: the stack (GPUI, gpui-component) and the locked decisions
- `03-note-model.md`: the file format: inline canvas blocks, tasks, tags, links
- `04-diagram-engine.md`: the Excalidraw-compatible drawing engine
- `05-search.md`: search and the SQLite index
- `06-agent-integration.md`: how agents author notes (MCP)
- `08-homepage-and-tasks.md`: Home, vault-wide tasks, the Inbox
- `09-export-backends.md`: markdown + SVG and Confluence export
- `10-editor.md`: the editing experience (live preview, source)
- `11-links-and-backlinks.md`: wikilinks, autocomplete, backlinks, rename
- `12-requirements.md`: baseline requirements (files, saving, safety)
- `14-brand-assets.md`: the logo and macOS icons, and how the build uses them
- `16-knowledge-graph-plan.md`: the knowledge graph, suggestions and insights
- `17-okf-plan.md`: Open Knowledge Format: provenance, verification, export
- `18-graph-mapping.md`: agents mapping the dex into link proposals
- `19-meeting-notes-plan.md`: notes from Teams meeting transcripts (plan)
- `20-updates.md`: in-app updates: how they work, the signing key, how to release (ADR 0017)
- `adr/`: one file per locked decision (0001 to 0017)

The numbered sequence includes archived planning documents as well as current references; see [`history/README.md`](history/README.md) for the archived entries (`01`, `07`, `13`, and `15`).

History (plans and spikes, kept for their reasoning): `history/`.
