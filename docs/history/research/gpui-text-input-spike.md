# GPUI text-input spike

Date: 2026-11-13. Follow-up to the viability spike. Question: how much of a text editor does GPUI give for free. Method: read and quantify GPUI's own `input.rs` example (the canonical "how to do text input in GPUI"), from the pinned Zed checkout already on disk.

## Headline

GPUI gives you text LAYOUT, SHAPING, and the OS INPUT PLUMBING. It does NOT give you an editor. Its own example for a SINGLE-LINE text box is 912 lines and hand-implements 49 methods. Everything above raw glyph layout is yours to write.

## What GPUI provides (for free)

- Text shaping and layout: `ShapedLine`, `x_for_index`, `closest_index_for_x` (pixel <-> character mapping). This is the genuinely hard graphics/i18n part, and it is done.
- The OS input contract: `EntityInputHandler` / `ElementInputHandler` wire into the platform IME so dead keys, CJK composition, the macOS character palette, and the virtual keyboard all route to your widget.
- Focus (`FocusHandle`), keybinding/action dispatch (`actions!`), clipboard (`ClipboardItem`), mouse events, and a custom `Element` hook with `request_layout` / `prepaint` / `paint`.

## What you must build yourself (the 912 lines)

- The editing model: selection range, cursor offset, selection-reversed flag, marked (IME-composing) range.
- Every editing operation: left/right/home/end, select-left/right, select-all, backspace, delete, copy/cut/paste, insert. Each is a hand-written method.
- All eight `EntityInputHandler` methods: `text_for_range`, `selected_text_range`, `marked_text_range`, `unmark_text`, `replace_text_in_range`, `replace_and_mark_text_in_range`, `bounds_for_range`, `character_index_for_point`. This is the IME correctness contract.
- UTF-8 <-> UTF-16 index conversion everywhere (macOS IME speaks UTF-16; Rust strings are UTF-8) and grapheme-cluster boundary logic (`previous_boundary`/`next_boundary` via unicode-segmentation). 51 references to this fiddly correctness work in one single-line box.
- Manual `Element` layout/prepaint/paint: compute the shaped line, position the cursor quad, draw the selection quad.

## The multi-line gap

That example is SINGLE-LINE (one `ShapedLine`). glyphdex needs multi-line with soft wrap, vertical cursor movement, scrolling, and per-block live-preview markdown decoration. None of that is in the example. Multi-line is materially harder: a wrapped document is many shaped lines with a mapping between document offsets and (line, x) positions, plus up/down cursor motion that must respect wrap. This is the part where a naive build gets slow or buggy.

## Decision input for ADR 0007

Two substrates, re-evaluated with this evidence:

1. Build directly on GPUI primitives. The `input.rs` example IS this path at single-line scale. Multiplying it to a wrapped multi-line markdown editor with an undo stack is a large, correctness-heavy effort (IME + UTF-16 + grapheme + wrap + undo). Full control, native integration, highest effort.
2. Model on a rope crate, render over GPUI. Use a mature text-buffer (rope) for the document model, edits, and multi-line/large-file performance; keep GPUI for shaping (`ShapedLine`) and the `EntityInputHandler` IME contract. This removes the buffer-model and large-file-performance reinvention but you still write the IME glue, the offset<->(line,x) mapping, and the decoration layer.

Recommendation (now that the cost is measured): path 2, a rope-backed model with GPUI for shaping and IME. Rationale: the single most error-prone parts that a rope does NOT solve (IME, UTF-16, grapheme boundaries) must be written either way, but the parts a rope DOES solve (efficient multi-line editing, large-document performance, a clean undo/edit model) are exactly where path 1 would hurt most at multi-line scale. Do not hand-roll the buffer.

This stays a recommendation, not a lock, until a multi-line prototype exists. But the risk is now sized: a usable glyphdex editor is a multi-week effort regardless of path, and it is the single largest piece of the MVP. The connector-binding drawer risk (DE3) is smaller than this.

## Verdict

GPUI is viable for the editor but gives no editor. Budget the editor as the dominant MVP cost. Prefer a rope-backed model over GPUI shaping + IME (path 2). Prototype multi-line wrap + cursor before committing the substrate.
