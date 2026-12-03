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
- **Headers in a task thread** *(my call)*: the task text, the thread's
  first message, is headed with the parent agent's name instead of
  "You"; messages the user sends it later are "You".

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
- **Antigravity**: **not known yet how.** Nothing seen so far puts its
  own tools aside: `agy acp` has no flag for it, and Kapelle declares
  no client capabilities. Three ways to look into, in this order:
  1. ACP's own way: Kapelle declares `fs.readTextFile`,
     `fs.writeTextFile` and `terminal`, and agy asks Kapelle to read,
     write and run, which Kapelle does on the other machine. Whether
     agy uses them for all its file and shell work is only shown by a
     real turn.
  2. Its settings (`--settings`, an agent definition): the binary has
     `disabledTools` / `excludeTools` keys; whether they reach the
     built-in tools is unverified.
  3. If neither: Antigravity stays refused in projects on another
     machine, said plainly, and the user decides.
  This is a research note first (`docs/research/`), as Codex had,
  needing a few short real turns on the user's account.

### Order of building

1. Core: the server for every session, the five tools, a task as a
   linked thread, the end-of-task note, restart. Testable with the fake
   agents.
2. The three adapters hand their sessions the server.
3. The window: the task's row in the parent, the running-work strip, the
   task thread's link back, the sidebar leaving tasks out.
4. Codex in projects on another machine.
5. Antigravity there: the research note, then the build it allows.

1 and 2 are one plan (`plans/2026-12-03-kapelle-subagents-1-core-and-
agents.md`); 3, 4 and 5 each get a plan of their own. 4 and 5 don't
depend on 1–3 and can go first.

## Left to the builder

The exact tool schemas and descriptions, the prompt line that tells an
agent the tools exist, and how the task row polls or is pushed its
state.
