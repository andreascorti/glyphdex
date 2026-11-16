#!/usr/bin/env bash
# Build Glyphdex.app: compile the app, build Glyphdex.icns from the supplied
# iconset (assets/app-icon, see docs/14-brand-assets.md), and assemble the bundle.
#
# Usage: scripts/bundle-macos.sh [debug|release]   (default: release)
set -euo pipefail

PROFILE="${1:-release}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ICONSET="$ROOT/assets/app-icon/Glyphdex.iconset"
OUT="$ROOT/target/bundle"
APP="$OUT/Glyphdex.app"
VERSION="$(cargo metadata --no-deps --format-version 1 --manifest-path "$ROOT/Cargo.toml" \
  | python3 -c 'import sys,json; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="glyphdex-app"))')"

case "$PROFILE" in
  release) cargo build --release --manifest-path "$ROOT/Cargo.toml" ;;
  debug)   cargo build --manifest-path "$ROOT/Cargo.toml" ;;
  *) echo "profile must be debug or release" >&2; exit 2 ;;
esac
BIN="$ROOT/target/$PROFILE/glyphdex"

[ -d "$ICONSET" ] || { echo "missing iconset: $ICONSET" >&2; exit 1; }

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/glyphdex"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Glyphdex.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Glyphdex</string>
  <key>CFBundleDisplayName</key><string>Glyphdex</string>
  <key>CFBundleIdentifier</key><string>dev.glyphdex.app</string>
  <key>CFBundleExecutable</key><string>glyphdex</string>
  <key>CFBundleIconFile</key><string>Glyphdex</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSRequiresAquaSystemAppearance</key><false/>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>dev.glyphdex.app.open</string>
      <key>CFBundleURLSchemes</key><array><string>glyphdex</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Ad-hoc sign so the bundle launches cleanly on Apple Silicon.
codesign --force --sign - "$APP" >/dev/null 2>&1 || echo "warning: ad-hoc codesign failed" >&2

echo "built: $APP"
