# Source-available release plan

Status: plan only, nothing built. Written 2026-11-30. Copied from the dex note `04 Innovation/Glyphdex source-available release plan`.

Plan to publish Glyphdex as source-available under the Functional Source License (FSL-1.1-Apache-2.0), so forks cannot be monetised as competing products. FSL is not OSI open source: never call it that in user-facing text.

## Decisions so far

- Licence: FSL-1.1-Apache-2.0. Anyone can read, run, modify and self-host. Competing commercial use is forbidden. Each release converts to Apache-2.0 after two years.
- Rejected: AGPL (does not stop a sold fork), PolyForm Noncommercial (blocks company use, so colleagues too), MIT/Apache/MPL (allow commercial forks). PolyForm Shield stays as the stricter fallback with no conversion.
- Distribution: if the source is published, releases can live in the same repo. If not, use a public release-only repo (`glyphdex-releases`) holding DMGs, README and changelog.
- Dependencies: audit of the 884 crates in Cargo.lock found no GPL, AGPL or SSPL. Four MPL-2.0 crates: `nucleo-matcher` and `option-ext` are linked into the app and need a notice; `cbindgen` is build-time and `dwrote` is Windows only. GPUI, gpui-kit and gpui-component are Apache-2.0. `r-efi` and `self_cell` offer a permissive option.
- The workspace is currently `license = "UNLICENSED"` in `Cargo.toml`.

## Blockers to clear first

1. Employer IP: check the employment contract on side projects before publishing anything.
2. Contributions policy: CLA or DCO. A CLA keeps the right to relicense; a DCO only certifies origin. Decide before accepting any outside PR.
3. Confirm the Apple Developer account (99 USD per year) for Developer ID signing and notarization.
4. Not audited yet: bundled fonts, icons, Excalidraw assets, `site/` content.

## Step 0: write down the development knowledge

The repo has no `AGENTS.md` and no contributor guide. Working rules live only in the maintainer's assistant memory, so a contributor, a fresh clone or another agent cannot see them. Do this first, as its own PR, because the community files link to it. Already in the repo and to keep: `README.md` (what it does, dex layout, crates, safety rules), `docs/adr`, the `docs/*.md` design notes, `docs/history`, `rust-toolchain.toml` (pinned, with the reason), `scripts/`, `.github/workflows/release-macos.yml`.

### Files to add

- `AGENTS.md` at the root, short, for any coding agent. Point to the longer docs, do not copy them.
- `docs/development.md`: build, test and release detail that `CONTRIBUTING.md` links to.
- Optional `CLAUDE.md` that only says "see AGENTS.md".

### What AGENTS.md should contain

To be re-checked against the code when writing:

- Project map: the crates and their roles (core, draw, live, graph, export, ai, mcp, menubar, app). Core, draw, live and graph have no UI.
- Toolchain and gates: the Rust version pinned in `rust-toolchain.toml`; run `cargo fmt`, `cargo clippy` and `cargo test` before claiming green.
- Build and bundle: the `scripts/` entries (`bundle-macos.sh`, `bundle-menubar-macos.sh`, `build-dmg-macos.sh`, `release-version.py`, `regen-brand.py`); rebuild and relaunch the app after a change; the cargo `target` dir is large and is cleaned afterwards.
- Testing the app safely: launch builds with `HOME` set to a scratch folder and a copy of a dex, never the real config or notes.
- Git workflow: branch from a freshly fetched `origin/main` (HTTPS if SSH fails), no pushes to `main`, feature branch plus PR, one PR per logical change merged in order, conventional commits (`feat(app): ...`), tightly coupled work stays in the parent PR, a conflict-only task changes only conflicts.
- Architecture rules: files are the source of truth; atomic writes; never overwrite a note changed on disk; agents only propose, accept is undoable; hidden `.glyphdex/` folder; settings in Application Support; the search index is disposable.
- AI security model (ADR 0013): no tools, no MCP or project config, no shell, no kept history, user-triggered with timeout and cancel, blocked folders never sent.
- Naming and UI decisions: say "dex" in user-facing text (code keeps `Vault`); view modes are Read, Edit, Markdown (code keeps Preview, Live, Source, and saved config values do not change); sky-blue accent `#52B1F7`, deeper `#1677C9` for light-mode buttons, no violet; no title popup on a new note (Cmd+N creates Untitled); notices are toasts, not red lines; the scrollbar is hidden until scroll, hover or drag; generic tasks go to the hidden Inbox, and tasks anywhere in notes must keep being reported on Home.
- How decisions are recorded: an ADR per decision in `docs/adr`; fix the duplicate `0014` number (find-and-replace and setup-wizard) first.
- Style for docs: lean, plain language, no filler.

