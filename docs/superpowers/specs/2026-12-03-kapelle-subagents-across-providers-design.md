# Subagents across providers

Date: 2026-12-03 · Status: approved in conversation (the approach and the
agent-name header); the calls marked *(my call)* are for the user to check

## Why

The user asked for one provider's agents to be able to start another
provider's subagents, and for the window to stop heading every response
with "Claude". Kapelle has three agents now (Claude, Codex, Antigravity);
each can only start its own program's subagents, and a thread's header was
one hardcoded name.

## Goals

- An agent of any provider can start a subagent of any provider and
  model, keep working, and wait for it or be told when it ends.
- The subagent is a thread the user can open, watch, stop and answer.
- Each run of responses is headed by the agent that wrote it.

## Non-goals and anti-goals

As in the Codex design (`2026-11-30-kapelle-codex-design.md`): no
worktrees for tasks, no tasks handing off further tasks; a task never
runs unseen, and a failed task leaves its thread readable and resumable.

## Approaches

The three ways of handing work off were weighed in the Codex design
("Approaches · Handoffs") and the user chose there: **tools on Kapelle's
`kapelle` MCP server, given to every thread**, the call returning at
once. A blocking call (no parallel work, tool timeouts) and a shell
command (can't work on PC projects) were rejected. Nothing learned since
changes that, so this builds that design.

For the header, one sensible way: the name comes from who spoke when,
which the thread already records (`Thread.switched`). Showing the model
instead would need a new field on every response; the user said the
agent's name is enough.

## Design

### The header (done)

`view::Speakers` holds the agents a thread has had, each with the time it
was changed from, and the one it has now; `ChatView` heads each run with
`speakers.at(item.created_at)`. The window builds it from the open
thread and the providers' names (`Ui::speakers`), and sets it again when
the thread or the providers change. A provider Kapelle doesn't have goes
by its id. Nothing stored changes.

### The subagents

The "Handoffs" section of the Codex design, as written, with these
additions:

- **Antigravity is a full member**: it is offered the tools and can be
  given tasks. Its sessions get the `kapelle` server through
  `mcpServers` on `session/new` and `session/resume`. Seen on agy
  1.5.23: a stdio server named there is started for the session and
  asked `server/discover`, `initialize` and `tools/list`.
- **Codex** gets it through the thread's `config.mcp_servers.kapelle`
  (seen in `docs/research/codex-0.172.0-app-server.md`, "An MCP server
  per thread works"), with `default_tools_approval_mode: "approve"` (`"auto"` still asks in Ask mode, as a real turn showed) and a
  `tool_timeout_sec` above `task_wait`'s longest wait.
- **Claude** gets it through `--mcp-config` on local sessions too, with
  the tools allowed unasked.
- **PC projects are provider-agnostic too** (the user, 2026-12-03): in
  a project on another machine any agent can be a thread's agent and
  can be given a task. Codex and Antigravity don't work there today
  (`works_on_other_machines`), so this needs each of them taught to;
  see "Agents on another machine" below. The task tools don't special-
  case it: `agents` lists the agents that can work in the calling
  thread's project and `delegate_task` to another is an error that says
  so, which stops applying to an agent the day it works there.
- **An agent that isn't available** (not signed in, not installed):
  left out of `agents`; `delegate_task` to it is an error with the
  provider's own problem text.
- **The word** *(my call)*: the tools keep the Codex design's names
  (`delegate_task`, `task_*`); the window calls the thing a task, and
  its row is a Subagent row like the providers' own.
- **Headers in a subagent's view** *(my call)*: the task text, the thread's
  first message, is headed with the parent agent's name instead of
  "You"; messages the user sends it later are "You".

### The window: one view for every subagent

The user's decision (2026-12-03): a subagent, whether a Kapelle task
handed to another provider or a provider's own (Claude's Agent tool,
Codex's collab agents, Antigravity's if it has them), is shown the same
way. The aim is that a subagent of another provider looks to the user
like a native one: the user shouldn't have to know which mechanism ran
it.

- **Not in the sidebar.** A task thread isn't listed on its own (until
  now it was, as a stop-gap).
- **In the parent, one row.** The call that started it is a Subagent
  row: its title, the agent and model, its state (running, needs the
  user, done, failed, stopped) and its last tool. The row looks the
  same for a task and a native subagent.
