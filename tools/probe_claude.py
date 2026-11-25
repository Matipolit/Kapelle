#!/usr/bin/env python3
"""Tries, against the installed `claude`, the behaviours Kapelle relies on.

Each probe sends a tiny prompt on Haiku in a temporary folder, with none of
the user's settings, hooks or MCP servers. Prints one summary block per
probe; with --raw DIR, also saves each probe's full output there (it holds
the account's e-mail: never commit it).

    tools/probe_claude.py [--raw DIR] [probe ...]

`tools` (not run by default) records Read, Edit, Write and Bash calls as
<group>.json in DIR (or a new temporary folder): the source of
crates/core/tests/corpus/claude-<version>/. `tools:read,bash` runs only
those groups, `tools:edit@acceptEdits` in another permission mode than
bypassPermissions. All four groups cost about six cents on Haiku.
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
        self.session_id = None
        self.raw = open(os.path.join(RAW_DIR, name + ".ndjson"), "w") if RAW_DIR else None
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            if self.raw:
                self.raw.write(line)
                self.raw.flush()
            try:
                event = json.loads(line)
                self.session_id = self.session_id or event.get("session_id")
                self.events.put(event)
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


def probe_tool_shapes(cwd):
    """File and search tools, for how their inputs and results look."""
    s = Session("tool-shapes", ["--permission-mode", "bypassPermissions"], cwd)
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


# The `tools` probe: Claude Code's own Read, Edit, Write and Bash, one exact call per turn, recorded as the
# corpus in crates/core/tests/corpus/claude-<version>/ (its README describes the format).

PC_TOOLS = ("Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,"  # PC sessions' --tools
            "ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger")


class Generated(bytes):
    """A file too big for the corpus: the corpus says how to make it instead."""
    def __new__(cls, data, how):
        made = super().__new__(cls, data)
        made.how = how
        return made


def lines(count, prefix="line ", width=0, suffix=""):
    """`count` lines `{prefix}{n, zero-padded to width}{suffix}\n`, n from 1; big ones are stored as a recipe."""
    text = "".join("%s%0*d%s\n" % (prefix, width, n, suffix) for n in range(1, count + 1))
    if len(text) < 4096:
        return text
    return Generated(text.encode(), {"lines": count, "prefix": prefix, "width": width, "suffix": suffix})


def png(width=2, height=2, rgb=(255, 0, 0), zlib_level=9):
    """A PNG of one colour, 8-bit RGB; zlib level 0 stores the pixels, for a big file."""
    import struct
    import zlib

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    pixels = b"".join(b"\0" + bytes(rgb) * width for _ in range(height))
    data = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(pixels, zlib_level)) + chunk(b"IEND", b""))
    if len(data) < 4096:
        return data
    return Generated(data, {"png": [width, height], "rgb": list(rgb), "zlib_level": zlib_level})


def R(path, **more):
    return ("Read", {"file_path": path, **more})


def E(path, old, new, **more):
    return ("Edit", {"file_path": path, "old_string": old, "new_string": new, **more})


def W(path, content):
    return ("Write", {"file_path": path, "content": content})


def B(command, **more):
    return ("Bash", {"command": command, **more})


def DISK(**files):
    """Between two calls, the probe writes these files (a later mtime than the read's)."""
    return ("disk", {"files": files})


def TOUCH(*paths):
    """Between two calls, the probe moves these files' mtime forward without changing them."""
    return ("disk", {"touch": list(paths)})


TOOL_CASES = {
    "read": [
        ("read-small", {"small.txt": "alpha\nbeta\ngamma\n"}, [R("$DIR/small.txt")]),
        ("read-offset-limit", {"ten.txt": lines(10)}, [R("$DIR/ten.txt", offset=3, limit=4)]),
        ("read-offset-past-end", {"three.txt": lines(3)}, [R("$DIR/three.txt", offset=10)]),
        ("read-over-line-limit", {"long.txt": lines(2500)}, [R("$DIR/long.txt")]),
        ("read-long-line", {"wide-line.txt": "short\n" + "0123456789" * 300 + "\nend\n"}, [R("$DIR/wide-line.txt")]),
        ("read-very-long-line", {"very-wide-line.txt": "x\n" + "0123456789" * 3000 + "\n"},
         [R("$DIR/very-wide-line.txt")]),
        ("read-empty", {"empty.txt": ""}, [R("$DIR/empty.txt")]),
        ("read-missing", {}, [R("$DIR/nothing-here.txt")]),
        ("read-directory", {"folder/inner.txt": "inside\n"}, [R("$DIR/folder")]),
        ("read-png", {"dot.png": png()}, [R("$DIR/dot.png")]),
        ("read-big-png", {"big.png": png(1200, 1100, (0, 0, 0), 0)}, [R("$DIR/big.png")]),
        ("read-crlf", {"crlf.txt": "one\r\ntwo\r\n"}, [R("$DIR/crlf.txt")]),
        ("read-tab", {"tab.txt": "a\tb\n\tindented\n"}, [R("$DIR/tab.txt")]),
        ("read-no-final-newline", {"no-newline.txt": "x\ny"}, [R("$DIR/no-newline.txt")]),
        ("read-utf8", {"utf8.txt": "zażółć gęślą jaźń\n"}, [R("$DIR/utf8.txt")]),
        ("read-binary", {"data.bin": bytes(range(256))}, [R("$DIR/data.bin")]),
        ("read-relative-path", {"relative.txt": "by a relative path\n"}, [R("relative.txt")]),
        ("read-twice", {"twice.txt": "same\n"}, [R("$DIR/twice.txt"), R("$DIR/twice.txt")]),
        ("read-again-after-change", {"reread.txt": "first\n"},
         [R("$DIR/reread.txt"), DISK(**{"reread.txt": "second\n"}), R("$DIR/reread.txt")]),
        ("read-size-limit", {"big.txt": lines(30000, "", 9)},
         [R("$DIR/big.txt"), R("$DIR/big.txt", offset=1, limit=3)]),
        ("read-token-limit", {"wide.txt": lines(2000, "", 4, " " + "abcdefghij" * 7)},
         [R("$DIR/wide.txt"), R("$DIR/wide.txt", allow_large=True)]),
    ],
    "edit": [
        ("edit-success", {"ok.txt": "alpha\nbeta\ngamma\n"},
         [R("$DIR/ok.txt"), E("$DIR/ok.txt", "beta", "BETA"), E("$DIR/ok.txt", "gamma", "GAMMA")]),
        ("edit-not-found", {"nf.txt": "alpha\n"}, [R("$DIR/nf.txt"), E("$DIR/nf.txt", "delta", "DELTA")]),
        ("edit-found-twice", {"dup.txt": "x = 1\nx = 1\n"}, [R("$DIR/dup.txt"), E("$DIR/dup.txt", "x = 1", "x = 2")]),
        ("edit-replace-all", {"many.txt": "a b a c a\n"},
         [R("$DIR/many.txt"), E("$DIR/many.txt", "a", "z", replace_all=True)]),
        ("edit-not-read", {"unread.txt": "alpha\n"}, [E("$DIR/unread.txt", "alpha", "ALPHA")]),
        ("edit-changed-on-disk", {"moving.txt": "one\n"},
         [R("$DIR/moving.txt"), DISK(**{"moving.txt": "one\ntwo\n"}), E("$DIR/moving.txt", "one", "ONE")]),
        ("edit-touched-only", {"touched.txt": "one\n"},
         [R("$DIR/touched.txt"), TOUCH("touched.txt"), E("$DIR/touched.txt", "one", "ONE")]),
        ("edit-same-strings", {"same.txt": "alpha\n"}, [R("$DIR/same.txt"), E("$DIR/same.txt", "alpha", "alpha")]),
        ("edit-create-with-empty-old", {}, [E("$DIR/created.txt", "", "made by Edit\n")]),
        ("edit-empty-old-on-existing", {"full.txt": "alpha\n"}, [R("$DIR/full.txt"), E("$DIR/full.txt", "", "x")]),
        ("edit-empty-old-on-empty-file", {"blank.txt": ""}, [R("$DIR/blank.txt"), E("$DIR/blank.txt", "", "now full\n")]),
        ("edit-missing-file", {}, [E("$DIR/absent.txt", "a", "b")]),
        ("edit-relative-path", {"rel-edit.txt": "alpha\n"},
         [R("$DIR/rel-edit.txt"), E("rel-edit.txt", "alpha", "ALPHA")]),
        ("edit-crlf", {"crlf-edit.txt": "one\r\ntwo\r\nthree\r\n"},
         [R("$DIR/crlf-edit.txt"), E("$DIR/crlf-edit.txt", "one\ntwo", "one\nTWO")]),
    ],
    "write": [
        ("write-new-file", {}, [W("$DIR/new.txt", "hello\n")]),
        ("write-overwrite-after-read", {"known.txt": "old\n"}, [R("$DIR/known.txt"), W("$DIR/known.txt", "new\n")]),
        ("write-overwrite-without-read", {"unknown.txt": "old\n"}, [W("$DIR/unknown.txt", "new\n")]),
        ("write-parent-missing", {}, [W("$DIR/deep/er/file.txt", "deep\n")]),
        ("write-changed-on-disk", {"moved.txt": "old\n"},
         [R("$DIR/moved.txt"), DISK(**{"moved.txt": "changed\n"}), W("$DIR/moved.txt", "new\n")]),
        ("write-then-edit", {}, [W("$DIR/fresh.txt", "alpha\n"), E("$DIR/fresh.txt", "alpha", "ALPHA")]),
        ("write-crlf-file", {"crlf-write.txt": "one\r\ntwo\r\n"},
         [R("$DIR/crlf-write.txt"), W("$DIR/crlf-write.txt", "uno\ndos\n")]),
        ("write-relative-path", {}, [W("rel-new.txt", "relative\n")]),
    ],
    "bash": [
        ("bash-echo", {}, [B("echo hi")]),
        ("bash-stderr-only", {}, [B("echo oops >&2")]),
        ("bash-stdout-and-stderr", {}, [B("echo out; echo err >&2; echo out2")]),
        ("bash-exit-code", {}, [B("echo partial; exit 3")]),
        ("bash-false", {}, [B("false")]),
        ("bash-no-output", {}, [B("true")]),
        ("bash-blank-lines", {}, [B("printf '\\n\\nb\\n\\n\\n'")]),
        ("bash-40000-chars-in-lines", {}, [B("seq -f 'line %04g abcdefghijklmnopqrstuvwxyz012' 1 1000")]),
        ("bash-40000-chars-one-line", {}, [B("python3 -c \"print(''.join('%09d|' % i for i in range(0, 40000, 10)))\"")]),
        ("bash-29800-chars", {}, [B("seq -f 'line %04g abcdefghijklmnopqrstuvwxyz012' 1 745")]),
        ("bash-30400-chars", {}, [B("seq -f 'line %04g abcdefghijklmnopqrstuvwxyz012' 1 760")]),
        ("bash-preview-mid-line", {}, [B("seq -f 'row %05g abcdefghijklmnopqrstu' 1 1100")]),
        ("bash-sleep-timeout", {}, [B("sleep 5", timeout=1000)]),
        ("bash-sleep-inside-timeout", {}, [B("echo before; sleep 5; echo after", timeout=1000)]),
        ("bash-slow-timeout", {}, [B("echo before; python3 -c 'import time; time.sleep(5)'; echo after", timeout=1000)]),
        ("bash-timeout-too-large", {}, [B("echo x", timeout=700000)]),
        ("bash-background", {}, [B("sleep 2; echo bg-done", run_in_background=True)]),
        ("bash-cd-then-pwd", {"sub/.keep": ""}, [B("cd sub"), B("pwd")]),
        ("bash-cd-outside", {}, [B("cd /"), B("pwd")]),
    ],
}


def snapshot(root):
    files = {}
    for folder, _, names in os.walk(root):
        for name in names:
            path = os.path.join(folder, name)
            with open(path, "rb") as f:
                files[os.path.relpath(path, root)] = f.read()
    return files


def file_value(data):
    """A file's content as the corpus holds it: text, {"base64": ...} for other bytes, {"generated": ...}."""
    import base64
    if isinstance(data, Generated):
        return {"generated": data.how}
    if isinstance(data, str):
        return data
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return {"base64": base64.b64encode(data).decode()}


def write_files(root, files):
    for rel, content in files.items():
        path = os.path.join(root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(content.encode() if isinstance(content, str) else content)


def apply_disk(root, change):
    time.sleep(1.1)  # a clearly later mtime than the read's, at any timestamp resolution
    write_files(root, change.get("files", {}))
    for rel in change.get("touch", []):
        os.utime(os.path.join(root, rel))


def has_tool_result(event):
    return event.get("type") == "user" and not event.get("parent_tool_use_id") and any(
        isinstance(b, dict) and b.get("type") == "tool_result" for b in event["message"].get("content") or [])


VARYING = [  # what differs from run to run, as (pattern, replacement); $ANY is any text within one line
    (r"Full output saved to: \S+", "Full output saved to: $ANY"),
    (r"\(ID: \w+\)", "(ID: $ANY)"),
    (r"with ID: \w+\.", "with ID: $ANY."),
    (r"Output is being written to: \S+?\.output\.", "Output is being written to: $ANY."),
    (r"<(task-id|tool-use-id|output-file)>[^<]*</", r"<\1>$ANY</"),
    (r"showing lines 1-\d+ of", "showing lines 1-$ANY of"),
    (r"\(\d+ tokens,", "($ANY tokens,"),
    (r"room for \d+ tokens", "room for $ANY tokens"),
    (r"offset=\d+ limit=\d+", "offset=$ANY limit=$ANY"),
]


def placeholders(text, root):
    import re
    text = text.replace(root, "$DIR")
    for pattern, replacement in VARYING:
        text = re.sub(pattern, replacement, text)
    return text.replace(os.path.expanduser("~"), "$HOME")


def recorded_result(block, root, files):
    """A tool_result block as a corpus step's output (images: their shape, and whether the data is the file's)."""
    import base64
    content = block.get("content")
    if isinstance(content, str):
        return {"output": placeholders(content, root)}
    blocks = []
    for b in content or []:
        if b.get("type") == "text":
            blocks.append({"type": "text", "text": placeholders(b["text"], root)})
        elif b.get("type") == "image":
            data = b["source"].get("data", "")
            same = [rel for rel, raw in files.items() if base64.b64encode(raw).decode() == data]
            blocks.append({"type": "image", "media_type": b["source"].get("media_type"),
                           "data": "$FILE_BASE64:" + same[0] if same else "$ANY"})
        else:
            blocks.append({"type": b.get("type"), "unrecorded": True})
    if len(blocks) == 1 and blocks[0]["type"] == "text":
        return {"output": blocks[0]["text"]}
    return {"output": "".join(b.get("text", "") for b in blocks), "content": blocks}


def one_call(s, tool, tool_input):
    """One user turn asking for exactly one call; the turn is interrupted once the result is in. A Bash call
    that left a job in the background also waits for the job's end and the turn that notice starts."""
    s.user("Call the %s tool exactly once, with exactly this input (JSON): %s\n"
           "Do not call any other tool, and do not retry if it fails. Then reply with just: ok"
           % (tool, json.dumps(tool_input)))
    seen, event = s.until(lambda e: has_tool_result(e) or e.get("type") == "result", timeout=240)
    background = event and event.get("type") == "user" and "background" in json.dumps(event["message"]["content"])
    if event and event.get("type") == "user" and not background:
        s.control("interrupt")
    if not event or event.get("type") != "result":
        more, _ = s.until(is_type("result"), timeout=240)
        seen += more
    if background:
        more, _ = s.until(is_type("system", "task_notification"), timeout=60)
        seen += more
        more, _ = s.until(is_type("result"), timeout=60)
        seen += more
    uses, results = [], {}
    for e in seen:
        if e.get("parent_tool_use_id") or e.get("type") not in ("assistant", "user"):
            continue
        for b in e["message"].get("content") or []:
            if isinstance(b, dict) and b.get("type") == "tool_use":
                uses.append(b)
            elif isinstance(b, dict) and b.get("type") == "tool_result":
                results[b["tool_use_id"]] = b
    costs = [e.get("total_cost_usd") for e in seen if e.get("type") == "result"]
    return uses, results, costs[-1] if costs else None


def transcript_facts(session_id):
    """From the session's transcript (it holds the account's e-mail): the tool definitions sent, each
    tool_result as sent to the API, the reminders sent next to a result, and background-job notices."""
    import glob
    import re
    paths = glob.glob(os.path.expanduser("~/.claude/projects/*/%s.jsonl" % session_id))
    definitions, sent, reminders, notices = None, {}, {}, {}
    for line in open(paths[0]) if paths else []:
        event = json.loads(line)
        if event.get("type") == "api-request-shape" and definitions is None:
            definitions = [t for t in event["shape"].get("tools") or [] if t.get("name") in ("Read", "Edit", "Write", "Bash")]
        if event.get("type") == "attachment" and (event.get("attachment") or {}).get("toolUseID"):
            reminders.setdefault(event["attachment"]["toolUseID"], []).extend(
                r.get("content", "") for r in event.get("rendered") or [])
        if event.get("type") != "api-request-blob" or not isinstance(event["message"].get("content"), list):
            continue
        for b in event["message"]["content"]:
            if b.get("type") == "tool_result":
                sent[b["tool_use_id"]] = b
            elif b.get("type") == "text" and "<task-notification>" in b["text"]:
                found = re.search(r"<tool-use-id>(.*?)</tool-use-id>", b["text"])
                notices[found.group(1) if found else "?"] = b["text"]
    return definitions, sent, reminders, notices


def probe_tools(cwd, groups=None):
    """Read, Edit, Write and Bash with chosen inputs: the corpus Kapelle's own tools are tested against."""
    out_dir = RAW_DIR or tempfile.mkdtemp(prefix="kapelle-tools-out-")
    groups, _, mode = (groups or "").partition("@")  # tools:edit,write@acceptEdits: another permission mode
    for group in (groups.split(",") if groups else list(TOOL_CASES)):
        root = os.path.join(cwd, group)
        os.makedirs(root)
        label = group + ("-" + mode if mode else "")
        s = Session("tools-" + label, ["--permission-mode", mode or "bypassPermissions",
                                       "--tools", PC_TOOLS + ",Read,Edit,Write,Bash"], root)
        s.control("initialize")
        cases, by_id, cost = [], {}, None
        for name, setup, steps in TOOL_CASES[group]:
            write_files(root, setup)
            before = snapshot(root)
            recorded = []
            for kind, data in steps:
                if kind == "disk":
                    apply_disk(root, data)
                    recorded.append({"disk": {k: ({r: file_value(c) for r, c in v.items()} if k == "files" else v)
                                              for k, v in data.items()}})
                    continue
                real = json.loads(json.dumps(data).replace("$DIR", root))
                uses, results, cost = one_call(s, kind, real)
                if [u["name"] for u in uses] != [kind] or any(uses[0]["input"].get(k) != v for k, v in real.items()):
                    print("  MISMATCH %s: asked for %s %s, got %s" % (
                        name, kind, json.dumps(real)[:120], [(u["name"], json.dumps(u["input"])[:120]) for u in uses]))
                for use in uses:
                    block = results.get(use["id"], {})
                    step = {"tool": use["name"], "input": json.loads(json.dumps(use["input"]).replace(root, "$DIR")),
                            **recorded_result(block, root, snapshot(root)), "is_error": bool(block.get("is_error"))}
                    by_id[use["id"]] = (len(cases), block, step)
                    recorded.append(step)
                    print("  %s %s -> %s%r" % (name, json.dumps(step["input"])[:90],
                                                "ERROR " if step["is_error"] else "", step["output"][:150]))
            now = snapshot(root)
            changed = sorted(rel for rel in now if rel in setup or before.get(rel) != now[rel])
            case = {"name": name, "setup": {"files": {rel: file_value(c) for rel, c in setup.items()}},
                    "steps": recorded, "after": {"files": {
                        rel: file_value(setup[rel] if setup.get(rel) == now[rel] else now[rel]) for rel in changed}}}
            gone = sorted(rel for rel in setup if rel not in now)
            if gone:
                case["after"]["gone"] = gone
            cases.append(case)
        code, err = s.close()
        definitions, sent, reminders, notices = transcript_facts(s.session_id)
        for tool_use_id, (index, block, step) in by_id.items():
            if tool_use_id in sent and sent[tool_use_id].get("content") != block.get("content"):
                print("  NOT AS SENT %s: stream %r, API %r" % (cases[index]["name"], json.dumps(block.get("content"))[:200],
                                                              json.dumps(sent[tool_use_id].get("content"))[:200]))
            if tool_use_id in reminders:
                step["reminder"] = placeholders("\n".join(reminders[tool_use_id]), root)
                if "Truncated: PARTIAL view" in step["reminder"]:  # cut by Claude Code's token count
                    step["output"] = "".join(step["output"].splitlines(True)[:2]) + "$REST"
                    step["exact"] = False
            if tool_use_id in notices:
                cases[index]["notice"] = placeholders(notices[tool_use_id], root)
        with open(os.path.join(out_dir, "%s.json" % label), "w") as f:
            json.dump(cases, f, indent=1, ensure_ascii=False)
            f.write("\n")
        if definitions:
            with open(os.path.join(out_dir, "tool-definitions.json"), "w") as f:
                json.dump(definitions, f, indent=1, ensure_ascii=False)
        print("  %s: %d cases saved in %s, %d tool results checked against the API request, cost $%s; exit %s %s"
              % (label, len(cases), out_dir, len(set(by_id) & set(sent)), cost, code, err.strip()[:200]))


PROBES = {"turns": probe_turns, "missing": probe_missing, "interrupt": probe_interrupt, "question": probe_question,
          "permission": probe_permission, "initialize": probe_initialize, "title": probe_title,
          "tool-shapes": probe_tool_shapes, "subagent": probe_subagent, "thinking": probe_thinking,
          "tools": probe_tools}


def main():
    global RAW_DIR
    args = sys.argv[1:]
    if args[:1] == ["--raw"]:
        RAW_DIR = args[1]
        os.makedirs(RAW_DIR, exist_ok=True)
        args = args[2:]
    version = subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip()
    print("claude", version)
    for arg in args or [name for name in PROBES if name != "tools"]:
        name, _, option = arg.partition(":")  # tools:read,bash runs only those groups
        with tempfile.TemporaryDirectory(prefix="kapelle-probe-") as cwd:
            print("\n== %s: %s" % (name, PROBES[name].__doc__.strip()))
            try:
                PROBES[name](cwd, *([option] if option else []))
            except Exception as err:  # a probe that breaks is a finding too
                print("  PROBE FAILED: %r" % err)


if __name__ == "__main__":
    main()
