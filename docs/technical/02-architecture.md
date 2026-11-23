# architecture

## The deciding tension

The premise is "escape Electron's battery drain," which is really a UI-toolkit decision. Rust for the core is easy; what draws the pixels is the real choice. One feature breaks every clean answer: Excalidraw. The only mature compatible drawing engine is the `excalidraw` npm library (React + canvas), which pulls toward a web stack. Everything else argues for lean native.

The user chose the high-standard path: go fully native and reimplement the drawer.

## Stack decision: GPUI

| Option | Shell weight | Excalidraw story | Effort | Battery ceiling |
|---|---|---|---|---|
| Tauri + React | light (system webview) | drop in real lib, files just work | low-med | good |
| Dioxus (webview) | light | embed via JS interop | med | good |
| **GPUI (chosen)** | lightest | must reimplement drawing | high | best |
| egui / Slint | light | weak rich text, no Excalidraw | high | wrong tool for docs |

GPUI is the framework behind Zed: retained-mode, GPU-accelerated, proven to deliver a low-power editor of real quality. It is the only path where the drawing surface itself renders natively.

Post-spike refinement (see `../history/research/`): glyphdex does NOT hand-build the editor or the app chrome. The `gpui-kit`/`gpui-component` library (Apache-2.0) supplies the editor, IME, markdown, highlighting, theming, and shell, and pins the GPUI release, which also removes the raw "thin docs / read Zed's source" cost that worried the original decision. glyphdex still reimplements the drawer (the drawing surface), which is its distinctive work.

Honest note recorded in the ADR: a large share of the battery win comes not from Rust but from not running the timer-based plugins the user never used.

## Locked decisions

| id | decision | ADR |
|---|---|---|
| ARCH1 | UI framework is GPUI (pure Rust, GPU native) | `../adr/0001-ui-framework-gpui.md` |
| ARCH2 | Core language is Rust | `../adr/0001-ui-framework-gpui.md` |
| A1 | Drawings are inline canvas blocks in the note (one file holds prose + diagrams) | `../adr/0002-inline-canvas-blocks.md` |
| A2 | Export transforms each canvas block to SVG; exported note is portable standard markdown | `../adr/0003-export-to-svg.md` |
| A3 | Exported SVG carries embedded source so export is round-trippable (deferred to post-MVP) | `../adr/0003-export-to-svg.md` |
| A4 | Drawing engine has two renderers over one model: GPU (edit) + SVG (export) | `../adr/0003-export-to-svg.md` |
| A-prime | Heavy canvas JSON is segregated (frontmatter/appendix) with a one-line placeholder in the prose | `../adr/0002-inline-canvas-blocks.md` |
| S1 | SQLite is the vault index; FTS5 is content search | `../adr/0004-search-sqlite-fts5.md` |
| S2 | Nucleo is the fuzzy quick-switcher (title search) | `../adr/0004-search-sqlite-fts5.md` |
| S3 | Indexer extracts prose + in-canvas text labels; never indexes raw canvas JSON | `../adr/0004-search-sqlite-fts5.md` |
| S4 | Tantivy is the documented upgrade path, not the start | `../adr/0004-search-sqlite-fts5.md` |
| AG1 | Vault is plain files with a documented stable format; a file-watcher indexes external writes | `../adr/0005-agent-integration-mcp.md` |
| AG2 | Agents author diagrams as text (Mermaid/PlantUML) OR nodes-and-edges intent; glyphdex owns layout and emits editable canvas. Never raw coordinates | `../adr/0005-agent-integration-mcp.md` |
| AG4 | Intent-to-canvas layout is a first-class engine capability, shared by `insert_drawing` and "bake Mermaid to canvas" | `../adr/0005-agent-integration-mcp.md` |
| AG3 | A glyphdex-mcp server is the headline agent seam; post-MVP but designed for from day one | `../adr/0005-agent-integration-mcp.md` |
| AG5 | Agent host stays external (Kiro Crew) over MCP; glyphdex does not embed an agent | `../adr/0005-agent-integration-mcp.md` |
| AG6 | A thin glyphdex CLI over the core provides headless ops (post-MVP) | `../adr/0005-agent-integration-mcp.md` |
| H1 | Layout stays close to Obsidian (file tree, central editor) | `../product/08-homepage-and-tasks.md` |
| H2 | Default landing is a configurable Home dashboard note, opens on startup | `../product/08-homepage-and-tasks.md` |
| H3 | Dashboard modules are block types (task-query, contribution-graph), read-only computed | `../product/08-homepage-and-tasks.md` |
| T1 | Tasks indexed vault-wide in SQLite; queryable by date-relative-to-now, priority, file | `../product/08-homepage-and-tasks.md` |
| T2 | Parse Tasks-plugin date/priority markers from any note | `../product/08-homepage-and-tasks.md` |
| ED1 | Default editing mode is live preview (Obsidian-style), raw-source toggle | `10-editor.md` |
| ED2 | Markdown is CommonMark + GFM + Obsidian callouts/footnotes + glyphdex blocks | `10-editor.md` |
| ED4 | Editor foundation: build on gpui-component; inline canvas via its MarkdownPlugin API (spike-confirmed), not hand-built | `../adr/0007-text-editor-primitive.md` |
| ED5 | One unified undo stack per note across text and canvas | `10-editor.md` |
| LN1 | Wikilinks (title, alias, heading) plus standard markdown links | `11-links-and-backlinks.md` |
| LN2 | `[[` autocomplete over titles (reuses Nucleo) | `11-links-and-backlinks.md` |
| LN4 | Backlinks panel driven by the SQLite link index | `11-links-and-backlinks.md` |
| LN5 | Rename updates all referencing wikilinks atomically | `11-links-and-backlinks.md` |
| R1 | Vault folder CRUD + file-watcher reload with dirty-conflict warning | `../product/12-requirements.md` |
| R2 | Autosave, atomic writes, crash-recovery snapshots | `../product/12-requirements.md` |
| R4 | Quick switcher + global search + command palette, keyboard-first | `../product/12-requirements.md` |
| R5 | Light/dark themes, resizable panes, outline, back/forward history | 12-requirements |

## High-level shape

```
gpui-kit / gpui-component (pins GPUI; editor, IME, markdown, highlighting, app chrome, theming)
Rust core (glyphdex-specific)
  vault (plain .md files, source of truth)
  file-watcher -> indexer -> SQLite (metadata + FTS5)
  note model (blocks: markdown | canvas | mermaid | plantuml | dashboard)
  diagram engine (one model, two renderers: GPU + SVG)
  export backends (markdown+SVG, ADF)
GPUI UI (on gpui-component)
  document editor (reused from gpui-component; inline canvas block is a MarkdownPlugin, spike-confirmed)
  canvas editor (inline, in the document flow)
  quick-switcher (Nucleo) + global search (FTS5)
glyphdex-mcp + glyphdex CLI (post-MVP, thin adapters over the core)
```
