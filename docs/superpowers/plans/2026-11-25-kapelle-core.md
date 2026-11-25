# Kapelle Stage 1 (The Core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native Qt desktop app that runs Claude Code itself: projects, threads that are working, active or settled, streaming Markdown chats with highlighted code, a Markdown composer, model and permission pickers, in-chat answers to an agent's questions, generated thread titles, and a full-window reader for the files an agent mentions.

**Architecture:** One process. A Rust service thread (single-threaded tokio) owns the SQLite store and the `claude` child processes and talks to the Qt Quick interface only through serde-able `Command`s and `Event`s, as qtcord does. Everything that isn't Qt lives in the `kapelle-core` crate; the `kapelle` crate is the qtbridge/QML shell on top.

**Tech Stack:** Rust 2024, qtbridge 0.4.1 (with qtcord's vendored `qtbridge-interfaces`), Qt ≥ 6.10 Quick Controls, Kirigami and Kirigami Addons, KSyntaxHighlighting's QML module, tokio, rusqlite (bundled), pulldown-cmark, serde, uuid.

**Spec:** `docs/superpowers/specs/2026-11-25-kapelle-core-design.md`. Protocol facts: `docs/research/claude-code-2.1.332-stream-json.md`. Read both before any task. qtcord (`~/Personal-projects/qtcord`) is the pattern to copy where a task says so.

## Global Constraints

- `kapelle-core` never depends on `qtbridge`, `cxx` or anything Qt. `cargo tree -p kapelle-core` must show none of them.
- `Command` and `Event` and everything inside them derive `Serialize, Deserialize, Clone, Debug, PartialEq` and hold no pointers, handles, channels or Qt types.
- Ids are `Id` (UUID v4). The client that sends `Command::Send` picks a new thread's id.
- No periodic timers. Every wake-up is a deadline computed from state (flush while text is pending, the next idle close, the next auto-settle); with nothing streaming the service thread sleeps.
- Kapelle itself opens no network connection and never writes inside a project folder.
- Decoding of Claude Code's output is lenient: unknown `type`s, `subtype`s, block types and fields are skipped, never an error.
- No test runs the real `claude` except the opt-in live test (`KAPELLE_LIVE=1`); tests use `crates/core/tests/fake_claude.py` and temporary folders.
- Exact values from the spec: title cut at 60 characters; auto-settle 7 days; idle close 10 minutes; stop grace 5 s; close grace 5 s (SIGTERM, then SIGKILL); text flushed at most 20 times a second (50 ms); streaming items persisted every 2 s; tool output cut to 40 lines; composer grows to 10 lines; default model `default` with effort `high`; default permission mode Full access; default title model `haiku`.
- Exact copy from the spec: the lost-session notice is `Claude Code no longer has this conversation; the agent starts without the earlier context.`
- Linux only. Qt ≥ 6.10 with private headers, `qmlcachegen`, and the QML modules `org.kde.syntaxhighlighting`, `org.kde.kirigami` and `org.kde.kirigamiaddons` (all installed on this machine).
- No colours or pixel sizes of our own in QML: colours come from `Kirigami.Theme` (or `palette`), spacing from `Kirigami.Units`, icons from the theme by name. The only exception is the syntax themes.
- Exact values for the reader: files over 2 MiB aren't shown; over 512 KiB are shown without highlighting; Markdown files are `.md` and `.markdown`.
- Commits: `Area: what changed` (qtcord's style), each ending with the line `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- Steps that say "on the desktop" need a person: the executor first looks at the window itself through `KAPELLE_SHOT` (Task 12) and fixes what it can see, then lists those checks for Mateusz and waits for his answer before committing the task.
- If the work happens in a git worktree: right after creating it, `ln -s <main checkout>/target target` (or `export CARGO_TARGET_DIR=<main checkout>/target`) and add `target` to `.git/info/exclude`; never `cargo clean` there. (The machine's `~/.claude/CLAUDE.md` rule.)

## Deviation from the spec, deliberate

The spec says Markdown for rows far off-screen is parsed when they come near. This plan parses a whole thread's Markdown once, off the UI thread, when the thread opens (Task 11/12), which is simpler and keeps the UI thread free all the same. Task 17 measures opening the 500-item thread; lazy parsing is added only if that takes over 150 ms.

## Review Focus

1. **Markdown that carries HTML or images** (an agent quoting a web page): raw HTML shows as text, an image becomes a link, and nothing is fetched from the network. → Task 4.
2. **A huge tool result or one enormous output line** (a base64 image, a minified file): the reader takes lines of any length, Kapelle keeps at most 256 KiB of an output with a "truncated" marker, and the chat stays responsive. → Tasks 5, 6.
3. **The project's folder was moved or deleted**: sending says so, keeps the text, creates nothing, and doesn't crash. → Task 7.
4. **Two messages sent in quick succession on a brand-new thread**, the second before the session has started: one process, the second message queued, both answered in order. → Task 9.
5. **A title model that answers with several lines, quotes, Markdown or nothing**: the title is one clean line of at most 60 characters, or the old title stays. → Task 10.

## File Structure

```
Cargo.toml                         workspace, [patch.crates-io], profiles
vendor/qtbridge-interfaces/        copied from qtcord
crates/core/                       package kapelle-core (no Qt)
  src/lib.rs
  src/model.rs                     ids, projects, threads, items, thread_state, first_line_title
  src/protocol.rs                  Command, Event, ThreadView, SettingsView
  src/config.rs                    Paths, Config
  src/store.rs                     SQLite
  src/markdown.rs                  Markdown source -> blocks
  src/agent/mod.rs                 Adapter, SessionHandle, AgentEvent
  src/agent/claude/wire.rs         Claude Code JSON -> AgentEvent (pure), replies -> JSON
  src/agent/claude/mod.rs          the child process
  src/agent/claude/oneoff.rs       initialize-only run, one-off text run
  src/service/mod.rs               spawn, Handle, the loop, projects
  src/service/turns.rs             sending, agent events, flushing, persistence
  src/service/lifetime.rs          sessions: start, resume, stop, idle close, failures
  src/service/queue.rs             thread states, the queue
  src/service/titles.rs            title generation
  src/view.rs                      chat rows and their diffs, sidebar rows, reader rows (pure)
  src/files.rs                     file targets, reading, the mention quote
  src/demo.rs                      made-up data for screenshots and measurements
  tests/fake_claude.py             the fake `claude`
  tests/scenarios/*.json           what the fake does
  tests/fixtures/claude/*.ndjson   real recordings, scrubbed (already committed)
  tests/common/mod.rs              Harness for service tests
  tests/adapter.rs  tests/service_*.rs  tests/live.rs
crates/app/                        package kapelle (binary)
  build.rs  src/main.rs  src/ui.rs  src/instance.rs
  src/qml_cache.rs  src/qml_cache.cpp  src/qml_cache.h
  src/qml/Main.qml  Sidebar.qml  ChatView.qml  Composer.qml  ModelPicker.qml
  src/qml/SettingsPage.qml  Reader.qml  rows/*.qml
  tests/headless.rs
tools/probe_claude.py  tools/scrub_fixture.py   (already committed)
tools/check-claude.sh  tools/qml-smoke.sh  tools/shot.sh  tools/perf/
README.md  NOTES.md  PERF_LEDGER.md
```

---

### Task 1: Workspace and an empty native window

**Files:**
- Create: `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/app/Cargo.toml`, `crates/app/build.rs`, `crates/app/src/main.rs`, `crates/app/src/qml_cache.{rs,cpp,h}`, `crates/app/src/qml/Main.qml`, `tools/qml-smoke.sh`, `README.md`
- Copy: `~/Personal-projects/qtcord/vendor/qtbridge-interfaces` → `vendor/qtbridge-interfaces`

**Interfaces:**
- Produces: binary `kapelle`; QML embedded under `qrc:/kapelle/qml/` (`qtbridge::include_bytes_qml!("qml", "kapelle")`, QML import name `kapelle`); `tools/qml-smoke.sh` (exit 0 when the window loads without QML errors).

- [ ] **Step 1: Write the workspace manifests.** Root `Cargo.toml`: `[workspace] members = ["crates/core", "crates/app"]`, `resolver = "3"`, qtcord's `[profile.release]` (`lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`) and `[profile.dev.package."*"] opt-level = 2`, and `[patch.crates-io] qtbridge-interfaces = { path = "vendor/qtbridge-interfaces" }`. `crates/core`: edition 2024, no dependencies yet. `crates/app`: package `kapelle`, depends on `kapelle-core`, `qtbridge = { version = "0.4.1", features = ["serde_json"] }`, `cxx = "1"`, `libloading = "0.8"`, `log`, `env_logger`, `dirs = "6"`; build-dependencies `cxx-build = "1"`, `qtbridge-build-utils = "0.4.1"`.
- [ ] **Step 2: Port the QML compile step.** `build.rs`, `qml_cache.rs`, `qml_cache.cpp`, `qml_cache.h` from qtcord, reduced to the one C++ unit `qml_cache` and `QML_DIRS = [("src/qml", "/kapelle/qml")]`; C++ namespace `kapelle`; Qt modules `Core`, `Gui`, `Qml`.
- [ ] **Step 3: `main.rs`.** `env_logger` init (default filter `info`), `QApp::new()` (no Controls style is set anywhere: the platform's wins, which is Breeze on Plasma), `qml_cache::register()`, `include_bytes_qml!`, `app.application_name("kapelle")`, load `qrc:/kapelle/qml/Main.qml`, exit with the app's code. Command-line arguments are accepted and ignored until Task 12.
- [ ] **Step 4: `Main.qml`.** A `Kirigami.ApplicationWindow` (`import org.kde.kirigami as Kirigami`; 1100×720, `title: "Kapelle"`), `QtQuick.Controls` imported with no style named, `pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None`, and `pageStack.initialPage` a `Kirigami.Page` with `padding: 0` holding a `SplitView` with two `Pane`s: the sidebar's (`SplitView.preferredWidth: Kirigami.Units.gridUnit * 16`) and the chat's, which for now holds a `Kirigami.PlaceholderMessage { text: "No thread open" }`. Later tasks open full-window pages with `pageStack.layers.push(…)`.
- [ ] **Step 5: `tools/qml-smoke.sh`.**

```sh
#!/bin/sh
# Starts Kapelle off-screen for a few seconds, on throwaway data and the fake
# claude, and fails if QML complained.
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
out=$(XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" QT_QPA_PLATFORM=offscreen \
      FAKE_CLAUDE_SCENARIO="$root/crates/core/tests/scenarios/oneoff.json" \
      timeout 6 cargo run -q -p kapelle -- --claude "$root/crates/core/tests/fake_claude.py" "$@" 2>&1)
rm -rf "$tmp"
echo "$out" | grep -E 'qrc:/.*(rror|is not a type|not installed|Unable to assign|Cannot)' && exit 1
exit 0
```

- [ ] **Step 6: Verify.** Run `cargo build` → builds. Run `tools/qml-smoke.sh` → exit 0, no output. Run `cargo tree -p kapelle-core | grep -ciE 'qtbridge|cxx'` → `0`. Run `cargo run -p kapelle` once on the desktop → a two-pane window in the Breeze style with the placeholder text; close it. **If Kirigami doesn't work under qtbridge's application object** (QML errors naming `org.kde.kirigami`, or a window with no styling or colours), stop here and report to Mateusz: Tasks 12–16 are written against it.
- [ ] **Step 7: README stub** (what Kapelle is, `cargo run -p kapelle`, the build needs from the spec's "Needs at run time" plus qtcord's README list of Qt dev packages) and **commit**: `Build: workspace, compiled QML and an empty window`.

---

### Task 2: Core types, messages and config

**Files:**
- Create: `crates/core/src/model.rs`, `protocol.rs`, `config.rs`; modify `lib.rs`, `crates/core/Cargo.toml` (add `serde` with derive, `serde_json`, `uuid` with `v4` and `serde`, `dirs`, `log`)

**Interfaces — Produces** (all `pub`, all serde `rename_all = "camelCase"`; enums with data use `#[serde(tag = "kind")]` for `ItemBody` and `tag = "type"` for `Command`/`Event`):

```rust
// model.rs
pub type Ts = i64;                                  // ms since the Unix epoch
pub struct Id(pub uuid::Uuid);                      // serde(transparent); Id::new(); Display; FromStr; Copy, Eq, Hash, Ord
pub enum PermissionMode { FullAccess, AcceptEdits, Ask }
pub struct ModelChoice { pub provider: String, pub model: String, pub options: BTreeMap<String, String> }
pub struct Project { pub id: Id, pub machine: Id, pub title: String, pub path: PathBuf, pub created_at: Ts, pub last_used_at: Ts }
pub enum TitleSource { FirstLine, Generated, Manual }
pub struct Thread { pub id: Id, pub project: Id, pub title: String, pub title_source: TitleSource, pub provider: String,
    pub session: Option<String>, pub model: ModelChoice, pub permission_mode: PermissionMode,
    pub created_at: Ts, pub last_activity_at: Ts, pub settled_at: Option<Ts>, pub unsettled_at: Option<Ts> }
pub enum ThreadState { Working, Active, Settled }
pub fn thread_state(thread: &Thread, working: bool, now: Ts, auto_settle_days: u32) -> ThreadState;
pub fn first_line_title(text: &str) -> String;
pub struct Item { pub id: Id, pub thread: Id, pub parent: Option<Id>, pub created_at: Ts, pub updated_at: Ts, pub body: ItemBody }
pub enum ItemBody {
    UserMessage { text: String },
    AssistantMessage { text: String, streaming: bool },
    Reasoning { text: String, streaming: bool },
    ToolCall { tool: ToolKind, title: String, input: String, output: String, status: ToolStatus, added: Option<u32>, removed: Option<u32> },
    Question { request: String, questions: Vec<Question>, state: RequestState, answers: BTreeMap<String, Vec<String>> },
    Approval { request: String, tool: String, summary: String, state: ApprovalState },
    Error { message: String },
    Notice { text: String },
}
pub enum ToolKind { Command, FileRead, FileChange, Search, Web, Subagent, Other }
pub enum ToolStatus { Running, Done, Failed }
pub struct Question { pub question: String, pub header: String, pub options: Vec<QuestionOption>, pub multi_select: bool }
pub struct QuestionOption { pub label: String, pub description: String }
pub enum RequestState { Pending, Answered, Cancelled }
pub enum ApprovalState { Pending, Allowed, Denied, Cancelled }
pub struct QueuedMessage { pub id: Id, pub thread: Id, pub text: String, pub held: bool, pub created_at: Ts }
pub struct ModelOption { pub id: String, pub name: String, pub values: Vec<String>, pub default: Option<String> }
pub struct ModelInfo { pub id: String, pub name: String, pub description: String, pub options: Vec<ModelOption> }
pub struct ProviderInfo { pub id: String, pub name: String, pub account: String, pub available: bool, pub problem: String,
    pub models: Vec<ModelInfo>, pub permission_modes: Vec<PermissionMode> }

// protocol.rs
pub enum Command {
    AddProject { path: PathBuf }, RenameProject { project: Id, title: String }, RemoveProject { project: Id },
    OpenThread { thread: Id }, CloseThread,
    Send { thread: Id, project: Id, text: String, model: ModelChoice, permission_mode: PermissionMode },
    Stop { thread: Id },
    AnswerQuestion { thread: Id, item: Id, answers: BTreeMap<String, Vec<String>> },
    AnswerApproval { thread: Id, item: Id, allow: bool },
    SetThreadOptions { thread: Id, model: ModelChoice, permission_mode: PermissionMode },
    RenameThread { thread: Id, title: String }, RegenerateTitle { thread: Id },
    Settle { thread: Id }, Unsettle { thread: Id }, DeleteThread { thread: Id },
    SendQueuedNow { thread: Id, queued: Id }, RemoveQueued { thread: Id, queued: Id },
    SetTitleModel { model: Option<ModelChoice> }, RefreshProviders,
    ReadFile { request: Id, project: Id, target: String },      // target as written in the chat: "src/ui.rs:42"
    Shutdown,
}
pub enum FileBody { Text { text: String }, NotText, TooLarge { bytes: u64 }, Missing, Unreadable { message: String } }   // tag "kind"
pub struct ThreadView { #[serde(flatten)] pub thread: Thread, pub state: ThreadState, pub needs_user: bool, pub failed: bool }
pub struct SettingsView { pub title_model: Option<ModelChoice>, pub default_model: ModelChoice, pub default_permission_mode: PermissionMode }
pub enum Event {
    Sidebar { projects: Vec<Project>, threads: Vec<ThreadView> },
    ThreadOpened { thread: Id, items: Vec<Item>, queue: Vec<QueuedMessage> },
    ItemAdded { item: Item }, ItemChanged { item: Item },
    TextAppended { thread: Id, item: Id, delta: String },
    QueueChanged { thread: Id, queue: Vec<QueuedMessage> },
    Providers { providers: Vec<ProviderInfo> }, Settings { settings: SettingsView },
    SendFailed { thread: Id, text: String, message: String }, Problem { message: String },
    FileOpened { request: Id, path: PathBuf, display: String, line: Option<u32>, markdown: bool, body: FileBody },
}

// config.rs
pub struct Paths { pub data_dir: PathBuf, pub config_file: PathBuf }   // the database is data_dir/kapelle.sqlite
impl Paths { pub fn for_profile(profile: &str) -> Paths; }   // "default": ~/.local/share/kapelle, ~/.config/kapelle/config.json;
                                                             // other: …/kapelle/profiles/<name>/ under each
pub struct Config { pub claude_path: Option<PathBuf>, pub auto_settle_days: u32, pub idle_close_minutes: u32,
    pub default_model: ModelChoice, pub default_permission_mode: PermissionMode, pub title_model: Option<ModelChoice> }
impl Config { pub fn load(path: &Path) -> Config; pub fn save(&self, path: &Path) -> io::Result<()>; }
```

`ItemAdded`/`ItemChanged`/`TextAppended`/`QueueChanged` are sent only for the thread opened with `OpenThread`.

- [ ] **Step 1: Write the failing tests** (unit tests in each file):

```rust
// model.rs
#[test] fn title_is_the_first_line_cut_at_60() {
    assert_eq!(first_line_title("\n  fix the list  \nmore"), "fix the list");
    assert_eq!(first_line_title(&"é".repeat(80)).chars().count(), 60);
    assert_eq!(first_line_title("  \n "), "New thread");
}
#[test] fn states() {
    let day = 86_400_000; let t = thread_at(1_000);            // last_activity_at = created_at = 1_000
    assert_eq!(thread_state(&t, true, 1_000 + 30 * day, 7), ThreadState::Working);
    assert_eq!(thread_state(&t, false, 1_000 + 7 * day - 1, 7), ThreadState::Active);
    assert_eq!(thread_state(&t, false, 1_000 + 7 * day, 7), ThreadState::Settled);
    assert_eq!(thread_state(&t, false, 1_000 + 99 * day, 0), ThreadState::Active);       // 0 turns auto-settle off
    assert_eq!(thread_state(&Thread { settled_at: Some(2_000), ..t.clone() }, false, 3_000, 7), ThreadState::Settled);
    let woken = Thread { unsettled_at: Some(1_000 + 30 * day), ..t.clone() };            // un-settled by hand later
    assert_eq!(thread_state(&woken, false, 1_000 + 31 * day, 7), ThreadState::Active);
    assert_eq!(thread_state(&t, false, 0, 7), ThreadState::Active);                      // clock behind: no panic
}
// protocol.rs: one value of every Command and Event variant, each asserting
//   serde_json::from_str::<T>(&serde_json::to_string(&v)?)? == v
#[test] fn every_command_round_trips() { /* all 21 variants */ }
#[test] fn every_event_round_trips() { /* all 11 variants */ }
#[test] fn wire_names() {
    let v = serde_json::to_value(Command::Stop { thread: ID }).unwrap();
    assert_eq!(v["type"], "stop");
    assert_eq!(serde_json::to_value(PermissionMode::FullAccess).unwrap(), "fullAccess");
    assert_eq!(serde_json::to_value(ItemBody::Notice { text: "x".into() }).unwrap()["kind"], "notice");
}
// config.rs
#[test] fn defaults_and_partial_files() {
    let c = Config::load(Path::new("/nonexistent/config.json"));
    assert_eq!((c.auto_settle_days, c.idle_close_minutes), (7, 10));
    assert_eq!(c.default_model, choice("claude", "default", &[("effort", "high")]));
    assert_eq!(c.default_permission_mode, PermissionMode::FullAccess);
    assert_eq!(c.title_model, Some(choice("claude", "haiku", &[])));
    // {"titleModel": null, "autoSettleDays": 3} -> title_model None, 3, everything else default
    // a file that isn't JSON -> all defaults, and the file is left as it was
}
#[test] fn save_then_load_is_identity() { /* tempdir */ }
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core` → fails to compile (types missing).
- [ ] **Step 3: Implement the three files.** `thread_state`: `Working` if `working`; `Settled` if `settled_at` is set, or `auto_settle_days > 0` and `now - max(last_activity_at, unsettled_at) >= days × 86 400 000`; else `Active`. `Config` fields use serde defaults so a missing key takes its default while an explicit `null` title model means "use the first line".
- [ ] **Step 4: Run** `cargo test -p kapelle-core` → all pass.
- [ ] **Step 5: Commit**: `Core: the model, the messages and the config`.

---

### Task 3: The store

**Files:**
- Create: `crates/core/src/store.rs`; modify `lib.rs`, `Cargo.toml` (add `rusqlite = { version = "0.37", features = ["bundled"] }`; use the newest 0.x that resolves)

**Interfaces:**
- Consumes: Task 2's model types.
- Produces:

```rust
pub struct Store { /* rusqlite::Connection */ }
pub type StoreResult<T> = Result<T, StoreError>;        // StoreError: Display + Error, wraps rusqlite's and serde_json's
impl Store {
    pub fn open(path: &Path) -> StoreResult<Store>;     // creates folders and tables; WAL; foreign_keys ON
    pub fn machine(&self) -> Id;                        // made on first open, kept in a `meta` table
    pub fn projects(&self) -> StoreResult<Vec<Project>>;
    pub fn put_project(&self, project: &Project) -> StoreResult<()>;     // insert or replace
    pub fn delete_project(&self, id: Id) -> StoreResult<()>;             // its threads, items and queue go too
    pub fn threads(&self) -> StoreResult<Vec<Thread>>;
    pub fn put_thread(&self, thread: &Thread) -> StoreResult<()>;
    pub fn delete_thread(&self, id: Id) -> StoreResult<()>;
    pub fn items(&self, thread: Id) -> StoreResult<Vec<Item>>;           // in the order they were appended
    pub fn append_item(&self, item: &Item) -> StoreResult<()>;
    pub fn update_item(&self, item: &Item) -> StoreResult<()>;
    pub fn queue(&self, thread: Id) -> StoreResult<Vec<QueuedMessage>>;  // oldest first
    pub fn put_queued(&self, message: &QueuedMessage) -> StoreResult<()>;
    pub fn delete_queued(&self, id: Id) -> StoreResult<()>;
    pub fn hold_all_queued(&self) -> StoreResult<()>;
    pub fn providers(&self) -> StoreResult<Vec<ProviderInfo>>;           // the cached lists
    pub fn set_providers(&self, providers: &[ProviderInfo]) -> StoreResult<()>;
}
```

- [ ] **Step 1: Write the failing tests** (unit tests, each on `tempfile::tempdir()`; add `tempfile` as a dev-dependency):

```rust
#[test] fn machine_id_survives_reopening()            // open, read machine(), drop, open again -> same Id
#[test] fn projects_threads_items_round_trip()        // put/append, reopen, equal to what went in; items in append order
#[test] fn update_item_keeps_its_place()              // append a, b, c; update b's body; items() == [a, b', c]
#[test] fn deleting_a_project_takes_everything_under_it()   // threads(), items(), queue() for it are empty after
#[test] fn queue_is_oldest_first_and_can_be_held()    // put two; hold_all_queued(); both held == true, order kept
#[test] fn providers_cache_round_trips()
#[test] fn a_newer_database_is_refused_not_wiped() {
    // set PRAGMA user_version = 999 by hand, then:
    assert!(Store::open(&path).unwrap_err().to_string().contains("newer version of Kapelle"));
    // and the file's size is unchanged
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core store` → fails.
- [ ] **Step 3: Implement.** Schema version 1 under `PRAGMA user_version`: `meta(key, value)`, `projects`, `threads` (foreign key to `projects` with `ON DELETE CASCADE`), `items(id PRIMARY KEY, thread REFERENCES threads ON DELETE CASCADE, position INTEGER, parent, body TEXT /* ItemBody as JSON */, created_at, updated_at)` with an index on `(thread, position)`, `queued` (cascade too), `providers(json)`. Structs whose shape is still moving (`ModelChoice`, `ItemBody`, `ProviderInfo`) are stored as JSON text; ids as text; timestamps as integers. `append_item` takes the next position for its thread itself.
- [ ] **Step 4: Run** → pass.
- [ ] **Step 5: Commit**: `Core: the SQLite store`.

---

### Task 4: Markdown to blocks

**Files:**
- Create: `crates/core/src/markdown.rs`; modify `lib.rs`, `Cargo.toml` (add `pulldown-cmark = { version = "0.13", default-features = false }`)

**Interfaces:**
- Produces:

```rust
pub enum Block { Text { html: String }, Code { lang: String, text: String }, Rule }   // Clone, PartialEq, Debug
pub struct Placed { pub block: Block, pub first_line: u32, pub last_line: u32 }       // 1-based source lines
pub fn placed_blocks(source: &str) -> Vec<Placed>;
pub fn blocks(source: &str) -> Vec<Block>;                                            // placed_blocks without the lines
pub const FILE_SCHEME: &str = "kapelle-file:";
pub const TEXT_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "rs", "toml", "json", "yaml", "yml", "qml", "py", "js", "ts",
    "tsx", "jsx", "c", "h", "cpp", "hpp", "go", "java", "kt", "sh", "css", "html", "xml", "sql", "lock", "cfg", "ini", "conf",
    "log", "diff", "patch"];
```

Links, by target: `http:`, `https:`, `mailto:` keep their `href`. A target with no scheme, or with `file:`, becomes `href="kapelle-file:<target, percent-encoded except A–Z a–z 0–9 - . _ ~>"` (the reader opens it, Task 16). Any other scheme: the link's text only. Inline code is wrapped in such a file link when its whole content has no whitespace, matches `^[\w./~+-]+\.[A-Za-z0-9]{1,8}(:\d+(:\d+)?)?$`, and either contains a `/` or its extension is in `TEXT_EXTENSIONS`.

One block per top-level Markdown element. A top-level fenced or indented code block is `Code`; `lang` is the first word of the fence's info string, lower-cased, `""` when absent. Code nested in a list or quote stays inside that `Text` block as `<pre>`. `Text.html` uses only what Qt's rich text takes: `p h1…h6 ul ol li blockquote pre code b i s a br table tr th td`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn one_block_per_top_level_element() {
    let b = blocks("# Title\n\npara **bold** `code`\n\n- a\n- b\n\n```rust\nfn x() {}\n```\n\n---\ntail");
    assert_eq!(b.len(), 6);
    assert_eq!(b[0], Block::Text { html: "<h1>Title</h1>".into() });
    assert_eq!(b[1], Block::Text { html: "<p>para <b>bold</b> <code>code</code></p>".into() });
    assert!(matches!(&b[2], Block::Text { html } if html.starts_with("<ul>") && html.matches("<li>").count() == 2));
    assert_eq!(b[3], Block::Code { lang: "rust".into(), text: "fn x() {}\n".into() });
    assert_eq!(b[4], Block::Rule);
}
#[test] fn fence_info_is_reduced_to_a_language() {
    assert!(matches!(&blocks("```Rust,ignore title=x\n```")[0], Block::Code { lang, .. } if lang == "rust"));
    assert!(matches!(&blocks("```\nplain\n```")[0], Block::Code { lang, .. } if lang.is_empty()));
}
#[test] fn an_open_fence_is_already_code() {          // a reply still streaming
    assert_eq!(blocks("text\n\n```py\nprint(1"), vec![
        Block::Text { html: "<p>text</p>".into() }, Block::Code { lang: "py".into(), text: "print(1\n".into() }]);
}
#[test] fn tables_strikethrough_and_tasks() {
    let html = text_of(&blocks("| a | b |\n|---|---|\n| 1 | ~~2~~ |\n\n- [x] done\n- [ ] open"));
    assert!(html.contains("<table") && html.contains("<th>a</th>") && html.contains("<s>2</s>"));
    assert!(html.contains("☑ done") && html.contains("☐ open"));
}
#[test] fn html_is_text_and_images_are_links() {      // Review Focus 1
    let html = text_of(&blocks("<img src=\"http://x/a.png\"> <b>hi</b> <script>alert(1)</script>\n\n![alt](http://x/b.png)"));
    assert!(!html.contains("<img") && !html.contains("<script"));
    assert!(html.contains("&lt;img") && html.contains("&lt;script&gt;"));
    assert!(html.contains("<a href=\"http://x/b.png\">alt</a>"));
}
#[test] fn links_are_classified() {
    let html = text_of(&blocks("[a](https://a.b) [b](file:///etc/hosts) [c](javascript:alert(1)) [d](docs/plan.md)"));
    assert!(html.contains("<a href=\"https://a.b\">a</a>"));
    assert!(html.contains("<a href=\"kapelle-file:file%3A%2F%2F%2Fetc%2Fhosts\">b</a>"));
    assert!(html.contains("<a href=\"kapelle-file:docs%2Fplan.md\">d</a>"));
    assert!(!html.contains("javascript:") && html.contains(" c "));
}
#[test] fn inline_code_paths_are_file_links() {
    let html = text_of(&blocks("see `src/ui.rs:42` and `Cargo.toml`, not `self.items.len`, `foo.bar()` or `a b.rs`"));
    assert!(html.contains("<a href=\"kapelle-file:src%2Fui.rs%3A42\"><code>src/ui.rs:42</code></a>"));
    assert!(html.contains("<a href=\"kapelle-file:Cargo.toml\"><code>Cargo.toml</code></a>"));
    assert_eq!(html.matches("kapelle-file:").count(), 2);
}
#[test] fn blocks_know_their_source_lines() {
    let p = placed_blocks("# T\n\npara\nmore\n\n```rs\nx\n```\n");
    assert_eq!(p.iter().map(|p| (p.first_line, p.last_line)).collect::<Vec<_>>(), [(1, 1), (3, 4), (6, 8)]);
}
#[test] fn text_is_escaped() { assert_eq!(blocks("a < b & c"), vec![Block::Text { html: "<p>a &lt; b &amp; c</p>".into() }]); }
#[test] fn nested_code_stays_in_its_list() {
    let b = blocks("- item\n\n  ```sh\n  ls\n  ```");
    assert_eq!(b.len(), 1); assert!(text_of(&b).contains("<pre>ls\n</pre>"));
}
#[test] fn empty_and_whitespace_sources() { assert!(blocks("").is_empty()); assert!(blocks(" \n\n").is_empty()); }
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core markdown` → fails.
- [ ] **Step 3: Implement `blocks`** as one pass over `pulldown_cmark::Parser::new_ext` (tables, strikethrough, task lists) that tracks nesting depth and closes a block each time depth returns to zero. Write the HTML yourself (don't use pulldown's `html::push_html`: it passes raw HTML and images through). Images render as `<a href="URL">ALT or URL</a>`; links follow the rule above; lines come from `into_offset_iter()`'s byte ranges; `Event::Html` and `Event::InlineHtml` are written escaped.
- [ ] **Step 4: Run** → pass.
- [ ] **Step 5: Commit**: `Core: Markdown to blocks`.

---

### Task 5: Claude Code's JSON, translated

**Files:**
- Create: `crates/core/src/agent/mod.rs`, `crates/core/src/agent/claude/wire.rs`, `crates/core/src/agent/claude/mod.rs` (only `pub mod wire;` for now); modify `lib.rs`
- Test data: `crates/core/tests/fixtures/claude/*.ndjson` (committed; real output of 2.1.332)

**Interfaces:**
- Produces:

```rust
// agent/mod.rs
pub struct SessionSpec { pub cwd: PathBuf, pub model: String, pub options: BTreeMap<String, String>,
    pub permission_mode: PermissionMode, pub resume: Option<String>, pub new_session: Id }
pub enum TurnOutcome { Completed, Stopped, Failed(String) }
pub enum AgentEvent {
    SessionStarted { session: String },
    TurnStarted,
    ItemStarted { key: String, parent: Option<String>, body: ItemBody },
    TextDelta { key: String, delta: String },
    ItemUpdated { key: String, body: ItemBody },
    Background { running: u32 },
    TurnFinished { outcome: TurnOutcome },
    SessionMissing,
    Exited { detail: String },
}
pub enum Answer { Questions(BTreeMap<String, Vec<String>>), Allow, Deny { message: String } }
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;

// agent/claude/wire.rs
pub struct Translator { /* state */ }
impl Translator {
    pub fn new(resumed: bool) -> Translator;                        // resumed: the process was started with --resume
    pub fn feed(&mut self, line: &str) -> Vec<AgentEvent>;          // one stdout line in, events out; never panics
    pub fn interrupt_sent(&mut self);                               // the next error result means Stopped
    pub fn reply(&mut self, request: &str, answer: &Answer) -> Option<String>;  // the stdin line; None for an unknown request
}
pub fn initialize_line() -> String;
pub fn user_line(text: &str) -> String;
pub fn interrupt_line() -> String;
pub fn describe_tool(name: &str, input: &serde_json::Value) -> (ToolKind, String);
pub fn providers_from_initialize(line: &str) -> Option<(String /* account */, Vec<ModelInfo>)>;
```

Rules (each pinned by a test below):
- `system/init` → `SessionStarted` the first time its `session_id` is seen, and `TurnStarted` every time.
- `stream_event`: `content_block_start` of a `text` or `thinking` block → `ItemStarted` (key `"<api_message_id>:<index>"`, `AssistantMessage`/`Reasoning` with `streaming: true`); `text_delta`/`thinking_delta` with non-empty text → `TextDelta`. Other stream events: nothing.
- `assistant`: its one block. `text`/`thinking` → `ItemUpdated` for the oldest still-streaming item of that message id and type (`streaming: false`, the block's text), or `ItemStarted` if none was streamed. `tool_use` → `ItemStarted` (key = the tool use id, `ToolCall` `Running`, title and kind from `describe_tool`, `input` = the input pretty-printed as JSON), except `AskUserQuestion`, which starts nothing here.
- `parent_tool_use_id` on any event → that key as `parent`.
- `user` with `tool_result` blocks → `ItemUpdated` of that tool call: `Done` or `Failed` (`is_error`), `output` = the result's text (text parts joined), cut to `MAX_OUTPUT_BYTES` on a character boundary with `"\n… (truncated)"` appended; `added`/`removed` counted from `tool_use_result.structuredPatch[].lines` (`+` and `-` prefixes) when present.
- `control_request`/`can_use_tool`: `AskUserQuestion` → `ItemStarted` key `"req:<request_id>"`, `Question` `Pending`; any other tool → `Approval` `Pending` with `summary` = `describe_tool`'s title.
- `system/background_tasks_changed` → `Background { running: tasks.len() }`.
- `result`: `is_error == false` → `Completed`; an error after `interrupt_sent()` → `Stopped`; an error whose `num_turns == 0` when the session was resumed → `SessionMissing` and no `TurnFinished`; any other error → `Failed(text)` where text is `result` if non-empty, else the first of `errors`, else the `subtype`.
- A line that isn't JSON, or any unknown shape → no events.
- `reply`: `Questions` → `allow` with `updatedInput` = the request's input plus `answers`, each question's choices joined with `", "`; `Allow` → `allow` with the input unchanged; `Deny` → `deny` with the message.
- `describe_tool`: `Bash` → (`Command`, the command's first line); `Read` → (`FileRead`, `file_path`); `Edit`, `Write`, `NotebookEdit` → (`FileChange`, the path); `Grep`, `Glob` → (`Search`, `pattern`); `WebFetch` → (`Web`, `url`); `WebSearch` → (`Web`, `query`); `Agent`, `Task` → (`Subagent`, `description`); anything else → (`Other`, the tool's name).

- [ ] **Step 1: Write the failing tests** (unit tests in `wire.rs`; `fn events(fixture: &str) -> Vec<AgentEvent>` feeds every line of a fixture through one `Translator::new(false)`; `events_resumed` through `Translator::new(true)`):

```rust
#[test] fn a_plain_turn() {                           // turns.ndjson
    let e = events("turns");
    assert_eq!(count(&e, |e| matches!(e, AgentEvent::SessionStarted { .. })), 1);
    assert_eq!(count(&e, |e| matches!(e, AgentEvent::TurnStarted)), 2);
    assert_eq!(final_texts(&e), ["one", "two"]);      // AssistantMessage bodies with streaming == false, in order
    assert_eq!(count(&e, |e| matches!(e, AgentEvent::TurnFinished { outcome: TurnOutcome::Completed })), 2);
    // every TextDelta's key was started before it, and joining a key's deltas gives its final text
}
#[test] fn tool_calls_and_their_results() {           // tools.ndjson
    let tools = tool_calls(&events("tools"));         // final (ToolKind, title, status, added, removed) per key, in order
    assert_eq!(tools[0].0, ToolKind::FileChange); assert!(tools[0].1.ends_with("a.txt")); assert_eq!(tools[0].3, Some(3));
    assert_eq!(tools[1].0, ToolKind::FileRead);
    assert_eq!((tools[2].3, tools[2].4), (Some(1), Some(1)));                 // Edit: beta -> BETA
    assert_eq!(tools[3].0, ToolKind::Command);  assert_eq!(tools[3].2, ToolStatus::Done);
    assert_eq!(tools.last().unwrap().2, ToolStatus::Failed);                  // `false`
}
#[test] fn a_subagent_nests_and_runs_in_the_background() {   // subagent.ndjson
    let e = events("subagent");
    let agent = started(&e).find(|(_, _, b)| matches!(b, ItemBody::ToolCall { tool: ToolKind::Subagent, .. })).unwrap();
    assert!(started(&e).any(|(_, parent, b)| parent.as_deref() == Some(agent.0) && matches!(b, ItemBody::ToolCall { tool: ToolKind::Command, .. })));
    assert_eq!(backgrounds(&e), [1, 0]);
    assert_eq!(count(&e, |e| matches!(e, AgentEvent::TurnFinished { .. })), 2);   // the second turn Claude Code started itself
}
#[test] fn reasoning_with_no_text() {                 // thinking.ndjson
    let e = events("thinking");
    assert!(started(&e).any(|(_, _, b)| matches!(b, ItemBody::Reasoning { .. })));
    assert!(!e.iter().any(|e| matches!(e, AgentEvent::TextDelta { delta, .. } if delta.is_empty())));
}
#[test] fn a_question_and_its_answers() {             // question-multi.ndjson
    let mut t = Translator::new(false); let e = feed_all(&mut t, "question-multi");
    let (key, _, body) = started(&e).find(|(_, _, b)| matches!(b, ItemBody::Question { .. })).unwrap();
    let ItemBody::Question { request, questions, state, .. } = body else { unreachable!() };
    assert!(key.starts_with("req:")); assert_eq!(*state, RequestState::Pending);
    assert!(questions[0].multi_select); assert_eq!(questions[0].options.len(), 3);
    let line = t.reply(request, &Answer::Questions([(questions[0].question.clone(), vec!["Tea".into(), "Water".into()])].into())).unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["response"]["request_id"], request.as_str());
    assert_eq!(v["response"]["response"]["behavior"], "allow");
    assert_eq!(v["response"]["response"]["updatedInput"]["answers"][&questions[0].question], "Tea, Water");
    assert!(t.reply("nope", &Answer::Allow).is_none());
}
#[test] fn an_approval_allowed_and_denied() {         // permission-allow.ndjson
    // ItemStarted Approval { tool: "Bash", summary starts with "echo kapelle-probe", state: Pending }
    // reply(Allow): behavior "allow", updatedInput == the request's input
    // reply(Deny { message: "The user said no." }): behavior "deny", message as given
}
#[test] fn stop_is_not_an_error() {                   // interrupt.ndjson, calling interrupt_sent() before the first result line
    assert_eq!(outcomes(&e), [TurnOutcome::Stopped, TurnOutcome::Completed]);
}
#[test] fn an_error_result_without_a_stop_is_a_failure()   // same fixture, no interrupt_sent(): first outcome is Failed(_)
#[test] fn a_missing_session() {                      // missing.ndjson, translator told it resumed
    assert_eq!(events_resumed("missing"), vec![AgentEvent::SessionMissing]);
}
#[test] fn huge_output_is_cut() {                     // Review Focus 2: a synthetic tool_result of 1 MiB of "é"
    // the ItemUpdated output is <= MAX_OUTPUT_BYTES + 20 bytes, valid UTF-8, ends with "… (truncated)"
}
#[test] fn rubbish_is_ignored() {
    let mut t = Translator::new(false);
    for line in ["", "not json", "{}", "[1,2]", r#"{"type":"from_the_future","x":1}"#, r#"{"type":"assistant"}"#] {
        assert!(t.feed(line).is_empty());
    }
}
#[test] fn models_from_initialize() {                 // initialize.ndjson
    let (account, models) = providers_from_initialize(first_line("initialize")).unwrap();
    assert_eq!(account, "user@example.com");
    assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["default", "opus", "claude-fable-5-2[1m]", "sonnet", "haiku"]);
    assert_eq!(models[0].options[0].id, "effort");
    assert_eq!(models[0].options[0].values, ["low", "medium", "high", "xhigh", "max"]);
}
#[test] fn tool_titles() {
    assert_eq!(describe_tool("Bash", &json!({"command": "ls -la\necho x"})), (ToolKind::Command, "ls -la".into()));
    assert_eq!(describe_tool("Agent", &json!({"description": "Find it"})), (ToolKind::Subagent, "Find it".into()));
    assert_eq!(describe_tool("mcp__x__y", &json!({})), (ToolKind::Other, "mcp__x__y".into()));
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core wire` → fails.
- [ ] **Step 3: Implement** `agent/mod.rs`'s types and `wire.rs`. Decode with `serde_json::Value` lookups (or structs whose every field is optional), never a strict struct.
- [ ] **Step 4: Run** → pass.
- [ ] **Step 5: Commit**: `Claude: its JSON translated to agent events`.

---

### Task 6: The Claude Code process

**Files:**
- Create: `crates/core/src/agent/claude/oneoff.rs`, `crates/core/tests/fake_claude.py`, `crates/core/tests/scenarios/{turn,stop_ignored,dies,resume_missing,oneoff}.json`, `crates/core/tests/adapter.rs`
- Modify: `crates/core/src/agent/mod.rs`, `agent/claude/mod.rs`, `Cargo.toml` (add `tokio` with `rt, process, io-util, sync, time, macros`; `libc` for SIGTERM)

**Interfaces:**
- Consumes: Task 5's `Translator` and line builders.
- Produces:

```rust
// agent/mod.rs
pub enum SessionCommand { User { text: String }, Stop, Answer { request: String, answer: Answer }, Close }
pub struct SessionHandle { /* UnboundedSender<SessionCommand> */ }
impl SessionHandle { pub fn send(&self, command: SessionCommand); }     // after the process is gone: a no-op
pub struct TextRequest { pub model: String, pub instructions: String, pub input: String }
pub struct AgentError(pub String);                                       // Display, Error
pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, AgentError>> + Send>>;
pub struct Graces { pub stop: Duration, pub close: Duration }            // Default: 5 s, 5 s
pub trait Adapter: Send + Sync {
    fn provider(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn permission_modes(&self) -> Vec<PermissionMode>;
    /// Starts the process. Must be called inside a tokio runtime. `events` ends with exactly one `Exited`.
    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError>;
    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)>;               // account, models
    fn generate_text(&self, request: TextRequest) -> Reply<String>;
}
// agent/claude/mod.rs
pub struct ClaudeAdapter { /* program, env, graces */ }
impl ClaudeAdapter {
    pub fn new(program: PathBuf) -> ClaudeAdapter;                       // provider "claude", name "Claude"
    pub fn env(self, key: &str, value: &str) -> ClaudeAdapter;           // extra environment for the child
    pub fn graces(self, graces: Graces) -> ClaudeAdapter;
}
```

Command lines (exact):
- session: `-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --permission-prompt-tool stdio --permission-mode <bypassPermissions|acceptEdits|manual> --model <model> [--effort <options["effort"]>] (--resume <id> | --session-id <new_session>)`, cwd = `spec.cwd`; first stdin line `initialize_line()`.
- describe: the same without `--resume`/`--session-id`, with `--permission-mode manual --model default`, in a temporary folder; send `initialize_line()`, read until the `control_response`, close stdin.
- text: `-p --model <model> --output-format json --tools "" --system-prompt <instructions> --no-session-persistence --strict-mcp-config --setting-sources ""`, in a temporary folder, `input` on stdin; the answer is the JSON's `result`; `is_error` or a non-zero exit is an `AgentError` carrying stderr's last line.

Behaviour: stdout is read line by line with no length limit. `Stop` → `interrupt_line()` and `interrupt_sent()`; if no `TurnFinished` comes within `graces.stop`, close. `Close` (and a dropped handle) → close stdin; after `graces.close` SIGTERM; after another `graces.close` SIGKILL. When the process ends: `Exited { detail }` with stderr's last 5 lines. A spawn failure is the `Err` of `start`.

**`fake_claude.py`** (executable, `#!/usr/bin/env python3`): reads the JSON file named by `$FAKE_CLAUDE_SCENARIO`. The file is an object with step lists under `"default"`, optionally `"resume"` (used when argv has `--resume`) and `"oneoff"` (used when argv has `--output-format json`). Steps, run in order:
`{"expect": {…}}` wait for a stdin line whose JSON contains this object (deep subset); `{"send": {…}}` print it as a line; `{"replay": "turns", "until": {…}}` print the next lines of `fixtures/claude/turns.ndjson` up to and including the first that contains `until` (a cursor per fixture; no `until` = to the end); `{"sleep_ms": n}`; `{"stdout": "raw text"}`; `{"exit": code, "stderr": "…"}`; `{"ignore_stdin": true}` stop reading stdin (to act hung). After the last step it exits 0 once stdin closes. When `$FAKE_CLAUDE_LOG` is set it appends `{"argv": […], "cwd": "…"}` at start and `{"stdin": <parsed line>}` per line read.

