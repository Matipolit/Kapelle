# Kapelle Stage 2, Plan 1: the spikes and the link between two Kapelles

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settle the four open questions the design names by throwaway spikes, then build the link: a laptop Kapelle reaching the PC's Kapelle over ssh, running commands there as jobs that outlive the connection, and catching up after a disconnect. It ends with `kapelle --check-machine <ssh destination>` working against the real PC.

**Architecture:** Everything new is in `kapelle-core` under `src/remote/`, with no Qt. The PC side is a long-running **remote service** (`kapelle --remote-service`, started through `systemd-run --user`) that owns jobs. ssh starts `kapelle --serve`, a relay that only copies bytes between ssh and the service's Unix socket and exits with the connection. The laptop side is a **link** per machine that dials ssh, says hello, sends calls, and re-sends unacknowledged calls after a reconnect. The protocol is length-prefixed CBOR frames (`minicbor`, numbered fields).

**Tech Stack:** Rust 2024, tokio (current-thread), `minicbor` (derive), `inotify` (stream), rusqlite (bundled), libc.

**Spec:** `docs/superpowers/specs/2026-11-25-kapelle-remote-projects-design.md` (approved, `f1abc52`). Also read the core design (`2026-11-25-kapelle-core-design.md`) for the service pattern and the stage 1 plan's Global Constraints, which still apply.

**Before starting:** the main checkout had another session's uncommitted work in `agent/claude`, `service`, `protocol.rs`, `config.rs`-adjacent files and `main.rs` while this plan was written. Start only after that work is committed, in a git worktree made per the worktree rule below; read the current `config.rs`, `main.rs` and `service/mod.rs` before Tasks 7 and 11, as names there may have moved.

## Global Constraints

- `kapelle-core` never depends on anything Qt; `src/remote/` likewise. `cargo tree -p kapelle-core` shows no `qtbridge` or `cxx`.
- Every protocol message is a Rust type deriving `minicbor::{Encode, Decode}` with every field numbered (`#[n(0)]`) and every enum variant numbered. A number is never reused. Fields added after protocol version 1 are `Option<T>` or `#[cbor(default)]`. A frame whose message is an enum variant this side doesn't know is skipped (logged at debug), never an error.
- `PROTOCOL_VERSION = 1`. The `Hello` message's fields are fixed forever: `n(0)` machine id, `n(1)` Kapelle version, `n(2)` protocol version.
- A frame is a 4-byte big-endian length, then that many bytes of CBOR. At most 16 MiB (`MAX_FRAME = 16 * 1024 * 1024`). Job output travels in pieces of at most 64 KiB (`OUTPUT_PIECE = 64 * 1024`); a read of job output returns at most 1 MiB.
- Ids (`model::Id`) are encoded as 16-byte CBOR byte strings; job output as CBOR byte strings, never text.
- No network port on either machine. Sockets live in `$XDG_RUNTIME_DIR/kapelle/<profile>/`, a directory made with mode 0700.
- ssh is run as `<sshCommand> -T -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=2 <destination> kapelle --serve --profile <profile>`. Nothing else is ever put on ssh's command line; commands to run travel inside the protocol.
- Jobs run as `bash -lc <command>` in their own process group, stdout and stderr written straight to the job's log file. Stopping a job: SIGTERM to the group, SIGKILL 5 s later.
- **Nothing on the PC is stopped because a connection dropped.** Only `StopJob`, `Cancel` of a foreground call, or the job's own end.
- Reconnect backoff: 1, 2, 4, 8, 16, 32, then 60 s, never longer; reset after a connection that said hello.
- Remote service: quits after 30 minutes with no connection and no running job (`idle_quit`); finished jobs' logs and unacknowledged results are kept 7 days, and finished logs are trimmed oldest first to 1 GB in total.
- No periodic timers: every wake-up is a deadline computed from state (idle quit, the next reconnect, the SIGKILL after a SIGTERM). File growth is noticed through inotify.
- Exact copy:
  - protocol mismatch: `The Kapelle on {name} is {theirs}, this one is {ours}; update the older one.`
  - machine mismatch: `{name} answered as a different computer than before, so Kapelle won't send it anything. If that is expected, remove the machine and add it again.`
  - a call whose job was running when the PC's service stopped: `The PC's Kapelle stopped while this ran; what happened to it is unknown.`
  - a result the PC no longer has: `The PC no longer has this result (kept 7 days).`
- No test reaches another machine or a real ssh server. Core tests run the service and the link in-process over Unix sockets; the app's test uses `crates/app/tests/fake_ssh.sh`.
- Commits: `Area: what changed`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Worktrees: right after `git worktree add`, `ln -s <main checkout>/target target` and add `target` to `.git/info/exclude`; never `cargo clean` there.
- Steps marked **(Mateusz)** need the user at the PC or the laptop; the executor prepares everything, asks, and waits.

## Review Focus

1. **A job that writes a lot, or bytes that aren't text** (a build's 50 MB log, a binary dump): the log holds exactly those bytes, the service's memory doesn't grow with it, and a reader gets them in order by offset. → Task 8.
2. **The laptop reconnects before the PC noticed the old connection died** (Wi-Fi roaming): the new connection from the same laptop replaces the old one at once, and nothing is delivered twice or lost. → Task 9.
3. **A call sent just as the connection dropped**: re-sent after reconnect, and the command runs once, not twice. → Task 9.
4. **Commands with quotes, `$`, newlines and non-ASCII**: run exactly as written, because only `kapelle --serve --profile <name>` ever crosses ssh's command line. → Tasks 8, 11.
5. **The PC rebooted while a job ran**: on the service's next start the job is marked lost, and a call waiting on it gets the "stopped while this ran" copy instead of running the command again. → Task 9.

## File Structure

```
crates/core/Cargo.toml                 + minicbor (derive, std), inotify (stream); tokio + "net", "fs", "signal"
crates/core/src/config.rs              + MachineConfig, Config.machines, Config.ssh_command, Paths.runtime_dir
crates/core/src/remote/mod.rs          constants, re-exports
crates/core/src/remote/frame.rs        read_frame / write_frame
crates/core/src/remote/wire.rs         Hello, ToPc, ToLaptop, Request, Reply, Outcome, JobInfo, JobStatus; Id codec
crates/core/src/remote/decode.rs       describe(): a message as one line of text; decode_stream() for --decode
crates/core/src/remote/server/mod.rs   the remote service: socket, clients, calls, idle quit
crates/core/src/remote/server/jobs.rs  starting, stopping, watching jobs; their log files
crates/core/src/remote/server/store.rs remote.sqlite: jobs, calls and held results; retention
crates/core/src/remote/relay.rs        --serve: find or start the service, copy bytes
crates/core/src/remote/link.rs         the laptop's side: Dial, SshDial, Link, LinkHandle, LinkEvent
crates/core/tests/remote_common/mod.rs in-process service + cuttable dial
crates/core/tests/remote_*.rs          the tests named below
crates/app/src/main.rs                 + --serve, --remote-service, --decode, --check-machine
crates/app/tests/fake_ssh.sh           ssh stand-in
crates/app/tests/remote.rs             the binary end to end
NOTES.md                               + "Projects on another machine": spike results
PERF_LEDGER.md                         + the link's numbers
```

---

## Part A: the spikes

Spikes are throwaway: their code lives in `/tmp/kapelle-spikes/` and is not committed. Each records what it found in `NOTES.md` under a new heading `## Projects on another machine (spikes, 2026-11-…)`, one subsection per spike, ending with the decision it makes for plans 2–4. Only the `NOTES.md` change is committed.

