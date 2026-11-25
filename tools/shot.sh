#!/bin/sh
# A picture of Kapelle's window showing made-up threads, without a person at
# it: tools/shot.sh OUT.png [ITEMS]
#
# The profile is thrown away afterwards and the agent is the fake `claude`,
# so nothing real runs. Off-screen by default, with Qt's fallback colours;
# SHOT_ON_SCREEN=1 opens the window on the desktop for a few seconds, for
# the real style and colours.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$1
items=${2:-40}
[ -n "$out" ] || { echo "usage: tools/shot.sh OUT.png [ITEMS]" >&2; exit 2; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json"
[ -n "$SHOT_ON_SCREEN" ] || export QT_QPA_PLATFORM=offscreen
cd "$root"
cargo build -q -p kapelle
target/debug/kapelle --seed-demo "$items"
# SHOT_ARGS: more arguments for Kapelle, such as --settings.
timeout 30 target/debug/kapelle --claude "$root/crates/core/tests/fake_claude.py" --shot "$out" --shot-delay "${SHOT_DELAY:-2500}" $SHOT_ARGS