- [ ] **Step 1: Write the fake and the scenarios.** `turn.json`: default = expect `{"request":{"subtype":"initialize"}}`, replay `turns` until `{"type":"control_response"}`, expect `{"type":"user"}`, replay `turns` until `{"type":"result"}`, expect `{"type":"user"}`, replay `turns` until `{"type":"result"}`. `stop_ignored.json`: after the first `user`, send an `init` and one tool call from `interrupt`, then `ignore_stdin` and `sleep_ms: 60000`. `dies.json`: after the first `user`, replay `turns` up to its first `content_block_delta`, then `{"exit": 3, "stderr": "boom"}`. `resume_missing.json`: `"resume"` = replay `missing`, `{"exit": 1, "stderr": "No conversation found with session ID: x"}`; `"default"` as in `turn.json`. `oneoff.json`: `"oneoff"` = `{"stdout": "{\"type\":\"result\",\"is_error\":false,\"result\":\"Member list jumps\",\"total_cost_usd\":0.0003}\n"}`; `"default"` = the initialize reply from `initialize`.
- [ ] **Step 2: Write the failing tests** (`tests/adapter.rs`, `#[tokio::test]`; `fn adapter(scenario) -> (ClaudeAdapter, PathBuf /* log */)` sets both env vars and `Graces { stop: 200 ms, close: 200 ms }`; `collect(rx, until)` gathers events with a 10 s timeout):

