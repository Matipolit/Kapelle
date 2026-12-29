# Default model, drafts, `@` files, searching messages: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a default model in Settings, drafts that outlast the window, `@` to name a file, and a filter that can look in the messages.

**Architecture:** the service gets three commands (`SetDefaultModel`, `ListFiles`, `SearchMessages`) and the machine service one request (`ListFiles`). Drafts are the window's alone, files beside `ui.json`. What needs no drawing (matching paths, cutting a line of found text) is in `kapelle_core::window` and tested there.

**Tech stack:** Rust, zax, rusqlite, the `ignore` crate; Kotlin for the phone's `/` list.

**Spec:** `docs/superpowers/specs/2026-12-29-default-model-drafts-files-search-design.md`

## Global constraints

- `SCHEMA_VERSION` stays 1. New protocol and wire fields are optional (`#[serde(default)]`), new commands and requests additions: an older Kapelle skips what it doesn't know.
- Never `cargo fmt`. No Claude credit in commits. What the user reads says "computer", not "machine".
- A new file in `crates/core/tests/` is a module of its `main.rs`.
- A signal in `Shown` is set only when it changed; what only logic reads is in `Win`.
- Before adding a command or event, read `docs/kwire.md` for whether its tables of keys need it.
- Copy, exactly: "Default model", "Include message text", "Searching…".

## Review focus

1. An `@` that is no file (`me@example.com`, `@Override`), and Enter pressed on a path typed whole: no popup, and Enter sends. (Task 5)
2. Searching `łódź`, `100%` or `a_b`: found in any case, and `%` and `_` are only themselves. (Task 6)
3. A draft's file that is cut short or not JSON: that draft is lost, the window starts and the others are there. (Task 3)
4. A default model whose agent is gone, or a model it no longer has: Settings says "(not available)", and a new thread still opens. (Task 1)
5. A project that is a whole home folder: the listing is cut and the service answers others meanwhile. (Task 4)

---

### Task 1: Default model

**Files:** `crates/core/src/protocol.rs`, `service/{dispatch,settings,mod,import}.rs`, `crates/app/src/zwin/{settings,composer}.rs`; test `crates/core/tests/service_requests.rs`.

**Produces:** `Command::SetDefaultModel { model: ModelChoice }`; `composer::options_for` as `pub(super)`.

- [ ] **Step 1: Failing tests** in `service_requests.rs`:
  - `the_default_model_is_set_and_kept`: send it with `codex`/`gpt-5.5`/`effort: high`; `Event::Settings` has it; it is still there after the harness restarts.
  - `a_default_mode_the_agent_lacks_is_said_as_one_it_has`: `default_permission_mode` `AcceptEdits` in the config and Codex as default: `SettingsView::default_permission_mode` is one of Codex's `permission_modes`; the config still says `AcceptEdits`.
  - in `service_import.rs`, `a_claude_chat_with_no_model_isnt_given_codexs`: with Codex as default it comes in as `claude`/`default`.
  - in `dispatch.rs`, `needs(&SetDefaultModel { .. }) == Needs::Here`.
- [ ] **Step 2:** `cargo test -p kapelle-core --test integration service_requests::` fails to compile.
- [ ] **Step 3: Implement.** `set_default_model` beside `set_title_model`, saving with `save_config`. The mode is fitted where `SettingsView` is made (`service/mod.rs`): the configured one if the default agent offers it or offers none, else its first. In `import.rs` the default's model is used only when its provider is the chat's, else `Config::default().default_model`'s.
- [ ] **Step 4: The row**, first in Settings → Chats: label "Default model"; a `select` of `{agent} · {model}` for the agents available, as `title_model` lists them (the one set but missing stays, "(not available)"), then a `select` of the effort when the model has that option. A model picked takes `options_for(model, &current)`. Share the listing with `title_model`; don't copy it.
- [ ] **Step 5: Window test** in `settings.rs`: `a_default_that_is_gone_is_still_listed`: the choices for a provider that isn't available end with `codex · gpt-x (not available)`, selected.
- [ ] **Step 6:** tests pass; `SHOT` of Settings → Chats (`tools/zax-shot.sh`) looked at. Commit `Settings: the default model`.

