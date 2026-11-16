# ADR 0006: Confluence/ADF export as an export backend

Status: accepted
Date: 2026-11-13

## Context

The user frequently asks an agent to produce ADF (Atlassian Document Format) to paste into Confluence, the enterprise knowledge tool. This should be a native glyphdex capability. The question is whether it is a special subsystem or a reuse of existing machinery.

## Decision

Confluence/ADF export is a second export backend over the one note model, parallel to the markdown+SVG backend (ADR 0003). Export already walks blocks and rewrites each into a target; ADF is a different target. Canvas and text-sourced diagrams become images via the existing diagram image renderer. The backend is an ADF JSON assembler plus a reused renderer.

## Options considered

### Reuse the export-backend pattern (chosen)

**Pros:**
- No new drawing code; diagrams render through the renderer already built for SVG export.
- Consistent with the established "export is a transform over blocks" model.
- Naturally exposed as an MCP tool, matching the user's agent workflow.

**Cons:**
- ADF mapping has format-specific caveats (media-by-id, non-portable constructs) that need handling.

### A bespoke Confluence exporter

**Pros:**
- Could hand-tune Confluence specifics.

**Cons:**
- Duplicates diagram rendering and block-walking already built.
- Drifts from the single note model.

## Consequences

- Confluence diagrams render to PNG (or a PNG/SVG option) because Confluence renders SVG media inconsistently; the markdown backend keeps SVG. Same renderer, different raster target.
- ADF images reference uploaded attachments by id, so two delivery modes: clipboard/file first, direct REST push post-MVP.
- Non-portable constructs (@-mentions, status lozenges, internal page links) are emitted as plain equivalents and flagged, never faked, to avoid handing a broken paste.
- Reinforces ADR 0005: "turn this note into ADF" and "publish to Confluence" are MCP tools over this backend.
