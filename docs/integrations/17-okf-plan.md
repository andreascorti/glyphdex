# OKF (Open Knowledge Format): plan

Status: implemented (merged 2026-11-18): `glyphdex_core::okf`, the OKF bundle export, "Mark as verified", "Needs review" and the trust badge in the app, the `okf_*` MCP tools. Written 2026-11-17 as a plan, based on OKF v0.2, read in full from `SPEC.md` of the canonical repo `GoogleCloudPlatform/open-knowledge-format`.

## Decision

Use OKF as an export format and as provenance metadata for agent written notes. Do not convert the dex to OKF.

The dex stays a normal Obsidian compatible folder. Human notes are never rewritten. OKF is produced in two places: on new notes that agents create, and in a generated bundle that other consumers can read.

## What the spec requires (verified from SPEC.md)

- A bundle is a directory of markdown files. `index.md` and `log.md` are reserved names, everything else is a concept.
- Conformance (section 11) needs only three things: every non reserved `.md` has a parseable frontmatter block, every block has a non empty `type`, and `index.md` and `log.md` follow their structure when present.
- `type` is the only required key. Recommended: `title`, `description`, `resource`, `tags`. Unknown keys and unknown types must be tolerated, and consumers must preserve unknown keys.
- Provenance: `sources` (a list with `resource`, optional `id`, `title`, `author`, `last_modified`), `generated: {by, at}`, `verified: [{by, at}]`, `status` (draft, stable, deprecated), `stale_after` (ISO 8601 instant).
- Actors: `<producer>/<version>` for agents, `human:<id>`, `process:<id>`. A human reviewed trust tier is derived only from a `human:` verifier.
- Links are standard markdown links, preferably bundle absolute (`/folder/note.md`). Per claim attribution uses markdown footnotes whose label is a `sources[].id`.
- `index.md` has no frontmatter (except `okf_version` at the root), grouped lists of `[Title](path) - description`. `log.md` is date grouped, newest first.

## Gaps between the dex and OKF (measured on the dex, read only)

| fact | value | consequence |
|---|---|---|
| Notes | 663 | |
| Notes with any frontmatter | 165 | 498 notes are not conformant as they are |
| Notes with a `type:` key | 2 | `type` must be derived |
| Notes using `[[wikilinks]]` | 187 | OKF links are markdown links, so wikilinks are invisible to OKF consumers |
| Notes with `canvases:` (Glyphdex drawings) | 30 | drawing data in frontmatter is noise or a conformance risk for other consumers |
| Files named `index.md` or `log.md` | 0 | no clash with reserved names |

Two of these decide the design. First, converting in place would add frontmatter to 498 hand written notes, which breaks the guarantee that opening and saving leaves files byte for byte intact, and it clutters Obsidian's properties pane. Second, wikilinks and the planned `## Related` section would not count as OKF edges unless translated.

## Design

### 1. Existing notes: an on demand OKF view, never written into the dex

A pure function in `glyphdex-core` maps a note to an OKF concept:

| OKF field | Source |
|---|---|
| `type` | the note's own `type:` if present, else a folder rule from settings, else `Note` |
| `title` | the file name (the app already treats the file name as the title) |
| `description` | the first non empty paragraph, shortened, or an existing `description:` |
| `tags` | frontmatter tags and inline `#tags` (already parsed) |
| `generated`, `verified`, `sources`, `status`, `stale_after` | existing values if the note has them, else read from the sidecar below |

The folder rules are a small editable table in Settings, for example `00 Archi notes/004 Nevio` -> `Architecture Note`. The default is `Note`, so the view works with zero configuration.

Agent derived metadata for notes that already exist (for instance an agent confirmed a note) goes in a sidecar, `.glyphdex/okf/<note path>.json`, so a human note is not touched. It is merged into the view.

### 2. Notes created by agents: native OKF frontmatter

The MCP write tools (`create_note`, `append_section`, `add_task`, `insert_drawing`) add the provenance block when the caller is an agent:

```yaml
---
type: Note
generated: { by: kiro-crew/<model>, at: 2026-11-17T14:00:00Z }
status: draft
sources:
  - id: s1
    resource: /00 Archi notes/Some note.md
---
```

- `generated.by` comes from an optional `agent` argument of the tool, defaulting to `agent/unknown`. It is never `human:`.
- `append_section` on an existing human note updates nothing in its frontmatter. It records the edit in the sidecar and in `log.md` of the export, not in the note. If the note already has an OKF block, `generated.at` is refreshed.
- `status: draft` until a person verifies.
- Hand written notes created in the app get no OKF keys.