### Task 2: The `/` list is the thread's agent's

**Files:** `protocol.rs`, `service/{settings,dispatch,projects,moving,mod}.rs`, `service/turns/mod.rs`, `window/computers.rs`, `zwin/{state,computers}.rs`; Android `Protocol.kt`, `HostSession.kt`, `ThreadScreen.kt`; test `service_requests.rs`, `ProtocolTest.kt`.

**Produces:** `Command::ListCommands { project: Id, provider: Option<String> }`, `Event::Commands { project: Id, provider: Option<String>, commands }`.

- [ ] **Step 1: Failing tests:** `commands_are_listed_per_agent` (Claude and Codex asked in one project: two answers, each naming its provider, neither replacing the other when asked again); `commands_asked_without_an_agent_are_the_defaults`. In `zwin/computers.rs`: a thread changed from Claude to Codex asks again, and an answer with no provider (an older computer) is shown for either.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement.** The service's `commands` and `listing`, and the window's `slash` and `slash_asked`, are keyed by project and provider; removing or moving a project drops all of its. `AgentEvent::Commands` is kept under its thread's provider. The window asks for the provider in `picked`, so changing the agent of a thread not sent to yet asks too.
- [ ] **Step 4: Android:** sends the thread's provider, and keeps the answers per provider, one without under none.
- [ ] **Step 5:** both suites pass (`cd android && ./gradlew :app:testDebugUnitTest`). Commit `The / list is the thread's own agent's`.

### Task 3: Drafts on the disk

**Files:** create `crates/app/src/shared/drafts.rs`; modify `shared/{mod,threads}.rs`, `zwin/{state,composer,mod,dialogs}.rs`.

**Produces:**

```rust
#[derive(Clone, Default, PartialEq)]
pub struct Draft { pub text: String, pub images: Vec<PastedImage>, pub files: Vec<AttachedFile> }
impl Drafts {
    pub fn open(dir: PathBuf) -> Drafts;                       // reads the texts, not what is attached
    pub fn get(&self, thread: Id) -> Draft;
    pub fn keep(&mut self, thread: Id, new_in: Option<Id>, draft: &Draft); // an empty one is removed
    pub fn forget(&mut self, thread: Id);
    pub fn begun(&self) -> HashMap<Id, Id>;                    // key of `NewThreads` → its thread
}
```

`drafts/` beside `ui.json`, folder 0700, files 0600, each written beside and renamed: `<thread>.json` has the text and `newIn` (the key `NewThreads::for_project` was given), `<thread>.held.json` the images and files, written only when those changed, so typing never rewrites 14 MB. `newIn` is in the draft, not in a file for all: two windows may share the folder.

- [ ] **Step 1: Failing tests** in `drafts.rs`: a draft with an image and a file comes back after `open` anew; an empty one leaves no file; `forget` leaves none; modes are 0600; `begun` gives the new thread back; a `<thread>.json` holding `{"te` is passed over and the other draft is there; keeping a changed text leaves `.held.json`'s time as it was.
- [ ] **Step 2:** they fail. **Step 3: Implement.**
- [ ] **Step 4: The composer.** Its `held` map and `Win::drafts` go: both are `Drafts`. One effect on the text, images and files keeps the open thread's draft 1 s after the last change (`zax::reactive::timeout`); a thread left, a message sent, and the window closing (each way: its button, Ctrl+Q, a restart of the service) keep it at once. `NewThreads` starts from `begun()`. `DeleteThread` sent, and `RemoveProject` for its threads, forget theirs. A secret's field is never part of it.
- [ ] **Step 5: Window tests:** text typed in a new thread, the `Win` made anew on the same folder, "+" on the project: the text is there; a message sent leaves no file; a refused message is a draft again.
- [ ] **Step 6:** in the running app with `--data drafts-try`: type, paste an image, kill the process after 2 s, start again. Commit `Drafts outlast the window`.

