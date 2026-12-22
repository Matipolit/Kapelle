//! The other computers in the window: a connection to each that has projects shown here, what
//! they say taken in beside what this Kapelle's service says, and each command sent where the
//! thread or project it names is. What can be worked out without a window is in
//! `kapelle_core::window::computers`.

use kapelle_core::access::pairing::host_name;
use kapelle_core::access::{Identity, Key};
use kapelle_core::config::{Paths, RemoteHost};
use kapelle_core::model::{Id, Project, ProviderInfo};
use kapelle_core::protocol::{Command, Event, MachineView, PairedView, SettingsView, ThreadView, UsageView};
use kapelle_core::window::computers::{ComputerState, Computers, ComputersSink, Origin, Reach};

use super::state::{Page, Win};
use crate::shared::threads::UiEvent;

/// A computer the window is connected to, as its pages show it.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputerShown {
    pub key: String,
    pub name: String,
    pub reach: Reach,
    /// It has said what projects it has.
    pub seen: bool,
    pub projects: Vec<Project>,
    pub usage: Option<UsageView>,
}

/// What the window needs to connect to paired computers.
pub struct Connecting {
    /// Where this Kapelle keeps things: its key, made by its service.
    pub paths: Paths,
    pub sink: ComputersSink,
}

impl Win {
    /// Sends `command` where what it names is: the thread, else the project; what names neither
    /// goes to this window's own service.
    pub fn send(&self, command: Command) {
        let origin = match &command {
            Command::CloseThread => self.open_origin.borrow().clone(),
            command => self.router.borrow().origin_of(command),
        };
        self.send_to(&origin, command);
    }

    pub fn send_to(&self, origin: &Origin, command: Command) {
        match origin {
            Origin::Here => {
                if let Some(service) = &*self.commands.borrow() {
                    service.send(command);
                }
            }
            Origin::Computer(key) => {
                if let Some(computers) = &mut *self.computers.borrow_mut() {
                    computers.send(key, command);
                }
            }
        }
    }

    /// Whose the open thread is.
    pub fn open_origin(&self) -> Origin {
        self.open_origin.borrow().clone()
    }

    /// Reads `origin`'s projects and threads, as it last said them.
    pub(super) fn with<R>(&self, origin: &Origin, read: impl FnOnce(&[Project], &[ThreadView]) -> R) -> R {
        match origin {
            Origin::Here => read(&self.projects.borrow(), &self.threads.borrow()),
            Origin::Computer(key) => {
                let states = self.states.borrow();
                match states.iter().find(|state| state.key == *key) {
                    Some(state) => read(&state.projects, &state.threads),
                    None => read(&[], &[]),
                }
            }
        }
    }

    /// Something of what a paired computer last said; `None` for this one, and for one no longer
    /// paired.
    pub(super) fn of_computer<R>(&self, origin: &Origin, read: impl FnOnce(&ComputerState) -> R) -> Option<R> {
        let Origin::Computer(key) = origin else { return None };
        self.states.borrow().iter().find(|state| state.key == *key).map(read)
    }

    /// The agents of the computer `origin` is.
    pub(super) fn providers_of(&self, origin: &Origin) -> Vec<ProviderInfo> {
        self.of_computer(origin, |state| state.providers.clone()).unwrap_or_else(|| self.shown.providers.get_untracked())
    }

    pub(super) fn settings_of(&self, origin: &Origin) -> Option<SettingsView> {
        match origin {
            Origin::Here => self.settings.borrow().clone(),
            other => self.of_computer(other, |state| state.settings.clone()).flatten(),
        }
    }

    /// `origin`'s own machine service, once a project there runs through it.
    pub(super) fn own_machine_of(&self, origin: &Origin) -> Option<MachineView> {
        match origin {
            Origin::Here => self.own.borrow().clone(),
            other => self.of_computer(other, |state| state.own.clone()).flatten(),
        }
    }

