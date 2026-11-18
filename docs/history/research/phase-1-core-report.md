# Phase 1 report: glyphdex-core

Branch `phase-1-core`. New crate `crates/glyphdex-core` (no UI dependency). All dependencies are pinned exactly in the crate's own Cargo.toml: rusqlite 0.43.0 (bundled), notify 8.2.0, chrono 0.4.45, serde_json, serde_yaml_ng, tempfile (dev). `Cargo.lock` gained entries, so a parallel branch touching the lockfile will need a trivial re-resolve.

## What was built
- `note.rs`: line-oriented block parser. Blocks tile the source by byte span (frontmatter, markdown, task, mermaid/plantuml, other code fences, `{canvas: id}`), and `serialize()` rebuilds from the spans. Wikilinks (`[[t]]`, alias, heading, `![[embed]]`), tags (nested, also from frontmatter) skip inline code and fences. Fences inside blockquotes and callouts are recognised.
- `task.rs`: Tasks-plugin emoji syntax: state, 📅 due, ⏳ scheduled, 🛫 start, ✅ done, ❌ cancelled, ➕ created, 🔁 recurrence, 🔺⏫🔼🔽⏬ priority, source line.
- `vault.rs`: scan (hidden paths skipped), folder-first file tree, path-escape check, atomic write (temp, fsync, rename), `notify` watcher emitting Changed/Removed.
- `index.rs`: SQLite tables notes, tags, links, tasks plus FTS5 (title, body, canvas). Incremental `sync` by mtime and size. Queries: backlinks with the source line, tag lookup, task buckets with injected `now` and week start, ranked search with snippets (bm25, title weighted 10, canvas labels 2).

## FTS5
Available in the bundled build: SQLite 3.54.1, `sqlite_compileoption_used('ENABLE_FTS5') = 1`, covered by a unit test. The FTS body holds prose and task lines only; frontmatter, canvas JSON and code fences are excluded, and canvas labels come from `type: "text"` elements (tested: a coordinate number in the payload is not searchable).

## Real vault (667 notes, read only, round trip byte identical for all 667)
| measure | parser | baseline | note |
|---|---|---|---|
| checkbox lines | 447 in 75 notes | 437 in 74 | the 10 extra are `-   [ ]` with several spaces (Technical interview.md), which the Tasks plugin accepts |
| open / done+cancelled | 16 / 431 | | |
| tasks with due date | 163 | 166 | 3 malformed markers (`📅 2025/07/18`, `📅 Invalid date`, `📅 ⏳ ...`), correctly not parsed |
| wikilinks | 545 (185 embeds) | 550 / 556 `[[` | 5 in code fences (excalidraw JSON), 6 are markdown links like `[[RFC](url)]` |
| tags | 230 | | |
Also: 110 notes with frontmatter (all valid YAML), 0 `canvases:` payloads (the vault uses the Excalidraw plugin, 64 `.excalidraw.md` files), 42 mermaid/plantuml blocks, 1 note with CRLF. Full sync of 667 notes takes about 0.6 s, a second sync re-indexes nothing.

## Week start finding
Home.md uses `due before this week`, `in this week`, `after this week`, `done in last week`. The Tasks plugin settings (`data.json`) hold no week-start option; it follows the Obsidian locale (moment). `app.json` has no locale, the contribution-graph widget sets `startOfWeek: 0` (Sunday), the calendar plugin says `weekStart: locale`. So Sunday is the best evidence, but it is inferred, not configured. The index takes `first_day` as a parameter; tests show Sunday vs Monday moving a task between overdue and this week.

## Specs wrong or underspecified
- A-prime payload format is not defined: I accept `canvases: {id: <JSON-compatible YAML>}` and read text from any `{"type":"text"}` element. Real vault drawings are Excalidraw-plugin files, not A-prime, so the extraction is only unit tested.
- Home query semantics: "no due date" ignores the scheduled date, so a task with only ⏳ in the future sits in the backlog. Buckets overlap (today is inside this week).
- "not done" is assumed to mean not DONE and not CANCELLED, unknown symbols count as open. I did not verify this against the plugin source.
- Overdue means due before the start of this week, so an unfinished task due earlier this week is in "this week", not overdue.
- Title collisions: links resolve by last path segment, case-insensitive; two notes with the same title share backlinks (LN6 does not say how to disambiguate).
- Watcher also reports the app's own atomic writes; callers must dedupe. Hex colours like `#fff` count as tags, as in Obsidian.