```rust
#[tokio::test] async fn two_turns_on_one_process() {
    // start(spec with model "haiku", options {"effort": "low"}, FullAccess, resume None), User "a", wait TurnFinished,
    // User "b", wait TurnFinished, Close, wait Exited.
    // log: exactly one argv; it contains ["--model","haiku"], ["--effort","low"], ["--permission-mode","bypassPermissions"],
    //      ["--session-id", spec.new_session.to_string()] and "--permission-prompt-tool"; cwd == spec.cwd;
    //      stdin lines: initialize first, then two "user" lines with the texts "a" and "b".
    // events: final texts ["one","two"]; last event is Exited.
}
#[tokio::test] async fn resume_passes_the_session()          // resume Some("abc") -> argv has ["--resume","abc"], no "--session-id"
#[tokio::test] async fn permission_modes_map_to_flags()      // AcceptEdits -> "acceptEdits", Ask -> "manual"
#[tokio::test] async fn a_stop_that_is_ignored_ends_the_process() {   // stop_ignored.json
    // Stop -> stdin got an "interrupt" control request; within 2 s: Exited (stop grace, then close graces)
}
#[tokio::test] async fn a_process_that_dies_says_why()       // dies.json -> last event Exited { detail contains "boom" }, no TurnFinished
#[tokio::test] async fn a_missing_session_is_reported()      // resume_missing.json with resume Some -> SessionMissing, then Exited
#[tokio::test] async fn a_program_that_is_not_there()        // ClaudeAdapter::new("/nonexistent/claude").start(..) is Err, message names the path
#[tokio::test] async fn a_line_of_any_length() {             // Review Focus 2: scenario sends one 5 MiB tool_result line
    // ItemUpdated arrives with the cut output; the adapter didn't stall or panic
}
#[tokio::test] async fn describe_lists_models_without_a_prompt() {    // oneoff.json
    // describe() -> ("user@example.com", 5 models); the log shows no "user" line on stdin
}
#[tokio::test] async fn one_off_text() {                              // oneoff.json
    // generate_text(model "haiku", instructions "I", input "the text") -> "Member list jumps"
    // argv has "--no-session-persistence", ["--tools",""], ["--system-prompt","I"], ["--setting-sources",""]; cwd is not the repo
}
```

