#!/usr/bin/env bash
# Local dry run of the release signing steps, with a throwaway key: builds two
# fake update archives, generates and signs latest.json for them, then verifies
# the result the way the app does. Nothing is uploaded and no real key is used.
#
# Usage: scripts/update-dry-run.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/glyphdex-update-dry.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
cd "$ROOT"
cargo build --quiet -p glyphdex-update --bin glyphdex-release
TOOL="$ROOT/target/debug/glyphdex-release"

keys="$("$TOOL" keygen)"
export UPDATE_SIGNING_KEY="$(printf '%s\n' "$keys" | sed -n 's/^PRIVATE_KEY=//p')"
PUBLIC="$(printf '%s\n' "$keys" | sed -n 's/^PUBLIC_KEY=//p')"

for arch in apple-silicon intel; do
  mkdir -p "$WORK/$arch/Glyphdex.app/Contents/MacOS"
  echo "fake $arch" > "$WORK/$arch/Glyphdex.app/Contents/MacOS/glyphdex"
  COPYFILE_DISABLE=1 tar -czf "$WORK/Glyphdex-9.9.9-macos-$arch.app.tar.gz" -C "$WORK/$arch" Glyphdex.app
done
BASE="https://example.invalid/releases/download/v9.9.9"
printf -- '- feat: a thing\n- fix: another\n' > "$WORK/notes.txt"

"$TOOL" manifest --version 9.9.9 --notes-file "$WORK/notes.txt" --out "$WORK/out" \
  --artifact "darwin-aarch64=$BASE/Glyphdex-9.9.9-macos-apple-silicon.app.tar.gz=$WORK/Glyphdex-9.9.9-macos-apple-silicon.app.tar.gz" \
  --artifact "darwin-x86_64=$BASE/Glyphdex-9.9.9-macos-intel.app.tar.gz=$WORK/Glyphdex-9.9.9-macos-intel.app.tar.gz"

"$TOOL" verify --manifest "$WORK/out/latest.json" --sig "$WORK/out/latest.json.sig" --public-key "$PUBLIC" \
  --artifact "darwin-aarch64=$WORK/Glyphdex-9.9.9-macos-apple-silicon.app.tar.gz" \
  --artifact "darwin-x86_64=$WORK/Glyphdex-9.9.9-macos-intel.app.tar.gz"

# A tampered manifest must be refused.
sed 's/9\.9\.9/9.9.8/' "$WORK/out/latest.json" > "$WORK/tampered.json"
if "$TOOL" verify --manifest "$WORK/tampered.json" --sig "$WORK/out/latest.json.sig" --public-key "$PUBLIC" 2>/dev/null; then
  echo "FAIL: a tampered manifest was accepted" >&2
  exit 1
fi
echo "dry run ok"
