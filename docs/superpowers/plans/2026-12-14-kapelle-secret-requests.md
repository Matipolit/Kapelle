# Secret Requests Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A `request_secret` tool on Kapelle's `kapelle` MCP server: the agent asks, the user types the value into a card above the composer, the value goes into a private file (on the PC for PC projects) and the agent gets only its path.

**Architecture:** `request_secret` is served like the task tools (`mcp.rs` routes it as `Internal::TaskTool` to `service/tasks.rs`), whose reply is held until the user answers, the call goes away, or 30 minutes pass. Pending asks live in the service's memory by thread and reach the window as `Event::Secrets` for the open thread; the window sends `Command::GiveSecret` / `RefuseSecret`. A new `secrets` module writes and deletes the files; for a PC project the link carries a new request that the PC's service answers with the PC's path. The value is a `Secret` newtype whose `Debug` never shows it.

**Tech Stack:** Rust (kapelle-core service, MCP server, remote wire with minicbor), QML (Kirigami) for the card.

**Spec:** `docs/superpowers/specs/2026-12-14-kapelle-secret-requests-design.md`

## Global Constraints

- Read `CLAUDE.md`: never `cargo fmt`; match the hand formatting; one integration-test binary per crate (`crates/core/tests/main.rs` / `crates/app/tests/main.rs` list the modules, alphabetically); the app crate has no lib target (`cargo test -p kapelle --bin kapelle <name>`).
- Work in a git worktree whose `target` is a symlink to the main checkout's `target/`; never `cargo clean`; touch changed sources (and `crates/app/src/qml`) before trusting a run.
- The value never reaches the database, a log line, the chat, an `Event`, the history handed to a new session, or a `Debug` output. Only the window → `Command` → service → file (or → link → PC service → file) path carries it.
- Files: `$XDG_RUNTIME_DIR/kapelle/secrets/` (create 0700), each file 0600, a random name (not the label). If `XDG_RUNTIME_DIR` is unset, refuse the request with a clear message rather than write to disk.
- Tool input: `label` (string, required), `reason` (string, required), `placeholder` (string, optional).
- Results to the agent: Given → the path, how to use it without printing it (`sshpass -f <path>`, `SSH_ASKPASS` with a script that `cat`s it, `sudo -S < <path>`, read it in a script), and not to print or copy the value; Refused → `The user refused to give <label>.`; timeout → `No answer yet; ask again when you need it.`
- Wait at most 30 minutes (a `Timings` value, so tests shorten it).
- The waiting notification's body for a secret: `Asks for a secret: <label>`.
- No new `ItemBody` kind, no `ToolKind` variant, no `SCHEMA_VERSION` change.

## Review Focus

1. **The value leaks somewhere.** After a give, the value appears nowhere but the file: not in the SQLite database, not in a log at `RUST_LOG=debug`, not in an `Event`. (Task 1 test on `Debug`/events; Task 3 live check greps the database and the log.)
2. **The turn is stopped or the thread deleted while a card is up.** The card goes, the held reply is answered or dropped, the call isn't left hanging, and nothing is written. (Task 1 test.)
3. **Two requests at once** (one thread asking twice, or two threads): two cards, each answered on its own; giving one doesn't answer the other. (Task 1 and Task 3 tests.)
4. **Quitting with a card up** doesn't hang the quit, and every secrets file Kapelle wrote is deleted. (Task 1 test.)
5. **A half-typed secret** is not kept anywhere when the user switches thread or the card goes (no draft, no undo history kept across cards). (Task 3 test.)

---

### Task 1: The tool, the service and local files

