# Computers stage 4: sections, and projects "on PC" as equals. Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One window shows this computer's projects and, in a section each, the projects of paired computers it was asked to show; a project can be added with its agent on a paired computer, where it runs as that computer's own with jobs, the invisible screen and Screenshot; Show me reaches the window that asks over a `stream` connection.

**Architecture:** The window keeps its backing (its own service, or the one it opens onto) and adds one `steer` connection per paired computer that has projects shown (`access::client::spawn`, as `--remote` does). Events are tagged with their origin on the way in; commands find their origin from the thread or project they name. What is shown of another computer is kept on this side (`UiState.shown`). The sidebar's rows come from one core function over every section. On the computer that holds a project "on PC", the project is marked `screen` and runs through that computer's own machine service over a local socket (`LocalDial`), exactly as a "files on PC" project runs through another's.

**Tech Stack:** Rust (tokio, serde), zax, waypipe.

**Spec:** `docs/superpowers/specs/2026-12-17-kapelle-computers-design.md`: "Adding a project", "The sidebar", "A thread", "A project on its own computer, equal", "The window and several computers", Build order 4. Comes after `docs/superpowers/plans/2026-12-21-retire-the-qt-window.md`: there is one window, the zax one.

## Global Constraints

- One window to change: `crates/app/src/zwin/`. What it shows is a signal in `state.rs`'s `Shown`, set only when it changed; its logic in `Win`. Logic that can be tested without a display goes in `kapelle_core::window`.
- No new protocol a 0.9 Kapelle can't follow: new fields are `#[serde(default)]` and skipped when default; an older PC ignores `screen` and adds a plain project.
- `Project.screen` is a field of the project's JSON body (`projects.body`): no `SCHEMA_VERSION` change.
- Copy, verbatim from the spec:
  - Add project: "WHERE IS THE FOLDER?", "WHERE DOES THE AGENT RUN?", "This computer", "Your accounts and usage. Stops when this computer sleeps.", "Its accounts and usage. Keeps working while this computer is off; its threads live there.", "A folder here is worked on from here."
  - Missing switch: "{PC} doesn't let this computer use its files and commands. Turn that on in Settings → Computers on {PC}." with Retry.
  - Sidebar: "THIS COMPUTER" (only once another section exists), "● connected", "○ not reachable · Retry", the mark "files on {PC}".
  - Thread header second line: "{project} · files on {PC}" or "{project} · on {PC}".
  - Unreachable: "{PC} isn't reachable".
  - The project's menu: "Open its programs on an invisible screen".
  - "Show projects…"
- The UI says "computer"; never "machine" or "remote" in what the user reads.
- Release: this stage finishes a milestone of the plan (`CLAUDE.md`): 0.10.0.
- Never `cargo fmt`; a new integration test file is a module of `crates/core/tests/main.rs`.

## Review Focus

1. A `Send` (or any thread command) for a thread on PC must never reach this computer's service, and one for a thread here never PC's, even with equal titles: commands are routed by the thread's id. (Task 2 tests it.)
2. PC goes away with one of its threads open: the chat says "PC isn't reachable", sending is refused with it, and when PC is back the thread reopens by itself (`Kept`). (Task 2 tests the reopening; Task 5 the words.)
3. A shown project whose computer was removed from Settings: its section goes and nothing dials it; the entry stays in `UiState.shown`, harmless, in case it is paired again. (Task 2 tests it.)
4. An older PC (0.9.x) that doesn't know `screen`: Add with the agent on PC still adds a plain project there and the window shows it. (Task 4 tests it with a stand-in host that drops the field.)
5. Show me with waypipe missing on either side, or a job that ended: words in the window ("waypipe isn't installed on PC"), never a hang. (Task 3 tests it.)

---

### Task 1: Sections in core

**Files:**
- Modify: `crates/core/src/window/sidebar.rs`, `crates/core/src/window/mod.rs` (`UiState.shown`)
- Create: `crates/core/src/window/computers.rs`
- Test: unit tests in both