### 3. Verification in the app

- A "Mark as verified" command on the open note writes `verified: [{by: human:<id>, at: ...}]`. The id comes from a Settings field.
- This is a user action on a note the user chose, so writing frontmatter there is acceptable. It uses the same safe write as other edits and one undo step.
- The knowledge graph review queue (docs/integrations/16-knowledge-graph-plan) becomes the verification step: accepting an agent proposal records the quoted evidence as a source on the target and the accepting human as verifier of that link.
- A "Needs review" list shows drafts and notes past `stale_after`.

### 4. Export: "Export OKF bundle"

A new export backend next to Markdown and Confluence. It writes a separate folder and refuses a destination inside the dex, like the existing exports.

- **Files:** one concept per note, with the derived frontmatter from section 1.
- **Links:** `[[Note]]`, `[[Folder/Note#Heading|alias]]` and the `## Related` section become standard bundle absolute links, `[alias](/Folder/Note.md)`, resolved with the same resolver the app uses. Unresolved wikilinks become plain text (OKF tolerates broken links, but plain text is cleaner).
- **Embeds:** image embeds are copied under `references/` and linked. Note embeds become a link. Drawings are rendered to SVG with the existing SVG export, saved under `references/`, and linked; the `canvases:` block is removed from the exported frontmatter.
- **Index:** a generated `index.md` per folder with `[Title](path) - description`, and a root `index.md` carrying `okf_version: "0.2"`.
- **Log:** a root `log.md` with one dated entry per export, plus one entry per agent write found in the sidecar.
- **Tasks:** kept as markdown task lines unchanged.
- **Hidden folders and `.excalidraw.md` wrapper files:** excluded, as in the note list.
- **Check:** the export runs the three conformance rules from section 11 on its own output and reports any failure.

### 5. MCP tools

- `okf_index(folder)`: the generated `index.md` for a folder, for progressive disclosure. Read only.
- `okf_read(note)`: the note as an OKF concept (derived frontmatter plus body with translated links). Read only.
- `okf_export(destination)`: not exposed. Export stays a user action in the app, since it writes files.
- Existing write tools gain the optional `agent` argument described in section 2.
- The "folders agents may not read" setting from docs/integrations/16-knowledge-graph-plan applies to these tools too.

## Phases

| Phase | What | Time |
|---|---|---|
| 0 | Core mapping function and link translation, tested on all 663 notes; a conformance checker | 2 days |
| 1 | Provenance fields on MCP write tools, sidecar store, `agent` argument | 2 days |
| 2 | Export backend: bundle, index.md, log.md, references, conformance check | 3 days |
| 3 | "Mark as verified", "Needs review" list, Settings (folder to type rules, human id) | 2 days |
| 4 | `okf_index` and `okf_read` MCP tools | 1 day |

Phase 1 is useful on its own and can ship first.

## Tests

- Round trip: for every note in a copy of the dex, deriving the view and exporting never changes the source note (byte identical).
- Link translation cases: alias, heading, folder path, duplicate titles, unresolved, inside code blocks (must not be translated).
- Export of the dex passes the section 11 checks, including every folder having a well formed `index.md`.
- Frontmatter round trip keeps unknown keys, and a bare `verified` mapping is read as a one element list.
- MCP: an agent created note has `generated`, `status: draft` and no `verified`; `append_section` leaves a human note's frontmatter unchanged.

## Risks and open questions

- **Spec stability:** v0.2 is young and all public samples are BigQuery data catalogs. Nobody has published a personal notes bundle. Mitigation: the mapping is one isolated module, and the export declares `okf_version`.
- **No ecosystem payoff yet:** value for you depends on another tool reading the bundle. If none does, the benefit is the provenance and verification workflow, which is useful on its own.
- **Frontmatter on agent notes** shows in Obsidian's properties pane. Acceptable for agent notes, and it is the reason human notes get none.
- **Type vocabulary:** `type` values are free. The default `Note` plus folder rules is deliberately minimal; whether to introduce a real vocabulary (Decision, Meeting, Architecture Note) is open.
- **Human id:** `human:<id>` needs a stable id. Proposed: a Settings field, default the macOS short user name.
- **Upstream:** the idea of a software and notes profile for OKF was drafted separately. This plan does not depend on it.
