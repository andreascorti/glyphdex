# Embed-canvas spike: can gpui-component host an inline canvas block?

Date: 2026-11-13. The gating question for ADR 0007: can gpui-component's markdown/document view embed a custom interactive element as a block in the scrolling flow (glyphdex's inline canvas, A-prime)? Method: read gpui-component 0.9.1 and gpui-base 0.9.1 source (resolved via cargo), inspect the markdown rendering API. No full build needed; the public API is decisive.

## Result: YES. The plugin API is exactly the hook we need.

gpui-component's TextView (markdown renderer) has a public extension system in `gpui-base::text::markdown_ext`:

- `pub trait MarkdownPlugin` with:
  - `is_block(&self) -> bool` (return true for a block-level node),
  - `parse(&self, node, cx) -> Option<MarkdownNode>` (recognize our block from the markdown AST),
  - `render(&self, node, window, cx) -> impl IntoElement` (return ANY GPUI element for that block).
- `MarkdownExtensions`, `MarkdownNode` (carries typed data via `MarkdownNode::new(name, data)`), `MarkdownParseContext`, `InlineElement`, block parser/render function types. All public and re-exported through gpui-component's `text` module.

### Proof by existing example

`gpui-component/src/text/frontmatter.rs` is a complete, shipped `MarkdownPlugin` that is block-level (`is_block -> true`), parses the YAML frontmatter node, and in `render()` returns a `DescriptionList` component (a non-text, styled element) in the document flow. That is structurally identical to what glyphdex needs: recognize a `{canvas: id}` (or a fenced block) and render our canvas element there instead.

## What this means for glyphdex

- The inline canvas block (A-prime / ADR 0002) is implementable as a `MarkdownPlugin`: parse the canvas placeholder, render the glyphdex canvas element as the block body. No forking of the editor.
- `MarkdownNode` carries typed data, so the plugin can hand the canvas id/handle to the renderer.
- Interactivity note to verify in code later: the canvas needs its own focus/mouse state (an `Entity`-backed interactive element). The plugin `render` returns `impl IntoElement` and has `&mut App`, so it can render an element bound to a glyphdex-owned `Entity<Canvas>`. The one thing to confirm during build is event routing/focus when the canvas lives inside the scrolling text view (hit-testing and focus handoff between editor text and the embedded canvas). This is an integration detail, not a blocker: the embedding mechanism exists.

## Decision impact (ADR 0007)

Option C (build on gpui-component) is CONFIRMED viable: the editor, IME, markdown, highlighting, and app chrome are reused, AND the one unusual glyphdex requirement (inline canvas block) is supported through the public `MarkdownPlugin` API. The editor is no longer the dominant MVP cost; it becomes integration plus a canvas plugin. The connector-binding geometry (DE3) is now the single largest remaining technical risk, so it is the next prototype.

## Verdict

Spike passed. Lock Option C. Do not build a text editor. Build glyphdex as: gpui-component foundation + a `MarkdownPlugin` for the canvas block + the glyphdex core (vault, index, diagram engine, export, MCP). Next risk to prototype: DE3 connector binding.