### Task 1: Spike — Claude Code with its tools replaced

**Files:** Modify: `NOTES.md`. Throwaway: `/tmp/kapelle-spikes/1/mcp_tools.py`, `/tmp/kapelle-spikes/1/run.sh`.

Runs on this laptop with the installed Claude Code (2.1.332) on Haiku; a few cents.

- [ ] **Step 1: A minimal stdio MCP server** in Python (`python3 -I`), JSON-RPC 2.0 over stdin/stdout, answering `initialize`, `notifications/initialized`, `tools/list`, `tools/call`. Tools named `Read`, `Bash`, `Sleep` (sleeps the given seconds, then answers) and `Shot` (returns an MCP `image` content block: any small PNG). `Read`/`Bash` act on a folder given in argv. Log every request to `/tmp/kapelle-spikes/1/mcp.log`.
- [ ] **Step 2: Find the built-in tool names.** Run one `initialize`-only session as `tools/probe_claude.py` does and copy the `tools` list from the `system/init` message. Write in NOTES.md the exact list to keep for PC projects (everything except `Bash`, the background-shell tools, `Read`, `Edit`, `Write`, `Glob`, `Grep`, `NotebookEdit`, and any language-server tool) and the list turned off.
- [ ] **Step 3: A turn with the tools replaced.** In an empty temp folder (the "stand-in") run the core design's streaming flags plus `--tools <kept list> --mcp-config '{"mcpServers":{"kapelle":{"command":"python3","args":["-I","/tmp/kapelle-spikes/1/mcp_tools.py","<target folder>"]}}}' --append-system-prompt "<the design's 'where you are' text, filled in>"` and ask: "Read notes.txt and tell me its second line, then run `uname -a`." Record: did it call `mcp__kapelle__Read` and `mcp__kapelle__Bash`, the exact tool names in the stream, and whether it tried a built-in.
- [ ] **Step 4: Subagents.** Ask: "Use the Explore agent to find which file in the folder mentions 'kapelle-spike'." Record whether the subagent's messages show `mcp__kapelle__*` calls, or failure.
- [ ] **Step 5: Permission prompts.** Repeat Step 3 with `--permission-mode manual`, then `acceptEdits`, then `bypassPermissions`. Record for each whether a `can_use_tool` control request arrives for `mcp__kapelle__Bash` and `mcp__kapelle__Read`.
- [ ] **Step 6: The MCP timeout.** Ask it to call `Sleep` with 700 seconds. Record when Claude Code gives up (if it does), its error text, and whether `MCP_TOOL_TIMEOUT=<ms>` in the environment changes that (try 3,600,000).
- [ ] **Step 7: Images.** Ask it to call `Shot` and describe the picture. Record whether the description matches.
- [ ] **Step 8: Resume.** `--resume` the session from Step 3 with a different `--append-system-prompt`, ask "what folder are you working in?". Record which prompt it follows.
- [ ] **Step 9: Write the decisions** in NOTES.md: the kept tool list (Plan 2's `--tools` value), whether subagents get the tools (if not: Plan 2 uses the design's fallback wording), the modes in which `can_use_tool` arrives (Plan 2 offers only those for PC projects), the timeout and its env var (Plan 2 sets it), image results yes/no (Plan 4), the resume behaviour.
- [ ] **Step 10: Commit** `NOTES.md`: `Notes: Claude Code with its tools replaced by MCP ones`.

### Task 2: Spike — the invisible screen on the PC

**Files:** Modify: `NOTES.md`. Throwaway: `/tmp/kapelle-spikes/2/`.

**(Mateusz)**: the PC must be on, logged in to Plasma, reachable by ssh. Ask once for its ssh destination (the laptop's `~/.ssh/config` has `rtx`, `win`, `deck`; don't guess) and write it in NOTES.md. Nothing is installed on the PC; if a step needs a tool that isn't there, record that and move on.

