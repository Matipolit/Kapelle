# Subagents across providers, part 2: every agent on another machine — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Codex and Antigravity work in projects on another machine, as a thread's agent and as a task handed to them, as Claude already does.

**Architecture:** The same shape for all three agents: their own file and shell tools are put aside, the nine `kapelle` tools (already served to every session through the bridge) stand in for them, the remote prompt says where they work. Codex runs PC threads on a second shared `codex app-server` started with a model catalog without `apply_patch`, with its shell tools switched off per thread; Kapelle asks the user about Codex's PC tool calls itself, holding them in its MCP server. Antigravity gets a `.agents/hooks.json` in the stand-in whose `PreToolUse` hook (`kapelle --agy-hook`) denies agy's own tools.

**Tech Stack:** Rust (tokio, serde_json); the fake agents (`crates/core/tests/fake_codex.py`, `fake_claude.py`) and the fake PC (`crates/core/tests/remote_common`).

**Spec:** `docs/superpowers/specs/2026-12-03-kapelle-subagents-across-providers-design.md`, section "Agents on another machine", which builds on the "PC projects" section of `docs/superpowers/specs/2026-11-30-kapelle-codex-design.md` (lines 128–141, 209–231). Facts: `docs/research/codex-0.172.0-app-server.md` ("Projects on another machine", "MCP servers in general") and `docs/research/antigravity-1.5.23-other-machines.md`. Read them.

## Global Constraints

- Never run `cargo fmt`; match the surrounding code by hand. Never `cargo clean`. Run cargo with `CARGO_BUILD_JOBS=4`, one at a time (the machine ran out of memory once).
- No database format change (`SCHEMA_VERSION` stays 1).
- Nothing of the agent's own runs on this computer for a PC project: no Codex shell tool, no `view_image`, no `apply_patch`; no agy tool not named `mcp_…`. If Codex's catalog can't be built, a PC Codex thread fails to start with that said plainly, rather than run with `apply_patch`.
- Who asks about the nine tools: Claude and Antigravity through their own permission requests, answered by `remote::allowed_unasked`; Codex through Kapelle's server (it is told to approve the `kapelle` tools). In Full access nobody is asked. The task tools are never asked about.
- Remote prompt: `remote::prompt` / `remote::fallback_prompt`, as Claude gets it; for Codex in `developerInstructions`, for agy where Kapelle's prompt goes.
- Live tests are written `#[ignore]`d and never run by implementers; the controller runs them (the user allowed real Claude, Codex and agy turns).
- The version and `CHANGELOG.md` are the merge's, not a task's.

## Review Focus

1. **A PC Codex call waiting for the user when the turn is stopped, the session closes, or the link drops.** The held call is answered with an error at once, the Approval item is cancelled, nothing runs on the PC afterwards. (Task 2.)
2. **Approval names.** agy reports `mcp_kapelle_Read`; `allowed_unasked` takes `mcp__kapelle__Read`. A name that isn't Kapelle's (`mcp_other_Read`) is never allowed unasked. (Task 5.)
3. **The stand-in's `.agents/hooks.json` is Kapelle's.** Written on every remote agy start (a stale or user-edited one is replaced), never in a local project's folder. (Task 5.)
4. **The two Codex processes.** A local and a PC thread at once; the PC process closes when its last thread does; a model list or title asked for always comes from the local one. (Task 1.)
5. **A task handed to Codex or agy in a PC project** gets the PC tools and no task tools, in the parent's permission mode. (Task 6.)

---

### Task 1: Codex runs PC threads on a process of their own

**Files:** `crates/core/src/agent/codex/{mod.rs,wire.rs,server.rs}`, `crates/core/tests/fake_codex.py` and scenarios as needed, `crates/core/tests/service_codex.rs` or a new `service_codex_pc.rs`.

