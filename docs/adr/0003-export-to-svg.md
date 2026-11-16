# ADR 0003: Export flattens canvas blocks to SVG

Status: accepted (A3 deferred to post-MVP)
Date: 2026-11-13

## Context

The working copy keeps drawings as editable JSON inside the note (ADR 0002). The user wants a separate, portable form produced only on export, and specified SVG as the target.

## Decision

Export is a transform, not a mode. Exporting a note walks its blocks and rewrites each `{canvas: id}` into a standard markdown image whose target is an SVG rendered from the drawing. Pasted raster images are baked into the SVG as base64, so the exported note is self-contained standard markdown with zero sidecars.

The drawing engine therefore has two renderers over one scene model: a GPU renderer for editing and an SVG serializer for export (and as a fidelity testing oracle against Excalidraw's own SVG export).

## Why SVG

**Pros:**
- Vector, so clean architecture diagrams (96% solid fill) export razor-sharp at any zoom.
- Single self-contained file; raster images embed inside the one SVG, no sidecars in the export.
- Tool-agnostic: renders in GitHub, browsers, any markdown viewer. Matches the owned-data motivation.
- Excalidraw itself exports to SVG, a known-good reference for element mapping.

## A3: round-trippable export (deferred to post-MVP)

Embed the source drawing JSON inside the exported SVG as metadata, so the SVG is both a portable image and re-openable in glyphdex with no fidelity loss.

**Pros:**
- Costs almost nothing; the JSON is already serialized.
- An exported note is never a dead end: anyone sees the picture, the user can still edit it.

**Cons:**
- Slightly larger SVG files.

Decision: deferred to post-MVP (user call, 2026-11-13). MVP export is one-way SVG; A3 is a clean post-MVP enhancement that does not change the MVP's renderer.

## Consequences

- The SVG serializer is a first-class part of the engine from the start, not a retrofit.
- Export fidelity is measurable by diffing glyphdex SVG against Excalidraw SVG for the same drawing.