- [ ] **Step 1:** Over ssh, list what's available: `kwin_wayland --version`, and `command -v` for `weston sway cage grim spectacle vkcube glxgears dbus-run-session Xwayland`. Record.
- [ ] **Step 2:** Start `dbus-run-session -- kwin_wayland --virtual --width 1920 --height 1080 --socket kapelle-screen-1 --xwayland` over ssh (no desktop session variables). Record whether it starts while the PC's own KWin runs, and any clash on D-Bus.
- [ ] **Step 3:** With `WAYLAND_DISPLAY=kapelle-screen-1`, run a GPU app present on the PC (`vkcube --wsi wayland` or the user's own GPU project; ask). Record whether it renders on the GPU (`nvidia-smi` or `radeontop` shows the process) and its frame rate if printed.
- [ ] **Step 4: Screenshots.** Try, in order, inside that D-Bus session: `spectacle -b -n -f -o /tmp/kapelle-spikes/2/full.png`; KWin's `org.kde.KWin.ScreenShot2` D-Bus call; `grim` if present. Copy any picture to the laptop and look at it. Record which works, and how to get one window only.
- [ ] **Step 5:** If KWin can't do Steps 2–4, try a wlroots compositor already installed (`sway --unsupported-gpu` with `WLR_BACKENDS=headless`, or `cage`), then `grim`. Record.
- [ ] **Step 6: Write the decision** in NOTES.md: the exact command that starts an invisible screen, the exact screenshot command (screen and one window), the environment apps need; or that none works, in which case Plan 4 uses the design's fallback (the PC's real desktop).
- [ ] **Step 7: Commit** `NOTES.md`: `Notes: an invisible screen on the PC`.

### Task 3: Spike — a service that outlives ssh

**Files:** Modify: `NOTES.md`.

**(Mateusz)** for the logged-out part.

- [ ] **Step 1:** From the laptop: `ssh -T -o BatchMode=yes <pc> 'echo $XDG_RUNTIME_DIR; systemd-run --user --unit=kapelle-spike --collect --quiet sleep 900; echo started'`. Then `ssh <pc> systemctl --user is-active kapelle-spike` after the first ssh ended. Record.
- [ ] **Step 2:** Same with `setsid -f sleep 900` instead of `systemd-run`; record whether it survives the ssh session ending.
- [ ] **Step 3:** Record whether lingering is on: `test -e /var/lib/systemd/linger/$USER`.
- [ ] **Step 4 (Mateusz):** log out of the PC's desktop (or, if lingering is off, just note it). Repeat Step 1 while logged out; check after 1 minute; log back in and check again. Record.
- [ ] **Step 5:** Record whether `bash -lc 'echo $PATH'` run from a `systemd-run --user` unit gives the user's login `PATH` (does `cargo` resolve?).
- [ ] **Step 6: Write the decision**: start the service with `systemd-run --user --unit=kapelle-remote-<profile> --collect --quiet <exe> --remote-service --profile <profile>`, and whether `setsid -f` is a working fallback when `systemd-run` fails. Task 10 implements exactly what this records.
- [ ] **Step 7: Commit** `NOTES.md`: `Notes: a service on the PC outliving ssh`.

### Task 4: Spike — waypipe from Kapelle

**Files:** Modify: `NOTES.md`.

**(Mateusz)**: waypipe isn't installed on the laptop (checked 2026-11-25). Ask whether to skip this spike for now (Plan 4 is last) or whether they install waypipe on both machines first. Kapelle never installs it.

