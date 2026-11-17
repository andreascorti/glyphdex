# glyphdex-mcp

An MCP server (stdio) that lets an AI assistant work in a Glyphdex dex (the folder of notes).

## Tools

| tool | does |
|---|---|
| `list_notes` | notes, most recently changed first (optionally one folder) |
| `read_note` | a note's markdown; drawings show as `{canvas: id}` lines |
| `search_notes` | full-text search (SQLite FTS5) |
| `okf_index` | the OKF `index.md` of a folder (root when omitted): subfolders and notes with descriptions, sorted by title |
| `okf_read` | a note as an OKF concept: derived frontmatter, `[[wikilinks]]` as markdown links, then the images and drawings it references |
| `create_note` | a new note with OKF provenance frontmatter and optional tags and `sources`; never overwrites |
| `append_section` | add markdown at the end, at the end of a section, or as a new section |
| `add_task` | a Tasks-format task (`📅` due, `⏳` scheduled, priority), shown on Home and in the menu bar |
| `insert_drawing` | an editable drawing from nodes and edges, laid out by `glyphdex_draw::layout` |

Tools only add: nothing deletes, renames or rewrites existing text. Paths are
vault-relative, `.md` only, never hidden folders, never through a symlink that
leads outside the vault. `--read-only` disables every write tool.

## Provenance (OKF)

Every write tool takes an optional `agent` (`<producer>/<version>`, e.g. `kiro-crew/claude`; no whitespace, max 80 characters, never `human:` or `process:`; default `agent/unknown`).

- `create_note` writes `type: Note`, `tags`, `generated: { by, at }` (ISO 8601 with offset), `status: draft` and, when `sources` is given, an OKF `sources` list with ids `s1, s2...`. A source is a dex note path or an http(s) URL, as a string or `{resource, title?}`. Pass `sources` when the note summarises other notes.
- `append_section`, `add_task` and `insert_drawing` leave the frontmatter alone, except that a note which already has a `generated` key gets `generated.by` and `generated.at` refreshed.
- `verified` and `human:` actors are never written by these tools.

`okf_index` and `okf_read` are read tools (allowed with `--read-only`) and follow the same path rules. They never write: the OKF view is derived on demand.

### Type rules

`--type-rules <file.json>` takes an array of folder rules, the longest folder prefix wins, and a note's own `type:` always wins. Without it, notes are type `Note`. The app settings file does not expose such rules yet, so the flag is the only source.

```json
[{"folder": "00 Archi notes/004 Nevio", "type": "Architecture Note"}]
```

### Sidecar events

`create_note` always records a `created` event. `append_section`, `add_task` (with a `path`) and `insert_drawing` record an event (`by` = `agent`, kind, short summary, time) in `.glyphdex/okf/<note path>.json` when the note has no `generated` block of its own; the note's frontmatter is not touched. If the sidecar cannot be written the tool call still succeeds and its result ends with a note saying the event was not recorded.

## Build

```bash
cargo build --release -p glyphdex-mcp
# binary: target/release/glyphdex-mcp
```

## Connect it (Kiro, Claude Desktop, any MCP client)

```json
{
  "mcpServers": {
    "glyphdex": {
      "command": "/Users/ascorti/personal_project/glyphdex/target/release/glyphdex-mcp",
      "args": ["--dex", "/path/to/dex"]
    }
  }
}
```

Without `--dex` it uses the dex chosen in Glyphdex Settings. Add `"--read-only"` to `args` to let the assistant search and read only. The
Glyphdex app shows changes as they land (file watcher).

## Test it by hand

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | target/release/glyphdex-mcp --dex /path/to/dex
```
