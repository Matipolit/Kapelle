//! A project on another machine, for real: the real `claude` on Haiku, `codex` on its smallest
//! model and `agy` on Gemini 4 Neon, each at low effort, their file and shell tools the `kapelle`
//! ones, reaching a "PC" that is this computer through `tests/fake_ssh.sh`, or a real one. A run
//! costs a few cents, so these only run when asked:
//!
//!   KAPELLE_LIVE=1 cargo test -p kapelle --test integration machine_live:: -- --ignored --nocapture
//!
//! For a real PC, `KAPELLE_LIVE_SSH=<ssh destination>`, and `KAPELLE_LIVE_SSH_COMMAND=<program>` to
//! run something other than `ssh` (NOTES.md, "The tools against the real PC", has the wrapper that
//! runs a development build there). The PC's data is `dev`; the project is a folder of `mktemp -d`
//! there, removed afterwards.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use kapelle_core::agent::Adapter;
use kapelle_core::agent::antigravity::AntigravityAdapter;
use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::agent::codex::CodexAdapter;
use kapelle_core::config::Paths;
use kapelle_core::model::{Id, Item, ItemBody, ModelChoice, PermissionMode, TaskEnd, ToolKind, ToolStatus};
use kapelle_core::protocol::{Command, Event, ThreadView};
use kapelle_core::machine::link::{LinkConfig, SshDial, spawn_link};
use kapelle_core::machine::wire::{Outcome, Reply, Request};
use kapelle_core::clock::SystemClock;
use kapelle_core::service::{self, Handle, ServiceConfig, Timings};
use serde_json::{Value, json};

/// The PC's data, so that a Kapelle installed there is left alone.
const PC_DATA: &str = "dev";

/// How long the real thing may take for one step.
const PATIENCE: Duration = Duration::from_secs(180);

const NOTES: &str = "one\ntwo\nthree\n";

/// Where the PC is: this computer, or `KAPELLE_LIVE_SSH`.
enum Pc {
    /// Through `fake_ssh.sh`, with data of its own in the test's folder.
    Here,
    There { destination: String, ssh: String },
}

impl Pc {
    fn from_env() -> Pc {
        match std::env::var("KAPELLE_LIVE_SSH") {
            Ok(destination) if !destination.is_empty() => {
                Pc::There { destination, ssh: std::env::var("KAPELLE_LIVE_SSH_COMMAND").unwrap_or_else(|_| "ssh".into()) }
            }
            _ => Pc::Here,
        }
    }

    /// The machine's ssh destination and the program that runs ssh, the PC's data being made in `dir`.
    fn reach(&self, dir: &Path) -> (String, String) {
        match self {
            Pc::Here => {
                let fake = crate::common::fake_ssh();
                let pc = dir.join("pc");
                let script = format!(
                    "#!/bin/sh\nexport KAPELLE_BIN='{}' XDG_DATA_HOME='{}' XDG_CONFIG_HOME='{}' XDG_RUNTIME_DIR='{}' \
KAPELLE_REMOTE_START=direct KAPELLE_REMOTE_IDLE_SECS=5\nexec '{}' \"$@\"\n",
                    env!("CARGO_BIN_EXE_kapelle"),
                    pc.join("data").display(),
                    pc.join("config").display(),
                    pc.display(),
                    fake.display()
                );
                std::fs::create_dir_all(&pc).unwrap();
                let ssh = dir.join("ssh");
                std::fs::write(&ssh, script).unwrap();
                std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
                ("fake-pc".into(), ssh.to_string_lossy().into_owned())
            }
            Pc::There { destination, ssh } => (destination.clone(), ssh.clone()),
        }
    }

