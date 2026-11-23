# knowledge graph: plan

Status: implemented (merged 2026-11-18): crate `glyphdex-graph`, the Graph, Suggestions and Insights pages in the app, the graph MCP tools. Defaults: ADR 0011. Agent mapping: `18-graph-mapping.md`. Written 2026-11-17 as a plan; the text below is the plan.

## What the user wants

See how notes relate, find things that should be connected, and let agents help build that structure, without agents silently rewriting the dex.

## What the dex looks like today (measured, read only)

| fact | value |
|---|---|
| notes | 602 |
| wikilinks | 248, of which 133 resolve (53%), 115 distinct edges |
| notes with no link in or out | 475 (79%) |
| most linked note | 6 inbound links |
| unresolved targets | 30 distinct, mostly `[[1]]`, `[[2]]`, `[[3]]` and pasted images |
| tags | 24 distinct, on 18 notes |
| folders | 301 notes under "00 Archi notes", 129 meetings, 68 at the root |

Consequence: a plain link graph would be 475 dots and a few small clusters. The explicit graph is the skeleton, and most of the value is in structure nobody has written down yet: mentions of other notes' titles without a link, shared topics, and entities (Nevio, Cockpit, A2UI, Design Factory) spread over many notes. That is where agents help, so the plan has two layers.

## Two layers

1. **Explicit graph** (deterministic, always right): wikilinks, embeds, tags, folders, backlinks, unresolved links as ghost nodes. Built from the existing index.
2. **Suggested layer** (computed or agent made, never trusted blindly): proposed links, proposed tags, proposed entity notes. Every item is a proposal with evidence, confidence and origin, and only the user accepting it changes a note.

Rule: agents propose, the user disposes. Accepting writes plain markdown that Obsidian also understands, so the dex stays portable.

## Data model

- Nodes: note, tag, folder (optional), entity (a person, system or concept, virtual until the user creates its note), ghost (unresolved link target).
- Edges: source, target, kind (link, embed, tag, folder, mention, similar, related), weight, origin (explicit, computed, agent), status (accepted, proposed, rejected), evidence (a quote from the source note), agent and model and date for agent edges.
- Storage: explicit data stays in the SQLite index (a cache that can be rebuilt). Proposals and rejections are user state and live in the dex at `.glyphdex/graph/` as JSON lines (hidden, so Obsidian and the note scan ignore it, portable with the dex). Rejected proposals are remembered so they are not suggested again.

## Features

