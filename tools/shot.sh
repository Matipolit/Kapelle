#!/bin/sh
# A picture of Kapelle's window showing made-up threads, without a person at
# it: tools/shot.sh OUT.png [ITEMS [FILE]]
#
# With FILE (a path in this repository, perhaps with `:line`), the reader is
# open on it.
#
# SHOT_PC=away puts a project on a PC in the data instead (`--seed-pc`): a
# thread with jobs running there, on a PC that ssh never reaches, so it shows
# as disconnected. SHOT_PC=here adds a PC that is this computer, through the
# fake ssh of the tests, with a made-up home of its own, to the made-up
# threads; for the folders it lists (SHOT_ARGS="--add-on PC").
#
# The data is thrown away afterwards and the agent is the fake `claude`,
# so nothing real runs. Off-screen by default, with Qt's fallback colours;
# SHOT_ON_SCREEN=1 opens the window on the desktop for a few seconds, for
# the real style and colours.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$1
items=${2:-40}
[ -n "$out" ] || { echo "usage: tools/shot.sh OUT.png [ITEMS [FILE]]" >&2; exit 2; }
[ -z "$3" ] || SHOT_ARGS="$SHOT_ARGS --open-file $3"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# A runtime folder of its own too: the real one is the running Kapelle's, whose
# sockets a Kapelle with the same data name there would take.
# On the desktop, the window still finds Wayland in the real one.
mkdir -m 700 "$tmp/run"
case "$WAYLAND_DISPLAY" in
    ""|/*) ;;
    *) export WAYLAND_DISPLAY="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/$WAYLAND_DISPLAY" ;;
esac
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp/run"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json"
[ -n "$SHOT_ON_SCREEN" ] || export QT_QPA_PLATFORM=offscreen
cd "$root"
cargo build -q -p kapelle
case "$SHOT_PC" in
    "") target/debug/kapelle --seed-demo "$items" ;;
    # Never into the default data, even a throwaway one.
    away) target/debug/kapelle --data seeded --seed-pc false; SHOT_ARGS="--data seeded $SHOT_ARGS" ;;
    here)
        # Not --seed-pc: the made-up PC's id would be another computer's
        # than the one answering, which would be refused. The PC's data is
        # its own ("pc"), so that it answers as another computer.
        target/debug/kapelle --seed-demo "$items"
        mkdir -p "$tmp/config/kapelle"
        printf '{"sshCommand": "%s", "machines": [{"name": "PC", "ssh": "pc", "profile": "pc"}]}\n' \
            "$root/crates/app/tests/fake_ssh.sh" > "$tmp/config/kapelle/config.json"
        # The PC's service runs here as Kapelle itself, in a home of its own;
        # it quits soon after the window.
        mkdir -p "$tmp/home/projects/render" "$tmp/home/projects/website" "$tmp/home/datasets" "$tmp/home/models"
        export HOME="$tmp/home" KAPELLE_BIN="$root/target/debug/kapelle" \
            KAPELLE_REMOTE_START=direct KAPELLE_REMOTE_IDLE_SECS=1
        ;;
    *) echo "SHOT_PC is away or here" >&2; exit 2 ;;
esac
# SHOT_ARGS: more arguments for Kapelle, such as --settings.
timeout 30 target/debug/kapelle --qt --claude "$root/crates/core/tests/fake_claude.py" --shot "$out" --shot-delay "${SHOT_DELAY:-2500}" $SHOT_ARGS