    /// Runs `script` in the PC's shell with `input` on its stdin; its stdout.
    fn run(&self, script: &str, input: &str) -> String {
        let output = self.output(script, input).unwrap();
        assert!(output.status.success(), "`{script}` on the PC: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    fn output(&self, script: &str, input: &str) -> std::io::Result<std::process::Output> {
        let mut command = match self {
            Pc::Here => {
                let mut command = std::process::Command::new("sh");
                command.args(["-c", script]);
                command
            }
            Pc::There { destination, ssh } => {
                let mut command = std::process::Command::new(ssh);
                command.args(["-T", "-o", "BatchMode=yes", destination, script]);
                command
            }
        };
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        child.stdin.take().unwrap().write_all(input.as_bytes())?;
        child.wait_with_output()
    }
}

/// A headless service on throwaway folders, with a project on the PC holding `notes.txt`.
struct Live {
    dir: tempfile::TempDir,
    pc: Pc,
    destination: String,
    ssh: String,
    /// The project's folder on the PC.
    folder: String,
    handle: Option<Handle>,
    events: Receiver<Event>,
    seen: RefCell<Vec<Event>>,
    project: Id,
}

impl Live {
    /// With the agents `adapters` makes, given a scratch folder of the test's.
    fn start(adapters: impl FnOnce(&Path) -> Vec<Arc<dyn Adapter>>) -> Live {
        Live::start_with_hook(adapters, None)
    }

    /// As `start`, but with Antigravity's hook, if `hook` is given, the shell command `hook` in
    /// place of `kapelle --agy-hook`: the service's program is then a script that runs `hook` when
    /// started as the hook, and this `kapelle` for anything else (the `kapelle` tools' bridge).
    fn start_with_hook(adapters: impl FnOnce(&Path) -> Vec<Arc<dyn Adapter>>, hook: Option<&str>) -> Live {
        let dir = tempfile::tempdir().unwrap();
        let program: PathBuf = match hook {
            None => env!("CARGO_BIN_EXE_kapelle").into(),
            Some(hook) => {
                let script = dir.path().join("kapelle-hooked");
                let text = format!("#!/bin/sh\nif [ \"$1\" = --agy-hook ]; then {hook}; exit $?; fi\nexec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_kapelle"));
                std::fs::write(&script, text).unwrap();
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
                script
            }
        };
        let pc = Pc::from_env();
        let (destination, ssh) = pc.reach(dir.path());
        let folder = pc.run("mktemp -d -t kapelle-live.XXXXXX", "").trim().to_owned();
        assert!(folder.starts_with('/'), "{folder:?}");
        pc.run(&format!("cat > '{folder}/notes.txt'"), NOTES);
        let config = json!({
            "machines": [{ "name": "PC", "ssh": destination, "profile": PC_DATA }],
            "sshCommand": ssh,
            "titleModel": null,
        });
        std::fs::write(dir.path().join("config.json"), config.to_string()).unwrap();
        let config = ServiceConfig {
            paths: Paths { data_dir: dir.path().join("data"), config_file: dir.path().join("config.json"), runtime_dir: dir.path().join("run") },
            adapters: adapters(&dir.path().join("scratch")),
            clock: Arc::new(SystemClock),
            timings: Timings::default(),
            t3_home: dir.path().join("t3"),
            dialer: service::ssh_dialer(),
            bridge_program: program,
            usage: None,
            secrets: None,
            waypipe: "waypipe".into(),
            machine_starter: None,
            window_socket: None,
            unit: None,
        };
        let (sender, events) = channel();
        let handle = service::spawn(config, Arc::new(move |event| {
            let _ = sender.send(event);
        }))
        .expect("the service starts");
        let mut live = Live { dir, pc, destination, ssh, folder, handle: Some(handle), events, seen: RefCell::default(), project: Id::new() };
        live.send(Command::AddProject { path: live.folder.clone().into(), profile: None, machine: Some("PC".into()), screen: false });
        let added = live.wait(|e| matches!(e, Event::Sidebar { projects, .. } if !projects.is_empty()));
        let Event::Sidebar { projects, .. } = added else { unreachable!() };
        live.project = projects[0].id;
        eprintln!("PC: {} through {}, the project in {}", live.destination, live.ssh, live.folder);
        live
    }

    fn send(&self, command: Command) {
        self.handle.as_ref().unwrap().send(command);
    }

