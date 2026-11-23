# homepage and tasks

Derived from the user's real Obsidian Home note (`~/workspaces/archi_doc/notes/Home.md`), which opens on startup. It is not a static note; it is a live dashboard that aggregates tasks from across the whole vault.

## Design direction

Keep the layout close to Obsidian: left file tree, central editor, familiar feel, low surprise. The default landing view is a configurable Home dashboard note that opens on startup, composed of dashboard blocks.

## Tasks are vault-wide, not per-note

Tasks live in any note. Home aggregates them. So the task feature is a vault-wide query system, not just a checkbox renderer. It needs:

- Index every task across all notes (done-state, due date, scheduled date, priority, source file). Rides on the SQLite vault index (S1); no new engine.
- Query by: done/not-done, due or scheduled relative to now (overdue, today, this week, after this week, none), priority, source file.
- Render: grouped by file, sorted by priority, short mode.

The user's real syntax uses date markers (📅 due, ⏳ scheduled) and priority markers, matching the Tasks plugin. glyphdex must parse these from any note.

## The Home dashboard, module by module (from the real file)

1. **Clock widget**: decorative, trivial, optional.
2. **Contribution graph** ("My productivity"): a 360-day heatmap colored by activity. Activity = file modification time; intensity in buckets (ocean-blue palette, 1-2 / 2-3 / 3-5 / 5+). A GitHub-style streak view over editing.
3. **Task dashboard**, four live query buckets:
   - Overdue: not done, due before this week
   - Due today: due or scheduled today
   - This week: due or scheduled this week
   - Last week done: completed recently
   - TODO backlog: due after this week, or no due date
   All grouped by file, sorted by priority.

## Dashboard blocks are just another block type

A task-query block and a contribution-graph block are read-only computed blocks, alongside markdown and canvas (see `../technical/03-note-model.md`). Conceptually like Mermaid: a small spec in the note, rendered by an engine. The task-query block runs a query against SQLite and renders the result; the contribution-graph block runs an activity query and renders a heatmap. The document model already handles this; a block is a block.

## Decisions

| id | decision |
|---|---|
| H1 | Layout stays close to Obsidian (file tree, central editor); low surprise |
| H2 | Default landing is a configurable Home dashboard note, opens on startup |
| H3 | Dashboard modules are block types: task-query block and contribution-graph block, read-only computed |
| T1 | Tasks are indexed vault-wide in SQLite (done, due, scheduled, priority, source file); queryable by date relative to now, priority, file |
| T2 | Parse the Tasks-plugin date/priority markers (📅 ⏳ and priority) from any note |
| T3 | MVP Home modules: the task-query buckets and the contribution graph; clock optional |

## Inbox: generic tasks created on Home

Tasks that belong to no note are added from Home (a field above the task list, with a due date chosen by chips: today, tomorrow, in a week, no date; the default follows the list being viewed). They are stored in one hidden file inside the dex, `.glyphdex/inbox.md`, as ordinary Tasks lines, so they are never listed as a note, are ignored by the tree, search and Obsidian, and travel with the dex. Home shows them in an "Inbox" group beside the tasks written in notes, ticking uses the same code as any note (done date included), and Inbox tasks can be deleted from Home. The menu bar counts them, and the MCP `add_task` tool without a `path` adds to the Inbox. Tasks written inside notes are unchanged and are still the primary way to track work.

Any task on Home, in the Inbox or in a note, can be edited in place (the pencil on its row): its text and its due date change, its other markers (priority, scheduled, recurrence, done date) are kept, and the edit is refused when the line no longer parses to the same task. A note's open tasks can be moved to the Inbox (right click the note, "Move open tasks to Inbox"): the note is backed up to `.glyphdex/backup/` first, then the tasks are added to the Inbox, then removed from the note, so an interruption can duplicate a task but never lose one.
