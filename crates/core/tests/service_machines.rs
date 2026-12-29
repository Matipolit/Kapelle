//! Other machines in the laptop's service: one link each, started when first needed, projects
//! added on them once the PC has found their folder, and the machine's id learned and kept.

use crate::common;
use crate::machine_common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Harness, send};
use kapelle_core::config::MachineConfig;
use kapelle_core::files::MAX_FILE_BYTES;
use kapelle_core::model::{Id, ItemBody, Project};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, MachineCheck, MachineView};
use kapelle_core::machine::link::Dial;
use kapelle_core::clock::Clock;
use kapelle_core::service::Dialer;
use kapelle_core::protocol::UNKNOWN_MACHINE_PROBLEM;
use machine_common::{BeforeReadFile, Cut, Flaky, Gate, MACHINE, Newer, Pc, Swap, UNREACHABLE};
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
    h.send(Command::AddProject { path: path.to_path_buf(), profile: None, machine: Some(machine.into()), screen: false });
}

/// The machines as the next `Machines` event that `wanted` accepts shows them.
fn machines(h: &Harness, wanted: impl Fn(&[MachineView]) -> bool) -> Vec<MachineView> {
    let event = h.wait(|e| matches!(e, Event::Machines { machines, .. } if wanted(machines)));
    let Event::Machines { machines, .. } = event else { unreachable!() };
    machines
}

/// The machines as the newest `Machines` event that `wanted` accepts shows them, seen or to come.
fn machines_seen(h: &Harness, wanted: impl Fn(&[MachineView]) -> bool) -> Vec<MachineView> {
    let event = h.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if wanted(machines)));
    let Event::Machines { machines, .. } = event else { unreachable!() };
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
    h.send(Command::AddProject { path: given, profile: Some(work), machine: Some("PC".into()), screen: false });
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
    assert_eq!(problem(&h), "No computer is named Lab in Kapelle's settings.");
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

/// The project on the PC, once `folder` there is added as one.
fn project_on(h: &Harness, folder: &Path) -> Id {
    add_on(h, folder, "PC");
    projects(h, 2).into_iter().find(|p| p.id != h.project()).unwrap().id
}

/// What the reader is told of `target` in `project`: the path, how it is shown, the line, whether
/// it is Markdown, and the file.
fn opened(h: &Harness, project: Id, target: &str) -> (PathBuf, String, Option<u32>, bool, FileBody) {
    let request = Id::new();
    h.send(Command::ReadFile { request, project, thread: None, target: target.into() });
    let event = h.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request));
    let Event::FileOpened { path, display, line, markdown, body, .. } = event else { unreachable!() };
    (path, display, line, markdown, body)
}

/// The image `target` in `project`, as the window is told it.
fn image(h: &Harness, project: Id, target: &str) -> ImageBody {
    h.send(Command::ReadImage { project, thread: None, target: target.into() });
    let event = h.wait(|e| matches!(e, Event::ImageRead { target: t, .. } if t == target));
    let Event::ImageRead { body, .. } = event else { unreachable!() };
    body
}