- **A separate view, not nested.** Clicking the row opens the
  subagent's own view in place of the parent's, with a way back to the
  parent (and its header saying whose subagent it is). Native
  subagents' items are no longer expanded under their row in the
  parent; their work is in that view.
- **The running-work strip** lists running subagents of both kinds,
  with a stop button where stopping is possible.
- **The parent counts as working** while a subagent of either kind runs,
  and as needing the user while one needs the user, in the sidebar too.
- **Where they differ** *(my call, for the user to check)*: a task is a
  Kapelle thread, so its view takes messages after it ends and answers
  its own approvals. A native subagent belongs to its provider's
  session, so its view is read-only: its approvals are answered there
  (they already reach Kapelle as the parent's), and nothing can be sent
  to it. The composer says so rather than disappearing.

What each provider gives today, for the plan:

- **Claude:** a subagent's items carry `parent_tool_use_id` and become
  `Item.parent` (the Agent call); `view.rs` nests them under the row.
  The view becomes a filter of the thread's items by that parent.
- **Codex:** `collabAgentToolCall` is a flat Subagent row; the child
  threads' notifications are dropped ("for no thread of Kapelle's",
  `codex/server.rs`). They have to be taken and kept, tied to the call
  (`receiverThreadIds`), before there is anything to show.
- **Antigravity** (seen 2026-12-04, agy 1.5.23): a subagent is one tool
  call `invoke_subagent` (`rawInput {Prompt, Role, TypeName}`), with no
  inner steps and no content reported; its view can show only the prompt
  and its state.
- **Codex, more** (seen in the code): child threads' requests, approvals
  included, are refused today ("Kapelle has no such thread"), so a native
  Codex subagent's approvals don't reach the user yet either.

### Agents on another machine

What makes an agent work in a project on another machine is the same
for all three: its own file and shell tools are put aside, the nine
`kapelle` tools stand in for them, the remote prompt says where it
works, and Kapelle asks about the calls the permission mode doesn't let
through.

- **Claude**: as today.
- **Codex**: as the Codex design's "PC projects" section says (not
  built yet): a second shared app-server started with a model catalog
  that leaves `apply_patch` out, each thread's `config` switching off
  the shell tools and `view_image`, the remote prompt in
  `developerInstructions`, and the approvals held in Kapelle's server.
- **Antigravity** (seen, `docs/research/antigravity-1.5.23-other-
  machines.md`): agy ignores ACP's client file and terminal capabilities,
  but runs a `PreToolUse` hook from `.agents/hooks.json` in its workspace,
  trusted or not. Kapelle writes that file into the stand-in; the hook is
  Kapelle itself (`kapelle --agy-hook`, as `--usage-hook` is for Claude):
  it denies every tool not named `mcp_…` with a reason saying the
  `kapelle` tools stand in for them, and lets the `kapelle` tools go on
  to agy's permission request. The remote prompt goes where Kapelle's
  prompt goes; the `kapelle` server is the bridge every session has.
  Web search and agy's other non-MCP tools are lost there *(my call: a
  deny list of agy's tool names would let a new file tool through)*.

Who asks the user about the nine tools *(my call)*: Claude and Antigravity
ask through their own permission requests, which Kapelle already answers
by `remote::allowed_unasked`. Codex is told to approve the `kapelle` tools
(as it must be, for the task tools), so for Codex Kapelle asks itself: in
Ask and Accept edits a PC tool call that `allowed_unasked` wouldn't let
through is held in Kapelle's server while an Approval item asks the user,
as the Codex design says. In Full access nobody is asked.

### Order of building

1. Core: the server for every session, the five tools, a task as a
   linked thread, the end-of-task note, restart. Testable with the fake
   agents.
2. The three adapters hand their sessions the server.
3. The window: one view for every subagent (above): the row, the
   separate view, the running-work strip, tasks out of the sidebar,
   then each provider's native subagents moved into the same view.
4. Codex in projects on another machine.
5. Antigravity there: the research note, then the build it allows.

1 and 2 are one plan (`plans/2026-12-03-kapelle-subagents-1-core-and-
agents.md`, done); 4 and 5 are one plan (`plans/2026-12-04-kapelle-
subagents-2-other-machines.md`); 3 is `plans/2026-12-04-kapelle-subagents-3-window.md`.

## Left to the builder

The exact tool schemas and descriptions, the prompt line that tells an
agent the tools exist, and how the task row polls or is pushed its
state.
