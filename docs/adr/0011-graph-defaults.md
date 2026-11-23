# 0011 Graph defaults: folders as edges, node sizing

Status: accepted (phase 0 spike of docs/integrations/16-knowledge-graph-plan.md).

## Measured on the dex copy (602 notes, explicit graph only)

| | folders as edges ON | folders as edges OFF |
|---|---|---|
| nodes | 770 | 668 |
| edges | 898 (114 link, 6 embed, 152 tag, 626 folder) | 272 |
| connected components | 64 | 466 |
| communities (label propagation) | 187 | 497 |
| orphans (no note-to-note link) | 472 (78%) | 472 (78%) |
| unresolved ghosts shown | 1 (noise hidden) | 1 |
| layout, release | 273 iterations, 0.5 to 0.9 s | 232 iterations, about 0.5 s |
| layout, debug | about 7 s | not measured |

Release time varied with machine load (the machine was busy). Under 2 s either way.
Renders: `$KIROCREW_SCRATCH/graph-spike/folders-on.png`, `folders-off.png`, `folders-on-fixed.png`.

## What the renders show

- OFF: 472 orphans become a ring of loose dots around a small core. The core is
  readable, but about 75% of the picture is confetti and no structure is visible.
- ON: the same notes form clusters by folder (meetings, 1to1, team meeting, the
  architecture notes), and the link and tag edges show how clusters relate. The
  folder hubs are the largest nodes, which is honest: they are the real structure
  today. Readable at 770 nodes.
- Colour by top level folder works with ON: clusters carry one colour. Tags are
  purple, ghosts grey.

## Decision

- Folders as edges: ON by default, with a toggle. Reason: with 78% orphans the
  folder tree is the only skeleton, and the graph is unreadable without it.
  Folder edges are drawn thin and faint so explicit links stay prominent.
- Node size by degree (radius about 2.5 + 1.6 * sqrt(degree), capped). It surfaces
  hubs without letting one node dominate. Fixed size was not better in
  `folders-on-fixed.png`.
- Folder hubs inflate degree. The view should offer "size by link degree" that
  ignores folder and tag edges (use `Metrics` on a graph built without folders).
- Noise ghosts (`[[1]]`, pasted images) are hidden by default; only 1 real ghost
  remains on this dex.

## Known limits

- Label propagation gives 187 communities, mostly single folders. Fine for
  gravity, too fine to name clusters; phase 4 needs a coarser method.
