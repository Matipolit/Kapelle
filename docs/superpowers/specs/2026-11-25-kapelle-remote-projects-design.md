# Kapelle, stage 2: projects on another machine

Date: 2026-11-25 · Status: drafted with the user, awaiting approval

## Intent

The user's work Claude subscription can be signed in on their laptop only;
it can't be logged into on another computer. Their PC has the powerful CPU
and GPU. This stage lets a Kapelle project live on the PC while the agent
runs on the laptop: Claude Code runs on the laptop under that subscription,
and everything it does to the project (reading, editing, searching,
building, running, using the GPU) happens on the PC.

Kapelle is the user's own tool first. This stage is shaped by one user
with one laptop and one PC, both Linux with Plasma, both with Kapelle
installed, able to reach each other over ssh (LAN or Tailscale).

It comes before Codex. The stages of the core design shift by one (Codex
becomes 3, and so on), and this stage builds early parts of two of them:
the first tools Kapelle serves to an agent over MCP (the core design's
tool server, then stage 4) and a `--headless`-style Kapelle serving a
connection (the server half of remote access, then stage 6). What stays for
those stages is listed at the end.

## Goals

- A project can belong to another machine. Its threads, their history and
  Claude Code's own transcripts stay on the laptop; its files, and every
  process the agent starts, are on the PC.
- The agent works on a PC project the way it does on a local one: the
  same tools with the same names, inputs and behaviour, the same
  permission modes, the same chat rows with diffs.
- **Work keeps going on the PC when the laptop goes away** (lid closed,
  network lost, Kapelle quit). Kapelle shows that the PC is disconnected,
  reconnects by itself, and then catches up on what happened: output,
  exit codes, results of calls that finished meanwhile.
- When a job the agent left running ends, the agent is told and carries
  on, as it does with Claude Code's own background shells.
- **GUI apps.** What the agent runs with a window opens on an invisible
  screen on the PC, and the agent can take screenshots of it to check its
  work. "Show me" starts the app again through waypipe with its window on
  the laptop, for the user to watch.
- The reader opens files of a PC project.

## Non-goals

- Watching the agent's own run live. "Show me" is a separate run; streaming
  the invisible screen (VNC-style) is not built. *(The user accepted this.)*
- Any transport but ssh: no pairing, no relay, no Kapelle network port.
- Running Claude Code on the PC (the core design's remote access does that
  later, for other reasons).
- The PC's own Kapelle window showing the laptop's threads.
- Syncing or copying project files between the machines.
- PCs that aren't Linux; more than one user; setting up ssh keys.
- Codex on PC projects (checked when Codex comes; see the end).
- Jupyter notebooks (`NotebookEdit`) and Claude Code's language-server
  tools on PC projects.

## Anti-goals

- **Never lose work because a connection dropped.** Nothing on the PC is
  stopped or killed because the laptop went away; only the agent, the user
  or the job's own end stops it.
- **Never hang silently.** A disconnected PC is shown wherever its
  projects, threads and jobs are, with how long ago it went.
- **Never open a network port**, on either machine. The PC is reached only
  through ssh, as the user.
- **The work account never reaches the PC.** No token, login or Claude Code
  setting is sent to the PC; only tool calls and their results cross.
- **Never install anything**, on either machine: not Claude Code, not
  waypipe, not a compositor, not Kapelle itself. What is missing is named
  plainly.
- **Never change a project's files itself.** Only the agent's tool calls
  do; the reader only reads.

## Approaches considered

How the agent on the laptop reaches the files on the PC (the PC side,
owning processes and outliving connections, is the same in each):

1. **Kapelle's own tools for everything** (chosen by the user). Claude
   Code's built-in file and shell tools are turned off for PC projects and
   Kapelle serves replacements over MCP that carry each call to the PC's
   Kapelle over one ssh connection. One network round trip per call,
   edits and searches happen on the PC, a dropped connection only delays
   calls. The cost is the largest build: the replacements must follow
   Claude Code's tools faithfully.
2. **sshfs for files, Kapelle's tools only for the shell.** Much less to
   build and Claude Code's file tools stay as they are, but searching a
   big tree costs thousands of round trips, and sshfs hangs rather than
   failing cleanly when the connection drops — the lid-close case the
   user cares about most.
3. **Only a shell tool.** Least to build; the agent edits worse through
   `sed` and the chat loses its diffs. Dropped.