- [ ] **Step 3: Run** `cargo test -p kapelle-core --test adapter` → fails.
- [ ] **Step 4: Implement** the trait, `ClaudeAdapter` (one spawned task per session that selects over stdout lines, `SessionCommand`s and the grace deadlines) and `oneoff.rs`.
- [ ] **Step 5: Run** → pass. Run it three times in a row (`for i in 1 2 3; do cargo test -p kapelle-core --test adapter || break; done`) → no flakes.
- [ ] **Step 6: Commit**: `Claude: the process, stop, close and the one-off runs`.

---

### Task 7: The service: projects, threads, one turn end to end

**Files:**
- Create: `crates/core/src/service/mod.rs`, `service/turns.rs`, `crates/core/tests/common/mod.rs`, `crates/core/tests/service_turns.rs`; modify `lib.rs`

**Interfaces:**
- Consumes: `Store`, `Config`, `Paths`, `Adapter`, `Command`, `Event`.
- Produces:

```rust
pub trait Clock: Send + Sync { fn now(&self) -> Ts; }
pub struct SystemClock;
pub struct Timings { pub flush: Duration, pub persist: Duration, pub idle_close: Option<Duration> }   // Default: 50 ms, 2 s, None (= config's minutes)
pub struct ServiceConfig { pub paths: Paths, pub adapters: Vec<Arc<dyn Adapter>>, pub clock: Arc<dyn Clock>, pub timings: Timings }
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;
pub struct Handle { /* sender, thread */ }
impl Handle { pub fn send(&self, command: Command); }      // Drop: sends Shutdown and joins the thread
pub fn spawn(config: ServiceConfig, sink: EventSink) -> Result<Handle, String>;   // thread "kapelle-service", current-thread tokio
```

`tests/common/mod.rs` — `Harness`: a temp dir for data, config and one project folder; `OffsetClock` (system time plus an adjustable offset); a `ClaudeAdapter` on `fake_claude.py` with a given scenario and 200 ms graces; `Timings { flush: 20 ms, persist: 100 ms, idle_close: Some(300 ms) }`; `send(cmd)`; `wait(|&Event| -> bool) -> Event` (5 s timeout, panics with the events seen so far); `sidebar() -> (Vec<Project>, Vec<ThreadView>)` = the latest `Sidebar` event; `wait_thread(id, |&ThreadView| -> bool) -> ThreadView` waits for a `Sidebar` in which that thread satisfies the check; `log()` = the fake's log lines; `restart()` = shut down and spawn again on the same folders; `project() -> Id` (added in `new`).

