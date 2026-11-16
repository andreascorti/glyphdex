# search and the vault index

Notes must be findable by title and by content. Both are solved problems in Rust.

## Two kinds of search, two tools

1. **Quick switcher (find by title).** Hit a shortcut, type a few chars, jump to a note. In-memory fuzzy match over ~667 filenames. Tool: **Nucleo** (the fuzzy matcher from Helix). No persisted index.
2. **Global search (find by content).** Search a phrase, get ranked notes with snippets. Tool: **SQLite FTS5**.

Two different keystrokes, like Obsidian's quick-open vs global search.

## Why SQLite FTS5 over Tantivy

glyphdex needs a metadata index regardless: tags, 550 backlinks, 166 tasks-with-dates, which notes contain a canvas. SQLite is the natural home for that. Once it is in, FTS5 full-text is a few lines in the same database: one store, one sync problem, one file to back up. At 667 notes the ranking quality gap vs Tantivy is not felt.

Tantivy is the more capable engine in isolation (BM25 tuning, facets, large corpora) and is the documented upgrade path if search ever becomes a headline feature. It is a second index with its own store and consistency burden, not worth it at this scale now.

## Indexing rule (S3)

The full-text index must index prose, not canvas JSON. Naively indexing the raw note file would pollute results with 36 KB of coordinates per drawing and bloat the index. The indexer extracts:
- markdown prose, and
- text labels inside drawings (1662 text elements, 1067 of them labels inside shapes), as extracted plain text.

Searching text inside diagrams is a capability Obsidian does poorly and glyphdex gets cheaply, because the drawer already parses elements. Option A-prime (segregated canvas payload) makes this extraction easy: prose is already separated from drawing JSON in the file.

## Decisions

| id | decision |
|---|---|
| S1 | SQLite is the vault index (tags, links, tasks, canvas presence); FTS5 is content search |
| S2 | Nucleo is the fuzzy quick-switcher for titles |
| S3 | Indexer extracts prose + in-canvas text labels; never indexes raw canvas JSON |
| S4 | Tantivy is the documented upgrade path, not the start |
