# Graph mapping run

Agents propose connections between notes; the user reviews them in Glyphdex. Design: `docs/integrations/18-graph-mapping.md`.

Prerequisites: the `glyphdex-mcp` server is available to the Kiro Crew workers (`--dex <path>`, without `--read-only`, since `graph_propose` and `graph_mapping_mark` write). Folders the user keeps private are set in Glyphdex Settings (Knowledge) or with `--blocked-folder <path>`.

## How a conductor runs it

1. Plan, dry run. Call `graph_mapping_plan` with `max_jobs` (15 by default) and `budget_tokens`, the cap the user agreed to. Read the table: jobs, notes, chars, estimated input tokens, total. If the line says `OVER BUDGET`, stop and ask the user to raise the cap or to map fewer folders (`--blocked-folder` hides folders from the plan too). If it says `nothing to map`, stop.
2. Show the user the estimate and wait for a yes. Nothing is spent before that.
3. Spawn one worker per job, all in parallel. The task of each worker is `mapper-prompt.md` with these values filled in: `{JOB_ID}` (J01, J02, ...), `{MAX_JOBS}` (the value used in step 1), `{MODEL}`, `{AGENT}` (for example `kiro-crew/mapper`), `{MAX_EDGES}` (3 is a good start). Use a tool capable worker agent, not a text only one.
4. Wait for all workers. Collect their short reports. A worker that failed or timed out simply did not mark its notes, so the next plan lists them again.
5. Call `graph_mapping_plan` again: what is left is what was not covered. Run steps 3 and 4 once more for those jobs if the user wants.
6. Tell the user to open Glyphdex and review the proposals (Review queue). Report totals from the worker reports. Do not accept anything yourself: no tool does that.

## Incremental runs

The state is `<dex>/.glyphdex/graph/mapping-state.json`. A later plan lists only notes that were never mapped or whose text changed. To map everything again, delete that file by hand; there is no tool for it.

## Files

- `mapper-prompt.md`: the prompt of one per-folder worker.