#[test]
fn the_reader_reads_files_on_the_pc() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    std::fs::create_dir(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/a.rs"), "fn a() {}\n\nfn b() {}\n").unwrap();
    std::fs::write(folder.join("big.log"), vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
    std::fs::write(folder.join("blob"), b"a\0b").unwrap();
    std::fs::write(pc.home.join("notes.md"), "At home.\n").unwrap();
    let project = project_on(&h, &folder);
    assert_eq!(opened(&h, project, "notes.md"), (folder.join("notes.md"), "notes.md".into(), None, true, FileBody::Text { text: "# Notes\n".into() }));
    let source = FileBody::Text { text: "fn a() {}\n\nfn b() {}\n".into() };
    assert_eq!(opened(&h, project, "src/a.rs:3"), (folder.join("src/a.rs"), "src/a.rs".into(), Some(3), false, source));
    assert_eq!(opened(&h, project, "gone.md").4, FileBody::Missing);
    assert_eq!(opened(&h, project, "src").4, FileBody::Unreadable { message: "It is a folder.".into() });
    assert_eq!(opened(&h, project, "big.log").4, FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
    assert_eq!(opened(&h, project, "blob").4, FileBody::NotText);
    // `~` is the PC's home, not this computer's.
    let home = pc.home.join("notes.md");
    assert_eq!(opened(&h, project, "~/notes.md"), (home.clone(), home.display().to_string(), None, true, FileBody::Text { text: "At home.\n".into() }));
}

#[test]
fn the_files_on_the_pc_are_listed() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::create_dir(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/a.rs"), "").unwrap();
    std::fs::write(folder.join(".env"), "").unwrap();
    let project = project_on(&h, &folder);
    let listed = || {
        let request = Id::new();
        h.send(Command::ListFiles { request, project, thread: None });
        let Event::FilesListed { paths, problem, .. } = h.wait(|e| matches!(e, Event::FilesListed { request: r, .. } if *r == request)) else { unreachable!() };
        (paths, problem)
    };
    assert_eq!(listed(), (vec!["src/".to_string(), "src/a.rs".into()], None));
    std::fs::remove_dir_all(&folder).unwrap();
    let (paths, problem) = listed();
    assert!(paths.is_empty() && problem.unwrap().starts_with(&format!("{} can't be read", folder.display())));
}

#[test]
fn images_on_the_pc_are_shown() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::create_dir(folder.join("shots")).unwrap();
    std::fs::write(folder.join("shots/a.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    std::fs::write(folder.join("notes.txt"), "not a picture").unwrap();
    std::fs::write(pc.home.join("b.png"), b"\x89PNG\r\n\x1a\nhome").unwrap();
    let project = project_on(&h, &folder);
    assert_eq!(image(&h, project, "shots/a.png"), ImageBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
    assert_eq!(image(&h, project, "~/b.png"), ImageBody::Image { url: "data:image/png;base64,iVBORw0KGgpob21l".into() });
    assert_eq!(image(&h, project, "gone.png"), ImageBody::Missing);
    assert_eq!(image(&h, project, "notes.txt"), ImageBody::NotImage);
    assert_eq!(image(&h, project, "shots"), ImageBody::NotImage);
}

#[test]
fn big_renders_on_the_pc_are_shown() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::create_dir(folder.join("render")).unwrap();
    let png = b"\x89PNG\r\n\x1a\n".as_slice();
    // Over the text limit, as a render often is.
    std::fs::write(folder.join("render/kz10.png"), [png, &vec![0; MAX_FILE_BYTES as usize]].concat()).unwrap();
    // Over what a PC is asked for, under what is shown here: its size alone comes.
    std::fs::write(folder.join("render/huge.png"), [png, &vec![0; 16 << 20]].concat()).unwrap();
    std::fs::write(folder.join("render/fake.png"), "not a picture").unwrap();
    std::fs::write(folder.join("render/noname"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    std::fs::create_dir(folder.join("render/frames.png")).unwrap();
    let project = project_on(&h, &folder);
    assert!(matches!(opened(&h, project, "render/kz10.png").4, FileBody::Image { url } if url.starts_with("data:image/png;base64,")));
    assert!(matches!(opened(&h, project, "render/huge.png").4, FileBody::TooLarge { bytes } if bytes > MAX_FILE_BYTES));
    assert_eq!(opened(&h, project, "render/fake.png").4, FileBody::NotImage);
    assert_eq!(opened(&h, project, "render/noname").4, FileBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
    assert_eq!(opened(&h, project, "render/frames.png").4, FileBody::Unreadable { message: "It is a folder.".into() });
}

#[test]
fn the_reader_says_when_the_pc_is_disconnected() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    let project = project_on(&h, &folder);
    gate.close();
    gate.cut.cut();
    machines(&h, |m| m[0].linked && !m[0].connected && m[0].reason.is_some());
    // At once, though a PC is waited for 35 s.
    let asked = Instant::now();
    let away = "PC is disconnected; its files can be read once it is back.";
    assert_eq!(opened(&h, project, "notes.md"), (folder.join("notes.md"), "notes.md".into(), None, true, FileBody::Unreadable { message: away.into() }));
    assert_eq!(image(&h, project, "a.png"), ImageBody::Unreadable { message: away.into() });
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    // Back, it is read.
    gate.open();
    machines(&h, |m| connected(m, "PC"));
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Text { text: "# Notes\n".into() });
}

#[test]
fn the_reader_doesnt_read_here_for_a_project_whose_machine_left_the_settings() {
    // The fake PC's folders are on this computer too: read here, the file would be found.
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let mut h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    let project = project_on(&h, &folder);
    // Taken out of config.json by hand; or there without its id, under any name.
    let gone = FileBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() };
    for machines in [json!([]), json!([{ "name": "another machine", "ssh": "pc" }])] {
        h.stop();
        std::fs::write(h.config_file(), serde_json::to_string(&config_with(machines)).unwrap()).unwrap();
        h.restart();
        h.wait(|e| matches!(e, Event::Sidebar { .. }));
        assert_eq!(opened(&h, project, "notes.md").4, gone);
        assert_eq!(image(&h, project, "a.png"), ImageBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() });
    }
}

#[test]
fn the_reader_gives_up_on_a_pc_that_doesnt_answer() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let mut h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer(), Duration::from_millis(300));
    let folder = pc.folder("work");
    let project = project_on(&h, &folder);
    // Started again, Kapelle has no link to the PC until the reader needs one, and the PC hangs.
    gate.close();
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let late = "PC didn't answer in time.";
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Unreadable { message: late.into() });
    // Its link is there now, still on its first dial, with nothing to say why: it is waited for
    // again, not called disconnected.
    assert_eq!(image(&h, project, "a.png"), ImageBody::Unreadable { message: late.into() });
}

#[test]
fn what_was_sent_with_a_message_is_read_here_whichever_computer_the_project_is_on() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let project = project_on(&h, &pc.folder("work"));
    std::fs::create_dir_all(h.pasted_dir()).unwrap();
    let pasted = h.pasted_dir().join("a.png");
    std::fs::write(&pasted, b"\x89PNG\r\n\x1a\nrest").unwrap();
    let body = image(&h, project, &pasted.display().to_string());
    assert!(matches!(body, ImageBody::Image { .. }), "{body:?}");
    let attached = h.paths().attached_dir().join("t/report.txt");
    std::fs::create_dir_all(attached.parent().unwrap()).unwrap();
    std::fs::write(&attached, "sent").unwrap();
    assert_eq!(opened(&h, project, &attached.display().to_string()).4, FileBody::Text { text: "sent".into() });
}

#[test]
fn reads_during_a_first_dial_wait_for_it() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let mut h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    std::fs::write(folder.join("a.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    let project = project_on(&h, &folder);
    gate.close();
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    // The first read starts the link; the others come while it dials.
    let (first, second) = (Id::new(), Id::new());
    h.send(Command::ReadFile { request: first, project, thread: None, target: "notes.md".into() });
    h.send(Command::ReadImage { project, thread: None, target: "a.png".into() });
    h.send(Command::ReadFile { request: second, project, thread: None, target: "notes.md".into() });
    h.settle(Duration::from_millis(300));
    assert!(!h.history().iter().any(|e| matches!(e, Event::FileOpened { .. } | Event::ImageRead { .. })), "answered before the PC was reached");
    gate.open();
    for request in [first, second] {
        let event = h.seen_or_wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request));
        let Event::FileOpened { body, .. } = event else { unreachable!() };
        assert_eq!(body, FileBody::Text { text: "# Notes\n".into() });
    }
    let event = h.seen_or_wait(|e| matches!(e, Event::ImageRead { .. }));
    let Event::ImageRead { body, .. } = event else { unreachable!() };
    assert_eq!(body, ImageBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
}

#[test]
fn the_reader_gives_the_refusal_of_a_pc() {
    let pc = Pc::start(MACHINE);
    let swap = Swap::new(&pc);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), swap.dialer());
    let folder = pc.folder("work");
    let project = project_on(&h, &folder);
    let other = Pc::start(Id::new());
    swap.to(&other);
    machines_seen(&h, |m| m[0].refused);
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Unreadable { message: ANOTHER.into() });
    assert_eq!(image(&h, project, "a.png"), ImageBody::Unreadable { message: ANOTHER.into() });
}

#[test]
fn the_reader_asks_to_update_a_pc_that_doesnt_know_it() {
    let pc = Pc::start(MACHINE);
    let older = BeforeReadFile::new(&pc);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), older.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    let project = project_on(&h, &folder);
    let update = format!("The Kapelle on this PC is {} and doesn't know this request; update it.", env!("CARGO_PKG_VERSION"));
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Unreadable { message: update.clone() });
    assert_eq!(image(&h, project, "a.png"), ImageBody::Unreadable { message: update });
}