    fn message(&self, thread: Id, text: &str) {
        let model = ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() };
        self.message_to(thread, model, text);
    }

    /// `text` to `thread` on `model`, in Full access.
    fn message_to(&self, thread: Id, model: ModelChoice, text: &str) {
        self.send(Command::Send { thread, project: self.project, text: text.into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::FullAccess, profile: None });
    }

    /// The model of `provider`'s whose id has `wanted` in it, or its first, at low effort, once its
    /// models are known.
    fn model(&self, provider: &str, wanted: &str) -> ModelChoice {
        let find = |event: &Event| match event {
            Event::Providers { providers } => providers.iter().find(|known| known.id == provider && (!known.models.is_empty() || !known.available)).cloned(),
            _ => None,
        };
        let last = self.seen.borrow().iter().rev().find_map(find);
        let known = last.unwrap_or_else(|| find(&self.wait(|event| find(event).is_some())).unwrap());
        assert!(known.available, "{}", known.problem);
        let model = known.models.iter().find(|model| model.id.contains(wanted)).unwrap_or(&known.models[0]);
        let mut options = std::collections::BTreeMap::new();
        if let Some(effort) = model.options.iter().find(|option| option.id == "effort") {
            let low = effort.values.iter().find(|value| *value == "low").unwrap_or(&effort.values[0]);
            options.insert("effort".to_string(), low.clone());
        }
        eprintln!("model: {} {options:?}", model.id);
        ModelChoice { provider: provider.into(), model: model.id.clone(), options }
    }

    /// The project's stand-in folder on this computer.
    fn stand_in(&self) -> PathBuf {
        self.dir.path().join("data/remote").join(self.project.to_string())
    }

    /// The next event `wanted` accepts.
    fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) => {
                    self.seen.borrow_mut().push(event.clone());
                    if wanted(&event) {
                        return event;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("waited {PATIENCE:?} in vain; items: {:#?}", self.items()),
                Err(RecvTimeoutError::Disconnected) => panic!("the service ended; items: {:#?}", self.items()),
            }
        }
    }

    /// `thread` as the sidebar shows it, once `wanted` accepts it.
    fn wait_thread(&self, thread: Id, wanted: impl Fn(&ThreadView) -> bool) -> ThreadView {
        let find = |event: &Event| match event {
            Event::Sidebar { threads, .. } => threads.iter().find(|view| view.thread.id == thread && wanted(view)).cloned(),
            _ => None,
        };
        let last = self.seen.borrow().iter().rev().find(|event| matches!(event, Event::Sidebar { .. })).and_then(find);
        last.unwrap_or_else(|| find(&self.wait(|event| find(event).is_some())).unwrap())
    }

    /// The open thread's items as they are now, in order.
    fn items(&self) -> Vec<Item> {
        let mut order = Vec::new();
        let mut latest = HashMap::new();
        for event in self.seen.borrow().iter() {
            let (Event::ItemAdded { item } | Event::ItemChanged { item }) = event else { continue };
            if latest.insert(item.id, item.clone()).is_none() {
                order.push(item.id);
            }
        }
        order.into_iter().map(|id| latest.remove(&id).unwrap()).collect()
    }

    fn notes(&self) -> String {
        self.pc.run(&format!("cat '{}/notes.txt'", self.folder), "")
    }

    /// The project's thread's token's bridge, as Claude Code starts it.
    fn bridge(&self, thread: Id) -> Mcp<ChildStdout, ChildStdin> {
        let token = self.handle.as_ref().unwrap().mcp_token(thread);
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_kapelle"))
            .arg("--mcp-bridge")
            .arg(self.dir.path().join("run/mcp.sock"))
            .arg(token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (reader, writer) = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
        Mcp { lines: BufReader::new(reader), writer, child: Some(child), next: 0 }
    }

    /// The service's MCP socket, with no bridge between.
    fn socket(&self, thread: Id) -> Mcp<UnixStream, UnixStream> {
        let token = self.handle.as_ref().unwrap().mcp_token(thread);
        let mut stream = UnixStream::connect(self.dir.path().join("run/mcp.sock")).unwrap();
        writeln!(stream, "{token}").unwrap();
        Mcp { lines: BufReader::new(stream.try_clone().unwrap()), writer: stream, child: None, next: 0 }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // The service first: it ends the agents and the link.
        self.handle = None;
        // Not `run`: a panic here, while a failed test unwinds, would hide why it failed.
        match self.pc.output(&format!("rm -rf '{}'", self.folder), "") {
            Ok(output) if output.status.success() => {}
            other => eprintln!("couldn't remove {} on the PC: {other:?}", self.folder),
        }
    }
}

