#!/usr/bin/env bash
# Runs the real glyphdex-install helper on scratch bundles in a temp folder:
# once with a "new app" that reports a start (the swap must stay), once with
# one that never does (the old app must be restored). A fake `open` stands in
# for the Finder launch. Touches nothing outside the temp folder.
#
# Usage: scripts/update-install-test.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
cargo build --quiet -p glyphdex-update --bin glyphdex-install
HELPER="$ROOT/target/debug/glyphdex-install"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/glyphdex-install-test.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

make_app() { # dir tag
  mkdir -p "$1/Glyphdex.app/Contents/MacOS"
  echo '<plist/>' > "$1/Glyphdex.app/Contents/Info.plist"
  printf '%s' "$2" > "$1/Glyphdex.app/Contents/MacOS/glyphdex"
  chmod 755 "$1/Glyphdex.app/Contents/MacOS/glyphdex"
}
tag() { cat "$1/Glyphdex.app/Contents/MacOS/glyphdex"; }

run_case() { # name starts(yes|no)
  local name="$1" starts="$2"
  local apps="$WORK/$name/Applications" support="$WORK/$name/support"
  mkdir -p "$apps" "$support/staging/9.9.9"
  make_app "$apps" old
  make_app "$support/staging/9.9.9" new
  cat > "$WORK/$name/open" <<OPEN
#!/bin/sh
if [ "$starts" = yes ]; then mkdir -p "$support/updates"; printf 9.9.9 > "$support/updates/last-start"; fi
OPEN
  chmod +x "$WORK/$name/open"
  set +e
  GLYPHDEX_INSTALL_OPEN="$WORK/$name/open" "$HELPER" \
    --target "$apps/Glyphdex.app" --new "$support/staging/9.9.9/Glyphdex.app" \
    --version 9.9.9 --support-dir "$support" --start-timeout 2
  local code=$?
  set -e
  echo "$name: exit $code, installed app is '$(tag "$apps")', backup present: $([ -e "$apps/.Glyphdex.app.glyphdex-backup" ] && echo yes || echo no), staging present: $([ -e "$support/staging" ] && echo yes || echo no)"
  echo "$name: result $(tr -d '\n ' < "$support/updates/last-install.json")"
  RESULT_CODE=$code RESULT_TAG="$(tag "$apps")"
  [ ! -e "$apps/.Glyphdex.app.glyphdex-backup" ] || { echo "FAIL: backup left behind" >&2; exit 1; }
  [ ! -e "$support/staging" ] || { echo "FAIL: staging left behind" >&2; exit 1; }
}

run_case success yes
[ "$RESULT_CODE" = 0 ] && [ "$RESULT_TAG" = new ] || { echo "FAIL: success case" >&2; exit 1; }
run_case failure no
[ "$RESULT_CODE" = 1 ] && [ "$RESULT_TAG" = old ] || { echo "FAIL: failure case did not roll back" >&2; exit 1; }
echo "install test ok"
