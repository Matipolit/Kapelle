#!/bin/sh
# Run by hand after Claude Code updates: is what Kapelle relies on still there?
#
# 1. Every flag Kapelle passes is still in `claude --help`.
# 2. A run that is only sent `initialize` still lists models (no prompt is
#    sent, so nothing is billed).
#
# For the rest (a real turn, a few cents on Haiku):
#   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live:: -- --ignored
# and tools/probe_claude.py for the behaviours behind the recorded fixtures.
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(claude --version 2>/dev/null) || { echo "claude isn't on PATH" >&2; exit 1; }
echo "Claude Code: $version (Kapelle was built against 2.1.332)"
help=$(claude --help 2>&1)
status=0
for flag in --input-format --output-format --include-partial-messages --permission-mode --model --effort \
            --session-id --resume --no-session-persistence --strict-mcp-config --setting-sources \
            --system-prompt --append-system-prompt --tools --verbose --fork-session --mcp-config \
            --permission-prompt-tool --settings; do
    case "$help" in
        *"$flag"*) ;;
        *) echo "missing from claude --help: $flag" >&2; status=1 ;;
    esac
done
models=$(python3 -I "$root/tools/probe_claude.py" initialize 2>&1 | grep 'models after')
case "$models" in
    *"['"*) echo "initialize:$models" ;;
    *) echo "an initialize-only run listed no models: $models" >&2; status=1 ;;
esac
[ $status = 0 ] && echo "ok"
exit $status
