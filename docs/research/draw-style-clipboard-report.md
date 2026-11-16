# glyphdex-draw: inside binding, styles, clipboard

Branch `feat-draw-style-clipboard`. All changes are additive and inside `crates/glyphdex-draw/`.

## API added

```rust
// edit::style (re-exported from glyphdex_draw::edit)
pub struct StylePatch { stroke_color: Option<String>, background_color: Option<String>,
  fill_style: Option<FillStyle>, stroke_width: Option<f64>, stroke_style: Option<StrokeStyle>,
  opacity: Option<f64> /*0..=100*/, roundness: Option<Roundness>, font_size: Option<f64>,
  text_align: Option<TextAlign> }            // Default, Clone, PartialEq; is_empty()
pub enum FillStyle { Hachure, CrossHatch, Solid, Zigzag }   // as_str(), parse()
pub enum StrokeStyle { Solid, Dashed, Dotted }              // as_str(), parse()
pub enum Roundness { Sharp, Round }
pub enum TextAlign { Left, Center, Right }                  // as_str(), parse()
// Command (two new variants)
Command::SetStyle { ids: Vec<String>, patch: StylePatch }   // label "set-style"
Command::Paste { elements: Vec<Element> }                   // label "paste", batch create
// Editor
pub default_style: StylePatch                               // applied inside create_shape/linear/text
pub fn set_style(&mut self, &StylePatch) -> Result<Option<ChangeDescription>, EditError>
pub fn selection_style(&self) -> StylePatch
pub fn copy_selection(&self) -> Option<String>
pub fn cut_selection(&mut self) -> Result<Option<String>, EditError>
pub fn paste(&mut self, json: &str, at: Option<P>) -> Result<Vec<String>, EditError>
pub fn duplicate_selection(&mut self) -> Result<Vec<String>, EditError>
```

## Ported from Excalidraw

- Inside binding: `collision.ts` `isHittingElementNotConsideringBoundingBox` picks `isInsideCheck` when `isElementDraggableFromInside` (non-transparent background). Applied to `hovered_for_binding`. Note: v0.17.6 `bindingBorderTest` itself uses only `isOutsideCheck`, so this follows later Excalidraw and the brief, not 0.17.6 literally. Topmost wins (reverse z order, as `getElementAtPosition`). Transparent shapes keep the old outline-only rule.
- Also from `binding.ts`: `isLinearElementSimpleAndAlreadyBoundOnOppositeEdge`, so a 2-point arrow never binds both ends to one shape. Needed now that a short arrow can sit inside one filled shape. This changes the old edge case "drag an end onto the shape the other end is bound to": it now stays unbound, as in Excalidraw.
- Re-routing needed no change: `calculate_focus_and_gap` clamps gap to at least 1 and `reroute_arrow` intersects the adjacent-to-focus line with the outline, so the end lands on the outline.
- Style: `actions/actionProperties.tsx`. Stroke colour and opacity use `changeProperty(..., true)` so bound labels follow; background, fill, width, style and roundness do not. Roundness: rectangle `{"type":3}`, diamond/line/arrow `{"type":2}`, sharp `null`; ellipses and elbow arrows ignore it. Text takes only colour and opacity as shape props.
- Clipboard: `duplicateElement` behaviour (fresh id, seed, groupIds; bound-text remap from `textElement.ts`).

## Oracle (real vault, 71 drawings, read-only)

Before and after are identical: 986/1090 ends at 1 px (90.46%), comparable subset 942/983 (95.83%), arrow labels 223/279 (reroute off) and 207/279 (on). The oracle never calls the hover code, so identical numbers are expected; the behaviour change is covered by `tests/inside_binding.rs`.

## Tests

`tests/inside_binding.rs` (5): rect/ellipse/diamond deep inside, transparent unchanged, topmost wins, `drag_arrow_end` bind and unbind, same-shape guard. `tests/style_clipboard.rs` (15): SetStyle undo/redo, label colour, roundness types, font size growing the container, selection_style mixed/shared, invalid patches, default_style in one undo step, copy format, paste remap/drop/centre/plain drawing/errors, cut, duplicate, JSON round trip.

## Not done or limits

- Labels are not re-wrapped on font size change (existing `shortcut`); text width uses the host `measure`.
- `default_style` is not applied to labels made by `add_label`.
- Paste does not re-bind pasted arrows to non-pasted shapes, and drops `frameId`.
- No merge key on SetStyle (a slider drag makes one entry per call; hosts can call once on release).
