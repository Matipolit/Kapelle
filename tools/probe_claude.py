#!/usr/bin/env python3
"""Tries, against the installed `claude`, the behaviours Kapelle relies on.

Each probe sends a tiny prompt on Haiku in a temporary folder, with none of
the user's settings, hooks or MCP servers. Prints one summary block per
probe; with --raw DIR, also saves each probe's full output there (it holds
the account's e-mail: never commit it).

    tools/probe_claude.py [--raw DIR] [probe ...]
"""
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import time
import uuid

BASE = ["claude", "-p", "--model", "haiku", "--strict-mcp-config", "--setting-sources", ""]
STREAM = ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
          "--include-partial-messages", "--permission-prompt-tool", "stdio"]
RAW_DIR = None


class Session:
    def __init__(self, name, extra, cwd):
        self.name = name
        self.proc = subprocess.Popen(BASE + STREAM + extra, cwd=cwd, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)
        self.events = queue.Queue()
        self.raw = open(os.path.join(RAW_DIR, name + ".ndjson"), "w") if RAW_DIR else None
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            if self.raw:
                self.raw.write(line)
                self.raw.flush()
            try:
                self.events.put(json.loads(line))
            except ValueError:
                self.events.put({"type": "not_json", "line": line[:200]})
        self.events.put({"type": "eof"})

    def send(self, obj):
        self.proc.stdin.write(json.dumps(obj) + "\n")
        self.proc.stdin.flush()

    def user(self, text):
        self.send({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})

    def control(self, subtype, **fields):
        request_id = str(uuid.uuid4())
        self.send({"type": "control_request", "request_id": request_id, "request": {"subtype": subtype, **fields}})
        return request_id

    def reply(self, request_id, response):
        self.send({"type": "control_response",
                   "response": {"subtype": "success", "request_id": request_id, "response": response}})

    def until(self, wanted, timeout=90):
        """Events up to and including the first one `wanted` accepts."""
        seen, deadline = [], time.time() + timeout
        while True:
            try:
                event = self.events.get(timeout=max(0.1, deadline - time.time()))
            except queue.Empty:
                return seen, None
            seen.append(event)
            if event.get("type") == "eof" or wanted(event):
                return seen, event
            if time.time() > deadline:
                return seen, None

    def close(self, timeout=20):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            code = self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            code = "killed after %ds" % timeout
        return code, self.proc.stderr.read()[:400]


def is_type(kind, subtype=None):
    def check(event):
        if event.get("type") != kind:
            return False
        return subtype is None or event.get("subtype") == subtype or (event.get("request") or {}).get("subtype") == subtype
    return check


def result_line(event):
    if not event or event.get("type") != "result":
        return "no result: %s" % json.dumps(event)[:200]
    return "result subtype=%s is_error=%s text=%r cost=$%s session=%s" % (
        event.get("subtype"), event.get("is_error"), (event.get("result") or "")[:80],
        event.get("total_cost_usd"), event.get("session_id"))


def tool_results(events):
    out = []
    for event in events:
        if event.get("type") == "user":
            for block in event["message"].get("content") or []:
                if isinstance(block, dict) and block.get("type") == "tool_result":
                    out.append(json.dumps(block.get("content"))[:240] + (" is_error" if block.get("is_error") else ""))
    return out


def probe_turns(cwd):
    """Several turns on one process, --session-id, --effort; then --resume."""
    session_id = str(uuid.uuid4())
    s = Session("turns", ["--permission-mode", "bypassPermissions", "--effort", "low", "--session-id", session_id], cwd)
    s.control("initialize")
    s.user("Reply with exactly: one")
    seen, first = s.until(is_type("result"))
    init = next((e for e in seen if e.get("type") == "system" and e.get("subtype") == "init"), {})
    print("  --session-id honoured:", init.get("session_id") == session_id)
    print("  turn 1:", result_line(first))
    s.user("Reply with exactly: two")
    seen, second = s.until(is_type("result"))
    print("  turn 2 (same process):", result_line(second))
    print("  second system/init on turn 2:", any(e.get("type") == "system" and e.get("subtype") == "init" for e in seen))
    print("  exit after stdin closed:", s.close())

    r = Session("resume", ["--permission-mode", "bypassPermissions", "--resume", session_id], cwd)
    r.control("initialize")
    r.user("Which two words did you reply with so far? Answer with just the two words.")
    seen, result = r.until(is_type("result"))
    init = next((e for e in seen if e.get("type") == "system" and e.get("subtype") == "init"), {})
    print("  --resume keeps the session id:", init.get("session_id") == session_id, init.get("session_id"))
    print("  resumed turn:", result_line(result))
    print("  exit:", r.close())


