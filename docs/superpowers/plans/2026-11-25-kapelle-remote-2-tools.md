# Kapelle Stage 2, Plan 2: the tools and the agent on PC projects

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A thread in a project that lives on the PC works end to end: Claude Code runs on the laptop with its file and shell tools replaced by Kapelle's `kapelle` MCP tools, every call runs on the PC through plan 1's link, background jobs wake the thread when they end, and Stop kills the turn's commands on the PC.

**Architecture:** All tool logic runs on the PC, in a new `kapelle-core::tools` module called by the remote service: one generic `Request::Tool { session, dir, name, input }` carries the tool's name and its JSON input across, and `Reply::Tool(ToolOutput)` brings back MCP-shaped content (text and image blocks). The laptop's service owns one `LinkHandle` per machine, listens on a Unix socket for `kapelle --mcp-bridge` (the stdio MCP server Claude Code starts), and relays each `tools/call` to the thread's machine. A PC session is started in two steps: its project's instructions are fetched from the PC, then Claude Code is started with `--tools`, `--mcp-config` and the appended "where you are" prompt.

**Tech Stack:** Rust 2024, tokio (current-thread), `minicbor`, `serde_json`, ripgrep's crates (`ignore`, `globset`, `grep-regex`, `grep-searcher`, `grep-matcher`), rusqlite, libc.

