# Kapelle Stage 2, Plan 3: the window for projects on another machine

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Everything about a PC project can be done and seen from the window: machines are set up and tested in Settings, a project is added on a PC through a folder list the PC serves, a disconnected PC is shown wherever its projects, threads and jobs are, jobs have rows of their own with Stop and their output, the reader opens files on the PC, and a thread's PC jobs are still known after Kapelle restarts.

**Architecture:** The service gains commands and events for machines (edit, test), folders on a machine, and jobs (stop, watch output); every question to a PC goes through the existing `ask` (off the loop) and now has a deadline. A thread's PC jobs and its "held" mark become fields of `Thread`, stored as the thread already is, so no database format change. The window reads `Event::Machines` for the first time: the sidebar, the thread header, the composer's strip of running work and a new Settings layer use it. One new request crosses to the PC (`ReadFile`), and two fields are added; everything is additive.

**Tech Stack:** Rust 2024, tokio (current-thread), `minicbor`, `serde_json`, rusqlite, qtbridge 0.4.1, Qt Quick with Kirigami and Kirigami Addons (FormCard, Delegates).

**Spec:** `docs/superpowers/specs/2026-11-25-kapelle-remote-projects-design.md` (sections "Machines", "Projects on a machine", "The tools" (Stop, the quit question, job notes), "The connection" (the "While disconnected" and "The reader" bullets), "Left to the builder"). Also read: `NOTES.md` "Projects on another machine: left for plans 2–4" (its plan 3 items) and "plan 2 left for plans 3–4", plan 2 (`docs/superpowers/plans/2026-11-25-kapelle-remote-2-tools.md`) whose Global Constraints and rulings all still apply, the user guide `docs/remote-projects.md`, and `CLAUDE.md`.

## Global Constraints