def probe_missing(cwd):
    """--resume with a session that doesn't exist."""
    s = Session("missing", ["--permission-mode", "bypassPermissions", "--resume", str(uuid.uuid4())], cwd)
    s.control("initialize")
    s.user("Reply with exactly: hello")
    seen, last = s.until(is_type("result"), timeout=40)
    for event in seen:
        if event.get("type") not in ("stream_event", "control_response"):
            print("  event:", json.dumps(event)[:300])
    print("  exit:", s.close())


def probe_interrupt(cwd):
    """The interrupt control request during a tool call, then another turn."""
    s = Session("interrupt", ["--permission-mode", "bypassPermissions"], cwd)
    s.control("initialize")
    s.user("Run the Bash command `sleep 60` and then say done.")
    seen, tool = s.until(lambda e: e.get("type") == "assistant" and any(
        b.get("type") == "tool_use" for b in e["message"].get("content") or []), timeout=60)
    print("  tool call seen:", tool is not None and tool.get("type") == "assistant")
    time.sleep(1.5)
    started = time.time()
    request_id = s.control("interrupt")
    seen, result = s.until(is_type("result"), timeout=30)
    print("  after interrupt, %.1fs:" % (time.time() - started), result_line(result))
    for event in seen:
        if event.get("type") == "control_response":
            mine = (event.get("response") or {}).get("request_id") == request_id
            print("  control_response (ours: %s):" % mine, json.dumps(event)[:300])
        elif event.get("type") not in ("stream_event", "result"):
            print("  event:", json.dumps(event)[:260])
    s.user("Reply with exactly: still here")
    seen, result = s.until(is_type("result"), timeout=60)
    print("  next turn on the same process:", result_line(result))
    print("  exit:", s.close())


def probe_question(cwd):
    """AskUserQuestion: a multi-select answer and a free-text answer."""
    for name, prompt, answer in [
        ("question-multi", "Call the AskUserQuestion tool once with one multiSelect question: which of tea, coffee "
         "and water I drink (three options). Then reply with exactly what I chose.", ["Tea", "Water"]),
        ("question-free", "Call the AskUserQuestion tool once with one single-select question: tea or coffee. "
         "Then reply with exactly what I answered.", "Neither, I drink mate"),
    ]:
        s = Session(name, ["--permission-mode", "bypassPermissions"], cwd)
        s.control("initialize")
        s.user(prompt)
        seen, request = s.until(is_type("control_request", "can_use_tool"), timeout=60)
        if not request or request.get("type") != "control_request":
            print("  %s: no can_use_tool request" % name)
            s.close()
            continue
        tool_input = request["request"]["input"]
        question = tool_input["questions"][0]
        print("  %s request: multiSelect=%s options=%s" % (
            name, question.get("multiSelect"), [o["label"] for o in question.get("options", [])]))
        value = ", ".join(answer) if isinstance(answer, list) else answer
        s.reply(request["request_id"], {"behavior": "allow",
                                        "updatedInput": {**tool_input, "answers": {question["question"]: value}}})
        seen, result = s.until(is_type("result"), timeout=60)
        print("  %s answered %r -> tool result:" % (name, value), tool_results(seen))
        print("  %s:" % name, result_line(result))
        s.close()


def probe_permission(cwd):
    """A permission prompt for an ordinary tool: allowed, then denied."""
    for name, behaviour in [("permission-allow", "allow"), ("permission-deny", "deny")]:
        s = Session(name, ["--permission-mode", "manual"], cwd)
        s.control("initialize")
        s.user("Run the Bash command `echo kapelle-probe > probe.txt` and then say done.")
        seen, request = s.until(is_type("control_request", "can_use_tool"), timeout=60)
        if not request or request.get("type") != "control_request":
            print("  %s: no can_use_tool request;" % name, result_line(request))
            s.close()
            continue
        print("  %s request:" % name, json.dumps(request["request"])[:600])
        if behaviour == "allow":
            s.reply(request["request_id"], {"behavior": "allow", "updatedInput": request["request"]["input"]})
        else:
            s.reply(request["request_id"], {"behavior": "deny", "message": "The user said no."})
        seen, result = s.until(is_type("result"), timeout=60)
        more = [e for e in seen if e.get("type") == "control_request"]
        print("  %s -> tool result:" % name, tool_results(seen), "| further requests:", len(more))
        print("  %s:" % name, result_line(result))
        print("  file written:", os.path.exists(os.path.join(cwd, "probe.txt")))
        s.close()


def probe_initialize(cwd):
    """An initialize-only run: models without a prompt, then stdin closed."""
    s = Session("initialize", ["--permission-mode", "bypassPermissions"], cwd)
    started = time.time()
    s.control("initialize")
    seen, response = s.until(is_type("control_response"), timeout=40)
    body = ((response or {}).get("response") or {}).get("response") or {}
    print("  models after %.1fs:" % (time.time() - started), [m.get("value") for m in body.get("models", [])])
    print("  account keys:", sorted((body.get("account") or {}).keys()))
    code, err = s.close()
    leftover = []
    while not s.events.empty():
        leftover.append(s.events.get().get("type"))
    print("  exit:", code, "| events after the response:", leftover)


