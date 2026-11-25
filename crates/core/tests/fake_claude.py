#!/usr/bin/env python3
"""A stand-in for `claude` that follows a script, for Kapelle's tests.

$FAKE_CLAUDE_SCENARIO names a JSON file: an object with step lists under
"default", and optionally "resume" (used when argv has --resume) and "oneoff"
(used when argv has `--output-format json`). The steps, in order:

  {"expect": {...}}    wait for a stdin line whose JSON contains this object
  {"send": {...}}      print it as one line
  {"replay": "turns", "skip_to": {...}, "until": {...}}
                       print the next lines of fixtures/claude/turns.ndjson:
                       first move on to the line containing skip_to (if given),
                       then print up to and including the first line containing
                       until (all the rest if not given). Each fixture keeps
                       its place between steps.
  {"big_result": {"tool": "t1", "bytes": N}}
                       print a tool result of N bytes for that tool call
  {"deltas": {"message": "m1", "index": 0, "text": "…", "gap_ms": 1, "chunk": 1}}
                       stream that text into a block, `chunk` characters a line
  {"sleep_ms": N}
  {"stdout": "text"}   print raw text
  {"exit": 3, "stderr": "why"}
  {"ignore_stdin": true}   stop looking at stdin from here on (act hung)

After the last step it exits 0 once stdin is closed. With $FAKE_CLAUDE_LOG set
it appends there, as JSON lines: {"argv": [...], "cwd": "..."} at the start,
{"stdin": <the line, parsed>} (or {"stdin_text": "..."}) for each line read,
and {"eof": true} when stdin closes; every entry also has the process's "pid".
"""
import json
import os
import queue
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
LOG = os.environ.get("FAKE_CLAUDE_LOG")
log_lock = threading.Lock()


def log(entry):
    if LOG:
        with log_lock, open(LOG, "a") as out:
            out.write(json.dumps({**entry, "pid": os.getpid()}) + "\n")


def contains(value, wanted):
    """Whether `value` has everything `wanted` has."""
    if isinstance(wanted, dict):
        return isinstance(value, dict) and all(k in value and contains(value[k], v) for k, v in wanted.items())
    return value == wanted


def emit(text):
    sys.stdout.write(text)
    sys.stdout.flush()


def main():
    argv = sys.argv[1:]
    log({"argv": argv, "cwd": os.getcwd()})
    with open(os.environ["FAKE_CLAUDE_SCENARIO"]) as source:
        scenario = json.load(source)
    if "--output-format" in argv and argv[argv.index("--output-format") + 1] == "json" and "oneoff" in scenario:
        steps = scenario["oneoff"]
    elif "--resume" in argv and "resume" in scenario:
        steps = scenario["resume"]
    else:
        steps = scenario["default"]

    lines = queue.Queue()

    def read():
        for line in sys.stdin:
            try:
                parsed = json.loads(line)
                log({"stdin": parsed})
            except ValueError:
                parsed = None
                log({"stdin_text": line.rstrip("\n")})
            lines.put(parsed)
        log({"eof": True})
        lines.put(EOFError)

    threading.Thread(target=read, daemon=True).start()
    fixtures, ignoring, closed = {}, False, False
    for step in steps:
        if "expect" in step:
            while not ignoring and not closed:
                line = lines.get()
                if line is EOFError:
                    closed = True
                elif contains(line, step["expect"]):
                    break
            if closed:
                break
        elif "send" in step:
            emit(json.dumps(step["send"]) + "\n")
        elif "replay" in step:
            name = step["replay"]
            if name not in fixtures:
                with open(os.path.join(HERE, "fixtures", "claude", name + ".ndjson")) as source:
                    fixtures[name] = [0, source.read().splitlines()]
            place = fixtures[name]
            if "skip_to" in step:
                while place[0] < len(place[1]) and not contains(json.loads(place[1][place[0]]), step["skip_to"]):
                    place[0] += 1
            while place[0] < len(place[1]):
                line = place[1][place[0]]
                place[0] += 1
                emit(line + "\n")
                if "until" in step and contains(json.loads(line), step["until"]):
                    break
        elif "big_result" in step:
            big = step["big_result"]
            emit(json.dumps({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": big["tool"], "content": "x" * big["bytes"]}]}}) + "\n")
        elif "deltas" in step:
            deltas = step["deltas"]
            text, size = deltas["text"], deltas.get("chunk", 1)
            for start in range(0, len(text), size):
                emit(json.dumps({"type": "stream_event", "api_message_id": deltas["message"], "event": {
                    "type": "content_block_delta", "index": deltas["index"],
                    "delta": {"type": "text_delta", "text": text[start:start + size]}}}) + "\n")
                time.sleep(deltas.get("gap_ms", 0) / 1000)
        elif "sleep_ms" in step:
            time.sleep(step["sleep_ms"] / 1000)
        elif "stdout" in step:
            emit(step["stdout"])
        elif "exit" in step:
            sys.stderr.write(step.get("stderr", ""))
            sys.stderr.flush()
            os._exit(step["exit"])
        elif "ignore_stdin" in step:
            ignoring = True
    while not closed and lines.get() is not EOFError:
        pass


if __name__ == "__main__":
    main()
