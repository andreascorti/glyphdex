#!/usr/bin/env bash
# Notarize and staple target/bundle/Glyphdex.app. Optional: without the Apple
# credentials it prints a notice and exits 0, so ad-hoc release builds keep
# working (ADR 0017). Needs a Developer ID signed app (DEVELOPER_ID_APPLICATION).
#
# Environment: APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD (an app-specific password)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/bundle/Glyphdex.app"
if [ -z "${APPLE_ID:-}" ] || [ -z "${APPLE_TEAM_ID:-}" ] || [ -z "${APPLE_APP_PASSWORD:-}" ]; then
  echo "notarize: APPLE_ID, APPLE_TEAM_ID or APPLE_APP_PASSWORD not set, skipping notarization"
  exit 0
fi
ZIP="$(mktemp -d "${TMPDIR:-/tmp}/glyphdex-notarize.XXXXXX")/Glyphdex.zip"
ditto -c -k --keepParent "$APP" "$ZIP"
xcrun notarytool submit "$ZIP" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
  --password "$APPLE_APP_PASSWORD" --wait
xcrun stapler staple "$APP"
rm -rf "$(dirname "$ZIP")"
echo "notarized and stapled: $APP"
