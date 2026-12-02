# AGENTS.md

Rules for any coding agent or contributor working on Glyphdex, a local-first notes app for macOS in Rust on GPUI. Build, test and release detail is in [docs/development.md](docs/development.md). What the app does is in [README.md](README.md). Design is in `docs/00-overview.md` and the ADRs in `docs/adr/`.

## Crates

All crates are in `crates/`. `core`, `draw`, `live`, `graph` and `export` have no UI dependency.

| Crate | Role |
|---|---|
| `glyphdex-core` | Note model, dex (code: `Vault`), SQLite index, tasks, Inbox, settings, OKF |
| `glyphdex-draw` | Drawing engine: Excalidraw schema, connectors, SVG |
| `glyphdex-live` | Live editor core: buffer, undo, markdown per line |
| `glyphdex-graph` | Knowledge graph, suggestions, proposals |
| `glyphdex-export` | Markdown + SVG, Confluence ADF, OKF bundle |
| `glyphdex-ai` | Connector to AI command line tools (ADR 0013) |
| `glyphdex-mcp` | MCP server, stdio binary and local HTTP inside the app |
| `glyphdex-update` | In-app updates and the installer helper (ADR 0017) |
| `glyphdex-menubar` | Menu bar helper (AppKit), a separate process |
| `glyphdex-app` | The GPUI app. Headless UI tests live under `src/workspace/ui_tests/` |

Put logic in the pure crates with unit tests. Keep the app crate to wiring and views.

## Toolchain and gates

The Rust version is pinned in `rust-toolchain.toml` (rustup installs it on first use). Before saying work is green, run all three and read the result:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Pin new dependencies exactly. `gpui-kit` is pinned with `=` on purpose.

## Build and bundle

Scripts are in `scripts/`: `bundle-macos.sh`, `bundle-menubar-macos.sh`, `build-dmg-macos.sh`, `make-update-archive-macos.sh`, `notarize-macos.sh`, `release-version.py`, `update-keygen.sh`, `update-dry-run.sh`, `update-install-test.sh`, `regen-brand.py`, `png-to-icns.py`. Usage is in [docs/development.md](docs/development.md).

- A code change shows in the app only after you rebuild the bundle and relaunch it.
- `target/` gets very large. Clean it when you finish with `cargo clean --profile dev` and `cargo clean --release`.
- A DMG or `.app` is a build artifact. Never commit one.
- Do not run a release build unless the task needs it.

## Test the app safely

Never launch a build on the real dex or with the real `HOME`. Settings are written to `~/Library/Application Support/Glyphdex/config.json`, and a test launch changes them. Use a scratch `HOME` and a copy of a dex:

```bash
SCRATCH=$(mktemp -d)
cp -R /path/to/some/dex "$SCRATCH/dex"
HOME="$SCRATCH" ./target/bundle/Glyphdex.app/Contents/MacOS/glyphdex "$SCRATCH/dex"
```

Say plainly when you did not see the UI. Green unit tests of logic do not show that a control works on screen.

## Git workflow

- Branch from a freshly fetched `origin/main`. If SSH fails, fetch over HTTPS.
- Never push to `main`. Use a feature branch and a pull request.
- One PR per logical change, merged in order. Work tightly coupled to a parent feature stays in the parent PR.
- Conventional commits, such as `feat(app): ...`, `fix(core): ...`, `docs: ...`. One commit per logical step. The PR title is a conventional commit too, because the release version is computed from them (`scripts/release-version.py`).
- Stage explicit paths. Never `git add -A` or `git commit -a`.
- A conflict-only task changes only the conflicts.
- Do not bump versions by hand. The release workflow commits `chore(release): v<version>`.

## Architecture rules

- Files are the source of truth. A dex is a folder of markdown files.
- Every write is atomic: temp file, then rename.
- Never overwrite a note that changed on disk. Keep the user's edits and say so.
- Agents and suggestions only propose. A note changes when the user accepts, and accepting can be undone.
- Anything Glyphdex adds lives in the hidden `.glyphdex/` folder of the dex. Generic tasks go to `.glyphdex/inbox.md`.
- Tasks written in any note must keep being reported on Home.
- Settings live in Application Support. The search index lives in Caches and is disposable.
- Deleting moves to the Trash.

## AI security model (ADR 0013)

Calls to AI command line tools are opt in and started by the user, with a timeout and Cancel. Each call has no tools (Codex is the documented exception), no MCP servers or project config, no shell, and no kept history. Folders hidden from agents are never sent. Read ADR 0013 before changing `glyphdex-ai`.

## Naming and UI decisions

- Say "dex" in text the user sees. Code keeps `Vault`.
- View modes are Read, Edit and Markdown in the UI. Code keeps Preview, Live and Source, and saved config values do not change.
- Accent is sky blue `#52B1F7`. Light mode buttons and links use `#1677C9`. No violet.
- Cmd+N creates "Untitled" with no title popup.
- Notices are toasts, not red lines of text.
- The scrollbar is hidden until you scroll, hover or drag.
- Edit mode has the formatting toolbar. Markdown and Read modes do not (ADR 0016).

## Decisions and docs

- Record each decision as an ADR in `docs/adr/` named `NNNN-short-title.md`, with the next free number.
- Known issue: ADR numbers must be unique. On this branch they run 0001 to 0017 with no repeat. The local `origin/main` ref used while writing this showed two files numbered 0014 (find and replace, setup wizard). Run `ls docs/adr` before adding one, and fix any repeat in its own commit.
- `docs/` numbering has gaps on purpose: 01, 07, 13 and 15 are in `docs/history/`.
- Docs are lean and in plain language. No filler. Do not use dashes as punctuation in prose.
- Add a feature in this order: ADR or spec, tests, a UI test where it fits, then update README and docs.
