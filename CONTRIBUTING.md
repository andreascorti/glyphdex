# Contributing to Glyphdex

Thanks for your interest. Glyphdex is source-available under the FSL-1.1-Apache-2.0 licence (see `LICENSE` once the licence change is merged). It is not open source in the OSI sense, but you are welcome to report issues and send pull requests.

Please read the [Code of Conduct](CODE_OF_CONDUCT.md) first. Security problems go through the private route in [SECURITY.md](SECURITY.md), not through issues.

## Before you start

- Small fixes (a typo, a clear bug): open a pull request directly.
- Anything larger (a new feature, a change to the dex format, settings, MCP tools or the AI security model): open an issue first, or write an ADR in `docs/adr` and link it from the pull request. This avoids work that cannot be merged.
- Look at the [ADRs](docs/adr) and the design notes in `docs/` to see which decisions are already made.

## Build and test

The repository pins its Rust toolchain in `rust-toolchain.toml` (currently 1.100.0, with `clippy` and `rustfmt`). `rustup` picks it up automatically in the repo folder.

Glyphdex targets macOS. Detailed build, bundle and release notes will live in `docs/development.md`, which is added by a separate change; once that is merged, start there.

Before you open a pull request, run the gates from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All three must pass.

## Test safely

Never point a test run or a manual launch at your real notes or your real configuration. Use a scratch `HOME` and a copy of a dex, for example `HOME=/tmp/glyphdex-scratch`. Tests must not read or write your real dex, your real `~/Library/Application Support/Glyphdex` or your real caches.

## Commits and pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org/), for example `fix(core): keep the last due date` or `feat(app): add a zoom control`.
- One pull request per logical change. Keep unrelated cleanups out.
- Every commit carries a `Signed-off-by` line (`git commit -s`), see the terms below.
- Fill in the pull request template and link the issue or ADR.
- Update the README or `docs/` when behaviour changes.

## Contribution terms

<!-- decision pending: CLA or DCO -->

By contributing, you agree that:

1. Your contribution is licensed to the project under the project licence, FSL-1.1-Apache-2.0.
2. You also grant the maintainer a perpetual, worldwide, non-exclusive, royalty-free right to relicense your contribution under other terms, including future licences of the project.
3. You have the right to make the contribution, and it is your own work or you are allowed to submit it.

You confirm this by adding a `Signed-off-by: Your Name <you@example.com>` line to each commit, in the style of the [Developer Certificate of Origin](https://developercertificate.org/). There is no CLA bot. This section may change before the repository goes public.
