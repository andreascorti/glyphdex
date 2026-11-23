# Phase 4 report: glyphdex-export

Crate `crates/glyphdex-export` (no gpui, deps only in its own Cargo.toml). Branch `phase-4-export`.

## What exists
- `Backend` trait: `export(&Note, stem) -> Export { files, warnings }`; `Export::write_to(dir)`.
- `diagram`: canvas payload to SVG via glyphdex-draw (pasted images baked in as base64 `<image>`), SVG to PNG via resvg at 2x.
- `svgmd::SvgMarkdown` (ADR 0003): `{canvas: id}` becomes `![id](stem-id.svg)`, the frontmatter `canvases:` key is removed (frontmatter dropped if empty), every other byte is copied. mermaid/plantuml and wikilinks pass through.
- `adf::Adf` (ADR 0006): headings, paragraphs, marks (strong, em, code, strike, link), lists, taskList/taskItem (deterministic localId), tables, codeBlock, blockquote, rule, callouts to `panel`, canvases to `mediaSingle`. Outputs `stem.adf.json`, `stem-id.png`, `manifest.json`.
- `examples/export_note.rs`: `export_note <note.md> <out-dir> --format svg-md|adf`.

## ADF validation
Official `@atlaskit/adf-schema` 57.7.44, `dist/json-schema/v1/full.json` (from unpkg), vendored in `tests/fixtures/adf-full.json`, checked with the `jsonschema` crate (draft 4). Every ADF document in the unit, golden and real-data tests is validated.
- 25 of 25 real vault notes validate (final run). The first run rejected 1 of 25 (`Summary flo.md`): bold around inline code gave a text node with `strong` and `code`, which ADF forbids. Fixed (only link marks survive beside `code`) with a regression test.
- Plus the golden sample and the synthetic real-drawing note, both valid.

## Warnings emitted (never faked)
`wikilink` (no Confluence page id), `embed` (`![[x]]`, includes Excalidraw embeds), `mention` (`@name` token, ADF mentions need account ids), `relative-link`, `local-image`, `html`, `callout` (unknown type mapped to note), `task-state` (cancelled to DONE+strike, in-progress to TODO), `task-in-quote`, `structure` (node the container cannot hold), `canvas-unrendered`, `diagram-unrendered`.
Real run over 25 notes: 23 warnings (13 embed, 7 wikilink, 2 diagram-unrendered, 1 mention).

## Diagram
Real drawing `assets/uicortex-hld.excalidraw.md` (64 elements) loaded via glyphdex-draw, put in a `canvases:` payload, exported by both backends. Viewed PNG: boxes, labels, arrows and the nested frames render correctly (2293x3097 px).
`$KIROCREW_SCRATCH/export-out/synthetic/adf/synthetic-real.png` (SVG in `synthetic/svg-md/`).

## Limits and gaps
- mermaid/plantuml have no renderer in the repo: ADF exports them as a code block plus a `diagram-unrendered` warning, not a `mediaSingle`. svg-md is unaffected (pass-through).
- glyphdex-draw renders images as placeholder boxes; export patches the `<image>` in by matching that rect (`shortcut` comment in `diagram.rs`). Replace when the renderer draws images.
- ADF JSON keys come out alphabetical (serde_json without `preserve_order`; not enabled to avoid touching other crates).
- Real-vault tests need `GLYPHDEX_VAULT`; `--ignored`.

## ADR notes
- ADR 0006 says "paste or file" but ADF media cannot be pasted without an uploaded attachment id; the PNG plus manifest placeholder step is mandatory, not optional. Worth stating.
- ADR 0003 and docs/technical/03-note-model.md says nothing about removing the `canvases:` payload from the export; implemented as drop. Also unspecified: SVG file naming (`stem-id.svg`) and unrendered or missing payloads (left as the placeholder plus a warning).
- docs/integrations/09-export-backends.md table maps wikilinks to "page link if a mapping exists"; no mapping exists yet, so always plain text.
- ADF has no place for note frontmatter title; it is not exported.