**Interfaces:**
- Produces: `CodexAdapter::works_on_other_machines() -> true`; `fn catalog_without_apply_patch(listed: &Value) -> Result<Value, String>` (pure: every model's `apply_patch_tool_type` set to `null`; an unexpected shape is an `Err` naming what was missing).
- A session whose `spec.remote` is set goes to the PC process: started like the local one plus `-c model_catalog_json=<file>` (check in the research note and `codex --help`/a dry start whether the key takes a path or the JSON itself), the catalog written under Kapelle's runtime or data folder from `codex debug models`. Its idle close and death are handled as the local one's.
- PC thread params: `cwd` = the stand-in; `config.features.shell_tool = false`, `config.features.view_image = false`; the `kapelle` server as today (bridge); `developerInstructions` = Kapelle's prompt, the remote prompt, then `TASKS_PROMPT` when `spec.tasks`. Web search stays.
- Remove the refusals "Codex doesn't work in projects on another machine yet" (`codex/mod.rs`) and fix any test that asserted them (`codex_refuses_a_project_on_another_machine`).

- [ ] Step 1: failing tests — `catalog_without_apply_patch` on a fixture shaped like `codex debug models` (Codex 0.173.0: `{"models":[{"slug", "apply_patch_tool_type":"freeform", …}]}`) and on a malformed one; `thread_params` for a remote spec (the keys above, exactly); a service test that a Codex thread in a PC project starts on a second fake app-server (the fake logs its argv: assert `model_catalog_json`) while a local Codex thread uses the first, in Full access, and a PC tool call reaches the fake PC.
- [ ] Step 2: run them, see them fail.
- [ ] Step 3: implement.
- [ ] Step 4: `cargo test -p kapelle-core -p kapelle`, all pass, no warnings.
- [ ] Step 5: commit `Codex: projects on another machine, on a process of their own`.

### Task 2: Kapelle asks about Codex's PC tool calls

**Files:** `crates/core/src/agent/mod.rs` (`Adapter`), `crates/core/src/mcp.rs` (`run_call`), `crates/core/src/service/{mod.rs,remote_sessions.rs,turns.rs,lifetime.rs}`, tests in `service_codex_pc.rs` (or Task 1's file) and `mcp.rs`.

**Interfaces:**
- Produces: `Adapter::asks_about_tools(&self) -> bool` (default `true`; Codex `false`). `Internal::McpMayRun { token, name, input: Value, reply: oneshot::Sender<Result<(), String>> }`: before a PC tool call goes to the link, `run_call` asks it. The service answers `Ok` at once when the thread's adapter asks itself, in Full access, or when `remote::allowed_unasked(mode, "mcp__kapelle__<name>", input, dir)`; otherwise it adds an Approval item (tool `mcp__kapelle__<name>`, the summary Claude's rows would show) and answers when the user does: Allow → `Ok`, Deny → `Err("The user said no.")`.
- A held call ends with `Err` (and its Approval item `Cancelled`) when the thread is stopped, its session ends, the connection closes or the call is cancelled. It counts as the thread needing the user, as any Approval does.

- [ ] Step 1: failing tests — in Ask mode a Codex PC thread's `Bash` call waits, shows an Approval, runs on the PC after Allow; a `Read` inside the folder runs unasked; Deny gives the agent an error result and nothing runs on the PC; Stop while it waits cancels it; in Full access nothing is asked; a Claude PC thread's calls are never held (its own prompt asks).
- [ ] Steps 2–4 as in Task 1.
- [ ] Step 5: commit `Codex: Kapelle asks about its calls on another machine`.

### Task 3: One row for a PC tool call, whoever made it

**Files:** `crates/core/src/agent/remote.rs`, `crates/core/src/agent/claude/wire.rs` (`describe_tool`, `kapelle_change`), `crates/core/src/agent/codex/wire.rs` (the `mcpToolCall` arm).

**Interfaces:**
- Produces: in `agent::remote`, `pub fn row(tool: &str, input: &Value) -> (ToolKind, String)` for a bare PC tool name (Read → FileRead, Edit/Write → FileChange, Bash → Command, Grep/Glob → Search, the job tools → Other) and the file-change counting Claude already does for `kapelle` edits, lifted so Codex and agy use it. Claude's rows are unchanged (its existing tests stay as they are).
- Codex's `mcpToolCall` with `server: "kapelle"` and a PC tool uses it.

- [ ] Step 1: failing test — Codex's `mcpToolCall` for `kapelle`/`Read` is a `FileRead` row titled like Claude's; for `Edit`, a `FileChange` with added/removed.
- [ ] Steps 2–4; Step 5: commit `PC tool calls look the same from every agent`.

### Task 4: `kapelle --agy-hook`

**Files:** `crates/app/src/main.rs` (beside `--usage-hook`), `crates/app/src/remote_modes.rs` or a small module of core (`crates/core/src/agent/antigravity/hook.rs`) holding the logic, with unit tests.

**Interfaces:**
- Produces: `pub fn agy_hook_answer(input: &Value) -> Value` (pure) and the CLI mode reading agy's `PreToolUse` JSON on stdin and writing the answer on stdout, exit 0. A tool named `mcp_…` → `{"decision": "ask"}`. Any other → `{"decision": "deny", "reason": <text>}`; the text says this folder is a stand-in, the project is on another machine, and to use the `kapelle` tools (`mcp_kapelle_Read`, `mcp_kapelle_Edit`, `mcp_kapelle_Write`, `mcp_kapelle_Glob`, `mcp_kapelle_Grep`, `mcp_kapelle_Bash`) for every file and command. Input that isn't JSON or has no tool name → deny. (`{}` counts as a denial in agy: never answer it.)

- [ ] Steps 1–4 (unit tests of `agy_hook_answer`; an app test running the binary with stdin as `tests/remote.rs` runs `--mcp-bridge`).
- [ ] Step 5: commit `Antigravity: the hook that keeps its own tools off a stand-in`.

### Task 5: Antigravity runs PC threads

**Files:** `crates/core/src/agent/antigravity/{mod.rs,wire.rs,session.rs}`, `crates/core/src/agent/mod.rs` (`RemoteSession` gains what agy needs: the hook command), `crates/core/src/service/{remote_sessions.rs,turns.rs}`, tests.

**Interfaces:**
- Consumes: `agent::remote::row` (Task 3), `--agy-hook` (Task 4), `ServiceConfig.bridge_program` as the program the hook names.
- On a remote start: write `<stand-in>/.agents/hooks.json` = `{"kapelle": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "<bridge_program> --agy-hook", "timeout": 10}]}]}}` (quote the path for `sh -c`), replacing whatever is there; `cwd` = the stand-in; the remote prompt joins Kapelle's prompt (and `TASKS_PROMPT`). `works_on_other_machines() -> true`; remove "Antigravity doesn't work in projects on another machine yet".
- A permission request for `mcp_kapelle_<pc tool>` becomes `ApprovalAsked` with tool `mcp__kapelle__<pc tool>` and the call's arguments as `input` (minus `toolSummary`), so `allowed_unasked` decides; in Full access the adapter allows it at once. Rows for `mcp_kapelle_<pc tool>` come from `remote::row`.

- [ ] Step 1: failing tests — `open_params`/the start for a remote spec; the hook file's exact content and that it replaces an old one; the approval name and input; `mcp_other_Read` stays `mcp_other_Read` and is asked about; a service test (with a fake or the adapter's unit level, whichever the fakes allow — say which) that an agy thread in a PC project is no longer refused.
- [ ] Steps 2–4; Step 5: commit `Antigravity: projects on another machine`.

