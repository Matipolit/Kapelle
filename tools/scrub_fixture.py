#!/usr/bin/env python3
"""Makes a raw `tools/probe_claude.py --raw` recording safe to commit.

    tools/scrub_fixture.py RAW.ndjson > crates/core/tests/fixtures/claude/NAME.ndjson

The `initialize` reply's account becomes a made-up one and its long command
list is cut to three entries; rate-limit figures are dropped. Everything
else is kept as Claude Code sent it. Look the result over before committing.
"""
import json
import sys

ACCOUNT = {"email": "user@example.com", "organization": "Example", "subscriptionType": "max",
           "apiProvider": "firstParty"}

for line in open(sys.argv[1]):
    try:
        event = json.loads(line)
    except ValueError:
        sys.stdout.write(line)
        continue
    if event.get("type") == "control_response":
        body = (event.get("response") or {}).get("response") or {}
        if "account" in body:
            body["account"] = ACCOUNT
            body["commands"] = body.get("commands", [])[:3]
            body.pop("pid", None)
            body.pop("user_output_styles_dir", None)
    if event.get("type") == "rate_limit_event":
        event["rate_limit_info"] = {"status": "allowed"}
    if event.get("type") == "system" and event.get("subtype") == "init":
        event["memory_paths"] = {}
        event.pop("messaging_socket_path", None)
    print(json.dumps(event, separators=(",", ":")))
