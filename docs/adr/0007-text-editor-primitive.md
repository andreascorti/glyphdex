# ADR 0007: Editor foundation (reuse gpui-component, do not hand-build)

Status: accepted, Option C (build on gpui-component). Inline-canvas capability confirmed by spike.
Date: 2026-11-13

## Context

The markdown editor is most of the app and was the biggest MVP risk. The GPUI viability and text-input spikes (see `../history/research/`) measured the cost of hand-building: GPUI gives text shaping and the IME contract but no editor; its own single-line input example is 912 lines, and glyphdex needs multi-line with wrap, selection, IME, undo, and per-block markdown decoration. Then the obvious question: is there an existing library. There is.

## New evidence

`gpui-kit` / `gpui-component` (longbridge, Apache-2.0, v0.9.1 published 2026-11-09, ~359K downloads, extracted from a shipped commercial app) provides a rope-backed code editor stable at 200K lines, native input + IME, edit history, selection, scrolling, search, folding, Tree-sitter highlighting, native Markdown rendering, and 75+ styled components plus theming and dock layout. `gpui-kit` pins the matching GPUI release and owns the window/platform bootstrap. See `../history/research/gpui-editor-libraries.md`.

## Options

### A. Build from scratch on GPUI primitives

**Pros:** full control.
**Cons:** multi-week, correctness-heavy (IME, UTF-16, graphemes, wrap, undo). Now hard to justify given B and C exist.

### B. Rope crate for the model + GPUI shaping/IME ourselves

**Pros:** avoids reinventing the buffer; control over the surface.
**Cons:** still hand-write IME glue, offset<->(line,x) mapping, decoration. Large effort.

### C. Build on gpui-component (recommended)

**Pros:**
- Reuses the editor, IME, highlighting, markdown rendering, and app chrome; removes most of the editor cost.
- One dependency (gpui-kit) that also owns the GPUI pin, resolving the distribution/entrypoint churn from ADR 0001.
- Production-proven, actively maintained.

**Cons:**
- Foundational dependency on a single vendor, pre-1.0 (API may move).
- Must confirm it can host glyphdex's inline canvas block (the gating question).

## Decision

Option C (accepted, 2026-11-13). Build glyphdex's distinctive work (inline canvas blocks, the drawer, SVG/ADF export, the vault index, agent MCP) on top of gpui-component rather than hand-building the editor. Do not recode the editor.

The gating spike passed (see `../history/research/gpui-embed-canvas-spike.md`): gpui-component's markdown TextView exposes a public `MarkdownPlugin` trait (`is_block`, `parse`, `render -> impl IntoElement`), and ships a working block-plugin example (`frontmatter.rs`) that renders a non-text component in the document flow. glyphdex's inline canvas block is implementable as such a plugin. No editor fork needed.

## Consequences

- Replaces the ADR 0001 "pin Zed git + thin shell" mitigation: gpui-kit owns the GPUI pin.
- Adds a conscious foundational dependency (Apache-2.0, single-vendor, pre-1.0), recorded here, re-reviewed if its cadence or license changes.
- The editor drops from the dominant MVP cost to an integration task plus a canvas MarkdownPlugin. The embed-canvas spike passed (see `../history/research/gpui-embed-canvas-spike.md`), so this is confirmed, not conditional.
- The inline canvas block is implemented as a `MarkdownPlugin` (parse the placeholder, render the glyphdex canvas entity). One integration detail to confirm during build: focus/event routing between the editor text and the embedded interactive canvas. Mechanism exists; not a blocker.
- With the editor risk resolved, the connector-binding geometry (DE3) is now the single largest remaining technical risk and the next prototype.
