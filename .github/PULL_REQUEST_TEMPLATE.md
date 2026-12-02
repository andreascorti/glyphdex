## Summary

<!-- One or two sentences: what this change does and why. -->

## What changed

<!-- The main changes, by area or crate. -->

## Linked issue or ADR

<!-- For example: Closes #123, or docs/adr/00NN-name.md. Larger changes need one. -->

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] Commits follow Conventional Commits and carry a `Signed-off-by` line (`git commit -s`), which also grants the maintainer the right to relicense my contribution, see CONTRIBUTING.md
- [ ] Tests and checks used a scratch `HOME` and a copy of a dex, never real notes or config
- [ ] README or docs are updated when behaviour changes