**Spec:** `docs/superpowers/specs/2026-11-25-kapelle-remote-projects-design.md` (sections "Projects on a machine", "The tools", "The connection"). Also read: `NOTES.md` "Projects on another machine" (the spikes' decisions and "left for plans 2–4"), plan 1 (`docs/superpowers/plans/2026-11-25-kapelle-remote-1-link.md`) whose Global Constraints all still apply, and the core design (`2026-11-25-kapelle-core-design.md`) for the service's rules.

## Global Constraints

- Every constraint of plan 1 holds (no Qt in core, numbered CBOR fields never reused, `PROTOCOL_VERSION` stays `1` because everything here is additive, no network port, no periodic timers, exact copy, commit format, worktree rule).
- New protocol fields on existing types are `Option<T>` or `#[cbor(default)]`; new `Request` variants are numbered 6 and up, new `Reply` variants 7 and up, in the order this plan names them.
- Tool names the model sees: `mcp__kapelle__Read`, `…Edit`, `…Write`, `…Glob`, `…Grep`, `…Bash`, `…JobOutput`, `…JobStop`, `…Jobs`. The MCP server's name is `kapelle`.
- Input schemas and behaviour of `Read`, `Edit`, `Write`, `Bash` follow Claude Code 2.1.332 as recorded in Task 1; a difference is a bug. `Glob` and `Grep` (not built into 2.1.332) follow the schemas Task 1 records from Claude Code's own documentation of them (`pattern`, `path`, `glob`, `type`, `output_mode` `content|files_with_matches|count`, `-i`, `-n`, `-A`, `-B`, `-C`, `multiline`, `head_limit`, `offset`).
- `--tools` for PC sessions, exactly: `Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger` (Task 1's re-check took out EnterPlanMode and ExitPlanMode: plan mode writes its plan file on the laptop; NOTES says why).
- PC sessions get `MCP_TOOL_TIMEOUT=3600000` in their environment, and no `--strict-mcp-config` (the user's own MCP servers stay).
- The stand-in folder is `<data_dir>/remote/<project id>/`, made when a session starts, kept for the project's life, removed with the project.
- Bash: timeout default 120 000 ms, at most 600 000 ms; shells are `bash -l`; a session's working folder persists between its calls.
- Exact copy (new):
  - appended prompt, first paragraph: ``You are working on the machine `{name}` ({os}, {gpus}, {cpus} CPUs), in the folder `{dir}`. Your file and shell tools are the `kapelle` tools; every path they take is on that machine. This computer's folder is a stand-in; don't use it.`` (`{gpus}`: the GPU names joined by ", ", or `no GPU found`). Then, if any were found, a blank line, `The project's instructions, from that machine:` and each file as `Contents of {path}:\n\n{text}` separated by blank lines.
  - when the PC couldn't be asked for them: the first paragraph with the `{os}…` parenthesis left out, then ``The project's instructions (its CLAUDE.md files) couldn't be read from `{name}`: {reason}. Read them with the Read tool before starting.``
  - a foreground call whose job outlived its request: ``Still running on {name} as job `{job}`; read it with the job tools.``
  - a call Claude Code gave up on while the PC was away: `{name} disconnected.`
  - the job-ended note's row title: ``job `{label}` ended, exit {code}, {duration}`` (or `killed by signal {n}`, `lost`, `ended`); several jobs: ``{n} jobs ended``. The agent's text: per job, ``Job `{label}` ({id}) ended: {status}, after {duration}. Command: {command}`` then `Last {k} lines of output:` and the lines in a fenced block, then once at the end `Read the rest with the JobOutput tool.`
  - durations: `{s} s` under a minute, `{m} min` under an hour, `{h} h {m} min` above.
- No test reaches another machine or a real ssh server; core tests run the PC service in-process and dial it over a Unix socket (`tests/remote_common`).

## Rulings after Task 1 (the corpus beats the plan's guesses)

Where `crates/core/tests/corpus/claude-2.1.332/` contradicts this plan, the corpus wins (the spec: "differences are bugs"). In particular:
- **No read-first refusal** for Edit or Write (2.1.332 doesn't enforce it). An Edit after an outside change *applies*, with the note the corpus shows; a Write after an outside change is refused with the corpus's message. `ReadRecords` still exists, to produce exactly those two behaviours.
- **Read cuts by tokens** (cap 25 000) with the note the corpus shows appended to the result (Claude Code sends it as a separate reminder; Kapelle can only append). Kapelle has no Anthropic tokenizer: estimate tokens as `ceil(bytes / 4)` per line, cut at the line where the running estimate passes 25 000, and say so in a code comment. Over 256 KB without offset/limit is the corpus's error.
- **Images over the size limit are re-encoded smaller** (as Claude Code does), with the `image` crate (default features off; `png`, `jpeg`, `gif`, `webp`), scaled down until the encoded PNG/JPEG fits.
- **A Bash call past its timeout becomes a background job** (the job keeps running; no kill), answered with the corpus's timeout-to-background text adapted to name the job id and the `JobOutput`/`JobStop` tools instead of `TaskStop` and an output file. Claude Code's special case of killing a bare `sleep` is not copied.
- **`cd` out of the project folder is undone** after the call, appending the corpus's `Shell cwd was reset to {dir}` line.
- **Bash output over 30 000 characters**: the corpus's `<persisted-output>` shape, with its 2 KB preview cut at the last newline, but instead of a laptop path it names the job id and says to read the rest with `JobOutput` (the full output stays in the job's log on the PC).

## Review Focus

1. **A path the model gives in another form** (relative `src/main.rs`, absolute, `~/x`, with `..`, a symlink): resolved against the project folder on the PC, and the read-first rule matches the same file whichever form was used. → Task 4.
2. **A Bash command that prints megabytes, never ends, or leaves a child behind** (`yes`, `sleep 1000 &`): the result is cut as Claude Code cuts it, the timeout kills the whole process group, and the call still answers. → Task 6.
3. **The laptop disconnects in the middle of a foreground Bash call**: the command keeps running, the call is answered after reconnect, and if Claude Code gave up meanwhile the job's end becomes a note in the thread instead of vanishing. → Tasks 6, 10.
4. **Stop while a PC tool call runs**: the foreground command dies on the PC, background jobs don't, and the thread doesn't wake by itself afterwards. → Task 10.
5. **Two threads of the same project, or the same file edited by the agent and by the user on the PC between Read and Edit**: read records are per session, an Edit after an outside change applies with Claude Code's note, and a Write after one is refused with Claude Code's message. → Task 4.

## File Structure

```
crates/core/Cargo.toml                    + ignore, globset, grep-regex, grep-searcher, grep-matcher
crates/core/tests/corpus/claude-2.1.332/  Task 1's recordings: one JSON file per tool
crates/core/src/tools/mod.rs              ToolOutput building, dispatch of file tools, path resolution, ReadRecords
crates/core/src/tools/schemas.json        the MCP tools/list entries (name, description, inputSchema)
crates/core/src/tools/read.rs             Read
crates/core/src/tools/edit.rs             Edit, Write
crates/core/src/tools/search.rs           Glob, Grep
crates/core/src/tools/bash.rs             wrapping a Bash call as a job, formatting its result; job tools' text
crates/core/src/tools/context.rs          a project's instructions on the PC (CLAUDE.md files); GPU names
crates/core/src/remote/wire.rs            + Request::Tool/ProjectContext/ListDir, Reply::Tool/ProjectContext/Dir, ToolOutput, Block, JobInfo.foreground, MachineStatus.gpus
crates/core/src/remote/server/mod.rs      + dispatching tools, Bash as jobs with timeouts, hardening
crates/core/src/remote/server/{jobs,store}.rs  hardening (Task 2)
crates/core/src/mcp.rs                    the laptop's MCP server: socket, JSON-RPC, bridge
crates/core/src/service/machines.rs       links per machine, adding a project on a machine, machine state
crates/core/src/service/remote_jobs.rs    job-ended notes, running-on-PC state, Stop on PC calls
crates/core/src/agent/mod.rs              SessionSpec.remote
crates/core/src/agent/claude/mod.rs       the flags for PC sessions
crates/core/src/agent/claude/wire.rs      mcp__kapelle__ names map to the built-ins' kinds
crates/core/src/model.rs, store.rs, protocol.rs  QueuedMessage.note, ItemBody::JobNote, Command::AddProject.machine, events
crates/app/src/main.rs, remote_modes.rs   --mcp-bridge
```

---

### Task 1: Record Claude Code's tools

The corpus every later task's tests compare against. No production code.

**Files:**
- Create: `crates/core/tests/corpus/claude-2.1.332/{read,edit,write,bash}.json`, `crates/core/src/tools/schemas.json`
- Modify: `NOTES.md` (new section "Claude Code's file and shell tools (2.1.332)"), `tools/probe_claude.py` (a `tools` probe)

**Interfaces:**
- Produces: corpus files, each a JSON array of `{"name": "...", "setup": {"files": {"rel/path": "content", ...}}, "steps": [{"input": {...}, "output": "<the tool_result text exactly>", "is_error": bool}], "after": {"files": {...}}}` — `setup`/`after` describe the folder before and after; paths in inputs and outputs use the placeholder `$DIR` for the temporary folder. `schemas.json`: a JSON array of MCP tool entries `{"name", "description", "inputSchema"}` for all nine tools.

- [ ] **Step 1:** Extend `tools/probe_claude.py` with a probe `tools` that, on Haiku in a temporary folder with prepared files, has the model call `Read`, `Edit`, `Write` and `Bash` with chosen inputs ("call the Read tool with exactly this input: …", one call per turn), and saves each `tool_use` input with its `tool_result` content and `is_error` from the stream. Cover at least:
  - Read: a small file; `offset`+`limit`; a file over the default line limit (to see the limit and the note at the end); a line over the long-line cut; an empty file; a missing file; a directory; a PNG (record only the result's shape: an image block); a file with `\r\n` and one with a tab.
  - Edit: success; `old_string` not found; found twice without `replace_all`; `replace_all` with 3 matches; editing a file not read in this session; editing after the file changed on disk since the read (change it from the probe between turns); `old_string == new_string`; creating a file with empty `old_string`.
  - Write: new file; overwrite after Read; overwrite without Read; parent folder missing.
  - Bash: `echo hi`; output on stderr only; exit code 3 with output; `cd sub` then `pwd` in the next call; a command printing 40 000 characters (record where and how it is cut); `sleep 5` with `timeout: 1000`; `run_in_background: true` (record the text it answers with).
- [ ] **Step 2:** Run it (`tools/probe_claude.py tools`), turn the saved results into the corpus files with `$DIR` placeholders, and check them by eye: every step has the exact text the model got. Costs a few cents on Haiku.
- [ ] **Step 3:** Write `schemas.json`: Read, Edit, Write, Bash with the input schemas and descriptions Claude Code 2.1.332 gives its own tools (take them from the API request if a probe can see it, otherwise from the documented tool definitions; drop `dangerouslyDisableSandbox`, and Read's `pages` since PDFs aren't supported), Glob and Grep as listed in Global Constraints, and the three job tools: `JobOutput {job_id: string, required; block: boolean, default false; timeout_ms: number}` (new output since this session last read it), `JobStop {job_id}`, `Jobs {}` (this project's jobs, also from earlier sessions). Each description says paths are on the PC.
- [ ] **Step 4:** Re-check, with the user's real settings (no `--setting-sources ""`), the tool list `init` shows when `--tools` is the Global Constraints list plus a stub `kapelle` MCP server, and whether `plan` mode prompts for MCP tools. Record what was found in `NOTES.md`; if a kept tool turns out to act on this laptop's files, take it out of the list and say so.
- [ ] **Step 5:** Commit `Tools: Claude Code's file and shell tools, recorded`.

### Task 2: Link and service hardening

What plan 1's reviews left for plan 2 (NOTES "Plan 2" list), before the tools put far more calls through.

**Files:**
- Modify: `crates/core/src/remote/server/{mod,jobs,store}.rs`, `crates/core/src/remote/link.rs`, `crates/core/src/remote/wire.rs`
- Test: `crates/core/tests/remote_service.rs`, `remote_jobs.rs`, `remote_link.rs`

**Interfaces:**
- Produces: `Request::ListJobs` gains `#[n(1)] page: Option<u32>`-style paging (newest first, at most 200 per reply, `Reply::Jobs` gains `#[n(1)] more: bool` default false); `JobInfo` gains `#[n(8)] #[cbor(default)] foreground: bool`; `Store::sweep` is called from a deadline, not per job end.

- [ ] **Step 1: Failing tests**, one per item:
  - `call_ids_outlive_results`: a call whose result was swept (keep_days passed) and is sent again answers `Outcome::Expired` and the command does not run again. Call ids are kept 30 days (`CALL_ID_DAYS = 30`); results 7.
  - `link_always_resends`: the link no longer gives up on its own after `keep_days` away; it re-sends and turns `Expired` into `RESULT_GONE`.
  - `sweep_runs_at_deadline_not_per_job`: 50 jobs ending in a row sweep at most once; the sweep runs at the next whole hour after the first job end (a deadline from state).
  - `oversize_reply_fails_the_call`: a reply over `MAX_FRAME` answers `Outcome::Failed { message: "The reply was too large to send." }` and the connection stays up.
  - `list_jobs_pages`: 450 jobs come back as 200 + 200 + 50 with `more`.
  - `cancel_is_remembered`: a `Cancel` that arrives before its `Call` (re-sent order after reconnect) means the call is answered `Failed { message: "Cancelled." }` without starting.
  - `call_recorded_before_job_starts`: a service killed right after a `RunJob` started its job reports the job's result, never `STOPPED_WHILE_RUNNING` for a job it has.
  - `reboot_marks_lost_by_boot_id`: a running job row whose boot id (`/proc/sys/kernel/random/boot_id`, stored with the job) differs from the current one is `Lost` even if its pid is alive.
  - `kill_deadline_cancelled_when_group_gone`, `one_inotify_instance` (130 watched jobs work; the per-user limit is 128 instances), `unfinished_call_rows_swept`.
- [ ] **Step 2:** Run them; they fail.
- [ ] **Step 3:** Implement. Store: a `boot_id` column and a `cancelled` table (or column) on calls; migration by `user_version` as the store does now.
- [ ] **Step 4:** `cargo test -p kapelle-core` passes.
- [ ] **Step 5:** Commit `Remote: what the link's reviews left for the tools` (more than one commit is fine).

### Task 3: The tools' messages

**Files:**
- Modify: `crates/core/src/remote/wire.rs`, `crates/core/src/remote/decode.rs`, `crates/core/src/remote/server/mod.rs` (`machine_status` fills `gpus`)
- Test: in `wire.rs` and `crates/core/tests/remote_service.rs`

**Interfaces:**
- Produces (wire.rs):
  - `Request::Tool { #[n(0)] session: Id (id_cbor), #[n(1)] dir: String, #[n(2)] name: String, #[n(3)] input: String /* JSON */ }` = variant 6
  - `Request::ProjectContext { #[n(0)] dir: String }` = 7
  - `Request::ListDir { #[n(0)] path: String /* "" or "~": home */ }` = 8
  - `Reply::Tool(#[n(0)] ToolOutput)` = 7; `Reply::ProjectContext { #[n(0)] files: Vec<InstructionFile>, #[n(1)] status: MachineStatus }` = 8; `Reply::Dir { #[n(0)] path: String /* absolute, canonical */, #[n(1)] folders: Vec<String> /* names, sorted, hidden ones last */ }` = 9
  - `pub struct ToolOutput { #[n(0)] blocks: Vec<Block>, #[n(1)] is_error: bool, #[n(2)] job: Option<JobId> (id_opt) }`
  - `pub enum Block { #[n(0)] Text(#[n(0)] String), #[n(1)] Image { #[n(0)] mime: String, #[n(1)] data: ByteVec } }`
  - `pub struct InstructionFile { #[n(0)] path: String, #[n(1)] text: String }`
  - `MachineStatus` gains `#[n(4)] #[cbor(default)] gpus: Vec<String>`
  - `ToolOutput::text(s) -> ToolOutput`, `ToolOutput::error(s) -> ToolOutput` helpers.
- [ ] **Step 1: Failing tests:** each new message round-trips; a `Request::Tool` decodes as `Skipped` on a build that knows only variants 0–5 (encode a variant-6 array by hand); a `MachineStatus` without field 4 decodes with `gpus` empty; `describe()` cuts a Tool input to 200 characters and shows image blocks as `<image/png, 1234 bytes>`.
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. `gpus`: `nvidia-smi --query-gpu=name --format=csv,noheader` if it runs, else the `VGA`/`3D`/`Display` lines of `lspci -mm` (device name field), else empty; computed once per service start. **Step 4:** Pass. **Step 5:** Commit `Remote: messages for tools, a project's instructions and folders`.

### Task 4: Read, Edit and Write on the PC

Pure functions over the file system; the service wires them in Task 6.

**Files:**
- Create: `crates/core/src/tools/{mod,read,edit}.rs`; add `pub mod tools;` to `lib.rs`
- Test: `crates/core/tests/tools_files.rs` (replays `read.json`, `edit.json`, `write.json` from the corpus in a temp folder, substituting `$DIR`)

**Interfaces:**
- Produces:
  - `pub struct ToolContext<'a> { pub session: Id, pub dir: &'a Path, pub records: &'a ReadRecords }`
  - `pub struct ReadRecords` (`Mutex` inside; `Send + Sync`): `fn seen(&self, session: Id, path: &Path, stamp: FileStamp)`, `fn check(&self, session: Id, path: &Path) -> Result<(), String>` (Claude Code's not-read / changed-since messages from the corpus), `fn forget_session(&self, session: Id)`.
  - `pub struct FileStamp { mtime_ns: i128, len: u64, hash: u64 }` — a file counts as changed if its mtime or length differs and its content hash differs too (Claude Code compares content when only the time moved).
  - `pub fn resolve(dir: &Path, given: &str) -> PathBuf` — `~` and `~/…` to the PC user's home, relative to `dir`, `..` folded lexically; symlinks are not resolved for the key, but the records key on `std::fs::canonicalize` when the file exists.
  - `pub fn run_file_tool(name: &str, input: &serde_json::Value, ctx: &ToolContext) -> Option<ToolOutput>` — `Some` for Read, Edit, Write, Glob, Grep (Glob/Grep return `None` until Task 5), `None` for anything else.
- [ ] **Step 1: Failing test** `corpus_read_edit_write`: for each corpus case, set up the folder, run each step through `run_file_tool` with one session id, assert the output text and `is_error` equal the recording, then assert the folder equals `after`. Plus `records_are_per_session` (session B can't Edit what A read), `relative_and_absolute_are_one_file`, `edit_is_atomic` (the file is replaced by rename: its inode changes, a reader never sees half), `image_read_is_an_image_block` (PNG → `Block::Image { mime: "image/png", .. }`, max 3.75 MB then refused with Claude Code's size message from the corpus).
- [ ] **Step 2:** Run: fails to compile. **Step 3:** Implement to the corpus. Write and Edit keep the file's mode; Write makes missing parent folders only if the corpus shows Claude Code does. **Step 4:** Pass. **Step 5:** Commit `Tools: Read, Edit and Write`.

### Task 5: Glob and Grep on the PC

**Files:**
- Create: `crates/core/src/tools/search.rs`; Modify: `crates/core/Cargo.toml`, `tools/mod.rs` (dispatch)
- Test: `crates/core/tests/tools_search.rs`

**Interfaces:**
- Consumes: `ToolContext`, `resolve` (Task 4).
- Produces: `fn glob(input: &Value, ctx: &ToolContext) -> ToolOutput`, `fn grep(input: &Value, ctx: &ToolContext) -> ToolOutput`, dispatched by `run_file_tool`.
- [ ] **Step 1: Failing tests** on a temp tree with a `.gitignore`, a hidden folder, a binary file and a `target/`-like ignored folder:
  - `glob_sorted_by_mtime_newest_first`, `glob_honours_gitignore`, `glob_caps_at_100_with_truncation_note` (`(Results are truncated. Consider using a more specific path or pattern.)`), `glob_no_match_says_no_files_found` (`No files found`).
  - `grep_files_with_matches_default` (`Found {n} files\n` then paths, newest first), `grep_content_mode_with_line_numbers_and_context` (`path:line:text`, context lines `path-line-text`, `-n` default true in content mode), `grep_count_mode` (`path:count` lines then `\nFound {total} total occurrences across {files} files.`), `grep_case_insensitive`, `grep_multiline` (pattern spans `\n` only with `multiline: true`), `grep_type_and_glob_filters` (`type: "rust"` uses ripgrep's type table via `ignore::types`), `grep_head_limit_and_offset`, `grep_skips_binary_files`, `grep_honours_gitignore`.
- [ ] **Step 2:** Fail. **Step 3:** Implement with `ignore::WalkBuilder` (`hidden(false)` off as ripgrep: hidden files skipped, `.gitignore` read even outside a git repo since Claude Code's Grep ran `rg` that way), `globset`, `grep_regex::RegexMatcherBuilder`, `grep_searcher::SearcherBuilder` (binary detection quit on NUL). Output paths absolute, as Claude Code's Grep gave them. **Step 4:** Pass. **Step 5:** Commit `Tools: Glob and Grep`.

### Task 6: The PC service runs tools

**Files:**
- Create: `crates/core/src/tools/{bash,context}.rs`
- Modify: `crates/core/src/remote/server/mod.rs`, `server/jobs.rs`
- Test: `crates/core/tests/remote_tools.rs` (service in-process, raw client from `remote_common`)

**Interfaces:**
- Consumes: Tasks 3–5.
- Produces (behaviour the laptop relies on):
  - `Request::Tool` with a file tool runs on `tokio::task::spawn_blocking` (the service's task never blocks on the file system) and answers `Reply::Tool`. The service holds one `Arc<ReadRecords>`.
  - `Request::Tool` named `Bash`: `run_in_background: true` starts a background job (`thread: Some(session)`, label: the input's `description` or the command's first line cut to 40 chars) and answers at once with the recorded background text adapted to name the job id and the `JobOutput` tool, `job: Some(id)`. Otherwise a foreground job; the call is answered when it ends, with the output formatted as the corpus shows (stdout and stderr together in one log, cut where Claude Code cuts, exit code text as recorded), `job: Some(id)`. At `timeout` (default 120 000, at most 600 000 ms) the job's group is stopped (SIGTERM, SIGKILL 5 s later) and the answer is the corpus's timeout text.
  - The working folder: each session's is kept in `<data_dir>/remote-shells/<session>.cwd`; a job's command becomes `cd -- <cwd> 2>/dev/null || cd -- <dir>; <command>` followed by recording `pwd -P` into the file and exiting with the command's status (`tools::bash::wrap(command, cwd_file, dir) -> String`). `bash -lc` as plan 1's jobs already do.
  - `JobOutput { job_id, block, timeout_ms }`: output since this session last read that job (an offset per (session, job) in memory, starting at 0), at most 30 000 characters per answer with a note of how much is left, plus `status: running|exit N|killed|lost`. `block: true` waits for the job's end or `timeout_ms` (default 30 000, at most 600 000) on a deadline.
  - `JobStop { job_id }`: stops the group, answers `Stopped job {id}.`; `Jobs {}`: the jobs of `dir` (all sessions, newest first, 50 at most): `{id}  {status}  {started, local time}  {label}: {command first line}`.
  - `Request::ProjectContext { dir }`: the `CLAUDE.md` files from `dir` up to `/` (outermost first) and `~/.claude/CLAUDE.md` is **not** included (the laptop's own applies); `CLAUDE.local.md` in `dir`; each at most 40 000 characters; plus `machine_status`.
  - `Request::ListDir { path }`: the folder's subfolders; a missing path answers `Failed { message: "{path} isn't a folder on {hostname}." }`.
- [ ] **Step 1: Failing tests** (`remote_tools.rs`): `read_edit_round_trip_through_service`, `bash_keeps_cwd_between_calls` (`cd sub` then `pwd`), `bash_output_matches_corpus` (replay `bash.json`), `bash_timeout_kills_group` (`sleep 100 & sleep 100` with timeout 1000: both processes gone after the answer), `bash_background_then_job_output_then_stop`, `bash_result_survives_disconnect` (cut the connection during `sleep 2; echo done`, reconnect, the result arrives once), `jobs_lists_earlier_sessions`, `project_context_reads_claude_md_upwards`, `list_dir_home_and_missing`, `file_tools_do_not_block_service` (a Grep over 20 000 files and a Ping at once: the Pong arrives first).
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass, plus the whole `kapelle-core` suite. **Step 5:** Commit `Remote: the PC runs the tools` (split as convenient).

### Task 7: Machines in the laptop's service

**Files:**
- Create: `crates/core/src/service/machines.rs`
- Modify: `crates/core/src/service/mod.rs` (`ServiceConfig.dialer`, `Internal::Link`, `Command::AddProject`), `crates/core/src/protocol.rs`, `crates/core/src/config.rs` (saving a learned machine id), `crates/core/src/model.rs`
- Test: `crates/core/tests/service_machines.rs`

**Interfaces:**
- Consumes: plan 1's `spawn_link`, `LinkConfig`, `Dial`, `SshDial`.
- Produces:
  - `pub type Dialer = Arc<dyn Fn(&MachineConfig, &str /* ssh_command */) -> Result<Arc<dyn Dial>, String> + Send + Sync>`; `ServiceConfig.dialer: Dialer` (default: `SshDial::new(ssh_command, &m.ssh, m.profile.as_deref().unwrap_or("default"))`).
  - `Service::link(&mut self, machine: Id) -> Result<LinkHandle, String>` — the machine's link, started on first use (found by `MachineConfig.id == machine`); `Service::machine_name(machine: Id) -> String`.
  - `MachineState { name, connected: bool, since: Ts, reason: Option<String>, status: Option<MachineStatus>, refused: bool }` per configured machine; `Event::Machines { machines: Vec<MachineView> }` sent when one changes (`MachineView { name, id: Option<Id>, connected, since, reason, jobs_running: u32 }` in `protocol.rs`).
  - `Command::AddProject { path: PathBuf, machine: Option<String> }` (machine by name; `None`: this one). For a machine: start its link, `ListDir(path)`; on success the project gets `machine` = the PC's id and `path` = the canonical path the PC answered; failure → `Event::Problem`.
  - On `LinkEvent::Connected { machine }` with `MachineConfig.id == None`: the id is saved into `config.json` (`Config::save`), then kept.
  - `Command::ReconnectMachine { name: String }` → `reconnect_now`.
  - `Project::is_remote(&self, local: Id) -> bool`.
  - Local-only checks (`path.is_dir()` in `send`, `ListCommands`, the reader) are skipped for PC projects (the reader says `Reading files on {name} comes in a later version.` until plan 3).
- [ ] **Step 1: Failing tests** with a dialer that reaches an in-process PC service (`remote_common::start_service`): `add_project_on_machine_checks_folder_on_pc`, `add_project_on_missing_folder_is_a_problem`, `machine_id_is_saved_on_first_connect`, `machines_event_on_disconnect_and_reconnect` (Cut from `remote_common`), `one_link_per_machine`.
- [ ] **Step 2:** Fail. **Step 3:** Implement; the app's `AddProject` sender passes `machine: None` (the UI comes in plan 3). **Step 4:** Pass. **Step 5:** Commit `Service: machines and projects that live on them`.

### Task 8: The `kapelle` MCP server and `--mcp-bridge`

**Files:**
- Create: `crates/core/src/mcp.rs`
- Modify: `crates/core/src/service/mod.rs` (listen, `Internal::Mcp*`), `crates/core/src/config.rs` (`Paths::mcp_socket() = runtime_dir/mcp.sock`), `crates/app/src/main.rs`, `crates/app/src/remote_modes.rs` (or a new `mcp_bridge.rs`)
- Test: `crates/core/tests/service_mcp.rs`, `crates/app/tests/remote.rs` (bridge end to end)

**Interfaces:**
- Produces:
  - `pub async fn bridge(socket: &Path, token: &str) -> io::Result<()>` — connects, writes `token\n`, then copies stdin→socket and socket→stdout until either ends. `kapelle --mcp-bridge <socket> <token>`: no Qt, no single-instance check, exits 0 when stdin closes.
  - The service listens on `Paths::mcp_socket()` (removed and re-made at start; the runtime folder is 0700). A connection's first line is a token; `Service::mcp_tokens: HashMap<String, Id /* thread */>` (token: 32 random hex chars from `uuid` v4 twice, made per session start, dropped when the session ends). Unknown token: the connection is closed.
  - JSON-RPC over newline-delimited JSON. `initialize` → `{"protocolVersion": <the client's>, "capabilities": {"tools": {}}, "serverInfo": {"name": "kapelle", "version": <ours>}}`; `notifications/initialized` ignored; `ping` → `{}`; `tools/list` → `schemas.json`'s tools; `tools/call` → the thread's machine's `link.call(Request::Tool { session: thread, dir, name, input })`, the `ToolOutput` turned into `{"content": [{"type":"text","text":…} | {"type":"image","data":<base64>,"mimeType":…}], "isError": …}`; anything else → error `-32601`. `Outcome::Failed { message }` → `isError: true` with the message.
  - The service tracks in-flight tool calls: `Internal::ToolCallStarted { thread, call: CallId, name }`, `Internal::ToolCallEnded { thread, call, outcome: Option<Outcome>, delivered: bool }` (`delivered: false` when the MCP connection or request went away before the outcome arrived). Task 10 uses these.
  - A base64 encoder: hand-written (a dozen lines) — no new crate.
- [ ] **Step 1: Failing tests:** `mcp_initialize_and_list` (the nine tools), `mcp_call_reads_file_on_pc` (thread in a PC project; Read through MCP returns the file's numbered lines), `mcp_unknown_token_closed`, `mcp_unknown_method_error`, `mcp_server_discover_probe_errors` (`server/discover` → `-32601`, as the spike saw), `mcp_image_result_is_base64`; app: `mcp_bridge_relays` (spawn `kapelle --mcp-bridge` against a listening socket that echoes, check token line and both directions).
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass. **Step 5:** Commit `Service: the kapelle MCP server, and --mcp-bridge`.

### Task 9: Claude Code for PC projects

**Files:**
- Modify: `crates/core/src/agent/mod.rs` (`SessionSpec.remote`), `crates/core/src/agent/claude/mod.rs`, `crates/core/src/agent/claude/wire.rs`, `crates/core/src/service/turns.rs`, `crates/core/src/service/mod.rs` (`ServiceConfig.bridge_program: PathBuf`)
- Test: `crates/core/tests/service_remote_turns.rs` (fake Claude via `FAKE_CLAUDE_LOG`), unit tests in `agent/claude/mod.rs` and `wire.rs`

**Interfaces:**
- Consumes: Task 7 (`Service::link`), Task 8 (tokens, socket, `bridge_program`).
- Produces:
  - `pub struct RemoteSession { pub tools: String, pub mcp_config: String /* JSON */, pub prompt: String }`, `SessionSpec.remote: Option<RemoteSession>`.
  - `session_args`: for a remote spec adds `--tools <tools>`, `--mcp-config <json>`, and one `--append-system-prompt` whose text is `KAPELLE_PROMPT` + `\n\n` + `remote.prompt`; `ClaudeAdapter::start` sets `MCP_TOOL_TIMEOUT=3600000` and `MAX_MCP_OUTPUT_TOKENS=100000` for it (Read's cut is a bytes/4 estimate that can pass 25 000 real tokens). `mcp_config`: `{"mcpServers":{"kapelle":{"type":"stdio","command":<bridge_program>,"args":["--mcp-bridge",<socket>,<token>]}}}`.
  - Starting a session for a PC project with no conversation to resume: the user's message is stored and shown at once, the thread is working, and Claude Code starts when `ProjectContext` answers (or fails, or 15 s pass: then the "couldn't be read" prompt). With a conversation to resume, it starts at once with the plain first paragraph (Claude Code keeps the first prompt anyway). A Stop meanwhile ends the wait: no process is started, the message stays as sent, the turn ends stopped.
  - Translator: `describe_tool`, the diff counts and approval summaries treat `mcp__kapelle__X` as `X`; `JobOutput`/`JobStop`/`Jobs` are `ToolKind::Command` titled by `job_id` or `jobs`.
  - Permissions for PC sessions, decided by the service before an approval reaches the user: `Ask` allows `Read`, `Glob`, `Grep`, `JobOutput`, `Jobs` of `mcp__kapelle__` unasked; `AcceptEdits` also `Edit` and `Write`; everything else asks as now.
- [ ] **Step 1: Failing tests:** `pc_session_args` (unit: the exact flags, tools list, env, prompt text with `{gpus}` both ways), `pc_session_starts_after_context` (fake Claude's argv logged only after the PC answered; the prompt has the CLAUDE.md text), `pc_session_context_timeout_uses_fallback_prompt`, `pc_session_resume_skips_context`, `stop_while_fetching_context_starts_nothing`, `mcp_tool_names_map_to_kinds` (wire.rs: `mcp__kapelle__Edit` → `FileChange` with +/−), `ask_mode_allows_reads_on_pc` (a `can_use_tool` for `mcp__kapelle__Read` is answered allow without an Approval item; for `mcp__kapelle__Bash` an Approval item appears).
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass. **Step 5:** Commit `Agent: Claude Code on PC projects`.

### Task 10: Jobs in threads

**Files:**
- Create: `crates/core/src/service/remote_jobs.rs`
- Modify: `crates/core/src/model.rs` (`QueuedMessage.note: Option<String>` with `#[serde(default)]`, `ItemBody::JobNote { title: String, text: String }`), `crates/core/src/service/{queue,turns,mod}.rs`, `crates/core/src/protocol.rs` (`ThreadView`/sidebar: `jobs_running: u32`), `crates/core/src/view.rs` (a `JobNote` row is shown like a notice with its title; the app's QML for it comes in plan 3 but must not break: map it to the existing notice row)
- Test: `crates/core/tests/service_remote_jobs.rs`

**Interfaces:**
- Consumes: Task 8's `ToolCallStarted`/`ToolCallEnded`, `LinkEvent::JobEnded`, `ToolOutput.job`.
- Produces:
  - Per thread, the PC jobs it has running (from `ToolOutput.job` of background Bash, from `ListJobs` on each `Connected`, and dropped on `JobEnded`). A thread with any counts as working (`live.working()` true) and its sidebar entry has `jobs_running`.
  - A note is due for a job when: `JobEnded` arrives for a job with `thread == Some(t)`, `!foreground`; or a foreground Bash call ended with `delivered: false` (its result is what the note reports). Notes due within 2 s of each other for one thread are one note (a deadline, no timer otherwise). The note: text per Global Constraints with the job's last 20 lines (`ReadOutput` of the tail, 64 KiB at most), queued as a `QueuedMessage { note: Some(title), .. }` through the existing queue rules (sent at once if idle, after the turn if busy, held after a stop or failure; un-settles; resumes a closed session). Delivered, it becomes an `ItemBody::JobNote` item and the agent gets the text as a user message.
  - A foreground call cut off: when the MCP request goes away while the call waits (`delivered: false` ahead of an outcome), nothing on the PC is stopped.
  - Stop on a thread: every in-flight `mcp__kapelle__Bash` call of the thread is `link.cancel(call)`ed (kills its job group on the PC); background jobs are left alone.
  - A thread waiting on a call while its machine is disconnected keeps waiting; if Claude Code cancels it, the request answers `{name} disconnected.` as an error if it still can.
- [ ] **Step 1: Failing tests:** `background_job_end_queues_note_when_idle`, `note_waits_for_running_turn`, `note_held_after_stop`, `two_jobs_one_note`, `note_unsettles_thread`, `cutoff_foreground_call_becomes_note`, `thread_with_running_job_is_working`, `stop_cancels_foreground_not_background`, `jobs_after_reconnect_from_list` (a job started before a disconnect that ended during it produces a note after reconnect).
- [ ] **Step 2:** Fail. **Step 3:** Implement. **Step 4:** Pass, whole workspace (`cargo test --workspace`). **Step 5:** Commit `Service: jobs on the PC wake their threads`.

### Task 11: End to end, live, and against the real PC

**Files:**
- Create: `crates/app/tests/remote_live.rs` (`#[ignore]` unless `KAPELLE_LIVE=1`)
- Modify: `NOTES.md`, `PERF_LEDGER.md`, `README.md` (how to add a PC project while there is no window for it: `config.json` `machines` plus the command `AddProject` path the UI gets in plan 3 — say it's coming)

- [ ] **Step 1:** The live test: a temporary "PC" (the test's own `kapelle --serve` through `crates/app/tests/fake_ssh.sh`, or `KAPELLE_LIVE_SSH=<destination>` for a real one), a headless service with the real `claude` on Haiku, a PC project in a temp folder with `notes.txt`; one turn "Read notes.txt, change its second line to `edited`, then run `wc -l notes.txt`": asserts the file changed on the "PC" side, a `FileChange` row with +1 −1, a `Command` row, and the turn ended. A second turn with `run_in_background` `sleep 3; echo bg-done` asserts a `JobNote` item arrives and a third turn follows it by itself.
- [ ] **Step 2:** Run it with `KAPELLE_LIVE=1` (cents on Haiku). Then against `rtx` with a development build on the PC (built there in `~/kapelle-dev`, reached through a profile `dev` so the installed service isn't touched; the ssh command wrapper used is written down in NOTES).
- [ ] **Step 3:** Measure a tool call's added time (MCP bridge → service → link → PC → back, minus the link's ping) into `PERF_LEDGER.md`; the design's target is under 5 ms.
- [ ] **Step 4:** Commit `Remote: the tools end to end, live and on the PC`.