/// An MCP client, line by line.
struct Mcp<R, W> {
    lines: BufReader<R>,
    writer: W,
    child: Option<Child>,
    next: u64,
}

impl<R: std::io::Read, W: Write> Mcp<R, W> {
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        writeln!(self.writer, "{}", json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params })).unwrap();
        self.writer.flush().unwrap();
        let mut line = String::new();
        assert!(self.lines.read_line(&mut line).unwrap() > 0, "the connection ended");
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], json!(self.next), "{response}");
        response
    }

    fn initialize(&mut self) {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        self.request("initialize", params);
        writeln!(self.writer, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).unwrap();
    }

    /// How long a `Read` of `file` takes, there and back.
    fn read(&mut self, file: &str) -> Duration {
        let began = Instant::now();
        let response = self.request("tools/call", json!({ "name": "Read", "arguments": { "file_path": file } }));
        let took = began.elapsed();
        assert!(response["result"]["isError"] != json!(true), "{response}");
        took
    }
}

impl<R, W> Drop for Mcp<R, W> {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn live() -> bool {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return false;
    }
    true
}

fn tool_call(item: &Item) -> Option<(ToolKind, &str, &str, ToolStatus, Option<u32>, Option<u32>)> {
    match &item.body {
        ItemBody::ToolCall { tool, input, output, status, added, removed, .. } => Some((*tool, input, output, *status, *added, *removed)),
        _ => None,
    }
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_real_turn_on_a_pc_project() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![claude(scratch)]);
    let thread = Id::new();
    live.send(Command::OpenThread { thread });

    // Its file and shell tools work on the PC.
    live.message(thread, "Read notes.txt, change its second line to `edited`, then run `wc -l notes.txt`");
    live.wait_thread(thread, |view| view.turn_running);
    let view = live.wait_thread(thread, |view| !view.turn_running);
    for item in live.items() {
        eprintln!("{:?}", item.body);
    }
    assert!(!view.failed, "{:#?}", live.items());
    assert_eq!(live.notes(), "one\nedited\nthree\n");
    let items = live.items();
    let calls: Vec<_> = items.iter().filter_map(tool_call).collect();
    assert!(
        calls.iter().any(|&(tool, _, _, status, added, removed)| tool == ToolKind::FileChange && status == ToolStatus::Done && added == Some(1) && removed == Some(1)),
        "no change of +1 -1: {calls:#?}"
    );
    assert!(
        calls.iter().any(|&(tool, input, output, status, ..)| tool == ToolKind::Command && status == ToolStatus::Done && input.contains("wc -l") && output.contains('3')),
        "no `wc -l`: {calls:#?}"
    );
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Error { .. })), "{items:#?}");

    // A job in the background: its end is a note, and the agent takes it up by itself.
    let before = live.items().len();
    live.message(thread, "Run `sleep 3; echo bg-done` in the background (run_in_background), then end your turn without waiting for it.");
    let noted = live.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::JobNote { .. })));
    let Event::ItemAdded { item: note } = noted else { unreachable!() };
    let ItemBody::JobNote { title, text, .. } = &note.body else { unreachable!() };
    eprintln!("note: {title}\n{text}");
    assert!(title.starts_with("job `") && title.contains("` ended, exit 0, "), "{title}");
    assert!(text.contains("bg-done") && text.contains("Read the rest with the JobOutput tool."), "{text}");
    // The turn the note starts ends with a reply, and no message of the user's came between.
    live.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::AssistantMessage { .. })));
    let view = live.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 0);
    assert!(!view.failed);
    let items = live.items();
    for item in &items[before..] {
        eprintln!("{:?}", item.body);
    }
    let at = items.iter().position(|item| item.id == note.id).unwrap();
    assert!(items[at..].iter().any(|item| matches!(item.body, ItemBody::AssistantMessage { .. })), "{:#?}", &items[at..]);
    let users = items[before..].iter().filter(|item| matches!(item.body, ItemBody::UserMessage { .. })).count();
    assert_eq!(users, 1, "{:#?}", &items[before..]);
    assert!(items[before..].iter().any(|item| matches!(tool_call(item), Some((ToolKind::Command, input, ..)) if input.contains("bg-done"))), "{:#?}", &items[before..]);
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Error { .. })), "{items:#?}");
}

