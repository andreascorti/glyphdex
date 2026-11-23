# agent integration

glyphdex is AI-native. The user's real workflow is: brainstorm with an assistant, the assistant produces structured content, it lands in the vault. The friction today is the last mile: the assistant emits markdown in a chat window and the user copy-pastes it into Obsidian, losing canvas blocks, tasks, and tags in translation. glyphdex closes the loop by making the vault writable by an agent in the native format.

## Principle

An agent does not poke at glyphdex internals. It produces glyphdex-format documents through a stable seam. The foundation is a documented, stable note format (see `../technical/03-note-model.md`); everything else is a way of producing it.

## Three seams, increasing in power

1. **File-drop (works day one).** The vault is plain files. An agent writes a `.md` into the vault folder; the file-watcher indexes it. The agent only needs the text format.
2. **Authoring library/spec.** A published format spec plus a helper so an agent can emit prose, tasks with the date syntax, tags, wikilinks, and diagrams.
3. **glyphdex-mcp (headline).** An MCP server exposing `create_note`, `append_section`, `search_notes`, `add_task`, `insert_diagram`, and `insert_drawing`. Reproduces the brainstorm then native-note loop from any MCP-capable assistant, no copy-paste. Built 2026-11-16 (`crates/glyphdex-mcp`, see its README): stdio JSON-RPC, tools `list_notes`, `read_note`, `search_notes`, `create_note`, `append_section`, `add_task`, `insert_drawing`; add-only, vault-confined, optional `--read-only`.

## Can an agent write a drawing? Yes, at the intent level.

This is the crux. An agent must NOT hand-write raw canvas coordinates (36 KB of absolute positions): it is bad at visual layout and would produce ugly, overlapping diagrams, and the JSON is noisy and error-prone to emit. Instead, the agent writes a **high-level drawing description**, and glyphdex compiles it into a real, editable canvas block via **auto-layout**.

Two authoring paths for agent-produced diagrams:

- **Text-sourced (Mermaid/PlantUML).** The agent writes `graph LR; gateway --> workerA` as a text block. Rendered by the light engine. Perfect for agents, no layout needed. Stays editable as text.
- **Intent-to-canvas (the bridge).** The agent writes a compact, declarative description of nodes and edges (an agreed "drawing intent" schema: boxes with labels, arrows between them, groups), and glyphdex runs a **layout pass** (a standard graph layout such as layered/force-directed) to assign coordinates and emit a genuine `glyph-canvas` block. The result is a native editable drawing the user can then hand-tune on the canvas.

So the rule: **agents express drawings as nodes-and-edges intent; glyphdex owns geometry.** Humans draw by hand on the canvas; agents describe, and glyphdex lays out. Both converge on the same editable canvas block.

### `insert_drawing` (MCP) shape (illustrative)

```
insert_drawing(
  note: "003 Portal/Modularity",
  anchor: "## Data flow",
  intent: {
    nodes: [
      { id: "gw", label: "Gateway", shape: "rect" },
      { id: "wa", label: "Worker A", shape: "rect" },
      { id: "wb", label: "Worker B", shape: "rect" }
    ],
    edges: [
      { from: "gw", to: "wa", label: "dispatch" },
      { from: "gw", to: "wb" }
    ],
    layout: "layered-lr"
  }
)
```

glyphdex lays this out and writes a real canvas block the user can open and edit. The agent never touches a pixel.

## Decisions

| id | decision |
|---|---|
| AG1 | Vault is plain files with a documented stable format; a file-watcher indexes external writes |
| AG2 | Agents author diagrams as text (Mermaid/PlantUML) OR as nodes-and-edges intent; glyphdex owns layout and emits editable canvas blocks. Agents never write raw coordinates |
| AG3 | glyphdex-mcp server is the headline seam (`create_note`, `search_notes`, `add_task`, `insert_diagram`, `insert_drawing`); post-MVP, designed for from day one |
| AG4 | An intent-to-canvas layout pass is a first-class engine capability, shared by the MCP `insert_drawing` tool and by a future "bake Mermaid to editable canvas" action |

## Why AG4 is load-bearing

The same layout engine serves three features: agent-authored drawings, "bake a Mermaid diagram into an editable canvas," and any future "tidy up this diagram" command. Build it once as a model-level capability (intent graph in, positioned canvas elements out), independent of the UI and the MCP layer.

## CLI-in vs MCP: keep the agent host external

Decision: do NOT embed an agent/CLI into glyphdex as a conversation host. Drive glyphdex from the existing external agent (Kiro Crew) over MCP. The agent loop, memory, and model choice already live there and work well; rebuilding a worse version inside a notes app fights the lean/owned/local principle and couples the editor to one agent runtime. MCP is portable (any assistant can author glyphdex notes); an embedded CLI host is lock-in.

Nuance: a thin, NON-agent glyphdex command-line binary is still worth shipping, for scripting and headless ops, not conversation. For example `glyphdex export <note>`, `glyphdex index --rebuild`, `glyphdex new "title"`, `glyphdex render <canvas> --svg`. It is a scripting surface over the same core library. The MCP server wraps the same core (not the CLI text).

Clean layering:

```
glyphdex-core (Rust lib: vault, note model, index, layout, SVG export)
  ├── GPUI app      (the editor)
  ├── glyphdex CLI  (headless/scriptable ops: export, index, new, render)
  └── glyphdex-mcp  (agent seam; wraps the core, driven by an external agent)
```

| id | decision |
|---|---|
| AG5 | Agent host stays external (Kiro Crew) and drives glyphdex over MCP. glyphdex does not embed an agent runtime |
| AG6 | A thin glyphdex CLI over glyphdex-core provides headless/scriptable ops (export, index, new, render), not conversation. CLI and MCP are two thin adapters over one core |
