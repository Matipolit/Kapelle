//! Other machines in the laptop's service: one link each, started when first needed, projects
//! added on them once the PC has found their folder, and the machine's id learned and kept.

mod common;
mod remote_common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Harness, send};
use kapelle_core::config::MachineConfig;
use kapelle_core::model::{Id, Project};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, MachineView};
use kapelle_core::remote::link::Dial;
use kapelle_core::service::Dialer;
use remote_common::{Cut, Flaky, MACHINE, Pc, Swap, UNREACHABLE};
use serde_json::{Value, json};

/// Reaches each machine by its ssh destination, counting how often a machine's way was asked for.
struct Ways {
    cuts: HashMap<String, Arc<Cut>>,
    asked: Mutex<HashMap<String, usize>>,
    calls: AtomicUsize,
}

impl Ways {
    fn new(pcs: &[(&str, &Pc)]) -> Arc<Ways> {
        let cuts = pcs.iter().map(|(ssh, pc)| (ssh.to_string(), Cut::new(&pc.paths))).collect();
        Arc::new(Ways { cuts, asked: Mutex::default(), calls: AtomicUsize::new(0) })
    }

    fn dialer(self: &Arc<Ways>) -> Dialer {
        let ways = self.clone();
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| {
            ways.calls.fetch_add(1, Ordering::SeqCst);
            *ways.asked.lock().unwrap().entry(machine.ssh.clone()).or_default() += 1;
            let cut = ways.cuts.get(&machine.ssh).ok_or_else(|| format!("no way to {}", machine.ssh))?;
            Ok(cut.clone() as Arc<dyn Dial>)
        })
    }

    fn cut(&self, ssh: &str) -> &Cut {
        &self.cuts[ssh]
    }

    fn asked(&self, ssh: &str) -> usize {
        self.asked.lock().unwrap().get(ssh).copied().unwrap_or(0)
    }
}

/// A config with these machines, as `{name, ssh, …}` objects.
fn config_with(machines: Value) -> Value {
    json!({ "machines": machines })
}

fn add_on(h: &Harness, path: &Path, machine: &str) {
    h.send(Command::AddProject { path: path.to_path_buf(), profile: None, machine: Some(machine.into()) });
}

/// The machines as the next `Machines` event that `wanted` accepts shows them.
fn machines(h: &Harness, wanted: impl Fn(&[MachineView]) -> bool) -> Vec<MachineView> {
    let event = h.wait(|e| matches!(e, Event::Machines { machines } if wanted(machines)));
    let Event::Machines { machines } = event else { unreachable!() };
    machines
}

/// The machines as the newest `Machines` event that `wanted` accepts shows them, seen or to come.
fn machines_seen(h: &Harness, wanted: impl Fn(&[MachineView]) -> bool) -> Vec<MachineView> {
    let event = h.seen_or_wait(|e| matches!(e, Event::Machines { machines } if wanted(machines)));
    let Event::Machines { machines } = event else { unreachable!() };
    machines
}

fn connected(machines: &[MachineView], name: &str) -> bool {
    machines.iter().any(|m| m.name == name && m.connected)
}

/// The projects, once the sidebar has `count`.
fn projects(h: &Harness, count: usize) -> Vec<Project> {
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == count));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    projects
}

fn problem(h: &Harness) -> String {
    let Event::Problem { message } = h.wait(|e| matches!(e, Event::Problem { .. })) else { unreachable!() };
    message
}

#[test]
fn add_project_on_machine_checks_folder_on_pc() {
    let pc = Pc::start(MACHINE);
    let real = pc.folder("work/kapelle");
    std::os::unix::fs::symlink(&real, pc.dir.path().join("work/link")).unwrap();
    let ways = Ways::new(&[("pc", &pc)]);
    let work = Id::new();
    let config = json!({
        "machines": [{ "name": "PC", "ssh": "pc" }],
        "profiles": [{ "id": Id::new(), "name": "Home" }, { "id": work, "name": "Work" }],
    });
    let h = Harness::with_config("turn", config, ways.dialer());
    // Through a link: the PC answers with the folder's real path, which is the one kept.
    let given = pc.dir.path().join("work/link");
    h.send(Command::AddProject { path: given, profile: Some(work), machine: Some("PC".into()) });
    let projects = projects(&h, 2);
    let added = projects.iter().find(|p| p.id != h.project()).unwrap();
    assert_eq!(added.machine, MACHINE);
    assert_eq!(added.path, std::fs::canonicalize(&real).unwrap());
    assert_eq!(added.title, "kapelle");
    assert_eq!(added.profile, Some(work));
    // The local project is this computer's, not the PC's.
    let local = projects.iter().find(|p| p.id == h.project()).unwrap();
    assert_ne!(local.machine, MACHINE);
    // Added again, by its real path: the same project.
    add_on(&h, &real, "PC");
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    assert_eq!(h.sidebar().0.len(), 2);
}