- Every constraint of plans 1 and 2 holds: no Qt in `kapelle-core` (`cargo tree -p kapelle-core` shows no `qtbridge` or `cxx`), numbered CBOR fields never reused, no network port, exact copy, the worktree rule (`target` is a symlink to the main checkout's; never `cargo clean`).
- **CBOR stays additive and `PROTOCOL_VERSION` stays `1`.** New fields on existing types are `Option<T>` or `#[cbor(default)]`; the one new `Request` variant is `ReadFile` = 9, the one new `Reply` variant `File` = 10.
- **The window's protocol (`protocol.rs`, JSON) is additive too:** new fields on existing types are `#[serde(default)]`; the variant-count assertions in `every_command_round_trips` (34) and `every_event_round_trips` (19) move up by the variants added.
- **No `SCHEMA_VERSION` bump** (`crates/core/src/store.rs`, still `1`). New state that must outlive a restart is a field of a stored JSON body with a serde default (Task 3): an older Kapelle reads it, and drops it when it rewrites that row. A task that finds a bump unavoidable stops and asks for a ruling.
- **No periodic timers.** The service wakes only at deadlines worked out from state (the asks' deadlines, a link's grace). In QML a `Timer` is allowed only as a single-shot deadline for the moment what is shown next changes, running only while it is shown (`Elapsed.qml`, Task 8); the composer's existing one-second tick for Claude Code's background tasks stays as it is.
- **The service's task never blocks on I/O.** Questions to a PC go through `Service::ask` and come back as `Internal::Answered`; nothing new reads files on the loop.
- ssh is run as `<sshCommand> -T -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=2 <destination> kapelle --serve --profile <profile>` (Task 1 adds `ConnectTimeout`). Reconnect backoff is 1, 2, 4, 8, 16, 32, then 60 s, and starts over only after a connection that stayed up 60 s (Task 1; plan 1 started it over at every hello).
- **The QML follows the existing pages' Kirigami style:** settings are `FormCard` pages (`SettingsPage.qml`); a page of its own is a layer pushed on `pageStack.layers` with Esc to go back (`ImportPage.qml`), never a popup, since pictures don't show popups; rows are `Delegates.RoundedItemDelegate`; questions are `Kirigami.PromptDialog`. Every `Label`, `Heading` or `Text` whose text isn't a literal sets `textFormat: Text.PlainText` (`tools/check-qml-text.py` fails otherwise). A new QML file is embedded only after `touch crates/app/src/main.rs` (NOTES, qtbridge).
- A model row has at most 15 fields (qtbridge). `SideItem` reaches 15 in Task 8; nothing more goes on it.
- **Copy is plain words, like the existing UI text.** Exact copy (new):
  - durations: plan 2's (`{s} s` under a minute, `{m} min` under an hour, `{h} h {m} min` above); `{ago}`: `just now` under a minute, else `{duration} ago`.
  - thread header, machine disconnected: `{name} disconnected {ago} · {n} jobs running there` (`1 job running there`; with none, the part before ` · ` alone), with a `Reconnect` button. Refused: the refusal's own message, with `Reconnect`.
  - sidebar, working shelf, a thread whose only work is PC jobs: `{project} · running on {name}`.
  - job row while its machine is disconnected: `{duration} when {name} disconnected`; its buttons `Show output` / `Hide output` and `Stop job`, off then, with the tooltip `{name} is disconnected`.
  - stopping a job: title ``Stop job `{label}` on {name}?``, subtitle `It is stopped there, and the agent is told.`, actions `Stop job` and `Keep it running`.
  - the job-ended note's row: `Kapelle · {title}` (as now); opened, its text under the title `What the agent was told`.
  - quit question, after the existing sentence when threads are working: `{n} commands keep running on {name}.` (`1 command keeps running on {name}.`; several machines: `3 commands keep running on PC, 1 on Lab.`) then `Their threads are told when they end, once Kapelle runs again.`
  - a PC that doesn't answer an ask in time: `{name} didn't answer in time.`; adding a project: `{name} didn't answer in time, so {path} wasn't added.`; either followed by ` The last try: {reason}` when the machine said why it isn't connected.
  - reader, machine disconnected: `{name} is disconnected; its files can be read once it is back.`
  - hello deadline: `{name} didn't say hello in time.`
  - machines: `A machine needs a name.`, `A machine's name can't have ":" in it.`, `There is already a machine named {name}.`, `{name} still has projects: {titles}. Remove them first.` (titles joined by `, `). ssh destination and data checks keep `SshDial::new`'s messages.
  - `--in`: `No profile named "{name}" in {config file}; the profiles are: {names}` (joined by `, `), and with none: `There are no profiles in {config file}; leave out --in.`
- No test reaches another machine or a real ssh server: core tests use the in-process PC (`crates/core/tests/remote_common`: `Pc`, `Gate`, `Swap`, `Cut`), app tests and pictures `crates/app/tests/fake_ssh.sh` with `KAPELLE_BIN` and `KAPELLE_REMOTE_START=direct`. No paid live run in this plan.
- Commits: `Area: what it does`, then a blank line and `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Never run `cargo fmt`; match the surrounding code by hand.
- No version bump in any task: it comes with the merge (a patch, `CLAUDE.md`: nothing an older Kapelle can't read).

## Rulings (open questions settled while writing this plan)

1. **Slash commands of a PC project** are what Claude Code takes in the project's stand-in folder: its own and the user's (`~/.claude`). The project's `.claude/commands` and skills on the PC are not listed: the spec doesn't load them ("Projects on a machine"), so Claude Code couldn't run them.
2. **Removing a machine that still has projects is refused**, naming them. Removing it would strand those projects with no way to reach their folders; the page says which to remove first.
3. **"Test" goes through the machine's own link**, not a second connection: the PC closes a laptop's earlier connection when that laptop says hello again (`server::Server::hello`), so a second link would cut the working one. `--check-machine` keeps its own link, as now.
4. **Show output streams** through the link's existing `watch`: the PC already pushes watched output. It starts at the last 64 KiB; the window keeps the last 64 KiB.
5. **Relative times** in QML ("14 min ago", a job's "2 h 3 min") use a single-shot `Timer` armed for the moment the text next changes, only while shown (Global Constraints).
6. **The job note is marked as Kapelle's** the way Claude Code marks its own: the agent gets the preamble Claude Code 2.1.332 puts before its `<task-notification>` (recorded in `crates/core/tests/corpus/claude-2.1.332/bash.json`), then the note inside `<kapelle-job-notification>…</kapelle-job-notification>`, then `</system-reminder>`. The row keeps its title; `ItemBody::JobNote.text` stays the note alone.
7. **The quit question is in scope** (spec, "The tools"): a thread whose only work is PC jobs is no longer counted as "stopped" by quitting, and the machines' jobs are named.
8. **A link closes 5 minutes after nothing of its machine is left** (no session, starting session, tracked job, note, ask, tool call or watched output). The grace keeps Reconnect, Test and back-to-back sessions from opening and closing ssh at once.
9. **`--in` also travels to a running window** in the instance request; otherwise it would be ignored silently there.
10. **The header's job count is the thread's own** (`ThreadView.jobs_running`); the Machines page shows the machine's total.
11. **The sidebar and the header mark a machine disconnected only while Kapelle keeps a link to it** (`MachineView.linked`): with no link, Kapelle doesn't know, and says nothing.
12. **A thread stopped by quitting is held** like a stopped one, so a job ending after the restart doesn't wake it.
13. Not done here, left in NOTES: a note waiting for its output while the PC is away keeps its thread Working (it can't be tested without a race); `tools/check-claude.sh` checking the `--tools` names (needs a billed turn); the PC-side jobs items.

## Review Focus

1. **Renaming a machine or changing its ssh destination while its threads work** (a call in flight, a job tracked): nothing in flight is lost, the job's note still comes, and a new destination answering as another computer is refused. → Task 4.
2. **A PC that hangs rather than fails** (sleeping, no route, ssh waiting on a TCP connect): adding a project, listing folders, Test and the reader each answer within their deadline with a plain reason, and a dial that never says hello is given up. → Tasks 1, 4, 6, 11.
3. **Kapelle quit while jobs run, and started again after they ended or while the PC is away**: each ended job's note comes once, when the PC is back; a stopped thread stays held. → Task 3.
4. **Folder names and typed paths the list didn't expect** (spaces, a newline, a leading dot, `~/x`, a trailing `/`, a file's path, a folder with thousands of subfolders): listed as the PC names them, hidden ones last, a file refused with the PC's message. → Task 6.
5. **Show output on a job that wrote gigabytes, or bytes that aren't text**: only the last 64 KiB crosses at first, lossily decoded, and the window never holds more than 64 KiB. → Task 9.

## File Structure

```
crates/core/src/remote/link.rs            hello deadline, ConnectTimeout, backoff after a healthy minute, reconfigure
crates/core/src/remote/server/mod.rs      hello deadline, accept errors, ReadFile, Output.size, waypipe
crates/core/src/remote/server/jobs.rs     a read past the end gives the size
crates/core/src/remote/wire.rs            Request::ReadFile, Reply::File, FileKind, Reply::Output.size, MachineStatus.waypipe
crates/core/src/remote/mod.rs             on_path()
crates/core/src/mcp.rs                    accept errors wait
crates/core/src/model.rs                  PcJob, Thread.pc_jobs, Thread.held
crates/core/src/protocol.rs               machine, folder and job commands and events; MachineView fields; MachineCheck
crates/core/src/files.rs                  text_body, image_body: a file's bytes to what the reader shows
crates/core/src/service/machines.rs       refusal, settings edits, Test, asks with deadlines, folders, closing links
crates/core/src/service/remote_jobs.rs    jobs kept on the thread, StopJob, WatchJob, the note's wrapper
crates/core/src/service/remote_files.rs   (new) the reader and images of PC projects; their slash commands
crates/core/src/service/{mod,queue,turns,lifetime,remote_sessions}.rs
crates/core/src/view.rs                   sidebar machine fields, JobNote rows, quit_question
crates/core/src/demo.rs                   seed_pc
crates/core/src/tools/schemas.json        readOnlyHint
crates/app/src/{main,add_project,instance,remote_modes}.rs   --in, --seed-pc, --machines, --add-on; check-machine's waypipe
crates/app/src/ui.rs                      machines, folders, the open thread's machine, PC jobs, the quit question
crates/app/src/qml/MachinesPage.qml       (new) Settings → Machines
crates/app/src/qml/RemoteFolderPage.qml   (new) a folder on a machine, for a project
crates/app/src/qml/Elapsed.qml            (new) "14 min ago", "2 h 3 min", refreshed at the next change
crates/app/src/qml/PcJobs.qml             (new) the thread's PC jobs in the composer's strip
crates/app/src/qml/rows/JobNoteRow.qml    (new)
crates/app/src/qml/{SettingsPage,Sidebar,ChatView,Composer,Main}.qml
crates/app/tests/qml/tst_elapsed.qml      (new)
tools/qml-smoke.sh, tools/shot.sh; docs/remote-projects.md, README.md, NOTES.md
```

---

### Task 1: The link's loose ends

What plan 1's reviews left for plan 3 (NOTES), and plan 2's refusal gap. Already done, checked while writing this: `reconnect_now` while dialing does nothing (`Order::ReconnectNow`), each relay's unit has its own name, and the OS errors named in NOTES now carry their paths.

**Files:**
- Modify: `crates/core/src/remote/link.rs`, `crates/core/src/remote/server/mod.rs`, `crates/core/src/mcp.rs`, `crates/core/src/service/machines.rs`
- Test: `crates/core/tests/remote_link.rs`, `remote_service.rs`, `service_machines.rs`; `crates/core/tests/remote_common/mod.rs` (a dialer that can fail)

**Interfaces:**
- Produces: `LinkConfig.hello_wait: Duration` (30 s) and `LinkConfig.healthy: Duration` (60 s); `ServerConfig.hello_wait: Duration` (30 s). `remote_common::Flaky::new(inner: Arc<dyn Dial>)`: dials through `inner`, but fails at once with an error while `down` is set (`set_down(bool)`; `dialer()` like `Gate::dialer()`).

- [ ] **Step 1: Failing tests:**
  - `ssh_args_are_exactly_these` updated to the Global Constraints line.
  - `a_dial_that_never_says_hello_is_given_up` (`hello_wait` 200 ms, a PC that accepts and stays silent): `LinkEvent::Disconnected { reason: "PC didn't say hello in time." }`, then another dial comes.
  - `backoff_starts_over_after_a_healthy_minute` replaces `backoff_starts_over_after_a_hello` (paused time): three connections that break right after hello are dialed again 1, 2 and 4 s later; after one that stayed up 60 s, the next dial is 1 s later.
  - `a_connection_without_hello_is_closed` (`ServerConfig.hello_wait` 200 ms, a short `idle_quit`): a raw socket that sends nothing is closed within the wait, and the service then quits for idleness.
  - `a_refused_machine_waits_again_after_a_failed_reconnect` (a `Flaky` around a `Swap`): a PC project's tool call fails at once while the machine is refused (`Swap` to a PC with another id); `Flaky` down and `Command::ReconnectMachine`: `Machines` shows a reason and no refusal, and a new tool call gets no answer within 300 ms; `Swap` back to the first PC and `Flaky` up: that call is answered.
- [ ] **Step 2:** Run; they fail.
- [ ] **Step 3:** Implement. `open()` runs under `timeout(hello_wait)`. `failures` resets in `lost` when the connection being lost had lasted `healthy`, not in `connected`. The PC's `connection()` reads the hello under `timeout(hello_wait)` and ends without one. An accept error, PC and MCP, waits 1 s before the next accept: in the MCP's own task a `sleep`; in the PC's loop an `accept_paused_until: Option<Instant>` guarding the accept arm, so other events go on (no test: an `EMFILE` can't be made without starving the test process). `LinkEvent::Disconnected` sets `refused = false`.
- [ ] **Step 4:** `cargo test -p kapelle-core` passes.
- [ ] **Step 5:** Commit `Remote: the link's loose ends, and a refused machine waits again after a failed try`.

### Task 2: `--add-project --in <profile>`

**Files:**
- Modify: `crates/app/src/main.rs`, `crates/app/src/add_project.rs`, `crates/app/src/instance.rs`, `crates/app/src/ui.rs` (the instance request's profile)
- Test: unit tests in `add_project.rs` and `instance.rs`; `crates/app/tests/add_project.rs`

**Interfaces:**
- Produces: `pub fn add_project::profile_named(config_file: &Path, name: &str) -> Result<Id, String>` (exact name; errors per Global Constraints); `instance::Request::AddProject` gains `profile: Option<Id>`, sent as `"profile": "<id>"` in the line's JSON and read when present; `add_project::alone(config, listener, target, profile: Option<Id>)`.

- [ ] **Step 1: Failing tests:** `a_profile_is_found_by_its_name` (two profiles in a config file: `Work` → its id); `an_unknown_profile_lists_the_known_ones` (`Lab` → the copy naming `Work, Personal`; no profiles → the "leave out --in" copy); `add_project_requests_carry_a_profile` (round trip with and without, and a line from 0.5.1 without the field parses with `None`); app: `adds_a_project_into_a_profile` (no window, fake ssh: `--add-project PC:<dir> --in Personal` exits 0 and the project's `profile` in the database is Personal's id); `in_without_add_project_is_a_usage_error`; `an_unknown_profile_is_refused_before_anything_starts` (exit 1, nothing dialed).
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement. `--in` is checked with the machine, before the instance claim. Without a window the add goes in that profile; a running window uses it instead of the profile shown. `--help` lists `--in <profile>` under `--add-project`.
- [ ] **Step 4:** `cargo test -p kapelle` passes.
- [ ] **Step 5:** Commit `App: --add-project --in puts the project in a profile`.

### Task 3: A thread's PC jobs survive a restart

**Files:**
- Modify: `crates/core/src/model.rs`, `crates/core/src/service/{remote_jobs,queue,lifetime,mod,turns}.rs`, every `Thread { .. }` literal (`demo.rs`, `t3`/`import.rs`, tests)
- Test: `crates/core/tests/service_remote_jobs.rs`; `store.rs` unit tests

**Interfaces:**
- Produces (model.rs):
  - `pub struct PcJob { pub id: Id, pub label: String, pub command: String, pub started_at: Ts /* the PC's clock */, #[serde(default)] pub ended: bool /* ended, its note not given yet */ }`
  - `Thread.pc_jobs: Vec<PcJob>` (`#[serde(default, skip_serializing_if = "Vec::is_empty")]`) and `Thread.held: bool` (`#[serde(default, skip_serializing_if = "std::ops::Not::not")]`). `held` replaces `Live.held`: set by `hold_queue`, cleared by `deliver`, stored.
  - The window sees both in `ThreadView` (flattened), which Task 10 uses.

- [ ] **Step 1: Failing tests:**
  - `jobs_survive_a_restart`: a background job; `h.restart()`; the thread is working with `jobs_running == 1` from the first sidebar, and the link to PC is opened with no command; `go()`; after `OpenThread`, the note comes (`one_job_note`).
  - `a_job_that_ended_while_kapelle_was_closed_is_noted`: `h.stop()`, `go()`, the PC job ends, `h.restart()`: the note comes once (none more after 2.5 s).
  - `a_stopped_thread_stays_held_after_a_restart`: Stop, restart, `go()`: the queue gets one held note, no `JobNote` item within 500 ms.
  - `quitting_mid_turn_holds_the_thread`: a job and a turn running; restart; `go()`: the note is held.
  - `restart_with_the_pc_away_notes_once_after_reconnect` (`Gate` closed across the restart; the job ends meanwhile; open the gate): one note.
  - store: `a_thread_from_before_reads_without_the_new_fields` (JSON without `pcJobs`/`held` reads as empty/false; a thread with neither writes neither key).
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement. One `fn save_pc_jobs(&mut self, thread: Id)` writes `thread.pc_jobs` from `remote_jobs.running` (ended false) and the thread's note being gathered (ended true), storing the thread only when it changed; called wherever `count_jobs` is, and in `note_due`/`send_note`. At start (`run`, before the loop) each stored job goes back into `running` (status `Running`, `dir` its project's path), and a link is opened to each machine with any: `list_jobs` then uses their oldest `started_at` as `ended_since`, and those that ended give their notes as now. `stop_for_quitting` holds the threads it stops.
- [ ] **Step 4:** `cargo test -p kapelle-core` passes.
- [ ] **Step 5:** Commit `Service: a thread's PC jobs, and its held mark, outlive a restart`.

### Task 4: Machines in the service: settings, Test, state, asks that give up

**Files:**
- Modify: `crates/core/src/protocol.rs`, `crates/core/src/service/{machines,mod}.rs`, `crates/core/src/remote/link.rs` (`reconfigure`), `crates/core/src/remote/{mod,wire}.rs`, `crates/core/src/remote/server/mod.rs` (waypipe), `crates/app/src/remote_modes.rs` (`--check-machine` prints GPUs and waypipe)
- Test: `crates/core/tests/service_machines.rs`, `remote_link.rs`, `wire.rs` and `protocol.rs` unit tests

**Interfaces:**
- Produces (protocol.rs):
  - `Command::AddMachine { name: String, ssh: String, #[serde(default)] data: Option<String> }`, `EditMachine { name: String, new_name: String, ssh: String, #[serde(default)] data: Option<String> }`, `RemoveMachine { name: String }`, `TestMachine { name: String }`. `data` is `MachineConfig.profile` (`None` or empty: `default`).
  - `MachineView` gains `#[serde(default)]` `ssh: String`, `data: Option<String>`, `linked: bool` (Kapelle keeps a link to it now), `refused: bool`, `lingering: Option<bool>` (as its status last said; the spec has the page say when it is off). `since` is when the link opened if it hasn't connected since.
  - `Event::MachineTested { name: String, #[serde(default)] check: Option<MachineCheck>, #[serde(default)] problem: Option<String> }`; `pub struct MachineCheck { kapelle: String, id: Id, os: String, cpus: u32, gpus: Vec<String>, lingering: bool, waypipe_there: Option<bool> /* None: its Kapelle is older */, waypipe_here: bool }`.
- Produces (core):
  - **Asks with deadlines**, which Tasks 6 and 11 use too: `Timings.ask_wait: Duration` (30 s). `Machines.asked` entries the window waits on carry a deadline `ask_wait` from when they were asked (`Service::ask_until(call, asked, outcome, wait)` beside `ask`); `Service::ask_deadline() -> Option<Instant>` joins `next_deadline`, and past it the call is cancelled on its link and answered with the copy in Global Constraints (` The last try: {reason}` from the machine's state). Here: `Asked::Test { machine }`, and the existing `Asked::Folder`, which gains the `path` asked for its copy.
  - `LinkHandle::reconfigure(&self, name: String, dial: Option<Arc<dyn Dial>>)` (with a dial: the connection is dropped and the new way dialed at once; calls wait across as for a lost connection; without: only the name); `MachineStatus.waypipe: Option<bool>` = `#[n(5)]`; `pub fn remote::on_path(program: &str) -> bool`; `ServerConfig.has_waypipe: Arc<dyn Fn() -> bool + Send + Sync>` (default `on_path("waypipe")`, run once at start beside `find_gpus`).

- [ ] **Step 1: Failing tests:**
  - `machines_are_added_edited_and_removed`: each command changes `config.json` (other fields kept) and the next `Machines` (`ssh`, `data`).
  - `machine_settings_are_checked`: empty name, `a:b`, a duplicate, ssh `-x`, data `a b` → `Problem` with the copy; the file unchanged.
  - `a_machine_with_projects_isnt_removed`: `Problem` `PC still has projects: work. Remove them first.`
  - `renaming_a_machine_keeps_its_work` (Review Focus 1): a background job running; rename PC → Box: `Machines` shows Box with `jobs_running == 1`; `go()`: the note comes; `jobs_running == 0`.
  - `a_new_ssh_destination_is_dialed_and_calls_wait_across`: two ways to one `Pc`; a call in flight while `ssh` is edited is answered, through the new way (the old way's dial count stays).
  - `a_new_destination_answering_as_another_computer_is_refused`: `ssh` edited to a way to a `Pc` with another id: `Machines` shows `refused`, and a tool call fails at once with the plan 1 copy.
  - `an_add_on_a_machine_that_doesnt_answer_is_given_up` (`Gate` closed, `ask_wait` 300 ms): `Problem` `PC didn't answer in time, so {path} wasn't added.`; opening the gate later adds nothing.
  - `test_reports_what_the_machine_says`: `MachineTested` with `id == MACHINE`, `cpus > 0`, `waypipe_there == Some(_)`; `test_of_a_machine_that_doesnt_answer_says_so` (`Gate` closed, `ask_wait` 300 ms): `problem == "PC didn't answer in time."`; `test_of_a_refused_machine_gives_the_refusal`.
  - `linked_and_since_follow_the_link`: no link at start (`linked: false`); after the first use `linked` and `since` the moment it opened.
  - `reconfigure_redials_and_keeps_calls` (remote_link.rs); `machine_status_without_waypipe_reads_as_none` (wire.rs).
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement. Edits validate, then `save_config()` and `emit_machines()`. A rename re-keys every name-keyed thing (`Machines.links`/`states`/`asked`, `RemoteJobs.running`/`notes`/`listings`) in one `fn rename_machine(&mut self, from: &str, to: &str)`; an ssh or data change calls `reconfigure` with a new dial from `self.dialer`. The `id` is kept (a new destination answering as another computer is refused, as now). Removal drops the link and the state. Test: `reconnect_now` if refused, then `Request::Status` on the machine's own link (Ruling 3) asked with `ask_wait`; `waypipe_here` is found once in `Service::open`. `--check-machine` prints two more lines: `GPUs: {names or "none found"}` and `waypipe: here {yes|no}, on {destination} {yes|no|unknown}`.
- [ ] **Step 4:** `cargo test -p kapelle-core -p kapelle` passes.
- [ ] **Step 5:** Commit `Service: machines are added, edited, removed and tested; asks give up in time`.

### Task 5: Settings → Machines

**Files:**
- Create: `crates/app/src/qml/MachinesPage.qml`
- Modify: `crates/app/src/ui.rs` (consumes `Event::Machines` and `MachineTested`), `crates/app/src/qml/SettingsPage.qml` (a "Machines" card opening the page, as "Import from T3 Code…" does), `crates/app/src/qml/Main.qml` (`--machines` opens Settings, then the page), `crates/app/src/main.rs` (accepts `--machines`), `tools/qml-smoke.sh`

**Interfaces:**
- Consumes: Task 4's commands and events.
- Produces (ui.rs): `Ui.machines: RefCell<Vec<MachineView>>` (Tasks 7, 8, 10, 12 read it); session property `machines`: `[{name, ssh, data, connected, linked, refused, since, reason, lingering, jobsRunning, projects: [titles], testing: bool, test: {lines: [string], problem: string} | null}]`; slots `add_machine(name, ssh, data)`, `edit_machine(name, new_name, ssh, data)`, `remove_machine(name)`, `test_machine(name)`, `reconnect_machine(name)`.

- [ ] **Step 1:** The page: a `FormCard.FormCardPage` titled `Machines`, Esc pops it. A first card says what this is (`Other computers this one reaches over ssh. A project can live on one of them.`). One card per machine: `Name`, `ssh destination` and `Data on it` (placeholder `default`) as the settings page's `NameField`s, each edited on `editingFinished`; its state line (`Connected since {hh:mm}`, `Disconnected {ago}: {reason}`, the refusal's message, or `Not connected; Kapelle connects when a project there needs it.`), `{n} jobs running there`, and while its last status said lingering is off, `Lingering is off on {name}: work there stops when you log out of it.`; `Reconnect` (while linked and not connected, or refused); `Test` (`Testing…` meanwhile) with its findings below as lines (`Kapelle {version}`, `{os}, {cpus} CPUs, {GPUs or "no GPU found"}`, `Machine id {id}`, `Lingering: on` or `Lingering: off — work there stops when you log out of it`, and waypipe: `waypipe: on both`, `only on this computer`, `only on {name}`, `on neither`, or `waypipe on {name}: unknown (its Kapelle is older)`), or its problem; `Remove this machine`, off with `Used by {titles}. Remove those projects first.` when it has projects, else asking first in a `PromptDialog`. A last card adds one (`Name`, `ssh destination`, `Data on it`, `Add machine`). With none: `No other machines yet`.
- [ ] **Step 2:** `tools/qml-smoke.sh` gains a run with `--machines` on a config with a machine (`sshCommand` `false`), and `tools/check-qml-text.py` passes.
- [ ] **Step 3:** Run `tools/qml-smoke.sh` (quiet), `tools/qml-tests.sh` (`QT_QPA_PLATFORM=offscreen`), `cargo test -p kapelle`; look at `SHOT_ARGS=--machines tools/shot.sh /tmp/machines.png` by eye.
- [ ] **Step 4:** Commit `Window: Settings → Machines, with Test`.

### Task 6: Folders on a machine

**Files:**
- Modify: `crates/core/src/protocol.rs`, `crates/core/src/service/{machines,mod}.rs`
- Test: `crates/core/tests/service_machines.rs`

**Interfaces:**
- Consumes: `ask_until` and `ask_wait` (Task 4).
- Produces: `Command::ListFolders { request: Id, machine: String, path: String /* "" for home */ }` → `Request::ListDir`, asked as `Asked::Folders { request, machine }` with `ask_wait` → `Event::Folders { request: Id, machine: String, path: String /* canonical, as the PC answered; "" on failure */, folders: Vec<String>, #[serde(default)] problem: Option<String> }`.
- [ ] **Step 1: Failing tests:**
  - `folders_on_a_machine_are_listed` (Review Focus 4): `""` → the PC's home and its folders, hidden ones last; a folder with `a b`, `new\nline` and `.dot` in it lists them as named; `~/work/` → the canonical `work`; a file's path → `problem` `{path} isn't a folder on {hostname}.`; 3 000 subfolders all come back.
  - `folders_on_a_machine_that_doesnt_answer` (`Gate` closed, `ask_wait` 300 ms: `problem` `PC didn't answer in time.`, with ` The last try: …` when a dial failed first) and `folders_on_a_refused_machine_say_why`.
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement. The guide's "waits for the PC's answer with no time limit" changes in Task 13.
- [ ] **Step 4:** Pass, whole `kapelle-core`.
- [ ] **Step 5:** Commit `Service: folders on a machine, for the window`.

### Task 7: Adding a project on a machine from the window

**Files:**
- Create: `crates/app/src/qml/RemoteFolderPage.qml`
- Modify: `crates/app/src/ui.rs`, `crates/app/src/qml/Sidebar.qml`, `crates/app/src/qml/Main.qml` (`--add-on <name>` opens the page), `crates/app/src/main.rs`, `tools/qml-smoke.sh`

**Interfaces:**
- Consumes: Task 6's `ListFolders`/`Folders`, `Ui.machines` (Task 5).
- Produces (ui.rs): session property `folders`: `{request, machine, path, folders, problem, waiting}` (answers to an older `request` are dropped); slots `list_folders(machine, path)`, `add_project_on(machine, path)` (`AddProject` with that machine and the profile shown), `parent_folder(path) -> String` (`/a/b` → `/a`, `/a` → `/`, `/` → `/`).
- [ ] **Step 1: Failing test:** `parent_folder_goes_up_one` (ui.rs unit test, the cases above).
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. "Add project" with no machines opens the system folder picker, as now; with some, a menu: `On this computer…`, then `On {name}…` per machine. The page (a layer titled `Add a project on {name}`): the path in a text field (Enter lists what is typed; placeholder `A folder on {name}: /home/me/project or ~/project`), `Home` and `Up` buttons, `Asking {name}…` while waiting, the problem in an `InlineMessage`, the folders as rows that open on click, and `Add this folder`, which adds the folder shown and goes back.
- [ ] **Step 4:** `tools/qml-smoke.sh` gains a run with `--add-on PC` on a config whose `sshCommand` is `crates/app/tests/fake_ssh.sh` (`KAPELLE_BIN`, `KAPELLE_REMOTE_START=direct`, `HOME` a temp folder with made-up subfolders); quiet. `cargo test -p kapelle` passes.
- [ ] **Step 5:** Commit `Window: a project on another machine, from a folder list it serves`.

### Task 8: Disconnected marks

**Files:**
- Create: `crates/app/src/qml/Elapsed.qml`, `crates/app/tests/qml/tst_elapsed.qml`
- Modify: `crates/core/src/view.rs`, `crates/app/src/ui.rs`, `crates/app/src/qml/{Sidebar,ChatView}.qml`, `crates/core/src/demo.rs` and `crates/app/src/main.rs` (`--seed-pc <ssh command>`), `tools/qml-smoke.sh`

**Interfaces:**
- Consumes: `MachineView` (`linked`, `refused`, `since`; Task 4), `Thread.pc_jobs` (Task 3).
- Produces:
  - `view::sidebar(projects, threads, machines: &[MachineView], folds, filter)`; `SideRow` (and `SideItem`) gains `machine: String` (project and working rows: its machine's name; empty for this computer), `away: bool` (that machine is linked and not connected, or refused), `detail: String` (a working row whose thread has only PC jobs: `running on {name}`).
  - Session properties for the open thread: `threadMachine` (name or ""), `threadMachineAway` (bool), `threadMachineSince` (ms), `threadMachineProblem` (the refusal, or ""), `threadJobs` (its `jobs_running`).
  - `Elapsed.qml`: `QtObject { property real since; property bool active; readonly property string duration; readonly property string ago }` (Global Constraints' formats; a negative span, from clocks that disagree, is `0 s`), refreshed by a single-shot `Timer` at the next change while `active`; `function describe(ms)` and `function nextChange(ms)` for the test.
  - `pub fn demo::seed_pc(store: &Store, now: Ts, machine: Id) -> StoreResult<Id /* thread */>`: a project `render` at `/home/me/render` on `machine`, a thread `Train the denoiser` (newest) with a message, a `Bash` tool row, an answer, a `JobNote` and two `pc_jobs` (`train`, `python train.py --epochs 40`, started 2 h ago; `eval`, 14 min ago). `kapelle --seed-pc <ssh command>` also writes the machine `PC` (`ssh` `pc`, that `id`) and `sshCommand` into the data's `config.json`: for throwaway data only (pictures, smoke), and says so in `--help`.
- [ ] **Step 1: Failing tests:** view.rs `the_sidebar_names_a_projects_machine`, `a_disconnected_machines_projects_are_marked` (linked and not connected: `away`; not linked: not), `a_thread_with_only_pc_jobs_says_running_on_pc`; `tst_elapsed.qml` (`describe`: 0 → `0 s` / `just now`, 59 999 → `59 s` / `just now`, 840 000 → `14 min` / `14 min ago`, 11 520 000 → `3 h 12 min`, −5 000 → `0 s`; `nextChange` at 59 s is 1 s, at 14 min 30 s is 30 s).
- [ ] **Step 2:** Run (`cargo test -p kapelle-core view`, `QT_QPA_PLATFORM=offscreen tools/qml-tests.sh`); fail.
- [ ] **Step 3:** Implement. A project row shows its machine's name after the title in the disabled colour; away, a `network-disconnect` icon and that name in the negative colour, tooltip `{name} is disconnected`. A working row's second line is `{project} · running on {name}`. Under the thread's tool bar, a `Kirigami.InlineMessage` (warning) with the header copy and a `Reconnect` action, while the machine is away or refused.
- [ ] **Step 4:** `tools/qml-smoke.sh` gains a run on `--seed-pc false` data with `--open-newest`; quiet. `cargo test --workspace` passes.
- [ ] **Step 5:** Commit `Window: a disconnected PC is shown on its projects and threads`.

### Task 9: Jobs from the window, in the service

**Files:**
- Modify: `crates/core/src/protocol.rs`, `crates/core/src/service/{remote_jobs,machines,mod}.rs`, `crates/core/src/remote/{wire,server/mod,server/jobs}.rs`, `crates/core/src/view.rs`
- Test: `crates/core/tests/service_remote_jobs.rs`, `remote_service.rs`, `view.rs` unit tests

**Interfaces:**
- Produces:
  - `Command::StopJob { thread: Id, job: Id }` → `Request::StopJob` on the thread's machine; a job that isn't that thread's is ignored. Its end comes as any job's: a note.
  - `Command::WatchJob { thread: Id, job: Id, watch: bool }` → while watched, `Event::JobOutput { thread: Id, job: Id, text: String /* new output, lossy UTF-8 */ }`. Watching starts with `ReadOutput { job, from: u64::MAX, max: 0 }` for the size, then `link.watch(job, size.saturating_sub(64 KiB))`; `LinkEvent::Output` for a watched job becomes `JobOutput`. Unwatched on `watch: false`, when another thread is opened or the thread closed, and at the job's end.
  - `Reply::Output` gains `#[n(3)] #[cbor(default)] size: u64` (the log's length now); a read from past the end answers no bytes and the size.
  - `RowKind::JobNote` (`jobNote` in `ChatItem`): text the title (`Kapelle · {title}`), openable; open, a `Detail` row titled `What the agent was told` with the note's text.
- [ ] **Step 1: Failing tests:** `stopping_a_job_from_its_row` (the PC job ends `Killed`; a note titled ``job `wait` killed by signal 15, …`` follows); `stopping_another_threads_job_does_nothing`; `watching_a_job_streams_its_output` (texts joined equal the job's output so far, then what it writes next; nothing after `watch: false`); `watching_a_big_job_sends_only_its_tail` (Review Focus 5: a job writing 200 KB and some non-UTF-8 bytes: the first texts total at most 64 KiB and end with its last line); `read_output_past_the_end_gives_the_size` (remote_service.rs); `a_job_note_opens_to_its_text` (view.rs).
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. **Step 4:** Pass, whole `kapelle-core`.
- [ ] **Step 5:** Commit `Service: jobs are stopped and watched from the window`.

### Task 10: Job rows in the window

**Files:**
- Create: `crates/app/src/qml/rows/JobNoteRow.qml`, `crates/app/src/qml/PcJobs.qml`
- Modify: `crates/app/src/ui.rs`, `crates/app/src/qml/{ChatView,Composer}.qml`

**Interfaces:**
- Consumes: Task 9's commands, event and row kind; `Thread.pc_jobs` (Task 3); the open thread's machine (Task 8); `Elapsed.qml`.
- Produces (ui.rs): session properties `pcJobs` (`[{id, label, command, startedAt}]`, the open thread's jobs not ended) and `jobOutputs` (`{job id: text}`, the last 64 KiB each, emptied when a job's output is asked for again); slots `stop_job(job)`, `watch_job(job, watch)`.
- [ ] **Step 1:** `JobNoteRow.qml`: a row like `ToolRow`'s (arrow when openable, `utilities-terminal` icon, the title in the notice's italic disabled style), opening through `Backend.toggleRow`. `PcJobs.qml`, in the composer's strip of running work above Claude Code's background tasks: per job its label, its command in monospace (elided), how long (`Elapsed.duration`), `Show output`/`Hide output`, and `Stop job` asking first with the copy in Global Constraints. Shown output: the last 40 lines in monospace, read-only, selectable. While the machine is away, the time reads `{duration} when {name} disconnected` (no `Elapsed`), and both buttons are off with their tooltip.
- [ ] **Step 2:** `tools/qml-smoke.sh` (the `--seed-pc false` run shows both) and `tools/check-qml-text.py` quiet; `cargo test -p kapelle`; look at `tools/shot.sh` of the PC thread by eye.
- [ ] **Step 3:** Commit `Window: rows for jobs on the PC, with their output and Stop`.

### Task 11: The reader and the slash commands of PC projects

**Files:**
- Create: `crates/core/src/service/remote_files.rs`
- Modify: `crates/core/src/remote/{wire,server/mod}.rs`, `crates/core/src/files.rs`, `crates/core/src/service/{mod,machines}.rs` (`reading_later` goes)
- Test: `crates/core/tests/service_machines.rs` (replaces `the_reader_leaves_pc_projects_for_later`), `remote_service.rs`, `files.rs` unit tests, `crates/core/tests/service_remote_turns.rs`

**Interfaces:**
- Produces:
  - `Request::ReadFile { #[n(0)] path: String /* absolute or ~/… */, #[n(1)] max: u64 }` = 9 → `Reply::File { #[n(0)] path: String /* resolved */, #[n(1)] kind: FileKind, #[n(2)] size: u64, #[n(3)] bytes: ByteVec /* empty unless a file of at most max */ }` = 10; `enum FileKind { #[n(0)] File, #[n(1)] Missing, #[n(2)] Folder, #[n(3)] Other }`. Read on the PC off its task, as file tools are; other errors are `Outcome::Failed`.
  - `pub fn files::text_body(bytes: Vec<u8>, size: u64) -> FileBody` and `pub fn files::image_body(path: &Path, bytes: &[u8], size: u64) -> ImageBody`, which `read`/`read_image` now use too.
  - `ReadFile`/`ReadImage` on a PC project: the target resolved against the project's path with `~/` left for the PC; asked with `ask_until` and `ask_wait` (Task 4; `Asked::File`, `Asked::Image`); `FileOpened`/`ImageRead` when answered. Disconnected (linked, not connected): answered at once with the reader copy; refused: the refusal.
  - `ListCommands` on a PC project: the adapter's `commands` in the project's stand-in folder, made first (Ruling 1).
- [ ] **Step 1: Failing tests:** `the_reader_reads_files_on_the_pc` (a Markdown file: `markdown`, `display` relative to the project; `src/a.rs:3`: `line == Some(3)`; missing; a folder; over 2 MiB: `TooLarge`; NUL bytes: `NotText`; `~/notes.md` read from the PC's home); `images_on_the_pc_are_shown`; `the_reader_says_when_the_pc_is_disconnected` (`Gate` closed: the copy at once); `read_file_request_kinds` (remote_service.rs); `pc_project_commands_come_from_its_stand_in` (fake Claude's `initialize` run has the stand-in as its folder; `Event::Commands` comes).
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. **Step 4:** Pass, whole `kapelle-core`.
- [ ] **Step 5:** Commit `Service: the reader and slash commands on PC projects` (two commits are fine).

### Task 12: Loose ends

**Files:**
- Modify: `crates/core/src/service/{machines,mod,remote_sessions,turns,remote_jobs}.rs`, `crates/core/src/view.rs`, `crates/core/src/tools/schemas.json`, `crates/app/src/ui.rs`, `crates/app/src/qml/Main.qml`
- Test: `crates/core/tests/{service_machines,service_remote_turns,service_remote_jobs,service_mcp}.rs`, `view.rs` and `remote_jobs.rs` unit tests

**Interfaces:**
- Produces:
  - `Timings.link_grace: Duration` (5 min). A machine's link is dropped `link_grace` after nothing of it is left (Ruling 8); `MachineView` then `linked: false`, `since` the moment it closed. Whether a machine is in use is worked out after each event the loop handles, like `sidebar_dirty`; the close is a deadline.
  - `Starting` keeps the model and permission mode picked when it began, and the session starts with those (`start_session(thread, prompt, picked: Option<(ModelChoice, PermissionMode)>)`).
  - `remote_jobs::agent_note(text: &str) -> String` (Ruling 6), used by `deliver` for the agent's copy of a note; the stored item keeps `text`.
  - `pub fn view::quit_question(threads: &[ThreadView], machines: &[MachineView]) -> String` ("" when nothing would be lost: no prompt). A thread counts as stopped by quitting if it is working and not only for PC jobs (`jobs_running > 0 && !turn_running && !needs_user`). Session property `quitQuestion`; `Main.qml` asks when it isn't empty.
  - `schemas.json`: `"annotations": {"readOnlyHint": true}` on `Read`, `Glob`, `Grep`, `JobOutput`, `Jobs`; no other tool has annotations.
- [ ] **Step 1: Failing tests:**
  - `a_link_closes_when_nothing_of_its_machine_is_left` (`link_grace` 200 ms, `idle_close` short: once the session closed, `linked` turns false, and the PC sees its connection end); `a_link_stays_while_a_job_runs`; `a_new_message_opens_it_again`.
  - `a_message_queued_while_starting_keeps_its_own_mode` (`Gate` closed during the context wait: a first message in Ask, a second in Full access; the gate opens: the first process's argv has `--permission-mode` for Ask; after the first turn the second message starts a new process with Full access).
  - `the_agent_gets_the_note_as_a_system_notification` (unit: begins with the corpus's preamble exactly, from `<system-reminder>\n[SYSTEM NOTIFICATION - NOT USER INPUT]\n` to the blank line, then `<kapelle-job-notification>\n`, ends `\n</kapelle-job-notification>\n</system-reminder>`); `service_remote_jobs.rs`' `user_texts` expectations now take `agent_note(text)`, and the `JobNote` item still holds `text`.
  - `quit_question_names_pc_commands` (view.rs: two working threads, one only with 3 PC jobs on PC and 1 on Lab → `A thread is still working. Quitting stops it; you can continue it later. 3 commands keep running on PC, 1 on Lab. Their threads are told when they end, once Kapelle runs again.`; only PC jobs → the jobs' sentences alone; nothing → "").
  - `mcp_initialize_and_list` asserts the five annotations.
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. **Step 4:** `cargo test --workspace`, `tools/qml-smoke.sh` quiet.
- [ ] **Step 5:** Commit `Service: links close when unused; a starting session keeps its mode; notes say they are Kapelle's` and `Window: the quit question names commands left running on a PC` (as convenient).

### Task 13: The guide, the notes, and pictures

**Files:**
- Modify: `docs/remote-projects.md`, `README.md`, `NOTES.md`, `tools/shot.sh`

- [ ] **Step 1:** `tools/shot.sh` takes `SHOT_PC=away` (seeds with `--seed-pc false`) or `SHOT_PC=here` (`--seed-pc crates/app/tests/fake_ssh.sh`, `KAPELLE_BIN`, `KAPELLE_REMOTE_START=direct`, a made-up `HOME` with `projects/render`, `projects/website`, `datasets`, `models`). Take, into `/tmp/kapelle-plan3/` (not committed): the Machines page (`SHOT_PC=away SHOT_ARGS=--machines`), the folder list (`SHOT_PC=here SHOT_ARGS="--add-on PC"`), the PC thread with its disconnected header, its job rows and the note row (`SHOT_PC=away`, the thread opened by `--open-newest`). Look at each; fix what looks wrong in the task it belongs to.
- [ ] **Step 2:** The guide: "Setting up" through Settings → Machines (the JSON way kept as the alternative), "Adding a project on the PC" from the window first (the folder list, the 30 s answer), `--in`, the marks while disconnected, job rows (Stop, Show output), the reader, the slash commands (Ruling 1), what survives a restart (the "One gap until plan 3" paragraph goes), the quit question, links closing when unused; "Not there yet" keeps plan 4 only. README's remote paragraph likewise.
- [ ] **Step 3:** NOTES: a section "The window for projects on another machine (plan 3, 2026-11-27)" with what was decided while building (the Rulings that turned out to matter, anything learned), and the "left for" lists trimmed to what is still open (Ruling 13's items, plan 4's).
- [ ] **Step 4:** `cargo test --workspace`, `tools/qml-smoke.sh`, `QT_QPA_PLATFORM=offscreen tools/qml-tests.sh`, `tools/check-qml-text.py`: all quiet.
- [ ] **Step 5:** Commit `Docs: the window for projects on another machine`.
