# GPUI editor libraries: do we recode it all?

Date: 2026-11-13. Question: is there an existing GPUI editor component so glyphdex does not hand-build the editor. Answer: yes, a production one.

## Finding: gpui-kit / gpui-component (longbridge)

- License Apache-2.0. Version 0.9.1, published 2026-11-09 (days old). ~359K downloads. Actively maintained.
- Extracted from Longbridge Pro, a shipped commercial desktop trading app, not a demo.
- Layering: `gpui-base` (unstyled behavior/state), `gpui-component` (styled UI), `gpui-kit` (one crate that pins the matching GPUI release and re-exports everything). Depending on gpui-kit means a single dependency and it owns the GPUI pin and window/platform bootstrap, which also solves the entrypoint-churn risk from the viability spike.

### What it ships that maps to glyphdex's hardest parts

| glyphdex need | gpui-kit/component |
|---|---|
| Multi-line text editor | Code Editor stable at 200K lines, rope-backed |
| IME, selection, edit history, scrolling, search, folding | built in (per the gpui-component input internals: rope text, native input + IME, edit history, selection painting, scrolling, search, folding, highlighting, decoration painting) |
| Syntax highlighting | Tree-sitter |
| Markdown | native Markdown rendering |
| App shell | 75+ components, theming, dark/light, dock layout, data tables |

This covers almost the entire editor the text-input spike said we would otherwise hand-build (the 912-line single-line example multiplied to multi-line).

## Other options seen (not chosen)

- `gpui-editor` (iamnbutler): a standalone editor component on gpui-unofficial. Smaller, less production-proven.
- `gpui-flowtext`: a rich-text editor/document engine crate. Worth a look if gpui-component's editor cannot host our inline canvas, but less proven.
- `Ely-GPUI-Components`: another component set; less mature.

## The one requirement that gates adoption

glyphdex's distinctive need is an INLINE CANVAS BLOCK: a custom interactive drawing embedded as a block inside the scrolling markdown document (A-prime, ADR 0002). That is not a standard code-editor feature. Before locking gpui-component as the editor foundation, verify its document/markdown view can embed a custom GPUI element as a block in the flow.

- If yes: build glyphdex on gpui-component; the editor, IME, highlighting, markdown, and app chrome are reused. Saves months.
- If no: use gpui-component for everything except the document surface (still a large saving), and build only the block-document surface ourselves, possibly over gpui-base or gpui-flowtext.

## Dependency-health note

Adopting gpui-kit makes it a foundational dependency: Apache-2.0 (fine), very active cadence (good), single-vendor (longbridge) and pre-1.0 (0.9.x, so API may move). Acceptable, but a conscious decision, recorded in ADR 0007, not a silent import. It also replaces the "pin Zed git + thin shell" mitigation from ADR 0001, since gpui-kit owns the GPUI pin.

## Verdict

Do not recode the editor. Adopt gpui-component as the foundation, pending one spike: can its document view host an inline custom canvas block. That spike is the highest-value next action and is cheap relative to building an editor.
