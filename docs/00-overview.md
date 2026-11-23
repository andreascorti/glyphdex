# glyphdex

A local-first, AI-native notes app for macOS, written in Rust on GPUI. A lighter, owned replacement for Obsidian that rebuilds only the features that were actually used: markdown notes with inline hand-drawn diagrams, tasks and a Home dashboard, tags, wikilinks and backlinks, full-text search, plus a knowledge graph and agent access through MCP.

For what the app does and how to build and run it, start with the `README.md` at the repository root. This folder holds the design.

## Why

Obsidian is Electron-heavy, drains battery, and ran many plugins that were not needed. A measured inventory of the real vault (`../history/01-feature-inventory.md`) showed the handful of features in use. Glyphdex rebuilds those natively and fixes two things Obsidian does awkwardly: drawings were separate attachments, and brainstorming with an assistant ended in copy and paste.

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

## Current documentation

The website sidebar groups the current references into three sections:

- Product and usage: this overview, Home and tasks, and data safety.
- Technical reference: architecture, note format, diagrams, search, editing, and links.
- Integrations and export: MCP, export formats, the knowledge graph, and Open Knowledge Format.