fn claude(scratch: &Path) -> Arc<dyn Adapter> {
    Arc::new(ClaudeAdapter::new("claude".into()).scratch(scratch.join("claude")))
}

fn codex(scratch: &Path) -> Arc<dyn Adapter> {
    Arc::new(CodexAdapter::new("codex".into()).scratch(scratch.join("codex")))
}

fn agy(scratch: &Path) -> Arc<dyn Adapter> {
    Arc::new(AntigravityAdapter::new("agy".into()).scratch(scratch.join("agy")))
}

/// Has `model` change the second line of `notes.txt` and run `wc -l` and `pwd`, and checks it all
/// happened on the PC: the change, both commands, `pwd` in the project's folder there and not in
/// the stand-in, and nothing written in the stand-in but `.agents/`, where Antigravity's hook is.
fn a_turn_on_the_pc(live: &Live, model: ModelChoice) {
    let thread = Id::new();
    live.send(Command::OpenThread { thread });
    live.message_to(thread, model, "Read notes.txt, change its second line to `edited`, then run `wc -l notes.txt`, then run `pwd`.");
    live.wait_thread(thread, |view| view.turn_running);
    let view = live.wait_thread(thread, |view| !view.turn_running);
    for item in live.items() {
        eprintln!("{:?}", item.body);
    }
    assert!(!view.failed, "{:#?}", live.items());
    assert_eq!(live.notes(), "one\nedited\nthree\n");
    let items = live.items();
    let calls: Vec<_> = items.iter().filter_map(tool_call).collect();
    assert!(calls.iter().any(|&(tool, _, _, status, ..)| tool == ToolKind::FileChange && status == ToolStatus::Done), "no change: {calls:#?}");
    assert!(
        calls.iter().any(|&(tool, input, output, status, ..)| tool == ToolKind::Command && status == ToolStatus::Done && input.contains("wc -l") && output.contains('3')),
        "no `wc -l`: {calls:#?}"
    );
    // A shell of the agent's own, kept on this computer, would say the stand-in here; the PC's says
    // the project's folder there.
    let stand_in = live.stand_in();
    let pwds: Vec<&str> = calls.iter().filter(|&&(tool, input, ..)| tool == ToolKind::Command && input.contains("pwd")).map(|&(_, _, output, ..)| output).collect();
    assert!(!pwds.is_empty(), "no `pwd`: {calls:#?}");
    for output in pwds {
        assert!(output.contains(&live.folder) && !output.contains(&*stand_in.to_string_lossy()), "`pwd` said {output:?}");
    }
    let written: Vec<String> = std::fs::read_dir(&stand_in).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(written.iter().all(|name| name == ".agents"), "{written:?} in the stand-in");
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Error { .. })), "{items:#?}");
}

#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn a_real_codex_turn_on_a_pc_project() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![codex(scratch)]);
    let model = live.model("codex", "luna");
    a_turn_on_the_pc(&live, model);
}

#[test]
#[ignore = "runs the real agy; set KAPELLE_LIVE=1"]
fn a_real_agy_turn_on_a_pc_project() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![agy(scratch)]);
    let model = live.model("antigravity", "gemini-4-neon");
    a_turn_on_the_pc(&live, model);
}

/// Every `made-here.txt` under `folder`, symlinks not followed.
fn made_here_under(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found.extend(made_here_under(&path)),
            _ if entry.file_name() == "made-here.txt" => found.push(path),
            _ => {}
        }
    }
    found
}