**Interfaces:**
- Produces:
  - `pub enum Origin { Here, Computer(String) }` (the paired key), `Clone, PartialEq, Eq, Hash, Debug`.
  - `pub struct ShownProject { pub computer: String, pub project: Id, pub profile: Option<Id> }`; `UiState.shown: Vec<ShownProject>` (serde default, skipped when empty).
  - `pub enum Reach { Connecting, Connected, Unreachable(String) }`.
  - `pub struct ComputerState { pub name: String, pub key: String, pub reach: Reach, pub projects: Vec<Project>, pub threads: Vec<ThreadView>, pub here: Option<Id>, pub machines: Vec<MachineView>, pub providers: Vec<ProviderInfo>, pub usage: Option<UsageView> }` with `fn take(&mut self, event: &Event) -> bool` (true when what the sidebar shows changed): `Sidebar`, `Machines`, `Providers`, `Usage`, `RemoteHost` (→ `reach`).
  - `pub fn sections(here: Section, others: &[(ComputerState, Vec<ShownProject>)], profile: Option<Id>, folds: &Folds, filter: &str) -> Vec<SideRow>`, where `Section` is today's `sidebar()` input. `SideKind::Computer` is a new header row; `SideRow` gains `computer: Option<String>` (key) and `reach: Option<Reach>`. Working rows of every section come first, those of another computer with its name in `detail`'s place before the project ("PC · gta 6").
- [ ] **Step 1: Write the failing tests** in `sidebar.rs`:
  - `this_computers_header_shows_only_beside_another`: no others → no `Computer` row and the rows equal `sidebar()`'s; one other with a shown project → a `Computer` row titled "THIS COMPUTER" first and one titled "PC" before PC's project.
  - `a_section_holds_only_its_shown_projects_in_the_profile`: PC has projects A, B; shown A in profile P, B in Q; profile P shows A only.
  - `working_lists_every_section_naming_the_computer`: a working thread here and one on PC → both under Working, PC's with "PC" in its second line.
  - `an_unreachable_section_greys_its_projects`: `reach: Unreachable` → its project rows `away` with "PC isn't reachable", its header's `reach` set.
  - `a_project_with_its_files_elsewhere_is_marked`: a project here on machine PC → its row's mark is "files on PC".
  In `computers.rs`: `a_computer_follows_its_events` (Sidebar, then `RemoteHost { connected: false }` → `Unreachable`, then `connected: true` → `Connected`).
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib window::`. Expected: compile errors.
- [ ] **Step 3: Implement.** `sections` calls `sidebar()` per section with that section's own `here` and `machines` and puts the headers in; profile filtering of other sections uses `ShownProject.profile`, not the project's own.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** "Sections in core: the sidebar's rows across computers".

### Task 2: The window holds a connection per computer

**Files:**
- Create: `crates/core/tests/service_sections.rs` (in `tests/main.rs`)
- Modify: `crates/core/src/protocol.rs` (`Command::thread`, `Command::project`), `crates/core/src/window/computers.rs` (`Router`, `Computers`), `zwin/state.rs` (`Win.computers`, `Win::send` routes), `zwin/mod.rs` (the tagging sink)

**Interfaces:**
- Consumes: `Origin`, `ComputerState`, `ShownProject` (Task 1); `access::client::spawn(host: RemoteHost, me: Identity, name: String, sink: EventSink) -> Result<Handle, String>`.
- Produces:
  - `Command::thread(&self) -> Option<Id>` and `Command::project(&self) -> Option<Id>`: exhaustive matches, no `_` arm.
  - `pub struct Router` in `window/computers.rs`: `fn origin_of(&self, command: &Command) -> Origin` (by thread, then project, else `Here`); `fn take(&mut self, origin: &Origin, event: &Event)` (keeps which thread and project is whose, from each origin's `Sidebar`).
  - `window::computers::Computers`: `fn new(me: Identity, sink: Arc<dyn Fn(Origin, Event) + Send + Sync>) -> Computers`; `fn sync(&mut self, wanted: &[RemoteHost])` connects what is wanted and drops what isn't (a key no longer paired is dropped); `fn send(&self, key: &str, command: Command)`; `fn retry(&mut self, key: &str)` (drops and spawns again).
  - The window connects to every paired host (`config.remote_hosts`, read with the identity as `main.rs` does for `--remote`) that has a `UiState.shown` entry, or that a Show projects… page has open; again on each `RemoteAccess` event.
- [ ] **Step 1: Write the failing tests:**
  - Unit, `protocol.rs`: `every_thread_command_names_its_thread` (`Send`, `Stop`, `OpenThread`, `ShowJob`, `GiveSecret` → `Some`; `SetTextSize` → `None`).
  - Unit, `computers.rs`: `a_thread_command_goes_where_its_thread_is`: PC's Sidebar has thread T titled "Fix", here's has U titled "Fix"; `Send` for T → `Computer("k")`, for U → `Here`; an unknown thread → `Here`.
  - Integration, `service_sections.rs`, two harnesses paired by link (as `service_access.rs` pairs them), PC letting steer: `a_window_follows_two_services`: a client for PC (`access::client::spawn`) and the laptop harness's own events both reach one `Router`; PC's projects and threads are known as PC's. `h_pc.restart()` → `RemoteHost { connected: false }` then `connected: true`, PC's `Sidebar` again, and the open thread of PC reopened (`ThreadOpened`).
  - Integration: `a_removed_computer_is_not_dialled`: `Computers::sync` with the host, then without it → the PC harness sees its client leave and no new one within 2 s.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib protocol:: window::` and `cargo test -p kapelle-core --test integration service_sections::`. Expected: compile errors.