### Task 4: A project's files, listed

**Files:** create `crates/core/src/listing.rs`; modify `lib.rs`, `machine/wire/mod.rs`, `machine/server/calls.rs`, `protocol.rs`, `service/{dispatch,reader,machine_files,machines}.rs`, `window/computers.rs`; test `service_files.rs`, `machine_service.rs`.

**Produces:**

```rust
pub struct Listing { pub paths: Vec<String>, pub more: bool }  // from the folder; a folder ends in `/`
pub fn list(folder: &Path) -> std::io::Result<Listing>;        // at most 50_000 paths and 4 MiB of them
Command::ListFiles { request: Id, project: Id, thread: Option<Id> }
Event::FilesListed { request: Id, paths: Vec<String>, more: bool, problem: Option<String> }
Request::ListFiles { dir: String }                             // #[n(15)]
Reply::Files { paths: Vec<String>, more: bool }                // the next free number
```

- [ ] **Step 1: Failing tests:** `listing.rs`: hidden and ignored files are left out (`.gitignore` outside a git repository too), folders end in `/`, a link to a folder isn't walked, a name that isn't UTF-8 is passed over, the cap sets `more`. `service_files.rs`: listed for a project here, for a scratch thread's own folder, and for a folder that is gone (`problem`); while a listing is held up another command is answered. `machine_service.rs`: the request over the link. The wire's compat tests take the new request and reply.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement.** Walk as `machine/tools/search.rs` does (share its `WalkBuilder` setup). Here it runs in a blocking task, never on the service's thread; on another computer through `ask_until`, as `ReadFile` does. The answer goes to who asked, as `FileOpened`. Steering is enough to ask: such a key may read the project's files already.
- [ ] **Step 4:** tests pass. Commit `A project's files can be listed`.

### Task 5: `@` in the composer

**Files:** create `crates/core/src/window/mention.rs`; modify `window/mod.rs`, `zwin/{composer,state}.rs`, `agent/prompt.rs`.

**Consumes:** Task 4's command and event. **Produces:**

```rust
pub fn word(text: &str, caret: usize) -> Option<Range<usize>>;         // the `@…` the caret is in
pub fn matching<'a>(paths: &'a [String], query: &str, most: usize) -> Vec<&'a str>;
pub fn written(path: &str) -> String;                                 // `@src/a.rs`, `@"my notes.md"`
```

- [ ] **Step 1: Failing tests** in `mention.rs`:
  - `word`: `@ma` alone, after a space, a line break or `(`; none in `me@example.com`, nor once a space follows.
  - `matching("main")`: a name that begins with it, then a name that holds it, then a path that does; shorter paths first among equals; any letter case; `""` gives the top level; a query that is a whole path gives nothing, so Enter sends; `Override` with no such file gives nothing.
  - `written` quotes a path with a space (Claude Code reads that form).
- [ ] **Step 2:** they fail. **Step 3: Implement.**
- [ ] **Step 4: The composer:** its source is `slash(…)`, else the mention's, 50 at most, a folder's icon or hint telling it from a file; one taken is put in with a space after it. The list is asked for at the first `@` in a thread's folder, and again at a new `@` when it is over 10 s old, the old one offered meanwhile. The placeholder is "Write in Markdown (/ for commands, @ for files)".
- [ ] **Step 5: The prompt:** `KAPELLE_PROMPT` gains "`@path` in the user's message names a file or folder of the project, from its folder." Claude Code puts the file's text in by itself when the path is in its working folder, and leaves the message as it is when it isn't (tried with 2.1.358).
- [ ] **Step 6: Try it live**, one short turn each: Claude, Codex and Antigravity here, and Claude in a project run through the machine service. Each reads the file named. What was seen goes in `NOTES.md`. Commit `@ names a file of the project`.

