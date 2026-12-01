#!/bin/sh
# How long a key pressed in the composer takes to reach the screen, with its
# Markdown styled and without: from an empty draft and a 200 KB one while
# idle, and from an empty one while a reply streams in. Kapelle types the
# keys itself (KAPELLE_TYPING_PROBE, in crates/app/src/composer_style.cpp).
#
#   tools/perf/typing.sh            # on the desktop
#   PERF_OFFSCREEN=1 tools/perf/typing.sh
#
# Throwaway data with made-up threads and the fake `claude`: nothing real
# runs. Builds and measures the release binary.
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
cargo build -q --release -p kapelle
bin=$root/target/release/kapelle
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$tmp}"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/perf_stream.json"
[ -z "$PERF_OFFSCREEN" ] || export QT_QPA_PLATFORM=offscreen
"$bin" --seed-demo 40

run() { # kilobytes of draft, then more arguments for Kapelle
    kilobytes=$1; shift
    for plain in 0 1; do
        KAPELLE_TYPING_PROBE=$kilobytes KAPELLE_TYPING_PROBE_PLAIN=$plain timeout 60 \
            "$bin" --claude "$root/crates/core/tests/fake_claude.py" --open-newest "$@" 2>&1 |
            grep '^typing probe' | sed "s/^/${label}: /" || echo "$label: no result"
    done
}

label=idle run 0
label=idle run 200
label=streaming run 0 --send "go on"
