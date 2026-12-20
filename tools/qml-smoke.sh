#!/bin/bash
# Starts Kapelle off-screen for a few seconds, on throwaway data and the fake
# claude, and fails if QML complained.
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root" || exit 1
# No label may guess the format of text that came from outside.
"$root/tools/check-qml-text.py" || exit 1
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# A runtime folder of its own: the real one is the running Kapelle's, whose
# sockets a Kapelle with the same data name there would take.
mkdir -m 700 "$tmp/run"
export XDG_RUNTIME_DIR="$tmp/run"
# Built once and copied: target/debug/kapelle is whichever worktree built last.
cargo build -q -p kapelle || exit 1
kapelle="$tmp/kapelle"
cp "$root/target/debug/kapelle" "$kapelle"
out=""

# `shoot <seconds> [VAR=value…] -- [arguments]`: Kapelle off-screen on the
# throwaway data (the variables may name other), with the fake claude, for at
# most that long; what it printed is kept.
shoot() {
    local seconds=$1 vars=()
    shift
    while [ "$1" != -- ]; do vars+=("$1"); shift; done
    shift
    out+=$'\n'$(env XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" QT_QPA_PLATFORM=offscreen \
        FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json" "${vars[@]}" \
        timeout "$seconds" "$kapelle" --qt --claude "$root/crates/core/tests/fake_claude.py" "$@" 2>&1)
}

shoot 6 -- "$@"
if [ -z "$*" ]; then
    # And with a thread open, so that every kind of row is made.
    XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" "$kapelle" --seed-demo 40
    shoot 20 -- --shot "$tmp/shot.png" --shot-delay 2500
    shoot 20 -- --settings --shot "$tmp/shot.png" --shot-delay 2000
    # And the other machines, on a config with one that ssh never reaches.
    mkdir -p "$tmp/machines/kapelle"
    echo '{"sshCommand": "false", "machines": [{"name": "PC", "ssh": "pc"}]}' > "$tmp/machines/kapelle/config.json"
    shoot 20 XDG_CONFIG_HOME="$tmp/machines" -- --machines --shot "$tmp/shot.png" --shot-delay 2000
    # And adding a project on a machine, from the folders it lists: the
    # "PC" is this computer through the fake ssh, with its own data and a
    # made-up home.
    mkdir -p "$tmp/pc/kapelle" "$tmp/home/code/kapelle" "$tmp/home/notes" "$tmp/home/a b" "$tmp/home/.hidden"
    printf '{"sshCommand": "%s", "machines": [{"name": "PC", "ssh": "pc", "profile": "pc"}]}\n' "$root/crates/app/tests/fake_ssh.sh" > "$tmp/pc/kapelle/config.json"
    pc=(HOME="$tmp/home" KAPELLE_BIN="$kapelle" KAPELLE_REMOTE_START=direct KAPELLE_REMOTE_IDLE_SECS=1)
    shoot 20 "${pc[@]}" XDG_CONFIG_HOME="$tmp/pc" -- --add-on PC --shot "$tmp/shot.png" --shot-delay 3000
    # And a project on a PC that ssh never reaches, with jobs running
    # there: its marks in the sidebar, the thread's header, and the reader
    # on a file there (not to be opened in another app here).
    # (It takes only new data, not the default: these folders are new.)
    XDG_DATA_HOME="$tmp/away-data" XDG_CONFIG_HOME="$tmp/away" "$kapelle" --data seeded --seed-pc false || exit 1
    away=(XDG_DATA_HOME="$tmp/away-data" XDG_CONFIG_HOME="$tmp/away")
    shoot 20 "${away[@]}" -- --data seeded --open-newest --shot "$tmp/shot.png" --shot-delay 3000
    shoot 20 "${away[@]}" -- --data seeded --open-file notes.md --shot "$tmp/shot.png" --shot-delay 3000
    # And that PC reached through the fake ssh: its Kapelle there, on data of
    # its own, answers as another computer than the made-up one, so it is
    # refused, and the Machines page offers to use the computer that answers.
    XDG_DATA_HOME="$tmp/other-data" XDG_CONFIG_HOME="$tmp/other" "$kapelle" --data seeded --seed-pc "$root/crates/app/tests/fake_ssh.sh" || exit 1
    shoot 20 "${pc[@]}" XDG_DATA_HOME="$tmp/other-data" XDG_CONFIG_HOME="$tmp/other" -- --data seeded --machines --shot "$tmp/shot.png" --shot-delay 3000
    # And the import from T3 Code, on a made-up T3 home and on none.
    "$kapelle" --seed-t3 "$tmp/t3"
    for home in "$tmp/t3" "$tmp/no-t3"; do
        shoot 20 T3CODE_HOME="$home" -- --import-t3 --shot "$tmp/shot.png" --shot-delay 2000
    done
    # And the reader, on a Markdown file, a source file and one that isn't there.
    for file in README.md crates/core/src/model.rs:30 docs/nowhere.md; do
        shoot 20 -- --open-file "$file" --shot "$tmp/shot.png" --shot-delay 2000
    done
fi
# Anything QML says about one of our files is a complaint. (Kirigami and the
# Breeze style print warnings about files of their own; those aren't ours to fix.)
echo "$out" | grep -E 'qrc:/kapelle/|QQmlApplicationEngine failed' && exit 1
exit 0