#[test]
fn add_project_on_missing_folder_is_a_problem() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let missing = pc.dir.path().join("nowhere");
    add_on(&h, &missing, "PC");
    let message = problem(&h);
    assert!(message.starts_with(&format!("{} isn't a folder on ", missing.display())), "{message}");
    // A machine Kapelle doesn't know of.
    add_on(&h, pc.dir.path(), "Lab");
    assert_eq!(problem(&h), "No machine is named Lab in Kapelle's settings.");
    assert_eq!(ways.asked("pc"), 1);
    assert_eq!(h.sidebar().0.len(), 1);
}

#[test]
fn machine_id_is_saved_on_first_connect() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let config = json!({
        "textSize": 13,
        "fromALaterKapelle": { "kept": true },
        "machines": [{ "name": "PC", "ssh": "pc", "profile": "dev" }, { "name": "Lab", "ssh": "lab" }],
    });
    let mut h = Harness::with_config("turn", config, ways.dialer());
    let before = machines_seen(&h, |m| m.len() == 2);
    assert_eq!(before.iter().map(|m| (m.name.as_str(), m.id, m.connected)).collect::<Vec<_>>(), [("PC", None, false), ("Lab", None, false)]);
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let after = machines(&h, |m| connected(m, "PC"));
    assert_eq!(after[0].id, Some(MACHINE));
    // Saved beside whatever else the file had, this Kapelle's or not.
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.config_file()).unwrap()).unwrap();
    assert_eq!(saved["machines"][0]["id"], json!(MACHINE));
    assert_eq!(saved["machines"][0]["profile"], "dev");
    assert_eq!(saved["machines"][1]["id"], Value::Null);
    assert_eq!(saved["textSize"], 13);
    assert_eq!(saved["fromALaterKapelle"], json!({ "kept": true }));
    // Known from the start next time.
    h.restart();
    let known = machines(&h, |m| m.len() == 2);
    assert_eq!((known[0].id, known[0].connected), (Some(MACHINE), false));
}

#[test]
fn a_machine_answering_as_another_is_refused() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let before = Id::new();
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc", "id": before }])), ways.dialer());
    add_on(&h, &pc.folder("work"), "PC");
    let message = problem(&h);
    assert!(message.contains("answered as a different computer"), "{message}");
    let shown = machines_seen(&h, |m| m[0].reason.is_some());
    assert_eq!((shown[0].connected, shown[0].id, shown[0].reason.as_deref()), (false, Some(before), Some(message.as_str())));
    // Nothing was added, and the id it had stays.
    assert_eq!(h.sidebar().0.len(), 1);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.config_file()).unwrap()).unwrap();
    assert_eq!(saved["machines"][0]["id"], json!(before));
}

#[test]
fn machines_event_on_disconnect_and_reconnect() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    add_on(&h, &pc.folder("work"), "PC");
    let up = machines(&h, |m| connected(m, "PC"));
    assert_eq!(up[0].reason, None);
    ways.cut("pc").cut();
    let down = machines(&h, |m| !connected(m, "PC"));
    assert!(down[0].reason.as_deref().is_some_and(|reason| reason.contains("PC")), "{down:?}");
    assert!(down[0].since >= up[0].since);
    // At once, without waiting for the next try.
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let again = machines(&h, |m| connected(m, "PC"));
    assert_eq!((again[0].reason.as_deref(), again[0].id), (None, Some(MACHINE)));
    assert!(again[0].since >= down[0].since);
    assert_eq!((ways.asked("pc"), ways.cut("pc").dials()), (1, 2));
}

