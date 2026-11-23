# 18. Agent graph mapping

Status: implemented in `glyphdex-mcp` (stream G). Companion of `docs/integrations/16-knowledge-graph-plan.md` (Agents, Privacy). Runbook: `scripts/graph-mapping/README.md`.

## Goal

Let Kiro Crew workers read the dex through MCP and propose connections (links, related notes, tags, entity notes) that the user reviews in Glyphdex. Agents never edit a note: the only write of the family is `graph_propose`, which appends a validated proposal.

## Tools

| tool | kind | does |
|---|---|---|
| `graph_overview` | read | counts of notes, links, orphans, ghosts, components, top 10 hubs, pending proposals |
| `graph_neighbors(note, depth<=3)` | read | notes within N hops, with link direction |
| `graph_unlinked_mentions(note)` | read | exact title mentions, with byte range and evidence |
| `graph_similar(note, k<=20)` | read | TF-IDF neighbours, and whether already linked |
| `graph_propose(...)` | write | one proposal, through `validate` and `ProposalStore::add` |
| `graph_mapping_plan(max_jobs, token_per_char, budget_tokens, job)` | read | dry run: jobs and token estimate |
| `graph_mapping_mark(paths)` | write | records notes as mapped |

Results are compact tab separated tables, deterministic, capped at 100 rows. The graph, the similarity index and the mention finder are cached in the server and rebuilt only when the path, mtime or size of a visible note changes.

## Cost first

A run starts with `graph_mapping_plan`. It estimates input tokens as `chars x token_per_char (0.3) + 300 per note for tool results + 3000 per job for the prompt`. Output tokens are not included. The conductor passes the budget cap the user agreed to as `budget_tokens`; over the cap the plan says `OVER BUDGET` and the run does not start. The user sees the estimate before any worker is spawned.

## Jobs

Notes are grouped by top level folder. Small folders are merged with their neighbours in path order, a big folder is split by subfolder, and a flat big folder into consecutive parts, so there are at most `max_jobs` jobs (15 by default). The grouping is computed over all visible notes and then reduced to the changed ones, so a job keeps its id and its notes while other workers mark theirs. `graph_mapping_plan(job=J03)` lists the notes of one job.

## Incremental runs

`.glyphdex/graph/mapping-state.json` holds, per note, the mtime, a content hash and the time it was mapped. A note is planned again when it was never mapped, or its mtime moved and its text differs. Marking takes a lock file, so workers can mark at the same time. There is no reset tool: delete the file by hand.

## Privacy

`agent_blocked_folders` (Glyphdex Settings, Knowledge) and the repeatable `--blocked-folder <path>` flag list folders agents must not read. A path is blocked when it is a listed folder or inside one (whole path segments, case sensitive). Every tool applies it:

- listing, search, `okf_index` and the graph tools never return a blocked note, and the graph is built without them;
- reading or writing a blocked path is refused, also through a symlink or another letter case on a case insensitive disk;
- the planner never plans them, and `graph_mapping_mark` refuses them;
- a proposal whose source or target is blocked is refused, and a blocked target gets the same answer as a missing one.

Known limit: the unlinked mention finder reads all notes, so a mention of a blocked title is dropped from the answer but the finder still saw it.

## Validation

`graph_propose` runs the Glyphdex validation, not trust in the agent: the evidence must be a verbatim quote of the source note, the target must exist (or be an entity name that has no note), duplicates and pairs the user rejected are refused, confidence below 0.4 is hidden by default. A refusal comes back as text with a hint on how to fix the call. `--read-only` refuses both write tools.

## Not done

Token cost is an estimate, never measured. Entity proposals rely on the worker counting 3 notes: the server does not check it.
