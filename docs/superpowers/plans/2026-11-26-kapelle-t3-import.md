# T3 import Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An "Import from T3 Code" window that brings the chats the user ticks from T3's database into Kapelle as ordinary threads, once each, read-only on T3's side.

**Architecture:** A `t3` module in kapelle-core reads T3's SQLite file read-only (layout check, listing, one chat's raw rows) and maps a chat to a Kapelle `Thread` and `Item`s, copying attachments. The service runs listing and reading on blocking workers and writes each chat in one transaction; the app shows a page with the list and progress.

**Tech Stack:** Rust (kapelle-core, rusqlite, serde_json, tokio `spawn_blocking`), qtbridge, QML/Kirigami.

**Spec:** `docs/superpowers/specs/2026-11-26-kapelle-t3-import-design.md`

## Global Constraints

- Never run `cargo fmt` over the tree; match the surrounding style by hand (`CLAUDE.md`).
- Never write to T3's files: open `<T3 home>/userdata/statev2.sqlite` as `file:…?mode=ro` (URI), never `immutable`. Attachments are copied, never moved.
- Never touch the real `~/.t3` in tests: every test builds its own T3 home in a tempdir with `t3::fixture`.
- No real T3 data committed (titles, paths, text in fixtures are made up).
- A chat is written in one transaction or not at all.
- Tool `input`/`output` cut with the adapter's cutter to `agent::MAX_OUTPUT_BYTES` (256 KB), ending "… (truncated)".
- History preamble, exactly: "Kapelle, the app the user talks to you in, gives you this thread's history, which this session doesn't have: what the user and you said, and a line for each tool you used. Carry on from it."
- Copy, exactly: window title "Import from T3 Code"; Settings entry "Import from T3 Code…"; filter placeholder "Filter chats…"; "Select all", "Select none"; "imported"; "read only for now"; progress "Importing {done} of {total}…"; done "Imported {n} chats" (`1 chat`); Codex composer "Imported from T3 Code; Kapelle can't carry on Codex chats yet".
- Notices: rolled-back run "A turn was rolled back in T3 Code"; interrupt "Turn stopped"; compaction "Context compacted"; secret "Asked for a secret: {label}"; unknown type "Not imported: {type}".
- Test runs whose result matters: `find crates -name '*.rs' -exec touch {} +` first (shared target with other worktrees), and core integration tests with `-- --test-threads=1`.

## Review Focus

- A second import of a chat already imported (also when it is ticked again by a stale window): it is skipped, never duplicated (Task 4 test `importing_twice_brings_nothing_new`).
- A chat whose T3 folder no longer exists, scratch and not: it lands in the project of T3's project root / Scratch with no folder, nothing is created on disk for it (Task 4 test `a_chat_whose_folder_is_gone`).
- A T3 database whose layout differs (a missing column): `T3Unavailable` with a message, nothing listed, nothing imported (Task 2 test `an_unknown_layout_is_refused`).
- An attachment file missing on disk, and an image over `pasted::MAX_BYTES`: named "(missing)" / copied as a file, the chat still imports (Task 3 test `attachments_are_copied_or_named`).
- The first message to an imported Claude chat resumes T3's session with `--fork-session`, and the next process resumes Kapelle's own forked session without it (Task 1 test `an_imported_session_is_forked_once`).

---

### Task 1: Imported threads in the model, store and agent

