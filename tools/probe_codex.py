#!/usr/bin/env python3
"""Records what the installed `codex app-server` says, for Kapelle's tests.

Turns run against a stand-in for the Responses API on 127.0.0.1, in a
throwaway CODEX_HOME, so nothing reaches a paid model and the user's own
session history is left alone. The `account`, `models` and `skills` probes
ask the real login (they cost nothing); their output holds the account's
e-mail, so run tools/scrub_fixture.py on it before committing.

    tools/probe_codex.py [--out DIR] [--codex PROGRAM] [probe ...]

Each probe writes DIR/<probe>.jsonl: every line the app-server wrote, in
order, Kapelle's own requests left out. With no DIR, it only prints them.
"""
import http.server
import json
import os
import queue
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import uuid

CODEX = "codex"
MODEL = "gpt-5.5"


# ---- The stand-in model

class Model:
    """Answers POST …/responses with scripted replies, one per request, as SSE."""

    def __init__(self):
        self.replies = queue.Queue()
        self.requests = []
        model = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                body = json.dumps({"object": "list", "data": [], "models": []}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                length = int(self.headers.get("content-length") or 0)
                raw = self.rfile.read(length)
                try:
                    model.requests.append(json.loads(raw))
                except ValueError:
                    model.requests.append({"raw": raw[:200].decode(errors="replace")})
                try:
                    reply = model.replies.get(timeout=30)
                except queue.Empty:
                    reply = [text_item("(no reply scripted)")]
                if reply == "fail":
                    self.send_response(200)
                    self.send_header("content-type", "text/event-stream")
                    self.end_headers()
                    self.event({"type": "response.created", "response": {"id": "resp_f"}})
                    self.event({"type": "response.failed", "response": {"id": "resp_f", "error": {"code": "server_error", "message": "stand-in failure"}}})
                    self.close_connection = True
                    return
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.end_headers()
                rid = "resp_" + uuid.uuid4().hex[:8]
                self.event({"type": "response.created", "response": {"id": rid}})
                for index, item in enumerate(reply):
                    if isinstance(item, (int, float)):
                        time.sleep(item)
                        continue
                    self.event({"type": "response.output_item.added", "output_index": index, "item": {**item, "status": "in_progress"} if item["type"] == "message" else item})
                    if item["type"] == "message":
                        text = item["content"][0]["text"]
                        for start in range(0, len(text), 6):
                            self.event({"type": "response.output_text.delta", "item_id": item["id"], "output_index": index, "content_index": 0, "delta": text[start:start + 6]})
                    if item["type"] == "reasoning":
                        for part, summary in enumerate(item["summary"]):
                            self.event({"type": "response.reasoning_summary_part.added", "item_id": item["id"], "output_index": index, "summary_index": part})
                            self.event({"type": "response.reasoning_summary_text.delta", "item_id": item["id"], "output_index": index, "summary_index": part, "delta": summary["text"]})
                    self.event({"type": "response.output_item.done", "output_index": index, "item": item})
                usage = {"input_tokens": 2000, "input_tokens_details": {"cached_tokens": 400}, "output_tokens": 20, "output_tokens_details": {"reasoning_tokens": 6}, "total_tokens": 2020}
                self.event({"type": "response.completed", "response": {"id": rid, "usage": usage}})
                self.close_connection = True

            def event(self, data):
                try:
                    self.wfile.write(f"event: {data['type']}\ndata: {json.dumps(data)}\n\n".encode())
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    pass

        class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
            daemon_threads = True

        self.server = Server(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    @property
    def url(self):
        return f"http://127.0.0.1:{self.server.server_address[1]}/v1"


def text_item(text):
    return {"type": "message", "id": "msg_" + uuid.uuid4().hex[:8], "role": "assistant", "content": [{"type": "output_text", "text": text, "annotations": []}]}


def reasoning_item(text):
    return {"type": "reasoning", "id": "rs_" + uuid.uuid4().hex[:8], "summary": [{"type": "summary_text", "text": text}], "content": []}


def call_item(name, arguments):
    return {"type": "function_call", "id": "fc_" + uuid.uuid4().hex[:8], "call_id": "call_" + uuid.uuid4().hex[:8], "name": name, "arguments": json.dumps(arguments)}


def patch_item(patch):
    return {"type": "custom_tool_call", "id": "ctc_" + uuid.uuid4().hex[:8], "call_id": "call_" + uuid.uuid4().hex[:8], "name": "apply_patch", "input": patch}


# ---- The app-server

class AppServer:
    def __init__(self, cwd, home=None, model=None, extra=()):
        args = [CODEX, "app-server"]
        if model:
            provider = f'{{name="stand-in", base_url="{model.url}", wire_api="responses", requires_openai_auth=false, request_max_retries=0, stream_max_retries=1, stream_idle_timeout_ms=20000, supports_websockets=false}}'
            args += ["-c", f"model_providers.mock={provider}", "-c", 'model_provider="mock"', "-c", f'model="{MODEL}"']
        args += list(extra)
        env = dict(os.environ)
        if home:
            env["CODEX_HOME"] = home
        self.proc = subprocess.Popen(args, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)
        self.lines = queue.Queue()
        self.recorded = []
        self.next_id = 1
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.drain, daemon=True).start()

    def read(self):
        for line in self.proc.stdout:
            line = line.rstrip("\n")
            if line:
                self.recorded.append(line)
                self.lines.put(json.loads(line))
        self.lines.put(None)

    def drain(self):
        for _ in self.proc.stderr:
            pass

    def send(self, message):
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params, wait=True):
        rid = self.next_id
        self.next_id += 1
        self.send({"id": rid, "method": method, "params": params})
        if wait:
            return self.until(lambda m: m.get("id") == rid and "method" not in m)
        return rid

    def until(self, wanted, timeout=60, answer=None):
        """Lines up to the first `wanted` accepts; server requests on the way go to `answer`."""
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                raise TimeoutError("nothing wanted came")
            message = self.lines.get(timeout=left)
            if message is None:
                raise EOFError("the app-server ended")
            if "method" in message and "id" in message and answer:
                self.send({"id": message["id"], "result": answer(message)})
            if wanted(message):
                return message

    def start(self):
        self.request("initialize", {"clientInfo": {"name": "kapelle", "title": "Kapelle", "version": "probe"},
                                    "capabilities": {"optOutNotificationMethods": ["remoteControl/status/changed"]}})
        self.send({"method": "initialized"})

    def close(self):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def is_method(name):
    return lambda m: m.get("method") == name


