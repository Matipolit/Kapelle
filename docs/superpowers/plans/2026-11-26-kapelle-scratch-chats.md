# Scratch chats Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Chats that belong to no project, each run in its own fresh folder, listed under a "Scratch" group in the sidebar.

**Architecture:** A thread may name its own working folder (`Thread.folder`), which wins over its project's wherever a thread's folder is used. A Kapelle-kept project flagged `scratch` holds these chats; its id is fixed per database (kept in `meta`, like the machine id) so the window can open an unsent scratch chat before the project exists, and the service makes the project and the chat's folder when the first message is sent.

**Tech Stack:** Rust (kapelle-core: serde, rusqlite, tokio, libc), Qt Quick/Kirigami through qtbridge (kapelle app).

**Spec:** `docs/superpowers/specs/2026-11-26-kapelle-scratch-chats-design.md`

## Global Constraints

- No schema change: new fields live in the JSON bodies with `#[serde(default)]`; `SCHEMA_VERSION` stays 1.
- New protocol fields are `#[serde(default)]` `Option`s, so an older peer's messages still decode (stage 6 rule; see commit df18495 for the pattern).
- Nothing in `crates/core` depends on Qt.
- Never delete a scratch folder that may hold anything; the only removal allowed is `std::fs::remove_dir` (empty folders only) of a folder this same send just made, when that send is refused.
- The Scratch project: title `"Scratch"`, path `Paths::scratch_dir()` = `data_dir/scratch`, `machine` = this store's machine, `scratch: true`.
- Folder name: `<YYYY-MM-DD local date>-<at most 5 words of the first message>-<8 lowercase hex>`; words lower-cased, every run of non-alphanumeric chars (`char::is_alphanumeric`) is one `-`, no leading/trailing `-`; no words → `chat`.
- Commit subjects follow the repo: `Scratch: …` for core, `App: …` for the window, `Docs: …`. End each with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Rust worktrees share the main checkout's `target/` (see `~/.claude/CLAUDE.md`); never `cargo clean`.

## Review Focus

