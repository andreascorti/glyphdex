# Contributing to Glyphdex

Thanks for your interest. Glyphdex is source-available under the FSL-1.1-ALv2 licence (Functional Source License 1.1 with an Apache 2.0 future licence), see [LICENSE](LICENSE). It is not open source in the OSI sense, but you are welcome to report issues and send pull requests.

Please read the [Code of Conduct](CODE_OF_CONDUCT.md) first. Security problems go through the private route in [SECURITY.md](SECURITY.md), not through issues.

## Before you start

- Small fixes (a typo, a clear bug): open a pull request directly.
- Anything larger (a new feature, a change to the dex format, settings, MCP tools or the AI security model): open an issue first, or write an ADR in `docs/adr` and link it from the pull request. This avoids work that cannot be merged.
- Look at the [ADRs](docs/adr) and the design notes in `docs/` to see which decisions are already made.

## Build and test

The repository pins its Rust toolchain in `rust-toolchain.toml` (see that file for the version, with `clippy` and `rustfmt`). `rustup` picks it up automatically in the repo folder.

Glyphdex targets macOS. Detailed build, bundle and release notes are in [docs/development.md](docs/development.md), so start there.

Before you open a pull request, run the gates from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All three must pass. The same checks run on every pull request in `.github/workflows/ci.yml`: formatting, then clippy and tests of the crates without a UI dependency on Linux, then build, clippy and tests of the whole workspace on macOS. A pull request needs them green to merge.

## Test safely

Never point a test run or a manual launch at your real notes or your real configuration. Use a scratch `HOME` and a copy of a dex, for example `HOME=/tmp/glyphdex-scratch`. Tests must not read or write your real dex, your real `~/Library/Application Support/Glyphdex` or your real caches.

## Commits and pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org/), for example `fix(core): keep the last due date` or `feat(app): add a zoom control`.
- One pull request per logical change. Keep unrelated cleanups out.
- Every commit carries a `Signed-off-by` line (`git commit -s`), see the terms below.
- Fill in the pull request template and link the issue or ADR.
- Update the README or `docs/` when behaviour changes.

## Contribution terms

By contributing, you agree that:

1. Your contribution is licensed to the project under the project licence, FSL-1.1-ALv2 (which converts to Apache 2.0 two years after each release).
2. Your sign-off is also a grant: you give the maintainer a perpetual, worldwide, non-exclusive, royalty-free right to relicense your contribution under other terms, including future licences of the project. The maintainer may therefore use it under terms other than the Apache 2.0 future licence.
3. You keep the copyright in your contribution.
4. You have the right to make the contribution, and it is your own work or you are allowed to submit it.

You confirm this by adding a `Signed-off-by: Your Name <you@example.com>` line to each commit (`git commit -s`), in the style of the [Developer Certificate of Origin](https://developercertificate.org/). A check on every pull request (`.github/workflows/dco.yml`) fails when a commit has no such line. There is no CLA bot. The check skips merge commits, bot authors and commits authored by the repository owner, because the maintainer's own commits are covered by the grant above.
