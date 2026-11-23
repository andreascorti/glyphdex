# diagram engine

A from-scratch replacement for Excalidraw, scoped to what the vault actually contains (see `../history/01-feature-inventory.md`). The user's drawings are boxes-and-arrows architecture diagrams, not freehand sketches, which narrows this enormously.

## One model, two renderers (A4)

The engine is a scene model with two backends over it:
- **GPU renderer** (GPUI) for live editing.
- **SVG serializer** for export and as a testing oracle.

Testing oracle: render a drawing to SVG and diff against Excalidraw's own SVG export to measure fidelity.

## MVP element types

rectangle, ellipse, line, arrow, text, image. (diamond is a trivial add; freedraw, embeddable, hachure fills are cut from MVP.)

## MVP capabilities

1. Render the six element types with solid fill, stroke color/width, two arrowhead styles (arrow, triangle).
2. Text bound inside a shape (the label pattern): the single most important feature, more than half of all text.
3. Arrows bound to shapes that re-route on move (connectors): the hardest geometry, worth de-risking first.
4. Select, move, resize, multi-select, delete, inline text editing.
5. Pan and zoom.
6. Read and write the existing `.excalidraw` JSON schema so the user's 71 drawings open unchanged.
7. Render inside a scrolling document at an arbitrary position (inline canvas), not only in a dedicated window.

## The hard part: connector binding

The intellectual risk is not rendering, it is the binding geometry: where an arrow attaches to a box edge and how it re-routes when either end moves. 600 bound arrows in the vault depend on this. De-risk it before committing to the full product.

## Compatibility

The vault stores drawings two ways: 7 raw `.excalidraw` (plain JSON) and 63 `.excalidraw.md` with an LZ-String compressed-json block (plus a plain mirror). glyphdex must read the Excalidraw element schema. It does NOT need to preserve Obsidian's compressed-json wrapper; glyphdex uses its own note model (A-prime). Import reads Excalidraw JSON; the glyphdex native store is the canvas block.

## Intent-to-canvas layout (shared with agents, AG4)

A model-level capability: take a nodes-and-edges intent graph and produce positioned canvas elements via a standard graph layout (layered/force-directed). Used by agent `insert_drawing`, by "bake Mermaid to editable canvas," and by a future "tidy this diagram." Built once, independent of UI and MCP. Post-MVP, but the engine model is designed so it slots in without rework.

## Decisions

| id | decision |
|---|---|
| A4 | One scene model, two renderers: GPU (edit) + SVG (export) |
| DE1 | MVP element set: rectangle, ellipse, line, arrow, text, image |
| DE2 | Must read/write the Excalidraw element schema for compatibility with existing drawings |
| DE3 | Connector binding (arrows stick and re-route) is the top technical risk; prototype first |
| DE4 | Clean (solid) rendering only for MVP; skip the rough/hand-drawn Rough.js look |
