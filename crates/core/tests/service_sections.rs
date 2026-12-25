//! A window over several computers: its own service's events and those of a paired one's, each
//! known by where it came from, against two real services on the fake `claude`.

use crate::common;
use crate::service_access::{free_port, host, host_key, view};

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use common::*;
use kapelle_core::access::pairing::PairingLink;
use kapelle_core::access::Identity;
use kapelle_core::config::{Allows, Config, RemoteHost};
use kapelle_core::model::{Id, ItemBody, Project, ThreadState};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::window::add_project::existing;
use kapelle_core::window::computers::{ComputerState, Computers, Origin, Router, ShownProject, show_project};

const WAIT: Duration = Duration::from_secs(20);

/// Two paired services: a PC that lets the laptop do `may`, and the laptop.
pub struct Two {
    pub pc: Harness,
    pub laptop: Harness,
    /// The PC as the laptop keeps it.
    pub host: RemoteHost,
    /// The laptop's key, as its window reads it.
    pub me: Identity,
}

/// Pairs a laptop with a PC by the PC's link.
pub fn paired(may: Allows) -> Two {
    let port = free_port();
    let pc = host(port, &[]);
    pc.send(Command::PairDevice { may: Some(may) });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = host(free_port(), &[]);
    laptop.send(Command::PairWithHost { link: link.to_url() });
    let key = host_key(&pc);
    view(&laptop, |view| view.paired.iter().any(|p| p.key == key.to_string() && p.host));
    let host = Config::load(&laptop.config_file()).remote_hosts.into_iter().find(|host| host.key == key).unwrap();
    let me = Identity::load_or_make(&laptop.paths().data_dir.join("remote-access/key")).unwrap();
    Two { pc, laptop, host, me }
}

/// A window's connections to other computers, and what came over them.
pub struct Window {
    pub computers: Computers,
    events: Receiver<(Origin, Event)>,
    pub seen: RefCell<Vec<(Origin, Event)>>,
}

impl Window {
    pub fn new(me: Identity) -> Window {
        let (tx, events) = channel();
        let tx = std::sync::Mutex::new(tx);
        let sink = Arc::new(move |origin, event| {
            let _ = tx.lock().unwrap().send((origin, event));
        });
        Window { computers: Computers::new(me, "laptop".into(), sink), events, seen: RefCell::default() }
    }

    /// What came next, if anything has.
    pub fn try_next(&self) -> Option<(Origin, Event)> {
        self.events.try_recv().ok()
    }

    pub fn wait(&self, wanted: impl Fn(&Event) -> bool) -> (Origin, Event) {
        let until = Instant::now() + WAIT;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let got = self.events.recv_timeout(left).unwrap_or_else(|_| panic!("the window wasn't sent what it waited for; it got {:#?}", self.seen.borrow()));
            self.seen.borrow_mut().push(got.clone());
            if wanted(&got.1) {
                return got;
            }
        }
    }
}

#[test]
fn a_window_follows_two_services() {
    let Two { mut pc, laptop, host, me } = paired(Allows::PHONE);
    let mut window = Window::new(me);
    window.computers.sync(std::slice::from_ref(&host));
    let key = host.key.to_string();
    let theirs = Origin::Computer(key.clone());

    // Each service's projects and threads are known as its own.
    let mut router = Router::default();
    router.take(&Origin::Here, &laptop.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if !projects.is_empty())));
    let (origin, sidebar) = window.wait(|e| matches!(e, Event::Sidebar { projects, .. } if !projects.is_empty()));
    assert_eq!(origin, theirs);
    router.take(&origin, &sidebar);
    let t = Id::new();
    let hello = send(t, pc.project(), "to the PC");
    assert_eq!(router.origin_of(&hello), theirs);
    assert_eq!(router.origin_of(&send(Id::new(), laptop.project(), "here")), Origin::Here);

    // A thread of the PC's, opened a part at a time and sent to.
    window.computers.send(&key, Command::OpenThreadEnd { thread: t, rows: 150 });
    window.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    window.computers.send(&key, hello);
    window.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { streaming: false, .. })));
    pc.wait_thread(t, |view| view.state == ThreadState::Active);
    assert!(!laptop.sidebar().1.iter().any(|view| view.thread.id == t), "nothing of it reached the laptop's service");

    // The PC goes away and comes back: said, and its open thread opens again by itself.
    pc.restart();
    window.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    window.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    let (_, sidebar) = window.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.id == t)));
    router.take(&theirs, &sidebar);
    assert_eq!(router.origin_of(&Command::Stop { thread: t }), theirs);
    let (_, opened) = window.wait(|e| matches!(e, Event::ThreadOpened { .. }));
    assert!(matches!(&opened, Event::ThreadOpened { thread, items, .. } if *thread == t && !items.is_empty()), "{opened:?}");
}