Behaviour for this task:
- At start: open the store, load the config, `hold_all_queued()`, emit `Providers` from the cache, `Settings`, `Sidebar`; then ask every adapter to `describe()` in the background and emit `Providers` again (an adapter that fails is listed with `available: false` and `problem` = "Kapelle looked for `claude` on PATH and didn't find it." for a missing program, else the error text), saving the result to the cache.
- `AddProject`: the path must be an existing folder (else `Problem`); title = the folder's name; `machine` = `store.machine()`; a path already added is not added twice (its project is just touched). `RenameProject`, `RemoveProject` (closes any session of its threads first). Every change emits `Sidebar`.
- `Send` to an unknown thread id creates it: title `first_line_title(text)`, `FirstLine`, `provider = model.provider`. If the project's folder isn't a directory: `SendFailed { message: "The project's folder is missing: <path>" }`, nothing created or stored (Review Focus 3). Otherwise: append the `UserMessage` item, start a session if none is alive (`resume` = the thread's stored session), send the text; set `last_activity_at` and the project's `last_used_at`. A `start` error: `SendFailed` with "Couldn't start Claude Code: <error>. Run `claude` in a terminal to fix this.", and the user item is removed again.
- Agent events: `SessionStarted` stores the session id. `ItemStarted` appends an item (the key → `Id` map is per session; `parent` resolved through it). `TextDelta` appends to the item in memory. `ItemUpdated` replaces the body. `TurnFinished`: every item still `streaming` gets `streaming: false`; `Failed(m)` appends `Error { message: m }` and marks the thread failed; `Stopped` appends `Notice { text: "Stopped." }`. A new `Send` clears failed.
- For the open thread only: `ItemAdded`, `ItemChanged`, and `TextAppended` carrying everything gathered since the last flush, at most once per `timings.flush`. Streaming items are written to the store when they finish and every `timings.persist` while they change.
- `OpenThread` → `ThreadOpened` with the stored items (in-memory text included) and queue. `CloseThread` → no more item events.
- A thread is working while its turn runs (from `Send` until `TurnFinished`/`Exited`); `Sidebar` is emitted on each change of any thread's state.

- [ ] **Step 1: Write the harness and the failing tests** (`tests/service_turns.rs`, plain `#[test]`s; scenario `turn.json`):

```rust
#[test] fn adding_projects() {
    // AddProject(dir) twice -> one project titled after the folder; AddProject("/nonexistent") -> Event::Problem
}
#[test] fn a_first_message_makes_a_thread_and_streams_a_reply() {
    let h = Harness::new("turn"); let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "fix the list\nplease"));
    let done = h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "one")));
    let thread = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(thread.thread.title, "fix the list"); assert_eq!(thread.thread.title_source, TitleSource::FirstLine);
    assert!(thread.thread.session.is_some());
    // before `done`, in order: ItemAdded(UserMessage "fix the list\nplease"), a Sidebar with this thread Working,
    // ItemAdded(AssistantMessage streaming), >= 1 TextAppended whose deltas join to "one"
}
#[test] fn text_is_flushed_in_batches() {
    // a scenario sending 200 one-character deltas 1 ms apart: TextAppended events <= 15, joined text has all 200 characters
}
#[test] fn history_survives_a_restart() {
    // after the turn: h.restart(); OpenThread -> ThreadOpened whose items are [UserMessage, AssistantMessage "one" not streaming]
}
#[test] fn only_the_open_thread_gets_item_events() {
    // no OpenThread: Send -> Sidebar events arrive, no ItemAdded/TextAppended; OpenThread afterwards -> ThreadOpened has the items
}
#[test] fn a_missing_folder_fails_the_send_and_keeps_the_text() {     // Review Focus 3
    // delete the project's folder; Send -> SendFailed { text: the same text, message contains "folder is missing" };
    // sidebar has no thread; the fake's log is empty
}
#[test] fn a_claude_that_is_not_there() {
    // adapter on "/nonexistent/claude": the second Providers event has available == false and the PATH sentence;
    // Send -> SendFailed containing "Couldn't start Claude Code"; no thread items remain
}
#[test] fn providers_are_listed_and_cached() {        // oneoff.json
    // Providers with 5 models; after restart() the first Providers event already has them
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_turns` → fails.
- [ ] **Step 3: Implement** `service/mod.rs` (the loop: one `select!` over commands, a single `(Id, AgentEvent)` channel fed by a forwarding task per session, and one `sleep_until(next_deadline)`) and `service/turns.rs`.
- [ ] **Step 4: Run** → pass, three times in a row.
- [ ] **Step 5: Commit**: `Service: projects, threads and a turn end to end`.

---

### Task 8: The service: session lifetime, stop, failures

**Files:**
- Create: `crates/core/src/service/lifetime.rs`, `crates/core/tests/service_lifetime.rs`; modify `service/mod.rs`, `service/turns.rs`

**Interfaces:**
- Consumes: Task 7's service and harness.
- Produces: no new public API; `ThreadView.failed` and the notices below.

Behaviour:
- **Idle close:** a session with no turn running, no background task, no pending request and no unheld queued message is sent `Close` once `idle_close` (config minutes, or `Timings.idle_close`) has passed since it last did anything. The next `Send` starts one with `resume`.
- **Background:** `Background { running }` is kept per session; a thread with `running > 0` is working, and its session is not idle-closed.
- **Turns Claude Code starts itself:** `TurnStarted` with no turn running (after a background task) marks the turn running.
- **Stop:** `Command::Stop` → `SessionCommand::Stop`. If `Background.running > 0` still holds when that turn finishes as `Stopped`, the session is closed too.
- **Lost session:** `SessionMissing` → the thread's session is cleared, `Notice` with the exact text from Global Constraints is appended *before* the pending user message's reply (i.e. right after the user item), a fresh session is started (no `resume`) and the same user text is sent again.
- **Process gone while a turn runs** (`Exited` without `TurnFinished`): streaming items finish, pending requests become `Cancelled`, `Error { message: "Claude Code stopped unexpectedly: <detail>" }` is appended (just "Claude Code stopped unexpectedly." when detail is empty), the thread is failed and no longer working.
- **Shutdown:** every working thread gets `Notice { text: "Stopped because Kapelle quit." }`, every session is closed, and the service thread ends only after all have exited (bounded by the graces).
- **Deleting** a thread or project closes its sessions first.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn an_idle_session_is_closed_and_resumed() {              // turn.json
    // one turn; wait > 300 ms; the fake's log shows stdin closed / process exited (a second argv appears only after:)
    // Send again -> log has a 2nd argv containing ["--resume", <the stored session>]; the reply arrives
}
#[test] fn a_background_task_keeps_the_thread_working() {
    // scenario replaying subagent.ndjson up to its first result, sleeping 600 ms, then replaying the rest:
    // between the two results the sidebar shows Working and no Close was sent (one argv only);
    // after the second result the thread is Active and items include a Subagent tool call with a child Command call
}
#[test] fn stop_adds_a_notice_and_keeps_the_session() {           // scenario: on the interrupt request, replay interrupt.ndjson's tail
    // Stop -> Notice "Stopped."; no Error item; thread Active, not failed; Send again works on the same argv
}
#[test] fn an_ignored_stop_still_ends_the_turn() {                // stop_ignored.json
    // Stop -> within 2 s the thread is not working; items end with an Error "Claude Code stopped unexpectedly…"
}
#[test] fn a_lost_session_starts_fresh_with_the_notice() {        // resume_missing.json, thread stored with session "gone"
    // Send -> items: […, UserMessage, Notice(exact text), AssistantMessage "one"]; two argvs: the first with --resume gone,
    // the second with --session-id; the thread's stored session is the new one
}
#[test] fn a_dying_process_fails_the_thread() {                   // dies.json
    // thread: not working, failed == true; last item Error containing "boom"; the streamed item has streaming == false
    // a further Send clears failed
}
#[test] fn quitting_stops_working_threads() {
    // during a turn (scenario sleeps): drop the Harness' handle; reopen the store: last item is Notice "Stopped because Kapelle quit."
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_lifetime` → fails.
- [ ] **Step 3: Implement** `lifetime.rs` and wire it into the loop's deadline computation.
- [ ] **Step 4: Run** → pass, three times in a row; `cargo test -p kapelle-core` → all pass.
- [ ] **Step 5: Commit**: `Service: session lifetime, stop and failures`.

---

### Task 9: The service: the three states and the queue

**Files:**
- Create: `crates/core/src/service/queue.rs`, `crates/core/tests/service_queue.rs`; modify `service/mod.rs`, `service/turns.rs`

**Interfaces:**
- Consumes: Tasks 7–8.
- Produces: the behaviour of `Settle`, `Unsettle`, `SendQueuedNow`, `RemoveQueued`, `QueueChanged`, and `ThreadView.state`.

Behaviour:
- `ThreadView.state` = `thread_state(thread, working, clock.now(), config.auto_settle_days)`, computed whenever a `Sidebar` is built. The loop's deadline includes the earliest moment any Active thread turns Settled; reaching it emits `Sidebar`.
- `Settle` sets `settled_at = now` (ignored while the thread is working). `Unsettle` clears it and sets `unsettled_at = now`. A `Send` to a Settled thread un-settles it the same way first.
- `Send` while the thread's turn is running (from the moment the first `Send` was accepted, before any agent event) stores a `QueuedMessage` (`held: false`) and emits `QueueChanged`; no item is appended yet.
- `TurnFinished { Completed }`: the oldest unheld queued message is removed from the queue, appended as a `UserMessage` item and sent as the next turn.
- `TurnFinished { Stopped | Failed }`, `Exited` during a turn, and service start: every queued message of that thread becomes `held`.
- `SendQueuedNow` (only when no turn is running; otherwise ignored): that message is sent as a turn now; the others stay as they are. `RemoveQueued` deletes one.
- With held messages in the queue and no turn running, a new `Send` goes straight to the agent; the held ones stay held.
- Queued messages count as activity only when sent.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn settle_and_unsettle() {
    // after a turn: Settle -> Settled; Unsettle -> Active with unsettled_at set; Settle; Send -> Active again, reply arrives
}
#[test] fn settle_is_ignored_while_working()
#[test] fn threads_settle_after_seven_days() {
    // one turn; clock.advance(7 days - 300 ms); RefreshProviders (any command recomputes the deadline);
    // still Active now; within 1 s a Sidebar shows it Settled, with no further command
}
#[test] fn a_second_message_waits_its_turn() {                    // Review Focus 4; turn.json
    // new thread: Send "a" then Send "b" immediately -> exactly one argv; QueueChanged with ["b"] (held false);
    // then QueueChanged []; items end [User "a", Assistant "one", User "b", Assistant "two"]
}
#[test] fn a_stop_holds_the_queue() {
    // Send "a", Send "b", Stop -> queue ["b"] held; nothing sent for "b" (log has one user line)
    // SendQueuedNow -> "b" is sent; queue empty
}
#[test] fn a_held_message_can_be_removed()            // RemoveQueued -> QueueChanged []
#[test] fn the_queue_survives_a_restart_held() {
    // Send "a", Send "b" (queued), restart() mid-turn -> ThreadOpened.queue == ["b"] with held == true
}
#[test] fn a_new_message_passes_held_ones()           // held ["b"], idle: Send "c" -> user line "c" sent; queue still ["b"] held
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_queue` → fails.
- [ ] **Step 3: Implement** `queue.rs`.
- [ ] **Step 4: Run** → pass, three times; whole core suite passes.
- [ ] **Step 5: Commit**: `Service: working, active, settled and the message queue`.

---

### Task 10: The service: answers, options and titles

**Files:**
- Create: `crates/core/src/service/titles.rs`, `crates/core/tests/service_requests.rs`, scenarios `question.json`, `approval.json`, `title_bad.json`; modify `service/mod.rs`, `service/turns.rs`, `service/lifetime.rs`

**Interfaces:**
- Consumes: Tasks 7–9; `Adapter::generate_text`.
- Produces:

```rust
// service/titles.rs
pub const TITLE_INSTRUCTIONS: &str = "Write a title of at most six words for the conversation below. Reply with the title only: no quotes, no full stop.";
pub fn clean_title(raw: &str) -> Option<String>;
pub fn title_input(items: &[Item]) -> String;
```

Behaviour:
- A `Question` or `Approval` item that is `Pending` makes the thread working with `needs_user: true`.
- `AnswerQuestion` (item must be a pending `Question`): `SessionCommand::Answer { request, Questions(answers) }`; the item becomes `Answered` with the answers. `AnswerApproval`: `Allow` → `Allowed`; deny → `Deny { message: "The user said no." }` → `Denied`. Anything else (unknown item, not pending, no live session) is ignored.
- When a turn finishes or the process exits, items still `Pending` become `Cancelled`.
- `SetThreadOptions` stores the model and permission mode on the thread. If they differ from what the live session was started with, the session is closed before the next message is sent, and the next one starts with the new flags and `resume`. Nothing is restarted in the middle of a turn. A provider change on a thread that already has a session is ignored.
- `Send`'s own `model` and `permission_mode` are applied through the same path.
- Titles: after a new thread's first `Send` is accepted, if `config.title_model` is set, call `generate_text { model, instructions: TITLE_INSTRUCTIONS, input: the first message }` on the adapter whose `provider()` matches. On `Ok(raw)` with `clean_title(raw) == Some(t)`, and only if the thread still exists and its `title_source != Manual`: title `t`, `Generated`, `Sidebar`. Errors are logged at `warn` and change nothing.
- `RegenerateTitle`: the same call with `input: title_input(items)`; its result replaces the title whatever the source.
- `RenameThread`: a title that is empty after trimming is ignored; otherwise set, `Manual`.
- `SetTitleModel` saves the config and emits `Settings`.
- `clean_title`: first non-empty line; surrounding quotes, backticks, `*`, `_`, `#` and spaces trimmed; a trailing `.` removed; cut at 60 characters; `None` if nothing is left.
- `title_input`: user messages and, per turn, the last assistant message before the next user message, as `"User: …"` / `"Assistant: …"` paragraphs; if longer than 4 000 characters, whole paragraphs are dropped from the start until it fits (a single paragraph longer than that is cut at 4 000).

- [ ] **Step 1: Write the failing tests:**