#[test]
fn one_link_per_machine() {
    const LAB: Id = Id(uuid::Uuid::from_bytes([0x1a; 16]));
    let (pc, lab) = (Pc::start(MACHINE), Pc::start(LAB));
    let ways = Ways::new(&[("pc", &pc), ("lab", &lab)]);
    let config = config_with(json!([{ "name": "PC", "ssh": "pc" }, { "name": "Lab", "ssh": "lab" }]));
    let h = Harness::with_config("turn", config, ways.dialer());
    add_on(&h, &pc.folder("one"), "PC");
    add_on(&h, &pc.folder("two"), "PC");
    add_on(&h, &lab.folder("three"), "Lab");
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let projects = projects(&h, 4);
    let on = |title: &str| projects.iter().find(|p| p.title == title).unwrap().machine;
    assert_eq!((on("one"), on("two"), on("three")), (MACHINE, MACHINE, LAB));
    assert_eq!((ways.asked("pc"), ways.asked("lab")), (1, 1));
    assert_eq!((ways.cut("pc").dials(), ways.cut("lab").dials()), (1, 1));
    assert_eq!(ways.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn the_reader_leaves_pc_projects_for_later() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    add_on(&h, &folder, "PC");
    let project = projects(&h, 2).into_iter().find(|p| p.id != h.project()).unwrap().id;
    let later = "Reading files on PC comes in a later version.";
    let request = Id::new();
    h.send(Command::ReadFile { request, project, thread: None, target: "notes.md".into() });
    let opened = h.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request));
    let Event::FileOpened { body, .. } = opened else { unreachable!() };
    assert_eq!(body, FileBody::Unreadable { message: later.into() });
    h.send(Command::ReadImage { project, thread: None, target: "shot.png".into() });
    let read = h.wait(|e| matches!(e, Event::ImageRead { .. }));
    let Event::ImageRead { body, .. } = read else { unreachable!() };
    assert_eq!(body, ImageBody::Unreadable { message: later.into() });
}

/// What Kapelle says of a PC that answers as another computer.
const ANOTHER: &str = "PC answered as a different computer than before, so Kapelle won't send it anything. If that is expected, remove the machine and add it again.";

/// A thread's agent, calling the `kapelle` tools through the MCP socket.
struct Agent {
    lines: BufReader<UnixStream>,
    stream: UnixStream,
}

impl Agent {
    fn connect(h: &Harness, thread: Id) -> Agent {
        let mut stream = UnixStream::connect(h.mcp_socket()).expect("the service listens for MCP");
        writeln!(stream, "{}", h.mcp_token(thread)).unwrap();
        let mut agent = Agent { lines: BufReader::new(stream.try_clone().unwrap()), stream };
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        agent.write(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params }));
        agent.answer(Duration::from_secs(10)).expect("initialized");
        agent.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        agent
    }

    fn write(&mut self, message: &Value) {
        writeln!(self.stream, "{message}").unwrap();
    }

    fn call(&mut self, id: u64, name: &str, arguments: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
    }

    /// The next message, if one comes within `within`.
    fn answer(&mut self, within: Duration) -> Option<Value> {
        self.stream.set_read_timeout(Some(within)).unwrap();
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(read) => {
                assert!(read > 0, "the connection ended");
                Some(serde_json::from_str(&line).unwrap())
            }
            Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => None,
            Err(err) => panic!("{err}"),
        }
    }
}

#[test]
fn a_refused_machine_waits_again_after_a_failed_reconnect() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let flaky = Flaky::new(swap.clone());
    let h = Harness::with_config("hang", config_with(json!([{ "name": "PC", "ssh": "pc" }])), flaky.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.txt"), "kept\n").unwrap();
    add_on(&h, &folder, "PC");
    let project = projects(&h, 2).into_iter().find(|p| p.id != h.project()).unwrap().id;
    let thread = Id::new();
    h.send(send(thread, project, "Work."));
    h.wait_thread(thread, |view| view.turn_running);
    let mut agent = Agent::connect(&h, thread);
    // Refused: a call fails at once rather than wait for good.
    swap.to(&other);
    machines(&h, |m| m[0].reason.as_deref() == Some(ANOTHER));
    agent.call(2, "Read", json!({ "file_path": "notes.txt" }));
    let refused = agent.answer(Duration::from_secs(2)).expect("answered at once");
    assert_eq!(refused["result"], json!({ "content": [{ "type": "text", "text": ANOTHER }], "isError": true }));
    // Reconnect, and the try fails: what it is is no longer known, so calls wait for it again.
    flaky.set_down(true);
    h.send(Command::ReconnectMachine { name: "PC".into() });
    machines(&h, |m| m[0].reason.as_deref() == Some(UNREACHABLE));
    agent.call(3, "Read", json!({ "file_path": "notes.txt" }));
    assert_eq!(agent.answer(Duration::from_millis(300)), None, "the call waits for the PC");
    // The PC is back, as itself: the call is answered.
    swap.to(&pc);
    flaky.set_down(false);
    let read = agent.answer(Duration::from_secs(10)).expect("answered once the PC is back");
    assert_eq!(read["id"], 3, "{read}");
    assert_eq!(read["result"]["isError"], json!(false), "{read}");
    assert!(read["result"]["content"][0]["text"].as_str().is_some_and(|text| text.contains("kept")), "{read}");
}