### Also capture

- Convert the useful lessons and decisions from the assistant memory into the right place: rules into `AGENTS.md`, reasons into ADRs, how-to into `docs/development.md`. Do not paste memory wholesale: drop personal and employer-specific items and anything that is only a one-off fact.
- A short "how to add a feature" checklist: spec or ADR first, tests, UI test where it fits, update README and docs, update `CHANGELOG.md`.
- The `docs/` numbering has gaps (01, 07, 13, 15 live in `docs/history`); either leave it or note it in `docs/history/README.md`.

### Done when

A fresh clone plus `AGENTS.md` and `docs/development.md` is enough for a new contributor or a new agent session to build, test, bundle and follow the repo rules without the assistant memory.

## Steps

Branch from a freshly fetched `origin/main`. One PR per logical change, merged in order.

### 1. History and content scan

- Scan git history for secrets and personal paths with gitleaks or trufflehog.
- Review `docs/history` and the ADRs for internal or employer-specific names.
- If history is dirty, publish a fresh squashed history.

### 2. Licence and notices (PR 1)

- `LICENSE`: FSL-1.1-Apache-2.0 text taken verbatim from fsl.software, with name and year.
- `Cargo.toml`: replace `UNLICENSED` with the licence (`license-file` or SPDX).
- `THIRD_PARTY_NOTICES.md`: generated with `cargo about` or `cargo-bundle-licenses`, including the MPL-2.0 notice.
- Ship the notices inside the app (About screen) and in the DMG.
- `deny.toml` plus a CI step `cargo deny check licenses` with an allowlist.
- README licence section: say source-available under FSL, plus the trademark note below.

### 3. Asset audit (PR 2)

- Check licences of fonts, icons, the Excalidraw bundle and `site/` content under `assets/` and `site/`.
- Add attributions to the notices file.

### 4. Community files (PR 3)

- `SECURITY.md`: private reporting route. Relevant because the app spawns AI CLIs and handles private notes.
- `CONTRIBUTING.md`: build, toolchain pin, gates (fmt, clippy, tests), conventional commits, issue or ADR first for large changes, CLA or DCO reference.
- `CODE_OF_CONDUCT.md`: Contributor Covenant 2.1 with a contact address.
- `.github/ISSUE_TEMPLATE/` (bug, feature) and `PULL_REQUEST_TEMPLATE.md`. Create the labels first, since a form's labels are not applied if they do not exist. Quote date-like and number-like values in the forms.
- Optional: `CODEOWNERS`, `FUNDING.yml`.
- CLA bot (CLA Assistant) if a CLA is chosen.

### 5. Release pipeline (PR 4)

- Workflow in the source repo: build, sign with Developer ID, notarize, create the DMG, upload to the release in the target repo.
- Fine-grained token limited to the releases repo, stored as a secret.
- `CHANGELOG.md` in Keep a Changelog format, which feeds release notes.
- Update manifest (`latest.json`) with a signature the app verifies. Design this as its own ADR first. See also `docs/20-updates.md`.
- If the releases repo is separate, create its skeleton: README, licence text, changelog.

### 6. Branding

- State in the README that the name Glyphdex and the logo are trademarks, so forks must rename.
- Keep trademark terms out of the FSL text itself.

### 7. Go-live checklist

- Gates green on a clean checkout: fmt, clippy, tests, `cargo deny`.
- Test the DMG with `HOME` set to a scratch folder.
- Verify Gatekeeper opens the notarized DMG on a clean Mac.
- Make the repo public, enable private vulnerability reporting, enable Discussions or Issues as chosen.
- Add an ADR recording the licence decision and alternatives.

## File list

New: `AGENTS.md`, `docs/development.md`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, `deny.toml`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `CHANGELOG.md`, `.github/ISSUE_TEMPLATE/*`, `.github/PULL_REQUEST_TEMPLATE.md`, a licence ADR in `docs/adr`, an update-manifest ADR.

Changed: `Cargo.toml` (licence), `README.md` (licence and trademark sections), the About screen (notices), CI workflows (licence gate and release).

## Open questions

- Source public in the same repo as releases, or a release-only repo?
- CLA or DCO?
- Is in-app update checking wanted in the first release?
- Publish with full history or squashed?
