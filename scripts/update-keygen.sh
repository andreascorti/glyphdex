#!/usr/bin/env bash
# Generate the Ed25519 keypair that signs updates (ADR 0015, docs/20-updates.md).
#
# Prints the private key (store it in the GitHub secret UPDATE_SIGNING_KEY and in
# a password manager, never in the repo) and the public key (put it in
# EMBEDDED_PUBLIC_KEY in crates/glyphdex-update/src/lib.rs).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cargo run --quiet --manifest-path "$ROOT/Cargo.toml" -p glyphdex-update --bin glyphdex-release -- keygen
echo >&2
echo "Keep PRIVATE_KEY secret. Put PUBLIC_KEY into EMBEDDED_PUBLIC_KEY (crates/glyphdex-update/src/lib.rs)." >&2