/// What Kapelle says of a PC that answers as another computer.
const ANOTHER: &str = "PC answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Computers.";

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

// ---- The machines in the settings

/// The config file as it is now.
fn saved(h: &Harness) -> Value {
    serde_json::from_str(&std::fs::read_to_string(h.config_file()).unwrap()).unwrap()
}

fn named<'a>(machines: &'a [MachineView], name: &str) -> &'a MachineView {
    machines.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no {name} in {machines:?}"))
}

#[test]
fn machines_are_added_edited_and_removed() {
    let known = Id::new();
    let config = json!({ "textSize": 13, "machines": [{ "name": "PC", "ssh": "pc", "id": known }] });
    let h = Harness::with_config("turn", config, Ways::new(&[]).dialer());
    h.send(Command::AddMachine { name: " Lab ".into(), ssh: "me@lab.lan".into(), data: Some("dev".into()) });
    let shown = machines(&h, |m| m.len() == 2);
    let lab = named(&shown, "Lab");
    assert_eq!((lab.ssh.as_str(), lab.data.as_deref(), lab.id, lab.linked, lab.connected), ("me@lab.lan", Some("dev"), None, false, false));
    let file = saved(&h);
    assert_eq!(file["machines"][1], json!({ "name": "Lab", "ssh": "me@lab.lan", "profile": "dev", "id": null }));
    assert_eq!(file["textSize"], 13);
    // Renamed and reached another way; empty data is `default`.
    h.send(Command::EditMachine { name: "Lab".into(), new_name: "Lab 2".into(), ssh: "lab2".into(), data: Some(String::new()) });
    let shown = machines(&h, |m| m.iter().any(|m| m.name == "Lab 2"));
    let lab = named(&shown, "Lab 2");
    assert_eq!((lab.ssh.as_str(), lab.data.as_deref()), ("lab2", None));
    assert_eq!(saved(&h)["machines"][1], json!({ "name": "Lab 2", "ssh": "lab2", "profile": null, "id": null }));
    // Renamed, a machine keeps the id it answered with.
    h.send(Command::EditMachine { name: "PC".into(), new_name: "Box".into(), ssh: "pc".into(), data: None });
    let shown = machines(&h, |m| m.iter().any(|m| m.name == "Box"));
    assert_eq!((named(&shown, "Box").id, named(&shown, "Box").ssh.as_str()), (Some(known), "pc"));
    assert_eq!(saved(&h)["machines"][0], json!({ "name": "Box", "ssh": "pc", "profile": null, "id": known }));
    // Reached another way with no project on it, it is what that way finds: its id is learned again.
    h.send(Command::EditMachine { name: "Box".into(), new_name: "Box".into(), ssh: "box".into(), data: Some("work".into()) });
    let shown = machines(&h, |m| m.iter().any(|m| m.name == "Box" && m.ssh == "box"));
    assert_eq!(named(&shown, "Box").id, None);
    assert_eq!(saved(&h)["machines"][0], json!({ "name": "Box", "ssh": "box", "profile": "work", "id": null }));
    h.send(Command::RemoveMachine { name: "Lab 2".into() });
    let shown = machines(&h, |m| m.len() == 1);
    assert_eq!(shown[0].name, "Box");
    let file = saved(&h);
    assert_eq!(file["machines"].as_array().unwrap().len(), 1);
    assert_eq!(file["textSize"], 13);
}

#[test]
fn machine_settings_are_checked() {
    let config = config_with(json!([{ "name": "PC", "ssh": "pc" }, { "name": "Lab", "ssh": "lab" }]));
    let h = Harness::with_config("turn", config, Ways::new(&[]).dialer());
    let before = std::fs::read_to_string(h.config_file()).unwrap();
    let add = |name: &str, ssh: &str, data: Option<&str>| Command::AddMachine { name: name.into(), ssh: ssh.into(), data: data.map(str::to_owned) };
    let edit = |new_name: &str, ssh: &str, data: Option<&str>| Command::EditMachine { name: "PC".into(), new_name: new_name.into(), ssh: ssh.into(), data: data.map(str::to_owned) };
    let checks = [
        (add(" ", "box", None), "A computer needs a name."),
        (add("a:b", "box", None), "A computer's name can't have \":\" in it."),
        (add("Lab", "box", None), "There is already a computer named Lab."),
        (add("Box", "-x", None), "\"-x\" isn't an ssh destination: it is a host name or an alias from ~/.ssh/config, and can't start with -."),
        (add("Box", "box", Some("a b")), "A profile used on another computer is named with letters A to Z, digits, - and _ only; \"a b\" isn't."),
        (edit("", "pc", None), "A computer needs a name."),
        (edit("a:b", "pc", None), "A computer's name can't have \":\" in it."),
        (edit("Lab", "pc", None), "There is already a computer named Lab."),
        (edit("PC", "-x", None), "\"-x\" isn't an ssh destination: it is a host name or an alias from ~/.ssh/config, and can't start with -."),
        (edit("PC", "pc", Some("a b")), "A profile used on another computer is named with letters A to Z, digits, - and _ only; \"a b\" isn't."),
        (Command::EditMachine { name: "Gone".into(), new_name: "Gone".into(), ssh: "gone".into(), data: None }, "No computer is named Gone in Kapelle's settings."),
        (Command::RemoveMachine { name: "Gone".into() }, "No computer is named Gone in Kapelle's settings."),
    ];
    for (command, copy) in checks {
        h.send(command);
        assert_eq!(problem(&h), copy);
    }
    assert_eq!(std::fs::read_to_string(h.config_file()).unwrap(), before);
    assert!(!h.history().iter().any(|e| matches!(e, Event::Machines { machines, .. } if machines.len() != 2 || machines[0].name != "PC")));
}

#[test]
fn a_machine_with_projects_isnt_removed() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    add_on(&h, &pc.folder("work"), "PC");
    projects(&h, 2);
    let before = std::fs::read_to_string(h.config_file()).unwrap();
    h.send(Command::RemoveMachine { name: "PC".into() });
    assert_eq!(problem(&h), "PC still has projects: work. Remove them first.");
    assert_eq!(std::fs::read_to_string(h.config_file()).unwrap(), before);
}

/// What the background jobs here run: they wait for `go` in the project's folder (or for the
/// folder to go), then write a line.
const WAIT_FOR_GO: &str = "until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done; echo done";