Transports considered: ssh alone, one ssh command per tool call (no
remote side to run, but a round trip and a shell start per call, and
behaviour depending on which `grep` the PC has), and Kapelle's own
connection without ssh (pairing and encryption of its own, which ssh
already gives). Chosen: ssh carrying Kapelle's own protocol to the
installed Kapelle on the PC. *(The user's condition: Kapelle is installed
on both machines, so nothing is copied over.)*

## Machines

- **Settings → Machines** lists the other machines: a name the user picks
  ("PC") and an ssh destination as `ssh` takes it (`pc`, `me@pc.lan`, a
  `~/.ssh/config` alias). "Test" connects and reports what it found (the
  PC's Kapelle version, whether lingering is on, whether waypipe and the
  invisible screen are available on both ends). Stored in `config.json`
  under `machines`. *(My call: several machines are allowed by the data,
  the user has one.)*
- **ssh is run non-interactively** (`-T`, `BatchMode=yes`, keepalives
  every 15 s, given up after 2 missed). Kapelle can't type a password:
  the user's key and agent must work, and when Kapelle is started from
  the Plasma menu `SSH_AUTH_SOCK` must be in its environment. A failure
  shows ssh's own last lines of error.
- **Each machine is known by its machine id** (the core design's
  per-installation id), learned when connecting. If the destination
  answers with a different id later, Kapelle refuses to send anything and
  says so, instead of running a project's tool calls on the wrong
  computer.

## Projects on a machine

- **Adding one**: "Add project" asks which machine. For the PC it shows a
  simple folder list served by the PC (home first, typed path allowed)
  instead of the system folder picker. The folder must exist there.
- A project stores its machine (none means this one) and its path on that
  machine. The sidebar shows the machine's name beside a PC project.
- **What the agent is started with.** Claude Code still needs a folder on
  the laptop to run in. Each PC project gets a stand-in folder on the
  laptop (`~/.local/share/kapelle/remote/<project id>/`, empty, kept for
  the project's life: Claude Code files its transcripts by folder, and
  `--resume` needs the same one). The session is started with the core
  design's flags plus:
  - `--tools` naming only the built-in tools that don't touch files or
    run commands (the agent and task tools, the question tool, the to-do
    tool, web fetch and search, and the like). Turned off: `Bash`, the
    background-shell tools, `Read`, `Edit`, `Write`, `Glob`, `Grep`,
    `NotebookEdit`, language-server tools. The builder takes the exact
    names from the installed Claude Code (`tools/check-claude.sh` gains a
    check that they still exist).
  - `--mcp-config` with one server, `kapelle` (added to the user's own
    MCP servers, not replacing them).
  - `--append-system-prompt` with where the agent really is: "You are
    working on the machine `PC` (Linux, the GPU it has, its CPU count), in
    the folder `/home/…/project`. Your file and shell tools are the
    `kapelle` tools; every path they take is on that machine. This
    computer's folder is a stand-in; don't use it." followed by the
    project's own instructions read from the PC: its `CLAUDE.md` files
    (the folder's and its parents', as Claude Code would load them) and
    `CLAUDE.local.md`. Claude Code records the system prompt once per
    session, so this is read when a session starts and not later.
- The project's `.claude/` settings, hooks, skills and agents on the PC
  are **not** loaded; the user's own (`~/.claude/` on the laptop) are, as
  for any project. Their hooks don't see the `kapelle` tools, which have
  other names. *(My call: loading another machine's hooks would mean
  running them somewhere; out of scope.)*
- The project's folder-exists checks (sending, adding) ask the PC; when it
  is disconnected, sending still works if Claude Code is reachable and
  calls wait (below).

## The tools

Served to Claude Code by the laptop's Kapelle as MCP server `kapelle`, so
the model sees `mcp__kapelle__Read` and so on. Each has the input schema
and the behaviour of the Claude Code tool it replaces, as of 2.1.332,
recorded from the installed version by the builder; differences are bugs.
The rules that protect files are kept:

- **Read**: numbered lines in Claude Code's format, `offset`/`limit`, its
  default line limit and long-line cut; images come back as image results.
  Each read is remembered for the session (path, content hash).
- **Edit**: the old text must occur exactly once unless `replace_all`;
  refused if the session hasn't read the file, or the file changed since
  it was read. Applied on the PC, atomically (write beside, rename), so
  only the change crosses the network.
- **Write**: the same read-first and changed-since rules for an existing
  file.
- **Glob** and **Grep**: implemented in the PC's Kapelle with the crates
  ripgrep is built from (`ignore`, `globset`, `grep-regex`,
  `grep-searcher`), honouring `.gitignore` as ripgrep does, with Grep's
  output modes, context lines, case and multiline options, type and glob
  filters, and limits. Same behaviour on every machine.
