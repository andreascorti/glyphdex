# note model

A note is a stream of blocks. Most blocks are markdown. Some are diagrams. The file on disk is plain markdown so the data stays portable and owned.

## Block types

- markdown prose (headings, paragraphs, lists, tables, code)
- task (markdown checkbox with the user's date/priority syntax)
- tag (`#nested/tag`)
- wikilink (`[[note]]`)
- mermaid / plantuml (text-sourced diagram, rendered by a light engine)
- canvas (a hand-drawn/laid-out diagram, the glyphdex equivalent of Excalidraw)

## The canvas block: inline placement, segregated payload (A-prime)

The user wants drawings integrated into the note, not managed as attachments. But a drawing is heavy: measured median 36 KB of JSON, biggest 168 KB (see `../history/01-feature-inventory.md`). Dropping that into the middle of a 4 KB note makes the prose unreadable and the diffs noisy.

So: inline **placement**, segregated **payload**. The prose carries a one-line placeholder; the heavy JSON lives in a dedicated region (frontmatter or an appendix block at the file end). Still one file. The drawing travels with the note. The prose stays lean and diffable, exactly like a Mermaid reference does.

```
---
title: My architecture
canvases:
  diag1: { ...JSON elements + appState... }
---

## Data flow

The gateway fans out to workers:

{canvas: diag1}

As you can see, each worker...
```

This mirrors how text-sourced diagrams already work (small reference in prose, definition resolved by an engine), with the definition parked in-file.

Implementation note: the inline canvas block is rendered through gpui-component's public `MarkdownPlugin` API (a block plugin that parses the placeholder and renders the glyphdex canvas entity in the document flow). Confirmed viable by the embed-canvas spike (ADR 0007, `../history/research/gpui-embed-canvas-spike.md`).

### Canvas payload format (defined in Phase 1, was open)

The payload lives in the frontmatter under `canvases:`, a map from canvas id to an Excalidraw scene object (`elements`, `appState`, optional `files`). The scene is written in YAML flow style, which is JSON, so it is a valid YAML value and parsers need nothing special:

```
---
title: My architecture
canvases:
  diag1: {"type":"excalidraw","version":2,"elements":[...],"appState":{}}
---
```

The placeholder in the prose is a line containing only `{canvas: diag1}`. The existing vault uses Obsidian's `.excalidraw.md` wrapper (LZ-String compressed), not this format; reading those is import, which is post-MVP, but `glyphdex-draw` already loads both. Real data check (Phase 1): the user's vault has 0 notes using `canvases:`, so this format is unit-tested only until Phase 2 produces one.

## Images

Pasted screenshots (162 across the vault) are NOT embedded base64 in the prose. They are content-addressed sidecar files referenced by hash, even in the inline case. This keeps the note file small and diffable while the drawing still lives in the note. The vault's existing drawings already store images outside the drawing file, so this matches current data (to be confirmed, see open questions).

## Export (A2, A3)

Export is a transform, not a mode. Exporting a note walks the blocks and rewrites each `{canvas: diagN}` into a standard markdown image whose target is an SVG rendered from the drawing. Pasted raster images are baked into the SVG (base64), so the exported note is self-contained standard markdown with zero sidecars, readable in any tool (GitHub, browser, any markdown viewer).

A3 (deferred to post-MVP): the exported SVG embeds the source drawing JSON as metadata, so the SVG is both a portable image and re-openable in glyphdex with no fidelity loss. Costs almost nothing (the JSON is already serialized) and means an exported note is never a dead end. MVP export is one-way SVG; A3 is a post-MVP enhancement.

## Multiple canvases and collapse

A note may contain multiple canvas blocks (free once blocks are first-class). A canvas can render collapsed to a thumbnail when reading and expand to an editable surface when editing. Nice for long notes; not MVP-critical.

## Decisions

| id | decision |
|---|---|
| A1 | Drawings are inline canvas blocks in the note |
| A-prime | Inline placement, segregated payload: one-line placeholder in prose, heavy JSON in frontmatter/appendix |
| A2 | Export flattens canvas blocks to SVG; exported note is portable standard markdown, images baked into the SVG |
| A3 | Exported SVG embeds source JSON for lossless round-trip (deferred to post-MVP) |
| IMG1 | Pasted images are content-addressed sidecars referenced by hash, never base64 in prose |