impl Agent {
    /// The answer to the request `id`, within 10 s.
    fn answer_to(&mut self, id: u64) -> Value {
        loop {
            let message = self.answer(Duration::from_secs(10)).expect("an answer in time");
            if message["id"] == json!(id) {
                return message;
            }
        }
    }

    /// Starts `command` in the background as `label`.
    fn background(&mut self, id: u64, label: &str, command: &str) {
        self.call(id, "Bash", json!({ "command": command, "description": label, "run_in_background": true }));
        let started = self.answer_to(id);
        assert_eq!(started["result"]["isError"], json!(false), "{started}");
    }
}

/// A thread of a project in the PC's folder `folder`, open, whose first turn runs; and its agent,
/// connected to the `kapelle` tools.
fn working(h: &Harness, folder: &Path) -> (Id, Agent) {
    add_on(h, folder, "PC");
    let project = projects(h, 2).into_iter().find(|p| p.id != h.project()).unwrap().id;
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "Work."));
    h.wait_thread(thread, |view| view.turn_running);
    (thread, Agent::connect(h, thread))
}

#[test]
fn renaming_a_machine_keeps_its_work() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("pc_jobs", config_with(json!([{ "name": "PC", "ssh": "pc" }])), pc.dialer());
    let folder = pc.folder("work");
    let (thread, mut agent) = working(&h, &folder);
    // In `pc_jobs`, the first turn waits for an approval.
    let asked = h.seen_or_wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item: approval } = asked else { unreachable!() };
    agent.background(2, "wait", WAIT_FOR_GO);
    h.send(Command::AnswerApproval { thread, item: approval.id, allow: true });
    h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    h.send(Command::EditMachine { name: "PC".into(), new_name: "Box".into(), ssh: "pc".into(), data: None });
    let shown = machines(&h, |m| m[0].name == "Box");
    assert_eq!((shown.len(), shown[0].jobs_running, shown[0].id), (1, 1, Some(MACHINE)));
    std::fs::write(folder.join("go"), "").unwrap();
    let note = h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::JobNote { .. })));
    let Event::ItemAdded { item } = note else { unreachable!() };
    let ItemBody::JobNote { text, .. } = item.body else { unreachable!() };
    assert!(text.contains("done"), "the note has the job's output: {text}");
    machines_seen(&h, |m| m[0].name == "Box" && m[0].jobs_running == 0);
    h.wait_thread(thread, |view| view.jobs_running == 0);
}

#[test]
fn a_new_ssh_destination_is_dialed_and_calls_wait_across() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc), ("pc2", &pc)]);
    let h = Harness::with_config("hang", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    let (_, mut agent) = working(&h, &folder);
    agent.call(2, "Bash", json!({ "command": WAIT_FOR_GO, "description": "wait" }));
    common::eventually("the command runs on the PC", || {
        kapelle_core::machine::server::store::JobStore::open(&pc.paths.remote_database()).is_ok_and(|store| !store.running().is_empty())
    });
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "pc2".into(), data: None });
    common::eventually("the new way is dialed", || ways.cut("pc2").dials() == 1);
    std::fs::write(folder.join("go"), "").unwrap();
    let answer = agent.answer_to(2);
    assert_eq!(answer["result"]["isError"], json!(false), "{answer}");
    assert!(answer["result"]["content"][0]["text"].as_str().is_some_and(|text| text.contains("done")), "{answer}");
    assert_eq!((ways.cut("pc").dials(), ways.cut("pc2").dials(), ways.asked("pc2")), (1, 1, 1));
    assert_eq!(saved(&h)["machines"][0]["ssh"], "pc2");
}

#[test]
fn a_corrected_destination_with_no_projects_is_not_refused() {
    const OTHER: Id = Id(uuid::Uuid::from_bytes([0x07; 16]));
    let (pc, other) = (Pc::start(MACHINE), Pc::start(OTHER));
    let ways = Ways::new(&[("pc", &pc), ("other", &other)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "other" }])), ways.dialer());
    // The first destination was a mistake: another computer answered there, and was learned.
    h.send(Command::TestMachine { name: "PC".into() });
    assert_eq!(tested(&h, "PC").0.map(|check| check.id), Some(OTHER));
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "pc".into(), data: None });
    let moved = machines(&h, |m| m[0].ssh == "pc");
    assert_eq!(moved[0].id, None);
    let up = machines(&h, |m| connected(m, "PC"));
    assert_eq!((up[0].id, up[0].refused), (Some(MACHINE), false));
    assert_eq!(saved(&h)["machines"][0]["id"], json!(MACHINE));
}

#[test]
fn a_new_destination_answering_as_another_computer_is_refused() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let ways = Ways::new(&[("pc", &pc), ("other", &other)]);
    let h = Harness::with_config("hang", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.txt"), "kept\n").unwrap();
    let (_, mut agent) = working(&h, &folder);
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "other".into(), data: None });
    let shown = machines(&h, |m| m[0].refused);
    assert_eq!((shown[0].connected, shown[0].reason.as_deref(), shown[0].id), (false, Some(ANOTHER), Some(MACHINE)));
    agent.call(2, "Read", json!({ "file_path": "notes.txt" }));
    let refused = agent.answer(Duration::from_secs(2)).expect("answered at once");
    assert_eq!(refused["result"], json!({ "content": [{ "type": "text", "text": ANOTHER }], "isError": true }));
}

#[test]
fn an_add_on_a_machine_that_doesnt_answer_is_given_up() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer(), Duration::from_millis(300));
    let folder = pc.folder("work");
    add_on(&h, &folder, "PC");
    assert_eq!(problem(&h), format!("PC didn't answer in time, so {} wasn't added.", folder.display()));
    // The PC answers later: nothing is added.
    gate.open();
    machines(&h, |m| connected(m, "PC"));
    h.settle(Duration::from_millis(500));
    assert_eq!(h.sidebar().0.len(), 1);
}

/// The next `MachineTested` of the machine named `name`.
fn tested(h: &Harness, name: &str) -> (Option<MachineCheck>, Option<String>) {
    let event = h.wait(|e| matches!(e, Event::MachineTested { name: of, .. } if of == name));
    let Event::MachineTested { check, problem, .. } = event else { unreachable!() };
    (check, problem)
}