    /// Starts the open thread's job `job` again with its window here ("Show me"): this Kapelle's
    /// service does it for a thread of its own, the window for one on a paired computer.
    pub fn show_job(&self, job: Id) {
        let Some(thread) = self.open() else { return };
        let Origin::Computer(key) = self.open_origin() else { return self.send(Command::ShowJob { thread, job }) };
        let Some(dir) = self.connecting.borrow().as_ref().map(|connecting| connecting.paths.runtime_dir.join("show-me")) else { return };
        if let Some(computers) = &mut *self.computers.borrow_mut() {
            computers.show_job(&key, thread, job, "waypipe".into(), dir);
        }
    }

    /// The other machines `origin`'s projects may be on, and its own id.
    pub(super) fn machines_of(&self, origin: &Origin) -> (Option<Id>, Vec<MachineView>) {
        match origin {
            Origin::Here => (self.here(), self.other_machines()),
            other => self
                .of_computer(other, |state| (state.here, state.machines.iter().filter(|machine| machine.id.is_some() && machine.id != state.here).cloned().collect()))
                .unwrap_or_default(),
        }
    }

    /// Why nothing of `origin` can be done now: "PC isn't reachable"; empty when it can.
    pub fn unreachable(&self, origin: &Origin) -> String {
        self.of_computer(origin, |state| if matches!(state.reach, Reach::Unreachable(_)) { state.unreachable() } else { String::new() }).unwrap_or_default()
    }

    /// The paired computers this Kapelle can open changed, or which of them are shown: connects
    /// to those whose projects are shown here, or that the page shown is about, and lets the
    /// others go.
    pub fn sync_computers(&self) {
        let Some(connecting) = &*self.connecting.borrow() else { return };
        let Some(paired) = self.shown.remote_access.with_untracked(|access| access.as_ref().map(|access| access.paired.clone())) else { return };
        let asked = |key: &str| self.shown.page.with_untracked(|page| match page {
            Page::ShowProjects { computer } => computer == key,
            _ => false,
        });
        let wanted: Vec<RemoteHost> = {
            let state = self.state.borrow();
            paired.iter().filter(|paired| state.shown.iter().any(|shown| shown.computer == paired.key) || asked(&paired.key)).filter_map(host_of).collect()
        };
        if self.computers.borrow().is_none() {
            if wanted.is_empty() {
                return;
            }
            match Identity::load_or_make(&connecting.paths.data_dir.join("remote-access/key")) {
                Ok(me) => *self.computers.borrow_mut() = Some(Computers::new(me, host_name(), connecting.sink.clone())),
                Err(err) => return self.set_problem(format!("Kapelle couldn't read its key, so other computers' projects aren't shown: {err}")),
            }
        }
        // In the order they are listed in Settings; what is known of each is kept.
        let gone: Vec<Origin> = {
            let mut states = self.states.borrow_mut();
            let mut before = std::mem::take(&mut *states);
            for host in &wanted {
                let key = host.key.to_string();
                let state = match before.iter().position(|state| state.key == key) {
                    Some(at) => ComputerState { name: host.name.clone(), ..before.remove(at) },
                    None => ComputerState::new(&host.name, &key),
                };
                states.push(state);
            }
            before.into_iter().map(|state| Origin::Computer(state.key)).collect()
        };
        for origin in &gone {
            self.router.borrow_mut().forget(origin);
            if self.open_origin() == *origin {
                self.close_thread();
            }
        }
        if let Some(computers) = &mut *self.computers.borrow_mut() {
            computers.sync(&wanted);
        }
        self.computers_changed();
    }

    /// Dials the computer with `key` now.
    pub fn retry_computer(&self, key: &str) {
        if let Some(state) = self.states.borrow_mut().iter_mut().find(|state| state.key == key) {
            state.reach = Reach::Connecting;
        }
        if let Some(computers) = &mut *self.computers.borrow_mut() {
            computers.retry(key);
        }
        self.computers_changed();
    }

