# export backends

Export is a transform that walks a note's blocks and rewrites each into a target format (established for SVG in ADR 0003). This generalizes: multiple export backends sit over the one note model. Adding a format is adding a backend, not a subsystem.

```
note (blocks: markdown | canvas | mermaid/plantuml | tasks | dashboard)
  backend: markdown + SVG   -> portable .md, readable anywhere
  backend: ADF (JSON)       -> paste or push into Confluence
```

Both backends reuse the diagram engine's image renderer (the same one built for SVG export). No new drawing code per backend.

## Confluence / ADF export

ADF (Atlassian Document Format) is the typed JSON document model Confluence Cloud uses. The user's frequent workflow is to ask an agent to produce ADF to paste into Confluence, the enterprise knowledge tool. glyphdex produces it natively.

### Block-to-ADF mapping

| glyphdex block | ADF node |
|---|---|
| headings, paragraphs, lists, tables | native ADF nodes (ADF's home turf) |
| task checkbox | ADF taskList / taskItem (native action items) |
| code fence | ADF codeBlock |
| canvas (drawing) | render to image, embed as ADF mediaSingle |
| mermaid / plantuml | render to image, embed as mediaSingle |
| wikilinks | plain text or Confluence page link if a mapping exists |

Canvas blocks become images via the existing SVG/PNG renderer. The Confluence backend is an ADF JSON assembler plus a reused image renderer.

### Honest caveats (from prior Confluence work)

- Confluence renders SVG inconsistently as embedded media; many setups prefer PNG for reliable inline rendering. The Confluence backend renders diagrams to PNG (or offers PNG/SVG as an option), even though the portable-markdown backend uses SVG. Same renderer, different raster target.
- ADF images are not inline bytes; Confluence media references an uploaded attachment by id. So paste and push are different (below).
- @-mentions, status lozenges, and internal page links do not survive a blind paste; they need Confluence-side ids. Export emits plain equivalents and flags them, never fakes them.

### Two delivery modes

1. Clipboard/file (simpler): produce ADF JSON plus rendered diagram images alongside. The user pastes into Confluence or hands the ADF to an agent. Matches today's workflow, with the format correct and diagrams pre-rendered.
2. Direct push (post-MVP): glyphdex or the MCP server calls the Confluence REST API to create/update a page, uploading diagram images as attachments and referencing them in the ADF. "Publish this note to Confluence" becomes one action.

### Agent fit

"Turn this note into ADF" and "publish to Confluence" are natural MCP tools reusing this backend. Confluence export is useful as a standalone glyphdex command and as an agent capability, reinforcing the MCP decision (ADR 0005).

## Decisions

| id | decision |
|---|---|
| EX1 | Export is pluggable backends over one note model; adding a format is adding a backend |
| EX2 | Confluence/ADF export is a backend that assembles ADF JSON and reuses the diagram image renderer |
| EX3 | Confluence diagrams render to PNG (or PNG/SVG option) for reliable inline rendering, unlike the SVG markdown backend |
| EX4 | Two delivery modes: clipboard/file (earlier), direct REST push (post-MVP) |
| EX5 | Non-portable Confluence constructs (@-mentions, status, page links) are emitted as plain equivalents and flagged, never faked |
