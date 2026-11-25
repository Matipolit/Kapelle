#!/bin/sh
# What Kapelle costs with a long thread open: memory, CPU and wake-ups, idle
# and while a reply streams in; and how long the thread takes to open.
#
#   tools/perf/measure.sh            # on the desktop: two windows, half a minute each
#   PERF_OFFSCREEN=1 tools/perf/measure.sh
#
# A throwaway profile with a made-up thread of 500 items, and the fake
# `claude`: nothing real runs. Builds and measures the release binary.
# (After qtcord's tools/perf.)
set -e
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
cargo build -q --release -p kapelle
bin=$root/target/release/kapelle
tmp=$(mktemp -d)
trap 'kill $pid 2>/dev/null; rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$tmp}"
export FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/perf_stream.json"
[ -z "$PERF_OFFSCREEN" ] || export QT_QPA_PLATFORM=offscreen
"$bin" --seed-demo 500
seconds=${PERF_SECONDS:-20}

run() { # name, then more arguments for Kapelle
    name=$1; shift
    RUST_LOG=kapelle=debug "$bin" --claude "$root/crates/core/tests/fake_claude.py" --open-newest "$@" 2> "$tmp/$name.log" &
    pid=$!
    sleep "${PERF_SETTLE:-8}"
    printf '%s: ' "$name"
    python3 -I "$root/tools/perf/sample.py" "$pid" "$seconds"
    grep -o 'thread opened: .*' "$tmp/$name.log" | head -1
    kill "$pid"; wait "$pid" 2>/dev/null || true
    pid=
}

# PERF_RUNS: which of the two to measure (default: both).
case " ${PERF_RUNS:-idle streaming} " in *" idle "*) run idle ;; esac
case " ${PERF_RUNS:-idle streaming} " in *" streaming "*) run streaming --send "go on" ;; esac
