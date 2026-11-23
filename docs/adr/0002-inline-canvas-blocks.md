# ADR 0002: Drawings are inline canvas blocks with segregated payload

Status: accepted
Date: 2026-11-13

## Context

In Obsidian a drawing is a separate file referenced from a note as an attachment. The user dislikes this: drawings feel second-class, moving a note drags the attachment, and a diagram cannot sit fluidly between two paragraphs. The user wants drawings integrated by default and separated only on export.

A drawing is heavy: measured median 36 KB of JSON across the vault, biggest 168 KB. A naive inline embed in the prose makes the note unreadable and the diffs noisy.

## Options considered

### Fully inline (JSON in the prose stream)

**Pros:**
- One file, drawing included; it travels with the note automatically.

**Cons:**
- 36 KB of coordinates dropped into a 4 KB note buries the prose.
- Nudging one box rewrites coordinates deep in the blob; diffs are noisy.

### Sidecar by default, inline-feel in the editor

**Pros:**
- Keeps notes small and diffable.

**Cons:**
- Attachment management returns under the hood, the thing the user dislikes, just hidden.
- Moving a note can orphan its drawing.

### Inline placement, segregated payload (chosen, "A-prime")

**Pros:**
- One file; the drawing travels with the note.
- The prose carries a one-line placeholder, staying lean and diffable, exactly like a Mermaid reference.
- The heavy JSON lives in frontmatter or an appendix block, out of the prose stream.

**Cons:**
- Slightly more structure in the file format than pure inline.

## Decision

Inline placement with a segregated payload. A one-line `{canvas: id}` placeholder in the prose; the drawing JSON in a dedicated region of the same file. Pasted images are content-addressed sidecars referenced by hash, never base64 in the prose.

## Consequences

- The note format must define the placeholder and the payload region (see `../technical/03-note-model.md`).
- Measured data supports this: gzip crushes the JSON ~6:1, so the concern is prose readability and diff noise, not storage. Segregation fixes exactly that.
- This mirrors how text-sourced diagrams (Mermaid) already feel lean, resolving the user's original complaint.
