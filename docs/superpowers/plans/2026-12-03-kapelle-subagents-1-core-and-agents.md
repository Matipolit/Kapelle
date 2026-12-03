# Subagents across providers, part 1: the tools and the agents — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An agent of any provider (Claude, Codex, Antigravity) can hand a task to an agent of any provider through Kapelle's `kapelle` MCP server, keep working, wait for it, cancel it, and be told when it ends.

**Architecture:** A task is an ordinary thread with a link to its parent (`Thread.task`). The `kapelle` MCP server, today only for projects on another machine, is given to every session; its five task tools are answered by the service itself (`service/tasks.rs`), not sent over a link. Each adapter hands its session the same bridge (`kapelle --mcp-bridge <socket> <token>`) in its own protocol's form.

**Tech Stack:** Rust (tokio, serde_json), the existing `kapelle-core` service and its fake agents (`tests/fake_claude.py`, `tests/fake_codex.py`).

**Spec:** `docs/superpowers/specs/2026-12-03-kapelle-subagents-across-providers-design.md`, which builds the "Handoffs" section of `docs/superpowers/specs/2026-11-30-kapelle-codex-design.md` (lines 233–281). Read both.

**After this plan:** part 2 (the window: the task's row in its parent, the running-work strip, the link back, tasks left out of the sidebar, a parent counting as working or needing the user while its task does, the task text headed with the parent agent's name) is planned once this lands, as the Codex plans were. Until then a task shows in the sidebar as a thread of its project, so it never runs unseen.

**Projects on another machine:** the user wants them provider-agnostic too. This plan doesn't special-case them: `usable` follows each adapter's `works_on_other_machines()`, so an agent can be given a task there from the day it works there. Teaching Codex and Antigravity to work there is the spec's steps 4 and 5, with plans of their own.

## Global Constraints