def probe_title(cwd):
    """The one-off run Kapelle uses for a thread title."""
    started = time.time()
    done = subprocess.run(
        BASE + ["--output-format", "json", "--tools", "", "--no-session-persistence", "--system-prompt",
                "Write a title of at most six words for the conversation that starts with the user's message. "
                "Reply with the title only: no quotes, no full stop."],
        cwd=cwd, input="the member list jumps when I scroll up in a big server, can you find out why",
        capture_output=True, text=True, timeout=90)
    print("  exit %s after %.1fs; stderr: %r" % (done.returncode, time.time() - started, done.stderr[:200]))
    try:
        out = json.loads(done.stdout)
        print("  title: %r cost=$%s usage=%s" % (out.get("result"), out.get("total_cost_usd"),
                                                  json.dumps(out.get("usage"))[:260]))
    except ValueError:
        print("  not JSON:", done.stdout[:300])


def summarise(seen):
    kinds = []
    for event in seen:
        kind = event.get("type")
        if kind == "stream_event":
            inner = event["event"]
            if inner.get("type") == "content_block_start":
                kinds.append("start:%s#%s" % (inner["content_block"].get("type"), inner.get("index")))
            continue
        if kind == "assistant":
            blocks = ["%s%s" % (b.get("type"), ":" + b["name"] if b.get("type") == "tool_use" else "")
                      for b in event["message"].get("content") or []]
            kinds.append("assistant%s%s" % (blocks, " parent" if event.get("parent_tool_use_id") else ""))
        elif kind == "user":
            kinds.append("user:results=%d%s" % (len(tool_results([event])), " parent" if event.get("parent_tool_use_id") else ""))
        elif kind in ("system", "control_request"):
            kinds.append("%s/%s" % (kind, event.get("subtype") or event["request"].get("subtype")))
    return kinds


def probe_tools(cwd):
    """File and search tools, for how their inputs and results look."""
    s = Session("tools", ["--permission-mode", "bypassPermissions"], cwd)
    s.control("initialize")
    s.user("Do exactly this, one tool call at a time: Write a.txt with the three lines alpha, beta, gamma. "
           "Read a.txt. Edit a.txt to change beta to BETA. Grep for 'BETA' in a.txt. "
           "Run the Bash command `false`. Then say done.")
    seen, result = s.until(is_type("result"), timeout=120)
    print("  order:", summarise(seen))
    print("  results:", tool_results(seen))
    print("  ", result_line(result))
    s.close()


def probe_subagent(cwd):
    """A subagent: which messages carry parent_tool_use_id."""
    s = Session("subagent", ["--permission-mode", "bypassPermissions"], cwd)
    s.control("initialize")
    s.user("Use the Task tool once (general-purpose agent) and have that agent run the Bash command "
           "`echo from-subagent` and report its output. Then tell me the output.")
    seen, result = s.until(is_type("result"), timeout=180)
    print("  order:", summarise(seen))
    print("  ", result_line(result))
    s.close()


def probe_thinking(cwd):
    """Reasoning: whether thinking blocks are streamed."""
    s = Session("thinking", ["--permission-mode", "bypassPermissions", "--effort", "high"], cwd)
    s.control("initialize")
    s.user("Think it through first: a bat and a ball cost 1.10 together, the bat costs 1.00 more than the ball. "
           "What does the ball cost? Answer with the number only.")
    seen, result = s.until(is_type("result"), timeout=120)
    print("  order:", summarise(seen))
    deltas = sorted({e["event"]["delta"].get("type") for e in seen
                     if e.get("type") == "stream_event" and e["event"].get("type") == "content_block_delta"})
    print("  delta types:", deltas)
    print("  ", result_line(result))
    s.close()


PROBES = {"turns": probe_turns, "missing": probe_missing, "interrupt": probe_interrupt, "question": probe_question,
          "permission": probe_permission, "initialize": probe_initialize, "title": probe_title,
          "tools": probe_tools, "subagent": probe_subagent, "thinking": probe_thinking}


def main():
    global RAW_DIR
    args = sys.argv[1:]
    if args[:1] == ["--raw"]:
        RAW_DIR = args[1]
        os.makedirs(RAW_DIR, exist_ok=True)
        args = args[2:]
    version = subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip()
    print("claude", version)
    for name in args or list(PROBES):
        with tempfile.TemporaryDirectory(prefix="kapelle-probe-") as cwd:
            print("\n== %s: %s" % (name, PROBES[name].__doc__.strip()))
            try:
                PROBES[name](cwd)
            except Exception as err:  # a probe that breaks is a finding too
                print("  PROBE FAILED: %r" % err)


if __name__ == "__main__":
    main()
