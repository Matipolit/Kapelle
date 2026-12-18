#!/bin/sh
# A picture of the window drawn with zax (`--zax`), showing made-up threads, in a KWin with no
# monitor (zax's tools/headless.sh): tools/zax-shot.sh OUT.png [ITEMS]
#
# ZAX=<zax checkout> (default: ../zax-kapelle beside this one, else ../zax); SHOT_SIZE (default
# 1600x1000, physical) and SHOT_SCALE (1.25); SHOT_DELAY seconds before the picture (3);
# SHOT_ARGS, more arguments for Kapelle; SHOT_CAPTURE=-f takes the whole screen (popups too).
# SHOT_POKE="move X Y click type hello key 28 ...": input through zax's `poke` (KWin's fake
# input) after the delay, then SHOT_AFTER seconds (2) before the picture.
# The data is thrown away afterwards and the agent is the fake `claude`.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "$1")
items=${2:-40}
[ -n "$1" ] || { echo "usage: tools/zax-shot.sh OUT.png [ITEMS]" >&2; exit 2; }
zax=${ZAX:-$root/../zax-kapelle}
[ -d "$zax" ] || zax=$root/../zax
cd "$root"
# Worktrees share the target folder: their own sources first, and the program copied at once.
find crates -name '*.rs' -exec touch {} +
cargo build -q -p kapelle
tmp=$(mktemp -d)
cp target/debug/kapelle "$tmp/kapelle"
. "$zax/tools/headless.sh"
app=
trap '[ -z "$app" ] || kill $app 2>/dev/null; headless_stop; rm -rf "$tmp"' EXIT
mkdir -m 700 "$tmp/run"
headless_start "kapelle-zax-shot-$$" "${SHOT_SIZE:-1600x1000}" "${SHOT_SCALE:-1.25}"
socket="$XDG_RUNTIME_DIR/$HEADLESS_SOCKET"
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json"
XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" --seed-demo "$items" > /dev/null
XDG_RUNTIME_DIR="$tmp/run" WAYLAND_DISPLAY="$socket" "$tmp/kapelle" --zax --claude "$root/crates/core/tests/fake_claude.py" --open-newest $SHOT_ARGS &
app=$!
sleep "${SHOT_DELAY:-3}"
if [ -n "$SHOT_POKE" ]; then
    (cd "$zax" && cargo build -q --release --example poke)
    poke=$(realpath "$zax/target/release/examples/poke")
    mkdir -p "$HEADLESS_DIR/data/applications"
    printf '[Desktop Entry]\nType=Application\nName=zax poke\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' "$poke" > "$HEADLESS_DIR/data/applications/zax-poke.desktop"
    headless_env "$poke" $SHOT_POKE
    sleep "${SHOT_AFTER:-2}"
fi
headless_env timeout 20 spectacle -b -n "${SHOT_CAPTURE:--a}" -o "$out" 2> /dev/null
echo "$out"