```rust
// titles.rs unit tests                                            // Review Focus 5
#[test] fn titles_are_cleaned() {
    assert_eq!(clean_title("\"Member list jumps.\"\n\nHope that helps!"), Some("Member list jumps".into()));
    assert_eq!(clean_title("## **Fix paging**"), Some("Fix paging".into()));
    assert_eq!(clean_title(&"x".repeat(200)).unwrap().chars().count(), 60);
    assert_eq!(clean_title("  \n\"\"\n"), None);
}
#[test] fn title_input_keeps_the_newest_and_fits() {
    // 3 turns of short messages -> "User: …\n\nAssistant: …" x3, tool calls and reasoning left out
    // 50 turns of 500 characters -> <= 4000 characters, ends with the last assistant message, starts at a paragraph start
}
// service_requests.rs
#[test] fn a_question_is_answered_in_the_chat() {                 // question.json: replays question-multi up to the request,
                                                                  // expects the control_response, replays the rest
    // thread Working with needs_user; item Question Pending;
    // AnswerQuestion { answers: {q: ["Tea","Water"]} } -> stdin got answers[q] == "Tea, Water";
    // ItemChanged: Answered with those answers; the turn completes; needs_user false
}
#[test] fn an_approval_is_allowed_or_denied()                     // approval.json twice: allow -> Allowed; deny -> Denied, stdin message "The user said no."
#[test] fn stopping_cancels_a_pending_question()                  // Stop while Pending -> item Cancelled
#[test] fn answering_twice_or_the_wrong_item_does_nothing()
#[test] fn new_options_restart_the_session_on_the_next_message() {
    // one turn on model "default"; SetThreadOptions { model: "haiku", effort "low", AcceptEdits }; Send ->
    // second argv has ["--model","haiku"], ["--effort","low"], ["--permission-mode","acceptEdits"], ["--resume", session]
}
#[test] fn the_same_options_do_not_restart()                      // SetThreadOptions with unchanged values; Send -> still one argv
#[test] fn a_new_thread_gets_a_generated_title() {                // oneoff.json + a default turn
    // Sidebar first shows the first-line title (FirstLine), then "Member list jumps" (Generated);
    // the one-off argv has ["--model","haiku"]; its stdin was the first message
}
#[test] fn a_hand_edited_title_is_not_replaced() {                // one-off run sleeps 300 ms; RenameThread "Mine" meanwhile
    // final title "Mine", Manual
}
#[test] fn regenerate_replaces_even_a_hand_edited_title()
#[test] fn a_useless_title_answer_changes_nothing()               // title_bad.json: result "\"\"\n" -> title stays the first line
#[test] fn titles_can_be_turned_off()                             // SetTitleModel { model: None } -> Settings event; a new thread makes no one-off argv
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core titles` and `--test service_requests` → fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → pass, three times; whole core suite passes.
- [ ] **Step 5: Commit**: `Service: answers, thread options and generated titles`.

---

### Task 11: What the window shows: chat rows and sidebar rows

**Files:**
- Create: `crates/core/src/view.rs`; modify `lib.rs`

**Interfaces:**
- Consumes: `markdown::blocks`, the model types, `ThreadView`.
- Produces (pure; no Qt):

```rust
pub enum RowKind { Speaker, Text, Code, Rule, Thinking, Tool, Detail, Question, Approval, Error, Notice, Queued }
pub struct ChatRow {                       // Clone, PartialEq, Debug, Default
    pub id: String,                        // "<item id>:<n>"; stable while the item's earlier rows don't change count
    pub item: String,                      // the item's (or queued message's) id
    pub kind: RowKind,
    pub depth: u32,                        // 0, or 1+ inside an open subagent
    pub text: String,                      // Speaker: the name; Text: html; Code/Detail: plain text; Error/Notice/Queued: the text
    pub lang: String,                      // Code
    pub title: String,                     // Tool: its title; Detail: "Input" or "Output"; Approval: the tool
    pub status: String,                    // Tool: running|done|failed; Question/Approval: the state; Queued: held|queued
    pub tool: String,                      // Tool: command|fileRead|fileChange|search|web|subagent|other
    pub added: i32, pub removed: i32,      // Tool: -1 when unknown
    pub openable: bool, pub open: bool,    // Thinking, Tool
    pub hidden_lines: u32,                 // Detail: lines cut off (0 = all shown)
    pub streaming: bool,                   // the last Text/Code row of a streaming message
    pub data: serde_json::Value,           // Question: {questions, answers}; otherwise Null
}
pub enum RowOp { Set(usize, ChatRow), Insert(usize, ChatRow), Remove(usize) }
pub struct ChatView { /* items, their rows, open and expanded sets */ }
impl ChatView {
    pub fn new(speaker: &str) -> ChatView;                                  // the provider's name for assistant messages
    pub fn open(speaker: &str, items: Vec<Item>, queue: Vec<QueuedMessage>) -> ChatView;
    pub fn rows(&self) -> Vec<ChatRow>;
    pub fn item_added(&mut self, item: Item) -> Vec<RowOp>;
    pub fn item_changed(&mut self, item: Item) -> Vec<RowOp>;
    pub fn text_appended(&mut self, item: Id, delta: &str) -> Vec<RowOp>;
    pub fn queue_changed(&mut self, queue: Vec<QueuedMessage>) -> Vec<RowOp>;
    pub fn toggle(&mut self, item: Id) -> Vec<RowOp>;                       // open or close a Tool or Thinking row
    pub fn show_all(&mut self, item: Id) -> Vec<RowOp>;                     // lift the 40-line cut on that tool's output
    pub fn markdown_of(&self, item: Id) -> Option<String>;                  // for "Copy message"
}
pub const OUTPUT_LINES: usize = 40;

pub enum SideKind { WorkingHeader, Working, Project, Thread, SettledHeader, Settled }
pub struct SideRow { pub id: String, pub kind: SideKind, pub project: String, pub thread: String, pub title: String,
    pub needs_user: bool, pub failed: bool, pub count: u32, pub open: bool }
pub struct Folds { pub closed_projects: BTreeSet<Id>, pub open_settled: BTreeSet<Id> }     // Default, serde
pub fn sidebar(projects: &[Project], threads: &[ThreadView], folds: &Folds) -> Vec<SideRow>;
```

Row rules:
- Items with a `parent` appear only under their parent `Tool` row when it is open, at `depth + 1`.
- User message: a `Speaker` row ("You"), then its Markdown blocks as `Text`/`Code`/`Rule` rows. Assistant message: a `Speaker` row (the provider's name) unless the previous row at that depth belongs to an assistant message, reasoning or tool call (so a run of agent output has one header); then its blocks.
- Reasoning: one `Thinking` row; `openable` only when its text isn't empty; open → a `Detail` row with the text.
- Tool call: one `Tool` row; `openable` when it has input, output or children. Open → `Detail` "Input" (if any), `Detail` "Output" (if any; cut to `OUTPUT_LINES` lines with `hidden_lines` set, unless `show_all` was called), then its children.
- Question, Approval, Error, Notice: one row each. Queued messages: one `Queued` row each, after all items.
- Every operation returns the smallest edit: rows of untouched items are never in the ops. `text_appended` re-parses only that item.

Sidebar rules:
- If any thread is Working: `WorkingHeader`, then those threads (`Working`), `needs_user` ones first, then by `last_activity_at` descending. Working threads don't appear under their project.
- Projects by `last_used_at` descending (`Project`, `open` unless folded). Under an open project: its Active threads by `last_activity_at` descending (`Thread`); then, if it has Settled threads, `SettledHeader` (`title` "Settled", `count`, `open` per `folds`) and, when open, those threads (`Settled`).

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn a_conversation_becomes_rows() {
    // [User "hi", Reasoning "", Tool(Command "ls", output "a"), Assistant "ok\n\n```rs\nx\n```"] ->
    // kinds: [Speaker "You", Text, Speaker "Claude", Thinking(openable false), Tool, Text, Code(lang "rs")]
}
#[test] fn streaming_touches_only_the_last_row() {
    let mut v = ChatView::open("Claude", long_thread(200), vec![]);     // ends with a streaming assistant message
    let before = v.rows().len();
    let ops = v.text_appended(LAST, " more");
    assert!(matches!(ops.as_slice(), [RowOp::Set(i, row)] if *i == before - 1 && row.streaming));
    let ops = v.text_appended(LAST, "\n\n```py\nprint(1");              // a new block starts
    assert!(matches!(ops.as_slice(), [RowOp::Set(..), RowOp::Insert(i, row)] if *i == before && row.kind == RowKind::Code));
}
#[test] fn ops_replayed_on_the_old_rows_give_the_new_rows() {
    // property-style: for a scripted sequence of item_added / item_changed / text_appended / toggle / show_all /
    // queue_changed on a mixed thread, applying each returned Vec<RowOp> to a Vec<ChatRow> copy always equals v.rows()
}
#[test] fn a_tool_row_opens_to_input_output_and_children() {
    // Subagent tool with 2 child items and a 100-line output: closed -> 1 row; toggle -> Detail "Input",
    // Detail "Output" (40 lines, hidden_lines 60), 2 children at depth 1; show_all -> Output has 100 lines, hidden_lines 0;
    // toggle again -> 1 row
}
#[test] fn consecutive_agent_output_has_one_speaker_row()
#[test] fn queued_rows_come_last_and_say_held()
#[test] fn copy_gives_the_markdown_source()            // markdown_of(assistant item) == its text
#[test] fn the_sidebar_order() {
    // 2 projects (B used last), threads: one Working (needs_user) in A, one Working in B, Active x2 and Settled x3 in A ->
    // [WorkingHeader, Working(A, needs_user), Working(B), Project B, Project A, Thread (newest), Thread, SettledHeader(count 3, open false)]
    // with open_settled {A}: + 3 Settled rows; with closed_projects {A}: nothing under Project A
}
#[test] fn no_working_section_when_nothing_works()
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core view` → fails.
- [ ] **Step 3: Implement.** Keep, per top-level item, its cached rows; an operation recomputes that item's rows (plus the following item's if its `Speaker` row depends on it), diffs old against new by common prefix and suffix, and offsets the indices by the row counts before it.
- [ ] **Step 4: Run** → pass.
- [ ] **Step 5: Commit**: `Core: chat rows, their diffs and the sidebar's order`.

---

### Task 12: The window's backend and the sidebar

