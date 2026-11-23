# meeting notes from Teams transcripts: plan

Status: plan only, nothing built. Written 2026-11-18.

## The ask

After a Teams meeting, get a real Glyphdex note: summary, decisions, action items as tasks that show on Home, links to the notes it relates to. No copy and paste.

## What already exists

- The MCP server can do the writing today: `create_note` (folders created as needed, tags, `sources`, OKF provenance so the note shows under "Needs review"), `add_task` (with `due`), `append_section`, `insert_drawing`, and `search_notes` / `graph_similar` to find notes to link.
- The dex already has a meeting area, `02 Meeting Notes/`, with one folder per series (`DF/`, `PPI Train - Arch runway - SDA/`, `UIS/team meeting`, ...) and short notes: a heading, bullets, a few tasks.
- The Kiro Crew Meetings app can transcribe a meeting live on this Mac (`~/.kiro/crew/apps/meetings/data/meetings/<id>/transcript.jsonl`, plus its own notes and tasks). It has no meetings recorded yet.
- The MCP server never calls a model. Summarising is the agent's job (Kiro Crew); the server only reads and writes the dex.

So the gap is not the writing. It is getting the transcript in, and a repeatable recipe that turns it into a note shaped like the user's.

## Three ways to get the transcript

| | How | Works today | Cost and risk |
|---|---|---|---|
| A. Teams export | After the meeting: Recap, Transcript, Download (`.vtt` or `.docx`). Drop it in a folder | Yes, when the meeting had transcription on and you may download it | One manual step per meeting |
| B. Microsoft Graph | Read `/me/onlineMeetings/{id}/transcripts` with a registered app | Unknown: needs tenant admin consent for transcript permissions, likely refused in a corporate tenant | IT approval, tokens, a background job |
| C. Meetings app | Kiro Crew transcribes the meeting audio itself | Yes, technically | Records what is said: every participant must be told and agree; company policy decides |

Recommendation: build A first, it needs no permission and covers every meeting with Teams transcription. Add C as a second source for meetings without a Teams transcript. Ask IT about B only if the manual download becomes the annoyance.

## The recipe (one Kiro Crew skill, `meeting-to-note`)

1. Input: a transcript file (`.vtt`, `.docx`, `.txt`, or a Meetings app `transcript.jsonl`) and optionally the series. Parse to speaker + text lines; drop timestamps and filler.
2. Find the place: match the meeting title to a series folder under `02 Meeting Notes/` (ask when unsure). Name the note like the existing ones: `<series>/YY-MM-DD <topic>.md`.
3. Write with `create_note`, `agent` set, `sources` pointing at the transcript, tags such as `meeting`. Sections, kept short like the user's own notes: Summary (3 to 5 bullets), Decisions, Action items, Open questions.
4. Action items: the user's own become task lines in the note (with `📅` when a date was said), so they reach Home and the menu bar. Other people's stay plain bullets with their name.
5. Links: `search_notes` and `graph_similar` for the projects and people named; add `[[...]]` only to notes that exist. Never create new notes for them.
6. Optional: `insert_drawing` when an architecture flow was discussed.
7. Report back: the note path, the tasks created, anything the agent was unsure of.

The raw transcript is not copied into the dex. If it should be kept, it goes to `.glyphdex/transcripts/` (hidden, not indexed), never into the note.

## Phases

| Phase | Scope | Done when |
|---|---|---|
| 1 | The skill for option A, run by hand ("make a note from this transcript") | three real meetings give notes the user would have written, tasks on Home |
| 2 | A watched drop folder (e.g. `~/Downloads/*.vtt`), a cron with `command`/`script` that starts the skill for each new file | a downloaded transcript becomes a note with no prompt |
| 3 | The Meetings app as a source: at "ended", hand `transcript.jsonl` and its task list to the skill | a live-transcribed meeting lands in the dex |
| 4 | Graph API, only with IT approval | out of scope until then |

Glyphdex itself needs almost nothing. One small MCP change is worth it: an optional `type` on `create_note` (OKF `Meeting` instead of `Note`), so Insights' meeting timeline sees these notes for sure.

## Risks

- Transcript quality: names and product nouns come out wrong. The skill keeps a small glossary (the Meetings app has `dictionary.toml` for option C).
- Confidential meetings: the transcript goes to the model the agent runs on. Folders blocked in Glyphdex Settings stay blocked; the skill should refuse a transcript the user marks confidential.
- Wrong tasks: an agent-created task the user never agreed to. Mitigation: agent notes start as `status: draft` and show under "Needs review".

## Decisions needed

1. Option A first (manual download), then C? Or is C (live transcription) the main path?
2. Your action items as tasks in the note, others' as plain bullets: right?
3. Keep the raw transcript in `.glyphdex/transcripts/`, or not at all?
4. Phase 2 drop folder: which folder do the Teams downloads land in?