#[test]
fn a_removed_computer_is_not_dialled() {
    let Two { pc, laptop: _laptop, host, me } = paired(Allows::PHONE);
    let mut window = Window::new(me);
    window.computers.sync(std::slice::from_ref(&host));
    window.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    // How many connections the PC says the laptop has, as it last said (pairing was one too).
    let connections = || {
        pc.settle(Duration::from_millis(200));
        let last = pc.history().iter().rev().find_map(|e| if let Event::RemoteAccess { view } = e { Some(view.paired[0].connected) } else { None });
        last.unwrap()
    };
    eventually("the window is connected", || connections() == 1);
    // Asked for again, it is the same connection.
    window.computers.sync(std::slice::from_ref(&host));
    assert_eq!(connections(), 1);
    window.computers.sync(&[]);
    eventually("the window left", || connections() == 0);
    let before = pc.history().len();
    pc.settle(Duration::from_secs(2));
    let back = pc.history()[before..].iter().any(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().any(|p| p.connected > 0)));
    assert!(!back, "it dialled again");
    // Nor does a command to it bring it back.
    window.computers.send(&host.key.to_string(), Command::CloseThread);
}

#[test]
fn a_computer_is_tried_again_when_asked() {
    let Two { mut pc, laptop: _laptop, host, me } = paired(Allows::PHONE);
    pc.stop();
    let mut window = Window::new(me);
    window.computers.sync(std::slice::from_ref(&host));
    // Let it fail enough times that its next try by itself is far away.
    for _ in 0..3 {
        window.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    }
    pc.restart();
    let asked = Instant::now();
    window.computers.retry(&host.key.to_string());
    window.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    assert!(asked.elapsed() < Duration::from_secs(3), "took {:?}", asked.elapsed());
}

/// What the page does with the folder `path` on the PC and its agent there: the project is added
/// over the PC's connection, and shown here once the PC says it has it.
fn add_there(window: &mut Window, key: &str, add: Command, path: &str) -> (Vec<ShownProject>, Project) {
    window.computers.send(key, add);
    let mut pc = ComputerState::new("PC", key);
    let (_, sidebar) = window.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == std::path::Path::new(path))));
    pc.take(&sidebar);
    let project = existing(&pc, path).expect("the project it has there now");
    let project = pc.projects.iter().find(|known| known.id == project).unwrap().clone();
    let mut shown = Vec::new();
    assert!(show_project(&mut shown, key, &project, None, &[], true));
    (shown, project)
}

#[test]
fn adding_with_the_agent_on_pc_shows_the_project_here() {
    let Two { pc, laptop, host, me } = paired(Allows::PHONE);
    let mut window = Window::new(me);
    window.computers.sync(std::slice::from_ref(&host));
    let folder = pc.project_dir().with_file_name("code");
    std::fs::create_dir(&folder).unwrap();
    let key = host.key.to_string();
    // The folder is listed by the PC itself: this computer needn't be let use its files.
    let request = Id::new();
    window.computers.send(&key, Command::ListFolders { request, machine: String::new(), path: pc.project_dir().parent().unwrap().display().to_string() });
    let (_, listed) = window.wait(|e| matches!(e, Event::Folders { request: r, .. } if *r == request));
    assert!(matches!(&listed, Event::Folders { folders, problem: None, .. } if folders.iter().any(|name| name == "code")), "{listed:?}");

    let add = Command::AddProject { path: folder.clone(), profile: None, machine: None, screen: true };
    let (shown, project) = add_there(&mut window, &key, add, folder.to_str().unwrap());
    assert!(project.screen, "its programs open on the invisible screen there");
    assert_eq!((shown[0].computer.as_str(), shown[0].project, shown[0].title.as_str()), (key.as_str(), project.id, "code"));
    assert!(!laptop.sidebar().0.iter().any(|p| p.id == project.id));
}

#[test]
fn an_older_pc_ignores_screen() {
    /// The command as Kapelle 0.9 reads it.
    #[derive(serde::Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
    enum Older {
        AddProject { path: std::path::PathBuf, profile: Option<Id>, machine: Option<String> },
    }
    let Two { pc, laptop: _laptop, host, me } = paired(Allows::PHONE);
    let mut window = Window::new(me);
    window.computers.sync(std::slice::from_ref(&host));
    let folder = pc.project_dir().with_file_name("code");
    std::fs::create_dir(&folder).unwrap();
    let sent = serde_json::to_value(Command::AddProject { path: folder.clone(), profile: None, machine: None, screen: true }).unwrap();
    let Older::AddProject { path, profile, machine } = serde_json::from_value(sent).expect("an older Kapelle reads it");
    let (shown, project) = add_there(&mut window, &host.key.to_string(), Command::AddProject { path, profile, machine, screen: false }, folder.to_str().unwrap());
    assert!(!project.screen && shown.len() == 1);
    // Nor does its project say anything of a screen, which reads here as none.
    assert!(serde_json::to_value(&project).unwrap().get("screen").is_none());
}