1. **Graph view** (own page, open from the sidebar and Cmd+K): force layout, pan and zoom, node size by degree, colour by folder or tag, filters (folder, tag, only connected, include ghosts), search that focuses a node, hover lights the neighbourhood, click opens the note. Dashed lines for proposals.
2. **Local graph** for the open note: its neighbours at depth 1 or 2 in a side panel, next to backlinks. Click to navigate.
3. **Orphans and ghosts lists:** notes with no connections, unresolved links, with one click to fix.
4. **Unlinked mentions:** note A mentions the title of note B without linking it. Deterministic, no AI. Accept inserts `[[B]]` in place.
5. **Related notes:** similarity from text (TF-IDF over the existing full-text data first, local embeddings later if it earns its cost). Shown in the local graph panel.
6. **Review queue:** all proposals with evidence side by side, accept, edit, reject, accept all from one folder. Accepting writes links safely (atomic write, or through the open note's session).
7. **Agent mapping:** agents read notes through the existing MCP server and add proposals through new graph tools (below). Entity hub notes (for example one for "Nevio") are proposed when an entity appears in many notes.
8. **Insights (later):** clusters with names, hubs without a note, clusters that never link to each other, a timeline of meetings.

## Where accepted connections go

Recommended: a `## Related` section at the end of the note with `[[links]]` lines (created if missing, one line per link, with a short reason when it came from an agent). It is plain markdown, visible, easy to delete, and shows in every Obsidian graph. Inline replacement is used only for unlinked mentions. Frontmatter `related:` is not used (hidden, and Obsidian renders it badly).

## Agents

- **Tools added to `glyphdex-mcp`** (read only unless stated): `graph_overview` (counts, top hubs, orphans), `graph_neighbors(note, depth)`, `graph_unlinked_mentions(note)`, `graph_similar(note)`, and **`graph_propose(kind, source, target, evidence, confidence)`** which only writes a proposal file entry. There is no tool that edits a note's links.
- **Validation in Glyphdex, not trust in the agent:** the evidence must be a verbatim substring of the source note, the target must exist or be a named entity, duplicates and previously rejected pairs are dropped, confidence below a floor is hidden by default. Hallucinated evidence is rejected automatically.
- **Mapping job:** a Kiro Crew workflow splits the dex by folder (about 10 to 15 jobs), runs one subagent per folder in parallel, each reading its notes and proposing edges, then a merge step dedupes and ranks. Incremental: only notes changed since the last run (by mtime and content hash) are re-read, so cost stays small after the first pass. A token budget per run, and a dry run that only reports the estimate.
- **Privacy:** a setting lists folders agents must not read (they are hidden from the MCP tools). Everything except the agent step works offline.

## Technical shape

- New pure crate `glyphdex-graph`: graph model, building from index data, metrics (degree, communities by label propagation, shortest paths), force layout (Barnes-Hut, seeded so it is deterministic and positions can be cached), similarity, mention detection, proposal validation. No GPUI, fully unit tested.
- App module `graph_view`: GPUI painting with the same camera and hit testing approach as the drawing canvas, culling for large graphs, layout computed off the main thread.
- Core: proposal store (`.glyphdex/graph/*.jsonl` read and write, atomic), `all links` and `all tags` queries.
- MCP: the tools above.

## Phases

| phase | scope | done when | time |
|---|---|---|---|
| 0 spike | render the explicit graph of this dex with folders as skeleton, measure layout time, judge readability of a sparse graph | decision on defaults (folders as edges or not, node sizing) with screenshots | 2 days |
| 1 explicit graph | `glyphdex-graph` crate, graph view with filters and search, local graph panel, orphans and ghosts lists | you can see and navigate your dex as a graph, 60 fps pan on 600 nodes | 1 week |
| 2 deterministic suggestions | unlinked mentions, TF-IDF related notes, proposal store, review queue, safe accept writing | accepting a mention link changes exactly one line, undoable, byte stable otherwise | 1 week |
| 3 agents | MCP graph tools, validation, the folder-by-folder mapping workflow, entity proposals | a full mapping run on this dex gives reviewable proposals with checked evidence, cost report | 1 week |
| 4 insights | clusters and names, gaps, timeline, Home widget, optional local embeddings | judged by use; cut if not useful | open |

## Quality checks

- Mention detection avoids noise: minimum title length, word boundaries, skips code, existing links, and titles like `1` or `2`. Measured by precision on a hand checked sample from this dex.
- Similarity is evaluated against links you already wrote: does it rank the notes you linked in its top 10? Report the hit rate before shipping it.
- Layout determinism and performance tests; the byte stability tests of the editor extended to accept writes.

## Risks

- **Hairball or confetti:** the graph is sparse, so folders drawn as edges may be needed to give it shape. Decided in phase 0 with screenshots.
- **Plausible but wrong agent edges:** evidence validation, a review queue, and never auto accepting.
- **Cost of the first mapping run:** estimate first, budget cap, incremental afterwards.
- **Notes cluttered by accepted links:** one dedicated section, reasons kept short, an "undo all from this run" in the queue.

## Decisions asked at planning time

1. Accepted connections go in a `## Related` section (recommended) or somewhere else?
2. Draw folders as edges by default (recommended, because the dex has few links), or only on demand?
3. Allow agents to propose new entity notes (Nevio, A2UI), created only when you accept?
4. Folders agents must never read?
5. Run mapping with Kiro Crew subagents (recommended, parallel by folder) or only through an external agent using the MCP tools?
