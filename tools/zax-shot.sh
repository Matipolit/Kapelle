#!/bin/sh
# A picture of the window drawn with zax (`--zax`), showing made-up threads, in a KWin with no
# monitor (zax's tools/headless.sh): tools/zax-shot.sh OUT.png [ITEMS]
#
# ZAX=<zax checkout> (default: ../zax-kapelle beside this one, else ../zax); SHOT_SIZE (default
# 1600x1000, physical) and SHOT_SCALE (1.25); SHOT_DELAY seconds before the picture (3);
# SHOT_ARGS, more arguments for Kapelle; SHOT_CAPTURE=-f takes the whole screen (popups too).
# SHOT_POKE="move X Y click type hello key 28 ...": input through zax's `poke` (KWin's fake
# input) after the delay, then SHOT_AFTER seconds (2) before the picture.
# SHOT_PC=away puts a project on a PC in the data instead (`--seed-pc`), a thread with jobs there
# open, on a PC ssh never reaches; SHOT_PC=here adds a PC that is this computer, through the tests'
# fake ssh, with a made-up home (as tools/shot.sh does). SHOT_CONFIG=FILE is Kapelle's config.json
# for the shot (paired devices, remote access), `@SSH@` in it standing for the fake ssh.
# The data is thrown away afterwards and the agent is the fake `claude`.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "$1")
items=${2:-40}
[ -n "$1" ] || { echo "usage: tools/zax-shot.sh OUT.png [ITEMS]" >&2; exit 2; }
zax=${ZAX:-$root/../zax-kapelle}
[ -d "$zax" ] || zax=$root/../zax
cd "$root"
# Worktrees share the target folder: their own sources first (the program is copied below).
find crates -name '*.rs' -exec touch {} +
cargo build -q -p kapelle
# Before SHOT_PC=here moves HOME, where rustup is.
[ -z "$SHOT_POKE" ] || (cd "$zax" && cargo build -q --release --example poke)
tmp=$(mktemp -d)
# A copy of this checkout's build: worktrees share `target/`, and another may build over it.
cp target/debug/kapelle "$tmp/kapelle"
. "$zax/tools/headless.sh"
app=
trap '[ -z "$app" ] || kill $app 2>/dev/null; headless_stop; rm -rf "$tmp"' EXIT
mkdir -m 700 "$tmp/run"
headless_start "kapelle-zax-shot-$$" "${SHOT_SIZE:-1600x1000}" "${SHOT_SCALE:-1.25}"
socket="$XDG_RUNTIME_DIR/$HEADLESS_SOCKET"
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json"
# T3 Code's chats: made-up ones, never the real ones (`--seed-t3`), unless T3CODE_HOME says.
if [ -z "$T3CODE_HOME" ]; then
    export T3CODE_HOME="$tmp/t3"
    "$tmp/kapelle" --seed-t3 "$T3CODE_HOME" > /dev/null
fi
case "$SHOT_PC" in
    "") XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" --seed-demo "$items" > /dev/null ;;
    # Never into the default data, even a throwaway one.
    away) XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" --data seeded --seed-pc false > /dev/null; SHOT_ARGS="--data seeded $SHOT_ARGS" ;;
    here)
        XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" --seed-demo "$items" > /dev/null
        mkdir -p "$tmp/config/kapelle"
        printf '{"sshCommand": "%s", "machines": [{"name": "PC", "ssh": "pc", "profile": "pc"}]}\n' \
            "$root/crates/app/tests/fake_ssh.sh" > "$tmp/config/kapelle/config.json"
        mkdir -p "$tmp/home/projects/render" "$tmp/home/projects/website" "$tmp/home/datasets" "$tmp/home/models"
        export HOME="$tmp/home" KAPELLE_BIN="$tmp/kapelle" KAPELLE_REMOTE_START=direct KAPELLE_REMOTE_IDLE_SECS=1
        ;;
    *) echo "SHOT_PC is away or here" >&2; exit 2 ;;
esac
if [ -n "$SHOT_CONFIG" ]; then
    mkdir -p "$tmp/config/kapelle"
    sed "s|@SSH@|$root/crates/app/tests/fake_ssh.sh|g" "$SHOT_CONFIG" > "$tmp/config/kapelle/config.json"
fi
XDG_RUNTIME_DIR="$tmp/run" WAYLAND_DISPLAY="$socket" "$tmp/kapelle" --zax --claude "$root/crates/core/tests/fake_claude.py" --open-newest $SHOT_ARGS &
app=$!
sleep "${SHOT_DELAY:-3}"
if [ -n "$SHOT_POKE" ]; then
    poke=$(realpath "$zax/target/release/examples/poke")
    mkdir -p "$HEADLESS_DIR/data/applications"
    printf '[Desktop Entry]\nType=Application\nName=zax poke\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' "$poke" > "$HEADLESS_DIR/data/applications/zax-poke.desktop"
    headless_env "$poke" $SHOT_POKE
    sleep "${SHOT_AFTER:-2}"
fi
headless_env timeout 20 spectacle -b -n "${SHOT_CAPTURE:--a}" -o "$out" 2> /dev/null
echo "$out"
