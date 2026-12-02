#!/usr/bin/env bash
# Build "Glyphdex Menu.app": the menu bar helper (no Dock icon, LSUIElement).
#
# Usage: scripts/bundle-menubar-macos.sh [debug|release]   (default: release)
# Run:   open "target/bundle/Glyphdex Menu.app" --env GLYPHDEX_VAULT=/path/to/vault
#   or   "target/bundle/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar" /path/to/vault
set -euo pipefail

PROFILE="${1:-release}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/target/bundle"
APP="$OUT/Glyphdex Menu.app"
VERSION="$(cargo metadata --no-deps --format-version 1 --manifest-path "$ROOT/Cargo.toml" \
  | python3 -c 'import sys,json; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="glyphdex-menubar"))')"

case "$PROFILE" in
  release) cargo build --release -p glyphdex-menubar --manifest-path "$ROOT/Cargo.toml" ;;
  debug)   cargo build -p glyphdex-menubar --manifest-path "$ROOT/Cargo.toml" ;;
  *) echo "profile must be debug or release" >&2; exit 2 ;;
esac
BIN="$ROOT/target/$PROFILE/glyphdex-menubar"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp "$BIN" "$APP/Contents/MacOS/glyphdex-menubar"
mkdir -p "$APP/Contents/Resources"
cp "$ROOT/LICENSE" "$ROOT/THIRD_PARTY_NOTICES.md" "$APP/Contents/Resources/"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Glyphdex Menu</string>
  <key>CFBundleDisplayName</key><string>Glyphdex Menu</string>
  <key>CFBundleIdentifier</key><string>dev.glyphdex.app.menubar</string>
  <key>CFBundleExecutable</key><string>glyphdex-menubar</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

codesign --force --sign - "$APP" >/dev/null 2>&1 || echo "warning: ad-hoc codesign failed" >&2

echo "built: $APP"
