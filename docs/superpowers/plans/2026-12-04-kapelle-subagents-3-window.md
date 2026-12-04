# Subagents across providers, part 3: one view for every subagent — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every subagent — a Kapelle task handed to any agent, or a provider's own (Claude's Agent tool, Codex's collab agents, Antigravity's `invoke_subagent`) — is one row in its parent's thread that opens a separate view of it, with a way back; tasks leave the sidebar; the parent counts as working or waiting while its subagents do.

**Architecture:** Two kinds of view, one look. A Kapelle task is a thread: its view is that thread, opened from the parent's row, with a "back" to the parent. A native subagent is items of the parent's thread under the call that started it (`Item.parent`): its view is the parent's `ChatView` focused on that call's children, read-only. The window keeps a one-step navigation (`back: Option<Back>`). The service aggregates a parent's state over its tasks and lists running tasks in the parent's running-work strip.

**Tech Stack:** Rust (`kapelle-core` service and `view`, `crates/app/src/ui.rs` cxx-qt bridge), QML (Kirigami), fake agents for tests.

**Spec:** `docs/superpowers/specs/2026-12-03-kapelle-subagents-across-providers-design.md`, section "The window: one view for every subagent". Facts: `docs/research/codex-0.172.0-app-server.md` (`collabAgentToolCall` line ~394, `subAgentActivity` ~395, `parentThreadId` ~180); Antigravity, seen 2026-12-04 on agy 1.5.23: a subagent is one tool call `invoke_subagent` with `rawInput {Prompt, Role, TypeName}`, kind `other`, `in_progress` then `completed`, no content and no inner steps reported.

## Global Constraints

- Never `cargo fmt`; match surroundings by hand. `CARGO_BUILD_JOBS=4`, one cargo at a time. No database format change.
- The subagent row looks the same for every kind: its title, the agent (and model when known), its state (`running`, `needs the user`, `done`, `failed`, `stopped`) and its last tool.
- A native subagent's view is read-only; the composer says why instead of disappearing (`This subagent belongs to <Agent>'s conversation; write to <parent title> instead.`). A task's view takes messages as any thread.
- Tasks are not in the sidebar, in its counts, nor in the remembered open thread (a remembered task opens its parent).
- Live tests are `#[ignore]`d; implementers never run them.

## Review Focus

1. **The parent's thread events keep flowing while a native subagent's view is shown** (it is the same open thread); new children appear in the view live; going back restores the parent's rows where they were.
2. **A task deleted, or its parent deleted, while its view is open** → the window shows the parent, or nothing, never a dead view.
3. **Codex child-thread approvals** reach the user as the parent's approvals and their answer reaches the child thread; nothing is refused as "no such thread" any more.
4. **A parent with a task that needs the user** shows "Waiting for you" in the sidebar and title bar, and stops doing so when answered.
5. **Rows of a native subagent's children no longer appear inside the parent**, but copying or searching the parent still finds nothing missing that was a parent's own row.

---

### Task 1: The service: a parent's state and strip include its tasks

**Files:** `crates/core/src/service/{mod.rs,tasks.rs,turns.rs}`, `crates/core/src/model.rs` (`BackgroundTask`), `crates/core/src/protocol.rs` (`ThreadView`), tests in `crates/core/tests/service_tasks.rs`.

**Interfaces:**
- `ThreadView.state`/`needs_user` of a parent: working while any of its tasks is `Running` or `NeedsUser`, needing the user while any is `NeedsUser` (as well as by itself). Mark the parent's sidebar dirty when a task's state changes.
- `Event::Background { thread: parent }` lists each running or waiting task as a `BackgroundTask { kind: "task", id: <task id>, agent: <agent name · model>, description: <title>, item: <TaskLink.item>, last_tool, started_at }` beside the agent's own; sent again when a task starts, changes state, uses a tool, or ends.
- `ThreadView` gains nothing new: the window reads `thread.task` for the link.

- [ ] Failing tests: a parent whose turn ended but whose Codex task hangs is `Working`; a task waiting on an approval makes the parent `needs_user`; the parent's `Background` lists the task with kind `task` and its title, and drops it when the task ends. Then implement; full suite; commit `Subagents: a parent works while its tasks do`.

### Task 2: The sidebar leaves tasks out

**Files:** `crates/core/src/view.rs` (`in_profile`, `sidebar`, `waiting_by_profile`, `quit_question`), `crates/app/src/ui.rs` (`refresh_sidebar`, the working/waiting counts, `UiState.open_threads` restore), tests in `view.rs` and `ui.rs`.

**Interfaces:** `pub fn is_task(view: &ThreadView) -> bool` in `view`; every list and count skips tasks. A remembered open thread that is a task opens its parent instead (or nothing when the parent is gone).

- [ ] Failing tests in `view.rs` (a task in a project isn't a row, isn't counted working or waiting; its parent is) and `ui.rs` (remembered task → parent). Implement; commit `Subagents: tasks leave the sidebar`.

### Task 3: A `ChatView` focused on one subagent

**Files:** `crates/core/src/view.rs`, tests there.

