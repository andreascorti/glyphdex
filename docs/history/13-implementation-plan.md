# implementation plan

How to build the MVP, sequenced so the riskiest unknowns are proven before any polish. This expands `07-mvp-plan.md` from milestones into concrete workstreams, crates, and acceptance checks. The MVP target: open a glyphdex vault, edit notes with inline canvas blocks, draw and round-trip the user's architecture diagrams, search, and the Home dashboard, natively and lighter than Obsidian.

## Readiness

Validated by spikes: GPUI builds and renders here; the editor is reused from gpui-component; the inline canvas block is implementable via its public `MarkdownPlugin` API. Not yet prototyped: the connector-binding geometry (DE3), the single largest remaining risk. The plan reaches DE3 early (phase 3) rather than last.

## Workspace layout

A Cargo workspace. Crates split so the core is UI-independent and testable, and the CLI/MCP are thin adapters (ADR 0005/0006).

```
glyphdex/
  crates/
    glyphdex-core      vault, note model (blocks), parser, SQLite index, task/link queries
    glyphdex-draw      diagram engine: scene model, Excalidraw schema IO, SVG renderer, layout (AG4)
    glyphdex-export    export backends over the note model: markdown+SVG, ADF
    glyphdex-app       GPUI app on gpui-component: editor, canvas MarkdownPlugin, panels, Home
    glyphdex-cli       headless ops (post-MVP): export, index, new, render
    glyphdex-mcp       agent seam (post-MVP): create_note, search_notes, insert_drawing, ...
  docs/
```

Dependencies: `glyphdex-app` depends on `gpui-kit` (pins GPUI). `glyphdex-core` and `glyphdex-draw` avoid any GPUI dependency where possible so they unit-test without a window. Rust is pinned to 1.100.0 via `rust-toolchain.toml` (see Phase 0).

## Phases

### Phase 0: skeleton and the stack (de-risk the integration) - DONE 2026-11-16
- Cargo workspace with one member for now (`glyphdex-app`); the other crates arrive in their own phases rather than as empty shells. `gpui-kit` pinned to `=0.9.1` in `[workspace.dependencies]`.
- `glyphdex-app`: a window via gpui-component rendering the markdown `TextView` on a hardcoded sample note (`crates/glyphdex-app/assets/sample-note.md`), light/dark synced to the OS via `Theme::sync_system_appearance`.
- `scripts/bundle-macos.sh` builds `Glyphdex.icns` from the app icon set (now `assets/app-icon/Glyphdex.iconset`, see `../project/14-brand-assets.md`) and assembles `target/bundle/Glyphdex.app` with the icon.
- Toolchain finding: gpui-kit 0.9.1 (`gpui-pre-macos 0.3.12`) does not compile on Rust 1.96 (`Option::map_or_default` was unstable). `rust-toolchain.toml` pins 1.100.0 for this project only; the global default is untouched. No MSRV is declared upstream, so expect this to recur on gpui-kit upgrades.
- Verified: `cargo build`, `cargo fmt --check`, `cargo clippy -D warnings` clean; the app bundle launches, stays up, and opens a 1536x1128 window; bundle Info.plist valid, icns valid, ad-hoc signed. NOT verified by the agent: rendered pixels and the Dock icon (macOS privacy blocks agent screenshots); the user confirms visually.
- Acceptance: the app opens with the Glyphdex icon in the Dock, shows styled markdown, light/dark follows the OS.

### Phase 1: the note model and vault (core, no UI risk) - DONE 2026-11-16, merged to main
- Delivered in `glyphdex-core` (4 commits); see `research/phase-1-core-report.md`. Real vault: 667 of 667 notes round trip byte-identical; 447 tasks, 545 wikilinks, 230 tags; FTS5 available. Week start is a parameter (Sunday inferred, not configured).
- `glyphdex-core`: parse a note into blocks (markdown, task, tag, wikilink, mermaid placeholder, canvas placeholder); frontmatter with the segregated canvas payload (A-prime); write back losslessly.
- Vault: open a folder, file-tree model, file-watcher, atomic save.
- SQLite index: notes, tags, links, tasks; FTS5 over extracted prose + in-canvas text labels (S3).
- Acceptance: round-trip a note byte-faithfully; index a folder; query "notes linking to X" and "tasks due this week" from SQLite. All unit-tested headless.

### Phase 2: the inline canvas block (prove the keystone early)
- BUILT 2026-11-16 (branch `phase-2-inline-canvas`, not merged): GPU scene painter mirroring the SVG renderer, and a `MarkdownPlugin` that renders `{canvas: id}` from the frontmatter payload inline. Headless paint log confirms the demo drawing paints; pixels not yet confirmed by the user. Real-vault drawings use Obsidian `.excalidraw.md`, so they need import (post-MVP) to show.
- `glyphdex-draw`: scene model + read the Excalidraw element schema (rectangle, ellipse, line, arrow, text, image); render read-only to the screen.
- `glyphdex-app`: a `MarkdownPlugin` that parses the `{canvas: id}` placeholder and renders the canvas entity inline in the document flow; confirm focus/event routing between editor text and the embedded canvas (the one integration detail flagged in ADR 0007).
- Acceptance: open one of the user's real notes with an embedded diagram and SEE the diagram rendered inline, read-only. The "it is real" moment, and it validates the whole glyphdex premise.

