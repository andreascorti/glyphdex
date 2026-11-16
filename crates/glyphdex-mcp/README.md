# glyphdex-mcp

An MCP server (stdio) that lets an AI assistant work in a Glyphdex dex (the folder of notes).

## Tools

| tool | does |
|---|---|
| `list_notes` | notes, most recently changed first (optionally one folder) |
| `read_note` | a note's markdown; drawings show as `{canvas: id}` lines |
| `search_notes` | full-text search (SQLite FTS5) |
| `create_note` | a new note, with optional frontmatter tags; never overwrites |
| `append_section` | add markdown at the end, at the end of a section, or as a new section |
| `add_task` | a Tasks-format task (`📅` due, `⏳` scheduled, priority), shown on Home and in the menu bar |
| `insert_drawing` | an editable drawing from nodes and edges, laid out by `glyphdex_draw::layout` |

Tools only add: nothing deletes, renames or rewrites existing text. Paths are
vault-relative, `.md` only, never hidden folders, never through a symlink that
leads outside the vault. `--read-only` disables every write tool.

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
