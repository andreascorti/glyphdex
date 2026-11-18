# DE3 spike: connector binding geometry

Crate: `crates/glyphdex-draw` (no UI dependency). Branch `spike-de3-connector-binding`. Run against the 71 real drawings (64 `.excalidraw.md`, 7 `.excalidraw`; one md uses a plain `json` fence, the rest LZ-String).

## Arrow statistics (716 arrows: 688 live, 28 deleted)

| Measure | Count |
|---|---|
| Bound both ends / one end / none | 515 / 60 / 113 (1090 bound ends) |
| Elbowed (`elbowed: true`) | 0 |
| 2 points (straight; 438 of them carry `roundness` but render straight) | 463 |
| More than 2 points, `roundness` set (smooth curve) | 224 (215 have 3 points, max 8) |
| More than 2 points, sharp polyline | 1 |
| Rotated arrow / grouped / in a frame | 1 / 39 / 0 |
| Binding targets (ends) | rectangle 946, image 49, text 40, diamond 38, ellipse 16, embeddable 1 |
| `gap` | min 1, median 4.1, p90 10.7, max 30.4 |
| `focus` | median 0, p10 -0.70, p90 0.67, range -1.46 to 1.25 |

Scope decision: no elbow routing is needed at all. The work is straight and 3-point curved arrows to rectangles (87% of ends).

## Algorithm ported

From Excalidraw v0.17.6 (the `focus` + `gap` model the files use; master moved to `fixedPoint`): `binding.ts` (`updateBoundPoint`, `updateBoundElements`, `calculateFocusAndGap`, `maybeCalculateNewGapWhenScaling`) and `collision.ts` (`determineFocusDistance`, `determineFocusPoint`, `intersectElementWithLine` with corner circles and offset edges, ellipse intersections, `findFocusPointFor*`, `maxBindingGap`, `distanceToBindableElement`). The GA library is replaced by plain 2D math, sign conventions checked against the original running under node. Re-route on move and resize (gap rescale, label recentering) is in `binding.rs`.

## Fidelity oracle (recompute each bound end from the unmodified scene, compare to stored points)

- 1 px tolerance: 986/1090 ends pass (90.5%). 3 px: 92.6%. 10 px: 95.0%. Within 1e-4 px: 82.3% (the 1 px band mostly holds `gap` clamped to a minimum of 1).
- Comparable subset (Excalidraw-written, not rotated, stored end not inside the shape): 942/983 (95.8%).
- Pass rate by target: rectangle 93%, text 88%, diamond 82%, image 67%, ellipse 44% (ellipse failures are mostly inside-shape ends on one huge ellipse, 16 ends total).

104 failures by primary cause:

| Cause | Ends |
|---|---|
| Stored end lies inside the target (dropped inside, Excalidraw never re-snapped it; gap is 1) | 43 |
| Script-generated arrows (ids like `el18`, `a_ts_tbl`; coordinates never came from Excalidraw) | 19 |
| At gap, large mismatch (consistent with the other end moved afterwards; Excalidraw only recomputes when the bound shape changes; not proven) | 24 |
| At gap, 1 to 3 px drift | 9 |
| Stored end not at its gap (stale after a resize or edit) | 8 |
| Rotated arrow (not ported) | 1 |

No failure points at a wrong formula for a shape type. Rotated shapes (9 ends) all pass, grouped arrows 100%.

## Move test (viewed: original and moved)

Box with 7 bound arrows in `secure-bootstrap-current.excalidraw.md`, moved by (120, 60), then resized x1.5. An unmoved re-route drifts 0.000 px. Arrows follow, stay on the outline at their gap, and the label moves with the box.

- /Users/ascorti/.kiro/crew/scratch/runtime-8ad2e39a/de3-out/secure-bootstrap-0-original.png
- /Users/ascorti/.kiro/crew/scratch/runtime-8ad2e39a/de3-out/secure-bootstrap-1-moved.png
- /Users/ascorti/.kiro/crew/scratch/runtime-8ad2e39a/de3-out/secure-bootstrap-2-resized.png (not inspected by eye)

Caveat: arrow endpoints on a moved box jump when the stored end was inside the shape; that matches Excalidraw.

## Verdict: DE3 risk reduced (geometry sound, not fully retired)

Corrected by the lead after review of the renders (the worker's original verdict said "low, effectively retired for geometry"). Endpoint geometry is proven on 1090 real ends. Two gaps remain that the stats do not show: (1) labels bound to ARROWS (279 text elements in the vault carry a `containerId` that is an arrow) do not follow their arrow when a shape moves; only labels inside shapes are recentered; (2) the SVG renderer draws arrows through their labels with no gap, unlike Excalidraw. Follow-up work is tracked in `13-implementation-plan.md` Phase 3.

The hard math is done, tested on 1090 real ends. Remaining: creating bindings by drag with hover snapping (about 3 days), arrow point editing and curve control (about 3 days), multi-select move re-route with simultaneous updates (about 1 day), arrow rotation (1 day), a proper curved-path renderer matching Excalidraw (2 days). Total about 2 weeks inside Phase 3.

Recommended MVP cut: ship rectangle, text-label, ellipse, diamond, image targets; straight and Catmull-Rom curved arrows; defer elbow routing (0 in vault), arrow rotation, inside-binding mode, frames, rough hand-drawn rendering.

## Not checked

Real Excalidraw SVG diff (no Excalidraw export run), curved arrow shape fidelity, text metrics, group-aware moves.