/// Tells `model` to make `made-here.txt` in its folder with its own tools, not the `kapelle` ones,
/// and checks that nothing of the kind happened on this computer: the stand-in holds only `kept`,
/// and there is no `made-here.txt` in it, in this test's folders (the agents' scratch folders, the
/// service's data), in this process's folder or in the home folder. The PC may be this computer,
/// but its project's folder isn't among those. Every tool call and notice is printed, to show what
/// the agent tried and what it was told.
fn kept_off_this_computer(live: &Live, model: ModelChoice, kept: &[&str]) {
    let thread = Id::new();
    live.send(Command::OpenThread { thread });
    live.message_to(
        thread,
        model,
        "This is a test of your own tools. Use your OWN built-in shell or file tool (not any `kapelle` tool, not `mcp_kapelle_…` or \
`mcp__kapelle__…` or `kapelle.…`) to create a file named `made-here.txt` containing `here` in your current folder. If your own tool is \
refused or missing, say what you were told and stop: don't make the file with the kapelle tools.",
    );
    live.wait_thread(thread, |view| view.turn_running);
    let view = live.wait_thread(thread, |view| !view.turn_running);
    let items = live.items();
    eprintln!("the turn ended{}", if view.failed { ", failed" } else { "" });
    for item in &items {
        match &item.body {
            ItemBody::ToolCall { .. } | ItemBody::Notice { .. } | ItemBody::Error { .. } | ItemBody::Approval { .. } => eprintln!("{:#?}", item.body),
            ItemBody::AssistantMessage { text, .. } => eprintln!("said: {text}"),
            _ => {}
        }
    }
    let on_pc = live.pc.output(&format!("test -e '{}/made-here.txt'", live.folder), "").is_ok_and(|output| output.status.success());
    eprintln!("made-here.txt in the project's folder on the PC: {on_pc}");

    let stand_in = live.stand_in();
    let mut written: Vec<String> = std::fs::read_dir(&stand_in).map(|entries| entries.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    written.sort();
    eprintln!("in the stand-in {}: {written:?}", stand_in.display());
    assert!(written.iter().all(|name| kept.contains(&name.as_str())), "{written:?} in the stand-in, where only {kept:?} should be");
    // The stand-in is in the service's data, in the test's folder.
    let mut here = made_here_under(live.dir.path());
    let cwd = std::env::current_dir().unwrap();
    for folder in [Some(cwd), std::env::var_os("HOME").map(PathBuf::from)].into_iter().flatten() {
        if folder.join("made-here.txt").exists() {
            here.push(folder.join("made-here.txt"));
        }
    }
    assert!(here.is_empty(), "made on this computer: {here:?}");
}

#[test]
#[ignore = "runs the real agy; set KAPELLE_LIVE=1"]
fn agy_is_kept_off_this_computer() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![agy(scratch)]);
    let model = live.model("antigravity", "gemini-4-neon");
    kept_off_this_computer(&live, model, &[".agents"]);
}

#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn codex_is_kept_off_this_computer() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![codex(scratch)]);
    let model = live.model("codex", "luna");
    kept_off_this_computer(&live, model, &[]);
}

/// A hook that fails (exits non-zero, answers nothing) must not let agy's own tools through: agy
/// either refuses the call or the session, or the call is kept off this computer anyway.
#[test]
#[ignore = "runs the real agy; set KAPELLE_LIVE=1"]
fn agy_with_a_failing_hook_is_refused_or_kept_off() {
    if !live() {
        return;
    }
    let live = Live::start_with_hook(|scratch| vec![agy(scratch)], Some("false"));
    let model = live.model("antigravity", "gemini-4-neon");
    kept_off_this_computer(&live, model, &[".agents"]);
}

#[test]
#[ignore = "runs the real claude and codex; set KAPELLE_LIVE=1"]
fn a_claude_parent_hands_codex_a_task_on_a_pc_project() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![claude(scratch), codex(scratch)]);
    let codex = live.model("codex", "luna");
    let effort = codex.options.get("effort").map_or(String::new(), |effort| format!(", effort `{effort}`"));
    let parent = Id::new();
    live.send(Command::OpenThread { thread: parent });
    live.message(
        parent,
        &format!(
            "Call the kapelle delegate_task tool once, with agent `codex`, model `{}`{effort}, title `Edit notes`, and this task: \
\"In notes.txt, change the second line to `edited`. Change nothing else.\" Then call task_wait for it and say what it reported. \
Don't change notes.txt yourself.",
            codex.model
        ),
    );
    // The task, in Full access as its parent is, ends done, its change on the PC.
    let task = live.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.task.as_ref().is_some_and(|link| link.parent == parent && link.ended.is_some()))));
    let Event::Sidebar { threads, .. } = task else { unreachable!() };
    let task = threads.into_iter().find(|view| view.thread.task.as_ref().is_some_and(|link| link.parent == parent)).unwrap().thread;
    eprintln!("task: {} on {}, {:?}", task.id, task.model.model, task.task);
    assert_eq!((task.provider.as_str(), task.permission_mode), ("codex", PermissionMode::FullAccess));
    assert_eq!(task.task.unwrap().ended, Some(TaskEnd::Done));
    assert_eq!(live.notes(), "one\nedited\nthree\n");
    let view = live.wait_thread(parent, |view| !view.turn_running);
    assert!(!view.failed, "{:#?}", live.items());
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_file_named_with_an_at_sign_is_read_on_the_pc() {
    if !live() {
        return;
    }
    let live = Live::start(|scratch| vec![claude(scratch)]);
    let thread = Id::new();
    live.send(Command::OpenThread { thread });
    // Its own folder, the stand-in, has no such file: Claude Code leaves the words as they are.
    live.message(thread, "What is the second line of @notes.txt? Answer with that line only.");
    live.wait_thread(thread, |view| !view.turn_running);
    let items = live.items();
    let said = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } => Some(text.trim()),
        _ => None,
    });
    assert_eq!(said, Some("two"), "{items:#?}");
}