- A first message whose words are all punctuation or emoji (`"???"`) → folder `<date>-chat-<hex>`, the send goes through. *(Task 2 test `a_message_with_no_words`.)*
- The folder name already exists (same day, same words, same hex) → another hex is drawn, never a shared folder. *(Task 2 test `an_existing_folder_draws_another_id`.)*
- The first send to a scratch chat is refused (agent can't start) → no thread, no Scratch project made by it, its empty folder removed. *(Task 4 test `a_refused_first_scratch_message_leaves_nothing`.)*
- A scratch chat's agent is closed for idleness and resumed → it runs in the same folder, not a new one. *(Task 4 test `a_scratch_chat_keeps_its_folder`.)*
- A file an agent names in a scratch chat (`notes.md`) → read from that chat's folder, not the scratch root. *(Task 4 test `a_file_in_a_thread_with_its_own_folder`.)*

---

### Task 1: The model and the store learn scratch

**Files:**
- Modify: `crates/core/src/model.rs` (`Project` ~line 70, `Thread` ~line 120, tests at the bottom)
- Modify: `crates/core/src/store.rs` (`Store::open` ~line 90, `Store` struct, tests)

**Interfaces:**
- Produces: `Project.scratch: bool` (`#[serde(default)]`), `Thread.folder: Option<PathBuf>` (`#[serde(default)]`), `Store::scratch(&self) -> Id` (made on first open, stored in `meta` under key `scratch`, the same ever after).

- [ ] **Step 1: Write the failing tests**

In `model.rs` tests:
```rust
#[test]
fn bodies_from_before_scratch_still_read() {
    // A project and a thread as Kapelle wrote them before this change.
    let project: Project = serde_json::from_value(json!({"id": Id::new(), "machine": Id::new(), "title": "p",
        "path": "/p", "createdAt": 1, "lastUsedAt": 1})).unwrap();
    assert!(!project.scratch);
    let thread: Thread = serde_json::from_value(serde_json::to_value(thread_at(1)).unwrap()
        .as_object().unwrap().clone().into_iter().filter(|(k, _)| k != "folder").collect()).unwrap();
    assert_eq!(thread.folder, None);
}
```
In `store.rs` tests:
```rust
#[test]
fn the_scratch_project_id_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("k.sqlite");
    let first = Store::open(&path).unwrap().scratch();
    assert_eq!(Store::open(&path).unwrap().scratch(), first);
    assert_ne!(first, Store::open(&path).unwrap().machine());
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib bodies_from_before_scratch_still_read the_scratch_project_id_is_kept`
Expected: compile errors (no field `scratch`, `folder`, no method `scratch`).

- [ ] **Step 3: Add the fields and `Store::scratch`**

Fields as in Interfaces, doc-commented ("Kept by Kapelle for chats with no project; can't be renamed or removed." / "Where its agent works, instead of its project's folder."). Fix every `Project { … }` / `Thread { … }` literal the compiler names (`service/mod.rs`, `service/turns.rs`, `demo.rs`, test helpers) with `scratch: false` / `folder: None`. `Store::open` reads or makes the `scratch` meta key the way it does `machine`; factor the two into one `fn meta_id(db, key) -> StoreResult<Id>`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -m "Scratch: a thread's own folder, a project kept for chats with none"`

---

### Task 2: Naming and making a scratch chat's folder

**Files:**
- Create: `crates/core/src/scratch.rs` (with its unit tests)
- Modify: `crates/core/src/lib.rs` (`pub mod scratch;`)
- Modify: `crates/core/src/config.rs` (`Paths::scratch_dir`)

**Interfaces:**
- Produces:
  - `Paths::scratch_dir(&self) -> PathBuf` = `self.data_dir.join("scratch")`.
  - `scratch::folder_name(date: &str, text: &str, short: &str) -> String` — pure; `date` already `YYYY-MM-DD`.
  - `scratch::local_date(at: Ts) -> String` — `YYYY-MM-DD` in the local time zone (`libc::localtime_r` on `at / 1000`).
  - `scratch::make_folder(root: &Path, at: Ts, text: &str, thread: Id) -> std::io::Result<PathBuf>` — `create_dir_all(root)`, then `create_dir` (not `_all`) of `root/folder_name(local_date(at), text, <first 8 hex of thread>)`; on `AlreadyExists`, again with the first 8 hex of a fresh `Id::new()` (up to 8 tries, then the error).

- [ ] **Step 1: Write the failing tests** (in `scratch.rs`)

```rust
#[test]
fn a_folder_is_named_like_t3s() {
    assert_eq!(folder_name("2026-11-26", "Please check if my LG TV is on, thanks!", "3afed489"),
        "2026-11-26-please-check-if-my-lg-3afed489");
}
#[test]
fn letters_beyond_ascii_stay() {
    assert_eq!(folder_name("2026-11-26", "Dlaczego Teams się zawiesza?", "00dcbdc1"),
        "2026-11-26-dlaczego-teams-się-zawiesza-00dcbdc1");
}
#[test]
fn a_message_with_no_words() {
    assert_eq!(folder_name("2026-11-26", "??? !!", "0c644f65"), "2026-11-26-chat-0c644f65");
}
#[test]
fn the_date_is_local() {
    // 2026-11-26 00:30 in Warsaw is 2026-11-25 23:30 UTC.
    std::env::set_var("TZ", "Europe/Warsaw"); unsafe { libc::tzset() };
    assert_eq!(local_date(1_795_649_400_000), "2026-11-26");
}
#[test]
fn an_existing_folder_draws_another_id() {
    let root = tempfile::tempdir().unwrap();
    let thread = Id::new();
    let first = make_folder(root.path(), 0, "hello", thread).unwrap();
    let second = make_folder(root.path(), 0, "hello", thread).unwrap();
    assert_ne!(first, second);
    assert!(first.is_dir() && second.is_dir());
    assert!(first.file_name().unwrap().to_str().unwrap().ends_with(&thread.to_string()[..8]));
}
```
(`1_795_649_400_000` is 2026-11-25 23:30 UTC. Setting `TZ` affects the whole test process: restore it at the end of the test, or run this one in its own `#[test]` with `std::env::remove_var` afterwards.)

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib scratch::`
Expected: compile error, module missing.

- [ ] **Step 3: Implement `scratch.rs` and `Paths::scratch_dir`** as in Interfaces.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core --lib scratch::`
Expected: 5 passed.

- [ ] **Step 5: Commit**

`git commit -m "Scratch: naming and making a chat's own folder"`

---

### Task 3: Everything a thread does happens in its own folder

**Files:**
- Modify: `crates/core/src/protocol.rs` (`Command::ReadFile`, `Command::ReadImage`, `Event::ImageRead`, `Event::Sidebar`; round-trip tests)
- Modify: `crates/core/src/service/mod.rs` (`read_file` ~430, `read_image` ~453, `list_commands` ~467, `emit_sidebar` ~555, command dispatch ~263)
- Modify: `crates/core/src/service/turns.rs` (`send`'s folder check ~145, `start_session` ~261)
- Test: `crates/core/tests/service_files.rs`, `crates/core/tests/service_scratch.rs` (new)

**Interfaces:**
- Consumes: `Thread.folder`, `Project.scratch`, `Store::scratch()`, `Paths::scratch_dir()` (Tasks 1–2).
- Produces:
  - `Command::ReadFile { request: Id, project: Id, #[serde(default)] thread: Option<Id>, target: String }`
  - `Command::ReadImage { project: Id, #[serde(default)] thread: Option<Id>, target: String }`
  - `Event::ImageRead { project: Id, #[serde(default)] thread: Option<Id>, target: String, body: ImageBody }` (echoes the command's `thread`)
  - `Event::Sidebar { projects, threads, #[serde(default)] scratch: Option<Id> }` — always `Some(store.scratch())` from the service; `Option` only so older peers decode.
  - `Service::folder(&self, project: Id, thread: Option<Id>) -> Option<PathBuf>`: the thread's `folder` if the thread is known and has one; else the project's path; else, if `project == store.scratch()`, `paths.scratch_dir()`; else `None`.

- [ ] **Step 1: Write the failing tests**

In a new `service_scratch.rs`:
```rust
#[test]
fn commands_for_an_unsent_scratch_chat_are_listed_in_the_scratch_root() {
    let h = Harness::new("turn");
    h.send(Command::ListCommands { project: h.scratch() });
    h.wait(|e| matches!(e, Event::Commands { project, .. } if *project == h.scratch()));
    assert!(read_log(&h.log()).iter().any(|entry| entry["cwd"] == h.scratch_root().to_str().unwrap()));
}
```
(Reading a file from a thread's own folder needs a scratch chat, so its test is in Task 4.)
Add to `common/mod.rs`: `Harness::scratch() -> Id` (from the first `Event::Sidebar`'s `scratch`, captured in `with_program`), `Harness::scratch_root() -> PathBuf` (`dir/data/scratch`), `Harness::thread(id) -> Thread` (from `sidebar()`) (the existing free `send(thread, project, text)` builds the `Command::Send`). Existing `ReadFile` / `ReadImage` literals in tests get `thread: None`. In `protocol.rs` tests, add the new fields to the round-trip values and one test that `{"kind":"readFile","request":…,"project":…,"target":"a"}` (no `thread`) decodes.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --test service_scratch --test service_files`
Expected: compile errors (no field `thread`, `scratch`), then the scratch-root test FAILs (no event for an unknown project).

- [ ] **Step 3: Implement `Service::folder` and use it**

`read_file`, `read_image`, `list_commands` (and its `Event::Commands`) and `start_session` resolve their folder with `self.folder(project, thread)`; `start_session` passes `Some(thread)`. `list_commands` keeps its cache keyed by project. `send`'s "folder is missing" check uses the thread's folder when the thread has one (message: `"The chat's folder is missing: {path}"`). `emit_sidebar` sends `scratch: Some(self.store.scratch())`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -m "Scratch: a thread's own folder wins for its agent, files, images and commands"`

---

### Task 4: Sending to a scratch chat

**Files:**
- Modify: `crates/core/src/service/turns.rs` (`send`)
- Modify: `crates/core/src/service/mod.rs` (`RenameProject`, `SetProjectColor`, `RemoveProject` handlers)
- Test: `crates/core/tests/service_scratch.rs`

**Interfaces:**
- Consumes: `scratch::make_folder`, `Service::folder`, `Store::scratch`, `Paths::scratch_dir` (Tasks 2–3).
- Produces: the behaviour below; no new API.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn the_first_scratch_message_makes_the_project_and_a_folder() {
    let h = Harness::new("turn");
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "Check the LG TV"));
    h.wait_thread(thread, |view| view.thread.session.is_some() && !view.turn_running);
    let (projects, _) = h.sidebar();
    let scratch = projects.iter().find(|p| p.id == h.scratch()).unwrap();
    assert_eq!((scratch.title.as_str(), scratch.scratch, &scratch.path), ("Scratch", true, &h.scratch_root()));
    let folder = h.thread(thread).folder.unwrap();
    assert_eq!(folder.parent().unwrap(), h.scratch_root());
    assert!(folder.file_name().unwrap().to_str().unwrap().contains("-check-the-lg-tv-"));
    assert_eq!(session_cwds(&h.log()), vec![folder.display().to_string()]);
}
#[test]
fn a_file_in_a_thread_with_its_own_folder() {
    let h = Harness::new("turn");
    let (scratch, thread) = (h.scratch(), Id::new());
    h.send(send(thread, scratch, "make notes"));
    h.wait_thread(thread, |view| view.thread.session.is_some() && !view.turn_running);
    let folder = h.thread(thread).folder.unwrap();
    std::fs::write(folder.join("notes.md"), "# N\n").unwrap();
    let request = Id::new();
    h.send(Command::ReadFile { request, project: scratch, thread: Some(thread), target: "notes.md".into() });
    let Event::FileOpened { path, .. } = h.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request)) else { unreachable!() };
    assert_eq!(path, folder.join("notes.md"));
}
#[test]
fn two_scratch_chats_get_two_folders() { /* two threads, same text: folders differ, one Scratch project */ }
#[test]
fn a_scratch_chat_keeps_its_folder() {
    // Send, wait for the idle close (harness idle_close is 300 ms), send again:
    // the second session runs with --resume in the same folder.
}
#[test]
fn a_refused_first_scratch_message_leaves_nothing() {
    // Harness::with_program("turn", "/nonexistent/claude".into()): the send fails,
    // Event::SendFailed comes back; no thread, no Scratch project, scratch root has no entries.
}
#[test]
fn the_scratch_project_cant_be_renamed_recoloured_or_removed() {
    // After one scratch chat: RenameProject, SetProjectColor, RemoveProject on it each
    // emit Event::Problem and leave the project and its thread as they were.
}
```
Add `session_cwds(log) -> Vec<String>` to `common/mod.rs`: the `cwd` of the log entries whose argv `is_session`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --test service_scratch`
Expected: FAIL — "This project isn't in Kapelle any more."

- [ ] **Step 3: Implement**

In `send`, before the project lookup: if `project == self.store.scratch()` and no project has that id, make it (`Project { id: store.scratch(), machine: store.machine(), title: "Scratch", path: paths.scratch_dir(), scratch: true, color: Some(next_project_color(..)), … }`, `create_dir_all` the root) but don't store it yet. After the thread entry exists: if the project is `scratch` and the thread's `folder` is `None`, `scratch::make_folder(root, now, &text, thread)` and set it (a failure refuses the send with the io error). Store the new project only once `deliver` succeeded; if the send is refused for a new thread, `remove_dir` the folder this send made and drop the unstored project. The three project commands refuse a `scratch` project with `Event::Problem { message: "Scratch can't be renamed, recoloured or removed." }`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -m "Scratch: a first message makes the chat's folder, and Scratch on first use"`

---

### Task 5: The sidebar's Scratch group

**Files:**
- Modify: `crates/core/src/view.rs` (`SideRow` ~702, `sidebar` ~734, tests)

**Interfaces:**
- Produces: `SideRow.scratch: bool` (true on the Scratch project's row); `sidebar` leaves out a scratch project that has no threads.

- [ ] **Step 1: Write the failing tests** (in `view.rs` tests, using the existing project/thread helpers)

```rust
#[test]
fn an_empty_scratch_project_is_not_shown() { /* scratch project, no threads → no rows for it */ }
#[test]
fn the_scratch_project_row_says_so() { /* scratch project with one thread → its Project row has scratch: true; other projects false */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib view::`
Expected: compile error, no field `scratch`.

- [ ] **Step 3: Implement** the field (12 fields, under qtbridge's 15) and the rule.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core --lib view::`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -m "Scratch: the sidebar's group, hidden while it is empty"`

---

### Task 6: The window

**Files:**
- Modify: `crates/app/src/ui.rs` (`SideItem` ~55, `Event::Sidebar` ~660, `Event::ImageRead` ~734, `read_file` ~900, `image` slot ~1455, `Images` key, new slot)
- Modify: `crates/app/src/qml/Sidebar.qml` (top of the sidebar; project menu ~360–420)

**Interfaces:**
- Consumes: `Event::Sidebar.scratch`, `SideRow.scratch`, `ReadFile`/`ReadImage`/`ImageRead` `thread` (Tasks 3, 5).
- Produces: `Backend.newScratchChat()` slot; `scratch` role on sidebar rows.

- [ ] **Step 1: Wire the Rust side**

Keep `scratch: Cell<Option<Id>>` from `Event::Sidebar`. `new_scratch_chat()` calls the existing `new_thread` path with that id (no-op if unknown). `SideItem` gains `scratch: bool`. `read_file` and the `image` slot send the open thread (`self.open.get()`) as `thread`; the image cache key becomes `(project, Option<Id>, target)`, and `ImageRead` is matched to the open thread by both.

- [ ] **Step 2: The QML**

A `QQC2.ToolButton` "New scratch chat" (`icon.name: "document-new"`, full width) at the top of the sidebar above the list, calling `Backend.newScratchChat()`. In the project menu, Rename, the colour choice and Remove are `visible: !projectMenu.scratch` (pass the row's `scratch` into the menu as it passes `project`). The group's `+` stays as for any project.

- [ ] **Step 3: Build and check by hand**

Run: `cargo build -p kapelle && cargo test --workspace`
Expected: builds, all pass.
Then `cargo run -p kapelle -- --profile scratch-check` (use the `run` skill to drive and screenshot): no Scratch group at first; "New scratch chat" opens an empty chat; sending "hello there" makes the Scratch group with that chat, and `~/.local/share/kapelle/profiles/scratch-check/scratch/<today>-hello-there-<hex>/` exists; the Scratch row's menu has no Rename, colours or Remove; a second scratch chat gets a second folder.

- [ ] **Step 4: Commit**

`git commit -m "App: New scratch chat, and the Scratch group's menu"`

---

### Task 7: Say it works

**Files:**
- Modify: `README.md` ("What works": a **Scratch chats** bullet after **Threads**)
- Modify: `docs/superpowers/specs/2026-11-26-kapelle-scratch-chats-design.md` (Status: built)

- [ ] **Step 1: Write the README bullet**

"**Scratch chats** belong to no project: New scratch chat at the top of the sidebar starts one, and each runs in a folder of its own under Kapelle's data folder (`scratch/<date>-<first words>-<id>`), kept when the chat is deleted. They are listed under Scratch."

- [ ] **Step 2: Commit**

`git commit -m "Docs: scratch chats work"`
