# Computers stage 3: Kapelle without a window. Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Kapelle's service keeps running without its window (a systemd user unit), windows open onto it over a local socket, and Quit asks whether to close the window or stop Kapelle.

**Architecture:** A new `core::local` module holds the window socket's messages (4-byte length, then JSON) and the window's side (`local::client`), which connects, reconnects and turns the service's messages into events, as `access::client` does for another Kapelle. The service listens on `window.sock` when `ServiceConfig.window_socket` says where (only `--headless` does). Each window there is a hub client with everything the in-process window may do. `service/unit.rs` writes and enables the user unit. The app's start tries the socket first, then starts the unit if the switch is on, then runs its own service as today.

**Tech Stack:** Rust (tokio, serde_json), Qt/QML (Kirigami), systemd user units.

**Spec:** `docs/superpowers/specs/2026-12-17-kapelle-computers-design.md` ("Kapelle without a window", "The service and its windows", Build order 3).

## Global Constraints

- The socket is `$XDG_RUNTIME_DIR/kapelle/<data>/window.sock` (`Paths::window_socket()`, beside `remote.sock`), mode 0600, in the private runtime folder.
- A window on the socket has no Noise and no switches: it may do everything, settings included.
- A window and the service it opens onto must be the same version (`env!("CARGO_PKG_VERSION")`). A newer window doesn't open onto an older service.
- Copy, verbatim from the spec:
  - "Keep running without a window"
  - "Lingering is off: it stops when you log out of this computer." with [Turn on]
  - "Kapelle keeps running here without its window."
  - "Stop Kapelle on this computer?" with **Close the window** and **Stop Kapelle**
  - "From the next start of Kapelle" with "Restart now" (only when nothing is working)
  - "Kapelle was updated. Restart it to use the new version?" with **Restart now**, **When nothing is working**, **Not now**
- The handover from a window covers `WAYLAND_DISPLAY`, `DISPLAY`, `XDG_*`, `DBUS_SESSION_BUS_ADDRESS` and `SSH_AUTH_SOCK`, and nothing else.
- Never "machine" or "remote" in what the user reads. Never `cargo fmt`.
- A new integration test file goes into `crates/core/tests/main.rs`.

## Review Focus