**Files:**
- Create: `crates/core/src/secrets.rs` (the `Secret` newtype; writing and deleting files)
- Modify: `crates/core/src/lib.rs` (the module)
- Modify: `crates/core/src/tools/task_schemas.json` or a new `secret_schema.json` beside it, and `crates/core/src/mcp.rs` (offer `request_secret` to every thread — tasks and PC projects included — and route it like the task tools)
- Modify: `crates/core/src/agent/mod.rs` (`TASKS_PROMPT`: one sentence on `request_secret`; update the tests listing the tools at ~296/306 and `mcp.rs`'s `names(...)` test)
- Modify: `crates/core/src/service/tasks.rs` (the `request_secret` arm), `crates/core/src/service/turns.rs` (`Live::needs_user` counts pending asks), `crates/core/src/service/mod.rs` (the commands; the waiting body; `Timings`), `crates/core/src/service/lifetime.rs` (delete files on settle, delete, quit), `crates/core/src/protocol.rs`
- Test: `crates/core/tests/service_secrets.rs` (new; in `main.rs`)

**Interfaces:**
- Produces:
  - `secrets::Secret(String)` — `Clone`, `PartialEq`, serde transparent; `impl Debug` prints `Secret(..)`; `fn expose(&self) -> &str`.
  - `secrets::write(dir: &Path, value: &Secret) -> io::Result<PathBuf>` (makes `dir` 0700 if missing; file 0600, random name); `secrets::remove(paths: &[PathBuf])`; `secrets::runtime_dir() -> Option<PathBuf>` (`$XDG_RUNTIME_DIR/kapelle/secrets`).
  - `protocol::SecretAsk { id: Id, label: String, reason: String, placeholder: Option<String> }` (serde camelCase).
  - `Event::Secrets { thread: Id, asks: Vec<SecretAsk> }` — sent when a thread's asks change, and after `ThreadOpened` for the opened thread.
  - `Command::GiveSecret { thread: Id, ask: Id, value: Secret }`, `Command::RefuseSecret { thread: Id, ask: Id }`.
  - `Timings::secret_wait: Duration` (30 minutes by default).

- [ ] **Step 1: Unit tests in `secrets.rs`**: `a_secrets_debug_never_shows_it` (`format!("{:?}", Secret("hunter2".into()))` doesn't contain `hunter2`; nor does `Debug` of `Command::GiveSecret`); `a_written_secret_is_private` (dir mode 0700, file mode 0600, content exact, name doesn't contain the label); `remove_takes_the_files_away`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib secrets` — fails.
- [ ] **Step 3: Implement `secrets.rs`.** Random name from a new `Id` or 16 random bytes in hex.
- [ ] **Step 4: Integration tests** in `service_secrets.rs`, calling the tool the way `service_tasks.rs` calls task tools (through the `kapelle` server with the thread's token):
  - `a_request_waits_and_shows_a_card`: the call doesn't answer; `Event::Secrets` lists one ask with the label, reason and placeholder; the thread's view has `needs_user`; its `Event::Notify` body is `Asks for a secret: <label>`.
  - `a_given_secret_answers_the_path_and_never_the_value`: `GiveSecret` → the reply holds a path under the runtime dir whose file holds the value; no emitted `Event` (serialize each to JSON) contains the value; the asks list is empty again; `needs_user` false.
  - `a_refusal_says_so`: reply `The user refused to give <label>.`, no file.
  - `two_asks_are_answered_each_on_its_own` (Review Focus 3).
  - `no_answer_in_time_withdraws_the_ask` (short `secret_wait`): reply `No answer yet; ask again when you need it.`, card gone.
  - `a_stopped_turn_or_a_deleted_thread_takes_the_card_away` (Review Focus 2): the held reply ends (answered as withdrawn or dropped with the cancelled call), asks empty, no file.
  - `settling_deleting_and_quitting_remove_the_files` (Review Focus 4): files written for a thread are gone after settle; after delete; after `Shutdown`, which doesn't wait on a held reply.
  - `without_a_runtime_dir_the_request_is_refused`: `XDG_RUNTIME_DIR` unset for the service under test (pass the directory in through the service's paths/config rather than reading the environment in the service, so the test needn't touch the process environment) → an error result naming the cause, no card.
- [ ] **Step 5: Run** them — fail.
- [ ] **Step 6: Implement.** Pending asks: a map by thread of `(SecretAsk, held reply sender, deadline)` in the service; `Live::needs_user` true while one is pending for the thread (keep `Live::pending_request` for items; the waiting body checks the thread's oldest pending ask first). The cancelled-call path: `mcp.rs` already gives each call a `gone` receiver — a call that goes away removes its ask. The files a thread got are remembered by thread for deletion. The runtime dir comes from `Paths`/config (set from `XDG_RUNTIME_DIR` at start).
- [ ] **Step 7: Run** `cargo test -p kapelle-core` and `cargo build -p kapelle` (add `Event::Secrets { .. } => {}` to `ui.rs`'s match for now) — pass.
- [ ] **Step 8: Commit** `Secrets: an agent can ask the user for a secret, given it as a file`.

---

### Task 2: Secrets for projects on another machine

**Files:**
- Modify: `crates/core/src/remote/wire.rs` (a request and its reply, next free numbers), `crates/core/src/remote/server/mod.rs` (write and drop on the PC), `crates/core/src/service/tasks.rs` / `remote_sessions.rs` (route a PC project's give through the link)
- Test: `crates/core/tests/remote_service.rs` (the PC side), `crates/core/tests/service_secrets.rs` or `service_remote_turns.rs` (the laptop side, with `remote_common`)

**Interfaces:**
- Consumes: `secrets::{Secret, write, remove, runtime_dir}`, the pending-ask machinery (Task 1).
- Produces: `Request::PutSecret { thread: Id, value: Secret }` → `Reply::SecretPath(String)`; `Request::DropSecrets { thread: Id }` → `Reply::Done` (or the existing empty reply). `Secret` gets minicbor `Encode`/`Decode` (as bytes or string), and its `Debug` stays redacted inside `Request`'s derived `Debug`.

- [ ] **Step 1: Tests:** PC side — `a_put_secret_is_written_in_the_pcs_runtime_dir` (path under the service's runtime dir, mode 0600, content exact) and `drop_secrets_removes_a_threads_files`; `the_service_removes_its_secrets_when_it_exits` if the server has an exit hook to test. Laptop side — `a_pc_projects_secret_is_written_on_the_pc` (the reply path is the PC's, nothing written locally); `a_pc_too_old_to_take_a_secret_is_named` (the link never answers the request: after the ask deadline the agent gets `The Kapelle on <machine> is too old to take a secret; update it.` — use the harness's way of a PC that ignores a request, or a shortened deadline); settling/deleting a PC project's thread sends `DropSecrets`.
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.** The PC's runtime dir: the PC service's own `XDG_RUNTIME_DIR` (it runs as a systemd user unit, which has it). A dropped link while the give is in flight answers the agent with the link's failure text, never retries with the value later.
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — pass.
- [ ] **Step 5: Commit** `Secrets: on another machine, written there`.

---

### Task 3: The card, docs and a live check

**Files:**
- Modify: `crates/app/src/ui.rs` (`Event::Secrets` for the open thread → a `secrets` property on `Session`; qslots `give_secret(ask: String, value: String)` and `refuse_secret(ask: String)` on `Backend`)
- Create: `crates/app/src/qml/SecretCards.qml`; Modify: `crates/app/src/qml/ChatView.qml` (above the composer, near `SubagentBar`)
- Test: `ui.rs` tests; `crates/app/tests/qml/tst_secret_cards.qml` (stand-in Backend in `tests/qml/imports/kapelle/`)
- Modify: `README.md` (what it does; where the files go), `NOTES.md` (dated section: the live check), `CHANGELOG.md` is the controller's

- [ ] **Step 1: Tests.** `ui.rs`: `secrets_shown_are_the_open_threads` (an `Event::Secrets` for another thread doesn't change the property; opening that thread shows its asks after its `Secrets` event); `giving_sends_the_value_once` (the slot sends `Command::GiveSecret` with the value and keeps no copy in `Ui`). QML: a card per ask with label, reason, placeholder; the field's `echoMode` is `TextInput.Password`; Give is disabled while empty; Give calls `Backend.giveSecret(id, text)` and clears the field; Refuse calls `Backend.refuseSecret(id)`; Enter in the field gives; when the asks list changes (thread switch or answered) a field's typed text is cleared and not restored (Review Focus 5).
- [ ] **Step 2: Run** — fail.
- [ ] **Step 3: Implement.** The card reads like `QuestionRow`'s card (same spacing and colours); the field has no undo history kept across cards and isn't a `NameField` with drafts.
- [ ] **Step 4: Live check** (billed, small): a throwaway `--data <name>` Kapelle (not handed to the user's running one), one Claude thread on Haiku in a scratch folder, asked to request a secret named "test secret" and then run `wc -c` on the file it gets. Give `kapelle-live-check-value`. Check: the card showed; the reply's path is under `$XDG_RUNTIME_DIR/kapelle/secrets/`; `wc -c` matched; then `grep -c kapelle-live-check-value` on the throwaway data folder's `kapelle.sqlite*` files and on the run's log (`RUST_LOG=debug`) is 0 (Review Focus 1); after settling the thread the file is gone. Remove the throwaway data folder afterwards. Record it in `NOTES.md`.
- [ ] **Step 5: Run** `cargo test -p kapelle-core`, `cargo test -p kapelle`, `tools/qml-tests.sh` (desktop and `QT_QPA_PLATFORM=offscreen`), `tools/qml-smoke.sh` — pass (the desktop-only `tst_usage_meter` `test_folded_it_is_one_line_with_its_fullest_limit` failure, if it shows, is known).
- [ ] **Step 6: Commit** `Secrets: a card above the composer to give or refuse one`.
