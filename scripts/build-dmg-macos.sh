#!/usr/bin/env bash
# Build a drag-and-drop DMG containing Glyphdex.app and an Applications link.
# For public distribution, set DEVELOPER_ID_APPLICATION to a Developer ID
# Application identity, then notarize and staple the resulting DMG.
#
# Usage: scripts/build-dmg-macos.sh [debug|release] (default: release)
set -euo pipefail

PROFILE="${1:-release}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/bundle/Glyphdex.app"
OUT="$ROOT/target/distribution"
VERSION="$(cargo metadata --no-deps --format-version 1 --manifest-path "$ROOT/Cargo.toml" \
  | python3 -c 'import sys,json; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="glyphdex-app"))')"
ARCH="$(uname -m)"
DMG="$OUT/Glyphdex-${VERSION}-macos-${ARCH}.dmg"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/glyphdex-dmg.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT

"$ROOT/scripts/bundle-macos.sh" "$PROFILE"
mkdir -p "$OUT"
ditto "$APP" "$STAGE/Glyphdex.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname "Glyphdex ${VERSION}" -srcfolder "$STAGE" -ov -format UDZO "$DMG"

echo "built: $DMG"