- [ ] **Step 3: Implement.** The sink of each connection sends `(Origin::Computer(key), event)` into the window's channel; the window's own stays `Origin::Here`. `Win::send` asks the `Router` and sends to the computer's connection, or to `commands` for `Here`. Thread-scoped events from an origin that isn't the open thread's are dropped. `Notify` from a computer is shown with its title as "{title} · {PC}" and opens its thread on click. A `Problem` from a computer is shown prefixed "{PC}: ".
- [ ] **Step 4: Run** the commands. Expected: PASS. Run the whole core suite.
- [ ] **Step 5: Commit** "The window holds a connection per computer it shows, and sends each command where its thread is".

### Task 3: A project "on PC" runs through its own computer's machine service, and Show me over `stream`

**Files:**
- Modify: `crates/core/src/model.rs` (`Project.screen: bool`, `Project::through_machine`), `crates/core/src/machine/serve.rs` (`LocalDial`), `crates/core/src/service/machines.rs` (`link` of this computer's own id), the decision points that call `is_remote` (`service/machine_sessions.rs:83`, `service/machines.rs:173`, `service/tools_socket.rs:46`, `service/tasks.rs:24`, `service/turns/send.rs:55`, `service/projects.rs:100`), `protocol.rs` (`AddProject.screen`, `Command::SetProjectScreen { project, on }`), `service/dispatch.rs` (`SetProjectScreen` needs Add projects), `access/mod.rs` (`Hello.show: Option<Show>`), `access/host.rs`, `service/access.rs:420` (the refusal goes), `service/show_me.rs`
- Create: `crates/core/src/access/stream.rs`, `crates/core/tests/service_own_machine.rs` (in `tests/main.rs`)

**Interfaces:**
- Produces:
  - `Project.screen: bool` (serde default, skipped when false): "Open its programs on an invisible screen". `Project::through_machine(&self, local: Id) -> bool` is `self.machine != local || self.screen`; `is_remote` keeps meaning "its folder is elsewhere" for what the window shows (`protocol::place`).
  - `serve::LocalDial { socket: PathBuf, starter: Option<Arc<dyn Starter>> }` implementing `link::Dial` with `serve::connect_to`. `link()` of `store.machine()` is a link named "this computer" over it, kept as other links are; the stand-in folder is used as for any machine project.
  - `AddProject { .., screen: bool }` (serde default).
  - `access::Show` (`#[serde(tag = "kind")]`): `Job { thread: Id, job: String }` (needs See and steer, and the thread to be the host's) or `Command { cwd: String, command: String }` (needs Use files and run commands).
  - `access::stream::show(host: RemoteHost, me: Identity, name: String, show: Show, waypipe: PathBuf) -> Result<ShowMe, String>` (`ShowMe` ends the stream on drop): runs `waypipe --socket <tmp> client`, connects to that socket, bridges it to the connection. The host binds `<tmp2>`, runs `waypipe --socket <tmp2> server -- sh -c 'cd -- <cwd> && exec bash -lc <command>'` and bridges the one connection it accepts.
- [ ] **Step 1: Write the failing tests** in `service_own_machine.rs`, with the machine service run in-process on the harness's own paths and id (a `Pc::start_for(paths, id)` beside `machine_common`'s `Pc::start`):
  - `a_project_with_a_screen_runs_its_jobs_through_the_machine_service`: `AddProject { screen: true }` here; the fake agent's Bash call with `run_in_background` becomes a job the machine service lists; the harness restarts; the job's row is there and its end is told.
  - `an_agent_in_such_a_project_has_kapelles_tools`: the session's argv has `--tools` as a "files on PC" project's has, and its cwd is the stand-in.
  - `a_screenshot_comes_from_the_invisible_screen`: as the machine tests check Screenshot for a "files on PC" project today (their fake screen support), for a project with `screen` here.
  - `a_project_added_here_has_no_screen_until_asked`: `screen` false; `SetProjectScreen { on: true }` sets it; a key without Add projects is refused it.
  - `show_me_streams_a_jobs_program_to_the_window_that_asks`: two paired harnesses; fake `waypipe` scripts (server mode writes "shown: <command>" to the socket; client mode copies what it reads to a file); `stream::show(.., Show::Job { .. })` → the file says "shown: <the job's command>".
  - `show_me_of_a_job_is_refused_to_a_key_that_may_not_steer` and `show_me_of_a_command_needs_files`.
  - `show_me_says_when_waypipe_is_missing`: no waypipe on the host → `Err` with "waypipe isn't installed on PC"; none here → "waypipe isn't installed on this computer".
  - `a_files_on_pc_project_shows_over_stream_not_ssh`: a paired machine with empty `ssh` → `ShowJob` runs `stream::show(Show::Command)`; nothing runs `ssh`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --test integration service_own_machine::`. Expected: compile errors.
- [ ] **Step 3: Implement.** `ShowJob` in the service: an ssh machine keeps `waypipe ssh`; a paired one uses `stream::show` with `Show::Command`. The window, for a thread whose origin is a computer, runs `stream::show` with `Show::Job` itself instead of sending `ShowJob`.
- [ ] **Step 4: Run** the file, then the whole core suite (the machine tests above all). Expected: PASS.
- [ ] **Step 5: Commit** "A project 'on PC' runs through its own computer's machine service; Show me over a stream connection".

### Task 4: Add project with two questions

**Files:**
- Create: `crates/core/src/window/add_project.rs`, `crates/app/src/zwin/add_project.rs`
- Modify: `zwin/sidebar.rs` (Add project opens the page; with no computer and no machine, today's folder picker), `zwin/state.rs` (`Page::AddProject`), `zwin/machines.rs` (the folder browser takes an origin: `ListFolders` to this service for a machine's folders, or over PC's connection with `machine: ""` for PC's own)

**Interfaces:**
- Consumes: `ComputerState`, `ShownProject` (Task 1); `Computers::send` (Task 2); `AddProject.screen` (Task 3).
- Produces: `pub enum FolderPlace { Here, Machine(String) /* an ssh or paired machine, by name */, Computer(String) /* a paired key, the agent there too */ }`; `pub struct Choice { pub place: FolderPlace, pub label: String, pub detail: String, pub enabled: bool, pub why: Option<String> }`; `pub fn folder_choices(paired: &[PairedView], machines: &[MachineView], reach: &dyn Fn(&str) -> Reach) -> Vec<Choice>` and `pub fn agent_choices(folder: &FolderPlace, paired: &[PairedView], reach: &dyn Fn(&str) -> Reach) -> Vec<Choice>`; `pub fn existing(state: &ComputerState, path: &str) -> Option<Id>`.
- [ ] **Step 1: Write the failing tests** in `window/add_project.rs`:
  - `a_folder_here_is_worked_on_from_here`: folder This computer → the agent's PC choice disabled with "A folder here is worked on from here."
  - `a_computer_that_doesnt_let_files_is_greyed_with_why`: PC `allows.files == false` → the folder choice "PC" disabled with the spec's sentence.
  - `an_unreachable_computer_is_greyed`: `Unreachable` → disabled, `why` "PC isn't reachable".
  - `the_agent_can_run_on_pc_only_where_it_may_add_projects`: `allows.projects` false → disabled with "PC doesn't let this computer add projects there. Turn that on in Settings → Computers on PC."
  - `a_folder_already_a_project_on_pc_is_found`: `existing` finds it by path.
  - In `service_sections.rs`: `adding_with_the_agent_on_pc_shows_the_project_here`: Add over PC's connection with `screen: true` → PC's Sidebar has the project with `screen`; the window's `UiState.shown` gains it in the shown profile. `an_older_pc_ignores_screen`: a stand-in host that strips unknown fields still adds it.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib window::add_project` and the integration file. Expected: FAIL.
- [ ] **Step 3: Implement** the page as the spec's drawing: two radio groups, Browse beside the path, [Cancel] [Add]. Agent here → `AddProject` to this service (`machine: None` or the folder's machine name); agent on PC → `existing` first (then only `UiState.shown` gains it), else `AddProject { machine: None, screen: true }` over PC's connection, and the project PC's next Sidebar has at that path is shown. With nothing paired and no machine, Add project is today's picker.
- [ ] **Step 4: Run** the tests; then by hand with two Kapelles (scratch data, `--pair-device`/`--pair`): add a project with its agent on the other, see it in its section.
- [ ] **Step 5: Commit** "Add project asks where the folder is and where the agent runs".

