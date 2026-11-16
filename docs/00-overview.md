# glyphdex

A local-first, AI-native notes app. A lighter, owned alternative to Obsidian for the handful of features that actually get used: hand-drawn diagrams, markdown with text-sourced diagrams, tasks, tags, links, and search. Built for low power and native quality.

## Why

Obsidian is Electron-heavy, drains battery, and runs many plugins the user does not need. Of everything installed, a small set of feature areas see real use (see `docs/01-feature-inventory.md`): hand-drawn diagrams, tasks, tags, links, text-sourced diagrams, plus the Home dashboard (contribution graph + task buckets). glyphdex rebuilds just those, natively, and fixes the two things Obsidian does awkwardly: drawings are second-class attachments, and the brainstorm-with-an-assistant workflow ends in copy-paste.

## What makes it different (not just lighter)

1. **Drawings are inline blocks in a note**, not separate attachments. One file holds prose and diagrams together.
2. **AI-native.** The vault is writable by an agent in the native format, so the brainstorm then write loop produces real glyphdex notes directly, no copy-paste.
3. **Owned, portable data.** Plain markdown on disk. Export flattens to standard markdown with diagrams baked to SVG, readable anywhere.

## Core principles

- Local-first. Files are the source of truth. No server, no account.
- Lean. Ship only the features actually in use. Each dropped plugin is reclaimed battery.
- Native quality. GPU-rendered UI, low idle CPU, fast cold start.
- The note text stays readable. Heavy render data never pollutes the prose.

## Scope boundary

MVP is the diagram engine plus a note editor built on gpui-component (the editor is reused, not hand-built; spikes confirmed this, see `research/`). Search, tasks, tags, the Home dashboard, agent integration, and bulk import of the existing vault are specified but staged. The top remaining technical risk is the drawer's connector-binding geometry (DE3), not the editor. Not in scope at all: sync, collaboration, mobile, publishing.

## Document map

- `01-feature-inventory.md` findings from the real vault, what is used and what is not
- `02-architecture.md` the stack decision (GPUI) and the locked decisions
- `03-note-model.md` the file format: inline canvas blocks, tasks, tags, links, export
- `04-diagram-engine.md` the Excalidraw rewrite scope, derived from real usage
- `05-search.md` search and the vault index
- `06-agent-integration.md` how agents author glyphdex notes
- `07-mvp-plan.md` milestones
- `08-homepage-and-tasks.md` the Home dashboard and vault-wide tasks
- `09-export-backends.md` SVG and Confluence/ADF export over one note model
- `10-editor.md` the markdown editing experience (live preview, GFM)
- `11-links-and-backlinks.md` wikilinks, autocomplete, backlinks, rename
- `12-requirements.md` baseline MVP-blocking requirements
- `13-implementation-plan.md` how to build the MVP: workspace, crates, phases
- `14-brand-assets.md` the supplied logo and macOS icon kit, and how the build uses them
- `research/` spikes and investigations (GPUI viability, text-input, editor libraries, embed-canvas)
- `adr/` one file per locked decision