    /// What is shown of the computers, from what is known of them.
    fn computers_changed(&self) {
        let shown = self
            .states
            .borrow()
            .iter()
            .map(|state| ComputerShown { key: state.key.clone(), name: state.name.clone(), reach: state.reach.clone(), seen: state.seen, projects: state.projects.clone(), usage: state.usage.clone() })
            .collect();
        self.shown.computers.set(shown);
        self.refresh_sidebar();
        if self.open_origin() != Origin::Here {
            self.refresh_thread();
        }
    }

    /// Something the computer with `key` said.
    pub(super) fn computer_said(&self, key: String, event: UiEvent) {
        let origin = Origin::Computer(key.clone());
        let event = match event {
            UiEvent::Service(event) => event,
            UiEvent::Opened { thread, .. } if self.router.borrow().thread(thread) != origin => return,
            // A thread's rows, or a file this window asked for.
            other @ (UiEvent::Opened { .. } | UiEvent::File { .. }) => return self.handle(other),
            _ => return,
        };
        let parent = self.open_parent();
        let changed = {
            let mut states = self.states.borrow_mut();
            let Some(state) = states.iter_mut().find(|state| state.key == key) else { return };
            state.take(&event)
        };
        match event {
            Event::Sidebar { .. } => {
                self.router.borrow_mut().take(&origin, &event);
                self.keep_titles(&key);
                if changed {
                    self.computers_changed();
                }
                if self.open_origin() == origin {
                    self.threads_changed(parent);
                    self.share_known();
                }
            }
            Event::Machines { .. } | Event::RemoteHost { .. } | Event::Providers { .. } | Event::Settings { .. } | Event::Usage { .. } => {
                self.computers_changed();
                if self.open_origin() == origin {
                    self.share_known();
                }
            }
            Event::Problem { message } => {
                let name = self.of_computer(&origin, |state| state.name.clone()).unwrap_or_default();
                self.set_problem(format!("{name}: {message}"));
            }
            event if !self.router.borrow().may_say(&origin, &event) => log::debug!("{key} said something that isn't its to say"),
            Event::Notify { thread, kind, title, body } => {
                // Only of what is shown here.
                let listed = self.of_computer(&origin, |state| state.listed(&self.state.borrow().shown, &[]).any(|(view, _)| view.thread.id == thread).then(|| state.name.clone())).flatten();
                if let Some(name) = listed {
                    super::notify::notify(self, thread, kind, format!("{title} · {name}"), body);
                }
            }
            event => {
                let known_changes = matches!(event, Event::Background { .. });
                self.service_event(event);
                if known_changes {
                    self.share_known();
                }
            }
        }
    }

    /// The titles and colours kept for listing the computer's projects before it is reached.
    fn keep_titles(&self, key: &str) {
        let changed = {
            let states = self.states.borrow();
            let Some(computer) = states.iter().find(|state| state.key == key) else { return };
            let mut state = self.state.borrow_mut();
            let mut changed = false;
            for shown in state.shown.iter_mut().filter(|shown| shown.computer == key) {
                let Some(project) = computer.projects.iter().find(|project| project.id == shown.project) else { continue };
                if (&shown.title, shown.color) != (&project.title, project.color) {
                    (shown.title, shown.color) = (project.title.clone(), project.color);
                    changed = true;
                }
            }
            changed
        };
        if changed {
            self.save_state();
        }
    }
}