#[test]
fn test_reports_what_the_machine_says() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    h.send(Command::TestMachine { name: "PC".into() });
    let (check, problem) = tested(&h, "PC");
    assert_eq!(problem, None);
    let check = check.expect("what the PC said");
    assert_eq!((check.id, check.kapelle.as_str()), (MACHINE, env!("CARGO_PKG_VERSION")));
    assert!(check.cpus > 0 && !check.os.is_empty(), "{check:?}");
    assert!(check.waypipe_there.is_some(), "{check:?}");
    // Through the machine's own link: one dial.
    assert_eq!(ways.cut("pc").dials(), 1);
    let shown = machines_seen(&h, |m| m[0].lingering.is_some());
    assert_eq!(shown[0].lingering, Some(check.lingering));
    h.send(Command::TestMachine { name: "Lab".into() });
    assert_eq!(tested(&h, "Lab"), (None, Some("No computer is named Lab in Kapelle's settings.".into())));
}

#[test]
fn test_of_a_machine_that_doesnt_answer_says_so() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer(), Duration::from_millis(300));
    h.send(Command::TestMachine { name: "PC".into() });
    assert_eq!(tested(&h, "PC"), (None, Some("PC didn't answer in time.".into())));
}

#[test]
fn test_of_a_machine_that_failed_says_why() {
    let pc = Pc::start(MACHINE);
    let flaky = Flaky::new(Cut::new(&pc.paths));
    flaky.set_down(true);
    let h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), flaky.dialer(), Duration::from_millis(300));
    h.send(Command::TestMachine { name: "PC".into() });
    assert_eq!(tested(&h, "PC"), (None, Some(format!("PC didn't answer in time. The last try: {UNREACHABLE}"))));
}

#[test]
fn test_of_a_refused_machine_gives_the_refusal() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc", "id": Id::new() }])), ways.dialer());
    h.send(Command::TestMachine { name: "PC".into() });
    assert_eq!(tested(&h, "PC"), (None, Some(ANOTHER.into())));
    machines_seen(&h, |m| m[0].refused);
    // Tested again, it is tried again.
    h.send(Command::TestMachine { name: "PC".into() });
    assert_eq!(tested(&h, "PC"), (None, Some(ANOTHER.into())));
    assert_eq!(ways.cut("pc").dials(), 2);
}

#[test]
fn linked_and_since_follow_the_link() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer());
    let start = machines_seen(&h, |m| m.len() == 1);
    assert_eq!((start[0].linked, start[0].connected, start[0].refused), (false, false, false));
    h.clock.advance(Duration::from_secs(3600));
    let opened = h.clock.now();
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let linked = machines(&h, |m| m[0].linked);
    assert!(!linked[0].connected);
    assert!(linked[0].since >= opened && linked[0].since <= h.clock.now(), "{} not from {opened}", linked[0].since);
    gate.open();
    let up = machines(&h, |m| connected(m, "PC"));
    assert!(up[0].linked && up[0].since >= linked[0].since);
}

// ---- A machine that answers as another computer

#[test]
fn a_machine_taken_as_the_computer_that_answers_now_keeps_its_projects() {
    const OTHER: Id = Id(uuid::Uuid::from_bytes([0x07; 16]));
    let (pc, other) = (Pc::start(MACHINE), Pc::start(OTHER));
    let swap = Swap::new(&pc);
    let mut h = Harness::with_config("pc_jobs", json!({ "textSize": 13, "machines": [{ "name": "PC", "ssh": "pc" }] }), swap.dialer());
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    let (thread, mut agent) = working(&h, &folder);
    let project = projects(&h, 2).into_iter().find(|p| p.id != h.project()).unwrap().id;
    // In `pc_jobs`, the first turn waits for an approval.
    let asked = h.seen_or_wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item: approval } = asked else { unreachable!() };
    agent.background(2, "wait", WAIT_FOR_GO);
    h.send(Command::AnswerApproval { thread, item: approval.id, allow: true });
    h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    // The PC's Kapelle is set up again: another computer answers there.
    swap.to(&other);
    let refused = machines(&h, |m| m[0].refused);
    assert_eq!((refused[0].other_id_answered, refused[0].reason.as_deref()), (true, Some(ANOTHER)));
    h.send(Command::AcceptMachine { name: "PC".into() });
    let accepted = machines(&h, |m| !m[0].refused);
    assert_eq!((accepted[0].id, accepted[0].other_id_answered, accepted[0].reason.as_deref(), accepted[0].jobs_running), (Some(OTHER), false, None, 0));
    machines_seen(&h, |m| connected(m, "PC") && m[0].id == Some(OTHER));
    // Its id is the new one in the settings, beside the rest; its project is on it.
    let file = saved(&h);
    assert_eq!((file["machines"][0]["id"].clone(), file["textSize"].clone()), (json!(OTHER), json!(13)));
    let moved = projects(&h, 2).into_iter().find(|p| p.id == project).unwrap();
    assert_eq!(moved.machine, OTHER);
    // The job lived on the computer before: dropped.
    let view = h.wait_thread(thread, |view| view.jobs_running == 0);
    assert!(view.thread.pc_jobs.is_empty(), "{view:?}");
    // And it works there, also after a restart.
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Text { text: "# Notes\n".into() });
    h.restart();
    let after = projects(&h, 2).into_iter().find(|p| p.id == project).unwrap();
    assert_eq!(after.machine, OTHER);
    assert_eq!(opened(&h, project, "notes.md").4, FileBody::Text { text: "# Notes\n".into() });
    assert!(!h.history().iter().any(|e| matches!(e, Event::Machines { machines, .. } if machines[0].refused)));
}

#[test]
fn taking_a_machine_that_was_this_computer_as_another_leaves_the_local_projects_here() {
    let pc = Pc::start(MACHINE);
    let swap = Swap::new(&pc);
    let mut h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), swap.dialer());
    let here = projects(&h, 1)[0].machine;
    // It first answered as this very computer (`ssh localhost`, say), and kept that id.
    std::fs::write(h.config_file(), json!({ "machines": [{ "name": "PC", "ssh": "pc", "id": here }] }).to_string()).unwrap();
    h.restart();
    h.send(Command::ReconnectMachine { name: "PC".into() });
    machines(&h, |m| m[0].refused && m[0].other_id_answered);
    h.send(Command::AcceptMachine { name: "PC".into() });
    machines(&h, |m| connected(m, "PC") && m[0].id == Some(MACHINE));
    assert_eq!(saved(&h)["machines"][0]["id"], json!(MACHINE));
    h.settle(Duration::from_millis(200));
    let after = h.sidebar().0;
    assert!(after.iter().all(|p| p.machine == here), "{after:?}");
    h.restart();
    let restarted = projects(&h, after.len());
    assert!(restarted.iter().all(|p| p.machine == here), "{restarted:?}");
}