**Files:**
- Modify: `crates/core/src/model.rs` (`Thread` gains two fields; new `Imported`)
- Modify: `crates/core/src/store.rs` (new `import_thread`)
- Modify: `crates/core/src/agent/mod.rs` (`SessionSpec.fork`), `crates/core/src/agent/claude/mod.rs` (`session_args`), `crates/core/src/agent/claude/wire.rs` (`cut` becomes `pub(crate)`)
- Modify: `crates/core/src/service/turns.rs` (`start_session` sets `fork`; `SessionStarted` clears `fork_session`)
- Modify: `crates/core/src/service/handover.rs` (`PREAMBLE`: the Global Constraints wording; update its tests' expectations)
- Modify: every `Thread { … }` literal (`grep -rn "Thread {" crates`) to add the new fields' defaults
- Test: `crates/core/src/store.rs` tests, `crates/core/src/agent/claude/mod.rs` tests, `crates/core/tests/service_lifetime.rs`

**Interfaces:**
- Produces:
  - `pub struct Imported { pub from: String, pub id: String }` (serde camelCase; `from` is `"t3"`).
  - `Thread.imported: Option<Imported>` (`#[serde(default)]`), `Thread.fork_session: bool` (`#[serde(default, skip_serializing_if = "std::ops::Not::not")]`): the next session resumes `session` with `--fork-session`.
  - `SessionSpec.fork: bool`.
  - `Store::import_thread(&self, thread: &Thread, items: &[Item]) -> StoreResult<()>`: the thread and its items, in order, in one transaction.
  - `pub(crate) fn cut(text: String, max: usize) -> String` in `agent::claude::wire`.

- [ ] **Step 1: Write the failing tests**
  - store `import_thread_is_all_or_nothing`: `import_thread(&thread, &[item_a, item_b])` → `items(thread.id)` equals both in order; then a second thread whose items list holds the same item id twice → `Err`, and neither that thread (`threads()`) nor any of its items exists.
  - store `an_older_thread_reads_without_import_fields`: a thread JSON body without `imported`/`forkSession` deserialises with `None`/`false`; a thread with `fork_session: false` serialises without `forkSession`.
  - claude `a_fork_resumes_under_a_new_id`: `session_args` with `resume: Some("abc")`, `fork: true` contains `--resume abc` and `--fork-session`; with `fork: false`, no `--fork-session`; with `resume: None`, `fork: true`, no `--fork-session` (and `--session-id`).
  - service_lifetime `an_imported_session_is_forked_once`: `Harness::new("turn")`, send "a", wait Active, `h.stop()`; in the store set the thread's `fork_session = true` (keep its session); `h.restart()`; send "b", wait Active → the second session argv has `--resume` and `--fork-session`; `h.thread(id).fork_session == false`; stop, restart, send "c" → the third argv has `--resume` and no `--fork-session`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib store:: agent::claude` and `cargo test -p kapelle-core --test service_lifetime -- --test-threads=1` — Expected: FAIL (fields/method missing).
- [ ] **Step 3: Implement.** `session_args` adds `--fork-session` after `--resume <id>` when `spec.fork`. `start_session` sets `fork: known.fork_session && known.session.is_some()`. On `SessionStarted`, set `known.fork_session = false` with the new session. `import_thread` uses a rusqlite transaction with the same row writes as `put_thread`/`append_item`. Replace `PREAMBLE`.
- [ ] **Step 4: Run** `cargo test -p kapelle-core -- --test-threads=1` and `cargo build -p kapelle` — Expected: PASS, builds.
- [ ] **Step 5: Commit** `Model: a thread remembers where it was imported from, and forks the session it came with`

### Task 2: Reading T3's database

**Files:**
- Create: `crates/core/src/t3/mod.rs` (types, `home`, `list`, `read_chat`), `crates/core/src/t3/fixture.rs` (`#[doc(hidden)] pub`: builds a T3 home for tests), `crates/core/src/t3/time.rs` (ISO time → `Ts`)
- Modify: `crates/core/src/lib.rs` (`pub mod t3;`)

**Interfaces:**
- Produces (all `pub` in `kapelle_core::t3`):
  - `pub fn default_home() -> PathBuf`: `$T3CODE_HOME` if set, else `~/.t3`; if `<that>/config.json` has a string `t3Home`, that.
  - `pub fn list(home: &Path) -> Result<Vec<ChatInfo>, String>`
  - `pub fn read_chat(home: &Path, id: &str) -> Result<Chat, String>`
  - `ChatInfo` (Serialize/Deserialize/Clone/Debug/PartialEq, camelCase): `id: String, title: String, project_title: String, folder: PathBuf, project_root: PathBuf, scratch: bool, provider: String, last_activity_at: Ts, items: u64, imported: bool` (`imported` is always `false` here; the service fills it).
  - `Chat`: `info: ChatInfo, title_renamed: bool, model: Option<String>, options: BTreeMap<String, String>, created_at: Ts, settled_at: Option<Ts>, unsettled_at: Option<Ts>, session: Option<String>, items: Vec<RawItem>, rolled_back: HashSet<String>` (run ids), `children: HashMap<String, Vec<RawItem>>` (by child thread id, for every `subagent` item's `childThreadId`, recursively).
  - `RawItem { ordinal: i64, kind: String, status: String, run_id: Option<String>, payload: serde_json::Value }`.
  - `pub fn parse_time(text: &str) -> Option<Ts>` (`2026-10-06T13:45:55.769Z` → ms; fractional part optional).
  - `fixture::T3Home::new(dir: &Path) -> T3Home` with `project(&self, id, title, root)`, `thread(&self, id, project_id, payload: Value)`, `provider_thread(&self, id, thread_id, native_id)`, `item(&self, thread_id, ordinal, run_id: Option<&str>, payload: Value)` (kind and status taken from the payload's `type`/`status`), `run(&self, run_id, thread_id, status)`, `attachment(&self, file_name, bytes)`, `count(&self, thread_id, n)`; it creates `userdata/statev2.sqlite` with the tables and columns `REQUIRED` lists (and only those).

Facts (found read-only in the real database; see the spec's "What was found"):
- Tables and columns read (`REQUIRED`, checked with `PRAGMA table_info` before anything else; a missing one → `Err("T3 Code's database isn't laid out as Kapelle knows it (no {table}.{column}); this T3 Code is newer than the import.")`): `projection_projects(project_id, title, workspace_root, deleted_at)`, `orchestration_v2_projection_threads(thread_id, project_id, title, default_provider, active_provider_thread_id, created_at, updated_at, deleted_at, payload_json)`, `orchestration_v2_projection_provider_threads(provider_thread_id, thread_id, payload_json)`, `orchestration_v2_projection_turn_items(thread_id, run_id, ordinal, type, status, payload_json)`, `orchestration_v2_projection_runs(run_id, thread_id, status)`, `orchestration_v2_projection_thread_item_counts(thread_id, item_count)`.
- No database file → `Err("No T3 Code database at {path}.")`.
- Listed: threads with `deleted_at IS NULL`, `payload_json.lineage.relationshipToParent` not `"subagent"`, item count > 0. `provider`: `"codex"` when `default_provider` starts with `codex`, else `"claude"`. `folder`: payload `worktreePath` if set, else the project's `workspace_root`; `scratch`: folder is under `<home>/scratch/`. `project_title` for scratch chats: `"No project"`. Sorted by `last_activity_at` (the thread's `updated_at`), newest first. Never read items to list.
- `session`: the active provider thread's (`active_provider_thread_id`) `payload_json.nativeThreadRef.nativeId`.
- Thread payload: `titleRenamed` (bool or null), `modelSelection.model`, `modelSelection` other string fields except `instanceId` → `options`, `settledOverride == "settled"` → `settledAt`, `unsettledAt`.
- `rolled_back`: run ids of the thread's runs with `status = 'rolled_back'`.

- [ ] **Step 1: Write the failing tests** (in `t3/mod.rs`, using `fixture`):
  - `chats_are_listed_newest_first`: two projects, three chats (one Codex, one scratch with `worktreePath` `<home>/scratch/2026-10-01-x-abcd1234`), one deleted, one subagent thread, one with count 0 → exactly the three, newest first, with `provider`, `scratch`, `folder`, `project_title` ("No project" for the scratch one), `items` as given.
  - `a_chat_is_read_with_its_subagents_work`: a chat with items ordinals 1..4, item 3 a `subagent` with `childThreadId: "sub-1"`, and `sub-1` items (one being a `subagent` with `childThreadId: "sub-2"`, which has one item), a provider thread with native id `"sess-1"`, a run `r2` rolled back → `items` in ordinal order, `children["sub-1"]` and `children["sub-2"]` present, `session == Some("sess-1")`, `rolled_back == {"r2"}`, `settled_at` parsed.
  - `an_unknown_layout_is_refused`: a fixture where `orchestration_v2_projection_turn_items` lacks `payload_json` (build it by hand in the test) → `list` is `Err` naming `orchestration_v2_projection_turn_items.payload_json`.
  - `no_database_is_said`: an empty dir → `Err` starting "No T3 Code database at".
  - `the_database_is_opened_read_only`: after `list` and `read_chat`, the database file's bytes and mtime are unchanged and no `-wal`/`-shm` file was created by Kapelle (the fixture doesn't use WAL).
  - `times_are_read`: `parse_time("2026-10-06T13:45:55.769Z") == Some(1_791_294_355_769)`, `parse_time("2026-10-06T13:45:55Z")` = that minus 769, `parse_time("nonsense") == None`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib t3::` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** as specified under Facts; payload fields are read leniently (missing → empty/`None`).
- [ ] **Step 4: Run** the same — Expected: PASS.
- [ ] **Step 5: Commit** `T3: T3 Code's chats read from its database, read-only`

### Task 3: A T3 chat as Kapelle items

**Files:**
- Create: `crates/core/src/t3/map.rs`, `crates/core/src/t3/attachments.rs`

**Interfaces:**
- Consumes: `Chat`, `RawItem` (Task 2); `wire::describe_tool`, `wire::cut`, `MAX_OUTPUT_BYTES`; `pasted::{attach, MAX_BYTES}`.
- Produces:
  - `pub fn items(chat: &Chat, thread: Id, attach: &mut dyn FnMut(&Value) -> Attached) -> Vec<Item>`: the thread's items in order; `attach` is called once per entry of a `user_message`'s `attachments`.
  - `pub enum Attached { Image(PathBuf), File { name: String, path: PathBuf }, Missing { name: String } }`
  - `pub fn copy_attachment(source_dir: &Path, pasted_dir: &Path, imported_dir: &Path, attachment: &Value) -> Attached` in `attachments.rs`.

Mapping (spec, "Items", in full; time = payload `startedAt`, else `updatedAt`, else the chat's `created_at`; every item a new `Id`):
- `user_message`: `UserMessage { text }`. Images → `pasted::attach(text, &image_paths, pasted_dir)`; then, if any files/missing, a last line after a blank line: `Attached: ` + entries joined `, `, each `[name](<path>)` or `name (missing)`.
- `assistant_message` → `AssistantMessage { streaming: false }`; `reasoning` → `Reasoning { streaming: false }`.
- `command_execution` → ToolCall Command, title = `input` (string), input = `input`, output = `output`.
- `file_change` → ToolCall FileChange, title = `fileName`, output = `diffStr`; `added`/`removed` = counted `+`/`-` lines (not `+++`/`---`) when `diffStr` starts with `---`/`diff`/`@@`, else `None`.
- `web_search` → ToolCall Web, title and input = `patterns` joined `"; "`.
- `dynamic_tool` → `describe_tool(toolName, &input)` for kind and title; input = pretty JSON of `input`; output = `output` if a string, else pretty JSON.
- `subagent` → ToolCall Subagent, title = payload `title`, input = `prompt`; then its child items (`children[childThreadId]`) mapped the same way with `parent = Some(<this call's id>)`, nested subagents' children parented to their own call.
- `user_input_request` → Question: `questions[]` → `Question { question, header, options[{label, description}], multi_select: multiSelect }`; answers from `questionAnswer.answers` (by question text → labels; read the real shape read-only if unsure); `state` Answered when status `completed`, else Cancelled.
- `approval_request` → Approval `{ tool: requestKind, summary: prompt, state }`: Allowed/Denied by the decision recorded in the payload (find its field in the real database, read-only), Cancelled when status is `cancelled` or no decision.
- `error` → `Error { message: failure.message }` (else `title`).
- `system_notice` → notice(`message`); `notification` → notice(`summary`); `compaction` → notice("Context compacted"); `handoff` → notice(`title`); `run_interrupt_result` → notice("Turn stopped"); `secret_request` → notice("Asked for a secret: {label}"), never a value; `todo_list` → notice(Markdown list `- [x] text` / `- [ ] text` by step status).
- `checkpoint`, `run_interrupt_request`, `link_request` → nothing. Any other type → notice("Not imported: {type}").
- Status: ToolCall `Done` when `completed`, else `Failed` (running/pending/failed/cancelled/interrupted).
- Runs: items whose `run_id` is in `rolled_back` are left out, one notice("A turn was rolled back in T3 Code") where the run's first item was. When `run_id` changes to a new non-null run whose first kept item isn't a `user_message`, a `TurnStart` goes before it.
- ToolCall `input` and `output` go through `cut(_, MAX_OUTPUT_BYTES)`.

`copy_attachment`: source = the file in `source_dir` whose name before its last `.` equals `attachment.id`; gone → `Missing`. `mimeType` in png/jpeg/gif/webp and size ≤ `pasted::MAX_BYTES` → copied to `pasted_dir/<new Id>.<ext>` (ext as `pasted` names them) → `Image`. Otherwise copied to `imported_dir/<new Id>/<name>` → `File`. A copy that fails → `Missing`.

- [ ] **Step 1: Write the failing tests** (in `map.rs`, building `Chat` values directly, `attach` a closure returning canned `Attached`s):
  - `every_type_maps`: one item of each type in the table → the expected `ItemBody` each (exact values from the bullets above; one assertion per type), with `checkpoint` absent and `"made_up_type"` → notice "Not imported: made_up_type".
  - `a_subagents_work_is_under_its_call`: subagent with two children, one a nested subagent with one child → children's `parent` is the call's id; the nested child's is the nested call's id; order: call, its children, then the next top-level item.
  - `rolled_back_runs_and_own_turns`: runs r1 (user message, assistant), r2 rolled back (2 items), r3 starting with an assistant message → items: user, assistant, notice "A turn was rolled back in T3 Code", TurnStart, assistant.
  - `outputs_are_cut`: a command with a 300 KB output → output ≤ `MAX_OUTPUT_BYTES + 20` and ends "… (truncated)".
  - `attachments_are_named`: a message "look" with one image and one missing file → text `"look\n\n![Pasted image](</p/x.png>)\n\nAttached: a.pdf (missing)"`.
  - In `attachments.rs`, `attachments_are_copied_or_named`: files `<id1>.png` (small), `<id2>-py.py`, `<id3>.png` of `MAX_BYTES + 1` bytes; ids 1–3 and a missing id4 → `Image` in pasted dir (bytes equal), `File` named `sim.py` under imported dir, `File` (too large for an image), `Missing`; the source files still exist.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib t3::` — Expected: FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** the same — Expected: PASS.
- [ ] **Step 5: Commit** `T3: a T3 chat mapped to Kapelle's items, attachments copied`

### Task 4: The import in the service

**Files:**
- Modify: `crates/core/src/protocol.rs` (commands, events, `ImportFailure`; round-trip tests)
- Modify: `crates/core/src/service/mod.rs` (`ServiceConfig.t3_home: PathBuf`, `Service.t3_home`, `Service.importing`, `Internal` variants, dispatch)
- Create: `crates/core/src/service/import.rs`
- Modify: `crates/app/src/main.rs` and `crates/core/tests/common/mod.rs` (pass `t3_home`: `t3::default_home()` / a tempdir the harness exposes as `h.t3_home()`), any other `ServiceConfig {` literal (`grep -rn "ServiceConfig {" crates`)
- Test: `crates/core/tests/service_import.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces:
  - `Command::ListT3Chats`, `Command::ImportT3Chats { chats: Vec<String> }`.
  - `Event::T3Chats { chats: Vec<t3::ChatInfo> }`, `Event::T3Unavailable { message: String }`, `Event::T3ImportProgress { done: usize, total: usize }`, `Event::T3ImportDone { imported: usize, failed: Vec<ImportFailure> }`; `pub struct ImportFailure { pub title: String, pub message: String }`.

Behaviour:
- `ListT3Chats`: `t3::list` on `spawn_blocking`, result back as `Internal::T3Listed`; each chat's `imported` set when a thread has `imported == Some(Imported { from: "t3", id })`. Err → `T3Unavailable`.
- `ImportT3Chats`: ignored while an import runs (Problem "An import is already running."). Chats already imported are dropped from the list first. Then one at a time: `spawn_blocking` does `read_chat` and the mapping with `copy_attachment` (sources `<home>/userdata/attachments`, pasted dir as pasted images use, `<data dir>/imported`) and sends back `Internal::T3Read { id, result: Result<(Chat, Vec<Item>), String> }` with items made for a thread id chosen before; the service thread then places and writes it, emits `T3ImportProgress { done, total }`, starts the next. At the end `T3ImportDone` and the sidebar.
- Placing: the folder (resolved with `fs::canonicalize` when it exists) → the project whose path (canonicalized) is it. Scratch chats → the Scratch project with `thread.folder = Some(folder)`. Folder gone → the project of `project_root` with no folder (Scratch, no folder, for a scratch chat). No such project → a new one as `add_project` makes it (title = `project_title`, next colour, this machine), added only if its folder exists; if even `project_root` is gone → failure "Its folder {path} no longer exists.".
- The thread: spec table "The thread": `title_source` Manual/Generated, `provider`, `session`, model `ModelChoice { provider, model: chat.model or the config default's model, options }`, `FullAccess`, `created_at`, `last_activity_at`, `settled_at`, `unsettled_at`, `imported: Some(Imported { from: "t3", id })`, `fork_session: session.is_some()`. Written with `store.import_thread`; a store error → failure with its message, nothing kept (and no project made for it).

- [ ] **Step 1: Write the failing tests** (`service_import.rs`, the T3 home built with `t3::fixture` in `h.t3_home()`; the harness's project dir is the T3 project root of chat A):
  - `chats_are_listed_and_marked_once_imported`: `ListT3Chats` → `T3Chats` with chats A, B, `imported` false; import A → `T3ImportProgress {1,1}`, `T3ImportDone { imported: 1, failed: [] }`, a sidebar with a thread titled as A in the harness project, `imported` set, `fork_session` true when A has a session; list again → A `imported` true.
  - `importing_twice_brings_nothing_new`: import A twice (second after Done) → one thread; second Done has `imported: 0`.
  - `a_chat_whose_folder_is_gone`: chat C ran in `<project>/worktree-gone` (missing) → in the harness project, `folder == None`; a scratch chat D whose folder is gone → Scratch, `folder == None`; a scratch chat E whose folder exists → Scratch with that folder.
  - `a_new_project_is_made_for_a_folder_kapelle_lacks`: chat F in another existing tempdir → a new project with T3's title and that path.
  - `an_unknown_layout_or_no_database_is_said`: empty T3 home → `T3Unavailable` starting "No T3 Code database".
  - `an_imported_chat_carries_on`: import A (with session "sess-1"), send "more" to it → the fake's argv has `--resume sess-1 --fork-session`; the thread's items are A's, then the user message and the reply.
  - `images_come_with_the_message`: chat G's message with an image attachment → its UserMessage text links a file in `h.pasted_dir()` with the same bytes.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_import -- --test-threads=1` — Expected: FAIL.
- [ ] **Step 3: Implement** as specified; protocol round-trip tests get the new commands and events.
- [ ] **Step 4: Run** `cargo test -p kapelle-core -- --test-threads=1` and `cargo build -p kapelle` — Expected: PASS, builds.
- [ ] **Step 5: Commit** `Service: T3 Code's chats listed and imported, each in one transaction`

### Task 5: The window

**Files:**
- Modify: `crates/app/src/ui.rs` (session properties, slots, event handling; tests)
- Create: `crates/app/src/qml/ImportPage.qml`
- Modify: `crates/app/src/qml/SettingsPage.qml`, `crates/app/src/qml/Sidebar.qml` ("No projects yet" gets a button), `crates/app/src/qml/Main.qml` (opening the page), `crates/app/src/qml/Composer.qml` (Codex read-only)

**Interfaces:**
- Consumes: Task 4's commands and events.
- Produces: QML slots `Backend.listT3Chats()`, `Backend.importT3Chats(ids: string[])` (or a JSON string if qtbridge takes no lists; follow how `send`'s images are passed); session properties `t3Chats: var` (the `ChatInfo` list as JS objects, like `providers`), `t3Problem: string`, `t3Importing: bool`, `t3Progress: string`, `t3Done: string`; `threadReadOnly: bool` (the open thread's provider isn't among the providers the service lists).

- [ ] **Step 1: Write the failing test** in `ui.rs` tests (follow an existing test feeding service events): a `T3Chats` event → `t3Chats` holds them; `T3ImportProgress {2, 5}` → `t3Importing` true, `t3Progress == "Importing 2 of 5…"`; `T3ImportDone { imported: 1, failed: [] }` → `t3Importing` false, `t3Done == "Imported 1 chat"`; with a failure → `t3Done` also lists "{title}: {message}"; `T3Unavailable` → `t3Problem`; a sidebar with a thread whose provider is `codex` opened, providers only `claude` → `threadReadOnly` true.
- [ ] **Step 2: Run** `cargo test -p kapelle --lib t3` — Expected: FAIL.
- [ ] **Step 3: Implement** the properties and slots.
- [ ] **Step 4: QML.** `ImportPage.qml` (a `Kirigami.ScrollablePage` pushed on `pageStack.layers`, as Settings is): asks `Backend.listT3Chats()` on open; `Kirigami.PlaceholderMessage` with `t3Problem` when set; a "Filter chats…" `Kirigami.SearchField`, "Select all" / "Select none"; a ListView of rows grouped by `projectTitle` (a section header with a tri-state `CheckBox` ticking that group's importable chats), each chat row a `CheckBox` with title, "Claude"/"Codex" (+ " · read only for now"), date, item count; imported rows disabled, unticked, marked "imported"; nothing ticked on open; footer "{n} chats" ticked and an "Import" button (disabled with none ticked or while importing); while importing, `t3Progress`; when done, `t3Done` in a `Kirigami.InlineMessage` with an OK that pops the page. Settings gets a `FormCard` button "Import from T3 Code…"; the sidebar's "No projects yet" placeholder gets a helpfulAction with the same text. Composer: when `threadReadOnly`, the text area and Send are replaced by a label "Imported from T3 Code; Kapelle can't carry on Codex chats yet". Every non-literal label gets `textFormat:` (`tools/check-qml-text.py`).
- [ ] **Step 5: Verify** `cargo test -p kapelle`, `tools/qml-smoke.sh` (exit 0, no warnings), `python3 tools/check-qml-text.py`; then a screenshot with a test T3 home: run the app with `T3CODE_HOME` pointing at a fixture home (write a small helper test or `cargo run --example` only if one exists; otherwise build the home with a Python script into `/tmp/t3-shot`), open the page, `tools/shot.sh /tmp/import.png`, look at it. Never point it at the real `~/.t3` in a test profile that writes.
- [ ] **Step 6: Commit** `Window: Import from T3 Code, from Settings and an empty sidebar`

### Task 6: Telling the user

**Files:**
- Modify: `README.md` ("What works": one bullet on importing from T3 Code)

- [ ] **Step 1: Write the bullet.**
- [ ] **Step 2: Commit** `Docs: importing from T3 Code`