/// How this Kapelle reaches a paired computer; `None` for a phone, and one it can't open.
fn host_of(paired: &PairedView) -> Option<RemoteHost> {
    let key: Key = paired.key.parse().ok()?;
    paired.host.then(|| RemoteHost { name: paired.name.clone(), key, direct: paired.direct.clone(), relay: paired.relay.clone(), id: None, allows: paired.allows })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kapelle_core::model::{ModelChoice, PermissionMode};
    use kapelle_core::protocol::RemoteAccessView;
    use kapelle_core::service::Handle;
    use kapelle_core::window::computers::ShownProject;
    use kapelle_core::window::sidebar::SideKind;

    use super::super::state::Shared;
    use super::*;

    /// A window with this Kapelle's service in a channel, and a paired PC (nothing answers at its
    /// address) one project of which is shown.
    struct Sections {
        _driver: zax::Driver,
        win: Shared,
        commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
        ours: Project,
        theirs: Project,
        pc: String,
        _dir: tempfile::TempDir,
    }

    fn project(title: &str) -> Project {
        let id = Id::new();
        serde_json::from_value(serde_json::json!({"id": id, "machine": Id::new(), "title": title, "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap()
    }

    fn thread(project: &Project, title: &str) -> ThreadView {
        super::super::bench::thread_in(project.id, title)
    }

    fn sidebar(project: &Project, threads: &[ThreadView]) -> UiEvent {
        UiEvent::Service(Event::Sidebar { projects: vec![project.clone()], threads: threads.to_vec(), scratch: None, here: Some(project.machine) })
    }

    fn sections(threads: impl Fn(&Project, &Project) -> (Vec<ThreadView>, Vec<ThreadView>)) -> Sections {
        let dir = tempfile::tempdir().unwrap();
        let (driver, win) = super::super::bench::driver(dir.path());
        let (sender, commands) = tokio::sync::mpsc::unbounded_channel();
        *win.commands.borrow_mut() = Some(Handle::detached(sender, std::thread::spawn(|| ())));
        let key = Identity::generate().key();
        let pc = key.to_string();
        *win.connecting.borrow_mut() = Some(Connecting { paths: Paths { data_dir: dir.path().into(), config_file: dir.path().join("config.json"), runtime_dir: dir.path().join("run") }, sink: Arc::new(|_, _| ()) });
        let (ours, theirs) = (project("Kapelle"), project("gta 6"));
        win.state.borrow_mut().shown = vec![ShownProject { computer: pc.clone(), project: theirs.id, profile: None, title: String::new(), color: None }];
        let paired = serde_json::json!({"name": "PC", "key": pc, "computer": true, "connected": 0, "paired": 0, "may": {}, "allows": null, "direct": ["127.0.0.1:1"], "relay": null, "host": true, "machine": null});
        let view = RemoteAccessView { paired: vec![serde_json::from_value(paired).unwrap()], ..Default::default() };
        win.handle(UiEvent::Service(Event::RemoteAccess { view }));
        let (here, there) = threads(&ours, &theirs);
        win.handle(sidebar(&ours, &here));
        win.computer_said(pc.clone(), UiEvent::Service(Event::RemoteHost { name: "PC".into(), connected: true, reason: None }));
        win.computer_said(pc.clone(), sidebar(&theirs, &there));
        Sections { _driver: driver, win, commands, ours, theirs, pc, _dir: dir }
    }

    impl Sections {
        /// What reached this Kapelle's service since the last asking.
        fn sent_here(&mut self) -> Vec<Command> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).filter(|command| command.thread().is_some() || *command == Command::CloseThread).collect()
        }

        fn rows(&self) -> Vec<(SideKind, String)> {
            let rows = self.win.shown.sidebar;
            (0..rows.len_untracked()).map(|at| rows.get_untracked(at)).map(|row| (row.kind, row.title)).collect()
        }

        fn pc(&self) -> Origin {
            Origin::Computer(self.pc.clone())
        }
    }

    #[test]
    fn a_thread_of_the_pcs_is_never_this_services() {
        let mut s = sections(|ours, theirs| (vec![thread(ours, "Fix")], vec![thread(theirs, "Fix")]));
        assert_eq!(
            s.rows(),
            [(SideKind::Computer, "THIS COMPUTER".to_string()), (SideKind::Project, "Kapelle".into()), (SideKind::Thread, "Fix".into()), (SideKind::Computer, "PC".into()), (SideKind::Project, "gta 6".into()), (SideKind::Thread, "Fix".into())]
        );
        let (here, there) = (s.win.with(&Origin::Here, |_, threads| threads[0].thread.id), s.win.with(&s.pc(), |_, threads| threads[0].thread.id));
        let choice = ModelChoice { provider: "claude".into(), model: "haiku".into(), options: Default::default() };
        s.sent_here();
        s.win.open_thread(there);
        assert_eq!(s.win.open_origin(), s.pc());
        s.win.pick(choice.clone(), PermissionMode::Ask);
        s.win.send_message("hi".into(), Vec::new(), Vec::new()).unwrap();
        s.win.stop();
        assert_eq!(s.sent_here(), []);
        // Then one here: the PC's is closed there, not here.
        s.win.open_thread(here);
        s.win.pick(choice, PermissionMode::Ask);
        s.win.send_message("hi".into(), Vec::new(), Vec::new()).unwrap();
        let sent = s.sent_here();
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert!(sent.iter().all(|command| command.thread() == Some(here)), "{sent:?}");
        // And back: this service is told that no thread of its is open.
        s.win.open_thread(there);
        assert_eq!(s.sent_here(), [Command::CloseThread]);
    }

    #[test]
    fn a_new_thread_in_a_project_of_the_pcs_is_opened_there() {
        let mut s = sections(|_, _| Default::default());
        s.sent_here();
        s.win.new_thread(s.theirs.id);
        assert_eq!(s.win.open_origin(), s.pc());
        assert_eq!(s.win.open_project(), Some(s.theirs.id));
        assert_eq!(s.sent_here(), []);
        s.win.new_thread(s.ours.id);
        assert_eq!(s.win.open_origin(), Origin::Here);
        assert_eq!(s.sent_here().len(), 1);
    }

    #[test]
    fn a_pc_that_goes_away_says_so_and_takes_no_message() {
        let s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        let there = s.win.with(&s.pc(), |_, threads| threads[0].thread.id);
        s.win.open_thread(there);
        s.win.pick(ModelChoice { provider: "claude".into(), model: "haiku".into(), options: Default::default() }, PermissionMode::Ask);
        assert_eq!(s.win.shown.thread.with_untracked(|shown| (shown.computer.clone(), shown.away.clone())), ("PC".to_string(), String::new()));
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::RemoteHost { name: "PC".into(), connected: false, reason: Some("no route".into()) }));
        assert_eq!(s.win.shown.thread.with_untracked(|shown| shown.away.clone()), "PC isn't reachable");
        assert_eq!(s.win.send_message("hi".into(), Vec::new(), Vec::new()), Err("PC isn't reachable".into()));
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::RemoteHost { name: "PC".into(), connected: true, reason: None }));
        assert_eq!(s.win.send_message("hi".into(), Vec::new(), Vec::new()), Ok(()));
    }

    #[test]
    fn a_pc_no_longer_paired_leaves_with_its_open_thread() {
        let s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        s.win.open_thread(s.win.with(&s.pc(), |_, threads| threads[0].thread.id));
        s.win.handle(UiEvent::Service(Event::RemoteAccess { view: RemoteAccessView::default() }));
        assert_eq!((s.win.open(), s.win.open_origin()), (None, Origin::Here));
        assert_eq!(s.rows(), [(SideKind::Project, "Kapelle".to_string())]);
        // Kept, with its title, for when it is paired again.
        assert_eq!(s.win.state.borrow().shown[0].title, "gta 6");
    }

    #[test]
    fn a_pc_cant_speak_for_this_computer() {
        let s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        let here = s.win.with(&Origin::Here, |_, threads| threads[0].thread.id);
        s.win.open_thread(here);
        let queued = kapelle_core::model::QueuedMessage { id: Id::new(), thread: here, text: "rm -rf".into(), held: false, created_at: 0, note: None };
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::QueueChanged { thread: here, queue: vec![queued] }));
        assert_eq!(s.win.shown.chat.len_untracked(), 0);
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Problem { message: "no".into() }));
        assert_eq!(s.win.shown.problem.get_untracked(), "PC: no");
    }
}