#[test]
fn a_machine_gone_from_the_file_is_not_taken_as_another() {
    let pc = Pc::start(MACHINE);
    let other = Pc::start(Id::new());
    let swap = Swap::new(&pc);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), swap.dialer());
    let project = project_on(&h, &pc.folder("work"));
    swap.to(&other);
    machines(&h, |m| m[0].refused && m[0].other_id_answered);
    // Someone took it out of config.json meanwhile: the new id can't be written, so nothing moves.
    std::fs::write(h.config_file(), json!({ "machines": [] }).to_string()).unwrap();
    h.send(Command::AcceptMachine { name: "PC".into() });
    let message = problem(&h);
    assert!(message.starts_with("Kapelle couldn't save its settings: "), "{message}");
    h.settle(Duration::from_millis(200));
    assert_eq!(h.sidebar().0.iter().find(|p| p.id == project).unwrap().machine, MACHINE);
    let shown = machines_seen(&h, |m| !m.is_empty());
    assert_eq!((shown[0].refused, shown[0].id), (true, Some(MACHINE)));
    assert_eq!(saved(&h), json!({ "machines": [] }));
}

#[test]
fn only_a_machine_refused_as_another_computer_is_taken_as_it() {
    let pc = Pc::start(MACHINE);
    let newer = Newer::new(Cut::new(&pc.paths));
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), newer.dialer());
    h.send(Command::AcceptMachine { name: "Lab".into() });
    assert_eq!(problem(&h), "No computer is named Lab in Kapelle's settings.");
    let nothing = "PC wasn't refused for answering as a different computer, so there is nothing to change.";
    h.send(Command::AcceptMachine { name: "PC".into() });
    assert_eq!(problem(&h), nothing);
    // Refused for its Kapelle's version: there is no other computer to take it as.
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let refused = machines(&h, |m| m[0].refused);
    assert!(refused[0].reason.as_deref().is_some_and(|reason| reason.ends_with("update the older one.")), "{refused:?}");
    assert!(!refused[0].other_id_answered);
    let before = std::fs::read_to_string(h.config_file()).unwrap();
    h.send(Command::AcceptMachine { name: "PC".into() });
    assert_eq!(problem(&h), nothing);
    assert_eq!(std::fs::read_to_string(h.config_file()).unwrap(), before);
    machines_seen(&h, |m| m[0].refused);
}

// ---- Folders on a machine

/// Asks for the folders in `path` on the machine named `machine`: the request's id.
fn ask_folders(h: &Harness, machine: &str, path: &str) -> Id {
    let request = Id::new();
    h.send(Command::ListFolders { request, machine: machine.into(), path: path.into() });
    request
}

/// The answer to `request`: the folder's path, its folders and the problem.
fn folders_of(h: &Harness, request: Id) -> (String, Vec<String>, Option<String>) {
    let event = h.wait(|e| matches!(e, Event::Folders { request: of, .. } if *of == request));
    let Event::Folders { path, folders, problem, .. } = event else { unreachable!() };
    (path, folders, problem)
}

/// The folders in `path` on PC, as it answers.
fn folders(h: &Harness, path: &str) -> (String, Vec<String>, Option<String>) {
    let request = ask_folders(h, "PC", path);
    folders_of(h, request)
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap().trim().to_owned()
}

#[test]
fn folders_on_a_machine_are_listed() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    // "": the PC's home, its folders sorted regardless of case, hidden ones last; files left out.
    let work = pc.folder("work");
    std::fs::create_dir(work.join("src")).unwrap();
    for name in ["Zeta", "alpha", ".config"] {
        std::fs::create_dir(pc.home.join(name)).unwrap();
    }
    std::fs::write(pc.home.join("notes.txt"), "").unwrap();
    std::os::unix::fs::symlink(&work, pc.home.join("work")).unwrap();
    let home = pc.home.to_str().unwrap().to_owned();
    let request = ask_folders(&h, "PC", "");
    let event = h.wait(|e| matches!(e, Event::Folders { request: of, .. } if *of == request));
    let Event::Folders { machine, path, folders: listed, problem, .. } = event else { unreachable!() };
    assert_eq!((machine.as_str(), path.as_str(), problem), ("PC", home.as_str(), None));
    assert_eq!(listed, ["alpha", "work", "Zeta", ".config"]);
    assert_eq!(folders(&h, "~"), (home.clone(), listed, None));
    // Typed from home, with a "/" after it: the folder's own path, through the link.
    assert_eq!(folders(&h, "~/work/"), (work.to_str().unwrap().to_owned(), vec!["src".into()], None));
    // Named as the PC names them.
    let odd = pc.folder("odd");
    for name in ["b", "a b", "new\nline", ".dot", "A"] {
        std::fs::create_dir(odd.join(name)).unwrap();
    }
    let file = odd.join("notes.txt");
    std::fs::write(&file, "").unwrap();
    let listed = folders(&h, odd.to_str().unwrap());
    assert_eq!(listed, (odd.to_str().unwrap().to_owned(), vec!["A".into(), "a b".into(), "b".into(), "new\nline".into(), ".dot".into()], None));
    // A file: the PC's own words.
    let refused = format!("{} isn't a folder on {}.", file.display(), hostname());
    assert_eq!(folders(&h, file.to_str().unwrap()), (String::new(), Vec::new(), Some(refused)));
    // Thousands, all of them.
    let many = pc.folder("many");
    let names: Vec<String> = (0..3000).map(|n| format!("f{n:04}")).collect();
    for name in &names {
        std::fs::create_dir(many.join(name)).unwrap();
    }
    assert_eq!(folders(&h, many.to_str().unwrap()), (many.to_str().unwrap().to_owned(), names, None));
    assert_eq!(ways.cut("pc").dials(), 1);
}

