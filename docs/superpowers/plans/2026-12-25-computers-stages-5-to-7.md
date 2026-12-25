# Computers stages 5 to 7: changing where a project runs, the phone's computers, kwire2. Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Finish the computers design: a project's folder, or its agent with every thread, moves between computers from "Where it runs…"; a computer's row says which jobs it started are running here; the phone and the watch show several computers at once; and the work connection's codec is measured, and built if it is worth it.

**Architecture:** The window moves a project, as the design says: `window::moving::Moving`, a state machine with no drawing and no I/O, takes each computer's events and gives back commands for each. The services do the parts: `SetProjectPlace` for a folder; for a thread, `ExportThread` in parts of about 4 MiB, `ImportThread` into a folder aside, and one transaction at the last part. A thread goes with its tasks, as one: that is what is on one computer or the other.

**Tech Stack:** Rust (tokio, serde, rusqlite, flate2), zax; Kotlin for the phone.

**Spec:** `docs/superpowers/specs/2026-12-17-kapelle-computers-design.md`: "Changing where a project runs", "Moving a project", "The three switches" (jobs outlive the switch), "On the phone", "kwire for the work connection", Build order 5 to 7. The user asked for all of it, uninterrupted (2026-12-25): what was open is decided here.

## Decided here

- **A thread moves with its tasks**, in one import. A task alone on a computer would be in no list there.
- **A thread being moved takes nothing** on the computer it leaves (a message comes back to the composer: "This thread is moving to another computer."), until it has gone, the window gives it up (`KeepThread`), or the window goes.
- **`ThreadMoved { thread, at }` in place of `DeleteThread`:** it goes only as it was when it was given (`at`: its `last_activity_at`), so nothing said since is lost. `ProjectMoved { project }` likewise removes only a project with no threads left.
- **A thread that arrived says so** (`Thread::moved_at`): asked to take it again, a computer answers that it has it, so a move cut between the import and the removal is finished by moving again. If the thread went on on both, it says so and nothing is removed.
- *(After the review: `at` and `moved_at` below are digests of the thread with its tasks, `ThreadMoved { thread, digest }` and `Thread::arrived`; NOTES.md, "Changing where a project runs", says why.)*
- **What a message had attached goes along:** pasted images, attached files, and files imported from T3; the links in its messages are rewritten to the folder they have there. A file gone from the disk stays a dead link, as it was.
- **Not carried:** the agent's session, secrets given to it, jobs (there are none: a busy project isn't moved).
- **An older Kapelle** on the other computer can't take part: `Event::RemoteHost` says its version, and the page says "PC runs Kapelle 0.10.6; update it to move projects there."
- **The machine service lists jobs by who started them:** the machine link's hello gives the laptop's id already, and a job keeps it; the access hello gives it too, so the row's key and the jobs' id meet.

## Global Constraints

- One window: `crates/app/src/zwin/`. What it shows is a signal in `state.rs`'s `Shown`; logic in `Win`; what needs no drawing in `kapelle_core::window`.
- New fields are `#[serde(default)]` and skipped when default; no `SCHEMA_VERSION` change. A client that can't read an event drops the connection: new events go only to who asked.
- What the user reads says "computer", never "machine" or "remote" (`words_test.rs`).
- Copy, verbatim from the spec: "Where it runs…"; "14 threads move to PC. They go on with their history handed to PC's agent."; "2 threads are working: Stop them, or wait until they finish."; "3 jobs of this project are running on PC: Stop them, or wait."; "Moving 14 threads to PC… 6 done"; "Moved to PC: its agent goes on with the history Kapelle gave it."; "3 jobs it started are running here" with "Stop them"; button "Move".
- Never `cargo fmt`. A new integration test file is a module of `crates/core/tests/main.rs`.
- Release: a finished milestone: 0.11.0.

## Review Focus

1. The connection drops between the import and the removal: moving again finishes, with each thread once and nothing lost. (Task 3.)
2. A thread with 30 MB of items and a 10 MiB attachment: no message near the 64 MiB limit, and the files arrive byte for byte. (Task 2.)
3. The user writes into a thread while it moves: the message comes back; it is never lost with the copy removed. (Task 2.)
4. The open thread is one that moves: the window goes on showing it, from its new computer. (Task 4.)
5. A part naming a file `../../x`, or a thread that is another project's: nothing is written outside Kapelle's folders and nobody's thread is replaced. (Task 2.)

