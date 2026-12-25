#!/usr/bin/env python3
"""A corpus of what a `work` connection carries (a project's files and commands on another
computer), built from this computer's Kapelle database, to measure codecs for it against
(`docs/kwire.md`, "The work connection").

    tools/work-corpus.py [<calls> [<threads>]] > corpus.jsonl
    WORK_CORPUS=corpus.jsonl cargo test -p kapelle-core --lib work_measures -- --ignored --nocapture

One tool call per line, as an agent made it: the last <calls> (1500) of each of the <threads> (4)
that made the most, one thread after another. The database is only read. The corpus holds what was
in those chats: it isn't for keeping or giving away.
"""
import json
import os
import sqlite3
import sys

calls, threads = (int(sys.argv[n]) if len(sys.argv) > n else default for n, default in ((1, 1500), (2, 4)))
DB = os.path.expanduser("~/.local/share/kapelle/kapelle.sqlite")
db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
NAMES = {"command": "Bash", "fileRead": "Read", "fileChange": "Edit", "search": "Grep"}
kinds = ",".join(f"'{kind}'" for kind in NAMES)
which = f"json_extract(body, '$.body.kind') = 'toolCall' and json_extract(body, '$.body.tool') in ({kinds})"
most = [row[0] for row in db.execute(f"select thread from items where {which} group by thread order by count(*) desc limit ?", (threads,))]
for thread in most:
    rows = db.execute(f"select body from items where thread = ? and {which} order by position desc limit ?", (thread, calls)).fetchall()
    for (body,) in reversed(rows):
        item = json.loads(body)
        call = item["body"]
        print(json.dumps({
            "session": thread, "dir": "/home/me/project", "name": NAMES[call["tool"]], "title": call["title"], "at": item["createdAt"],
            "input": call["input"], "output": call["output"], "failed": call["status"] == "failed",
        }))