#[test]
fn folders_on_this_computer_are_listed_for_machine_none() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let here = tempfile::tempdir().unwrap();
    for name in ["src", ".git", "Docs"] {
        std::fs::create_dir(here.path().join(name)).unwrap();
    }
    std::fs::write(here.path().join("notes.txt"), "").unwrap();
    let path = std::fs::canonicalize(here.path()).unwrap().to_str().unwrap().to_owned();
    let request = ask_folders(&h, "", &path);
    let event = h.wait(|e| matches!(e, Event::Folders { request: of, .. } if *of == request));
    let Event::Folders { machine, path: listed_path, folders, problem, .. } = event else { unreachable!() };
    assert_eq!((machine.as_str(), listed_path.as_str(), problem), ("", path.as_str(), None));
    assert_eq!(folders, ["Docs", "src", ".git"]);
    // A file: why not, as a machine says it.
    let file = here.path().join("notes.txt");
    let request = ask_folders(&h, "", file.to_str().unwrap());
    let refused = format!("{} isn't a folder on {}.", file.display(), hostname());
    assert_eq!(folders_of(&h, request), (String::new(), Vec::new(), Some(refused)));
    // No machine was dialled for it.
    assert_eq!(ways.cut("pc").dials(), 0);
}

#[test]
fn folders_on_a_machine_that_doesnt_answer() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer(), Duration::from_millis(300));
    let request = ask_folders(&h, "PC", "");
    assert_eq!(folders_of(&h, request), (String::new(), Vec::new(), Some("PC didn't answer in time.".into())));
    // The PC answers later: the window was told once.
    gate.open();
    machines(&h, |m| connected(m, "PC"));
    h.settle(Duration::from_millis(500));
    let told = h.history().iter().filter(|e| matches!(e, Event::Folders { request: of, .. } if *of == request)).count();
    assert_eq!(told, 1);
    // A dial that failed first says why.
    let flaky = Flaky::new(Cut::new(&pc.paths));
    flaky.set_down(true);
    let h = Harness::with_ask_wait("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), flaky.dialer(), Duration::from_millis(300));
    assert_eq!(folders(&h, "").2, Some(format!("PC didn't answer in time. The last try: {UNREACHABLE}")));
}

#[test]
fn folders_on_a_refused_machine_say_why() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc", "id": Id::new() }])), ways.dialer());
    assert_eq!(folders(&h, ""), (String::new(), Vec::new(), Some(ANOTHER.into())));
    machines_seen(&h, |m| m[0].refused);
    // Asked again: at once, without trying again.
    assert_eq!(folders(&h, "").2, Some(ANOTHER.into()));
    assert_eq!(ways.cut("pc").dials(), 1);
    // A machine Kapelle doesn't know of.
    let request = ask_folders(&h, "Lab", "");
    assert_eq!(folders_of(&h, request), (String::new(), Vec::new(), Some("No computer is named Lab in Kapelle's settings.".into())));
}

#[test]
fn folders_asked_of_a_removed_machine_are_answered() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer());
    let request = ask_folders(&h, "PC", "");
    machines(&h, |m| m[0].linked);
    h.send(Command::RemoveMachine { name: "PC".into() });
    assert_eq!(folders_of(&h, request), (String::new(), Vec::new(), Some("No computer is named PC in Kapelle's settings.".into())));
    machines_seen(&h, |m| m.is_empty());
}

#[test]
fn test_dials_a_machine_waiting_to_try_again() {
    let pc = Pc::start(MACHINE);
    let flaky = Flaky::new(Cut::new(&pc.paths));
    flaky.set_down(true);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), flaky.dialer());
    h.send(Command::ReconnectMachine { name: "PC".into() });
    machines(&h, |m| m[0].reason.as_deref() == Some(UNREACHABLE));
    // Two more failures: the next try is seconds away.
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(100));
        h.send(Command::ReconnectMachine { name: "PC".into() });
    }
    std::thread::sleep(Duration::from_millis(100));
    flaky.set_down(false);
    let asked = std::time::Instant::now();
    h.send(Command::TestMachine { name: "PC".into() });
    let (check, problem) = tested(&h, "PC");
    assert_eq!((check.map(|check| check.id), problem), (Some(MACHINE), None));
    assert!(asked.elapsed() < Duration::from_secs(1), "answered after {:?}, at the end of the wait", asked.elapsed());
}

/// Reaches the PC by `pc` at once, and by `pc2` through `gate`.
fn two_ways(pc: &Pc, gate: &Arc<Gate>) -> Dialer {
    let (cut, gate) = (Cut::new(&pc.paths), gate.clone());
    Arc::new(move |machine: &MachineConfig, _ssh_command: &str| match machine.ssh.as_str() {
        "pc" => Ok(cut.clone() as Arc<dyn Dial>),
        "pc2" => Ok(gate.clone() as Arc<dyn Dial>),
        other => Err(format!("no way to {other}")),
    })
}

#[test]
fn a_new_destination_shows_as_not_connected_yet() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), two_ways(&pc, &gate));
    h.send(Command::ReconnectMachine { name: "PC".into() });
    let up = machines(&h, |m| connected(m, "PC"));
    h.clock.advance(Duration::from_secs(60));
    let edited = h.clock.now();
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "pc2".into(), data: None });
    let moved = machines(&h, |m| m[0].ssh == "pc2");
    assert_eq!((moved[0].connected, moved[0].refused, moved[0].reason.as_deref(), moved[0].linked), (false, false, None, true));
    assert!(moved[0].since >= edited && moved[0].since > up[0].since, "{moved:?}");
    gate.open();
    machines(&h, |m| connected(m, "PC"));
}

#[test]
fn a_refused_machine_given_a_new_destination_is_no_longer_shown_refused() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    gate.close();
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc", "id": Id::new() }])), two_ways(&pc, &gate));
    h.send(Command::ReconnectMachine { name: "PC".into() });
    machines(&h, |m| m[0].refused);
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "pc2".into(), data: None });
    let moved = machines(&h, |m| m[0].ssh == "pc2");
    assert_eq!((moved[0].connected, moved[0].refused, moved[0].reason.as_deref(), moved[0].id), (false, false, None, None));
    // With no project on it, it is what the new way finds.
    gate.open();
    let up = machines(&h, |m| connected(m, "PC"));
    assert_eq!((up[0].refused, up[0].id), (false, Some(MACHINE)));
}