# ---- Probes

def mock_server(work, model, extra=()):
    home = os.path.join(work, "home")
    os.makedirs(home, exist_ok=True)
    server = AppServer(work, home=home, model=model, extra=["--disable", "plugins", *extra])
    server.start()
    return server


def thread_start(server, cwd, policy="never"):
    reply = server.request("thread/start", {"cwd": cwd, "model": MODEL, "approvalPolicy": policy, "sandbox": "danger-full-access",
                                            "developerInstructions": "You are running inside Kapelle.", "config": {"project_doc_fallback_filenames": ["CLAUDE.md"]}})
    return reply["result"]["thread"]["id"]


def turn(server, thread, text, answer=None):
    server.request("turn/start", {"threadId": thread, "input": [{"type": "text", "text": text, "text_elements": []}]})
    server.until(is_method("turn/completed"), answer=answer)


def probe_initialize(work):
    server = AppServer(work)
    server.start()
    time.sleep(0.5)
    server.close()
    return server.recorded


def probe_account(work):
    server = AppServer(work)
    server.start()
    first = len(server.recorded)
    server.request("account/read", {"refreshToken": False})
    server.close()
    return server.recorded[first:]


def probe_models(work):
    server = AppServer(work)
    server.start()
    first = len(server.recorded)
    server.request("model/list", {"includeHidden": True})
    server.close()
    return server.recorded[first:]


def probe_skills(work):
    server = AppServer(work)
    server.start()
    first = len(server.recorded)
    server.request("skills/list", {"cwds": [work]})
    server.close()
    return server.recorded[first:]


