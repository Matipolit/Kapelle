#!/bin/sh
# Starts Kapelle off-screen for a few seconds, on throwaway data and the fake
# claude, and fails if QML complained.
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
out=$(XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" QT_QPA_PLATFORM=offscreen \
      FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json" \
      timeout 6 cargo run -q -p kapelle -- --claude "$root/crates/core/tests/fake_claude.py" "$@" 2>&1)
rm -rf "$tmp"
echo "$out" | grep -E 'qrc:/.*(rror|is not a type|not installed|Unable to assign|Cannot)' && exit 1
exit 0
