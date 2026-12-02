# Development

How to build, test, bundle and release Glyphdex. The short rules are in [AGENTS.md](../AGENTS.md).

## Requirements

- The Xcode command line tools. The app runs on macOS 13 or later (`LSMinimumSystemVersion`).
- rustup. The toolchain is pinned in `rust-toolchain.toml` with the reason; the first `cargo` call installs it. The global default is untouched.
- Python 3 for the scripts in `scripts/`.

## Gates

Run from the repo root before you open a PR:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

One crate: `cargo test -p glyphdex-core`. One test: `cargo test -p glyphdex-app <name>`.

Headless UI tests of the app are in `crates/glyphdex-app/src/workspace/ui_tests/`. Use them to drive real interaction (clicks, keys, scrolling) rather than testing only pure functions.

Two test files read a dex and skip when none is set. Point them at a copy, never at your real dex:

- `crates/glyphdex-core/tests/okf_dex.rs`: set `GLYPHDEX_DEX_COPY`.
- `crates/glyphdex-core/tests/real_vault.rs`: set `GLYPHDEX_REAL_VAULT`, run with `-- --ignored`.

## CI

`.github/workflows/ci.yml` runs on every pull request and on pushes to `main`, and cancels a run when a newer commit arrives. It has three jobs:

- `fmt`: `cargo fmt --all --check`.
- `portable`: clippy with `-D warnings` and tests of `core`, `draw`, `live`, `graph`, `export`, `ai` and `mcp` on Linux. These crates have no UI dependency.
- `macos`: build, clippy and tests of the whole workspace on macOS, because GPUI builds there only. It runs on the `macos-15` runner (Apple silicon) and selects the newest installed Xcode 26 with `xcode-select`, which gives the macOS 26 SDK.

Tests run with a scratch `HOME`. The toolchain comes from `rust-toolchain.toml`, and `~/.cargo` and `target` are cached with `actions/cache`. Update the `portable` crate list when you add a crate without a UI dependency.

Jobs have `timeout-minutes` (10, 30 and 45) so a hung build fails instead of running for hours. The timeout counts running time only, so a macOS job can still fail with "not acquired by Runner" after about 15 minutes when GitHub has no capacity, and the fix is to re-run the job.

## Run and bundle

`scripts/` entries:

| Script | What it does |
|---|---|
| `bundle-macos.sh [debug\|release]` | Builds `target/bundle/Glyphdex.app` with the menu bar helper in `Contents/Helpers` and the `glyphdex-install` updater helper. Ad hoc signed, or Developer ID signed when `DEVELOPER_ID_APPLICATION` is set |
| `bundle-menubar-macos.sh [debug\|release]` | Builds the menu bar helper alone as `Glyphdex Menu.app` |
| `build-dmg-macos.sh [debug\|release]` | Runs the bundle script (skip with `SKIP_BUNDLE=1`) and writes `target/distribution/Glyphdex-<version>-macos-<arch>.dmg` |
| `make-update-archive-macos.sh <version> <arch>` | Packs the bundle into the update archive `.app.tar.gz` |
| `notarize-macos.sh` | Notarizes and staples the bundle. Needs `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`. Without them it prints a notice and exits 0 |
| `release-version.py next\|set\|notes` | Computes the next version from conventional commits, writes it to `Cargo.toml` and `Cargo.lock`, prints commit subjects since the last tag |
| `update-keygen.sh` | Creates the Ed25519 key pair that signs updates |
| `update-dry-run.sh` | Dry run of manifest signing with a throwaway key. Uploads nothing |
| `update-install-test.sh` | Runs the real installer helper on scratch bundles in a temp folder |
| `regen-brand.py`, `png-to-icns.py` | Brand raster and icon generation from `assets/` |

Rebuild the bundle after every code change you want to see. A debug build is faster: `scripts/bundle-macos.sh debug`.

Environment variables the app reads: `GLYPHDEX_DEX` and `GLYPHDEX_VAULT` (the dex to open), `GLYPHDEX_NO_MENUBAR` (do not start the menu bar helper), `GLYPHDEX_REDUCE_MOTION`, `GLYPHDEX_UPDATE_URL` and `GLYPHDEX_UPDATE_PUBLIC_KEY` (point the updater at a test manifest, see [20-updates.md](20-updates.md)).

## Test the app with a scratch HOME

A launched build reads and writes `~/Library/Application Support/Glyphdex/config.json`, and opens notes. Never do that with your real settings or dex.

```bash
SCRATCH=$(mktemp -d)
cp -R /path/to/a/dex "$SCRATCH/dex"
HOME="$SCRATCH" GLYPHDEX_NO_MENUBAR=1 \
  ./target/bundle/Glyphdex.app/Contents/MacOS/glyphdex "$SCRATCH/dex"
```

With an empty scratch HOME and no dex argument you get the first run wizard. Afterwards, check that the copy and only the copy changed. Delete `$SCRATCH` when done.

To try a build next to the one you use daily, give the test bundle another name and bundle identifier, or just run the binary inside `target/bundle` as above. Do not copy it over `/Applications`.

## Clean up

`target/` grows to several GB. When you finish a session of builds:

```bash
cargo clean --profile dev
cargo clean --release
```

Both keep downloaded dependencies. Do not run plain `cargo clean` unless you want a full rebuild.

## Release

Releases are cut by the workflow `.github/workflows/release-macos.yml`, run from `main` (Actions, Run workflow, bump `auto`, `patch`, `minor` or `major`). It computes the version with `release-version.py`, builds Intel and Apple Silicon DMGs and update archives, signs the update manifest, commits `chore(release): v<version>` to `main`, tags it and publishes a GitHub Release. Do not bump versions by hand.

Signing is optional. Without Developer ID secrets the build is ad hoc signed, and without `UPDATE_SIGNING_KEY` no update manifest is published and the release warns. Details, the key setup and the manifest format are in [20-updates.md](20-updates.md) and [ADR 0017](adr/0017-in-app-updates.md).

## Docs and decisions

- One ADR per decision in `docs/adr/`, numbered in order. Check `ls docs/adr` for the next free number, and for repeats.
- Design notes are `docs/NN-*.md`. Old plans are in `docs/history/` and the gaps in the numbering come from there.
- Checklist for a feature: ADR or spec first, tests (and a UI test where it fits), then README and docs.