- [ ] **Step 1:** `waypipe --version` on both.
- [ ] **Step 2:** From a process without a terminal (`setsid -f` with stdin from `/dev/null`): `waypipe ssh <pc> -- <a GUI app on the PC>`. Record whether a window opens on the laptop and how long it takes.
- [ ] **Step 3:** The same with a GPU app (Task 2's). Record smoothness as the user describes it.
- [ ] **Step 4:** Cut the network (turn off Wi-Fi for 10 s). Record what happens to the app on the PC (quits? hangs?) and whether `waypipe` offers reconnecting in this version.
- [ ] **Step 5: Write the decision** (the exact command for "Show me") and **commit**: `Notes: waypipe from Kapelle`.

---

## Part B: the link

### Task 5: Frames and messages

**Files:**
- Modify: `crates/core/Cargo.toml` (`cargo add minicbor --features derive,std`; tokio gains `net`, `fs`, `signal`)
- Create: `crates/core/src/remote/{mod.rs,frame.rs,wire.rs,decode.rs}`; `pub mod remote;` in `lib.rs`
- Test: unit tests in `frame.rs`, `wire.rs`, `decode.rs`

**Interfaces:**
- Produces (`remote`): `PROTOCOL_VERSION: u32 = 1`, `MAX_FRAME: usize`, `OUTPUT_PIECE: usize`, `MAX_READ: usize = 1024 * 1024`.
- Produces (`remote::frame`): `async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Vec<u8>>>` (`None` at a clean end between frames; `InvalidData` over `MAX_FRAME`; `UnexpectedEof` inside a frame); `async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, body: &[u8]) -> io::Result<()>`.
- Produces (`remote::wire`), all `Encode + Decode + Clone + Debug + PartialEq`:
  - `struct Hello { n(0) machine: Id, n(1) kapelle: String, n(2) protocol: u32 }`
  - `type CallId = Id; type JobId = Id;`
  - `enum ToPc { n(0) Call { n(0) call: CallId, n(1) request: Request }, n(1) Ack { n(0) calls: Vec<CallId> }, n(2) Cancel { n(0) call: CallId }, n(3) Watch { n(0) job: JobId, n(1) from: u64 }, n(4) Unwatch { n(0) job: JobId } }`
  - `enum Request { n(0) Ping, n(1) Status, n(2) RunJob { n(0) dir: String, n(1) command: String, n(2) label: String, n(3) thread: Option<Id>, n(4) foreground: bool }, n(3) StopJob { n(0) job: JobId }, n(4) ListJobs { n(0) ended_since: Option<Ts> }, n(5) ReadOutput { n(0) job: JobId, n(1) from: u64, n(2) max: u32 } }`
  - `enum Reply { n(0) Pong, n(1) Status(n(0) MachineStatus), n(2) JobStarted { n(0) job: JobId }, n(3) JobFinished { n(0) job: JobInfo, n(1) tail: ByteVec }, n(4) Jobs { n(0) jobs: Vec<JobInfo> }, n(5) Output { n(0) from: u64, n(1) bytes: ByteVec, n(2) ended: bool }, n(6) Stopped }`
  - `enum Outcome { n(0) Done(n(0) Reply), n(1) Failed { n(0) message: String }, n(2) Expired }`
  - `enum ToLaptop { n(0) Result { n(0) call: CallId, n(1) outcome: Outcome }, n(1) Output { n(0) job: JobId, n(1) from: u64, n(2) bytes: ByteVec }, n(2) JobEnded { n(0) job: JobInfo } }`
  - `struct MachineStatus { n(0) kapelle: String, n(1) os: String, n(2) cpus: u32, n(3) lingering: bool }`
  - `struct JobInfo { n(0) id: JobId, n(1) dir: String, n(2) command: String, n(3) label: String, n(4) thread: Option<Id>, n(5) started_at: Ts, n(6) status: JobStatus, n(7) output_bytes: u64 }`
  - `enum JobStatus { n(0) Running, n(1) Exited { n(0) code: i32, n(1) ended_at: Ts }, n(2) Killed { n(0) signal: i32, n(1) ended_at: Ts }, n(3) Lost { n(0) noticed_at: Ts }, n(4) EndedUnknown { n(0) ended_at: Ts } }`
  - `enum Decoded<T> { Message(T), Skipped }` and `fn decode<T: Decode>(bytes: &[u8]) -> Result<Decoded<T>, minicbor::decode::Error>` (an unknown variant gives `Skipped`; `minicbor::decode::Error::is_unknown_variant`); `fn encode<T: Encode>(msg: &T) -> Vec<u8>`.
  - `mod id_cbor` (the `#[cbor(with = "id_cbor")]` codec: 16 bytes).
- Produces (`remote::decode`): `fn describe<T: Debug>(msg: &T) -> String` (one line; byte strings over 200 bytes shown as `<N bytes>`); `fn decode_stream(bytes: &[u8]) -> Vec<String>` (a captured stream: the first frame as `Hello`, then each as `ToPc` or `ToLaptop`, whichever decodes, one line each, `?` for neither).

- [ ] **Step 1: Write the failing tests**

```rust
// frame.rs
#[tokio::test] async fn frames_round_trip_and_end_cleanly()   // write 3 frames (0 bytes, 5 bytes, 70 KiB) to a duplex; read 3 equal ones, then None
#[tokio::test] async fn a_frame_split_across_reads_arrives_whole() // duplex with capacity 7: one 1 MiB frame
#[tokio::test] async fn a_frame_over_the_limit_is_refused()  // header says MAX_FRAME + 1 → InvalidData, body not read
#[tokio::test] async fn an_end_inside_a_frame_is_an_error()  // header 10, 4 bytes, close → UnexpectedEof
// wire.rs
#[test] fn every_message_round_trips()     // one value of every ToPc, ToLaptop, Request, Reply, Outcome, JobStatus variant; Hello
#[test] fn ids_are_sixteen_bytes()         // encode(&Hello{..}) contains the uuid's 16 bytes as a CBOR bstr (0x50 prefix)
#[test] fn output_is_bytes_not_text()      // Reply::Output with [0xff, 0x00, 0xfe] round-trips exactly
#[test] fn newer_fields_are_skipped()      // a test-only `JobInfoV2` = JobInfo's fields + n(8) gpu: String; encode V2, decode as JobInfo → equal to the V1 part
#[test] fn newer_messages_are_skipped()    // a test-only `ToLaptopV2` with n(3) ScreenChanged{..}; decode::<ToLaptop> → Decoded::Skipped
#[test] fn hello_never_changes()           // encode(&Hello{machine: fixed id, kapelle: "0.1.0", protocol: 1}) == a byte literal pinned in the test
// decode.rs
#[test] fn a_captured_stream_reads_as_text() // frames: Hello, ToPc::Call(Ping), ToLaptop::Result(Done(Pong)) → 3 lines; the call line contains "Ping"
#[test] fn long_bytes_are_shortened()        // describe of Reply::Output with 5000 bytes contains "<5000 bytes>"
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core remote::` — Expected: compile errors (nothing defined).
- [ ] **Step 3: Implement** the interfaces above. Structs and enums use minicbor's default array encoding. `ByteVec` is `minicbor::bytes::ByteVec`. `Ts` is `model::Ts`.
- [ ] **Step 4: Run** `cargo test -p kapelle-core remote::` — Expected: PASS. Also `cargo tree -p kapelle-core | grep -E 'qt|cxx'` prints nothing.
- [ ] **Step 5: Commit** `Remote: frames and the protocol's messages in CBOR`.

### Task 6: Where things live: runtime folder, machines in the config

**Files:**
- Modify: `crates/core/src/config.rs`
- Test: its unit tests

**Interfaces:**
- Produces: `Paths.runtime_dir: PathBuf` — `dirs::runtime_dir()/kapelle/<profile>` (`default` as the profile's folder name too), falling back to `data_dir/run`; `Paths::remote_socket(&self) -> PathBuf` (`runtime_dir/remote.sock`); `Paths::remote_lock(&self) -> PathBuf` (`runtime_dir/remote.lock`); `Paths::remote_database(&self) -> PathBuf` (`data_dir/remote.sqlite`); `Paths::job_logs(&self) -> PathBuf` (`data_dir/jobs`); `fn ensure_private_dir(path: &Path) -> io::Result<()>` (creates with mode 0700, and sets 0700 if it exists).
- Produces: `struct MachineConfig { name: String, ssh: String, profile: Option<String>, id: Option<Id> }` (serde camelCase); `Config.machines: Vec<MachineConfig>` (default empty); `Config.ssh_command: String` (default `"ssh"`).

- [ ] **Step 1: Write the failing tests**: `runtime_paths_per_profile` (with `XDG_RUNTIME_DIR` set: `default` → `<run>/kapelle/default/remote.sock`, `t` → `<run>/kapelle/t/remote.sock`); `private_dirs_are_private` (mode after `ensure_private_dir` is `0o700`, also for a dir that existed as 0755); `machines_load_and_default` (a config file without `machines` loads with `[]` and `sshCommand` `"ssh"`; one with `{"machines":[{"name":"PC","ssh":"rtx"}]}` loads `profile: None, id: None`; save → load round-trips).
- [ ] **Step 2: Run** `cargo test -p kapelle-core config::` — FAIL (unknown fields/functions).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS, and the whole `cargo test -p kapelle-core` still passes.
- [ ] **Step 5: Commit** `Config: machines, the ssh command and the runtime folder`.

### Task 7: The remote service's store

**Files:**
- Create: `crates/core/src/remote/server/store.rs` (and `server/mod.rs` declaring it)
- Test: its unit tests

**Interfaces:**
- Produces: `struct JobStore` with `fn open(path: &Path) -> rusqlite::Result<JobStore>` (WAL; tables `jobs(id TEXT PRIMARY KEY, body BLOB NOT NULL, pid INTEGER, pid_start INTEGER, ended_at INTEGER)` with `body` the CBOR of `JobInfo`, and `calls(id TEXT PRIMARY KEY, job TEXT, result BLOB, finished_at INTEGER)` with `result` the CBOR of `Outcome`), and:
  - `fn put_job(&self, job: &JobInfo, pid: Option<(i32, u64)>)`, `fn job(&self, id: JobId) -> Option<JobInfo>`, `fn jobs(&self, ended_since: Option<Ts>) -> Vec<JobInfo>` (all running, plus those ended at or after `ended_since`; all when `None`), `fn running(&self) -> Vec<(JobInfo, Option<(i32, u64)>)>`
  - `fn record_call(&self, call: CallId, job: Option<JobId>)`, `fn call(&self, call: CallId) -> Option<CallRecord>` where `struct CallRecord { job: Option<JobId>, result: Option<Outcome> }`, `fn finish_call(&self, call: CallId, outcome: &Outcome, at: Ts)`, `fn ack(&self, calls: &[CallId])` (deletes them), `fn unacked_results(&self) -> Vec<(CallId, Outcome)>`
  - `fn sweep(&self, now: Ts, logs: &Path, keep_days: u32, max_bytes: u64)` — deletes results finished more than `keep_days` ago; for finished jobs ended more than `keep_days` ago, deletes the log file and the row; then deletes logs of finished jobs, oldest ended first, until the logs' total is at most `max_bytes` (rows stay, `output_bytes` kept, log gone).

- [ ] **Step 1: Write the failing tests**: `jobs_round_trip` (put, get, list with `ended_since` filters a job ended before it out); `calls_hold_results_until_acked` (record, finish, `unacked_results` has it, ack, gone; `call()` after ack is `None`); `sweep_by_age` (a result 8 days old goes, 6 days stays; a job ended 8 days ago loses row and log); `sweep_by_size` (three finished logs of 400 bytes, `max_bytes` 900 → oldest log deleted, the two newer stay, running job's log never touched even if older).
- [ ] **Step 2: Run** `cargo test -p kapelle-core remote::server::store` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `Remote: the PC side's store of jobs and held results`.

### Task 8: Jobs

**Files:**
- Create: `crates/core/src/remote/server/jobs.rs`; `cargo add inotify --features stream -p kapelle-core`
- Test: `crates/core/tests/remote_jobs.rs`

**Interfaces:**
- Consumes: `JobStore` (Task 7), `Paths::job_logs` (Task 6), wire types (Task 5).
- Produces: `struct Jobs` with
  - `fn new(store: Rc<JobStore>, logs: PathBuf, clock: Arc<dyn Clock>, ended: UnboundedSender<JobInfo>) -> Jobs`
  - `fn start(&mut self, dir: &str, command: &str, label: &str, thread: Option<Id>, foreground: bool) -> Result<JobInfo, String>` — `bash -lc <command>` with `current_dir(dir)`, `process_group(0)`, stdin `/dev/null`, stdout and stderr both the log file `<logs>/<job id>.log` (opened append), so output never passes through the service. Records pid and its start time (field 22 of `/proc/<pid>/stat`). A missing `dir` is `Err("No folder {dir} on this machine.")`.
  - `fn stop(&mut self, job: JobId)` — SIGTERM to the group, SIGKILL after 5 s if still there.
  - `fn adopt_on_start(&mut self)` — for every row still `Running`: pid alive with the same start time → watched through `pidfd_open` until it ends, then `EndedUnknown`; otherwise `Lost { noticed_at: now }`.
  - `fn watch(&mut self, job: JobId, from: u64) -> impl Stream<Item = (u64, Vec<u8>)>` — pieces of at most `OUTPUT_PIECE` from the log from `from`, then more as inotify reports the file grew, ending after the job ended and the file is read to its end.
  - `fn read(&self, job: JobId, from: u64, max: u32) -> io::Result<(Vec<u8>, bool)>` — at most `min(max, MAX_READ)` bytes; `true` when the job has ended and this reaches the end.
  - Every job's end updates the store (`Exited`/`Killed` with `ended_at`, `output_bytes`) and is sent on `ended`.

- [ ] **Step 1: Write the failing tests** (current-thread tokio, temp dirs):

```rust
#[tokio::test] async fn a_job_runs_in_its_folder_and_ends_with_its_code()      // command "pwd; exit 3" → ended: Exited{code:3}; log == "<dir>\n"
#[tokio::test] async fn output_is_kept_byte_for_byte()                         // printf '\377\000x' → log bytes [0xff,0,b'x']
#[tokio::test] async fn commands_run_exactly_as_written()                      // printf '%s|' "it's" "$HOME" 'a"b' 'zażółć' and a literal newline → "it's|<home>|a\"b|zażółć|..."
#[tokio::test] async fn a_lot_of_output_reaches_a_watcher_in_order()           // head -c 50000000 /dev/urandom | tee: watcher's pieces concatenated == log; every piece <= OUTPUT_PIECE; offsets contiguous
#[tokio::test] async fn stopping_kills_the_whole_group()                       // "sleep 1000 & sleep 1000; wait" → stop → ended Killed{signal: 15} within 2 s; no process of the group left (kill(-pgid, 0) fails)
#[tokio::test] async fn stop_escalates_to_sigkill()                            // "trap '' TERM; sleep 1000" (paused time: advance 5 s) → Killed{signal: 9}
#[tokio::test] async fn a_missing_folder_is_refused()                          // dir "/nonexistent" → Err("No folder /nonexistent on this machine.")
#[tokio::test] async fn jobs_of_a_service_that_died_are_lost_or_adopted()     // store row Running with pid 999999 → Lost; row with a live `sleep` spawned by the test (its real start time) → stays Running, then EndedUnknown when the test kills it
#[tokio::test] async fn reading_stops_at_the_limit()                            // 3 MiB log, read(from 0, max u32::MAX) → 1 MiB, ended false
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test remote_jobs` — FAIL.
- [ ] **Step 3: Implement.** Memory use is bounded by one piece per watcher; nothing buffers a job's whole output.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `Remote: jobs that write to disk and outlive whoever started them`.

### Task 9: The remote service

**Files:**
- Modify: `crates/core/src/remote/server/mod.rs`
- Create: `crates/core/tests/remote_common/mod.rs`, `crates/core/tests/remote_service.rs`

**Interfaces:**
- Consumes: Tasks 5–8.
- Produces (`remote::server`):
  - `struct ServerConfig { paths: Paths, machine: Id, kapelle: String, clock: Arc<dyn Clock>, idle_quit: Duration, keep_days: u32, max_log_bytes: u64 }` with `ServerConfig::new(paths, machine)` giving 30 min, 7 days, 1 GiB and `CARGO_PKG_VERSION`.
  - `async fn serve(config: ServerConfig) -> Result<(), ServeError>`; `enum ServeError { AlreadyRunning, Io(io::Error), Store(String) }`. Takes the `remote_lock` with `flock(LOCK_EX | LOCK_NB)` (held → `AlreadyRunning`), runs `adopt_on_start` and `sweep`, removes a stale socket file, listens on `remote_socket`, and returns when idle for `idle_quit` (no client, no running job, no unacknowledged foreground call still running) or on SIGTERM.
  - Per client: reads `Hello`, answers with its own; a different `protocol` → answers, then closes. A client whose hello carries the same laptop machine id as a connected one replaces it (the old one is closed at once). After hello, sends every unacknowledged result (`ToLaptop::Result`) at once.
  - `Call`: a call id already recorded is not run again: with a result → the result is sent; still running → its result is sent when it comes; recorded with a `Lost` job → `Failed` with the "stopped while this ran" copy. New calls: `Ping` → `Pong`; `Status` → `MachineStatus` (os from `/etc/os-release` `PRETTY_NAME`, `cpus` from `std::thread::available_parallelism`, `lingering` from `/var/lib/systemd/linger/$USER` existing); `RunJob { foreground: false }` → `JobStarted` at once; `RunJob { foreground: true }` → `JobFinished` with the last 64 KiB of output as `tail` when it ends; `StopJob` → `Stopped`; `ListJobs`, `ReadOutput` as named. A result is sent to the connected client of the laptop that made the call, or held.
  - `Cancel { call }` of a running foreground call stops its job. `Watch` streams `ToLaptop::Output` from `from`; `Unwatch` ends it. `JobEnded` goes to every connected client.
- Produces (test support, `tests/remote_common`): `fn start_service(dir: &Path) -> (Paths, JoinHandle<()>)` (a `ServerConfig` in a temp dir, spawned on a `LocalSet`); `async fn raw_client(paths: &Paths, laptop: Id) -> (FramedRead, FramedWrite)` helpers that say hello and exchange `ToPc`/`ToLaptop` frames directly.

- [ ] **Step 1: Write the failing tests** (`remote_service.rs`), talking frames directly to the socket:

```rust
#[tokio::test] async fn hello_and_ping()                                          // Hello{protocol:1} → Hello with the service's machine id; Ping → Done(Pong)
#[tokio::test] async fn another_protocol_is_answered_then_closed()               // Hello{protocol:2} → its Hello{protocol:1}, then end of stream
#[tokio::test] async fn a_foreground_job_survives_its_connection()               // RunJob{fg, "sleep 1; echo done"}, drop the connection at once; reconnect after 2 s with the same laptop id → Result{Done(JobFinished{status Exited 0, tail "done\n"})} arrives unasked
#[tokio::test] async fn a_call_sent_twice_runs_once()                             // same Call (same id, "echo x >> <tmp>/count") on two connections in turn → count file has one line; both get the result
#[tokio::test] async fn acked_results_are_not_sent_again()                        // get result, Ack, reconnect → nothing arrives within 200 ms
#[tokio::test] async fn the_same_laptop_replaces_its_old_connection()            // connect A, connect B with same laptop id → A's stream ends; B gets results
#[tokio::test] async fn a_reboot_loses_running_jobs_and_says_so()                // stop the service while a foreground "sleep 100" runs (kill its group too), start again, re-send the same Call → Failed with the exact "stopped while this ran" copy
#[tokio::test] async fn cancel_stops_a_foreground_job()                           // RunJob{fg, sleep 100}, Cancel → Done(JobFinished{status Killed 15})
#[tokio::test] async fn watching_from_an_offset()                                 // background "printf abcdef", Watch{from: 2} → Output pieces concatenated == "cdef"
#[tokio::test] async fn only_one_service_per_profile()                           // second serve() on the same Paths → Err(AlreadyRunning)
#[tokio::test(start_paused = true)] async fn idles_out_after_thirty_minutes()    // no clients: advance 29 min → still running; 31 → serve() returned
#[tokio::test(start_paused = true)] async fn never_idles_out_with_a_job_running() // background sleep job; advance 40 min → still running
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test remote_service` — FAIL.
- [ ] **Step 3: Implement.** One tokio task per client on the service's `LocalSet`; all state on the service's own task, clients talk to it by channel (the core service's pattern). Every received and sent message is logged at debug through `decode::describe`.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `Remote: the PC side's service`.

### Task 10: The relay and starting the service

**Files:**
- Create: `crates/core/src/remote/relay.rs`
- Test: `crates/core/tests/remote_relay.rs`

**Interfaces:**
- Produces: `async fn relay<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(paths: &Paths, starter: &dyn Starter, input: R, output: W) -> io::Result<()>` — connects to `remote_socket`; if that fails, calls `starter.start()` and retries the connection every 50 ms for at most 5 s; then copies bytes both ways (`tokio::io::copy` in both directions) and returns as soon as either side ends.
- Produces: `trait Starter { fn start(&self) -> io::Result<()>; }`; `struct SystemdStarter { exe: PathBuf, profile: String }` running exactly the command Task 3 recorded (expected: `systemd-run --user --unit=kapelle-remote-<profile> --collect --quiet <exe> --remote-service --profile <profile>`), falling back to `setsid -f` if Task 3 found that works and `systemd-run` fails; `struct DirectStarter(Box<dyn Fn() -> io::Result<()>>)` for tests.
- The relay reads nothing it copies; it never logs contents.

- [ ] **Step 1: Write the failing tests**: `relays_to_a_running_service` (service up; relay over a duplex; Hello/Ping round trip through it); `starts_the_service_when_absent` (no service; `DirectStarter` spawns `serve` on the LocalSet; Ping works; starter called once); `gives_up_after_five_seconds` (starter that does nothing → error within 5.5 s, paused time); `ends_with_its_connection` (drop the duplex's far end → `relay` returns; the service keeps running).
- [ ] **Step 2: Run** `cargo test -p kapelle-core --test remote_relay` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `Remote: the relay ssh starts, and starting the service`.

### Task 11: The link on the laptop

**Files:**
- Create: `crates/core/src/remote/link.rs`
- Test: `crates/core/tests/remote_link.rs`

**Interfaces:**
- Consumes: Tasks 5, 6, 9 (tests use `remote_common`).
- Produces:
  - `trait Dial: Send + Sync { fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<(Box<dyn AsyncRead + Unpin + Send>, Box<dyn AsyncWrite + Unpin + Send>)>> + Send>>; }`
  - `struct SshDial { ssh_command: String, destination: String, profile: String }` with `fn args(&self) -> Vec<String>` returning exactly `["-T", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2", <destination>, "kapelle", "--serve", "--profile", <profile>]`; it spawns `<ssh_command> <args>` with piped stdin/stdout, stderr kept (last 5 lines go into `Disconnected.reason`), `kill_on_drop`.
  - `struct LinkConfig { name: String, local_machine: Id, expected: Option<Id>, kapelle: String }`
  - `fn spawn_link(config: LinkConfig, dial: Arc<dyn Dial>, events: UnboundedSender<LinkEvent>) -> LinkHandle` (a task on the current runtime).
  - `enum LinkEvent { Connected { machine: Id, kapelle: String }, Disconnected { reason: String }, Refused { message: String }, Output { job: JobId, from: u64, bytes: Vec<u8> }, JobEnded { job: JobInfo } }`
  - `LinkHandle`: `fn call(&self, request: Request) -> (CallId, oneshot::Receiver<Outcome>)` (waits across disconnects until a result); `fn cancel(&self, call: CallId)`; `fn watch(&self, job: JobId, from: u64)`; `fn unwatch(&self, job: JobId)`; `fn reconnect_now(&self)`; dropping every handle ends the link.
  - Produces (test support, added to `tests/remote_common`): `struct Cut` — a `Dial` that connects to a service's socket and whose `cut()` severs the current connection on cue.
  - Behaviour: dial; send `Hello`; read the PC's. Protocol differs → `Refused` with the exact mismatch copy, no retry until `reconnect_now`. `expected` set and differs → `Refused` with the exact machine copy, nothing sent, no retry. Otherwise `Connected`. Every unanswered call is (re)sent after each hello, in call order; results are acknowledged (`Ack`) as they are delivered; watches are re-sent with the last offset received. A lost connection → `Disconnected` and reconnects after 1, 2, 4, 8, 16, 32, then every 60 s; `reconnect_now` dials at once.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn ssh_args_are_exactly_these()                                  // SshDial{"ssh","rtx","default"}.args() == the list above
#[tokio::test] async fn a_call_gets_its_result()                         // Ping → Done(Pong); Connected seen first with the service's machine id
#[tokio::test] async fn a_call_waits_across_a_cut()                      // RunJob{fg,"sleep 1; echo ok"}; Cut::cut() after 100 ms → Disconnected; result arrives after the reconnect (paused-time-free: real 3 s budget), tail "ok\n"; the job ran once
#[tokio::test] async fn a_call_made_while_disconnected_is_sent_on_reconnect() // cut, call Ping, reconnect_now → Pong
#[tokio::test] async fn output_resumes_from_where_it_was()               // watch a job printing 1..=200 with sleeps; cut midway; after reconnect the Output pieces concatenated == the full log exactly once
#[tokio::test(start_paused = true)] async fn backoff_is_capped_at_a_minute() // dial always fails: dial instants at 1,3,7,15,31,63,123,183 s
#[tokio::test] async fn another_protocol_is_refused_with_the_copy()      // a fake PC answering protocol 2 → Refused("The Kapelle on PC is 9.9.9, this one is 0.1.0; update the older one.")
#[tokio::test] async fn another_machine_is_refused_and_told_nothing()    // expected Some(other id) → Refused(machine copy with "PC"); the service's store has no call recorded
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test remote_link` — FAIL.
- [ ] **Step 3: Implement.** If `KAPELLE_REMOTE_CAPTURE=<dir>` is set, the link also writes each connection's frames both ways to `<dir>/<name>-<started>.{out,in}` for `--decode`.
- [ ] **Step 4: Run** — PASS; then the whole `cargo test -p kapelle-core`.
- [ ] **Step 5: Commit** `Remote: the laptop's link, reconnecting and catching up`.

### Task 12: The binary's new modes, end to end

**Files:**
- Modify: `crates/app/src/main.rs` (argument parsing and dispatch, before the single-instance claim)
- Create: `crates/app/tests/fake_ssh.sh`, `crates/app/tests/remote.rs`

**Interfaces:**
- Consumes: Tasks 6, 9, 10, 11.
- Produces, in `--help` too:
  - `kapelle --serve [--profile P]`: `relay(&paths, &SystemdStarter{..}, stdin, stdout)`; exits when done. No Qt, no instance claim.
  - `kapelle --remote-service [--profile P]` (not in `--help`, internal): `serve(ServerConfig::new(paths, machine))` with `machine` from `Store::open(paths.database())?.machine()` (the store is opened, read, and dropped). `AlreadyRunning` exits 0 quietly.
  - `kapelle --decode <file>`: prints `decode_stream` one line each.
  - `kapelle --check-machine <ssh destination> [--profile P]`: a link with `SshDial` (the config's `sshCommand`) and `Status`; prints `Kapelle {version} on {destination}`, `machine {id}`, `{os}, {cpus} CPUs`, `lingering: on|off — without it, work stops when you log out of {destination}`; on `Refused` or no connection in 15 s prints the reason and exits 1. *(This is the backend for Plan 3's "Test" button.)*
  - Env, tests only: `KAPELLE_REMOTE_START=direct` makes `--serve` start the service with `setsid -f <exe> --remote-service` instead of systemd; `KAPELLE_REMOTE_IDLE_SECS=<n>` overrides `idle_quit`.
- `fake_ssh.sh`: skips ssh's options (`-T`, `-o X`), takes the destination, then runs the rest with `kapelle` replaced by `$KAPELLE_BIN`.

- [ ] **Step 1: Write the failing tests** (`remote.rs`, environment as `headless.rs` sets it, plus `KAPELLE_BIN=env!("CARGO_BIN_EXE_kapelle")`, `KAPELLE_REMOTE_START=direct`, `KAPELLE_REMOTE_IDLE_SECS=2`, and a config with `"sshCommand": "<path>/fake_ssh.sh"`):
  - `check_machine_reports_the_other_side`: `--check-machine fake-pc --profile t` exits 0; stdout's first line is `Kapelle 0.1.0 on fake-pc`; a line starts with `lingering: `.
  - `the_service_outlives_the_relay_and_then_idles_out`: after the check exits, `remote.sock` still accepts a connection; 4 s later it doesn't, and no `kapelle --remote-service` process with this temp dir remains.
  - `decode_reads_a_capture`: with `KAPELLE_REMOTE_CAPTURE` set during the check, `--decode` on the `.out` file prints a first line containing `Hello` and a line containing `Status`.
  - `serve_needs_no_display`: `--serve` with `WAYLAND_DISPLAY`/`DISPLAY` unset and stdin closed at once exits 0 (Qt never loaded).
- [ ] **Step 2: Run** `cargo test -p kapelle --test remote` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS; then `cargo test --workspace`.
- [ ] **Step 5: Commit** `App: --serve, --check-machine and --decode`.

### Task 13: Against the real PC, measured

**Files:** Modify: `NOTES.md`, `PERF_LEDGER.md`, `README.md` (a short "Another machine" section: what `--check-machine` does and what the PC needs: Kapelle installed, ssh key login, lingering for working while logged out).

**(Mateusz)**: Kapelle from this branch built and installed on the PC (`tools/build-deb.py` there, or the same `.deb` if both run the same Qt). Never install it for him.

- [ ] **Step 1:** `cargo run -p kapelle -- --check-machine <pc>` — Expected: the four lines, `lingering` as Task 3 found it.
- [ ] **Step 2:** Add `crates/core/examples/link_probe.rs` (committed; for measuring and for Step 4): `cargo run -p kapelle-core --example link_probe -- <destination> ping <n>` prints the median and the 95th percentile of `n` `Ping` round trips; `... run '<command>'` runs it as a foreground job through a link and prints the result when it arrives, however long that takes. Measure 100 pings, and the plain ssh round trip (`ssh -o ControlMaster=auto -o ControlPath=/tmp/kp-%C -o ControlPersist=60 <pc> true`, 100 times after the first). Target from the design: under 5 ms added per call.
- [ ] **Step 3:** On the PC, the service's memory while idle (`ps -o rss` and `smem`/PSS if present): target under 20 MB. Its wakeups while idle over 60 s (`perf stat -e 'syscalls:sys_enter_epoll_wait'` or `strace -c -f -p`): expected none beyond the ssh connection's.
- [ ] **Step 4 (Mateusz):** run `link_probe <pc> run 'sleep 120; echo survived'`, close the laptop's lid for a minute, open it: within a minute of waking it prints `survived` with exit 0.
- [ ] **Step 5:** Record numbers in `PERF_LEDGER.md` (dated, with machine names), anything surprising in `NOTES.md`; update `README.md`.
- [ ] **Step 6: Commit** (`link_probe.rs` included) `Remote: the link against the real PC, measured`.

---

## Plans 2–4 (written after Part A's spikes)

Each will be written from the design plus the spike notes, and starts from what this plan produces.

- **Plan 2: the tools and the agent on PC projects.** `Request`s for Read, Edit, Write, Glob, Grep and shell sessions (new variants, numbered after these), implemented on the PC with the ripgrep crates and a recorded corpus of Claude Code's own behaviour; the `kapelle` MCP server and `kapelle --mcp-bridge`; the stand-in folder and the extra flags (`--tools` from Task 1, `--mcp-config`, `--append-system-prompt` with the PC's `CLAUDE.md` files and `MachineStatus`); tool-name mapping in `wire.rs`; permission modes; the job-ended note through the queue; Stop cancelling foreground calls.
- **Plan 3: the window.** Settings → Machines with "Test" (`--check-machine`'s backend); adding a project on a machine with the PC's folder list; the machine on project rows; the disconnected marks and Reconnect; job rows; the reader through the link; reconnect on wake; the quit question naming commands still running on the PC.
- **Plan 4: GUI apps.** The invisible screen per project (Task 2's command), `DISPLAY`/`WAYLAND_DISPLAY` for jobs, the Screenshot tool and thumbnails, "Show me" through waypipe (Task 4's command), and the fallback to the PC's desktop.
