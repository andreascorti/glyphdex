# editor

The markdown editing experience. This is most of the app and the biggest MVP risk (a rich text editor is hard to build natively). Functional behaviors are taken from what works in Obsidian (live-preview editing) and the GitHub markdown editor (CommonMark + GFM). glyphdex matches those behaviors; it does not invent a new editing paradigm.

## Editing mode: live preview (from Obsidian)

User-facing names: Read (preview), Edit (live preview, typed in place) and Markdown (raw source). The names below are the internal ones.

**Status:** shipped. Live preview is Glyphdex's own editor (ADR 0009, crates `glyphdex-live` and `glyphdex-app/src/live_editor`): one continuous editor where the syntax shows only on the caret lines, with smart completion (ADR 0010). Source (raw markdown) is the other flavour. The older block editing (ADR 0008) is still selectable as "blocks" in `edit_mode`.

A single surface where markdown renders formatted in place while you type, and the raw syntax reveals only on the line/block the cursor is in. Not a split source/preview pane by default.

- Typing `**bold**` shows bold; placing the cursor inside reveals the `**` markers for editing.
- Headings, lists, quotes, tables, code blocks render live.
- A raw-source toggle is available for a note or globally, but live preview is the default.

## Markdown flavor (from GitHub editor)

CommonMark plus GitHub Flavored Markdown:

- headings, bold, italic, strikethrough, inline code
- bullet/numbered lists, nested lists
- task list items `- [ ]` / `- [x]` (the task feature parses these, see `08-homepage-and-tasks.md`)
- tables (GFM pipe tables)
- fenced code blocks with language label and syntax highlighting
- block quotes, including callouts (Obsidian `> [!note]` style, used heavily in the vault Home)
- horizontal rules, links, images, autolinks
- footnotes (used in the vault)
- frontmatter (YAML), which also holds segregated canvas payloads (A-prime)

glyphdex-specific blocks layered on top: canvas placeholder `{canvas: id}`, mermaid/plantuml fences, dashboard blocks (task-query, contribution-graph).

## Editing affordances (from both)

- Keyboard formatting shortcuts (bold, italic, link, code).
- **Formatting toolbar** ([ADR 0015](adr/0015-formatting-toolbar.md)), Edit (live) mode only: a fixed bar under the tabs and a floating bar over a text selection, so a writer needs no Markdown. Read and Markdown modes show none. The fixed bar has a Paragraph / Heading 1 to 4 dropdown, bold, italic, strikethrough, inline code, link; bulleted, numbered and task lists with indent and outdent; quote, callout (note, tip, warning), code block, divider, table (size menu); link to a note (opens the `[[` completion), drawing and Mermaid. Buttons show the formatting at the caret and the dropdown shows the current heading level. On a narrow window the groups move into a More menu, insert group first. The floating bar carries heading, bold, italic, strikethrough, code and link. Shortcuts: link Cmd+Shift+K, bullets Cmd+Shift+8, numbers Cmd+Shift+7, tasks Cmd+Shift+9, quote Cmd+Shift+., code block Opt+Cmd+C, with the existing Cmd+B, Cmd+I, Cmd+Shift+X, Cmd+Shift+C and Cmd+1 to 3, shown in the tooltips. Every button is one undo step. The edits are pure functions in `glyphdex_live::format` (`toggle_list`, `toggle_quote`, `toggle_callout`, `code_block`, `insert_link`, `insert_table`, `insert_rule`, `insert_mermaid`, `set_heading`, `active_formats`).
- Paste: smart paste of a URL onto selected text makes a link (GitHub behavior); paste an image saves it as a content-addressed sidecar and inserts a reference (Obsidian behavior).
- List continuation and auto-indent/outdent; checkbox toggle on click.
- Slash or markdown-trigger insertion of blocks (table, code, canvas, mermaid) is a nice-to-have, not MVP-blocking.
- Drag to reorder is post-MVP.

## The editor foundation: reuse, do not hand-build

Measured evidence (see `history/research/gpui-text-input-spike.md`) showed GPUI gives shaping + IME but no editor. But an existing production library covers it: `gpui-component` / `gpui-kit` (longbridge, Apache-2.0) ships a rope-backed editor stable at 200K lines, IME, edit history, selection, scrolling, Tree-sitter highlighting, and native Markdown, plus the app chrome. See `history/research/gpui-editor-libraries.md` and ADR 0007.

Decision (accepted): build on gpui-component rather than recode the editor. The behaviors below still define the target; most are provided rather than built. The gating question (can its document view host glyphdex's inline canvas block, A-prime) is RESOLVED YES: gpui-component's TextView exposes a public `MarkdownPlugin` trait with a block `render -> impl IntoElement`, and ships `frontmatter.rs` as a working block-plugin example. The inline canvas is implemented as such a plugin. See `history/research/gpui-embed-canvas-spike.md` and ADR 0007.

## Undo/redo (unified)

One undo stack per note covering both text edits and canvas edits, so the user never wonders which undo they are in. Designed now so it is not retrofitted; see `12-requirements.md`.

## Decisions

| id | decision |
|---|---|
| ED1 | Default editing mode is live preview (Obsidian-style), raw-source toggle available |
| ED2 | Markdown flavor is CommonMark + GFM, plus Obsidian callouts and footnotes, plus glyphdex blocks |
| ED3 | Smart link/image paste behaviors matching GitHub and Obsidian |
| ED4 | Editor foundation: build on gpui-component (reuse editor/IME/markdown/highlighting), not hand-built; inline canvas via its public MarkdownPlugin API, spike-confirmed (ADR 0007) |
| ED5 | One unified undo stack per note across text and canvas |
