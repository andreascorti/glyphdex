#!/usr/bin/env bash
# Build Glyphdex.app with its menu bar helper nested inside Contents/Helpers.
# The app launches the helper automatically when it starts.
#
# Usage: scripts/bundle-macos.sh [debug|release] (default: release)
set -euo pipefail

PROFILE="${1:-release}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/target/bundle"
APP="$OUT/Glyphdex.app"
STAGE="$OUT/.Glyphdex.app.$$"
ICONSET="$ROOT/assets/app-icon/Glyphdex.iconset"
VERSION="$(cargo metadata --no-deps --format-version 1 --manifest-path "$ROOT/Cargo.toml" \
  | python3 -c 'import sys,json; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="glyphdex-app"))')"
SIGNING_IDENTITY="${DEVELOPER_ID_APPLICATION:-}"

case "$PROFILE" in
  release) cargo build --release -p glyphdex-app -p glyphdex-menubar -p glyphdex-update --bin glyphdex --bin glyphdex-menubar --bin glyphdex-install --manifest-path "$ROOT/Cargo.toml" ;;
  debug)   cargo build -p glyphdex-app -p glyphdex-menubar -p glyphdex-update --bin glyphdex --bin glyphdex-menubar --bin glyphdex-install --manifest-path "$ROOT/Cargo.toml" ;;
  *) echo "profile must be debug or release" >&2; exit 2 ;;
esac

APP_BIN="$ROOT/target/$PROFILE/glyphdex"
MENUBAR_BIN="$ROOT/target/$PROFILE/glyphdex-menubar"
INSTALL_BIN="$ROOT/target/$PROFILE/glyphdex-install"
for required in "$APP_BIN" "$MENUBAR_BIN" "$INSTALL_BIN" \
  "$ICONSET/icon_16x16.png" "$ICONSET/icon_32x32.png" "$ICONSET/icon_64x64.png" \
  "$ICONSET/icon_128x128.png" "$ICONSET/icon_256x256.png" \
  "$ICONSET/icon_512x512.png" "$ICONSET/icon_1024x1024.png"; do
  [ -f "$required" ] || { echo "missing bundle input: $required" >&2; exit 1; }
done

rm -rf "$STAGE"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p \
  "$STAGE/Contents/MacOS" \
  "$STAGE/Contents/Resources" \
  "$STAGE/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS"
cp "$APP_BIN" "$STAGE/Contents/MacOS/glyphdex"
# The in-app updater copies this out and runs it while the app is replaced (ADR 0017).
cp "$INSTALL_BIN" "$STAGE/Contents/MacOS/glyphdex-install"
cp "$MENUBAR_BIN" "$STAGE/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar"
python3 "$ROOT/scripts/png-to-icns.py" "$ICONSET" "$STAGE/Contents/Resources/Glyphdex.icns"
# Licence and third party notices travel with every copy of the app (FSL redistribution clause).
cp "$ROOT/LICENSE" "$ROOT/THIRD_PARTY_NOTICES.md" "$STAGE/Contents/Resources/"

cat > "$STAGE/Contents/Info.plist" <<PLIST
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
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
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

cat > "$STAGE/Contents/Helpers/Glyphdex Menu.app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Glyphdex Menu</string>
  <key>CFBundleDisplayName</key><string>Glyphdex Menu</string>
  <key>CFBundleIdentifier</key><string>dev.glyphdex.app.menubar</string>
  <key>CFBundleExecutable</key><string>glyphdex-menubar</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
printf 'APPL????' > "$STAGE/Contents/PkgInfo"
printf 'APPL????' > "$STAGE/Contents/Helpers/Glyphdex Menu.app/Contents/PkgInfo"

# Sign the helper first, then the containing app. Without a Developer ID, use
# an ad-hoc signature for local builds; that bundle is not notarization-ready.
if [ -n "$SIGNING_IDENTITY" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGNING_IDENTITY" \
    "$STAGE/Contents/Helpers/Glyphdex Menu.app"
  codesign --force --options runtime --timestamp --deep --sign "$SIGNING_IDENTITY" "$STAGE"
else
  codesign --force --sign - "$STAGE/Contents/Helpers/Glyphdex Menu.app"
  codesign --force --sign - --deep "$STAGE"
fi

rm -rf "$APP"
mv "$STAGE" "$APP"
trap - EXIT
echo "built: $APP"