def probe_start(work):
    model = Model()
    server = mock_server(work, model)
    first = len(server.recorded)
    thread_start(server, work)
    server.until(is_method("thread/started"))
    server.close()
    return server.recorded[first:]


def probe_turn(work):
    with open(os.path.join(work, "notes.txt"), "w") as out:
        out.write("first line\nsecond line\n")
    model = Model()
    server = mock_server(work, model)
    thread = thread_start(server, work)
    first = len(server.recorded)
    model.replies.put([reasoning_item("Looking at the notes first."), call_item("exec_command", {"cmd": "cat notes.txt"})])
    model.replies.put([patch_item("*** Begin Patch\n*** Update File: notes.txt\n@@\n-first line\n+done\n second line\n*** End Patch\n")])
    model.replies.put([text_item("Changed the first line to done.")])
    turn(server, thread, "Read notes.txt and change its first line to done.")
    server.close()
    keep_requests(work, model)
    return server.recorded[first:]


def probe_approval(work):
    model = Model()
    server = mock_server(work, model)
    thread = thread_start(server, work, policy="untrusted")
    first = len(server.recorded)
    model.replies.put([call_item("exec_command", {"cmd": "touch made-here"})])
    model.replies.put([text_item("Made it.")])
    turn(server, thread, "Make a file.", answer=lambda request: {"decision": "accept"})
    server.close()
    return server.recorded[first:]


def probe_interrupt(work):
    model = Model()
    server = mock_server(work, model)
    thread = thread_start(server, work)
    first = len(server.recorded)
    model.replies.put([text_item("Starting a long answer"), 20])
    reply = server.request("turn/start", {"threadId": thread, "input": [{"type": "text", "text": "Talk for a while.", "text_elements": []}]})
    server.until(is_method("item/agentMessage/delta"))
    server.request("turn/interrupt", {"threadId": thread, "turnId": reply["result"]["turn"]["id"]})
    server.until(is_method("turn/completed"))
    server.close()
    return server.recorded[first:]


def probe_failed(work):
    model = Model()
    server = mock_server(work, model)
    thread = thread_start(server, work)
    first = len(server.recorded)
    model.replies.put("fail")
    model.replies.put("fail")
    turn(server, thread, "This fails.")
    server.close()
    return server.recorded[first:]


def probe_missing(work):
    model = Model()
    server = mock_server(work, model)
    first = len(server.recorded)
    server.request("thread/resume", {"threadId": "01a2ffff-0000-7000-8000-000000000000", "excludeTurns": True})
    server.close()
    return server.recorded[first:]


def keep_requests(work, model):
    """What the stand-in was asked, for reading by hand (not a fixture)."""
    with open(os.path.join(work, "model-requests.json"), "w") as out:
        json.dump(model.requests, out, indent=1)


PROBES = {
    "initialize": probe_initialize,
    "account": probe_account,
    "models": probe_models,
    "skills": probe_skills,
    "start": probe_start,
    "turn": probe_turn,
    "approval": probe_approval,
    "interrupt": probe_interrupt,
    "failed": probe_failed,
    "missing": probe_missing,
}


def main(argv):
    global CODEX
    out = None
    names = []
    args = iter(argv)
    for arg in args:
        if arg == "--out":
            out = next(args)
        elif arg == "--codex":
            CODEX = next(args)
        else:
            names.append(arg)
    for name in names or PROBES:
        with tempfile.TemporaryDirectory(prefix=f"probe-codex-{name}-") as work:
            try:
                lines = PROBES[name](work)
            except Exception as err:  # A probe that broke says so and the rest go on.
                print(f"== {name}: FAILED: {err!r}")
                continue
            print(f"== {name}: {len(lines)} lines")
            for line in lines:
                print("  " + line[:200])
            if out:
                os.makedirs(out, exist_ok=True)
                with open(os.path.join(out, f"{name}.jsonl"), "w") as fixture:
                    fixture.write("\n".join(lines) + "\n")
            requests = os.path.join(work, "model-requests.json")
            if os.path.exists(requests) and out:
                os.replace(requests, os.path.join(out, f"{name}.model-requests.json"))


if __name__ == "__main__":
    main(sys.argv[1:])
