#!/usr/bin/env python3
"""A stand-in for `codex app-server` that follows a script, for Kapelle's tests.

$FAKE_CODEX_SCENARIO names a JSON file `{"on": [rule, ...]}`. A rule given as
a name ("initialize") is the one in `shared/<name>.json` beside the scenario:
the rules many scenarios have. Each request Kapelle sends is answered by the
first rule whose "method" is the request's and whose "match" (if any) is
contained in its params:

  {"method": "...", "match": {...},
   "result": {...} | "error": {"code": N, "message": "..."},   (neither: no answer)
   "first": [step, ...],      run before the answer, on a thread of their own
   "then": [step, ...],       run after the answer, on that thread
   "times": N,                the rule is used up after N requests
   "cancels": true}           the thread's running steps stop (an interrupt)

Steps:
  {"send": {...}}             print it as one line
  {"replay": "turn", "skip_to": {...}, "until": {...}}
                              print the notifications and requests of
                              fixtures/codex/turn.jsonl (its replies to Kapelle
                              left out), from the first line containing
                              skip_to (if given) up to and including the first
                              containing until (all the rest if not given); a
                              request in it waits for Kapelle's answer
  {"request": {...}}          send a request of the server's and wait for the answer
  {"patch": {"id": "...", "changes": [...]}}
                              a file change: started, asked about, and once answered completed,
                              as done or as declined (no file is touched)
  {"sleep_ms": N}
  {"orphan_s": N}             start a `sleep N` that keeps our stderr open after we end
  {"exit": N, "stderr": "why"}

It stands in for `agy acp` too, whose sessions are its threads here: named by
"sessionId", and begun by session/new.

In everything sent, "$THREAD" is the thread the request named (a new
"thr-<n>" for thread/start, thread/fork and session/new) and "$TURN" the turn (the one the
request named, or a new "turn-<n>" for each turn/start), "$CWD" the folder its thread was opened in. Replayed lines get them in place of the
recording's thread and turn ids. Unknown methods are answered -32601.

Started as `codex debug models` it prints the scenario's "debug_models" (any
JSON; a catalog of two models with `apply_patch_tool_type` if there is none),
or the file $FAKE_CODEX_MODELS names if set, and ends, as the real one prints
its model catalog.

With $FAKE_CODEX_LOG set it appends JSON lines there: {"argv", "cwd"} at the
start, {"in": <the line, parsed>} for each line read, {"eof": true} when
stdin closes; every entry also has the process's "pid". A `debug models` run
logs {"debug": argv} only.
"""
import json
import os
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
LOG = os.environ.get("FAKE_CODEX_LOG")
lock = threading.Lock()
answers = {}
answered = threading.Condition()
counters = {"thread": 0, "turn": 0, "request": 1000}
folders = {}
# A thread's steps stop when its number here moves.
generations = {}


def log(entry):
    if LOG:
        with lock, open(LOG, "a") as out:
            out.write(json.dumps({**entry, "pid": os.getpid()}) + "\n")


def emit(message):
    with lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def contains(value, wanted):
    if isinstance(wanted, dict):
        return isinstance(value, dict) and all(k in value and contains(value[k], v) for k, v in wanted.items())
    return value == wanted


def place(value, thread, turn):
    if isinstance(value, str):
        return value.replace("$THREAD", thread or "").replace("$TURN", turn or "").replace("$CWD", folders.get(thread, ""))
    if isinstance(value, list):
        return [place(v, thread, turn) for v in value]
    if isinstance(value, dict):
        return {k: place(v, thread, turn) for k, v in value.items()}
    return value


def fixture(name):
    with open(os.path.join(HERE, "fixtures", "codex", f"{name}.jsonl")) as lines:
        return [json.loads(line) for line in lines if line.strip()]


def recast(message, thread, turn):
    """The recording's thread and turn ids replaced by ours."""
    params = message.get("params")
    if isinstance(params, dict):
        if "threadId" in params:
            params["threadId"] = thread
        if "turnId" in params and turn:
            params["turnId"] = turn
        if isinstance(params.get("turn"), dict) and turn:
            params["turn"]["id"] = turn
    return message


def await_answer(rid):
    with answered:
        while rid not in answers:
            answered.wait()
        return answers.pop(rid)