---

### Task 1: A project's folder is moved

**Files:** Modify `crates/core/src/protocol.rs`, `service/{projects,machines,dispatch}.rs`, `window/computers.rs` (`may_say`). Create `crates/core/tests/service_moving.rs`.

**Interfaces:** `Command::SetProjectPlace { project: Id, machine: Option<String>, path: PathBuf }`; `Event::ProjectPlaced { project: Id, problem: Option<String> }` to the asker alone; `Service::busy_in(project) -> Option<String>`.

- [ ] **Step 1: Failing tests:** `a_moved_folder_starts_its_next_turn_there_with_the_history` (the fake's cwd is the new folder, `--session-id` not `--resume`, the message begins `<thread-history>`); `a_folder_that_isnt_there_moves_nothing`; `a_busy_project_isnt_moved` (question pending); `a_folder_goes_to_another_computer_and_back` (stand-in made by the next turn, gone after the move back); `two_projects_never_share_a_folder`; `a_key_without_add_projects_moves_nothing` (answered with `ProjectPlaced`).
- [ ] **Step 2:** `cargo test -p kapelle-core --test integration service_moving::` fails to compile.
- [ ] **Step 3: Implement.** Every session of the project is let go; `session`, `fork_session`, `folder` and the sessions kept in `switched` are forgotten.
- [ ] **Step 4:** the same command passes. **Step 5: Commit** "A project's folder can be moved".

### Task 2: A thread is given and taken

**Files:** Create `crates/core/src/service/moving.rs`, `crates/core/src/attachments/moved.rs`. Modify `protocol.rs`, `model.rs` (`Thread::moved_at: Option<Ts>`), `store.rs` (`import_threads`), `service/{mod,dispatch,access,windows}.rs`.

**Interfaces:**
- `ThreadPart { part: u32, threads: Vec<Thread>, folders: Option<MovedFolders>, items: Vec<Item>, queue: Vec<QueuedMessage>, files: Vec<MovedFile>, last: bool }`; `MovedFolders { pasted, attached, imported: String }`; `MovedFile { kind: MovedKind, folder: String, name: String, data: String /* base64 */, whole: bool }` (a file longer than a part comes in several, in order).
- `Command::ExportThread { thread, part: u32 }`, `ImportThread { project, thread, part: Box<ThreadPart> }`, `ThreadMoved { thread, at: Ts }`, `KeepThread { thread }`, `ProjectMoved { project }`.
- `Event::ThreadExported { thread, part: Option<Box<ThreadPart>>, problem }`, `Event::ThreadImported { thread, part: u32, done: bool, problem }`, to the asker alone.
- `attachments::moved::{files_of(text, &Paths) -> Vec<Source>, rewritten(text, from: &MovedFolders, to: &MovedFolders) -> String}`.

- [ ] **Step 1: Failing tests** in `service_moving.rs`: `a_thread_goes_to_another_service_and_back_with_its_ids`; `its_images_and_files_go_along` (bytes equal, links rewritten, the agent handed the new path); `a_task_goes_with_its_thread`; `a_long_thread_goes_in_parts` (parts under 8 MiB each); `a_moving_thread_takes_no_message` and takes them again after `KeepThread`; `a_thread_that_went_on_isnt_removed`; `an_import_given_up_leaves_nothing`; `a_thread_already_there_is_said_to_be`; `a_part_cant_write_elsewhere`. Unit, `moved.rs`: links with `&`, `\` and spaces.
- [ ] **Step 2** run, fails. **Step 3** implement. **Step 4** passes with the whole core suite. **Step 5: Commit** "A thread can be given to another computer, whole".

### Task 3: The move, without a window

**Files:** Create `crates/core/src/window/moving.rs`. Modify `window/mod.rs`, `protocol.rs` (`Event::RemoteHost.kapelle: Option<String>`), `access/client.rs`, `window/computers.rs` (`ComputerState.kapelle`).

**Interfaces:** `Moving::begin(wanted: Wanted, seen: &dyn Fn(&Origin) -> Seen) -> (Moving, Vec<(Origin, Command)>)`; `fn take(&mut self, origin: &Origin, event: &Event) -> Vec<(Origin, Command)>`; `fn state(&self) -> MoveState { Going { total, done }, Done, Failed(String) }`; `pub fn busy(threads: &[ThreadView], project: Id) -> Busy { threads: usize, jobs: u32, stop: Vec<Command> }`; `pub fn can_move(kapelle: Option<&str>) -> bool`.

- [ ] **Step 1: Failing tests:** in `service_moving.rs`, over two paired services with a real connection: `a_projects_agent_moves_to_the_pc_and_back` (every thread and item keeps its id, title and colour carried, the project is gone from where it was); `a_move_cut_halfway_leaves_each_thread_on_one_side_and_is_finished_later`; `a_move_cut_before_the_removal_is_finished_later`; `a_files_on_pc_project_becomes_the_pcs`. Unit: `what_is_busy_is_counted_and_stopped`, `an_older_kapelle_cant_take_part`.
- [ ] **Steps 2 to 4** as above. **Step 5: Commit** "Moving a project's agent, with its threads, to the computer its folder is on".

### Task 4: "Where it runs…"

**Files:** Modify `zwin/{add_project,computers,sidebar,state,mod}.rs`.

**Interfaces:** `Page::WhereItRuns { project: Id }`; `Win::move_project_to(..)`; `Shown::moving: Signal<Option<MoveShown>>`. The page is Add project's, opened with the answers as they are.

- [ ] **Step 1: Failing tests** in `zwin/computers.rs`: `where_it_runs_opens_as_it_is`, `a_busy_project_waits_and_can_be_stopped`, `the_open_thread_goes_along`, `a_moved_project_is_listed_in_its_new_section`.
- [ ] **Steps 2 to 4**, then pictures with `SHOT_PC=paired tools/zax-shot.sh`: the page, busy, moving, moved. **Step 5: Commit** "Where it runs…".

### Task 5: The jobs a computer started here

**Files:** Modify `access/mod.rs` (`Hello.id: Option<Id>`), `access/client.rs`, `config.rs` (`Device.id`), `machine/{job,server}` (a job keeps who started it; `Request::JobsOf`, `Request::StopJobsOf`), `service/access.rs` (`PairedView.jobs_here: u32`, kept for a removed computer until they end), `protocol.rs` (`Command::StopJobsOf { key }`), `zwin/machines.rs`.

- [ ] **Step 1: Failing tests** in `service_access.rs`: `a_computers_jobs_here_are_counted_and_stopped`, `they_are_still_listed_after_it_is_removed`.
- [ ] **Steps 2 to 4. Step 5: Commit** "A computer's row says which jobs it started here".

### Task 6: The phone and the watch

On its own branch (`phone-several-computers`), `android/` alone, by the spec's "On the phone". Merged here after review.

### Task 7: kwire2, measured first

**Files:** Create `tools/work-corpus.py` or an ignored test that replays recorded tool traffic; `PERF_LEDGER.md`.

- [ ] **Step 1:** A corpus of the work connection's frames from real threads' tool calls (this computer's database, read only), as CBOR, both directions.
- [ ] **Step 2:** Measure: CBOR as it is (what goes today), CBOR in one deflate stream each way, the same messages as kwire values with raw bytes in one deflate stream, and time spent.
- [ ] **Step 3:** The spec has `work` compressed "from the first day": it isn't. Compress it (`Hello.codecs`: `deflate`), whatever kwire2 gives.
- [ ] **Step 4:** kwire2 only if it is under 85% of CBOR in deflate; else the numbers go in the ledger and `docs/kwire.md` says why there is none.

### Task 8: Docs, review and release

- [ ] README, `docs/remote-projects.md`, NOTES, the spec's status. A review of the whole branch by a fresh reviewer; its findings fixed.
- [ ] Merge to `main`, `Version: 0.11.0`, CHANGELOG, tag, `tools/sweep-target.py`. No push: the user's.