### Task 6: Tasks to any agent on another machine; docs; live tests

**Files:** `crates/core/tests/service_tasks.rs`, `crates/app/tests/remote_live.rs`, `NOTES.md`, `README.md`.

- [ ] Step 1: tests — in a PC project, `delegate_task` to `codex` (and to `antigravity` if a fake allows) starts a task whose session gets the PC tools and no task tools, in the parent's mode; the earlier refusal test ("doesn't work in projects on another machine yet") is turned into this; `agents` in a PC project lists Codex.
- [ ] Step 2: in `crates/app/tests/remote_live.rs`, `#[ignore]`d tests `a_real_codex_turn_on_a_pc_project` and `a_real_agy_turn_on_a_pc_project`, like `a_real_turn_on_a_pc_project` with `Live::start(<adapter>)`: the file changes on the PC, `wc -l` runs there, nothing is written in the stand-in but `.agents/`; a third, `a_claude_parent_hands_codex_a_task_on_a_pc_project`, in Full access: the task's change lands on the PC. Don't run them.
- [ ] Step 3: README ("Not there yet" no longer lists Codex and Antigravity on another machine; say how each works there in a line) and NOTES (what was seen; what the live runs are for).
- [ ] Step 4: full suite; Step 5: commit `Tasks: any agent on another machine`.
