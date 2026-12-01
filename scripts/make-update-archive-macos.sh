#!/usr/bin/env bash
# Pack target/bundle/Glyphdex.app into the update artifact
# target/distribution/Glyphdex-<version>-macos-<arch>.app.tar.gz (ADR 0017).
# Run after scripts/bundle-macos.sh (scripts/build-dmg-macos.sh does that).
#
# Usage: scripts/make-update-archive-macos.sh <version> <arch-label>
set -euo pipefail
VERSION="${1:?version}"
ARCH="${2:?arch label, for example apple-silicon or intel}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/bundle/Glyphdex.app"
OUT="$ROOT/target/distribution/Glyphdex-${VERSION}-macos-${ARCH}.app.tar.gz"
[ -d "$APP" ] || { echo "missing $APP, run scripts/bundle-macos.sh first" >&2; exit 1; }
mkdir -p "$ROOT/target/distribution"
rm -f "$OUT"
# COPYFILE_DISABLE keeps AppleDouble ._ files and xattrs out of the archive.
COPYFILE_DISABLE=1 tar -czf "$OUT" -C "$ROOT/target/bundle" Glyphdex.app
echo "built: $OUT"