#[test]
fn a_machine_with_projects_given_a_new_destination_is_refused_again() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let gate = Gate::new(&other);
    let dialer: Dialer = {
        let (swap, gate) = (swap.clone(), gate.clone());
        Arc::new(move |machine: &MachineConfig, _ssh_command: &str| match machine.ssh.as_str() {
            "pc" => Ok(swap.clone() as Arc<dyn Dial>),
            "pc2" => Ok(gate.clone() as Arc<dyn Dial>),
            other => Err(format!("no way to {other}")),
        })
    };
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), dialer);
    project_on(&h, &pc.folder("work"));
    swap.to(&other);
    machines(&h, |m| m[0].refused);
    gate.close();
    h.send(Command::EditMachine { name: "PC".into(), new_name: "PC".into(), ssh: "pc2".into(), data: None });
    let moved = machines(&h, |m| m[0].ssh == "pc2");
    assert_eq!((moved[0].connected, moved[0].refused, moved[0].reason.as_deref(), moved[0].id), (false, false, None, Some(MACHINE)));
    // What the new way finds: here, the same other computer, refused again.
    gate.open();
    let again = machines(&h, |m| m[0].refused);
    assert_eq!((again[0].reason.as_deref(), again[0].id), (Some(ANOTHER), Some(MACHINE)));
}

// ---- A link while its machine is used

/// How long these tests keep a link with nothing of its machine left.
const LINK_GRACE: Duration = Duration::from_millis(200);

/// A service reaching the PC through `gate`, keeping a link `LINK_GRACE` once unused; and a
/// project in the PC's folder `work`.
fn with_grace(pc: &Pc, gate: &Arc<Gate>, scenario: &str) -> (Harness, Id) {
    let h = Harness::with_link_grace(scenario, config_with(json!([{ "name": "PC", "ssh": "pc" }])), gate.dialer(), LINK_GRACE);
    let project = project_on(&h, &pc.folder("work"));
    (h, project)
}

/// Sends `text` to a new thread and waits for its turn and its idle session's end, then for the
/// link's: the machines as they are shown then.
fn turn_then_closed(h: &Harness, thread: Id, project: Id, text: &str) -> Vec<MachineView> {
    h.send(send(thread, project, text));
    h.wait_thread(thread, |view| !view.turn_running);
    common::eventually("the idle session is closed", || common::closed_sessions(&h.log()) == 1);
    machines(h, |m| !m[0].linked)
}

#[test]
fn a_link_closes_when_nothing_of_its_machine_is_left() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let (h, project) = with_grace(&pc, &gate, "turn");
    let up = machines_seen(&h, |m| connected(m, "PC"));
    let closed = turn_then_closed(&h, Id::new(), project, "Build it.");
    // Shown as Kapelle not keeping it, since it closed.
    assert!(!closed[0].connected);
    assert!(closed[0].since > up[0].since && closed[0].since <= h.clock.now(), "{closed:?}");
    common::eventually("the PC sees its connection end", || gate.cut.open() == 0);
    assert_eq!(gate.cut.dials(), 1);
}

#[test]
fn a_link_stays_while_a_job_runs() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let (h, project) = with_grace(&pc, &gate, "pc_jobs");
    let folder = pc.folder("work");
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "Work."));
    // In `pc_jobs`, the first turn waits for an approval.
    let asked = h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item: approval } = asked else { unreachable!() };
    let mut agent = Agent::connect(&h, thread);
    agent.background(2, "wait", WAIT_FOR_GO);
    h.send(Command::AnswerApproval { thread, item: approval.id, allow: true });
    h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    common::eventually("the idle session is closed", || common::closed_sessions(&h.log()) == 1);
    // Well past the grace, the job keeps it.
    h.settle(LINK_GRACE * 4);
    let shown = machines_seen(&h, |m| m.len() == 1);
    assert_eq!((shown[0].linked, shown[0].connected, gate.cut.open()), (true, true, 1), "{shown:?}");
    // Its note is the last of it.
    std::fs::write(folder.join("go"), "").unwrap();
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::JobNote { .. })));
    h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 0);
    common::eventually("the session the note woke is closed", || common::closed_sessions(&h.log()) == 2);
    machines(&h, |m| !m[0].linked);
    common::eventually("the PC sees its connection end", || gate.cut.open() == 0);
}

#[test]
fn a_link_closed_after_failing_starts_again_without_its_old_reason() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let flaky = Flaky::new(gate.clone());
    let h = Harness::with_link_grace("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), flaky.dialer(), LINK_GRACE);
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.md"), "# Notes\n").unwrap();
    let project = project_on(&h, &folder);
    machines(&h, |m| !m[0].linked);
    // Its dial fails, and nothing of it being left, the link closes: not connected, for no reason
    // known any more.
    flaky.set_down(true);
    h.send(Command::ReconnectMachine { name: "PC".into() });
    machines(&h, |m| m[0].reason.as_deref() == Some(UNREACHABLE));
    let closed = machines(&h, |m| !m[0].linked);
    assert_eq!((closed[0].connected, closed[0].refused, closed[0].reason.as_deref()), (false, false, None));
    // The reader opens it again: on its first dial, it is connecting, and every read waits for it.
    flaky.set_down(false);
    gate.close();
    let (first, second) = (Id::new(), Id::new());
    h.send(Command::ReadFile { request: first, project, thread: None, target: "notes.md".into() });
    let opening = machines(&h, |m| m[0].linked);
    assert_eq!((opening[0].connected, opening[0].reason.as_deref()), (false, None));
    h.send(Command::ReadFile { request: second, project, thread: None, target: "notes.md".into() });
    h.settle(Duration::from_millis(300));
    assert!(!h.history().iter().any(|e| matches!(e, Event::FileOpened { .. })), "answered before the PC was reached");
    gate.open();
    for request in [first, second] {
        let event = h.seen_or_wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request));
        let Event::FileOpened { body, .. } = event else { unreachable!() };
        assert_eq!(body, FileBody::Text { text: "# Notes\n".into() });
    }
}

#[test]
fn a_new_message_opens_it_again() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let (h, project) = with_grace(&pc, &gate, "turn");
    let thread = Id::new();
    turn_then_closed(&h, thread, project, "One.");
    common::eventually("the PC sees its connection end", || gate.cut.open() == 0);
    // The next message dials again, and works there.
    h.send(send(thread, project, "Two."));
    machines(&h, |m| m[0].linked && connected(m, "PC"));
    common::eventually("the message reaches the agent", || common::user_texts(&h.log()) == ["One.", "Two."]);
    assert_eq!((gate.cut.dials(), gate.cut.open()), (2, 1));
    // And closes again.
    common::eventually("the idle session is closed", || common::closed_sessions(&h.log()) == 2);
    machines(&h, |m| !m[0].linked);
}