def run(steps, thread, turn):
    generation = generations.get(thread, 0)
    for step in steps:
        if generations.get(thread, 0) != generation:
            return
        if "send" in step:
            emit(place(step["send"], thread, turn))
        elif "replay" in step:
            lines = [m for m in fixture(step["replay"]) if "method" in m]
            if "skip_to" in step:
                lines = lines[next(i for i, m in enumerate(lines) if contains(m, step["skip_to"])):]
            for message in lines:
                if generations.get(thread, 0) != generation:
                    return
                emit(recast(message, thread, turn))
                if "id" in message:
                    await_answer(message["id"])
                if "until" in step and contains(message, step["until"]):
                    break
        elif "request" in step:
            counters["request"] += 1
            request = {**place(step["request"], thread, turn), "id": counters["request"]}
            emit(request)
            await_answer(request["id"])
        elif "patch" in step:
            item = {"type": "fileChange", "status": "inProgress", **place(step["patch"], thread, turn)}
            emit({"method": "item/started", "params": {"threadId": thread, "turnId": turn, "item": item}})
            counters["request"] += 1
            rid = counters["request"]
            emit({"id": rid, "method": "item/fileChange/requestApproval", "params": {"threadId": thread, "turnId": turn, "itemId": item["id"]}})
            taken = await_answer(rid).get("result", {}).get("decision") == "accept"
            emit({"method": "item/completed", "params": {"threadId": thread, "turnId": turn, "item": {**item, "status": "completed" if taken else "declined"}}})
        elif "sleep_ms" in step:
            time.sleep(step["sleep_ms"] / 1000)
        elif "orphan_s" in step:
            # A child that outlives us, holding our stderr open.
            subprocess.Popen(["sleep", str(step["orphan_s"])], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        elif "exit" in step:
            if step.get("stderr"):
                sys.stderr.write(step["stderr"] + "\n")
                sys.stderr.flush()
            os._exit(step["exit"])


def answer(rules, message):
    method, params = message["method"], message.get("params") or {}
    rule = next((r for r in rules if r["method"] == method and r.get("times", 1) > 0 and contains(params, r.get("match", {}))), None)
    if rule is None:
        emit({"id": message["id"], "error": {"code": -32601, "message": f"unknown: {method}"}})
        return
    if "times" in rule:
        rule["times"] -= 1
    thread, turn = params.get("threadId") or params.get("sessionId"), params.get("turnId") or params.get("expectedTurnId")
    if method in ("thread/start", "thread/fork", "session/new"):
        counters["thread"] += 1
        thread = f"thr-{counters['thread']}"
    if method == "turn/start":
        counters["turn"] += 1
        turn = f"turn-{counters['turn']}"
    if params.get("cwd"):
        folders[thread] = params["cwd"]
    if rule.get("cancels"):
        generations[thread] = generations.get(thread, 0) + 1
    def reply():
        if "result" in rule:
            emit({"id": message["id"], "result": place(rule["result"], thread, turn)})
        elif "error" in rule:
            emit({"id": message["id"], "error": place(rule["error"], thread, turn)})

    def later():
        run(rule["first"], thread, turn)
        reply()
        run(rule.get("then", []), thread, turn)

    if rule.get("first"):
        threading.Thread(target=later, daemon=True).start()
        return
    reply()
    if rule.get("then"):
        threading.Thread(target=run, args=(rule["then"], thread, turn), daemon=True).start()


# What `codex debug models` prints when the scenario says nothing: Codex 0.173.0's shape.
CATALOG = {"models": [
    {"slug": "gpt-6-luna", "display_name": "GPT-6 Luna", "shell_type": "shell_command", "apply_patch_tool_type": "freeform", "tool_mode": "code_mode_only"},
    {"slug": "gpt-5.5", "display_name": "GPT-5.5", "shell_type": "shell_command", "apply_patch_tool_type": "freeform", "tool_mode": None},
]}


def load(path):
    """The scenario at `path`, with the rule each name in its "on" stands for."""
    with open(path) as scenario:
        loaded = json.load(scenario)
    for i, rule in enumerate(loaded["on"]):
        if isinstance(rule, str):
            with open(os.path.join(os.path.dirname(os.path.abspath(path)), "shared", f"{rule}.json")) as shared:
                loaded["on"][i] = json.load(shared)
    return loaded


def main():
    loaded = load(os.environ["FAKE_CODEX_SCENARIO"])
    if sys.argv[1:3] == ["debug", "models"]:
        log({"debug": sys.argv[1:]})
        if os.environ.get("FAKE_CODEX_MODELS"):
            with open(os.environ["FAKE_CODEX_MODELS"]) as models:
                print(models.read())
        else:
            print(json.dumps(loaded.get("debug_models", CATALOG)))
        return
    log({"argv": sys.argv[1:], "cwd": os.getcwd()})
    rules = loaded["on"]
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        message = json.loads(line)
        log({"in": message})
        if "method" in message and "id" in message:
            answer(rules, message)
        elif "id" in message:
            with answered:
                answers[message["id"]] = message
                answered.notify_all()
    log({"eof": True})
    os._exit(0)


if __name__ == "__main__":
    main()
