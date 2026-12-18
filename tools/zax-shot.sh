#!/bin/sh
# A picture of the window drawn with zax (`--zax`), showing made-up threads, in a KWin with no
# monitor (zax's tools/headless.sh): tools/zax-shot.sh OUT.png [ITEMS]
#
# ZAX=<zax checkout> (default: ../zax-kapelle beside this one, else ../zax); SHOT_SIZE (default
# 1600x1000, physical) and SHOT_SCALE (1.25); SHOT_DELAY seconds before the picture (3);
# SHOT_ARGS, more arguments for Kapelle; SHOT_CAPTURE=-f takes the whole screen (popups too).
# The data is thrown away afterwards and the agent is the fake `claude`.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "$1")
items=${2:-40}
[ -n "$1" ] || { echo "usage: tools/zax-shot.sh OUT.png [ITEMS]" >&2; exit 2; }
zax=${ZAX:-$root/../zax-kapelle}
[ -d "$zax" ] || zax=$root/../zax
cd "$root"
cargo build -q -p kapelle
tmp=$(mktemp -d)
. "$zax/tools/headless.sh"
app=
trap '[ -z "$app" ] || kill $app 2>/dev/null; headless_stop; rm -rf "$tmp"' EXIT
mkdir -m 700 "$tmp/run"
headless_start "kapelle-zax-shot-$$" "${SHOT_SIZE:-1600x1000}" "${SHOT_SCALE:-1.25}"
socket="$XDG_RUNTIME_DIR/$HEADLESS_SOCKET"
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json"
XDG_RUNTIME_DIR="$tmp/run" target/debug/kapelle --seed-demo "$items" > /dev/null
XDG_RUNTIME_DIR="$tmp/run" WAYLAND_DISPLAY="$socket" target/debug/kapelle --zax --claude "$root/crates/core/tests/fake_claude.py" --open-newest $SHOT_ARGS &
app=$!
sleep "${SHOT_DELAY:-3}"
headless_env timeout 20 spectacle -b -n "${SHOT_CAPTURE:--a}" -o "$out" 2> /dev/null
echo "$out"