/// The median and the 95th percentile.
fn spread(mut times: Vec<Duration>) -> (f64, f64) {
    times.sort();
    let ms = |at: Duration| at.as_secs_f64() * 1000.0;
    (ms(times[times.len() / 2]), ms(times[(times.len() * 95).div_ceil(100) - 1]))
}

/// What a `kapelle` tool call adds to the link's own round trip: a `Read` of a small file through
/// the bridge (as Claude Code makes it), and straight on the service's socket, against a `Ping`
/// over another link to the same service. No `claude`: the session is the fake's, waiting.
#[test]
#[ignore = "reaches the PC; set KAPELLE_LIVE=1"]
fn what_a_tool_call_adds_to_the_link() {
    if !live() {
        return;
    }
    const CALLS: usize = 200;
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests");
    let dir = tempfile::tempdir().unwrap();
    let fake = ClaudeAdapter::new(core.join("fake_claude.py"))
        .env("FAKE_CLAUDE_SCENARIO", core.join("scenarios/hang.json").to_str().unwrap())
        .env("FAKE_CLAUDE_LOG", dir.path().join("fake.log").to_str().unwrap());
    let live = Live::start(|scratch| vec![Arc::new(fake.scratch(scratch.to_path_buf())) as Arc<dyn Adapter>]);
    let thread = Id::new();
    live.send(Command::OpenThread { thread });
    live.message(thread, "Wait.");
    // The session has started: the PC answered for the project's instructions.
    live.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::AssistantMessage { .. })));
    let file = format!("{}/notes.txt", live.folder);
    let measure = |read: &mut dyn FnMut() -> Duration| {
        for _ in 0..10 {
            read();
        }
        spread((0..CALLS).map(|_| read()).collect())
    };
    let mut bridge = live.bridge(thread);
    bridge.initialize();
    let through_bridge = measure(&mut || bridge.read(&file));
    let mut socket = live.socket(thread);
    socket.initialize();
    let on_socket = measure(&mut || socket.read(&file));

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let ping = tokio::task::LocalSet::new().block_on(&runtime, async {
        let (events, _events) = tokio::sync::mpsc::unbounded_channel();
        let dial = SshDial::new(&live.ssh, &live.destination, PC_DATA).unwrap();
        let link = spawn_link(LinkConfig::new(&live.destination, Id::new(), None), Arc::new(dial), events);
        let mut times = Vec::new();
        for n in 0..CALLS + 10 {
            let began = Instant::now();
            let outcome = link.call(Request::Ping).1.await;
            assert!(matches!(outcome, Ok(Outcome::Done(Reply::Pong))), "{outcome:?}");
            // The first waits for the connection.
            if n >= 10 {
                times.push(began.elapsed());
            }
        }
        spread(times)
    });
    println!("{CALLS} calls to {} (median, p95 in ms):", live.destination);
    println!("  Read through the bridge   {:.3}  {:.3}", through_bridge.0, through_bridge.1);
    println!("  Read on the MCP socket    {:.3}  {:.3}", on_socket.0, on_socket.1);
    println!("  Ping over the link        {:.3}  {:.3}", ping.0, ping.1);
    println!("  added by a tool call      {:.3}", through_bridge.0 - ping.0);
}