### Phase 3: editing + connector binding (the top risk, reached early)
- Editing model DONE 2026-11-16, merged (see `research/phase-3-draw-editing-report.md`): undoable commands with drag merging, hit testing, create/move/resize/delete/z-order, text in containers, binding on create and drag. All 71 drawings round trip with identical element lists; 500+ move-then-undo restores exactly. Arrow labels follow their arrow (oracle 223/279 within 1px, failures attributed to stale files, not checked one by one) and the SVG renderer cuts the arrow behind its label like Excalidraw. Canvas editor wired into the app 2026-11-16: "Edit drawing" button or double-click on an inline drawing opens a full-pane editor (tools V R O D A L T, select, marquee, move, resize handles, arrow ends that bind, double-click to edit text or labels, undo/redo, scroll to pan, Cmd+scroll to zoom, Fit). Each change is written into the note's frontmatter payload, re-parsed to verify, and autosaved. Tested headlessly including a simulated mouse drag in a real window. Gaps: arrows bind only near a shape's outline, not when started inside a filled shape as Excalidraw does; canvas undo is separate from text undo (ED5 not done); no copy/paste or styling panel yet. Gaps: text size is a 0.6em estimate with no wrapping; resize ignores rotation and groups.
- DE3 spike DONE 2026-11-16 (merged; see `research/de3-connector-binding-spike.md`): binding geometry ported and validated on 1090 real ends (90.5% at 1px, 95.8% on the comparable subset); 0 elbowed arrows so elbow routing is out of MVP. Open: arrow-bound labels (279 in the vault) must follow their arrow, and the renderer must leave a gap behind arrow labels.
- Canvas editing: select, move, resize, multi-select, delete, create shapes, inline text editing; text bound inside a shape (the label pattern).
- DE3: arrows that bind to shapes and re-route on move. Prototype this in isolation first (a throwaway scene with two boxes and a bound arrow) before wiring into the full editor.
- Acceptance: reproduce a bound-arrow diagram from the vault, move a box, arrow re-routes correctly. If DE3 proves harder than expected, this is where we learn it, with the rest of the app already standing.

### Phase 4: save round-trip + SVG export
- Export DONE 2026-11-16, merged (see `research/phase-4-export-report.md`): `glyphdex-export` with a markdown+SVG backend and a Confluence ADF backend. 25 of 25 real notes validate against the vendored official adf-schema 57.7.44. Not yet: mermaid/plantuml rendering (exported as code plus a warning), a button in the app, and a check of how Confluence itself renders the paste. ADF media needs an uploaded attachment id, so the `manifest.json` upload step is mandatory, not optional.
- Write canvas edits back to the note (A-prime payload).
- `glyphdex-export`: SVG renderer over the scene model (A4), one-way (A3 deferred); export a note to portable markdown with diagrams as SVG.
- Acceptance: edit a diagram, save, reopen; export a note and open the SVG in a browser; diff glyphdex SVG against Excalidraw's own SVG for fidelity.

### Phase 5: the note app shell
- PARTIAL 2026-11-16 (branch `phase-5-note-shell`, stacked on `phase-2-inline-canvas`): vault sidebar, edit/preview toggle with the gpui-component `Editor` (markdown source) and 700 ms debounced autosave, conflict refusal when the file changed on disk, flush on note switch, wikilink navigation (resolve by title, shallowest path wins), backlinks panel, FTS5 search in the sidebar, index cached in `~/Library/Caches/glyphdex/` (never inside the vault). 28 app tests, including 6 headless UI tests that type through the real window input path.
- Not yet: live preview (ED1, the target), `[[` autocomplete, rename-updates-links, file watcher (external edits show on reopen only), command palette, crash-recovery snapshots, unified undo with canvas edits.
- Findings: `EditorState::set_value` emits no `Change` event (so loading a note never dirties it, but tests must type through `simulate_input`). gpui-kit's own `test-support` feature fails to resolve (its weak `gpui-fast?/` features pull gpui-fast-web, whose exact pins conflict), so the app enables `test-support` on `gpui-pre` directly.
- Editor behaviors (live preview is provided by gpui-component; wire glyphdex blocks, callouts, smart paste).
- Links: `[[` autocomplete (Nucleo), navigation, unresolved-creates-note, backlinks panel, rename-updates-links.
- Search: global FTS5 search UI + Nucleo quick-switcher; command palette.
- Baseline requirements (doc 12): unified undo across text and canvas, panes, outline, crash recovery.
- Acceptance: the five core features usable end to end on a real vault.

### Phase 6: Home dashboard
- Task-query blocks (overdue/today/this week/backlog) and the contribution graph as read-only computed blocks (H3); Home opens on startup.
- Acceptance: the Home note matches the shape of today's Obsidian Home, driven from the SQLite index.

## Explicitly post-MVP (do not build yet)

Bulk vault import; glyphdex-mcp and agent authoring (insert_drawing, AG2/AG4); glyphdex CLI; Confluence/ADF export (clipboard mode is an early candidate, REST push later); round-trippable SVG (A3); graph view; collapse-to-thumbnail canvases.

## First commit

Phase 0 only (done, uncommitted: the repo was initialized locally on `main` with no commits yet). Each phase is its own feature branch and PR (per the user's one-PR-per-logical-change preference), cut sequentially off the previous merged branch. The agent does not open PRs; the user does.

## The one risk to watch

DE3 (connector binding) in phase 3. Everything before it is low-risk (proven stack, reused editor, straightforward core). If DE3 is hard, the app still stands as a markdown + read-only-diagram tool while it is solved. Nothing else in the plan is likely to surprise.