- Never run `cargo fmt`; match the surrounding code by hand (long lines, doc comments in the repo's voice).
- Rust worktrees share one `target/` (see `~/.claude/CLAUDE.md`); never `cargo clean`.
- No database format change: `SCHEMA_VERSION` stays 1. New stored fields are `#[serde(default, skip_serializing_if = …)]`.
- Tool names, verbatim: `agents`, `delegate_task`, `task_status`, `task_wait`, `task_cancel`.
- `delegate_task {title, task, agent?, model?, effort?}`: agent, model and effort default to the calling thread's; the permission mode is always the parent's (downgraded to Ask when the task's agent lacks it, as `set_thread_options` does).
- `task_wait {tasks, timeout_seconds?}`: at most 30 minutes (`1800`); the default is the most.
- Task states, verbatim: `running`, `needs the user`, `done`, `failed`, `stopped`.
- None of the five tools asks the user, in any permission mode.
- Tasks get no task tools (no tasks handing off further tasks).
- A task runs in its parent's project and folder.
- Kapelle sends nothing anywhere itself; a failed task leaves its thread readable and resumable.
- Work on a branch `subagents-across-providers`, not `main`. The version is bumped at the merge, not here (it is a patch: an older Kapelle ignores the new field).

## Review Focus

1. **A parent that waits on a task that needs the user.** `task_wait` must return when every named task has ended *or needs the user*, saying so; otherwise the parent waits 30 minutes for an approval nobody was told to give. (Test in Task 6.)
2. **A task id that isn't the caller's.** `task_status`, `task_wait` and `task_cancel` given an id that is unknown, malformed, or another thread's task answer with an error naming the id; they never touch that thread. (Test in Task 5.)
3. **Delegating to an agent that can't work here.** Not installed or not signed in (`ProviderInfo.available == false`), unknown agent or model name, or a project on another machine with an agent whose `works_on_other_machines()` is false: an error result with the reason, and no thread is left behind. (Test in Task 4.)
4. **Kapelle quits or the parent is deleted while tasks run.** After a restart a task that was running is `stopped` and its parent holds a note saying so; deleting a parent deletes its tasks and stops their agents. (Tests in Task 7.)
5. **The parent's session ended before its task did** (idle close, or the user stopped it). The end-of-task note still reaches the parent as a queued note, and starts its agent as a job note does. (Test in Task 7.)

---

### Task 1: A thread can be a task

**Files:**
- Modify: `crates/core/src/model.rs` (the `Thread` struct at `:134`, its test helper `thread_at` at `:500`)
- Modify: every `Thread { … }` literal (`crates/core/src/service/turns.rs:219`, `crates/app/src/ui.rs` tests, `crates/core/src/service/import.rs`, `crates/core/src/protocol.rs` tests; the compiler lists them)

**Interfaces:**
- Produces:
  ```rust
  /// model.rs
  pub struct TaskLink { pub parent: Id, pub title: String, pub item: Option<Id>, pub ended: Option<TaskEnd>, pub told: bool }
  pub enum TaskEnd { Done, Failed, Stopped }   // serde camelCase: "done" | "failed" | "stopped"
  pub struct Thread { …, pub task: Option<TaskLink> }
  ```
  `item`: the parent's tool-call item that started it, once known. `ended`: how its last turn ended; `None` while it runs. `told`: the parent has been told of that end (by a note or by a tool's answer).

- [ ] **Step 1: Write the failing test** in `model.rs`'s tests:

```rust
#[test]
fn a_thread_without_a_task_is_stored_as_before() {
    let plain = thread_at(0);
    let stored = serde_json::to_value(&plain).unwrap();
    assert!(stored.get("task").is_none());
    assert_eq!(serde_json::from_value::<Thread>(stored).unwrap(), plain);
    let task = Thread { task: Some(TaskLink { parent: plain.id, title: "t".into(), item: None, ended: Some(TaskEnd::Done), told: false }), ..thread_at(0) };
    let stored = serde_json::to_value(&task).unwrap();
    assert_eq!(stored["task"]["ended"], "done");
    assert_eq!(serde_json::from_value::<Thread>(stored).unwrap(), task);
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib model::` — fails to compile (`TaskLink` unknown).
- [ ] **Step 3: Add the types and the field** (`#[serde(default, skip_serializing_if = "Option::is_none")]` on `task`, `#[serde(default)]` on `item`, `ended`, `told`), and `task: None` in every literal.
- [ ] **Step 4: Run** `cargo test -p kapelle-core -p kapelle` — all pass.
- [ ] **Step 5: Commit** `Tasks: a thread can be another thread's task`.

### Task 2: The server offers each connection its tools

**Files:**
- Create: `crates/core/src/tools/task_schemas.json` (beside `schemas.json`)
- Modify: `crates/core/src/mcp.rs` (`TOOLS` `:51`, `connection` `:141`, `message` `:209-215`, `call` `:220`)
- Modify: `crates/core/src/service/mod.rs` (`Internal` `:187`, the `McpHello` arm `:452`)
- Test: `crates/core/tests/service_tasks.rs` (new; copy `Client` and `thread_in` from `tests/service_mcp.rs:26-89`)

**Interfaces:**
- Produces:
  ```rust
  /// mcp.rs: what a session's connection is offered.
  #[derive(Clone, Copy, Debug, PartialEq, Default)]
  pub(crate) struct Offer { pub pc: bool, pub tasks: bool }
  /// service/mod.rs
  Internal::McpHello { token: String, reply: oneshot::Sender<Option<mcp::Offer>> }   // None: no session has the token
  Internal::TaskTool { token: String, name: String, input: Value, reply: oneshot::Sender<Result<String, String>> }
  /// service/tasks.rs (created empty here, filled in Tasks 3–7)
  impl Service { pub(super) fn offer(&self, thread: Id) -> mcp::Offer; pub(super) fn task_tool(&mut self, token: &str, name: &str, input: Value, reply: oneshot::Sender<Result<String, String>>) }
  ```
  `offer`: `pc` = the thread's project is on another machine; `tasks` = the thread is not itself a task (`thread.task.is_none()`).
- `task_schemas.json`: five tools in the shape of `schemas.json` (`name`, `description`, `inputSchema`). `task_status.tasks` optional array of strings; `task_wait.tasks` required array, `timeout_seconds` optional integer 1–1800; `task_cancel.tasks` required array; `delegate_task` requires `title` and `task`. The descriptions tell the agent: a task runs on its own in this project's folder, with another agent if asked; call `agents` to see which; carry on meanwhile and `task_wait` when its result is needed; you are told when a task ends that you weren't waiting for.

- [ ] **Step 1: Write the failing tests** in `service_tasks.rs`:

```rust
#[test]
fn a_local_thread_is_offered_the_task_tools_only() {
    let h = Harness::new("turn");
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["agents", "delegate_task", "task_status", "task_wait", "task_cancel"]);
    // A tool it isn't offered is unknown to it.
    assert_eq!(client.call(3, "Read", json!({ "file_path": "a" }))["error"]["code"], -32602);
}
```
and, in `service_mcp.rs`, extend `mcp_initialize_and_list` to expect the nine PC tools followed by the five task tools for a PC thread.

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_tasks` — fails (nine tools listed).
- [ ] **Step 3: Implement.** `connection` keeps the `Offer` from `McpHello`; `tools/list` and `call` use the offered tools only; a task tool's call sends `Internal::TaskTool` and answers `{content:[{type:"text",text}], isError}` from the reply (`Err` → `tool_error`). `Service::task_tool` answers `Err("Not built yet.")` for now. Update the module doc of `mcp.rs` (it is no longer only for other machines).
- [ ] **Step 4: Run** `cargo test -p kapelle-core --test service_tasks --test service_mcp` — pass. `mcp_call_in_a_local_project_is_an_error` now gets "Unknown tool"; change its assertion to that.
- [ ] **Step 5: Commit** `Tasks: the kapelle server offers each session its tools`.

### Task 3: `agents`

**Files:**
- Modify: `crates/core/src/service/tasks.rs`, `crates/core/src/service/mod.rs` (`mod tasks;`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Produces: `fn usable(&self, provider: &ProviderInfo, project: &Project) -> Result<(), String>` in `tasks.rs`: `Err(info.problem)` when not available, `Err("<Name> doesn't work in projects on another machine yet.")` when the project is remote and the adapter's `works_on_other_machines()` is false. Used by Task 4.

- [ ] **Step 1: Write the failing test** (`Harness::with_codex("turn", "turn")` gives Claude and Codex; look at `tests/service_codex.rs:1-40` for a thread made with it):

```rust
#[test]
fn agents_lists_who_can_be_given_a_task() {
    let h = Harness::with_codex("turn", "turn");
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let text = text_of(&client.call(2, "agents", json!({})));
    // The caller's own agent, model and effort first; then each agent's id, name, models and efforts.
    assert!(text.starts_with("You are claude (Claude), model default, effort high."), "{text}");
    assert!(text.contains("- claude (Claude):") && text.contains("- codex (Codex):"), "{text}");
}
```
(`text_of`: `result.content[0].text` of a call's answer, asserting `isError` is false; add `error_of` for the opposite.)

- [ ] **Step 2: Run** — fails with "Not built yet.".
- [ ] **Step 3: Implement** `agents` in `task_tool`: one line for the caller from `thread.model`, then one line per provider that is `usable`, as `- <id> (<Name>): <model id>[, …]; effort: <values>` from `ProviderInfo.models` (`ModelInfo`/`ModelOption` at `model.rs:459-477`; an option named `effort` gives the efforts).
- [ ] **Step 4: Run** — passes.
- [ ] **Step 5: Commit** `Tasks: agents`.

### Task 4: `delegate_task` starts a task thread

**Files:**
- Modify: `crates/core/src/service/tasks.rs`; `crates/core/src/service/turns.rs` (`send` `:170` makes a thread: lift what `delegate` shares with it into `fn new_thread(&self, id, project: &Project, title, model, permission_mode, now) -> Thread`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Consumes: `usable` (Task 3), `TaskLink` (Task 1), `Service::deliver(thread, text, None)` (`turns.rs:346`), `set_thread_options`' mode downgrade (`turns.rs:805-808`).
- Produces: `fn delegate(&mut self, parent: Id, input: &Value) -> Result<String, String>`; `fn task_line(&self, task: Id) -> String` (the one-line form used by every tool, below).
- The answer, verbatim: ``Task <id> started: "<title>" (<Agent name> · <model id>). It runs on its own. Call task_wait when you need its result; otherwise carry on, and you will be told when it ends.``
- `task_line`, verbatim: ``Task <id> "<title>" (<Agent name> · <model id>): <state>`` then, when the task has used a tool, ``; last tool: <title of its last ToolCall item>``.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn delegate_task_starts_a_thread_of_another_agent() {
    let h = Harness::with_codex("turn", "turn");
    let parent = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(parent));
    client.initialize();
    let text = text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files", "agent": "codex" })));
    assert!(text.starts_with("Task ") && text.contains("started: \"Count files\" (Codex · "), "{text}");
    let id: Id = text.split(' ').nth(1).unwrap().parse().unwrap();
    let task = h.wait_thread(id, |view| view.thread.task.is_some()).thread;
    assert_eq!((task.provider.as_str(), task.project, task.title.as_str()), ("codex", h.project(), "Count files"));
    assert_eq!(task.task.as_ref().unwrap().parent, parent);
    assert_eq!(task.permission_mode, h.thread(parent).permission_mode);
    // Codex was sent the task's text as its first message.
    eventually("codex is given the task", || codex_requests(&h.codex_log()).iter().any(|request| request.to_string().contains("count the files")));
}

#[test]
fn delegate_task_defaults_to_the_parents_agent_and_model() { /* no agent/model/effort → task.model == parent.model */ }

#[test]
fn delegate_task_refuses_what_cant_run() {
    // Each is an error result naming the reason, and leaves no thread behind.
    for (input, said) in [
        (json!({ "title": "t", "task": "x", "agent": "gemini" }), "no agent called `gemini`"),
        (json!({ "title": "t", "task": "x", "agent": "codex", "model": "nope" }), "Codex has no model `nope`"),
        (json!({ "title": "t", "task": "x", "effort": "ultra" }), "no effort `ultra`"),
        (json!({ "title": "", "task": "x" }), "title"),
        (json!({ "title": "t" }), "task"),
    ] { /* error_of(call) contains said; h.sidebar().1.len() == 1 */ }
}

#[test]
fn a_task_is_offered_no_task_tools() { /* connect with h.mcp_token(task id): tools/list is empty for a local task */ }
```
Also one with a PC project (`service_mcp.rs:34 project_on_pc`): `agent: "codex"` is refused with "doesn't work in projects on another machine yet".

- [ ] **Step 2: Run** — fail with "Not built yet.".
- [ ] **Step 3: Implement `delegate`.** Resolve the agent (default the parent's provider), check `usable`, resolve the model (default: the parent's when the agent is the parent's, else that provider's first model) and the effort (default: the parent's when that model offers it, else the model's default option). Make the thread with `new_thread`, `title_source: TitleSource::Manual` if there is such a variant (else the one that stops title generation), `task: Some(TaskLink { parent, title, item: None, ended: None, told: false })`, the parent's `folder` and `profile`. Store it, then `deliver(task, text, None)`; on `Err` remove the thread exactly as `send` does (`turns.rs:276-289`) and answer the error.
- [ ] **Step 4: Run** `cargo test -p kapelle-core --test service_tasks` — pass.
- [ ] **Step 5: Commit** `Tasks: delegate_task`.

### Task 5: How a task ended, `task_status` and `task_cancel`

**Files:**
- Modify: `crates/core/src/service/tasks.rs`; `crates/core/src/service/turns.rs` (`finish_turn` `:692`); `crates/core/src/service/lifetime.rs` (`fail` `:207`, `end_stopped` `:111`, `session_exited` `:169`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Produces:
  ```rust
  enum TaskState { Running, NeedsUser, Done, Failed, Stopped }
  fn task_state(&self, task: Id) -> TaskState   // live.needs_user() → NeedsUser; live.working() → Running; else from task.ended (None → Stopped)
  fn task_ended(&mut self, task: Id, end: TaskEnd)  // sets ended, told = false; Task 6 and 7 hook in here
  fn tasks_of(&self, parent: Id, named: Option<&Value>) -> Result<Vec<Id>, String>  // None: all the parent's
  fn task_report(&self, task: Id) -> String   // task_line, and for an ended one "\nResult:\n<its last top-level AssistantMessage's text>" (or "\nIt said nothing.")
  ```
- A turn that starts in a task thread (`deliver`) clears `ended` (the user can message a task after it ends).
- `tasks_of` errors, verbatim: ``No task `<id>` of this thread.`` for unknown, malformed or someone else's.
- `task_cancel` stops each named running task with `Service::stop` and answers one line each: ``Task <id> "<title>": stopped.`` or ``…: had already ended (<state>).``

- [ ] **Step 1: Write the failing tests:** `task_status_reports_the_result` (scenario `turn`: wait until the task's `ThreadView` is not `turn_running`; status contains `: done` and `Result:\n` with the fake's reply text from `tests/scenarios/turn.json`), `task_status_of_a_running_task` (scenario `slow_turn`: `: running`), `a_failed_task_is_failed` (scenario `dies`), `task_cancel_stops_a_running_task` (scenario `slow_turn`: after cancel, status `: stopped`, and the thread's items end with the notice "Stopped."), `a_task_that_isnt_the_callers_is_refused` (two parents; each of the three tools given the other's task id, `"nope"`, and a random uuid answers ``No task `…` of this thread.``; the other task still runs).
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.** Call `task_ended` where a task thread's turn ends: `finish_turn` (Completed → Done, Stopped → Stopped, Failed → Failed), `fail` (Failed), `end_stopped` (Stopped), and `session_exited` when a turn was running (Failed). `task_status` marks what it reports of ended tasks as `told`.
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — pass.
- [ ] **Step 5: Commit** `Tasks: task_status and task_cancel`.

### Task 6: `task_wait`

**Files:**
- Modify: `crates/core/src/service/tasks.rs`; `crates/core/src/service/mod.rs` (`Service` gets `waits: Vec<tasks::Wait>`; `next_deadline` `:472`, `on_deadline` `:489`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Produces: `struct Wait { parent: Id, tasks: Vec<Id>, until: Instant, reply: oneshot::Sender<Result<String, String>> }`; `fn wait_deadline(&self) -> Option<Instant>`; `fn answer_waits(&mut self, now: Instant)` (called from `task_ended`, from wherever a thread starts to need the user — `agent_event`'s `ApprovalAsked` and Question items — and from `on_deadline`).
- A wait is answered when none of its tasks is `Running` (ended, or needs the user), or at `until`. The answer is each task's `task_report`; a task that needs the user gets the line ``…: needs the user. The user has been asked in its thread; wait again, or carry on.``; at the timeout, a first line ``Waited <n> s; still running: <count>.`` Ended tasks reported are marked `told`.
- A wait whose `reply` is closed (the agent gave up, `reply.is_closed()`) is dropped without marking anything told.
- `timeout_seconds` over 1800 or under 1 is an error result: ``timeout_seconds is from 1 to 1800.``

- [ ] **Step 1: Write the failing tests:** `task_wait_returns_when_the_task_ends` (`slow_turn`; the call returns with `: done` and the result), `task_wait_returns_at_its_timeout` (`hang`, `timeout_seconds: 1`; first line `Waited 1 s; still running: 1.`), `task_wait_returns_when_a_task_needs_the_user` (scenario `approval`; `: needs the user`), `task_wait_on_an_ended_task_returns_at_once`.
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p kapelle-core --test service_tasks` — pass.
- [ ] **Step 5: Commit** `Tasks: task_wait`.

### Task 7: The parent is told; deleting; after a restart

**Files:**
- Modify: `crates/core/src/service/tasks.rs`; `crates/core/src/service/lifetime.rs` (`delete_thread` `:230`); `crates/core/src/service/mod.rs` (`run` `:347`, beside `restore_pc_jobs`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Consumes: `Service::enqueue_note(thread, title, text)` (`queue.rs:80`) — it gives job notes the behaviour the spec asks for (at once if idle, after the turn otherwise, held for a held parent).
- Produces: `fn tell_parent(&mut self, task: Id)`: after `answer_waits`, if the task ended and isn't `told`, `enqueue_note(parent, title, task_report(task))` and set `told`. Title, verbatim: ``task `<title>` ended: <state>``. `fn restore_tasks(&mut self)`.

- [ ] **Step 1: Write the failing tests:**
  - `a_parent_not_waiting_is_told_when_its_task_ends`: parent's own turn is over (`turn`), task ends → the parent thread gets a `JobNote` item titled ``task `Count files` ended: done`` and its agent is sent the note (`user_texts(&h.log())` contains the task's result).
  - `a_parent_that_waited_isnt_told_again`: after `task_wait` answered, no `JobNote`.
  - `a_busy_parent_is_told_after_its_turn`: parent in `slow_turn` → `QueueChanged` holds the note, delivered when the turn ends.
  - `a_parent_whose_session_ended_is_still_told`: `Harness` with a short idle close (see `tests/service_lifetime.rs` for how); the note starts its agent again.
  - `deleting_a_parent_deletes_its_tasks`: `Command::DeleteThread { thread: parent }` → the task is gone from the sidebar and `closed_sessions(&h.log())` counts its session.
  - `after_a_restart_a_running_task_is_stopped_and_its_parent_told`: `hang`; `h.restart()` → the task's `ended == Some(Stopped)`, and the parent's queue holds a held note titled ``task `…` ended: stopped`` (queued messages are held at start, `store.hold_all_queued`).
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.** `restore_tasks`: every task with `ended: None` gets `Stopped`; every ended task not `told` is told (covers a crash between the end and the note). `delete_thread` deletes the thread's tasks first, each as a thread is deleted; a deleted task's waits are answered with ``No task `<id>` of this thread.``
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — pass.
- [ ] **Step 5: Commit** `Tasks: the parent is told when a task ends`.

### Task 8: Every session is handed the server

**Files:**
- Modify: `crates/core/src/agent/mod.rs` (`SessionSpec` `:24`); `crates/core/src/service/turns.rs` (`start_session` `:461-496`); `crates/core/src/service/remote_sessions.rs` (`remote_session` `:95`); `crates/core/src/agent/remote.rs` (`session` `:32`)
- Modify: every `SessionSpec { … }` literal (tests of the three adapters, `tests/adapter.rs`, `tests/codex_adapter.rs`, `tests/live.rs`, `tests/antigravity_live.rs`)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Produces:
  ```rust
  /// agent/mod.rs: the `kapelle` MCP server, for the agent to start as a stdio server named `kapelle`.
  #[derive(Clone, Debug, PartialEq)]
  pub struct Bridge { pub program: PathBuf, pub args: Vec<String> }   // args: ["--mcp-bridge", <socket>, <token>]
  pub struct SessionSpec { …, pub bridge: Option<Bridge>, /// It is offered the task tools: its prompt says so.
      pub tasks: bool }
  pub const TASKS_PROMPT: &str = …;
  ```
  `TASKS_PROMPT` (my wording; one paragraph): "Kapelle gives you the `kapelle` tools `agents`, `delegate_task`, `task_status`, `task_wait` and `task_cancel`: with them you can hand a task to another agent (Claude, Codex or Antigravity, any of their models), which works on its own in this folder in a thread the user can see. Use them when the user asks for another agent or model, or for work that can run beside yours."
- `start_session` sets `bridge` for every session whose `offer(thread)` has anything (`mcp_token_for(thread)`), and `tasks` from the offer. The token is dropped on every start failure, not only a remote one (`turns.rs:491`). `RemoteSession.mcp_config` goes: `remote::session` no longer builds it (Claude builds its JSON from `spec.bridge`, Task 9).

- [ ] **Step 1: Write the failing test:**

```rust
#[test]
fn a_local_session_is_started_with_the_bridge() {
    let h = Harness::new("turn");
    let thread = thread_in(&h, h.project());
    let argv = session_argvs(&h.log()).pop().unwrap();
    let config: Value = serde_json::from_str(&value_after(&argv, "--mcp-config")).unwrap();
    let server = &config["mcpServers"]["kapelle"];
    assert_eq!(server["args"][0], "--mcp-bridge");
    assert_eq!(server["args"][2], h.mcp_token(thread).as_str());
}
```
(this one passes only after Task 9's Claude step; write it here, see it fail, and keep it failing until then).

- [ ] **Step 2: Implement the spec fields and the service side**; all existing tests still pass (`cargo test -p kapelle-core -p kapelle`), the new one still fails.
- [ ] **Step 3: Commit** `Tasks: every session's spec carries the bridge`.

### Task 9: Claude Code starts the server and doesn't ask about it

**Files:**
- Modify: `crates/core/src/agent/claude/mod.rs` (`session_args` `:139-175`), `crates/core/src/agent/claude/wire.rs` (`describe_tool` `:636-651`)
- Modify: `crates/core/src/service/remote_sessions.rs` (`allow_unasked` `:184`) or `turns.rs` where `ApprovalAsked` is handled
- Test: unit tests in `claude/mod.rs` (beside `:458-491`), `claude/wire.rs`; `tests/service_tasks.rs`

**Interfaces:**
- Consumes: `SessionSpec.bridge`, `SessionSpec.tasks`, `TASKS_PROMPT` (Task 8); `agent::remote::TOOL_PREFIX` (`"mcp__kapelle__"`).
- Produces: `pub fn is_task_tool(name: &str) -> bool` in `agent/mod.rs`: `name` without `TOOL_PREFIX` is one of the five. Used by Tasks 10 and 11.
- `--mcp-config` is `{"mcpServers":{"kapelle":{"type":"stdio","command":<program>,"args":<args>}}}` whenever `spec.bridge` is set; `--tools` stays for remote sessions only. The appended prompt gains `\n\n{TASKS_PROMPT}` when `spec.tasks`.
- Rows: `delegate_task` is `ToolKind::Subagent` titled with its `title` input; the other four are `ToolKind::Other` titled by their name.
- An approval asked for a task tool is answered `Answer::Allow` at once in every mode and no Approval item is shown.

- [ ] **Step 1: Write the failing tests:** `session_args` with a bridge and `tasks: true` (the `--mcp-config` value above; the prompt ends with `TASKS_PROMPT`); with `bridge: None`, no `--mcp-config`; `describe_tool("mcp__kapelle__delegate_task", &json!({"title": "Count files", "task": "x"}))` is `(ToolKind::Subagent, "Count files", …)`; a service test with the `approval` scenario's shape for a task tool (add `tests/scenarios/task_approval.json` asking to use `mcp__kapelle__agents`) showing no Approval item and an allow written to the fake's stdin.
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — pass, Task 8's test included.
- [ ] **Step 5: Verify against the real Claude Code** (costs one short turn; ask the user before running): `KAPELLE_LIVE=1 cargo test -p kapelle-core --test live -- --ignored` with a new ignored test `claude_calls_agents` that sends "Call the kapelle agents tool and say what it lists." and asserts a ToolCall item for it and an answer naming Claude.
- [ ] **Step 6: Commit** `Tasks: Claude Code is given the kapelle server in every project`.

### Task 10: Codex starts the server

**Files:**
- Modify: `crates/core/src/agent/codex/wire.rs` (`thread_params` `:35-60`, the `mcpToolCall` arm `:435`), `crates/core/tests/fake_codex.py` only if it rejects unknown config
- Test: unit tests in `codex/wire.rs`; `tests/service_tasks.rs`

**Interfaces:**
- Consumes: `SessionSpec.bridge`, `SessionSpec.tasks`, `TASKS_PROMPT`, `is_task_tool`.
- `thread_params.config.mcp_servers.kapelle` = `{command, args, required: true, default_tools_approval_mode: "auto", tool_timeout_sec: 1900}` (above `task_wait`'s 1800 s), as seen working in `docs/research/codex-0.172.0-app-server.md:612-680`. `developerInstructions` gains `TASKS_PROMPT` when `spec.tasks`.
- An `mcpToolCall` with `server == "kapelle"`: `delegate_task` is a `ToolKind::Subagent` row titled with `arguments.title`; the others `ToolKind::Other`.

- [ ] **Step 1: Write the failing tests:** `thread_params` with a bridge has the `mcp_servers.kapelle` object above and without one has no `mcp_servers`; the item mapping; a service test that a Codex thread's `thread/start` request (`codex_requests`) carries the server with the thread's token.
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — pass.
- [ ] **Step 5: Commit** `Tasks: Codex is given the kapelle server`.

### Task 11: Antigravity starts the server

**Files:**
- Modify: `crates/core/src/agent/antigravity/wire.rs` (`open_params` `:35-45`, `kind_by_name` `:407-416`), `crates/core/src/agent/antigravity/mod.rs` (the session opens at `:189`; the `describe`/`commands` opens at `:144` and `:160` keep `"mcpServers": []`)
- Test: unit tests in `antigravity/wire.rs`

**Interfaces:**
- Consumes: as Task 10.
- `open_params.mcpServers` = `[{"name": "kapelle", "command": <program>, "args": <args>, "env": []}]` when `spec.bridge` is set. Seen on agy 1.5.23: it starts the server at `session/new` and asks `server/discover` (already answered with an error, `tests/service_mcp.rs:257`), `initialize`, `tools/list`.
- The prompt: `open_params` already appends Kapelle's prompt through `_meta` (`wire.rs:37`); `TASKS_PROMPT` joins it when `spec.tasks`.
- A tool call whose name `is_task_tool` after whatever prefix agy gives MCP tools: `delegate_task` → `ToolKind::Subagent`.

- [ ] **Step 1: Write the failing test:** `open_params` with a bridge carries the server above, and `[]` without.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib antigravity` — fails.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — passes.
- [ ] **Step 5: Verify against the real agy** (one short turn; ask the user first): an ignored test in `tests/antigravity_live.rs`, `agy_calls_agents`, sending "Call the kapelle agents tool and say what it lists." Record in the test's comment the exact tool name agy reports for an MCP tool and whether it asks permission (`session/request_permission`); if it asks, answer a task tool's request allowed at once in the adapter, as Task 9 does in the service, and add the unit test for it.
- [ ] **Step 6: Commit** `Tasks: Antigravity is given the kapelle server`.

### Task 12: The parent's row knows its task; docs

**Files:**
- Modify: `crates/core/src/service/turns.rs` (`agent_event`'s `ItemStarted`/`ItemUpdated` arms `:560-660`), `crates/core/src/service/tasks.rs`
- Modify: `README.md:152-153` ("subagents across providers" leaves "Not there yet"; say what there is and that the window's part is to come), `NOTES.md` (a short section: the tools, the bridge for every session, what was seen of each agent)
- Test: `crates/core/tests/service_tasks.rs`

**Interfaces:**
- Produces: `TaskLink.item` set. When a parent's `ToolKind::Subagent` tool-call item finishes with an output that starts with `Task <id> started:` and `<id>` is a task of that thread with `item: None`, the task's `item` is that item's id (part 2 opens the task from that row).

- [ ] **Step 1: Write the failing test:** with a scenario `tests/scenarios/delegates.json` in which the fake Claude reports an `mcp__kapelle__delegate_task` tool use whose result text is filled in by the test (or, simpler, a unit test of `fn task_named(output: &str) -> Option<Id>` plus a service test that calls `delegate_task` over the socket and then feeds the item through the fake): `h.thread(task).task.unwrap().item == Some(<the item's id>)`.
- [ ] **Step 2: Run** — fails.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p kapelle-core -p kapelle` — all pass.
- [ ] **Step 5: Try it for real** (ask the user first; costs a few short turns): start Kapelle with `cargo run`, in a Claude thread send "Use delegate_task to have Codex count the Rust files here, wait for it, and tell me the number." Expect: a Subagent row "…" in the Claude thread, a second thread in the sidebar headed "Codex", and Claude's answer with the number.
- [ ] **Step 6: Commit** `Tasks: the parent's row names its task; README and notes`.
