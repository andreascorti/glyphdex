# feature inventory

Measured from the real vault (`~/workspaces/archi_doc/notes`, 667 markdown notes) on 2026-11-13. This is what is actually used, by evidence, not by what is installed.

## Used (must rebuild)

| Feature | Evidence | Notes |
|---|---|---|
| Excalidraw drawings | 71 drawing files, embedded in 42 notes, biggest is 201 elements | Heaviest, stickiest feature |
| Tasks | 437 checkboxes across 74 notes, 166 due dates, 24 scheduled, 22 priorities | Vault-wide: the Home note aggregates tasks from any note by date (see `../product/08-homepage-and-tasks.md`), not just inline checkboxes |
| Tags | ~40 distinct, nested (`#p0_security`, `#p1_devops`) | Lightweight: tagging, not complex tag queries |
| Wikilinks and backlinks | 550 `[[links]]` | The graph. Easy to underestimate |
| Diagram as code | 14 mermaid, 6 plantuml | Modest but present |

## Installed but not used (do not rebuild)

| Feature | Evidence |
|---|---|
| Dataview | 0 queries (Home uses `tasks` query blocks, not Dataview) |
| Markmind / mindmaps | 0 |
| Meld encrypt | 0 encrypted notes |
| Daily notes, calendar, pomodoro | 0 daily notes |
| Canvas (Obsidian) | 2 files, barely used |
| Bases | 1 file, just trying it |

Note: contribution-graph and the homepage plugin ARE used, on the Home dashboard. They moved to the used set (see `../product/08-homepage-and-tasks.md`); they were not timer-plugins to cut.

Cutting these is where the battery is reclaimed. Many ran on timers.

## Drawing composition (drives the diagram engine scope)

Across all 71 drawings, decoded from the LZ-String compressed store:

| Element | Count | MVP |
|---|---|---|
| text | 1662 | must |
| rectangle | 934 | must |
| arrow | 716 | must, with binding |
| image | 162 | must, stored as sidecars |
| line | 90 | must |
| ellipse | 31 | should |
| diamond | 13 | nice |
| freedraw | 5 | cut from MVP |
| embeddable | 4 | cut |

Key feature signals:
- **boundElements 1208, text-inside-shape 1067**: more than half of text lives inside a shape. Labeled shapes are the single most important feature.
- **arrow-bound-to-shape 600**: arrows stick to shapes and re-route on move. The hardest part to get right.
- **fillStyle 96% solid** (only 157 hachure/cross-hatch): clean architecture diagrams, not sketchy. The rough/hand-drawn render engine can be skipped for v1.
- **arrowheads**: mostly plain arrow (644) plus some triangle (44). Two styles cover it.

Conclusion: the user's "Excalidraw" is a boxes-and-arrows architecture tool, not a freehand sketch app. That narrows the rewrite enormously.
