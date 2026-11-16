# ADR 0005: Agent integration via external MCP, agents author at the intent level

Status: accepted
Date: 2026-11-13

## Context

The user's real workflow is: brainstorm with an assistant, the assistant produces structured content, it lands in the vault. Today the last mile is copy-paste from a chat window, losing canvas blocks, tasks, and tags. glyphdex should let an agent write the vault in native format. Two sub-questions: where does the agent host live, and can an agent produce actual drawings.

## Decision 1: keep the agent host external, drive glyphdex over MCP

Do not embed an agent/CLI into glyphdex as a conversation host. Drive glyphdex from the existing external agent (Kiro Crew) over an MCP server.

**Pros:**
- The agent loop, memory, and model choice already live in Kiro Crew and work well; do not rebuild a worse host inside a notes app.
- MCP is portable: any assistant can author glyphdex notes.
- Matches the lean/owned/local principle; no coupling to one agent runtime.

**Cons:**
- Requires defining and maintaining an MCP tool contract.

A thin, non-agent glyphdex CLI over the same core is still worth shipping for scripting and headless ops (export, index, new, render). CLI and MCP are two thin adapters over one core (`glyphdex-core`). The user confirmed the CLI is post-MVP.

## Decision 2: agents author drawings at the intent level, glyphdex owns geometry

An agent must not hand-write raw canvas coordinates; it is bad at visual layout and the JSON is error-prone to emit. Two authoring paths:

- Text-sourced (Mermaid/PlantUML): the agent writes diagram text, rendered by the light engine.
- Intent-to-canvas: the agent writes a nodes-and-edges intent (boxes with labels, arrows between them), and glyphdex runs an auto-layout pass to emit a genuine editable canvas block the user can then hand-tune.

Rule: agents describe drawings as intent; glyphdex assigns coordinates. Humans draw by hand; agents describe; both converge on the same editable canvas block.

## Consequences

- An MCP server (`glyphdex-mcp`) exposes `create_note`, `append_section`, `search_notes`, `add_task`, `insert_diagram`, `insert_drawing`.
- The intent-to-canvas layout pass is a first-class engine capability (AG4), shared by `insert_drawing` and a future "bake Mermaid to editable canvas." Built once, independent of UI and MCP.
- All of this is post-MVP, but the note format and file-watcher are designed from day one so the MCP and CLI layers are thin, not retrofits.
