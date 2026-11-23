# mvp plan

The MVP is the editor plus the diagram engine, round-tripping the user's existing drawings. Everything agent-facing (MCP, CLI, intent-to-canvas) comes after, on purpose. The goal of the MVP is a verdict: is GPUI + a hand-written drawer worth continuing to a full note app.

## What the MVP proves

That glyphdex can open the user's real diagrams and let him edit and save them natively, with the inline-in-a-note model, faster and lighter than Obsidian.

## Milestones

| id | milestone | proves |
|---|---|---|
| M0 | GPUI window + canvas: pan/zoom, draw a static rectangle | the stack runs on this machine; GPUI is usable |
| M1 | Element model + load: parse a real `.excalidraw`, render rectangles/text/arrows read-only | opening the user's own diagram, the "it's real" moment |
| M2 | Edit: select/move/resize, create shapes, inline text editing | basic drawing works |
| M3 | Bindings: labels inside shapes, arrows that stick and re-route | the hard part (top risk DE3) |
| M4 | Save round-trip: write valid output, open in Obsidian to confirm fidelity | data compatibility; usable standalone diagram editor |
| M5 | Note model + editor: live-preview markdown editor (CommonMark+GFM), markdown blocks + inline canvas block (A-prime), vault file-tree CRUD, autosave + atomic writes, file-watcher + SQLite index | glyphdex is a note app, not just a drawer |
| M6 | Links + search: wikilinks with `[[` autocomplete, backlinks panel, rename-updates-links; FTS5 content search + Nucleo switcher; export note to SVG (A2, one-way) | the core note-graph features are present |
| M7 | Tasks indexed vault-wide + task-query blocks (T1, T2); Home dashboard with task buckets + contribution graph (H2, H3) | the daily landing view works, matching today's vault Home |

At M4 there is already a usable diagram editor and a real verdict. M5 and M6 turn it into the notes app. M7 adds the Home dashboard, which is the user's actual daily entry point.

Baseline requirements from `../product/12-requirements.md` (undo/redo, themes, panes, command palette, crash recovery) are woven across M5 to M7, not a separate milestone.

## Explicitly post-MVP

- Bulk import/re-import of the existing Obsidian vault. Not needed at the start: begin a fresh glyphdex vault, migrate gradually or not at all; the old vault stays readable in Obsidian. The diagram engine still reads the Excalidraw schema so old drawings can be opened, but "import everything cleanly" is not MVP-blocking.
- Confluence/ADF export (ADR 0006): clipboard/file mode is a natural early add; direct REST push is post-MVP.
- glyphdex-mcp server (AG3) and agent authoring (AG2, `insert_drawing`)
- glyphdex CLI for headless ops (AG6), confirmed post-MVP by the user
- intent-to-canvas layout engine (AG4) and "bake Mermaid to canvas"
- round-trippable SVG (A3): MVP export is one-way SVG; A3 embeds source JSON for re-editable exports, post-MVP
- graph view, tasks query views beyond the Home buckets
- collapse-to-thumbnail canvases, multiple-canvas niceties

## First thing to actually do

Before M0, de-risk the unknowns:
1. Confirm GPUI builds and renders on the user's machine. DONE 2026-11-13 (see `research/`): builds and renders.
2. Can gpui-component's document view host an inline custom canvas block (A-prime)? DONE 2026-11-13 (see `research/gpui-embed-canvas-spike.md`): YES, via its public `MarkdownPlugin` block API (frontmatter.rs is a working example). The editor is reused, not built. ADR 0007 accepted (Option C).
3. Prototype the connector-binding geometry (DE3) in isolation. With the editor risk resolved, this is now the single largest remaining technical risk and the next prototype.

The editor is no longer the long pole. DE3 (connector binding in the drawer) is the top remaining risk; prototype it, then the full MVP is worth committing to.