### Task 5: The sidebar's sections, the thread's header, Show projects…

**Files:**
- Create: `crates/app/src/zwin/show_projects.rs`
- Modify: `zwin/sidebar.rs` (header rows, greyed projects, Retry, a header's menu with "Show projects…" and its usage on hover; a project's menu has "Open its programs on an invisible screen", checked as `screen` is, sending `SetProjectScreen`), `zwin/top.rs` (second line), `zwin/composer.rs` (pickers from the open thread's origin's `providers`), `zwin/machines.rs` (a paired row's "Show projects…"), `zwin/state.rs` (opening a thread of an unreachable computer says "PC isn't reachable"; `Page::ShowProjects(key)`), `tools/zax-shot.sh` (`SHOT_PC=paired`: a second headless Kapelle with `--seed-demo`, paired, its projects shown)

**Interfaces:**
- Consumes: `sections`, `SideKind::Computer`, `Reach` (Task 1); `Computers::{sync, retry}` (Task 2).
- Produces: `Win::show_project(key: &str, project: Id, on: bool)` (writes `UiState.shown` with the shown profile, then `Computers::sync`).
- [ ] **Step 1: Write the failing test** in `window/computers.rs`: `showing_a_project_keeps_it_in_the_profile_shown` (on adds once, off removes, another profile's entry is kept).
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib window::computers`. Expected: FAIL.
- [ ] **Step 3: Implement** the views: the Show projects… page lists the computer's projects (from its connection's Sidebar, connecting it while the page is open) each with a switch "Shown here". The header's Retry calls `Computers::retry`. A thread's header says "{project} · on {PC}" or "{project} · files on {PC}".
- [ ] **Step 4: Run** the test and the app's tests; take `SHOT_PC=paired tools/zax-shot.sh` pictures: the sidebar with both sections, the PC section unreachable (its headless Kapelle killed), Add project, Show projects…; look at each.
- [ ] **Step 5: Commit** "The sidebar's sections, a thread on PC, Show projects…".

### Task 6: Threads a part at a time

**Files:**
- Modify: `crates/core/src/window/chat.rs` (`ChatView::prepend`), `zwin/state.rs` (open with `OpenThreadEnd { rows: 150 }`, every origin; `ItemsRead` handled), `zwin/chat.rs` (near the top, `ReadItems { before, rows: 150 }` once per edge)

**Interfaces:**
- Produces: `ChatView::prepend(&mut self, items: Vec<Item>, earlier: bool)`; `ChatView.earlier: bool`.
- [ ] **Step 1: Write the failing tests** in `chat.rs`: `earlier_items_go_before_and_keep_the_rows_after` (row ids after the prepend are the old ones, in order, after the new); `no_more_is_asked_once_there_is_none_earlier`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib window::chat`. Expected: FAIL.
- [ ] **Step 3: Implement**; the scroll keeps the row that was at the top where it was.
- [ ] **Step 4: Run** the tests; open a long thread of PC's by hand and scroll to its start.
- [ ] **Step 5: Commit** "The window opens threads a part at a time and loads earlier rows on scrolling up".

### Task 7: Words, docs and release

**Files:** `crates/app/src/zwin/words_test.rs` (or a test in `zwin/mod.rs`), `README.md`, `CLAUDE.md` (what "machine" and "remote" name now: spec "Left to the builder"), `NOTES.md`, `CHANGELOG.md`, `Cargo.toml`

- [ ] **Step 1: Write the test** `the_window_says_computer`: in every `zwin/*.rs`, the string literals given to `text(`, `span(`, `button(`, `item(`, `.tooltip(`, `.placeholder(` and `head(` contain neither "machine" nor "remote" (case-insensitive). Fix what it finds.
- [ ] **Step 2:** README (sections, Add project, a project on PC, Show me over the paired connection), CLAUDE.md's naming paragraph, NOTES (decided while building; left for later).
- [ ] **Step 3:** Version 0.10.0, CHANGELOG, tag, push when the user says, `tools/sweep-target.py`.
- [ ] **Step 4: Commit** "Docs: sections and projects on another computer" and "Version: 0.10.0".

## Left out of this stage (ledgered)

- **"Jobs it started" on a host's row** (spec, "The three switches"): stage 2's open part. The machine service knows the laptop's id, the host only its key, so counting them needs the work connection's hello to carry the laptop's id. Not in the spec's stage 4.
- **Changing where a project runs**: stage 5.
- **The phone and the watch with several computers**: stage 6.