1. A window connection that drops (a closed laptop lid, a killed window) must leave the service and its turns running, and must free its open thread like any client.
2. The service's own Ctrl+C/SIGTERM must still stop it cleanly with windows connected; a window must not be able to stop the service by closing (`Handle` drop sends `Shutdown` to the *client* thread, and that must never reach the service as a stop).
3. A window of another version must get nothing but the welcome; its Stop/Restart must still work (they are the only messages it may send).
4. A stale `window.sock` left by a killed service must not stop a new start from running (connect refused → removed → today's path).
5. The handover must not set any variable outside the list (a hostile or buggy window can't set `LD_PRELOAD` or `PATH`).

---

### Task 1: The window socket, the service's side

**Files:**
- Create: `crates/core/src/local/mod.rs` (messages, framing), `crates/core/src/service/windows.rs` (listener, admitting, handover)
- Modify: `crates/core/src/lib.rs`, `crates/core/src/config.rs` (`Paths::window_socket`), `crates/core/src/service/mod.rs` (`ServiceConfig.window_socket`, `Internal::Window`, start listening in `run`), `crates/core/src/service/access.rs` (Hub: windows), `crates/core/src/service/dispatch.rs` (full trust), every `ServiceConfig { .. }` literal (main.rs, windowless.rs, tests/common, app tests)
- Test: `crates/core/tests/service_windows.rs` (new, in `tests/main.rs`)

**Interfaces:**
- Produces:
  - `local::Hello { kapelle: String, env: Vec<(String, String)>, raise: Option<Raise> }` where `Raise { activation_token: Option<String> }`
  - `local::Welcome { kapelle: String, windows: u32, working: u32, raised: bool }`
  - `local::Message` (`#[serde(tag = "type")]`): `Hello(Hello)`, `Welcome(Welcome)`, `Command(Box<Command>)`, `Event(Box<Event>)`, `Stop { restart: bool, when_idle: bool }`
  - `local::write(w, &Message) -> io::Result<()>` and `local::read(r) -> io::Result<Option<Message>>`, async, 4-byte big-endian length then JSON, at most `MAX_MESSAGE` (64 MiB)
  - `local::HANDED_OVER: fn(&str) -> bool`, which says whether a variable may be handed over
  - `Paths::window_socket() -> PathBuf`
  - `ServiceConfig.window_socket: Option<PathBuf>`
  - `Hub::add_window(client, sender)`, `Hub::is_window(client) -> bool`; `emit_to(WINDOW, ..)` reaches every window
- [ ] **Step 1: Write the failing tests** in `service_windows.rs`. Each uses a `Harness` whose config has `window_socket: Some(run/window.sock)` (the harness always sets it) and a small raw client: tokio `UnixStream` plus `local::write`/`local::read`.
  - `a_window_is_told_what_the_window_is_told`: hello with our version. The welcome has `kapelle == CARGO_PKG_VERSION`. Then `Providers`, `Settings`, `Sidebar` and `RemoteAccess` events arrive.
  - `a_window_may_change_settings`: `SetTextSize { size: 15 }` from the window gives `Settings` with `text_size == Some(15)`, and the harness's own sink sees it too.
  - `a_window_that_goes_leaves_its_turn_working`: the window opens a thread and sends a message (scenario with a slow turn). The window drops. The turn ends normally in the harness sink, and `is_open` no longer counts the window.
  - `a_window_hands_over_its_session_and_nothing_else`: `env = [("XDG_KAPELLE_TEST", "x"), ("LD_PRELOAD", "/evil.so")]`. The next turn's `session_envs` has `XDG_KAPELLE_TEST=x` and no `LD_PRELOAD`.
- [ ] **Step 2: Run and see them fail**: `cargo test -p kapelle-core --test integration service_windows::`. Expected: compile error (no `local`).
- [ ] **Step 3: Implement.**
  - `local/mod.rs` holds the messages and the framing.
  - `service/windows.rs`:
    - `listen_for_windows()`: binds the socket (removes a stale file first; sets 0600) and spawns a task per connection.
    - The task reads the hello within 15 s and sends `Internal::Window(WindowMessage::Hello { hello, reply })`. It answers the welcome, then copies events to the socket and messages to `Internal::Window(WindowMessage::Command { client, command })` until either side ends, then sends `Gone`.
    - The service gives ids from `access.next_client`. For the same version it registers the client in `Hub` as a window and greets it (`greet`). It sets each handed-over variable that `HANDED_OVER` lets through, on the service thread.
  - `command_from` treats `sink.is_window(client)` as the window.
- [ ] **Step 4: Run** the same command. Expected: 4 passed. Then run the whole core suite. Expected: all pass.
- [ ] **Step 5: Commit** "Window socket: windows onto the service, with everything the window may do".

### Task 2: Stop, restart, raise, and another version

**Files:**
- Modify: `local/mod.rs`, `service/windows.rs`, `service/mod.rs` (stop at the loop's end), `protocol.rs` (`Event::Stopping`, `Event::Raise`, `Event::Service`, `Event::ServiceOutdated`, `Command::StopService`), `service/dispatch.rs` (`StopService` is `Needs::Here`; the in-process window's is ignored)
- Test: `service_windows.rs`, `protocol.rs` unit tests (command and event counts)

**Interfaces:**
- Produces:
  - `Event::Stopping { restart: bool }`: the service is stopping, for its windows and for `--headless`'s sink.
  - `Event::Raise { activation_token: Option<String> }`: a window should show itself.
  - `Event::Service { connected: bool, reason: Option<String> }`: the window's connection to the service on this computer. `local::client` emits it, never the service.
  - `Event::ServiceOutdated { kapelle: String, working: u32 }`: emitted by `local::client` only.
  - `Command::StopService { restart: bool, when_idle: bool }`, which `local::client` sends as `Message::Stop`.
- [ ] **Step 1: Write the failing tests:**
  - `a_window_stops_the_service`: `Stop { restart: false, when_idle: false }` gives `Event::Stopping { restart: false }` in the harness sink, and the handle's thread ends (`h.stop()` returns).
  - `restarting_when_idle_waits_for_the_turn`: a turn is working. `Stop { restart: true, when_idle: true }` gives no `Stopping` while it works (wait 300 ms), then `Stopping { restart: true }` once its `Sidebar` shows it idle.
  - `a_window_of_another_version_gets_only_the_welcome`: hello with `kapelle: "0.0.1"`. The welcome has our version and `working`. No event follows within 300 ms. A `Command` is ignored, and a `Stop` still stops.
  - `a_second_start_raises_the_open_window`: window A is open. Hello B has `raise: Some(..)`, and its welcome has `raised: true`. A gets `Event::Raise` with B's token. With no window open, `raised: false`, and B is admitted as a window.
  - `needs` unit test: `StopService` is `Needs::Here`.
- [ ] **Step 2: Run and see them fail** (compile errors, then assertion failures).
- [ ] **Step 3: Implement.**
  - `Service.stopping: Option<bool>` (restart) and `stop_when_idle: Option<bool>`.
  - After each turn of the loop: if `stop_when_idle` is set and no thread is working (state `Working` that isn't only jobs), emit `Stopping`, then break.
  - A version mismatch never enters the Hub; its task still reads `Stop`.
- [ ] **Step 4: Run** `service_windows::` and the protocol unit tests. Expected: all pass.
- [ ] **Step 5: Commit** "Window socket: stop, restart when idle, raise, and another version".

### Task 3: The window's side

**Files:**
- Create: `crates/core/src/local/client.rs`
- Test: `service_windows.rs`

**Interfaces:**
- Produces:
  - `local::client::spawn(socket: PathBuf, sink: EventSink) -> Handle`: connects with `Hello { env: handed_over_from(std::env::vars()), raise: None }` and stays connected, reconnecting with a backoff from 200 ms to 5 s.
    - Each connection emits `Event::Service { connected: true }`, then `ServiceOutdated` when the version differs (and nothing else from it).
    - A loss emits `Event::Service { connected: false, reason }`.
    - It reopens the open thread (as `access::client::Kept`).
    - `Command::StopService` goes as `Message::Stop`. `Command::Shutdown` or the handle's drop only closes the connection.
  - `local::client::look(socket: &Path, activation_token: Option<String>) -> Look`, which is blocking. `Look::Absent` means no socket, or connection refused, with a stale file removed. `Look::Raised` means a window was raised. `Look::There` means the service runs and this start should be a window.
  - `local::handed_over_from(vars) -> Vec<(String, String)>`.
- [ ] **Step 1: Write the failing tests:**
  - `a_window_comes_back_after_the_service_restarts`: client::spawn with an open thread. `h.restart()` gives `Service { connected: false }`, then `connected: true` and `ThreadOpened` for the same thread again.
  - `closing_a_window_doesnt_stop_the_service`: drop the client handle, then the service still answers a harness command.
  - `look_says_absent_running_or_raised`: no socket gives `Absent`. A stale socket file (bound and dropped `UnixListener`) gives `Absent` and the file is gone. A running service with no window gives `There`; with one window, `Raised`.
  - `an_older_service_is_said_and_stopped_only_when_asked`: a fake server answers a welcome with `kapelle: "0.0.1"`. The client emits `ServiceOutdated { kapelle: "0.0.1", .. }`. `StopService { restart: true, when_idle: false }` reaches the fake as `Stop`.
- [ ] **Step 2: Run and see them fail.**
- [ ] **Step 3: Implement** on its own thread with a current-thread runtime, as `access::client::spawn`.
- [ ] **Step 4: Run** `service_windows::`. Expected: all pass.
- [ ] **Step 5: Commit** "Window socket: the window's side, which comes back after a restart".

### Task 4: The switch and its unit

**Files:**
- Create: `crates/core/src/service/unit.rs`
- Modify: `config.rs` (`Config.keep_running: bool`, serde default, skip if false), `service/mod.rs` (`ServiceConfig.unit: Option<unit::Unit>`, `Internal::UnitDone`), `protocol.rs` (`Command::SetKeepRunning { on }`, `Command::EnableLinger`, `RemoteAccessView.keep_running: KeepRunningView`), `dispatch.rs` (both `Needs::Here`)
- Test: `crates/core/tests/service_windows.rs`, unit tests in `unit.rs`

**Interfaces:**
- Produces:
  - `unit::Unit { dir: PathBuf, program: PathBuf, data: String, systemctl: PathBuf, loginctl: PathBuf, linger_file: PathBuf }` and `Unit::for_user(program, data) -> Option<Unit>`, with `dir` = `~/.config/systemd/user` and `linger_file` = `/var/lib/systemd/linger/<user>`.
  - `unit::name(data) -> String`: `kapelle.service` for `default`, `kapelle-<data>.service` otherwise.
  - `unit::text(program, data) -> String`:
    - `ExecStart="<program>" --headless --data <data> --from-unit`, with `"`, `\` and `%` escaped.
    - `Restart=on-failure`.
    - `WantedBy=default.target`.
  - `KeepRunningView { on: bool, offered: bool, lingering: bool, problem: Option<String> }`
- [ ] **Step 1: Write the failing tests.**
  - Unit tests: `a_unit_runs_this_program_headless` checks the text for a path with a space and a `%`. `a_unit_is_named_after_its_data` checks the names.
  - Integration test `keep_running_installs_and_enables_the_unit`:
    - The fake `systemctl` and `loginctl` are shell scripts that log their arguments.
    - `SetKeepRunning { on: true }` writes the unit file, logs `--user daemon-reload` then `--user enable kapelle-<data>.service`, saves `keepRunning: true`, and gives a `RemoteAccess` view with `keepRunning.on`.
    - `on: false` logs `--user disable …` and removes the file.
    - A fake that exits 1 with stderr gives `keepRunning.problem` holding that stderr, and the switch stays off.
  - `lingering_is_read_and_turned_on`: no linger file means `lingering: false`. `EnableLinger` logs `enable-linger`; then the test makes the file, and the next view says `true`.
- [ ] **Step 2: Run and see them fail.**
- [ ] **Step 3: Implement.** The commands run in `tokio::process` and report through `Internal::UnitDone`, never on the service thread, because `loginctl` may wait on a password prompt.
- [ ] **Step 4: Run** the tests. Expected: pass. Run the whole core suite.
- [ ] **Step 5: Commit** "Keep running without a window: the switch writes and enables a user unit".

### Task 5: The app's start, and `--headless` serving windows

**Files:**
- Create: `crates/app/src/login_env.rs`
- Modify: `crates/app/src/main.rs`, `crates/app/src/windowless.rs` (none needed beyond the new fields), `crates/app/src/ui/mod.rs` (`Backing::Service { socket }`), `crates/app/src/ui/bridge.rs`
- Test: unit tests in `login_env.rs` and `main.rs`

**Interfaces:**
- Consumes: `local::client::{spawn, look}`, `unit::{Unit, name}`, `Event::Stopping`.
- Produces:
  - A plain start (no `--add-project`, `--remote` or other mode) runs `look` first:
    - `Raised` exits 0.
    - `There` runs the window on `Backing::Service`.
    - `Absent` with `keep_running` and the unit file present runs `systemctl --user start <unit>`, waits up to 20 s for `look` to say `There`, then runs the window on it. On failure it logs and runs as today, with the problem shown.
  - `--after <pid>` (internal): waits until that process is gone (at most 30 s) before anything else.
  - `--from-unit` (internal, with `--headless`): takes the login shell's environment first (`login_env::take()`).
  - `--headless` sets `window_socket: Some(paths.window_socket())`. It forwards `instance::Request::Show` as nothing (a window start never comes that way now). Its sink, on `Event::Stopping { restart }`, wakes `wait_for_signal`. After the service ends, `restart` re-executes the program: `argv[0]`, with its arguments.
  - `login_env::parse(bytes) -> Vec<(String, String)>` reads `env -0` output, without `PWD`, `OLDPWD`, `SHLVL`, `_`, `INVOCATION_ID`, `JOURNAL_STREAM`, `NOTIFY_SOCKET`, `MANAGERPID`, `SYSTEMD_EXEC_PID`. `take()` runs `$SHELL -l -c 'env -0'` (a 10 s limit), or the passwd shell when `SHELL` isn't set.
- [ ] **Step 1: Write the failing tests:** `login_env::tests::the_login_shell_says_the_environment` (NUL-separated input with `PATH`, `PWD`, and a value holding `=` and a newline); `main::tests::after_waits_for_a_pid` (a child `sleep 0.3` is waited for; a pid that isn't running returns at once).
- [ ] **Step 2: Run and see them fail**: `cargo test -p kapelle --bin kapelle login_env after_waits`.
- [ ] **Step 3: Implement** as above. `Backing::Service` sets `session.onto_service = true` and `instance: None`.
- [ ] **Step 4: Run** the tests. Expected: pass. Manual check (scratch data):
  - `kapelle --data s3 --headless &`, then `kapelle --data s3` opens a window onto it.
  - Closing the window leaves the headless one running.
  - A second `kapelle --data s3` with the window open raises it and exits.
- [ ] **Step 5: Commit** "A start opens a window onto the running service, or starts its unit".

### Task 6: The window: Quit's question, the update, the switch

**Files:**
- Modify: `crates/app/src/ui/session.rs`, `ui/state.rs`, `ui/backend.rs`, `core/src/window/sidebar.rs` (`stop_question`), `core/src/window/mod.rs` (`UiState.service_note_seen`), `crates/app/src/qml/Main.qml`, `crates/app/src/qml/ComputersPage.qml`
- Test: `crates/app/src/ui/tests.rs`, `core/src/window/sidebar.rs` unit tests, `tools/qml-smoke.sh`

**Interfaces:**
- Produces:
  - Session properties: `onto_service "ontoService": bool`, `service_state "serviceState": String` (why the connection is lost; empty when connected), `service_outdated "serviceOutdated": String` (the older version; empty if none), `service_working "serviceWorking": u32`, `stop_question "stopQuestion": String`, `service_note "serviceNote": bool` (show the one-time line).
  - Slots:
    - `stopService()` sends `StopService { restart: false, when_idle: false }`.
    - `restartService(whenIdle: bool)`.
    - `restartOntoService()`: drops the service, starts `<program> --data <data> --after <pid>`, then the QML quits.
    - `setKeepRunning(on: bool)` and `enableLinger()`.
    - `serviceNoteSeen()`.
  - `sidebar::stop_question(threads, paired: &[PairedView]) -> String`:
    - Examples: "1 thread is working and PC uses this computer." and "2 threads are working and PC and Pixel use this computer."
    - Only one part when the other is empty; "Nothing is working here." when both are.
    - Working is counted as `quit_question` counts it; a paired device is counted when `connected > 0`.
  - `Event::Raise` is handled as `instance::Request::Show`.
- [ ] **Step 1: Write the failing tests:**
  - `stop_question_says_what_works_and_who_uses_this_computer`: the four cases, in sidebar tests.
  - `a_window_onto_an_older_service_asks_to_restart_it` (ui/tests.rs): `ServiceOutdated { kapelle: "0.8.15", working: 2 }` sets `service_outdated` and `service_working`; `Service { connected: true }` clears `service_state`; `Service { connected: false, reason }` sets "Kapelle stopped running on this computer: <reason>. Trying again…".
  - `the_service_note_shows_once`: with `onto_service`, `service_note` is true until `serviceNoteSeen()`, then false, and stays false for a new `Ui` on the same ui file.
- [ ] **Step 2: Run and see them fail**: `cargo test -p kapelle-core sidebar::` and `cargo test -p kapelle --bin kapelle ui::tests::`.
- [ ] **Step 3: Implement.** In the QML:
  - `onClosing` asks nothing when `ontoService`.
  - `StandardKey.Quit`, when `ontoService`, opens a dialog: "Stop Kapelle on this computer?", with `stopQuestion`, **Stop Kapelle** (`Backend.stopService(); Qt.quit()`) and **Close the window** (`Qt.quit()`).
  - An Information line for `serviceNote`, and a Warning line for `serviceState`.
  - The update dialog, with three actions: "Kapelle was updated. Restart it to use the new version?". Its subtitle says "<n> threads are working and will be stopped." when `serviceWorking > 0`. Its actions are **Restart now**, **When nothing is working** (then quit) and **Not now** (quit). It can't be dismissed by other means.
  - ComputersPage's first card gets **Keep running without a window**:
    - Description: "Kapelle goes on working, and paired computers reach it, with no window open."
    - The lingering line, with [Turn on], when on and not lingering.
    - "From the next start of Kapelle", with [Restart now] (enabled when `workingCount == 0`), when on and not `ontoService`.
    - `problem` in an error line.
    - Hidden when `offered` is false.
- [ ] **Step 4: Run** the tests, `tools/qml-smoke.sh` (expected exit 0), and an offscreen shot of the Computers page with the switch on. Look at the shot.
- [ ] **Step 5: Commit** "The window onto a service: Quit asks, an update asks to restart, the switch".

### Task 7: Docs

**Files:**
- Modify: `README.md` (a short "Without a window" section, and the options `--headless` text), `docs/remote-projects.md` if it mentions `--headless`
- [ ] **Step 1:** Write it: what the switch does, lingering, Quit's question, and `--headless` by hand being met the same way.
- [ ] **Step 2: Commit** "Docs: Kapelle without a window".

## Left out of this stage (ledgered)

- **Paging threads in a window onto the service** (spec, "The service and its windows"). The build order doesn't name it for stage 3. A local socket carries a whole thread quickly enough; it is left for stage 4, where the window holds connections to other computers.
- **Show me over `stream`, and "jobs it started"**: stage 2's open parts. They are not this stage's.