### Task 6: Messages, searched

**Files:** create `crates/core/src/search.rs`, `crates/core/src/service/search.rs`, `crates/core/tests/service_search.rs`; modify `lib.rs`, `protocol.rs`, `service/{mod,dispatch}.rs`, `window/computers.rs`, `tests/main.rs`.

**Produces:**

```rust
Command::SearchMessages { request: Id, text: String }
Event::MessagesFound { request: Id, found: Vec<Found> }
pub struct Found { pub thread: Id, pub item: Id, pub line: String }   // a thread once: its newest match
pub fn line_around(text: &str, words: &[String]) -> Option<String>;   // None unless it holds every word
```

`line_around`: at most 120 characters from up to 30 before the first word found, whitespace made single spaces, `…` where it was cut.

- [ ] **Step 1: Failing tests.** `search.rs`: `łódź` finds `Łódź`; words in any order; one word missing gives `None`; `İ` before the match (its lower case is longer) neither panics nor shifts the cut. `service_search.rs`: a user's message and a reply are found, a tool's output, reasoning and a subagent's reply aren't; `100%` and `a_b` match only themselves; words split over two messages don't match; the newest of two is given; no words give an empty answer; of two searches sent at once by one client, the second is answered.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement.** A read-only connection of its own (the database is in WAL mode) in a blocking task. SQL takes the rows by kind and `parent IS NULL`, by thread, newest first; the matching is in Rust, as SQLite folds only ASCII. A counter per client is looked at for every row: a newer search ends the older one, unanswered. The answer goes to who asked.
- [ ] **Step 4: Measure** on a copy of the user's database in the scratchpad: under 0.5 s in a release build. The number goes in `PERF_LEDGER.md`. Commit `The messages can be searched`.

### Task 7: The filter's "Include message text"

**Files:** `window/{mod,sidebar}.rs`, `zwin/{state,sidebar,computers}.rs`.

**Consumes:** Task 6. **Produces:** `UiState::search_messages: bool`; `SideRow::found: String`; `sidebar::sections(…, filter: &str, said: &HashMap<Id, String>)`.

- [ ] **Step 1: Failing tests** in `sidebar.rs`: a thread in `said` is listed though its title doesn't match, with its line in `found`; one that matches by title too has it as well; a project of such a thread is open; with no filter, `said` counts for nothing. In `zwin/computers.rs`: the search goes here and to each connected computer with projects shown; an answer to an older request is dropped; a click on a found row opens the thread and reveals the item, also in the thread already open.
- [ ] **Step 2:** they fail.
- [ ] **Step 3: Implement.** Sent 200 ms after the last key. The last results stay until the new ones come; clearing the filter or the checkbox drops them. An item to reveal waits in `Win` for `ThreadOpened`, then goes through `reveal`, which reads further back when it must.
- [ ] **Step 4: Draw it.** The checkbox is under the field while the filter has text or the keyboard; clicking it doesn't take the filter's text away. The found line is under the title, dim, elided. An empty list says "Searching…" until every computer asked has answered or 3 s went by, then "No threads match".
- [ ] **Step 5:** tests pass; pictures in light and dark, and at the sidebar's narrowest. Commit `The filter can look in the messages`.

### Task 8: Finish

- [ ] README ("The window", "What works", the config's `defaultModel`) and `NOTES.md` say what is new.
- [ ] `cargo test --workspace` passes, run alone (the machine link's tests fail under load); `cargo clippy --workspace` says nothing new.
- [ ] A review of the whole branch, its findings fixed.
- [ ] After the merge: version 0.11.3 as `CLAUDE.md` says, with the changelog, the tag and `tools/sweep-target.py`.
