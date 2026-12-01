# Codex in Kapelle

Date: 2026-11-30 · Status: written, awaiting approval

## Why

The user wants to stop using T3 Code entirely. Kapelle already covers
what they do there with Claude; what is left is Codex, which they used in
T3 in three ways (counted in T3's database, see the T3 import design):

1. Codex chats of their own (5 chats).
2. Tasks handed off from a chat to another agent through T3's
   `delegate_task` (30 calls: 20 to Codex, 7 to Claude, 3 remote). The
   parent kept working while the task ran ("the parent is doing UI work
   at the same time") and waited for it later.
3. Switching a chat between Claude and Codex partway through (4 chats).

All three are in this stage. It is stage 2 of the core design ("Codex,
through `codex app-server`"); the handoffs are the first piece of the
tool server (stage 4 there), done now because T3 can't be dropped without
them.

## Goals

- Codex threads in any project, PC projects included: replies stream in,
  tool calls show as rows, stop, approvals, carry on later, images in
  messages. Codex's models and efforts in the model picker; Codex models
  can write thread titles.
- The 5 imported T3 Codex chats can be carried on (no longer read-only).
- Any thread, Claude or Codex, can hand a task to any agent and model,
  keep working, and wait for it or be told when it ends. The task is a
  thread the user can open, watch, stop and answer.
- A thread's agent can be changed in the model picker at any time; the
  new agent is given the thread's history.

## Non-goals

- Worktrees for handed-off tasks: a task works in its parent's folder
  (T3's `isolation: worktree` was used in 5 of 30 calls). Kapelle has no
  git support yet.
- T3's other tools (`send_to_user`, `request_secret`, `link_pull_request`,
  previews, scheduling).
- Codex's Plan mode and its questions (`request_user_input` is off in
  Codex's default mode), Codex's review mode, `/compact` as a command.
- Steering a running Codex turn with a queued message (`turn/steer`):
  queued messages wait for the turn, as with Claude.
- Tasks handing off further tasks.
- Logging in to Codex: the user runs `codex login`; Kapelle says when it
  isn't signed in.

## Anti-goals

From the core design, still binding: Kapelle never installs or updates
Codex, sends nothing anywhere itself, never loses a message silently,
never hangs silently.

- A failure must not cost the user their work: a task that fails, or a
  Codex process that dies, leaves its thread readable and resumable.
- A handed-off task must never run unseen: it is visible from its parent
  while it runs, and the user can stop it.

## Constraints and facts

The protocol is written up, probed on Codex 0.166.0 and re-checked on 0.172.0, in
`docs/research/codex-0.172.0-app-server.md`; each fact there is marked
seen, seen with a stand-in model, or schema only. What matters here:

- The user installed Codex 0.172.0 on `PATH` (`~/.local/bin/codex`),
  signed in with ChatGPT. The research was done on T3's 0.166.0 while
  nothing was signed in; **the build's first step re-checks the note
  against 0.172.0** (the schema diff, and the no-cost probes again,
  signed in: `account/read`, `model/list`) and updates it. Kapelle
  targets 0.172.0; the fake `codex` replays traffic recorded from it.
- One app-server serves many threads; every message carries `threadId`.
  An idle app-server is about 90 MB PSS (187 MB RSS), about 6.5 MB more
  per loaded thread.
- Each app-server start syncs OpenAI's curated plugins repository with
  `git ls-remote` (and a shallow fetch when it moved). That is Codex
  talking to its own service, as in a terminal; Kapelle leaves it on so
  the user's plugins keep working. A shared process does it once per
  start, not once per thread.
- "No rollout found for thread id …" is the session-missing signal. A
  Codex thread is only on disk after its first turn.
- Most current models run in code mode: their tools are called from a
  JavaScript `exec` tool. How those calls appear as items is unverified
  (only a real, paid turn can show it).
- A thread's `config` can remove the shell tools, `view_image` and web
  search, add MCP servers and set developer instructions; it can't remove
  `apply_patch`, which only a process-wide model catalog override
  removes.
- Approvals carry no message back to the model; questions are off in the
  default mode; MCP tool calls time out after 60 s unless
  `tool_timeout_sec` is raised.

## Approaches

### Running Codex

1. **One shared `codex app-server` per kind of thread, started by
   Kapelle** (chosen by the user). One for threads of projects on this
   computer; a second, only while needed, for PC-project threads (below).
   Fits the documented model (one client, many threads), pays the memory
   and the plugin sync once.
2. One app-server per thread, as Claude Code runs: the service's
   process-per-session model unchanged, but 90–190 MB and a plugin sync
   per open Codex thread.
3. Codex's own daemon with Kapelle as one of its clients: the daemon and
   proxy commands aren't in Codex's docs, and the WebSocket transport is
   "experimental and unsupported".

### Handoffs

1. **Tools on Kapelle's `kapelle` MCP server, given to every thread**
   (chosen by the user). The call returns at once; the parent waits or is
   told later. Reuses the server, bridge and per-thread tokens built for
   PC projects.
2. The same tools, the call blocking until the task ends: no parallel
   work, and agents time out long tool calls.
3. A `kapelle delegate` command run in the agent's shell: can't work on
   PC projects, whose shell is on the other machine.

### Switching agents

One sensible way (agreed): the model picker offers every agent at any
time; the next message starts a session of the new agent, given the
thread's history as a lost session is today.

### PC projects with Codex (my call)

1. **As with Claude, on a second shared process** (chosen). Codex's shell
   tools, `view_image` and web search are switched off per thread; the
   `kapelle` tools come in through `mcp_servers`; the remote prompt
   through `developerInstructions`. `apply_patch` is removed by starting
   the PC process with a model catalog in which no model has it. Kapelle's
   tools, jobs, prompts and rows stay the same for both agents.
2. One process, `apply_patch` left in and told not to be used: a patch
   would land in the empty stand-in folder on this computer. Rejected.
3. Codex's own remote execution (`codex exec-server` on the PC): needs a
   Codex on every PC and a WebSocket over Kapelle's link, is
   experimental, and bypasses Kapelle's tools and jobs. Rejected.

## Design

### The Codex adapter (`agent::codex`)

- An `Adapter` with provider `codex`, name `Codex`, run as `codex` from
  `PATH`, or `--codex <path>` / `codex_path` in the config, as Claude's.
- **The shared process.** The adapter owns its app-servers. One starts
  when first needed (a session, `describe`, `commands` or a title) and
  ends once it has had no session for the idle-close time Kapelle uses
  for Claude (`idle_close_minutes`). It is started with
  `codex app-server`, Kapelle's `clientInfo`, and opts out of
  `remoteControl/status/changed`.
- **Sessions on a shared process.** `start` gives each thread its own
  `SessionHandle` and event channel as today; the adapter routes by
  `threadId`. `Close` is `thread/unsubscribe`, and the adapter sends that
  session's `Exited` itself. If the process dies, every session on it
  gets `Exited`; their threads resume on their next message (a new
  process is started then).
- **Starting and resuming.** A thread with no session gets
  `thread/start`; one with a session gets `thread/resume` with
  `excludeTurns: true`; a fork is `thread/fork`. "No rollout found" is
  `SessionMissing`. The `thread.id` is the session name Kapelle stores.
  The model, effort (`config.model_reasoning_effort`) and permission mode
  go on start/resume, and on `turn/start` when they changed.
- **Permission modes** offered for Codex: Full access (`approvalPolicy:
  never`, `sandbox: danger-full-access`) and Ask (`untrusted`,
  `danger-full-access`: unknown commands and edits ask, and what is
  allowed runs unsandboxed, as with Claude). Accept edits isn't offered:
  Codex's nearest (`on-request` + workspace sandbox) runs ordinary
  commands without asking, which isn't what the name says, and the
  sandbox fails on this machine. *(My call:)* a thread that comes to
  Codex in Accept edits (switched from Claude, or a task of a Claude
  parent in it) runs in Ask, and the picker shows Ask.
- **Turns.** `turn/start` with the text and each pasted image as a
  `data:` URL. Stop is `turn/interrupt` with the turn id from
  `turn/start`'s reply; `interrupted` is `Stopped`, `failed` is
  `Failed(<the error's message>)`. `error` with `willRetry: true` is a
  working notice, not a failure.
- **Items.** As mapped in the research note: agent messages and
  reasoning summaries stream; `commandExecution` is a Command (or File
  read / Search when its only action is one); `fileChange` a File change
  with added/removed counted from its diff; `mcpToolCall` from the
  `kapelle` server is mapped as Claude's `mcp__kapelle__*` calls are;
  `webSearch` is Web; `collabAgentToolCall` is a Subagent row, its
  `agentsStates` feeding the running-work strip; compaction, warnings and
  model reroutes are notices. Unknown item types are skipped.
- **Context.** `thread/tokenUsage/updated`: used = last request's input
  plus output tokens, window = `modelContextWindow`.
- **Approvals.** Command and file-change requests become Approval items.
  Allow is `accept`; Deny is `decline`, and the deny message, if any, is
  then sent with `turn/steer` so the model hears it. A request Codex
  clears itself (`serverRequest/resolved` with no answer from Kapelle) is
  Cancelled. Permission and MCP elicitation requests are declined with a
  notice for now.
- **Describe.** `account/read` gives the account (the e-mail, or "API
  key"); no account means Codex shows as not available, "not signed in;
  run `codex login`". `model/list` gives the models, each with its
  efforts and default, hidden ones left out.
- **Commands.** Codex has no slash commands; `skills/list` for the folder
  gives its skills, offered as commands that send `$<name>`.
- **Titles.** An ephemeral thread on the local process with the title
  instructions as `baseInstructions`, the tools it can lose switched
  off, effort low; the answer is its agent message.
- **Instructions files.** Codex reads `AGENTS.md`; Kapelle passes
  `project_doc_fallback_filenames: ["CLAUDE.md"]` so projects with only a
  `CLAUDE.md` (all of the user's) give Codex the same instructions.

### PC projects

- PC-project Codex threads run on a second shared app-server, started
  with a model catalog (from `codex debug models`, rewritten with
  `apply_patch_tool_type` cleared) that leaves `apply_patch` out. Each
  thread's `config` switches off `shell_tool` and `view_image` and adds
  the `kapelle` server (`command` = the bridge, its token, `required:
  true`, `omit_tools_from: ["deferred"]`, a long `tool_timeout_sec`); the
  remote prompt goes in `developerInstructions`; `cwd` is the stand-in.
- `SessionSpec.remote` grows what Codex needs (the bridge command and
  args as data, not only Claude's `--mcp-config` JSON); the adapter turns
  it into either agent's form.
- If the catalog can't be built (a Codex whose catalog has changed
  shape), PC Codex threads fail to start with that said plainly, rather
  than run with `apply_patch`.
- **Asking about `kapelle` tool calls** *(my call)*. Codex is set not to
  ask about them (`default_tools_approval_mode: "auto"` on the server);
  Kapelle asks itself instead. In Ask mode, a PC tool call that
  `remote::allowed_unasked` wouldn't let through is held in the MCP
  server while an Approval item asks the user, exactly as Claude's
  prompt would; Deny answers the call with an error carrying the deny
  message. So both agents ask about the same calls, and Codex's deny
  messages reach the model there.

### Handoffs

- **Every thread's session gets the `kapelle` MCP server** with a token
  of its own, local threads too (today only PC threads have it). A
  local thread is offered the handoff tools only; a PC thread the
  handoff tools and the nine PC tools. Tasks themselves get no handoff
  tools.
- **The tools:**
  - `agents`: the agents and models on offer, with their efforts, and
    the calling thread's own agent, model and effort.
  - `delegate_task {title, task, agent?, model?, effort?}`: starts a
    task and returns its id and title at once. Agent, model and effort
    default to the calling thread's; the permission mode is always the
    parent's.
  - `task_status {tasks?}`: each task's state (running, needs the user,
    done, failed, stopped), its last tool, and for an ended one its
    result (its last agent message).
  - `task_wait {tasks, timeout_seconds?}`: returns when all the named
    tasks have ended or the timeout passes (at most 30 minutes, set
    below the tool timeouts given to both agents), with the same
    content as `task_status`.
  - `task_cancel {tasks}`: stops them.
  - None of them asks the user, in any mode *(my call)*: they run
    nothing themselves, and a task asks about its own tools in its
    own mode.
- **A task is a thread** of the parent's project, with a link to its
  parent thread and the parent's tool-call item (a new optional field
  in the thread's stored JSON; no database format change). Its first
  message is the task text, shown as from the parent agent. It runs in
  the parent's folder (a PC project's tasks run on that PC too).
- **Seen from the parent:** the `delegate_task` call's row shows the
  task's title, agent and model, its state and last tool, and opens the
  task thread. Running tasks are in the parent's running-work strip with
  a stop button. A parent with a running task counts as working; one
  whose task needs the user counts as needing the user, in the sidebar
  too.
- **The task thread** isn't listed in the sidebar on its own; it opens
  from its parent's row, says whose task it is with a link back, and is
  otherwise a normal thread: the user can stop it, answer its approvals,
  and send it messages after it ends.
- **Told when it ends.** When a task ends and its parent isn't waiting
  on it in `task_wait`, the parent is told with a note, as it is when a
  PC job ends (`JobNote`): at once if idle, after its turn otherwise; a
  held (stopped or failed) parent keeps it until the user's next
  message, as for jobs.
- **Stopping and removing.** Stopping the parent's turn doesn't stop its
  tasks; the strip does. Removing a thread removes its tasks.
- **After a restart** a task that was running is shown as stopped, and
  its parent is told so.

### Switching agents

- The model picker lists every agent's models on any thread (the "start a
  new thread to switch provider" line goes). Picking another agent's
  model changes the thread's provider; its session name is cleared and
  the old session left alone.
- The next message starts the new agent's session and hands it the
  thread's history (`handover::history`), with a notice "Codex took over
  from Claude and was given the thread's history." A message waiting in
  the queue goes to the new agent.
- The history must name the right speaker: assistant lines are labelled
  by the agent that wrote them, not always "Claude".

### Settings and the window

- `--codex <path>` and `codex_path` in the config. Settings shows Codex
  as Claude is: the account, or why it's not available.
- The read-only line for imported Codex chats goes (it already lifts
  itself once a `codex` adapter exists).

## Testing

- The adapter against a fake `codex` (a script replaying recorded
  app-server traffic, several threads on one process): streaming,
  items, approvals and the steered deny message, stop, failure with and
  without retry, session missing, a process dying with two live
  sessions, idle close, titles. Recordings scrubbed of the account's
  e-mail.
- The handoff tools against the service with fake agents: start, status,
  wait (ends, times out), cancel, the parent told after its turn and
  while held, a task needing the user, a restart with a task running,
  removing a parent.
- Switching: Claude → Codex → Claude hands over history with the right
  labels.
- The PC catalog rewrite against `codex debug models` output, and a
  Codex whose catalog lacks the field.
- **A live check before the item mapping is called done** (opt-in,
  `KAPELLE_LIVE=1`, with the user's login, a few cents; run partway
  through the build, once the adapter streams items, after asking the
  user): one turn on a
  code-mode model that runs a command and edits a file in a temporary
  folder, to see how code-mode tool calls arrive. The mapping is
  adjusted to what it shows. *(My call:)* if nested calls don't arrive
  as items of their own, the `exec` call is shown as one row with its
  code as input and its output; no model is held back.
- No test runs an agent in a real project.

## Left to the builder

The adapter's module layout, the fake `codex`'s format, the QML for the
task row and the task thread's header, the wording of notices and tool
descriptions, the exact tool schemas, how the PC catalog is cached, and
how the service tracks tasks internally.
