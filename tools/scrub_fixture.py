#!/usr/bin/env python3
"""Makes a raw `tools/probe_claude.py --raw` recording safe to commit.

    tools/scrub_fixture.py RAW.ndjson > crates/core/tests/fixtures/claude/NAME.ndjson

The `initialize` reply's account becomes a made-up one and its long command
list is cut to three entries; rate-limit figures are dropped. Everything
else is kept as Claude Code sent it. Look the result over before committing.

A `tools/probe_codex.py --out` recording goes through it too: Codex's
`account/read` reply gets the same made-up e-mail and its ids are blanked.
In both, the user's home folder becomes /home/user wherever it appears.
"""
import json
import os
import sys

HOME = os.path.expanduser("~").rstrip("/")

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
    # Codex's app-server (tools/probe_codex.py): its `account/read` reply.
    result = event.get("result") if isinstance(event.get("result"), dict) else {}
    if isinstance(result.get("account"), dict):
        if "email" in result["account"]:
            result["account"]["email"] = ACCOUNT["email"]
        if "userId" in result:
            result["userId"] = "user-example"
        if isinstance(result.get("workspaceRouting"), dict):
            result["workspaceRouting"]["chatgptAccountId"] = "00000000-0000-4000-8000-000000000000"
    # The user's home, wherever a path holds it.
    line = json.dumps(event, separators=(",", ":"))
    print(line.replace(HOME, "/home/user") if HOME else line)
