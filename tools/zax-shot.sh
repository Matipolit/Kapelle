#!/bin/sh
# A picture of the window showing made-up threads, in a KWin with no
# monitor (zax's tools/headless.sh): tools/zax-shot.sh OUT.png [ITEMS]
#
# ZAX=<zax checkout> (default: ../zax beside this one); SHOT_SIZE (default
# 1600x1000, physical) and SHOT_SCALE (1.25); SHOT_DELAY seconds before the picture (3);
# SHOT_ARGS, more arguments for Kapelle; SHOT_CAPTURE=-f takes the whole screen (popups too).
# SHOT_POKE="move X Y click type hello key 28 ...": input through zax's `poke` (KWin's fake
# input) after the delay, then SHOT_AFTER seconds (2) before the picture.
# SHOT_PC=away puts a project on a PC in the data instead (`--seed-pc`), a thread with jobs there
# open, on a PC ssh never reaches; SHOT_PC=here adds a PC that is this computer, through the tests'
# fake ssh, with a made-up home (its folders aren't yours); SHOT_PC=paired adds a second Kapelle
# without a window, paired as "PC", whose project is shown here (SHOT_PC_STOP=1 stops it before the
# picture; SHOT_PC_SHOWN= shows none of it; SHOT_PC_MAY, a JSON object, is what it lets this one
# do). SHOT_CONFIG=FILE is Kapelle's
# config.json for the shot (paired devices, remote access), `@SSH@` in it standing for the fake ssh.
# SHOT_LIGHT=1: in Breeze Light's colours. KAPELLE_ZAX_PAGE=calls with ITEMS 0: a tool call of each
# kind, opened.
# The data is thrown away afterwards and the agent is the fake `claude`.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "$1")
items=${2:-40}
[ -n "$1" ] || { echo "usage: tools/zax-shot.sh OUT.png [ITEMS]" >&2; exit 2; }
zax=${ZAX:-$root/../zax}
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
app= pc=
# `|| true`: a killed program's `wait` fails, and `set -e` would end the trap there.
trap '[ -z "$app" ] || { kill $app 2>/dev/null || true; wait $app 2>/dev/null || true; }; [ -z "$pc" ] || { kill $pc 2>/dev/null || true; wait $pc 2>/dev/null || true; }; headless_stop || true; rm -rf "$tmp"' EXIT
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
    paired)
        export KAPELLE_REMOTE_START=direct KAPELLE_REMOTE_IDLE_SECS=1
        run() { XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" "$@"; }
        run --seed-demo "$items" > /dev/null
        run --data pc --seed-demo "$items" > /dev/null
        port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
        mkdir -p "$tmp/config/kapelle/profiles/pc"
        printf '{"remoteAccess": {"enabled": true, "listen": "127.0.0.1:%s"}}\n' "$port" > "$tmp/config/kapelle/profiles/pc/config.json"
        start_pc() {
            XDG_RUNTIME_DIR="$tmp/run" "$tmp/kapelle" --data pc --claude "$root/crates/core/tests/fake_claude.py" --headless > "$tmp/pc.log" 2>&1 &
            pc=$!
            python3 -I -c 'import socket, sys, time
for _ in range(100):
    try: socket.create_connection(("127.0.0.1", int(sys.argv[1]))).close(); break
    except OSError: time.sleep(0.05)' "$port"
        }
        start_pc
        link=$(run --data pc --pair-device | grep -o 'kapelle://[^ ]*' | head -1)
        run --pair "$link" > /dev/null
        kill $pc; wait $pc 2> /dev/null || true
        # It goes by "PC", with a project of another name, which this one shows.
        python3 -I - "$tmp" "${SHOT_PC_MAY:-{\"steer\": true, \"files\": true, \"projects\": true\}}" "$port" "${SHOT_PC_SHOWN-1}" <<'E'
import json, sqlite3, sys
tmp, may, port = sys.argv[1], json.loads(sys.argv[2].replace("\\}", "}")), sys.argv[3]
theirs = f"{tmp}/config/kapelle/profiles/pc/config.json"
config = json.load(open(theirs))
for device in config["remoteAccess"]["devices"]:
    device["may"] = may
json.dump(config, open(theirs, "w"))
data = sqlite3.connect(f"{tmp}/data/kapelle/profiles/pc/kapelle.sqlite")
data.execute("update projects set body = json_set(body, '$.title', 'gta 6', '$.color', 4)")
data.commit()
project = json.loads(data.execute("select body from projects").fetchone()[0])["id"]
ours = f"{tmp}/config/kapelle/config.json"
config = json.load(open(ours))
host = config["remoteHosts"][0]
host["name"], host["direct"], host["allows"] = "PC", [f"127.0.0.1:{port}"], may
for device in config["remoteAccess"]["devices"]:
    device["name"] = "PC"
json.dump(config, open(ours, "w"))
shown = [{"computer": host["key"], "project": project, "title": "gta 6", "color": 4}]
json.dump({"shown": shown if sys.argv[4] else []}, open(f"{tmp}/config/kapelle/ui.json", "w"))
E
        start_pc
        ;;
    *) echo "SHOT_PC is away, here or paired" >&2; exit 2 ;;
esac
if [ -n "$SHOT_LIGHT" ]; then
    mkdir -p "$tmp/config"
    cp /usr/share/color-schemes/BreezeLight.colors "$tmp/config/kdeglobals"
fi
if [ -n "$SHOT_CONFIG" ]; then
    mkdir -p "$tmp/config/kapelle"
    sed "s|@SSH@|$root/crates/app/tests/fake_ssh.sh|g" "$SHOT_CONFIG" > "$tmp/config/kapelle/config.json"
fi
XDG_RUNTIME_DIR="$tmp/run" WAYLAND_DISPLAY="$socket" "$tmp/kapelle" --claude "$root/crates/core/tests/fake_claude.py" --open-newest $SHOT_ARGS &
app=$!
sleep "${SHOT_DELAY:-3}"
if [ -n "$SHOT_PC_STOP" ]; then
    kill $pc; wait $pc 2> /dev/null || true
    pc=
    sleep 1
fi
if [ -n "$SHOT_POKE" ]; then
    poke=$(realpath "$zax/target/release/examples/poke")
    mkdir -p "$HEADLESS_DIR/data/applications"
    printf '[Desktop Entry]\nType=Application\nName=zax poke\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' "$poke" > "$HEADLESS_DIR/data/applications/zax-poke.desktop"
    headless_env "$poke" $SHOT_POKE
    sleep "${SHOT_AFTER:-2}"
fi
headless_env timeout 20 spectacle -b -n "${SHOT_CAPTURE:--a}" -o "$out" 2> /dev/null
echo "$out"
