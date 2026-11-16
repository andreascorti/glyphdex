# ADR 0004: Search is SQLite FTS5 plus Nucleo

Status: accepted
Date: 2026-11-13

## Context

Notes must be findable by title and by content. glyphdex also needs a metadata index for tags, 550 backlinks, 166 tasks-with-dates, and canvas presence. There are two distinct search needs: a fast fuzzy title switcher and a ranked full-text content search.

## Options considered

### SQLite FTS5 for content (chosen)

**Pros:**
- A metadata index is needed regardless; SQLite is its natural home.
- FTS5 rides in the same database: one store, one sync problem, one backup file.
- Ample ranking quality for a 667-note personal vault.

**Cons:**
- Less sophisticated ranking and faceting than a dedicated engine.

### Tantivy for content

**Pros:**
- The most capable full-text engine in Rust: BM25 tuning, facets, large corpora.

**Cons:**
- A second index with its own store and consistency burden.
- The extra capability is not felt at 667 notes.

Decision: FTS5 now; Tantivy is the documented upgrade path if search becomes a headline feature.

### Nucleo for the quick-switcher (chosen, complementary)

In-memory fuzzy matcher over filenames, from the Helix editor. Not competing with FTS5; it powers title find-as-you-type. No persisted index.

## Decision

SQLite FTS5 for content search, inside the same SQLite vault index used for metadata. Nucleo for the fuzzy title switcher. Tantivy noted as the upgrade path, not the start.

## Consequences

- The indexer extracts prose plus in-canvas text labels and never indexes raw canvas JSON (S3). Searching text inside diagrams is a cheap win because the drawer already parses elements.
- Option A-prime makes this extraction easy: prose is already separated from drawing JSON in the file.

## Note on an earlier inconsistency

An earlier framing called Tantivy "the default" (best engine in isolation) and then recommended FTS5 (best whole-system fit). Those answered two different questions. The committed decision is FTS5 for glyphdex's scale and architecture; Tantivy is the upgrade path.