**Interfaces:**
- `ChatView::set_focus(&mut self, focus: Option<Id>) -> Vec<RowOp>`: with `Some(call)`, the rows are the call's children rendered as a thread of their own (depth 0, turn layout and panels as a thread's; a header row from `Speakers` named by the call's subagent type or title), starting with the subagent's prompt (the call's input text) as its first message headed by the parent agent's name. With `None`, the parent's rows.
- In the parent (no focus), a `ToolKind::Subagent` call is one row that does not open to children any more (input/output still openable as for any tool); its `data` carries `{"subagent": true}` so the window can open the view. Children never render inside the parent.
- Items added or changed under the focused call produce ops for the focused view; items elsewhere produce none while focused (and are there when the focus goes).

- [ ] Failing tests: parent rows of a Claude subagent with three children show one row; focusing gives prompt + children rows; a child added while focused is one `Insert`; focus back gives the parent's rows equal to `ChatView::open` of the same items; replaying ops gives `rows()` (as `ops_replayed_on_the_old_rows_give_the_new_rows`). Update tests that expected nested children. Commit `Subagents: a view of one subagent`.

### Task 4: The window opens a subagent's view and goes back

**Files:** `crates/app/src/ui.rs` (navigation, session properties), `crates/app/src/qml/{ChatView.qml,rows/ToolRow.qml,Composer.qml,Main.qml}`, tests in `ui.rs` and `crates/app/tests/qml/`.

**Interfaces:**
- `struct Back { thread: Id, focus: Option<Id> }` held by `Ui`; `Backend.openSubagent(item: String)`: if a task of the open thread has `TaskLink.item == item`, open that task's thread with `back = Some(parent)`; otherwise set the `ChatView` focus to that item with `back = Some(Back { thread: open, focus: None })`. `Backend.goBack()` restores. Opening any thread from the sidebar clears `back`.
- Session properties: `subagentOf` (the parent's title, empty when not in a subagent view), `subagentAgent` (agent name), `subagentReadOnly` (native view). The title bar shows `← <parent title>` (a button calling `goBack`) and `Subagent · <agent>` before the title; the composer in a native view is read-only with the text from Global Constraints.
- `ToolRow` with `subagent: true` opens the view on click (the chevron/expand of children goes); the running-work strip line of a task or native subagent opens its view; a task line has a stop button sending `Command::Stop { thread: task }`.
- Item events for the open thread reach the focused `ChatView` as today.

- [ ] Failing ui tests: opening a linked row opens the task with back; opening an unlinked Subagent row focuses; goBack restores; a deleted task while open falls back to the parent; sidebar open clears back. A QML test that the title bar shows the back button only in a subagent view. Implement; commit `Subagents: their own view in the window`.

### Task 5: A task's view reads like a subagent's

**Files:** `crates/core/src/view.rs` (`Speakers`), `crates/app/src/ui.rs` (`speakers()`).

**Interfaces:** in a task thread, its first `UserMessage` (the task text) is headed with the parent agent's name (`Speakers` gains `first_message: Option<String>`), later ones "You".

- [ ] Failing tests (view + ui); implement; commit `Subagents: the task's first message is its parent's`.

### Task 6: Codex's own subagents

**Files:** `crates/core/src/agent/codex/{server.rs,session.rs,wire.rs}`, fake Codex scenario, tests.

**Interfaces:**
- When Codex reports a thread with `parentThreadId` that is a Kapelle session's thread (`thread/started`), the server routes that child thread's notifications and requests to the parent's session. The session's translator maps the child's items with `parent = <the collabAgentToolCall item whose receiverThreadIds has the child>` (or `subAgentActivity.agentThreadId`); keys are prefixed with the child thread id so they never clash.
- Child requests (approvals) become the parent's `ApprovalAsked`/items under that call; the answer goes back to the child thread's request id.
- `collabAgentToolCall` with `tool: "spawnAgent"` is the Subagent row (title from the prompt's first line, input = prompt); other `tool`s (`wait`, `sendInput`, `closeAgent`, …) are `Other` rows; `agentsStates` feed `AgentEvent::Tasks` (one `AgentTask` per child, `subagent: true`).
- An `#[ignore]`d live test `codex_runs_a_subagent`: asks Codex (effort `ultra` or an explicit request to spawn an agent) to use a subagent to read a file; prints every item with its parent; asserts at least one item has the Subagent call as parent. Don't run it.

- [ ] Failing tests with the fake (a scenario that spawns a child thread with `parentThreadId`, child items, and a child approval); implement; commit `Codex: its own subagents are seen`.

### Task 7: Antigravity's subagents; docs

**Files:** `crates/core/src/agent/antigravity/wire.rs`, `README.md`, `NOTES.md`.

- `invoke_subagent` → `ToolKind::Subagent` titled `<Role>` (else `<TypeName>`, else "Subagent"), input = `Prompt`. Its view shows the prompt and a notice: `Antigravity doesn't report what its subagents do; their answer is in Antigravity's reply.`
- README: how subagents look now (one row, their own view, back; tasks not in the sidebar). NOTES: per provider, what a subagent view can show and why.
- [ ] Failing wire test with the captured shape above; implement; docs; full suite; commit `Antigravity: its subagents as subagents; notes`.