**Files:**
- Create: `crates/core/src/demo.rs`, `crates/app/src/ui.rs`, `crates/app/src/instance.rs` (qtcord's, with the name prefix `kapelle`), `crates/app/src/qml/Sidebar.qml`, `tools/shot.sh`; modify `main.rs`, `Main.qml`, `crates/core/src/lib.rs`, `crates/app/Cargo.toml` (`serde_json`, `tokio` as core needs)

**Interfaces:**
- Consumes: `kapelle_core::{service, view, protocol, config, agent::claude::ClaudeAdapter}`. qtcord's patterns: `src/ui.rs` `vec_model!`/`sync_model` (lines ~390–470), `Pump` and the `deliver` closure (~1131–1165, ~2225–2260), `Backend` as the QML singleton; `src/main.rs` for arguments and the single instance.
- Produces: `kapelle_core::demo::seed(store: &Store, now: Ts, items: usize) -> StoreResult<(Id, Id)>` (one project "demo" at the temp dir's path and one thread of `items` items cycling through every `ItemBody` kind, with fixed text, plus two older threads, one of them settled); `kapelle --seed-demo [N]` (hidden; seeds the chosen profile with `N` items, default 40, and exits); and the environment variable `KAPELLE_SHOT=<file.png>`: the newest thread is opened, and 3 s after start the window is grabbed to that file (`grabToImage` on the window's content item, as qtcord's `screenshotPath` does) and Kapelle quits. `tools/shot.sh OUT.png [N]` seeds a throwaway profile and takes that picture under the fake claude.
- Produces, for QML (`import kapelle`; singleton `Backend`):

| Member | Kind | Meaning |
|---|---|---|
| `Backend.sidebar` | list model of `SideRow` (roles = its fields, camelCase; `kind` as a lower-camel string) | |
| `Backend.chat` | list model of `ChatRow` (same convention; `data` as a JS value) | |
| `Backend.session` | object | properties below, each with a notify signal |
| `session.threadId`, `threadTitle`, `threadState` (`""`, `working`, `active`, `settled`), `threadProject`, `threadNeedsUser`, `threadIsNew` | | the open thread |
| `session.providers` | JS value | `ProviderInfo[]` as sent |
| `session.model` (JS `ModelChoice`), `session.permissionMode` (string) | | the open thread's picks, or the defaults for a new one |
| `session.titleModel` | JS value or null | |
| `session.workingCount` | int | threads Working now |
| `session.problem` | string | start errors; `""` when fine |
| `addProject(url)`, `renameProject(id, title)`, `removeProject(id)` | slots | |
| `openThread(id)`, `newThread(projectId)`, `closeThread()` | slots | `newThread` opens an empty chat with a fresh id; nothing is sent until `send` |
| `send(text)`, `stop()` | slots | on the open thread |
| `settle(id)`, `unsettle(id)`, `renameThread(id, title)`, `regenerateTitle(id)`, `deleteThread(id)` | slots | |
| `toggleFold(rowId)` | slot | a project or a "Settled" header |
| `toggleRow(itemId)`, `showAll(itemId)`, `copyMessage(itemId)` | slots | chat rows; copy puts the Markdown on the clipboard |
| `answerQuestion(itemId, answers)`, `answerApproval(itemId, allow)` | slots | `answers`: JS object question → array of strings |
| `setModel(choice)`, `setPermissionMode(mode)` | slots | stored on the open thread (`SetThreadOptions`) or kept for the new one |
| `sendQueuedNow(id)`, `removeQueued(id)`, `takeQueued(id)` | slots | `takeQueued` removes it and returns its text (for "Edit") |
| `setTitleModel(choiceOrNull)` | slot | |
| `quit()` | slot | shuts the service down, then quits the application |
| `sendFailed(text, message)` | signal | |

- [ ] **Step 1: `demo.rs` with its test** (`seed` 500 items into a temp store → `items(thread).len() == 500`, every `ItemBody` kind present, `threads().len() == 3`), run it red then green.
- [ ] **Step 1b: `main.rs` arguments**: `--profile <name>` (default `default`), `--claude <path>` (overrides the config's path for this run), `-h/--help`. Build `Paths`, claim the single instance for the data dir (qtcord's `instance::claim`; a second start makes the first one's window raise itself, `raise()` and `requestActivate()` as in qtcord's `Main.qml`, and exits 0), stash a `ServiceConfig` for the backend (`ClaudeAdapter::new(claude path or "claude")`, `SystemClock`, default `Timings`).
- [ ] **Step 2: `ui.rs`.** `Backend` builds the models and `Session`, spawns the service with a sink that pushes into the `Pump`'s queue (qtcord's panic-safe `deliver`). For `Event::ThreadOpened` the sink itself builds the `ChatView` (`ChatView::open`) before queueing, so parsing happens on the service thread. `Pump` applies: `Sidebar` → `view::sidebar` + `sync_model`, and refreshes the open thread's properties; chat events → the matching `ChatView` method, then each `RowOp` onto the chat model (`set`/`insert`/`remove`); `Providers`, `Settings`, `Problem` → properties; `SendFailed` → the signal. Folds are kept in `<config dir>/ui.json` (`Folds` as JSON), loaded at start, saved on change. The backend remembers the open thread's id; events for another thread's items are dropped.
- [ ] **Step 3: `Sidebar.qml`** in the left pane: a `ListView` on `Backend.sidebar` with one delegate switching on `kind`: headers (`workingHeader`, `settledHeader`: a label, the latter with its count and a fold arrow), `project` (fold arrow, title, a "+" `ToolButton` → `Backend.newThread`), threads (a `Delegates.RoundedItemDelegate` from `org.kde.kirigamiaddons.delegates`: title elided; a busy indicator when working, a "!" mark when `needsUser`, a warning icon when `failed`; highlighted when it is the open thread; click → `openThread`). Context menus: thread → Rename (an inline `TextField`), Regenerate title, Settle / Un-settle, Delete (through a `Kirigami.PromptDialog`: "Delete this thread? Its history in Kapelle is removed."); project → Rename, Remove (prompt: "Remove this project and its N threads from Kapelle? Nothing in the folder is touched."). Foot: "Add project" → `FolderDialog` (QtQuick.Dialogs) → `addProject`. `session.problem` non-empty → a `Kirigami.InlineMessage` of type `Error` at the top of the right pane.
- [ ] **Step 4: Verify.** `cargo build` → builds. `cargo test -p kapelle-core demo` → passes. `tools/qml-smoke.sh` → exit 0. `tools/shot.sh /tmp/kapelle-sidebar.png` → look at the picture: a Breeze-styled window, the sidebar listing "demo" with two threads and "Settled (1)". Then on the desktop: `FAKE_CLAUDE_SCENARIO=$PWD/crates/core/tests/scenarios/turn.json cargo run -p kapelle -- --profile try --claude $PWD/crates/core/tests/fake_claude.py`; add this repo's folder as a project; rename it; fold it; quit and start again → the project and the fold are back; start a second copy with the same profile → it exits at once. Remove `~/.local/share/kapelle/profiles/try` and `~/.config/kapelle/profiles/try` afterwards.
- [ ] **Step 5: Commit**: `App: the backend bridge and the sidebar`.

---

### Task 13: The chat view

**Files:**
- Create: `crates/app/src/qml/ChatView.qml`, `rows/SpeakerRow.qml`, `TextRow.qml`, `CodeRow.qml`, `ToolRow.qml`, `DetailRow.qml`, `ThinkingRow.qml`, `QuestionRow.qml`, `ApprovalRow.qml`, `NoteRow.qml`, `QueuedRow.qml`, scenario `crates/core/tests/scenarios/demo.json`; modify `Main.qml`

**Interfaces:**
- Consumes: Task 12's `Backend`.
- Produces: `ChatView.qml` filling the right pane above the composer's place; signal-free (it calls `Backend` directly).

- [ ] **Step 1: `demo.json`**: a scenario whose first turn replays `tools.ndjson` (tool calls, a failed one, reasoning, a Markdown answer), whose second replays `question-multi.ndjson` up to the request and continues after the answer, and whose third sends a hand-written assistant message containing a heading, a list, a table, a link, inline code and fenced `rust`, `python`, `sh` and unlabelled code blocks, streamed as 40 deltas 30 ms apart.
- [ ] **Step 2: `ChatView.qml`.** Header: the title (click → an inline `TextField`; Enter → `renameThread`), "Settle"/"Un-settle" (hidden while working), "Stop" (only while working). Body: a `ListView` on `Backend.chat`, `reuseItems: true`, a `DelegateChooser` on `kind`, left padding `depth × 20`. It stays at the end while it was at the end before the change (`atYEnd` checked before rows change; `positionViewAtEnd()` after), and doesn't move otherwise. An empty new thread shows a `Kirigami.PlaceholderMessage`: "Start a thread in <project>".
- [ ] **Step 3: The rows.**
  - `TextRow`: `TextEdit { readOnly: true; selectByMouse: true; textFormat: TextEdit.RichText; wrapMode: Wrap; text: model.text }` whose `onLinkActivated` opens web and mail links with `Qt.openUrlExternally` and ignores `kapelle-file:` links until Task 16 with the pointing-hand cursor over links. Context menu: Copy, Copy message (`Backend.copyMessage(item)`).
  - `CodeRow`: a `Frame` holding a header (`lang` or "text", and a "Copy" `ToolButton` copying `model.text`) and a read-only, selectable, non-wrapping `TextEdit` in the system's fixed font (`Qt.fontFamilies` is not needed: `font.family: "monospace"`), horizontally scrollable. Highlighting: `import org.kde.syntaxhighlighting` and

    ```qml
    SyntaxHighlighter {
        textEdit: code
        definition: Repository.definitionForName(lang).name !== "" ? Repository.definitionForName(lang)
                  : Repository.definitionForFileName("x." + lang)
        theme: Repository.defaultTheme(dark ? Repository.DarkTheme : Repository.LightTheme)
    }
    ```

    where `dark` is `Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark`. Check on the installed 6.24 that `rust`, `python`, `py`, `sh`, `bash`, `js`, `ts`, `cpp`, `json`, `toml`, `qml` and `diff` each resolve one way or the other; for any that don't, add an alias table (fence name → KSyntaxHighlighting name) in `CodeRow.qml` and note it in `NOTES.md`. If the module can't be imported, the row must still show plain text: load the highlighter through a `Loader` whose failure is ignored.
  - `ToolRow`: an `ItemDelegate`: fold arrow when `openable`, an icon by `tool` (theme names: `utilities-terminal`, `document-open`, `document-edit`, `edit-find`, `internet-services`, `system-users`, `applications-other`), the title elided in the fixed font for `command`, `+added −removed` when both aren't −1, and at the right a `BusyIndicator` (running), a check (done) or an error icon (failed). Click → `toggleRow`.
  - `DetailRow`: the label (`title`), the text in the fixed font, selectable, and "Show all (N more lines)" when `hiddenLines > 0` → `showAll`.
  - `ThinkingRow`: "Thinking", clickable only when `openable`.
  - `QuestionRow`: for each of `data.questions`: its `header` and `question`, its options as checkable `Button`s (exclusive unless `multiSelect`), each with its description as a tooltip, and a `TextField` "Something else…"; one "Send" button enabled when every question has a choice or text → `answerQuestion(item, {question: [labels…] or [text]})`. When `status !== "pending"`: the questions with the given answers as plain text, or "Cancelled".
  - `ApprovalRow`: "<tool> wants to run:" and `text` in the fixed font; "Allow" and "Deny" while pending; afterwards "Allowed", "Denied" or "Cancelled".
  - `NoteRow` (error and notice): one wrapped line; errors in `Kirigami.Theme.negativeTextColor` with an error icon, notices in `Kirigami.Theme.disabledTextColor`.
  - `QueuedRow`: the text, greyed with `opacity`, a "Queued" or "Held" label, and when held: "Send now", "Edit" (→ `takeQueued`, text into the composer via a `Main.qml` function), "Remove".
  - `SpeakerRow`: the name in bold with spacing above.
- [ ] **Step 4: Verify.** `tools/qml-smoke.sh` → exit 0. `tools/shot.sh /tmp/kapelle-chat.png 40` → look at the picture: every row kind is drawn, nothing overlaps or is clipped, code is highlighted; fix and repeat until it is right. Then on the desktop with `demo.json` and the fake (as in Task 12): send three messages and check, one by one: text streams and the view follows it; scrolling up during streaming stops the following; code blocks are highlighted and differ between `rust`, `python` and `sh`; "Copy" copies the code; tool rows open to input and output; the failed call shows the error icon; the question's buttons answer it and the turn carries on; the link opens the browser; selecting text works inside a block; the title edits in place. Switch Plasma between Breeze Light and Breeze Dark and restart: every row stays readable, code themes follow. Clean the `try` profile up.
- [ ] **Step 5: Commit**: `App: the chat view and its rows`.

---

### Task 14: Composer, pickers, settings and quitting

**Files:**
- Create: `crates/app/src/qml/Composer.qml`, `ModelPicker.qml`, `SettingsPage.qml`; modify `Main.qml`, `Sidebar.qml`, `ui.rs` (only if a member from Task 12's table is missing)

**Interfaces:**
- Consumes: Task 12's `Backend` (`send`, `setModel`, `setPermissionMode`, `session.*`, `sendFailed`, `setTitleModel`, `quit`).
- Produces: the finished window.

- [ ] **Step 1: `Composer.qml`.** A `TextArea` in a `ScrollView`, placeholder "Message, in Markdown…", with a `SyntaxHighlighter` using `Repository.definitionForName("Markdown")` (through the same failure-tolerant `Loader`). Height follows the content from 1 to 10 lines, then scrolls. Enter sends (`Backend.send(text)`, then clears) unless the text is empty after trimming; Shift+Enter inserts a newline. It keeps the keyboard focus when a thread is opened. `Backend.sendFailed` → the text is put back and the message shown in a `Kirigami.InlineMessage` (type `Error`, with its close button) under the composer. A draft is kept per thread while the app runs (a JS object keyed by thread id in `Main.qml`). Send is enabled while a turn runs (the message queues).
- [ ] **Step 2: `ModelPicker.qml`** under the text area: a `ToolButton` showing "<model name> · <effort>" that opens a `Menu`: per available provider a section title, then its models (`name`, with `description` as secondary text), the current one checked; below a separator, one submenu per option of the current model (e.g. "Effort": its values, the current checked). Choosing calls `Backend.setModel({provider, model, options})`; an option the new model doesn't have is dropped, a missing one takes the option's `default` or its first value. On a thread that already has a session, other providers' sections are disabled with the hint "Start a new thread to switch provider". Next to it a second `ToolButton` for the permission mode: "Full access", "Accept edits", "Ask" (only the modes the provider lists) → `setPermissionMode`. At the right, "Send" (and "Stop" beside it while working).
- [ ] **Step 3: `SettingsPage.qml`**, a `FormCard.FormCardPage` (`org.kde.kirigamiaddons.formcard`) pushed with `pageStack.layers.push` from a "Settings" `ToolButton` at the sidebar's foot: a `FormCard.FormHeader { title: "Thread titles" }` and one `FormCard.FormCard` with two `FormCard.FormRadioDelegate`s, "Generate with a model" and "Use the first line of the first message", and under the first a `FormCard.FormComboBoxDelegate` listing every model of every available provider ("Claude · Haiku"). Each change applies at once (`setTitleModel(choice or null)`); there is no OK button.
- [ ] **Step 4: Quitting.** `Main.qml`'s `onClosing`: if `Backend.session.workingCount > 0`, refuse the close and show a `Kirigami.PromptDialog`: "N threads are still working. Quitting stops them; you can continue them later." with "Quit" and "Keep running"; "Quit" → `Backend.quit()`. With nothing working it quits at once. Ctrl+Q does the same. Shortcuts: Ctrl+N new thread in the open thread's project; Esc in the composer while a turn runs does nothing (Stop is a button only).
- [ ] **Step 5: Verify.** `tools/qml-smoke.sh` → exit 0. `tools/shot.sh /tmp/kapelle-full.png` → the composer and both pickers are drawn under the chat. On the desktop with the fake and `demo.json`: the composer grows to 10 lines; Markdown is coloured while typing; Enter sends, Shift+Enter breaks the line; a second message sent during a turn shows as "Queued" and is sent after; pressing Stop with one queued shows it "Held" with its three buttons, and each works; the model menu lists five models and effort levels and the button's label follows; the settings page's choice survives a restart (check `config.json`); closing during a turn asks first.
- [ ] **Step 6: The real thing, once** (costs a few cents): `cargo run -p kapelle -- --profile try`, add a scratch folder as a project, pick Haiku, send "Create hello.txt containing hi, then read it back." → tool rows appear, the file exists, a title is generated; ask "Use AskUserQuestion to ask me tea or coffee" → answer it in the chat. Clean the `try` profile up.
- [ ] **Step 7: Commit**: `App: the composer, the pickers, settings and quitting`.

---

### Task 15: Files for the reader: targets, reading, quoting

**Files:**
- Create: `crates/core/src/files.rs`, `crates/core/tests/service_files.rs`; modify `lib.rs`, `view.rs`, `service/mod.rs`

**Interfaces:**
- Consumes: `Command::ReadFile`, `Event::FileOpened`, `FileBody` (Task 2); `markdown::placed_blocks` (Task 4); the harness (Task 7).
- Produces:

```rust
// files.rs
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub struct Target { pub path: PathBuf, pub line: Option<u32> }                 // PartialEq, Debug
pub fn resolve_target(project: &Path, home: &Path, target: &str) -> Target;
pub fn read(path: &Path) -> FileBody;
pub fn display_path(project: &Path, path: &Path) -> String;
pub fn is_markdown(path: &Path) -> bool;                                       // .md, .markdown, any letter case
pub fn mention(display: &str, first_line: u32, last_line: u32, selected: &str) -> String;
// view.rs
pub struct ReaderRow { pub kind: RowKind /* Text, Code or Rule */, pub text: String, pub lang: String,
    pub first_line: u32, pub last_line: u32 }
pub fn reader_rows(source: &str) -> Vec<ReaderRow>;
```

Rules:
- `resolve_target`: a leading `file://` is dropped and `%XX` decoded; a trailing `:N`, `:N:M` or `#LN` gives `line` (0 means none); a leading `~/` is `home`; a relative path is joined to `project`; `.` and `..` are resolved lexically (no filesystem access).
- `read`: missing → `Missing`; larger than `MAX_FILE_BYTES` → `TooLarge { bytes }` (decided from metadata, without reading); a NUL byte or invalid UTF-8 → `NotText`; a directory or any other error → `Unreadable { message }`; else `Text`.
- `display_path`: relative to the project when inside it, otherwise the absolute path.
- `mention`: a line `> <display>, line N` (or `lines N–M`, en dash, when they differ), then every line of `selected` (trailing whitespace trimmed, trailing empty lines dropped) prefixed `> ` (an empty line is just `>`), then one empty line. Ends with `\n\n`.
- Service, `ReadFile { request, project, target }`: resolve against that project's folder (an unknown project: `body: Missing`, `path` = the target as given), read, and emit `FileOpened { request, path, display, line, markdown: is_markdown(path), body }`. Reading happens on the service thread; nothing is cached.

- [ ] **Step 1: Write the failing tests:**

```rust
// files.rs
#[test] fn targets_resolve() {
    let (p, h) = (Path::new("/w/proj"), Path::new("/home/u"));
    assert_eq!(resolve_target(p, h, "src/ui.rs:42"), Target { path: "/w/proj/src/ui.rs".into(), line: Some(42) });
    assert_eq!(resolve_target(p, h, "src/ui.rs:42:7").line, Some(42));
    assert_eq!(resolve_target(p, h, "/abs/a.md"), Target { path: "/abs/a.md".into(), line: None });
    assert_eq!(resolve_target(p, h, "file:///abs/a%20b.md#L12"), Target { path: "/abs/a b.md".into(), line: Some(12) });
    assert_eq!(resolve_target(p, h, "~/notes.md").path, Path::new("/home/u/notes.md"));
    assert_eq!(resolve_target(p, h, "./a/../b.rs").path, Path::new("/w/proj/b.rs"));
    assert_eq!(resolve_target(p, h, "a.rs:0").line, None);
}
#[test] fn reading() {
    // in a tempdir: "hi\n" -> Text { text: "hi\n" }; bytes [0x66, 0x00] -> NotText; [0xff, 0xfe] -> NotText;
    // MAX_FILE_BYTES + 1 bytes -> TooLarge { bytes: MAX_FILE_BYTES + 1 }; exactly MAX_FILE_BYTES of "a" -> Text;
    // a missing name -> Missing; the tempdir itself -> Unreadable { .. }
}
#[test] fn mentions() {
    assert_eq!(mention("docs/plan.md", 41, 44, "a\n\nb  \n\n"), "> docs/plan.md, lines 41–44\n> a\n>\n> b\n\n");
    assert_eq!(mention("src/ui.rs", 7, 7, "let x = 1;"), "> src/ui.rs, line 7\n> let x = 1;\n\n");
}
#[test] fn display_paths() {
    assert_eq!(display_path(Path::new("/w/proj"), Path::new("/w/proj/docs/a.md")), "docs/a.md");
    assert_eq!(display_path(Path::new("/w/proj"), Path::new("/tmp/a.md")), "/tmp/a.md");
}
#[test] fn markdown_files() { assert!(is_markdown(Path::new("A.MD")) && is_markdown(Path::new("x.markdown")) && !is_markdown(Path::new("x.rs"))); }
// view.rs
#[test] fn reader_rows_know_their_lines() {
    let rows = reader_rows("# T\n\npara\nmore\n\n```rs\nx\n```\n");
    assert_eq!(rows.iter().map(|r| (r.kind, r.first_line, r.last_line)).collect::<Vec<_>>(),
        [(RowKind::Text, 1, 1), (RowKind::Text, 3, 4), (RowKind::Code, 6, 8)]);
    assert_eq!(rows[2].lang, "rs");
}
// service_files.rs
#[test] fn a_file_is_read_through_the_service() {
    // write <project>/docs/a.md ("# A\n"); ReadFile { request: R, project, target: "docs/a.md:3" } ->
    // FileOpened { request: R, display: "docs/a.md", line: Some(3), markdown: true, body: Text { text: "# A\n" } }
}
#[test] fn a_file_that_is_not_there()           // target "nope.rs" -> body Missing, markdown false
#[test] fn an_unknown_project()                 // project: Id::new() -> body Missing
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core files` and `--test service_files` → fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → pass; whole core suite passes.
- [ ] **Step 5: Commit**: `Core: file targets, reading and the mention quote`.

---

### Task 16: The reader

**Files:**
- Create: `crates/app/src/qml/Reader.qml`; modify `crates/app/src/ui.rs`, `Main.qml`, `Composer.qml`, `rows/TextRow.qml`, `rows/ToolRow.qml`, `tools/shot.sh`

**Interfaces:**
- Consumes: Task 15; Task 12's `Backend`; Task 14's per-thread drafts in `Main.qml`.
- Produces, on `Backend`:

| Member | Kind | Meaning |
|---|---|---|
| `openFile(target)` | slot | sends `ReadFile` for the open thread's project; `target` as in the link, already percent-decoded |
| `reloadFile()` | slot | the same target again |
| `fileOpened()` | signal | a reply arrived (the reader page is pushed if it isn't showing) |
| `session.readerDisplay`, `readerPath`, `readerLine` (0 = none), `readerMarkdown`, `readerState` (`text`, `notText`, `tooLarge`, `missing`, `unreadable`), `readerMessage`, `readerText` | properties | the file last opened |
| `Backend.readerRows` | list model of `ReaderRow` (`kind`, `text`, `lang`, `firstLine`, `lastLine`) | filled for Markdown files, built off the UI thread as chats are |
| `mentionText(firstLine, lastLine, selected)` | slot returning a string | `files::mention` with `readerDisplay` |

Replies to an older `request` than the newest are dropped.

- [ ] **Step 1: `ui.rs`**: the members above.
- [ ] **Step 2: Links.** `TextRow`'s `onLinkActivated`: a `kapelle-file:` link → `Backend.openFile(decodeURIComponent(rest))`. `ToolRow`: for `fileRead` and `fileChange` rows the title is a link-styled label; clicking it (not the rest of the row) → `Backend.openFile(title)`. `Main.qml`: on `Backend.fileOpened`, `pageStack.layers.push(reader)` unless it is already on top. F11 toggles `visibility` between `Window.FullScreen` and the previous one, anywhere.
- [ ] **Step 3: `Reader.qml`**, a `Kirigami.Page` (title = `readerDisplay`) with actions Back (also Esc; `pageStack.layers.pop()`), "Rendered" / "Source" (only for Markdown; rendered is the default), Reload, "Open in another app" (`Qt.openUrlExternally` on the file's URL), and "Mention" (Ctrl+M; enabled with a non-empty selection), followed by a label "N in the draft" when N > 0.
  - *Rendered:* a `ListView` on `Backend.readerRows` reusing `rows/TextRow.qml` and `rows/CodeRow.qml`, in a column centred in the page with `Layout.maximumWidth: Kirigami.Units.gridUnit * 45`. Links inside work as in the chat (a file link opens that file in the reader).
  - *Source* (and every non-Markdown text file): one `Flickable` holding a line-number gutter (a right-aligned `Text` of `1…n` joined by newlines, in `Kirigami.Theme.disabledTextColor`) beside a read-only, selectable, non-wrapping monospace `TextEdit` with `readerText`; a `SyntaxHighlighter` with `Repository.definitionForFileName(readerPath)`, not attached when the text is longer than 512 × 1024 characters.
  - With `readerLine > 0`: the source view scrolls so that line is a third down the page and draws a `Kirigami.Theme.highlightColor` band at low opacity behind it; the rendered view positions at the row whose `firstLine…lastLine` contains it.
  - Other states: a `Kirigami.PlaceholderMessage`: `missing` → "There is no such file" with the path as explanation; `notText` → "This isn't a text file"; `tooLarge` → "This file is too large to show here"; `unreadable` → "Couldn't read this file" with `readerMessage`. The last three offer "Open in another app" as the helpful action.
  - *Mention:* in the source view the lines are counted from `selectionStart` and `selectionEnd` (`readerText.substring(0, pos).split("\n").length`; a selection ending right after a newline ends on the line before). In the rendered view the lines are the row's `firstLine` and `lastLine` and the text is the row's `selectedText`. The result of `Backend.mentionText(first, last, selectedText)` is appended to the thread's draft in `Main.qml` (a blank line before it if the draft doesn't already end with one), the selection is cleared, and the counter goes up. Rows keep one selection between them: selecting in one clears the others.
  - Leaving the reader puts the keyboard focus in the composer, the cursor at the draft's end.
- [ ] **Step 4: `tools/shot.sh`** takes an optional third argument, a file target: with `KAPELLE_SHOT_FILE=<target>` set, Kapelle opens that file in the reader before the picture is taken.
- [ ] **Step 5: Verify.** `tools/qml-smoke.sh` → exit 0. `tools/shot.sh /tmp/kapelle-reader-md.png 40 docs/superpowers/plans/2026-11-25-kapelle-core.md` and `tools/shot.sh /tmp/kapelle-reader-rs.png 40 crates/core/src/view.rs:30` → look at both pictures: a centred rendered column with highlighted code blocks; a source view with a number gutter aligned to its lines and line 30 marked. Then on the desktop with the fake and `demo.json` (its third reply links `README.md`, `` `crates/core/src/model.rs:10` `` and a missing file; add those to the scenario): each link opens the right view; Esc returns; "Source" and "Rendered" switch; a selection in each view plus Ctrl+M adds a quote with the right lines to the draft, twice, and the counter says 2; back in the chat the composer holds both quotes and sends them; the missing file shows its message; F11 goes full-screen and back; Reload shows an edit made to the file meanwhile.
- [ ] **Step 6: Commit**: `App: the reader and mentioning a passage`.

---

### Task 17: Headless start, checks, measurements, notes

**Files:**
- Create: `crates/app/tests/headless.rs`, `crates/core/tests/live.rs`, `tools/check-claude.sh`, `tools/perf/measure.sh`, `tools/perf/sample.py`, `PERF_LEDGER.md`, `NOTES.md`; modify `main.rs`, `README.md`

**Interfaces:**
- Consumes: everything.
- Produces: `kapelle --headless`.

- [ ] **Step 1: Write the failing test** (`crates/app/tests/headless.rs`):

```rust
#[test] fn headless_starts_and_stops_without_a_display() {
    // run env!("CARGO_BIN_EXE_kapelle") with args ["--headless", "--profile", "t"], XDG_DATA_HOME and XDG_CONFIG_HOME
    // set to a temp dir, PATH emptied of `claude` (so describe fails fast), and WAYLAND_DISPLAY, DISPLAY and
    // QT_QPA_PLATFORM removed from its environment.
    // Within 5 s the database file exists under the temp data dir; send SIGTERM; it exits with code 0 within 5 s.
}
```

- [ ] **Step 2: Run** `cargo test -p kapelle --test headless` → fails (unknown option).
- [ ] **Step 3: Implement `--headless`** in `main.rs`: before any Qt call, spawn the service with a sink that logs events at `debug`, wait for SIGINT or SIGTERM, drop the handle, exit 0. Add it to `--help`.
- [ ] **Step 4: Run** → passes.
- [ ] **Step 5: `tools/check-claude.sh`** (run by hand after Claude Code updates): fails unless `claude --help` mentions each of `--input-format`, `--output-format`, `--include-partial-messages`, `--permission-mode`, `--model`, `--effort`, `--session-id`, `--resume`, `--no-session-persistence`, `--strict-mcp-config`, `--setting-sources`, `--system-prompt`, `--tools`; then runs `tools/probe_claude.py initialize` and fails unless it lists at least one model. **`crates/core/tests/live.rs`**: one `#[test] #[ignore]` that, only when `KAPELLE_LIVE=1`, runs a real `ClaudeAdapter::new("claude")` turn on `haiku` in a temp dir ("Reply with exactly: ok") and asserts a final assistant text `ok` and `TurnFinished { Completed }`. Run both once: `tools/check-claude.sh` → exit 0; `KAPELLE_LIVE=1 cargo test -p kapelle-core --test live -- --ignored` → passes.
- [ ] **Step 6: Measure.** `kapelle --profile perf --seed-demo 500` makes the 500-item thread (extend `demo::seed`'s fixed texts first if needed so that every 5th item is an assistant message of about 2 KB of Markdown with a code block and tool calls carry 100-line outputs). `tools/perf/measure.sh` and `sample.py` adapted from qtcord's `tools/perf/`: start `kapelle --profile perf` under the fake (so nothing real runs), open the thread, wait 10 s, then report over 20 s: anon PSS (`/proc/<pid>/smaps_rollup`), CPU % of one core and wake-ups per second; a second scenario streams the `demo.json` reply meanwhile. Also report the time from `OpenThread` to the last row applied (log lines at `debug` from `ui.rs`). Write the results as the baseline table in `PERF_LEDGER.md` with the machine, date, commit and commands (qtcord's ledger header is the model). Targets: PSS under 100 MB with the 500-item thread open; 0 wake-ups/s idle (±0.2); open under 150 ms. A missed target is recorded as such with what was found; lazy Markdown parsing (see "Deviation") is done now if the open time is the miss.
- [ ] **Step 7: `NOTES.md` and `README.md`.** Notes: what was learned that the code doesn't show (the Claude Code quirks from the research file that shaped the code, any language-alias table from Task 13, Qt pitfalls met). README: what works (the reader and its Mention included), how to run, `--profile`, `--claude`, `--headless`, the config file's keys and defaults, the checks to run after a Claude Code update, and "what's next" (the spec's stages 2–6).
- [ ] **Step 8: Final gate.** `cargo test --workspace` → all pass. `cargo tree -p kapelle-core | grep -ciE 'qtbridge|cxx'` → `0`. `cargo build --release` → builds. `tools/qml-smoke.sh` → exit 0.
- [ ] **Step 9: Commit**: `Headless start, the Claude Code check, the first perf ledger, notes`.
