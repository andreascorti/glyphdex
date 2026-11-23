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
| `graph_overview` | counts of notes, links, orphans, ghosts and components, the top 10 hubs, pending proposals |
| `graph_neighbors` | notes within 1 to 3 hops of a note by wikilinks, with link direction |
| `graph_unlinked_mentions` | places where a note names another note's title without linking it (range and evidence) |
| `graph_similar` | the notes most similar by text (up to 20), and whether they are already linked |
| `graph_propose` | records one connection proposal for the user to review; the evidence must be copied verbatim from the source note; changes no note |
| `graph_mapping_plan` | dry run of a mapping run: jobs by folder for the notes changed since last mapped, with a token estimate |
| `graph_mapping_mark` | records notes as mapped (a write: refused with `--read-only`) |

Tools only add: nothing deletes, renames or rewrites existing text. Paths are
vault-relative, `.md` only, never hidden folders, never through a symlink that
leads outside the vault. `--read-only` disables every write tool (including `graph_propose` and `graph_mapping_mark`).

## Privacy: folders agents must not read

Folders listed in Glyphdex Settings (Knowledge, "Folders agents must not read", stored as `agent_blocked_folders`) and any `--blocked-folder <path>` (repeatable) are hidden from every tool. A path is blocked when it is a listed folder or inside one (whole path segments, case sensitive). Blocked notes never appear in `list_notes`, `search_notes`, `okf_index`, `okf_read` or the graph tools, reading or writing them is refused (also through a symlink), and the graph, similarity and mapping plan are built without them. Restart the server after changing the setting.

## Graph tools

The graph tools work on wikilinks and embeds (folders and tags are not edges). Results are compact tab separated tables, at most 100 rows. The graph, similarity index and mention finder are cached in the server and rebuilt when a visible note is added, removed or changed. `graph_propose` takes `kind` (`link`, `related`, `tag`, `entity`), `source`, `target`, `evidence`, `confidence` (0 to 1), `model`, optional `agent` and `reason`, and validates like the Glyphdex review queue: refusals come back as text with a hint. No tool edits a note's links. The mapping workflow is in `docs/integrations/18-graph-mapping.md` and `scripts/graph-mapping/`.

## Provenance (OKF)

Every write tool takes an optional `agent` (`<producer>/<version>`, e.g. `kiro-crew/claude`; no whitespace, max 80 characters, never `human:` or `process:`; default `agent/unknown`).

- `create_note` writes `type: Note`, `tags`, `generated: { by, at }` (ISO 8601 with offset), `status: draft` and, when `sources` is given, an OKF `sources` list with ids `s1, s2...`. A source is a dex note path or an http(s) URL, as a string or `{resource, title?}`. Pass `sources` when the note summarises other notes.
- `append_section`, `add_task` and `insert_drawing` leave the frontmatter alone, except that a note which already has a `generated` key gets `generated.by` and `generated.at` refreshed.
- `verified` and `human:` actors are never written by these tools.

`okf_index` and `okf_read` are read tools (allowed with `--read-only`) and follow the same path rules. They never write: the OKF view is derived on demand.

### Type rules

`--type-rules <file.json>` takes an array of folder rules, the longest folder prefix wins, and a note's own `type:` always wins. Without the flag the rules from Glyphdex Settings (Knowledge) are used, and without those notes are type `Note`.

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

## Over HTTP

The Glyphdex app hosts this server over local HTTP (Settings, MCP server (HTTP); ADR 0012). "Copy config" gives the block to paste:

```json
{ "mcpServers": { "glyphdex": { "type": "http", "url": "http://127.0.0.1:47615/mcp", "headers": { "Authorization": "Bearer <token>" } } } }
```

One endpoint, `POST /mcp`; loopback only; `Host`, `Origin` and the bearer token are checked on every request. The binary can serve HTTP too, without the app: `GLYPHDEX_MCP_TOKEN=<token> glyphdex-mcp --dex /path/to/dex --http 47615`.

## Test it by hand

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | target/release/glyphdex-mcp --dex /path/to/dex
```