- **Bash**: runs in a shell session on the PC that keeps its working
  folder between calls, as Claude Code's does; timeout default 2 minutes,
  at most 10, killed on timeout as Claude Code does; `run_in_background`
  starts a job instead (below). Shells are login shells (`bash -l`), so
  the environment is the PC user's login environment, not the laptop's
  and not the bare one systemd gives the service.
- **Jobs**: the background-shell tools' equivalents: read a job's new
  output, stop a job, list jobs (including those from earlier sessions of
  the project, so a resumed thread can find a training run it started
  yesterday).
- **Screenshot**: an image of the invisible screen, or of one window on
  it; returned as an image result.

Every command runs as a job owned by the PC's Kapelle, foreground calls
included, so a dropped connection never kills one. *(My calls, for what
ends a command:)*

- **Stop** in Kapelle kills the turn's foreground commands on the PC, as
  Stop does to the built-in Bash. Background jobs are stopped only by the
  agent's job-stop tool or the Stop on a job's row.
- **A disconnect, the laptop sleeping, Claude Code's MCP timeout, the idle
  close or quitting Kapelle** kill nothing. A foreground call cut off that
  way becomes a background job; if the agent is told anything, the result
  says "still running on PC as job `<id>`; read it with the job tools",
  and the job list shows it to any later session. Quitting Kapelle with
  commands running on the PC says so in the quit question ("3 commands
  keep running on PC").

**When a job ends, the agent is told and carries on** (chosen by the
user, to match Claude Code's own background shells, which wake the agent
when they finish):

- When a background job a thread started ends on the PC, Kapelle puts a
  short note into that thread as a message from Kapelle: which job, its
  command, exit status, how long it ran, its last 20 lines of output, and
  that the job tools read the rest. Jobs ending close together share one
  note.
- The note goes through the thread's queue like a message the user
  queued: sent at once if the agent is idle, after the running turn if
  not, and **held** with the rest of the queue after a stop or a failure,
  so a stopped thread never wakes by itself. A settled thread is
  un-settled by it, as by any message. If the thread's Claude Code process
  was closed for idleness, it comes back with `--resume`.
- A job that ended while the laptop was away is reported when it
  reconnects.
- In the chat the note is its own row ("Kapelle · job `train` ended,
  exit 0, 3 h 12 min"), so it is clear what woke the agent. Each wake-up
  is a turn on the user's subscription.
- A thread with a job running on the PC counts as **working** (on the
  Working shelf, with "running on PC"). Its Claude Code process is still
  closed when idle; the note brings it back. *(My call: a training run
  shouldn't hold 200 MB on the laptop for hours.)*

**Permission modes** behave as for local projects. Claude Code asks
Kapelle (`can_use_tool`) about `kapelle` tools as about any MCP tool:
Full access allows everything; Accept edits allows `Edit` and `Write`
without asking and asks for the rest; Ask asks for everything but reads
and searches. *(My call, matching what those modes do to the built-in
tools.)*

**Chat rows**: the translator maps the `kapelle` tools to the same kinds
(command, file read, file change, search) as the built-ins, so rows,
titles, +added −removed and the reader links look the same. A job's row
shows "running on PC", and its screenshots as thumbnails that open
full-size.

**How Claude Code reaches the server**: Claude Code starts
`kapelle --mcp-bridge <socket> <token>` (stdio MCP), which connects to
the running Kapelle over a Unix socket in `$XDG_RUNTIME_DIR` (mode 0700)
and relays. The token ties the bridge to the thread's session. The bridge
skips the single-instance check and loads no Qt. *(My call: no TCP port
at all, even on localhost.)*

## The PC side

- The picture is two Kapelles talking: the laptop's, and the PC's
  **Kapelle service** (the same program, running without a window).
  ssh can only connect to a program it starts itself, and that program
  lives exactly as long as the connection, while the service must outlive
  it. So ssh starts `kapelle --serve` (no Qt loaded, single-instance check
  skipped), which is only how ssh gets in: it connects to the service over
  a Unix socket in `$XDG_RUNTIME_DIR`, starting the service first if it
  isn't running, passes messages both ways, and **exits as soon as the
  connection ends**. It does no work and holds nothing. *(Considered:
  ssh's socket forwarding straight to the service's socket, with systemd
  socket activation to start it; no relay, but the package would have to
  install and enable a user unit. The relay needs nothing set up on the
  PC.)*
- **The service** is started in the user's systemd instance
  (`systemd-run --user`), not in the ssh session, so ssh ending doesn't
  end it. For it to outlive the user being logged out of the PC entirely,
  lingering must be on (`loginctl enable-linger`); Kapelle never turns it
  on, but "Test" and the machine's page say when it is off and what that
  means.
- It owns: the shell sessions, every job (command, folder, start, end,
  exit status, output written to disk as it comes), the read records for
  the Edit rules, the invisible screen, and results of calls that
  finished while no laptop was connected.
- It quits after 30 minutes with no connection, no running job and no app
  on the invisible screen. *(My call, in the spirit of the idle close.)*
  Finished jobs' output is kept 7 days or until it passes 1 GB, oldest
  first. *(My call.)*
- It runs alongside the PC's own Kapelle window, if one is open, without
  touching it: separate process, separate socket, its own small database
  file for jobs under the profile's data folder. `--serve` takes
  `--profile` like the app (default: the default profile); the machine
  id the hello reports is that profile's, read from its database (made
  there if the PC's Kapelle has never started).
- Results of calls no laptop has collected are kept 7 days, like
  finished jobs' output.

## The connection

- **One ssh connection per machine**, opened when a PC project is first
  used and kept while any thread of that machine has a live session or a
  running job.
- **The protocol is binary: CBOR with numbered fields** (chosen by the
  user, who wants protocols Kapelle controls to be data-efficient). Only
  Kapelle is on both ends; agents never see it (they talk MCP, which is
  JSON-RPC and not Kapelle's to choose). Messages are plain Rust types
  deriving `minicbor`'s `Encode`/`Decode`, each field with a fixed number
  (`#[n(0)] job: JobId`) that is never reused; unknown numbers are skipped
  on decoding. File contents, command output and images travel as CBOR
  byte strings, raw: no escaping, no base64. Each message is a frame
  (a length, then the CBOR) on the ssh stream; a frame is at most 16 MiB
  and larger contents (a big file read, a long output) are sent in
  pieces. *(The core design's JSON rule is for its commands and events,
  which the Android client will read; this protocol is separate.)*
- **What goes over it**: a hello first (both sides' machine ids, Kapelle
  versions and protocol version; its field numbers are fixed forever, so
  any two versions can read each other's hello). Then requests with ids,
  their results, and events (job output, job ended, screen changed). Many
  calls are in flight at once.
- **Reading it**: at debug log level both ends log each message decoded
  (contents cut short), and `kapelle --decode <file>` prints a captured
  stream as text. *(My call: binary traffic must still be readable when
  something goes wrong.)*
- **Versions** *(my call)*: what must match is the protocol version, not
  Kapelle's. Changes are additive (new fields and messages are ignored by
  an older side: new fields get new numbers, new messages new variants),
  and the protocol version goes up only for a change that
  breaks that; then the hello is refused with both Kapelle versions named
  ("the Kapelle on PC is 0.1.0, this one is 0.2.0; update the older
  one"). The `--serve` relay passes messages through without reading
  them past the hello, so a newer relay works with an older running
  service. A service is never restarted while it has running jobs: after
  an upgrade of the PC the old service keeps serving until it is idle and
  quits, and the next connection starts the new one.
- **Calls survive disconnects.** Each call has an id from the laptop. If
  the connection drops, the laptop keeps the call waiting (Claude Code is
  still waiting for its result), and the PC keeps the call's result until
  the laptop has acknowledged it. On reconnect the laptop sends what it
  is still waiting for and the last output offset it has per job; the PC
  answers with the results and the output since then.
- **Reconnecting** starts by itself: when the laptop wakes or the network
  comes back, then with backoff up to once a minute. "Reconnect" tries at
  once.
- **While disconnected**: the sidebar marks the machine's projects, the
  thread header reads "PC disconnected 14 min ago · 2 jobs running there"
  with Reconnect, and job rows say their state is as of the disconnect.
  A turn waiting on the PC just waits. If Claude Code gives up on the
  call (its MCP timeout), the call fails with "PC disconnected", the turn
  goes on or ends as Claude Code decides, and the core design's rules for
  failures apply. The builder sets Claude Code's MCP tool timeout for
  these sessions as long as it allows, if it has such a setting.
- **The reader** asks the PC for the file; disconnected, it says so.

## GUI apps

- **The invisible screen**: one per PC project, started by the service
  when an app first needs a display: a Wayland compositor with no monitor,
  which apps (and the GPU they render with) use normally, and which can be
  screenshotted without touching the PC's real desktop. KWin can do this
  (`kwin_wayland --virtual`, present on Plasma), but must not clash with
  the PC's running KWin (its own D-Bus session at least); a wlroots
  compositor run headless is the fallback if KWin can't. Chosen by the
  spike below; whatever is used must already be on the PC.
- Jobs get `WAYLAND_DISPLAY` for that screen (and `DISPLAY` for X11
  apps, if the compositor offers Xwayland), so the agent just runs the
  app.
- **If no invisible screen can be had** on the PC (the spike fails and
  nothing suitable is installed): GUI apps open on the PC's real desktop
  when the user is logged in there, screenshots are taken there, and the
  machine's page says why. *(My call: the stage still ships; the user
  sees windows appear on the PC.)*
- **"Show me"** on a job's row starts the same command in the same folder with `waypipe ssh <destination>`,
  window on the laptop. It lives as long as the connection and is not one
  of the agent's jobs. waypipe must be installed on both machines;
  without it, the button says what is missing.

## How it's built

- **New modules**: `remote` (the protocol's messages, shared by both
  ends), `remote::client` (the laptop's connection per machine),
  `remote::server` (the PC service: jobs, shells, screen, results),
  `tools` (the tool implementations the PC runs, and the MCP server the
  laptop serves). None depends on Qt. Changes: `store` (a project's
  machine), `agent::claude` (the extra flags for PC projects, the tool
  name mapping), `service` (routing file reads and folder checks), the
  QML (machines page, folder list, disconnected marks, job rows, "Show
  me").
- **New crates**: `minicbor` (with its derive), the ripgrep family above, an MCP implementation if a
  small one fits (otherwise MCP's JSON-RPC by hand; it is a few methods).
- **The ssh command is configurable** (`sshCommand` in `config.json`,
  default `ssh`), which is also how the tests swap it.

## Spikes before the plan

These decide details the plan depends on; each is a short throwaway:

1. **Claude Code with its tools replaced**: `--tools` cut down plus the
   `kapelle` MCP tools, on a small real task. Does the model use them
   well; do built-in subagents (Explore and the like) get them; what is
   the MCP tool-call timeout and can it be raised; does `can_use_tool`
   arrive for MCP tools in each mode; do image results reach the model.
   Is the appended system prompt kept on `--resume` (it is recorded once;
   the builder passes it on every start either way). *If subagents can't
   get the tools*, the appended prompt tells the agent to give file work
   on the PC only to subagents that can, and the stage ships; if
   `can_use_tool` doesn't arrive in some mode, that mode is offered for
   PC projects only once it does. Neither reopens the approach. *(My
   calls.)*
2. **The invisible screen on Plasma**: `kwin_wayland --virtual` beside a
   running desktop; a GPU app (a Vulkan demo) renders in it; a screenshot
   of the screen and of one window.
3. **The service outliving ssh**: `systemd-run --user` from an ssh
   session, with and without lingering, with the PC's desktop logged in
   and logged out.
4. **waypipe** from a program without a terminal, to an app on the PC.

## Testing

- The protocol: every message round-trips through CBOR; a message with
  fields and variants an older side doesn't know decodes there with them
  skipped; a frame split across reads, and one over the limit; hello
  refusals; `--decode` on a recorded stream.
- The tools against the recorded behaviour of Claude Code's own (a
  corpus of inputs and expected outputs per tool, recorded from 2.1.332
  by the builder): Read's format, Edit's uniqueness and read-first rules,
  Grep's modes.
- The connection with the ssh command swapped for one that runs
  `kapelle --serve` locally and can be cut on cue: a job survives a cut;
  output since the cut arrives on reconnect; a call that finished during
  the cut returns its result; a machine id that changed is refused.
- The service starts and stops without Qt, like `--headless`.
- An opt-in live test (`KAPELLE_LIVE=1`): a real Claude Code turn on
  Haiku, in a temporary folder reached through `ssh localhost`, that reads,
  edits and runs a file.
- No test touches a real project or a real second machine.

### Performance

- A tool call adds under 5 ms on top of the network round trip.
- The PC service idles under 20 MB and makes no wakeups beyond ssh
  keepalives.
- Measured into `PERF_LEDGER.md` as the core is.

## Left for later stages

- **Codex** (stage 3): whether Codex's built-in tools can be replaced the
  same way is checked then; the tools and protocol are provider-neutral.
- **The tool server** (stage 5): subagents across providers and secret
  requests join the `kapelle` MCP server built here.
- **Remote access** (stage 7): one Kapelle driving another's threads,
  pairing, the relay and the Android app. The PC service and its protocol
  are a start for it, not the whole of it.

## Left to the builder

The QML and its layout, the exact tool schemas (recorded from Claude
Code), the database details, the protocol's message names, the folder
list's look, the wording of notices, the backoff curve.
