# Phase 3 draw editing model: report

Branch `phase-3-draw-editing`, crate `glyphdex-draw`. UI-free, additive API only.

## What exists

- `label`: arrow label placement ported from Excalidraw v0.17.6 (`getBoundTextElementPosition`, `getSegmentMidPoint`, the bezier arc-length mapping). `reroute_arrow` now repositions the label, so labels follow move and resize of bound shapes.
- `svg`: arrows are cut out behind their label. Excalidraw clears the arrow canvas (path and heads) under the label rectangle padded by 5 px (`renderElement.ts`, `drawElementFromCanvas`); a mask does the same. `svg::render_with(scene, false)` keeps the old look for comparisons.
- `edit`: `Editor` (scene, selection, history), `Command` (move, resize with 8 handles and shift aspect lock, delete, z order, create, set text, add label, move arrow end), `History` (delta based, merges drag ticks until `end_gesture`), `hit` (hit test, bounds, marquee, `hovered_for_binding`), `new` (element builders, id source, text measurer hook).
- Binding on edit: creating an arrow or dragging an end binds to the hovered shape within `maxBindingGap` and snaps to the gap; dragging away unbinds (back references kept in sync). Moving or resizing a shape re-routes its arrows. An arrow moved without its shapes detaches.
- `schema`: `parse` and `to_json` now keep explicit JSON nulls (`"frameId": null`, `"roundness": null`, ...) through a marker key in `Element::extra`, consumed by `to_json`/`to_value`. `serde_json` uses `float_roundtrip` (without it 4 drawings drifted by 1 ulp). `Scene::to_json`, `schema::json_equal`, `schema::first_diff` added.

## Numbers (real vault, 71 drawings, read-only)

- Arrow labels, stored position vs computed, within 1 px: 223/279 (79.9%). With a no-op re-route first: 207/279 (74.2%).
- Failures (56, no-reroute): 24 are far (over 50 px) from the path and 32 are near but off. All 2 and 3 point arrows, so the algorithm is exact there and the file is stale (arrow edited, label not moved, or script generated). Points: 2: 125/162 pass, 3: 97/116, 4: 1/1. Only one even multi-point curved arrow exists, so the bezier port is barely exercised.
- The 16 extra failures with re-route come from arrow ends that were stale in the file (the existing end oracle, 88%): re-routing moves the end and the label with it.
- JSON round trip of the element lists (numbers by value): 71/71 identical after the null fix. Before it: 1/71 (nulls dropped), then 67/71 (1 ulp float drift).
- `move` of every shape in every drawing then undo-all restores the exact element lists (more than 500 moves).

## Renderer gap

Excalidraw clips, it does not paint a background: the arrow and heads are cleared in the label box plus 5 px. Rendered `secure-bootstrap-current` before and after (viewed): `$KIROCREW_SCRATCH/draw-out/before.png` strikes through "1. index.html", "2. 302", "7. index.html + tokens", "9. forward"; `after.png` leaves a clean gap. Hand-drawn jitter is not reproduced (DE4).

## Public API for a UI host

`Editor::new(drawing)`, then `hit_test`, `select_at`, `select_rect`, `select_all`, `move_selection`, `resize`, `create_shape`, `create_linear`, `create_text`, `add_label`, `set_text`, `drag_arrow_end`, `delete_selection`, `reorder_selection`, `undo`, `redo`, `end_gesture` (call on pointer up). Set `editor.measure` to a real text measurer and `seed_ids` from entropy. `execute`, `undo`, `redo` return a `ChangeDescription { kind, label, ids, merged }` (serde Serialize) for a note-wide undo stack. Save with `editor.scene.to_json()`.

## Not done or wrong

- Specs: `docs/technical/04-diagram-engine.md` says labels follow on re-route; true, but stored files are 20 percent stale, so do not assert label positions on load.
- Text uses `estimate_text_size` (0.6 em per char), no wrapping; labels grow their container instead of wrapping. Resize does not re-wrap.
- Rotated shapes resize in the unrotated frame; no flip on drag past the opposite edge; no groups, frames, or multi-resize; element `version` is not bumped.
- Curved even multi-point label midpoint uses an exact Catmull-Rom curve, Excalidraw uses the rough.js jitter.
- The null marker leaks if a `Drawing` is serialized with serde directly; use `to_json`. `.excalidraw.md` write-back (LZ-String and note text) is not implemented.
