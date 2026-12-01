# Codex 1: Codex threads, and switching agents — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Codex threads in projects on this computer (streaming, tool rows, stop, approvals, resume, images, titles, models in the picker), the imported T3 Codex chats carried on, and a thread's agent changeable at any time with the history handed over.

**Architecture:** A new `agent::codex` module: `CodexAdapter` owns one shared `codex app-server` child (`server.rs`, JSON-RPC over stdio, routing by `threadId`), one task per Kapelle session on it (`session.rs`), and pure translation (`wire.rs`). The service learns to switch a thread's provider (`Thread.switched`) and labels handed-over history by the agent that spoke. Plans 2 (handoffs) and 3 (PC projects with Codex) build on this one and are written after it lands.

**Tech Stack:** Rust (kapelle-core, tokio, serde_json), Python 3 for the fake `codex` and the probe, QML (Kirigami) for the picker.

**Spec:** `docs/superpowers/specs/2026-11-30-kapelle-codex-design.md`; protocol: `docs/research/codex-0.166.0-app-server.md` (re-checked on 0.172.0 in Task 1).

## Global Constraints

- Codex is `codex` on `PATH` (installed: 0.172.0, `~/.local/bin/codex`), or `--codex <path>` / config `codex_path`. Kapelle never installs, updates or logs in to it.
- One shared app-server for this computer's Codex threads, started by Kapelle (`codex app-server`, stdio); never Codex's daemon. Plugins stay on (the sync runs once per process start).
- `initialize`: `clientInfo {name: "kapelle", title: "Kapelle", version: <Kapelle's>}`, `capabilities.optOutNotificationMethods: ["remoteControl/status/changed"]`, then `initialized`.
- Permission modes for Codex: Full access = `approvalPolicy "never"`, `sandbox "danger-full-access"`; Ask = `"untrusted"`, `"danger-full-access"`. Accept edits isn't offered; a Codex thread in it runs as Ask.
- Every thread gets `config.project_doc_fallback_filenames = ["CLAUDE.md"]`, `config.model_reasoning_effort = <effort>` when picked, and `developerInstructions = KAPELLE_PROMPT`.
- Session missing = error message starting `no rollout found for thread id`.
- The shared process ends after `idle_close_minutes` with no session on it.
- No database format change (`SCHEMA_VERSION` stays 1): new thread fields are optional JSON with `#[serde(default, skip_serializing_if = …)]`.
- Never run `cargo fmt`; match the surrounding style by hand (long lines, comments in the project's plain voice).
- Work in a worktree on branch `codex`; symlink its `target` to the main checkout's (`ln -s ../kapelle/target target`, add `target` to `.git/info/exclude`); never `cargo clean`. Other sessions commit to `main` meanwhile: rebase before merging.
- Fixtures and logs are scrubbed of the account's e-mail (`tools/scrub_fixture.py`); nothing that ran a paid model is committed unscrubbed.
- The version moves at merge (CLAUDE.md): this plan is part of a stage, so the bump waits for plan 3 unless the user says otherwise.

## Review Focus

1. Two Codex threads on one process, one stopped mid-turn: the other's turn goes on and its events never leak into the first — test in Task 4 (`two_threads_share_one_process`).
2. The app-server dies with two live sessions: each gets exactly one `Exited`, and the next message starts a fresh process and resumes — Task 3 (`a_dead_server_ends_every_session`) and Task 6 (`codex_thread_resumes_after_the_server_died`).
3. A message sent before `thread/resume` has answered isn't lost, and on "no rollout found" it is the one handed over with the history — Task 4 (`missing_thread_hands_back_the_message`).
4. Switching Claude → Codex → Claude labels each assistant line with the agent that wrote it, and the second switch hands history again — Task 7 (`switching_twice_labels_each_speaker`).
5. Codex not signed in, or not installed: shown as not available with the reason, a Codex thread's send fails with the text kept — Task 5 (`not_signed_in`) and Task 6 (`codex_missing_keeps_the_message`).

---

### Task 1: The protocol on 0.172.0, and recordings for the tests

**Files:**
- Create: `tools/probe_codex.py`
- Rename: `docs/research/codex-0.166.0-app-server.md` → `docs/research/codex-0.172.0-app-server.md` (`git mv`), updated
- Create: `crates/core/tests/fixtures/codex/*.jsonl` (recordings, scrubbed)
- Modify: `docs/superpowers/specs/2026-11-30-kapelle-codex-design.md` (the note's new name)

**Interfaces:**
- Produces: fixtures, one app-server message a line, as the server wrote them (requests Kapelle would send are not in them): `initialize.jsonl`, `models.jsonl` (`model/list` reply), `account.jsonl` (`account/read` reply, e-mail replaced by `user@example.com`), `skills.jsonl`, `start.jsonl` (`thread/start` reply + `thread/started`), `turn.jsonl` (a turn: user message, reasoning, agent message deltas, `commandExecution` with output, `fileChange`, token usage, `turn/completed`), `approval.jsonl` (a command approval request and its item), `interrupt.jsonl`, `failed.jsonl` (`error` with `willRetry` true, then false, then `turn/completed` failed), `missing.jsonl` (the resume error).
- `tools/probe_codex.py [--out DIR] [probe ...]`: runs `codex app-server` in a temporary folder with a stand-in Responses provider on `127.0.0.1` (as the research note did: `-c model_providers.mock={…}`, `-c model_provider="mock"`), so nothing reaches a paid model; `account`/`models`/`skills` probes run against the real login and cost nothing.

- [ ] **Step 1: Diff the protocol.** Generate `codex app-server generate-json-schema --out <tmp>` with 0.172.0 and diff it against 0.166.0's (`~/.t3/tools/codex/0.166.0/bin/codex`, if still there). Note every changed method, field or item type the research note relies on.
- [ ] **Step 2: Write `tools/probe_codex.py`** with the stand-in model and one probe per fixture above; it prints each probe's lines and writes them to `--out`.
- [ ] **Step 3: Run it**: `tools/probe_codex.py --out crates/core/tests/fixtures/codex` then `tools/scrub_fixture.py crates/core/tests/fixtures/codex/*.jsonl`. Expected: every fixture non-empty; `grep -r '@' crates/core/tests/fixtures/codex` shows only `user@example.com`.
- [ ] **Step 4: Update the note**: rename it, change "0.166.0" facts that moved, add the signed-in `account/read` shape and `model/list` (real login), mark which facts were re-seen on 0.172.0. Update the spec's references to the note.
- [ ] **Step 5: Commit**

```bash
git add tools/probe_codex.py crates/core/tests/fixtures/codex docs/research docs/superpowers/specs/2026-11-30-kapelle-codex-design.md
git commit -m "Codex: the app-server protocol on 0.172.0, and recordings for the tests"
```

---

### Task 2: The fake `codex`

**Files:**
- Create: `crates/core/tests/fake_codex.py`
- Create: `crates/core/tests/scenarios/codex/` (scenarios as later tasks need them; this task adds `hello.json`)
- Modify: `crates/core/tests/common/mod.rs` (helpers below)

**Interfaces:**
- Produces `fake_codex.py`, an app-server stand-in:
  - `$FAKE_CODEX_SCENARIO`: a JSON file `{ "on": [rule, …] }`. A rule is `{"method": "...", "match"?: {...}, "result"?: {...} | "error"?: {"code", "message"}, "then"?: [step, …], "times"?: N}`; the first rule whose method and `match` (subset of params, as `fake_claude.py`'s `contains`) fit a request answers it, then runs `then`. Steps: `{"send": {...}}`, `{"replay": "turn", "until"?: {...}}` (lines of `fixtures/codex/<name>.jsonl`), `{"request": {...}, "await": true}` (send a server request, wait for Kapelle's response), `{"sleep_ms": N}`, `{"exit": N, "stderr": "why"}`.
  - Placeholders in anything sent: `$THREAD` (the thread the request named, or a new `thr-<n>` for `thread/start`/`thread/fork`), `$TURN` (a new `turn-<n>` per `turn/start`).
  - `$FAKE_CODEX_LOG`: JSON lines `{"argv", "cwd", "pid"}` at start, `{"in": <line>}` per line read, `{"eof": true}`.
  - Unknown methods get `{"error": {"code": -32601, "message": "unknown"}}`; notifications from Kapelle are only logged.
- Produces in `common/mod.rs`:
  - `pub fn fake_codex() -> PathBuf`
  - `pub fn codex_scenario(name: &str) -> PathBuf` (`tests/scenarios/codex/<name>.json`)
  - `pub fn fake_codex_adapter(name: &str, log: &Path) -> CodexAdapter` (graces `GRACE`, idle 300 ms, scratch beside the log)
  - `pub fn codex_requests(log: &Path) -> Vec<Value>` (the JSON-RPC requests Kapelle sent, in order)
  - `pub fn codex_processes(log: &Path) -> usize`

- [ ] **Step 1: Write `fake_codex.py`** and `scenarios/codex/hello.json` (answers `initialize`, `thread/start` with `start.jsonl`'s reply).
- [ ] **Step 2: Check it by hand**: `printf '%s\n' '{"id":1,"method":"initialize","params":{}}' '{"id":2,"method":"thread/start","params":{}}' | FAKE_CODEX_SCENARIO=crates/core/tests/scenarios/codex/hello.json python3 crates/core/tests/fake_codex.py`. Expected: two replies, the second's `thread.id` is `thr-1`.
- [ ] **Step 3: Add the helpers** to `common/mod.rs`. They compile once Task 3 adds `CodexAdapter`, so this task has no commit of its own: Task 3's commit carries it.

---

### Task 3: The shared app-server

**Files:**
- Create: `crates/core/src/agent/codex/mod.rs` (`CodexAdapter`, builder, `Adapter` impl with `start`/`describe`/`commands`/`generate_text` returning "not yet" errors until Tasks 4–5)
- Create: `crates/core/src/agent/codex/server.rs`
- Modify: `crates/core/src/agent/mod.rs` (`pub mod codex;`)
- Test: `crates/core/tests/codex_server.rs`, scenarios `codex/two_threads.json`, `codex/dies.json`

**Interfaces:**
- Produces in `mod.rs`:
  - `pub struct CodexAdapter` (`Clone`), `CodexAdapter::new(program: PathBuf)`, `.env(key, value)`, `.graces(Graces)`, `.idle(Duration)` (default 10 min), `.scratch(PathBuf)` (default `<cache>/kapelle/empty`, as Claude's), `.version(&str)` (for `clientInfo`; default `env!("CARGO_PKG_VERSION")`).
  - `provider() = "codex"`, `name() = "Codex"`, `permission_modes() = [FullAccess, Ask]`.
  - `fn server(&self) -> Result<Server, AgentError>`: the live shared process, spawned (and initialized) if there is none or the last one is gone. Not-found errors worded as Claude's `start_error`.
- Produces in `server.rs`:
  - `pub(super) struct Server` (`Clone`; a handle to the task owning the child)
  - `pub(super) struct RpcError { pub code: i64, pub message: String, pub data: Value }`
  - `pub(super) enum FromServer { Notification { method: String, params: Value }, Request { id: Value, method: String, params: Value }, Gone { detail: String } }`
  - `pub(super) async fn Server::call(&self, method: &str, params: Value) -> Result<Value, RpcError>` (a gone process: `RpcError { code: -1, message: <stderr's last lines or exit status> }`)
  - `pub(super) async fn Server::open(&self, method: &str, params: Value) -> Result<(Value, UnboundedReceiver<FromServer>), RpcError>` — for `thread/start|resume|fork`: the subscription for `result.thread.id` is made inside the server task before any later line is read, so nothing for that thread is missed.
  - `pub(super) fn Server::notify(&self, method: &str, params: Value)`, `fn respond(&self, id: Value, result: Value)`, `fn drop_thread(&self, thread: &str)` (sends `thread/unsubscribe`, ends that receiver), `fn is_alive(&self) -> bool`.
  - Routing: a notification or request is delivered to the receiver of its `params.threadId`; a notification with no `threadId` or an unknown one is logged at debug and dropped; a request for an unknown thread is answered with JSON-RPC error -32603 "Kapelle has no such thread".
  - Lifetime: when no thread is subscribed and no call is in flight for `idle`, stdin is closed; then SIGTERM and SIGKILL after `graces.close` each, as Claude's `run`. When stdout ends, every receiver gets `Gone { detail }` once, pending calls fail, and `is_alive()` turns false.

- [ ] **Step 1: Write the failing tests** in `codex_server.rs` (they reach `Server` through a `#[doc(hidden)] pub fn CodexAdapter::server_for_tests(&self)` that returns a `pub` test façade with `open`/`call`):

```rust
#[tokio::test]
async fn two_threads_on_one_process() // open thread/start twice → "thr-1", "thr-2"; codex_processes(&log) == 1; a notification sent by the fake for thr-2 reaches only the second receiver
#[tokio::test]
async fn a_dead_server_ends_every_session() // dies.json exits 3 with stderr "boom" after both opens; each receiver gets exactly one Gone { detail } containing "boom"; a later call is Err; server() afterwards spawns a second process (codex_processes == 2)
#[tokio::test]
async fn idle_server_closes() // open, drop_thread, wait 300 ms + GRACE: the log has {"eof": true}; a thread/unsubscribe request was sent first
#[tokio::test]
async fn missing_program_is_said_plainly() // CodexAdapter::new("no-such-codex".into()).server() → Err containing "didn't find"
#[tokio::test]
async fn initialize_comes_first() // codex_requests(&log)[0]["method"] == "initialize", clientInfo.name "kapelle", optOutNotificationMethods contains "remoteControl/status/changed"; then an "initialized" notification
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test codex_server`. Expected: compile failure (no `CodexAdapter`).
- [ ] **Step 3: Implement `server.rs` and the adapter skeleton.** One tokio task owns the child: `select!` over stdout lines, a command channel (call/open/notify/respond/drop), and the idle deadline; ids are integers from 1; responses are matched to pending `oneshot`s.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit**

```bash
git add crates/core/src/agent crates/core/tests/fake_codex.py crates/core/tests/scenarios/codex crates/core/tests/common/mod.rs crates/core/tests/codex_server.rs
git commit -m "Codex: one shared app-server, its threads routed by id"
```

---

### Task 4: Codex sessions

**Files:**
- Create: `crates/core/src/agent/codex/wire.rs` (pure: params and translation, unit-tested on the fixtures)
- Create: `crates/core/src/agent/codex/session.rs` (one task per Kapelle session)
- Modify: `crates/core/src/agent/codex/mod.rs` (`start`)
- Test: unit tests in `wire.rs`; `crates/core/tests/codex_adapter.rs`; scenarios `codex/turn.json`, `codex/approval.json`, `codex/stop.json`, `codex/failed.json`, `codex/missing.json`, `codex/resume.json`

**Interfaces:**
- Consumes: `Server::open/call/respond/drop_thread`, `FromServer` (Task 3); `SessionSpec`, `AgentEvent`, `SessionCommand`, `Answer`, `KAPELLE_PROMPT` (`agent::claude`).
- Produces in `wire.rs`:
  - `pub fn policy(mode: PermissionMode) -> (&'static str, &'static str)` — `(approvalPolicy, sandbox)` per Global Constraints.
  - `pub fn thread_params(spec: &SessionSpec) -> Value` — `cwd`, `model`, policy, `developerInstructions`, `config` (Global Constraints); plus `threadId` when `spec.resume` is set, `excludeTurns: true` on resume.
  - `pub fn open_method(spec: &SessionSpec) -> &'static str` — `thread/start`, `thread/resume`, or `thread/fork` (`spec.fork`).
  - `pub fn turn_params(thread: &str, text: &str, images: &[PastedImage]) -> Value` — `input`: `{type:"text", text, text_elements: []}` then each image as `{type:"image", url:"data:<media_type>;base64,<data>"}`.
  - `pub fn is_missing(error: &RpcError) -> bool`
  - `pub struct Translator` with `pub fn new() -> Translator`, `pub fn notification(&mut self, method: &str, params: &Value) -> Vec<AgentEvent>`, `pub fn request(&mut self, id: &Value, method: &str, params: &Value) -> Vec<AgentEvent>`, `pub fn answer(&mut self, request: &str, answer: &Answer) -> Option<Reply>`, `pub fn turn(&self) -> Option<&str>`.
  - `pub struct Reply { pub id: Value, pub result: Value, pub steer: Option<String> }` — `steer`: a deny message to send with `turn/steer` after the decline.
  - Mapping (from the note's item table): `turn/started` → `TurnStarted` and remembers the turn id; `item/started|completed` → `ItemStarted`/`ItemUpdated` keyed by `item.id` (`userMessage` skipped); `item/agentMessage/delta` and reasoning summary deltas → `TextDelta`; `commandExecution` → Command, or FileRead/Search when its only `commandActions` entry is `read`/`search`/`listFiles`, input = the raw command, output = `aggregatedOutput` (cut at `MAX_OUTPUT_BYTES`), Failed when `declined` or exit code ≠ 0; `fileChange` → FileChange, title = the path(s), `added`/`removed` counted from `+`/`-` lines of each `diff` (an `add`'s whole text counts as added); `mcpToolCall`, `dynamicToolCall` → Other titled `server.tool`; `webSearch` → Web; `imageView` → FileRead; `collabAgentToolCall` → Subagent; `contextCompaction` → notice "Codex compacted the conversation."; `warning`, `model/rerouted`, and `error` with `willRetry: true` → notices; `thread/tokenUsage/updated` → `Context { used: last.inputTokens + last.outputTokens, window: modelContextWindow }`; `turn/completed` → `TurnFinished` (`completed` → Completed, `interrupted` → Stopped, `failed` → `Failed(error.message)`); `serverRequest/resolved` for a request Kapelle didn't answer → `ItemUpdated` with the Approval Cancelled. Unknown methods and item types: nothing.
  - Requests: `item/commandExecution/requestApproval` and `item/fileChange/requestApproval` → `ApprovalAsked { key: "approval-<id>", body: Approval { request: <id as JSON text>, tool: "Bash" | "Edit", summary: <command> | <paths>, state: Pending }, input }`; `item/permissions/requestApproval`, `mcpServer/elicitation/request`, `item/tool/requestUserInput` → answered at once by the session (decline / `{"action":"decline"}` / empty answers) with a notice "Codex asked for something Kapelle can't answer yet (<method>); it was declined."
  - Answers: `Allow` → `{"decision":"accept"}`; `Deny { message }` → `{"decision":"decline"}`, `steer = Some(message)` when not empty.
- Produces in `session.rs`: `pub(super) fn spawn(server: Server, spec: SessionSpec, commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces)`:
  - Opens the thread (`open_method`, `thread_params`); sends `SessionStarted { session: thread.id }`. Commands that arrive before the open answers wait, in order.
  - `is_missing` → `SessionMissing`, then `Exited { detail: "" }`. Any other open error → `Exited { detail: <message> }`.
  - `User` → `turn/start` (`turn_params`); `Stop` → `turn/interrupt { threadId, turnId }`, and if no `TurnFinished` within `graces.stop`, `TurnFinished { Stopped }` is sent by the session itself; `Answer` → `respond`, then `turn/steer { threadId, input: [text], expectedTurnId }` when `steer`; `Close` (or the handle dropped) → `drop_thread`, then `Exited { detail: "" }`; `Gone` → `Exited { detail }`. Exactly one `Exited`, always last.

- [ ] **Step 1: Write the failing unit tests in `wire.rs`** (fixtures read with `include_str!("../../../tests/fixtures/codex/<name>.jsonl")`):

```rust
#[test] fn policies() // FullAccess → ("never","danger-full-access"); Ask and AcceptEdits → ("untrusted","danger-full-access")
#[test] fn thread_params_carry_the_instructions() // config.project_doc_fallback_filenames == ["CLAUDE.md"]; developerInstructions == KAPELLE_PROMPT; effort "high" → config.model_reasoning_effort "high"; resume → threadId + excludeTurns true; open_method for resume+fork == "thread/fork"
#[test] fn turn_params_send_images_as_data_urls() // png() → input[1] == {"type":"image","url":"data:image/png;base64,<PNG_BASE64>"}
#[test] fn a_turn_becomes_events() // turn.jsonl: TurnStarted first; a streamed AssistantMessage ends not streaming with the full text; a Command row with output and Done; a FileChange row with added/removed; one Context; last TurnFinished Completed
#[test] fn failures_and_retries() // failed.jsonl: the willRetry error is a Notice; TurnFinished Failed("<the message>")
#[test] fn an_approval_and_its_answers() // approval.jsonl: ApprovalAsked with tool "Bash"; Allow → result {"decision":"accept"}; Deny{"not there"} → decline + steer Some("not there"); Deny{""} → steer None
#[test] fn missing_is_recognised() // RpcError from missing.jsonl → is_missing; "invalid session id: …" → not
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core codex::wire`. Expected: FAIL (not defined).
- [ ] **Step 3: Implement `wire.rs`.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Write the failing adapter tests** in `codex_adapter.rs`:

```rust
#[tokio::test] async fn a_turn_streams_and_ends() // turn.json: SessionStarted{"thr-1"}, final text as in the fixture, TurnFinished Completed; Close → Exited last, nothing after
#[tokio::test] async fn two_threads_share_one_process() // two sessions; Stop on the first mid-turn (stop.json) → its TurnFinished Stopped; the second's turn still completes; codex_processes == 1; no event of one in the other's channel
#[tokio::test] async fn stop_unanswered_ends_the_turn_anyway() // the fake ignores turn/interrupt: TurnFinished Stopped within GRACE * 2
#[tokio::test] async fn approval_deny_steers_the_message() // approval.json: answer Deny{"use the other file"}; requests contain the decline response and then turn/steer with that text
#[tokio::test] async fn missing_thread_hands_back_the_message() // resume of an unknown id with a User sent before the error: events are exactly [SessionMissing, Exited]; no turn/start was sent
#[tokio::test] async fn resume_and_fork_use_their_methods() // resume.json: spec.resume=Some("thr-9") → thread/resume threadId "thr-9"; with fork → thread/fork
```

- [ ] **Step 6: Run** `cargo test -p kapelle-core --test codex_adapter`. Expected: FAIL.
- [ ] **Step 7: Implement `session.rs` and `CodexAdapter::start`** (gets `self.server()?`, spawns the session task, returns `SessionHandle`).
- [ ] **Step 8: Run** the same. Expected: PASS.
- [ ] **Step 9: Commit**

```bash
git add crates/core/src/agent/codex crates/core/tests/codex_adapter.rs crates/core/tests/scenarios/codex
git commit -m "Codex: sessions on the shared app-server"
```

---

### Task 5: Models, account, skills and titles

**Files:**
- Modify: `crates/core/src/agent/codex/mod.rs` (`describe`, `commands`, `generate_text`), `wire.rs` (`models`, `account`, `skills`, `title_params`)
- Test: `wire.rs` unit tests; `crates/core/tests/codex_adapter.rs`; scenarios `codex/describe.json`, `codex/logged_out.json`, `codex/title.json`

**Interfaces:**
- Produces in `wire.rs`:
  - `pub fn models(reply: &Value) -> Vec<ModelInfo>` — not `hidden`; `id`, `name = displayName`, `description`; one option `ModelOption { id: "effort", name: "Effort", values: supportedReasoningEfforts[].reasoningEffort, default: defaultReasoningEffort }`; the `isDefault` model first.
  - `pub fn account(reply: &Value) -> Result<String, AgentError>` — `chatgpt` → its `email`; `apiKey` → "API key"; other types → their `type`; `null` → `Err("not signed in; run `codex login`")`.
  - `pub fn skills(reply: &Value) -> Vec<SlashCommand>` — enabled skills of the folder: `name` = the skill's name, `description` = `shortDescription` or `description`, `argument_hint` empty. (How the composer inserts them stays as for Claude's commands.)
  - `pub fn title_params(cwd: &Path, request: &TextRequest) -> Value` — `thread/start` params: `ephemeral: true`, `model`, `approvalPolicy "never"`, `sandbox "read-only"`, `baseInstructions = request.instructions`, `config` as the note's "One-off text" section (shell, view_image, multi_agent, apps off; `web_search "disabled"`; `project_doc_max_bytes 0`).
- `describe()`: `account/read` then `model/list` (all pages) on the shared server. `commands(cwd)`: `skills/list {cwds: [cwd]}`. `generate_text(request)`: `title_params` in the scratch folder, `turn/start` with `effort: "low"` and `request.input`, the completed `agentMessage` text trimmed, then unsubscribe; an empty or failed turn is an `AgentError`.

- [ ] **Step 1: Write the failing tests**:

```rust
// wire.rs
#[test] fn models_from_the_list() // models.jsonl: no hidden ones; first isDefault; effort values and default as listed
#[test] fn accounts() // chatgpt → "user@example.com"; {"account":null,"requiresOpenaiAuth":true} → Err mentioning "codex login"; apiKey → "API key"
#[test] fn skills_as_commands() // skills.jsonl → names and descriptions, disabled ones left out
// codex_adapter.rs
#[tokio::test] async fn describe_lists_account_and_models() // describe.json
#[tokio::test] async fn not_signed_in() // logged_out.json: describe() is Err with "codex login"
#[tokio::test] async fn a_title() // title.json: generate_text → "Prune the hedge"; the thread/start request has ephemeral true and baseInstructions == the request's instructions
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core codex`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "Codex: models, account, skills and titles"` (with the files above).

---

### Task 6: Codex in Kapelle

**Files:**
- Modify: `crates/core/src/config.rs` (`codex_path: Option<PathBuf>`, default `None`; test)
- Modify: `crates/app/src/main.rs` (`--codex <path>` in `Args` and the help text; adapters `[Claude, Codex]`; Codex's `idle` from `idle_close_minutes`)
- Modify: `crates/core/tests/common/mod.rs` (`Harness` gets the fake Codex too: `Harness::with_codex(claude_scenario, codex_scenario)`; the plain constructors keep only Claude so existing tests are untouched)
- Modify: `README.md` ("What works": Codex threads; `--codex`; "Not there yet" loses Codex)
- Test: `crates/core/tests/service_codex.rs`; `crates/app/src/ui.rs` (`a_codex_chat_from_t3_is_read_only` becomes `a_codex_chat_from_t3_can_be_carried_on` when Codex is among the providers, and stays read-only when it isn't)

**Interfaces:**
- Consumes: `CodexAdapter` (Tasks 3–5).
- Produces: `Config.codex_path`; `Harness::with_codex(claude: &str, codex: &str) -> Harness` and `Harness::codex_log(&self) -> PathBuf`.

- [ ] **Step 1: Write the failing service tests** in `service_codex.rs`:

```rust
#[test] fn a_codex_thread_end_to_end() // Send with ModelChoice{provider:"codex", model:"gpt-6-luna", effort:"low"}: the reply shows, the thread's session == "thr-1", a title is generated by a codex title model when set
#[test] fn codex_thread_resumes_after_the_server_died() // dies mid-idle; next Send → a second process, thread/resume with "thr-1"
#[test] fn codex_missing_keeps_the_message() // codex adapter on a missing program: Event::SendFailed carries the text back
#[test] fn imported_codex_chat_carries_on() // a thread imported with provider "codex", session "thr-7", fork_session true → thread/fork threadId "thr-7"
#[test] fn codex_is_listed_with_its_models() // Event::Providers has "codex" with account "user@example.com" and the fixture's models; permissionModes [fullAccess, ask]
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_codex`. Expected: FAIL.
- [ ] **Step 3: Implement** the config field, main's flag and adapter list, the harness constructor.
- [ ] **Step 4: Run** `cargo test -p kapelle-core --test service_codex && cargo test -p kapelle`. Expected: PASS (including the ui.rs test).
- [ ] **Step 5: Commit** `git commit -m "Codex: in the service and the window; --codex"` (with the files above).

---

### Task 7: Switching a thread's agent

**Files:**
- Modify: `crates/core/src/model.rs` (`Thread.switched`, `AgentSwitch`)
- Modify: `crates/core/src/service/turns.rs` (`set_thread_options`, `hand_over`, `start_session`)
- Modify: `crates/core/src/service/handover.rs` (`history` takes the speaker; notices by agent)
- Modify: `crates/core/src/service/lifetime.rs` (`LOST` and `HANDED_LOST` name the agent's program)
- Modify: `crates/app/src/qml/ModelPicker.qml` (every provider pickable at any time)
- Test: `crates/core/tests/service_codex.rs`; `handover.rs` unit tests

**Interfaces:**
- Produces:
  - `pub struct AgentSwitch { pub at: Ts, pub from: String, #[serde(default)] pub handed: bool }` (camelCase, Serialize/Deserialize/Clone/Debug/PartialEq); `Thread.switched: Vec<AgentSwitch>` with `#[serde(default, skip_serializing_if = "Vec::is_empty")]`.
  - `pub(super) fn handover::history(items: &[Item], speaker: &dyn Fn(Ts) -> String) -> Option<String>` — an assistant line is `"<speaker(item.created_at)>: <text>"`; a question is "<speaker> asked: …".
  - `pub(super) fn handover::speaker(thread: &Thread, at: Ts) -> &str` — the provider that spoke at `at`: the `from` of the first switch with `switch.at > at`, else `thread.provider`. The service maps it to the adapter's `name()` (an unknown provider: the id).
  - `pub(super) fn handover::program(provider: &str) -> &str` — `"claude"` → "Claude Code", `"codex"` → "Codex", else the id; used in `LOST` and `HANDED_LOST`, which become functions of it.
  - `set_thread_options` with another provider on a thread that has a session: pushes `AgentSwitch { at: now, from: <old>, handed: false }`, clears `session` and `fork_session`, closes the live session (as an idle close does), and if the new adapter's `permission_modes()` lacks the mode picked, stores `Ask`. `send` does the same mapping for a new thread (the default mode may be Accept edits).
  - `hand_over`: when the newest switch isn't `handed`, the notice is "<new name> took over from <old name> and was given the thread's history." (instead of `HANDED`), and the switch becomes `handed`.
  - `ModelPicker.qml`: the `other` property and its "start a new thread to switch provider" text go; items are enabled when `!header && available`.

- [ ] **Step 1: Write the failing tests**:

```rust
// handover.rs
#[test] fn speakers_by_time() // switched [{at:10, from:"claude"}], provider "codex": speaker at 5 = "claude", at 15 = "codex"
#[test] fn history_names_each_speaker() // items claude(at 5) "one", codex(at 15) "two" → "Claude: one" … "Codex: two"
// service_codex.rs
#[test] fn switching_to_codex_hands_the_history() // a Claude thread with a reply; SetThreadOptions to codex; Send → codex turn/start text starts with "<thread-history>" and contains "Claude: <reply>"; notice "Codex took over from Claude and was given the thread's history."; thread.switched.len() == 1 and handed
#[test] fn switching_twice_labels_each_speaker() // Claude → Codex → Claude: the third session's history has "Claude: …" then "Codex: …"; a new Claude session (no --resume)
#[test] fn accept_edits_becomes_ask_on_codex() // a Claude thread in AcceptEdits switched to codex → permission_mode Ask; thread/start approvalPolicy "untrusted"
#[test] fn a_lost_codex_thread_says_codex() // missing.json on resume → notice "Codex no longer had this conversation; Kapelle gave the agent the thread's history."
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core handover && cargo test -p kapelle-core --test service_codex`. Expected: FAIL.
- [ ] **Step 3: Implement** (model, handover, turns, lifetime, the picker).
- [ ] **Step 4: Run** `cargo test -p kapelle-core && tools/qml-tests.sh && tools/check-qml-text.py`. Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "Threads: switch agents at any time; history names who spoke"` (with the files above).

---

### Task 8: A live Codex turn

**Files:**
- Modify: `crates/core/tests/live.rs` (a second ignored test)
- Modify: `crates/core/src/agent/codex/wire.rs` (only as the live turn shows), `docs/research/codex-0.172.0-app-server.md` ("Only a live turn can confirm" answered)

**Interfaces:**
- Consumes: `Harness::with_codex` (Task 6).

- [ ] **Step 1: Write `a_real_codex_turn`** (ignored, `KAPELLE_LIVE=1`): real `codex`, a temporary project with `notes.txt`, the cheapest listed model that runs in code mode, effort low, prompt "Run `cat notes.txt`, then change its first line to `done`. Reply with one word." Assert: the turn completes; at least one Command row and one FileChange row exist; `notes.txt` begins with `done`; a Context event came.
- [ ] **Step 2: Ask the user before running it** (it costs a few cents on their Codex account), then run `KAPELLE_LIVE=1 cargo test -p kapelle-core --test live a_real_codex_turn -- --ignored --nocapture`, saving the app-server traffic (`RUST_LOG=kapelle_core::agent::codex=debug`).
- [ ] **Step 3: If code-mode calls didn't arrive as their own items**, map the `exec` call as one row (Other, its code as input, its output) per the spec, add a unit test from the saved traffic (scrubbed into `fixtures/codex/live-code-mode.jsonl`), and re-run Step 2 after asking again.
- [ ] **Step 4: Record what the turn showed** in the research note.
- [ ] **Step 5: Commit** `git commit -m "Codex: a live turn, and what it showed"` (with the files above).
