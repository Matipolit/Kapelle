#!/usr/bin/env python3
"""A corpus of what a host sends a remote client, built from this computer's Kapelle database,
to measure the kwire codec against (`docs/kwire.md`).

    tools/kwire-corpus.py [<thread to open> [<thread to replay>]] > corpus.jsonl
    KWIRE_CORPUS=corpus.jsonl cargo test -p kapelle-core --lib kwire_measures -- --ignored --nocapture

One message per line, as the host serialises it:
  - connecting: the sidebar;
  - opening a long thread (its last 150 rows);
  - a turn replayed from a thread's last 300 items: each item added, text streamed in pieces of
    40 characters, the item finished, and the sidebar after each step (as context use and
    activity move, which sends it again).
"""
import copy
import json
import os
import sqlite3
import sys

# Threads are named by their titles; by default, the two with the most items.
DB = os.path.expanduser("~/.local/share/kapelle/kapelle.sqlite")
db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)

projects = [json.loads(b) for (b,) in db.execute("select body from projects")]
threads = [json.loads(b) for (b,) in db.execute("select body from threads")]


def view(thread):
    v = dict(thread)
    v.update(state="active", needsUser=False, failed=False, turnRunning=False, jobsRunning=0)
    return v


def sidebar(views):
    # A copy: the turn below changes the views after each sidebar has gone.
    return {"type": "sidebar", "projects": projects, "threads": copy.deepcopy(views), "scratch": projects[0]["id"], "here": projects[0]["machine"]}


def items_of(thread, last):
    rows = [json.loads(b) for (b,) in db.execute("select body from items where thread=? order by position desc limit ?", (thread, last))]
    return rows[::-1]


longest = [id for (id,) in db.execute("select thread from items group by thread order by count(*) desc limit 2")]


def find(argument, longest):
    """The thread titled as that argument says, or without it the one with the id `longest`."""
    given = sys.argv[argument] if len(sys.argv) > argument else None
    found = next((t for t in threads if (t["title"] == given if given else t["id"] == longest)), None)
    return found or sys.exit(f"no thread is titled {given!r}")


out = []
views = [view(t) for t in threads]
out.append(sidebar(views))

opened = find(1, longest[0])
out.append({"type": "threadOpened", "thread": opened["id"], "items": items_of(opened["id"], 400)[-150:], "queue": [], "earlier": True})

# A turn: the last 300 items of a long thread, as they came.
live = find(2, longest[1])
live_view = next(v for v in views if v["id"] == live["id"])
live_view["state"] = "working"
live_view["turnRunning"] = True
now = live_view["lastActivityAt"]
used = (live_view.get("context") or {}).get("used", 50000)
for item in items_of(live["id"], 300):
    body = item["body"]
    kind = body.get("kind")
    if kind in ("assistantMessage", "reasoning"):
        start = copy.deepcopy(item)
        start["body"]["text"] = ""
        start["body"]["streaming"] = True
        out.append({"type": "itemAdded", "item": start})
        text = body.get("text", "")
        for i in range(0, len(text), 40):
            out.append({"type": "textAppended", "thread": item["thread"], "item": item["id"], "delta": text[i:i + 40]})
        done = copy.deepcopy(item)
        done["body"]["streaming"] = False
        out.append({"type": "itemChanged", "item": done})
    elif kind == "toolCall":
        start = copy.deepcopy(item)
        start["body"]["status"] = "running"
        start["body"]["output"] = ""
        out.append({"type": "itemAdded", "item": start})
        out.append({"type": "itemChanged", "item": item})
    else:
        out.append({"type": "itemAdded", "item": item})
    # The step moves the thread: its activity and context use, so the sidebar goes again.
    now += 1500
    used += 700
    live_view["lastActivityAt"] = now
    live_view["context"] = {"used": used, "window": 1000000}
    out.append(sidebar(views))

for event in out:
    sys.stdout.write(json.dumps({"event": event}, separators=(",", ":"), ensure_ascii=False) + "\n")
print(len(out), "messages", file=sys.stderr)
