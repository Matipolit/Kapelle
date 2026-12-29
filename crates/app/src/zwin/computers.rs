//! The other computers in the window: a connection to each that has projects shown here, what
//! they say taken in beside what this Kapelle's service says, and each command sent where the
//! thread or project it names is. What can be worked out without a window is in
//! `kapelle_core::window::computers`.

use kapelle_core::access::pairing::host_name;
use kapelle_core::access::{Identity, Key};
use kapelle_core::config::{Paths, RemoteHost};
use kapelle_core::model::{Id, Project, ProviderInfo};
use kapelle_core::protocol::{Command, Event, MachineView, PairedView, SettingsView, ThreadView, UsageView};
use kapelle_core::window::computers::{ComputerState, Computers, ComputersSink, Origin, Reach, show_project};

use super::state::{Page, Picture, Win};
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
        self.send_as(origin, command);
    }

    /// Sends `command` to `origin`, whose what it names is: a row of its section says so.
    pub fn send_as(&self, origin: Origin, command: Command) {
        // Which profile lists a paired computer's project is this window's own business.
        if let (Origin::Computer(key), Command::MoveProject { project, profile }) = (&origin, &command) {
            return self.move_shown(key, *project, *profile);
        }
        // It would be lost on the way with no word. A message says so itself (`send_message`),
        // and a thread opened is opened there once it is back.
        let by_itself = matches!(
            command,
            Command::OpenThreadEnd { .. } | Command::CloseThread | Command::Send { .. } | Command::ReadItems { .. } | Command::ListCommands { .. } | Command::ReadImage { .. } | Command::ListFiles { .. }
        );
        let away = self.not_connected(&origin);
        if !by_itself && !away.is_empty() {
            return self.set_problem(away);
        }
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

    /// Whether the open thread's files are on another computer than the user is at: a paired one's
    /// thread, or any in a window on another Kapelle.
    pub fn open_elsewhere(&self) -> bool {
        self.onto.borrow().is_some() || self.open_origin() != Origin::Here
    }

    /// Starts the open thread's job `job` again with its window here ("Show me"): this Kapelle's
    /// service does it for a thread of its own, the window for one on a paired computer, or on the
    /// one it is a window on.
    pub fn show_job(&self, job: Id) {
        let Some(thread) = self.open() else { return };
        if let Some((host, dir)) = &*self.onto.borrow() {
            if let Some(computers) = &mut *self.computers.borrow_mut() {
                computers.show_job_of(host.clone(), thread, job, "waypipe".into(), dir.clone());
            }
            return;
        }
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

    /// Why nothing can be asked of `origin` this moment: it isn't reachable, or not yet; empty
    /// when it can.
    pub fn not_connected(&self, origin: &Origin) -> String {
        self.of_computer(origin, |state| match state.reach {
            Reach::Connected => String::new(),
            Reach::Connecting => format!("Still connecting to {}; try again in a moment.", state.name),
            Reach::Unreachable(_) => state.unreachable(),
        })
        .unwrap_or_default()
    }

    /// The paired computers this Kapelle can open changed, or which of them are shown: connects
    /// to those whose projects are shown here, or that the page shown is about, and lets the
    /// others go.
    pub fn sync_computers(&self) {
        let Some(connecting) = &*self.connecting.borrow() else { return };
        let Some(paired) = self.shown.remote_access.with_untracked(|access| access.as_ref().map(|access| access.paired.clone())) else { return };
        let asked = |key: &str| self.shown.page.with_untracked(|page| match page {
            Page::ShowProjects { computer } => computer == key,
            // Any of them may be picked.
            Page::AddProject { .. } | Page::WhereItRuns { .. } => true,
            _ => false,
        });
        let wanted: Vec<RemoteHost> = {
            let state = self.state.borrow();
            // One that lets nothing of its threads be seen would refuse: not dialled for a page.
            let may = |paired: &PairedView| paired.allows.is_none_or(|allows| allows.steer);
            // One a project was just added on says so yet.
            let awaited = |key: &str| self.awaited.borrow().iter().any(|awaited| awaited.key == key);
            paired.iter().filter(|paired| state.shown.iter().any(|shown| shown.computer == paired.key) || awaited(&paired.key) || self.moves_with(&paired.key) || asked(&paired.key) && may(paired)).filter_map(host_of).collect()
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
        // Reached another way from now on, or no longer: what a move had on its way is lost.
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
            self.lose_move(origin);
            self.router.borrow_mut().forget(origin);
            if self.open_origin() == *origin {
                self.close_thread();
            }
        }
        {
            let states = self.states.borrow();
            let paired: Vec<&str> = states.iter().map(|state| state.key.as_str()).collect();
            self.router.borrow_mut().shown(&self.state.borrow().shown, &paired);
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
                self.forget_removed(&origin);
                self.show_awaited(&key);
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
                if matches!(event, Event::RemoteHost { connected: true, .. }) {
                    self.forget_unanswered(&origin);
                }
                self.computers_changed();
                if self.open_origin() == origin {
                    self.share_known();
                }
            }
            Event::Problem { message } => {
                self.keep_removed(&origin);
                // Why a project wasn't added, most likely: said once.
                self.awaited.borrow_mut().iter_mut().filter(|awaited| awaited.key == key).for_each(|awaited| awaited.answered = true);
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

    /// A computer is reached again: what the window asked it for by itself and wasn't answered is
    /// asked for anew.
    fn forget_unanswered(&self, origin: &Origin) {
        let router = self.router.borrow();
        let theirs = |project: &Id| router.project(*project) == *origin;
        self.slash_asked.borrow_mut().retain(|(project, _)| !theirs(project));
        self.images.borrow_mut().retain(|((project, _), _), picture| !(theirs(project) && *picture == Picture::Asked));
        self.shown.pictures.update(|n| *n += 1);
    }

    /// Lists `project` of the computer with `key` in the profile shown, or no longer does.
    pub fn show_project(&self, key: &str, project: &Project, on: bool) {
        self.show_project_in(key, project, self.shown_profile(), on);
    }

    pub(super) fn show_project_in(&self, key: &str, project: &Project, profile: Option<Id>, on: bool) {
        if show_project(&mut self.state.borrow_mut().shown, key, project, profile, &self.profiles(), on) {
            self.shown_changed();
        }
    }

    /// Lists `project` of the computer with `key` in `profile` instead of the one shown.
    fn move_shown(&self, key: &str, project: Id, profile: Id) {
        let Some(project) = self.project(project) else { return };
        let (profiles, now) = (self.profiles(), self.shown_profile());
        let changed = {
            let shown = &mut self.state.borrow_mut().shown;
            let added = show_project(shown, key, &project, Some(profile), &profiles, true);
            show_project(shown, key, &project, now, &profiles, false) || added
        };
        if changed {
            self.shown_changed();
        }
    }

    /// Which projects of other computers are shown changed: kept, and their computers connected
    /// to, or no longer.
    pub(super) fn shown_changed(&self) {
        self.shown.shown_projects.set(self.state.borrow().shown.clone());
        self.save_state();
        self.sync_computers();
        self.refresh_sidebar();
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

    use kapelle_core::model::{ModelChoice, PermissionMode, SlashCommand};
    use kapelle_core::protocol::{Found, RemoteAccessView};
    use kapelle_core::window::add_project::FolderPlace;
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
        let s = not_reached_yet(true);
        let (here, there) = threads(&s.ours, &s.theirs);
        s.win.handle(sidebar(&s.ours, &here));
        s.reached(true);
        s.win.computer_said(s.pc.clone(), sidebar(&s.theirs, &there));
        s
    }

    /// The PC paired, and nothing heard from it since the window opened; `shown`: its project is
    /// one shown here.
    fn not_reached_yet(shown: bool) -> Sections {
        let dir = tempfile::tempdir().unwrap();
        let (driver, win, commands) = super::super::bench::driver_with_commands(dir.path());
        let key = Identity::generate().key();
        let pc = key.to_string();
        *win.connecting.borrow_mut() = Some(Connecting { paths: Paths { data_dir: dir.path().into(), config_file: dir.path().join("config.json"), runtime_dir: dir.path().join("run") }, sink: Arc::new(|_, _| ()) });
        let (ours, theirs) = (project("Kapelle"), project("gta 6"));
        if shown {
            win.state.borrow_mut().shown = vec![ShownProject { computer: pc.clone(), project: theirs.id, profile: None, title: "gta 6".into(), color: None }];
        }
        let paired = serde_json::json!({"name": "PC", "key": pc, "computer": true, "connected": 0, "paired": 0, "may": {}, "allows": null, "direct": ["127.0.0.1:1"], "relay": null, "host": true, "machine": null});
        let view = RemoteAccessView { paired: vec![serde_json::from_value(paired).unwrap()], ..Default::default() };
        win.handle(UiEvent::Service(Event::RemoteAccess { view }));
        win.handle(sidebar(&ours, &[]));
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

        /// The PC is reached, or lost.
        fn reached(&self, connected: bool) {
            let reason = (!connected).then(|| "no route".to_string());
            self.win.computer_said(self.pc.clone(), UiEvent::Service(Event::RemoteHost { name: "PC".into(), connected, reason }));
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
    fn a_project_added_on_the_pc_is_shown_once_it_has_it() {
        let mut s = sections(|_, _| Default::default());
        s.win.show_page(Page::AddProject { on: None });
        let pc = FolderPlace::There { name: "PC".into(), key: Some(s.pc.clone()), machine: None };
        s.win.add_folder(pc, true, "~/code".into(), None);
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        // The PC says which folder that is.
        let answer = |path: &str, problem: Option<&str>| UiEvent::Service(Event::Folders { request, machine: String::new(), path: path.into(), folders: Vec::new(), problem: problem.map(String::from) });
        s.win.computer_said(s.pc.clone(), answer("/home/me/code", None));
        assert_eq!(s.win.shown.page.get_untracked(), Page::Chat);
        assert_eq!(s.win.state.borrow().shown.len(), 1, "not until it has it");
        let code = Project { path: "/home/me/code".into(), machine: s.theirs.machine, ..project("code") };
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Sidebar { projects: vec![s.theirs.clone(), code.clone()], threads: Vec::new(), scratch: None, here: Some(code.machine) }));
        assert!(s.rows().contains(&(SideKind::Project, "code".to_string())), "{:?}", s.rows());
        assert!(s.win.state.borrow().shown.iter().any(|shown| shown.project == code.id && shown.computer == s.pc));
        assert!(!std::iter::from_fn(|| s.commands.try_recv().ok()).any(|command| matches!(command, Command::AddProject { .. })), "it is the PC's, not this service's");
    }

    #[test]
    fn the_first_project_added_on_a_pc_is_shown_too() {
        let s = not_reached_yet(false);
        s.win.show_page(Page::AddProject { on: None });
        s.reached(true);
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Sidebar { projects: Vec::new(), threads: Vec::new(), scratch: None, here: Some(s.theirs.machine) }));
        s.win.add_folder(FolderPlace::There { name: "PC".into(), key: Some(s.pc.clone()), machine: None }, true, "/w".into(), None);
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Folders { request, machine: String::new(), path: "/w".into(), folders: Vec::new(), problem: None }));
        // The page is gone, and nothing of the PC's is shown yet: still connected, to hear of it.
        assert_eq!(s.win.shown.page.get_untracked(), Page::Chat);
        assert_eq!(s.win.shown.computers.with_untracked(|all| all.len()), 1);
        s.win.computer_said(s.pc.clone(), sidebar(&s.theirs, &[]));
        assert!(s.rows().contains(&(SideKind::Project, "gta 6".to_string())), "{:?}", s.rows());
    }

    #[test]
    fn a_project_the_pc_never_adds_is_given_up() {
        let s = not_reached_yet(false);
        s.win.show_page(Page::AddProject { on: None });
        s.reached(true);
        s.win.add_folder(FolderPlace::There { name: "PC".into(), key: Some(s.pc.clone()), machine: None }, true, "/w".into(), None);
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Folders { request, machine: String::new(), path: "/w".into(), folders: Vec::new(), problem: None }));
        zax::reactive::run_timers(std::time::Instant::now() + std::time::Duration::from_secs(60));
        assert_eq!(s.win.shown.problem.get_untracked(), "PC didn't say that it added /w. Try again, or look in Show projects….");
        assert_eq!(s.win.shown.computers.with_untracked(|all| all.len()), 0, "let go of");
    }

    #[test]
    fn a_new_thread_on_a_pc_not_reached_yet_is_still_the_pcs() {
        for gone in [false, true] {
            let mut s = not_reached_yet(true);
            if gone {
                s.reached(false);
            }
            s.sent_here();
            assert!(s.rows().contains(&(SideKind::Project, "gta 6".to_string())));
            s.win.new_thread(s.theirs.id);
            assert_eq!(s.win.open_origin(), s.pc());
            assert_eq!(s.win.shown.thread.with_untracked(|shown| shown.away.is_empty()), !gone);
            assert!(s.win.send_message("hi".into(), Vec::new(), Vec::new()).is_err());
            assert_eq!(s.sent_here(), [], "none of it is this service's");
        }
    }

    #[test]
    fn what_cant_reach_the_pc_is_said_not_lost() {
        let s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        let there = s.win.with(&s.pc(), |_, threads| threads[0].thread.id);
        s.win.open_thread(there);
        s.reached(false);
        assert_eq!(s.win.shown.problem.get_untracked(), "");
        for command in [Command::RenameThread { thread: there, title: "x".into() }, Command::AnswerApproval { thread: there, item: Id::new(), allow: true }] {
            s.win.set_problem(String::new());
            s.win.send(command);
            assert_eq!(s.win.shown.problem.get_untracked(), "PC isn't reachable");
        }
        s.win.delete_thread(&s.pc(), there);
        assert_eq!(s.win.open(), Some(there), "it isn't deleted");
        // What the window asks for by itself says nothing.
        s.win.set_problem(String::new());
        s.win.send(Command::ListCommands { project: s.theirs.id, provider: None });
        s.win.close_thread();
        assert_eq!(s.win.shown.problem.get_untracked(), "");
    }

    #[test]
    fn what_was_asked_for_while_the_pc_was_away_is_asked_again() {
        let s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        s.reached(false);
        s.win.open_thread(s.win.with(&s.pc(), |_, threads| threads[0].thread.id));
        assert_eq!(s.win.picture("a.png"), Picture::Asked);
        let asked = || s.win.slash_asked.borrow().iter().any(|(project, _)| *project == s.theirs.id);
        assert!(asked());
        let before = s.win.shown.pictures.get_untracked();
        s.reached(true);
        assert!(s.win.shown.pictures.get_untracked() > before, "the picture's view asks again");
        assert!(s.win.images.borrow().is_empty());
        assert!(asked(), "its commands have been asked for anew");
    }

    #[test]
    fn the_commands_offered_are_the_threads_own_agents() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        s.win.open_thread(s.win.with(&Origin::Here, |_, threads| threads[0].thread.id));
        let listed = |project: Id, provider: Option<&str>, name: &str| {
            let commands = vec![SlashCommand { name: name.into(), description: String::new(), argument_hint: String::new() }];
            UiEvent::Service(Event::Commands { project, provider: provider.map(String::from), commands })
        };
        let offered = |s: &Sections| s.win.shown.commands.with_untracked(|commands| commands.iter().map(|command| command.name.clone()).collect::<Vec<_>>());
        s.win.handle(listed(s.ours.id, Some("claude"), "compact"));
        s.win.handle(listed(s.ours.id, Some("codex"), "imagegen"));
        assert_eq!(offered(&s), ["compact"]);
        // A new thread, its agent changed before the first message: that one's are asked for.
        s.win.new_thread(s.ours.id);
        s.win.pick(ModelChoice { provider: "codex".into(), model: "gpt".into(), options: Default::default() }, PermissionMode::Ask);
        assert_eq!(offered(&s), ["imagegen"]);
        let asked: Vec<Command> = std::iter::from_fn(|| s.commands.try_recv().ok()).filter(|command| matches!(command, Command::ListCommands { .. })).collect();
        let ask = |provider: &str| Command::ListCommands { project: s.ours.id, provider: Some(provider.into()) };
        assert_eq!(asked, [ask("claude"), ask("codex")]);
        // An older computer doesn't say whose they are: they are offered to whichever agent.
        s.win.new_thread(s.theirs.id);
        s.win.pick(ModelChoice { provider: "codex".into(), model: "gpt".into(), options: Default::default() }, PermissionMode::Ask);
        s.win.computer_said(s.pc.clone(), listed(s.theirs.id, None, "old"));
        assert_eq!(offered(&s), ["old"]);
    }

    /// The filter's search, as the sidebar begins it a moment after the last key.
    fn search(s: &mut Sections, words: &str) -> Id {
        s.win.set_search_messages(true);
        s.win.shown.filter.set(words.into());
        s.win.refresh_sidebar();
        s.win.search_messages();
        let asked = std::iter::from_fn(|| s.commands.try_recv().ok()).filter_map(|command| match command {
            Command::SearchMessages { request, text } => {
                assert_eq!(text, words);
                Some(request)
            }
            _ => None,
        });
        asked.last().expect("this service is asked")
    }

    fn found(view: &ThreadView, line: &str) -> Found {
        Found { thread: view.thread.id, item: Id::new(), line: line.into() }
    }

    fn lines(s: &Sections) -> Vec<(String, String)> {
        let rows = s.win.shown.sidebar;
        (0..rows.len_untracked()).map(|at| rows.get_untracked(at)).filter(|row| !row.thread.is_empty()).map(|row| (row.title, row.found)).collect()
    }

    #[test]
    fn the_filter_finds_what_was_said_here_and_on_the_pc() {
        let mut s = sections(|ours, theirs| (vec![thread(ours, "Fix")], vec![thread(theirs, "Vulkan")]));
        let (here, there) = (s.win.with(&Origin::Here, |_, threads| threads[0].clone()), s.win.with(&s.pc(), |_, threads| threads[0].clone()));
        let old = search(&mut s, "plu");
        let request = search(&mut s, "plum");
        assert!(s.win.shown.searching.get_untracked());
        assert_eq!(lines(&s), []);
        let pcs = s.win.search_asked(&s.pc()).expect("the PC is asked, by a request of its own");
        let says = |request: Id, found: Vec<Found>| UiEvent::Service(Event::MessagesFound { request, found });
        s.win.handle(says(old, vec![found(&here, "plu")]));
        assert_eq!(lines(&s), [], "an answer to an older search");
        // The PC can't speak for a thread that is here.
        s.win.computer_said(s.pc.clone(), says(pcs, vec![found(&there, "a plum"), found(&here, "not its own")]));
        assert_eq!(lines(&s), [("Vulkan".to_string(), "a plum".to_string())]);
        assert!(s.win.shown.searching.get_untracked(), "this service hasn't answered");
        s.win.handle(says(request, vec![found(&here, "plum jam")]));
        assert_eq!(lines(&s), [("Fix".to_string(), "plum jam".to_string()), ("Vulkan".into(), "a plum".into())]);
        assert!(!s.win.shown.searching.get_untracked());
        // The next search: what was found stays until its answer, and then goes.
        let request = search(&mut s, "plums");
        assert_eq!(lines(&s).len(), 2);
        s.win.handle(says(request, Vec::new()));
        assert_eq!(lines(&s), []);
        // The PC takes its time: nothing more says that it is searched, and what it finds in the
        // end is shown all the same.
        assert!(s.win.shown.searching.get_untracked());
        let pcs = s.win.search_asked(&s.pc()).unwrap();
        s.win.search_waited();
        assert!(!s.win.shown.searching.get_untracked());
        s.win.computer_said(s.pc.clone(), says(pcs, vec![found(&there, "plums")]));
        assert_eq!(lines(&s), [("Vulkan".to_string(), "plums".to_string())]);
    }

    #[test]
    fn a_search_nobody_answered_in_time_shows_nothing_of_the_one_before() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        let here = s.win.with(&Origin::Here, |_, threads| threads[0].clone());
        let request = search(&mut s, "plum");
        s.win.handle(UiEvent::Service(Event::MessagesFound { request, found: vec![found(&here, "plum")] }));
        let request = search(&mut s, "quince");
        s.win.search_waited();
        assert_eq!(lines(&s), []);
        s.win.handle(UiEvent::Service(Event::MessagesFound { request, found: vec![found(&here, "quince")] }));
        assert_eq!(lines(&s), [("Fix".to_string(), "quince".to_string())]);
    }

    #[test]
    fn without_message_text_only_titles_count() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        let here = s.win.with(&Origin::Here, |_, threads| threads[0].clone());
        let request = search(&mut s, "plum");
        s.win.handle(UiEvent::Service(Event::MessagesFound { request, found: vec![found(&here, "plum")] }));
        assert_eq!(lines(&s).len(), 1);
        s.win.set_search_messages(false);
        s.win.search_messages();
        assert_eq!(lines(&s), []);
        assert!(!std::iter::from_fn(|| s.commands.try_recv().ok()).any(|command| matches!(command, Command::SearchMessages { .. })));
        // Kept for the next window.
        s.win.set_search_messages(true);
        assert!(crate::shared::start::load_state(&s._dir.path().join("ui.json")).search_messages);
    }

    #[test]
    fn a_thread_found_opens_at_what_was_said() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix"), thread(ours, "Other")], Vec::new()));
        let (fix, other) = s.win.with(&Origin::Here, |_, threads| (threads[0].clone(), threads[1].clone()));
        let item = |thread: Id, text: String| kapelle_core::model::Item { id: Id::new(), thread, parent: None, created_at: 1, updated_at: 1, body: kapelle_core::model::ItemBody::UserMessage { text } };
        let items: Vec<_> = (0..30).map(|n| item(fix.thread.id, format!("plum {n}"))).collect();
        let request = search(&mut s, "plum");
        let hit = Found { thread: fix.thread.id, item: items[3].id, line: "plum 3".into() };
        s.win.handle(UiEvent::Service(Event::MessagesFound { request, found: vec![hit.clone()] }));
        // Its rows come later; only its end, so what was said before is asked for.
        s.win.pick_row(Origin::Here, fix.thread.id);
        s.win.handle(crate::shared::threads::opened(&s.win.known_open, fix.thread.id, items[20..].to_vec(), Vec::new(), true));
        let before = std::iter::from_fn(|| s.commands.try_recv().ok()).find_map(|command| match command {
            Command::ReadItems { before, .. } => before,
            _ => None,
        });
        assert_eq!(before, Some(items[20].id));
        let gone_to = |s: &Sections| s.win.shown.scroll_to.get_untracked().0;
        let was = gone_to(&s);
        s.win.handle(UiEvent::Service(Event::ItemsRead { thread: fix.thread.id, items: items[..20].to_vec(), earlier: false }));
        assert_eq!(gone_to(&s), was + 1);
        // Picked again while it is open: there again. One not found that way opens as ever.
        s.win.pick_row(Origin::Here, fix.thread.id);
        assert_eq!(gone_to(&s), was + 2);
        s.win.pick_row(Origin::Here, other.thread.id);
        assert_eq!(gone_to(&s), was + 2);
        // Without a filter a thread opens at its end.
        s.win.shown.filter.set(String::new());
        s.win.search_messages();
        s.win.pick_row(Origin::Here, fix.thread.id);
        s.win.handle(crate::shared::threads::opened(&s.win.known_open, fix.thread.id, items.clone(), Vec::new(), false));
        assert_eq!(gone_to(&s), was + 2);
    }

    #[test]
    fn a_folder_that_isnt_there_keeps_the_page_and_says_so() {
        let s = sections(|_, _| Default::default());
        s.win.show_page(Page::AddProject { on: None });
        s.win.add_folder(FolderPlace::There { name: "PC".into(), key: Some(s.pc.clone()), machine: None }, true, "/nope".into(), None);
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        s.win.computer_said(s.pc.clone(), UiEvent::Service(Event::Folders { request, machine: String::new(), path: String::new(), folders: Vec::new(), problem: Some("/nope isn't a folder on PC.".into()) }));
        assert!(matches!(s.win.shown.page.get_untracked(), Page::AddProject { .. }));
        assert_eq!(s.win.shown.folders.with_untracked(|shown| shown.problem.clone()), "/nope isn't a folder on PC.");
    }

    #[test]
    fn moving_a_project_of_the_pcs_to_another_profile_is_told_to_nobody() {
        let mut s = sections(|_, _| Default::default());
        let profiles = ["Work", "Home"].map(|name| kapelle_core::profiles::Profile { id: Id::new(), name: name.into(), activity: None });
        let settings = serde_json::json!({"titleModel": null, "defaultModel": {"provider": "claude", "model": "haiku", "options": {}}, "defaultPermissionMode": "ask", "profiles": profiles});
        s.win.handle(UiEvent::Service(Event::Settings { settings: serde_json::from_value(settings).unwrap() }));
        assert!(s.rows().iter().any(|(_, title)| title == "gta 6"), "in the first, naming none");
        while s.commands.try_recv().is_ok() {}
        s.win.send(Command::MoveProject { project: s.theirs.id, profile: profiles[1].id });
        assert!(!s.rows().iter().any(|(_, title)| title == "gta 6"));
        assert_eq!(s.win.state.borrow().shown.iter().map(|shown| shown.profile).collect::<Vec<_>>(), [Some(profiles[1].id)]);
        assert!(s.commands.try_recv().is_err());
        s.win.show_profile(profiles[1].id);
        assert!(s.rows().iter().any(|(_, title)| title == "gta 6"));
    }

    #[test]
    fn a_file_named_in_a_thread_on_the_pc_is_read_from_the_pc() {
        let s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        s.win.open_thread(s.win.with(&s.pc(), |_, threads| threads[0].thread.id));
        super::super::chat::open_path(&s.win, "/no/such/file");
        assert!(s.win.reading.borrow().as_ref().is_some_and(|(_, project, target)| *project == s.theirs.id && target == "/no/such/file"));
    }

    /// In a window on another Kapelle all it shows is that computer's: a file is read from there, and
    /// Show me isn't left to that computer, whose own desktop it would open on.
    #[test]
    fn a_window_on_another_kapelle_opens_things_where_its_user_is() {
        let dir = tempfile::tempdir().unwrap();
        let (_driver, win, mut commands) = super::super::bench::driver_with_commands(dir.path());
        let ours = project("Kapelle");
        let view = thread(&ours, "Fix");
        win.handle(sidebar(&ours, std::slice::from_ref(&view)));
        win.open_thread(view.thread.id);
        let problems = Arc::new(std::sync::Mutex::new(Vec::new()));
        let said = problems.clone();
        let (me, host) = (Identity::generate(), RemoteHost { name: "PC".into(), key: Identity::generate().key(), direct: vec!["127.0.0.1:1".into()], relay: None, id: None, allows: None });
        *win.computers.borrow_mut() = Some(Computers::new(me, "laptop".into(), Arc::new(move |_, event| said.lock().unwrap().push(event))));
        *win.onto.borrow_mut() = Some((host, dir.path().join("show-me")));
        while commands.try_recv().is_ok() {}
        win.show_job(Id::new());
        super::super::chat::open_path(&win, "/no/such/file");
        assert!(win.reading.borrow().as_ref().is_some_and(|(_, _, target)| target == "/no/such/file"));
        let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert!(!sent.iter().any(|command| matches!(command, Command::ShowJob { .. })), "{sent:?}");
        // Asked over a connection of its own, which nothing answers here.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !problems.lock().unwrap().iter().any(|event| matches!(event, Event::Problem { message } if message.starts_with("Show me couldn't start it: "))) {
            assert!(std::time::Instant::now() < until, "Show me never said why it failed");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn the_pcs_own_machine_is_reconnected_by_the_name_it_has_there() {
        let s = sections(|_, _| Default::default());
        let there = Project { screen: true, ..s.theirs.clone() };
        let view = thread(&there, "Vulkan");
        s.win.computer_said(s.pc.clone(), sidebar(&there, std::slice::from_ref(&view)));
        s.win.open_thread(view.thread.id);
        assert_eq!(s.win.shown.thread.with_untracked(|shown| (shown.machine.clone(), shown.machine_there.clone())), ("PC".to_string(), "this computer".to_string()));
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

    // ---- "Where it runs…"

    impl Sections {
        /// Something the PC, or this Kapelle's service, says, as it comes to the window.
        fn pc_says(&self, event: Event) {
            self.win.handle(UiEvent::Computer { key: self.pc.clone(), event: Box::new(UiEvent::Service(event)) });
        }

        fn here_says(&self, event: Event) {
            self.win.handle(UiEvent::Service(event));
        }

        /// The PC lets this computer add projects, and runs `kapelle`.
        fn lets_projects(&self, kapelle: &str) {
            let mut view = self.win.shown.remote_access.get_untracked().unwrap();
            view.paired[0].allows = Some(kapelle_core::config::Allows::PHONE);
            view.paired[0].kapelle = Some(kapelle.into());
            self.here_says(Event::RemoteAccess { view });
        }

        /// What reached this Kapelle's service of a move since the last asking.
        fn moved_here(&mut self) -> Vec<Command> {
            let of_a_move = |command: &Command| matches!(command, Command::SetProjectPlace { .. } | Command::ExportThread { .. } | Command::ImportThread { .. } | Command::ThreadMoved { .. } | Command::KeepThread { .. } | Command::ProjectMoved { .. } | Command::AddProject { .. });
            std::iter::from_fn(|| self.commands.try_recv().ok()).filter(of_a_move).collect()
        }

        fn there(&self) -> FolderPlace {
            FolderPlace::There { name: "PC".into(), key: Some(self.pc.clone()), machine: None }
        }
    }

    fn said(projects: &[&Project], threads: &[ThreadView], here: Id) -> Event {
        Event::Sidebar { projects: projects.iter().map(|project| (*project).clone()).collect(), threads: threads.to_vec(), scratch: None, here: Some(here) }
    }

    #[test]
    fn where_it_runs_opens_as_it_is() {
        use super::super::moving::RunsNow;
        let s = sections(|_, _| Default::default());
        assert_eq!(s.win.runs_now(s.ours.id), Some(RunsNow { folder_on: String::new(), agent_there: false, path: "/w".into() }));
        assert_eq!(s.win.runs_now(s.theirs.id), Some(RunsNow { folder_on: s.pc.clone(), agent_there: true, path: "/w".into() }));
        s.win.where_it_runs(s.theirs.id);
        assert_eq!(s.win.shown.page.get_untracked(), Page::WhereItRuns { project: s.theirs.id });
        assert_eq!(s.win.shown.where_runs.with_untracked(|shown| (shown.title.clone(), shown.jobs_on.clone())), ("gta 6".to_string(), "PC".to_string()));
        // Both computers have their part in it: one that can't take it says why.
        let paired = || s.win.shown.remote_access.with_untracked(|access| access.as_ref().unwrap().paired.clone());
        assert_eq!(s.win.cant_move(&paired(), s.ours.id, None), "");
        assert_eq!(s.win.cant_move(&paired(), s.ours.id, Some(&s.pc)), "PC doesn't let this computer add projects there. Turn that on in Settings → Computers on PC.");
        s.lets_projects("0.9.4");
        assert_eq!(s.win.cant_move(&paired(), s.ours.id, Some(&s.pc)), "PC runs Kapelle 0.9.4; update it to move projects there.");
        assert_eq!(s.win.cant_move(&paired(), s.theirs.id, None), "PC runs Kapelle 0.9.4; update it to move projects there.");
        s.lets_projects("0.11.1");
        assert_eq!(s.win.cant_move(&paired(), s.theirs.id, None), "");
    }

    #[test]
    fn a_busy_project_waits_and_can_be_stopped() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        let mut working = s.win.with(&Origin::Here, |_, threads| threads[0].clone());
        (working.state, working.turn_running) = (kapelle_core::model::ThreadState::Working, true);
        s.win.where_it_runs(s.ours.id);
        assert_eq!(s.win.shown.where_runs.with_untracked(|shown| (shown.threads, shown.busy.threads)), (1, 0));
        s.here_says(said(&[&s.ours], &[working.clone()], s.ours.machine));
        assert_eq!(s.win.shown.where_runs.with_untracked(|shown| shown.busy.threads_said()), "1 thread is working: Stop it, or wait until it finishes.");
        s.sent_here();
        s.win.stop_busy(false);
        assert_eq!(s.sent_here(), [Command::Stop { thread: working.thread.id }]);
    }

    #[test]
    fn the_open_thread_goes_along() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        let fix = s.win.with(&Origin::Here, |_, threads| threads[0].clone());
        let (t, there) = (fix.thread.id, s.theirs.machine);
        s.lets_projects("0.11.1");
        s.win.open_thread(t);
        s.win.where_it_runs(s.ours.id);
        s.win.add_folder(s.there(), true, "~/kapelle".into(), Some(s.ours.id));
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        s.pc_says(Event::Folders { request, machine: String::new(), path: "/home/me/kapelle".into(), folders: Vec::new(), problem: None });
        assert_eq!(s.win.shown.moving.get_untracked().map(|shown| (shown.said, shown.going)), Some(("Moving 1 thread to PC…".to_string(), true)));
        assert_eq!(s.win.shown.page.get_untracked(), Page::WhereItRuns { project: s.ours.id }, "it shows how it goes");
        // The PC has it: it is listed here from then on.
        let made = Project { path: "/home/me/kapelle".into(), machine: there, title: "Kapelle".into(), ..project("Kapelle") };
        let theirs = s.theirs.clone();
        s.pc_says(said(&[&theirs, &made], &[], there));
        assert!(s.win.state.borrow().shown.iter().any(|shown| shown.project == made.id));
        assert_eq!(s.moved_here(), [Command::ExportThread { thread: t, part: 0 }]);
        let part = kapelle_core::protocol::ThreadPart { threads: vec![fix.thread.clone()], digest: "d".into(), last: true, ..Default::default() };
        s.here_says(Event::ThreadExported { thread: t, part: Some(Box::new(part)), problem: None });
        let moved = ThreadView { thread: kapelle_core::model::Thread { project: made.id, ..fix.thread.clone() }, ..fix.clone() };
        s.pc_says(said(&[&theirs, &made], &[moved], there));
        assert_eq!(s.win.open_origin(), Origin::Here, "still here, as long as it is on both");
        s.pc_says(Event::ThreadImported { thread: t, part: 0, done: true, problem: None });
        assert_eq!(s.moved_here(), [Command::ThreadMoved { thread: t, digest: "d".into() }]);
        s.here_says(said(&[&s.ours], &[], s.ours.machine));
        assert_eq!((s.win.open(), s.win.open_origin()), (Some(t), s.pc()));
        assert_eq!(s.moved_here(), [Command::ProjectMoved { project: s.ours.id }]);
        assert!(s.win.shown.moving.get_untracked().is_some(), "not done until it is gone");
        s.here_says(said(&[], &[], s.ours.machine));
        assert_eq!(s.win.shown.thread.with_untracked(|shown| (shown.title.clone(), shown.computer.clone())), ("Fix".to_string(), "PC".to_string()));
        assert_eq!((s.win.shown.page.get_untracked(), s.win.shown.moving.get_untracked()), (Page::Chat, None));
        assert!(s.rows().contains(&(SideKind::Project, "Kapelle".to_string())), "{:?}", s.rows());
    }

    #[test]
    fn a_project_that_came_here_is_no_longer_listed_under_the_pc() {
        let mut s = sections(|_, theirs| (Vec::new(), vec![thread(theirs, "Vulkan")]));
        s.lets_projects("0.11.1");
        let fix = s.win.with(&s.pc(), |_, threads| threads[0].clone());
        s.win.open_thread(fix.thread.id);
        s.win.where_it_runs(s.theirs.id);
        s.win.add_folder(FolderPlace::Here, false, "/w/gta".into(), Some(s.theirs.id));
        let request = s.win.shown.folders.with_untracked(|shown| shown.request).unwrap();
        s.here_says(Event::Folders { request, machine: String::new(), path: "/w/gta".into(), folders: Vec::new(), problem: None });
        assert!(matches!(&s.moved_here()[..], [Command::AddProject { path, machine: None, screen: false, .. }] if path.to_str() == Some("/w/gta")));
        let made = Project { path: "/w/gta".into(), machine: s.ours.machine, ..project("gta") };
        let ours = s.ours.clone();
        s.here_says(said(&[&ours, &made], &[], ours.machine));
        s.moved_here();
        s.pc_says(Event::ThreadExported { thread: fix.thread.id, part: Some(Box::new(kapelle_core::protocol::ThreadPart { threads: vec![fix.thread.clone()], digest: "d".into(), last: true, ..Default::default() })), problem: None });
        let moved = ThreadView { thread: kapelle_core::model::Thread { project: made.id, ..fix.thread.clone() }, ..fix.clone() };
        s.here_says(said(&[&ours, &made], &[moved], ours.machine));
        assert_eq!(s.win.open_origin(), s.pc(), "as opened, while it is on both");
        s.here_says(Event::ThreadImported { thread: fix.thread.id, part: 0, done: true, problem: None });
        s.pc_says(said(&[&s.theirs.clone()], &[], s.theirs.machine));
        assert_eq!(s.win.open_origin(), Origin::Here, "it is here now, and shown from here");
        s.pc_says(said(&[], &[], s.theirs.machine));
        assert_eq!(s.win.shown.moving.get_untracked(), None);
        assert!(s.win.state.borrow().shown.is_empty(), "{:?}", s.win.state.borrow().shown);
        assert!(!s.rows().iter().any(|(kind, title)| *kind == SideKind::Computer && title == "PC"), "{:?}", s.rows());
    }

    #[test]
    fn a_move_the_pc_goes_away_from_says_how_far_it_came() {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        s.lets_projects("0.11.1");
        let t = s.win.with(&Origin::Here, |_, threads| threads[0].thread.id);
        s.win.where_it_runs(s.ours.id);
        s.win.begin_move(s.ours.id, s.there(), true, "/w");
        s.moved_here();
        s.win.leave_page();
        assert_eq!(s.win.shown.computers.with_untracked(|all| all.len()), 1);
        s.pc_says(Event::RemoteHost { name: "PC".into(), connected: false, reason: Some("no route".into()) });
        assert_eq!(s.win.shown.problem.get_untracked(), "PC went away.");
        assert!(s.win.exists(t));
        // Said on the page if it shows; opened again, it says nothing of the last time.
        s.win.where_it_runs(s.ours.id);
        assert_eq!(s.win.shown.moving.get_untracked(), None);
    }

    #[test]
    fn a_row_acts_on_the_copy_it_shows() {
        // Cut on its way, a thread is on both computers.
        let mut s = sections(|ours, theirs| {
            let here = thread(ours, "Fix");
            let there = ThreadView { thread: kapelle_core::model::Thread { project: theirs.id, ..here.thread.clone() }, ..here.clone() };
            (vec![here], vec![there])
        });
        let t = s.win.with(&Origin::Here, |_, threads| threads[0].thread.id);
        s.sent_here();
        // Deleting the PC's, as told to, leaves this computer's alone.
        s.win.delete_thread(&s.pc(), t);
        s.win.send_as(s.pc(), Command::RenameThread { thread: t, title: "x".into() });
        assert_eq!(s.sent_here(), []);
        // Opened from the PC's section, it is the PC's that is written in.
        s.win.pick_thread(s.pc(), t);
        assert_eq!(s.win.open_origin(), s.pc());
        s.win.stop();
        assert_eq!(s.sent_here(), []);
        s.win.pick_thread(Origin::Here, t);
        assert_eq!(s.win.open_origin(), Origin::Here);
        s.win.delete_thread(&Origin::Here, t);
        assert!(s.sent_here().contains(&Command::DeleteThread { thread: t }));
    }

    /// A move to the PC begun, its thread asked for; `lose` ends it. The thread is let go on here.
    fn a_move_lost(lose: impl Fn(&Sections), said: &str) {
        let mut s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        s.lets_projects("0.11.1");
        let t = s.win.with(&Origin::Here, |_, threads| threads[0].thread.id);
        // The PC has the project already.
        s.win.begin_move(s.ours.id, s.there(), true, "/w");
        assert_eq!(s.moved_here(), [Command::ExportThread { thread: t, part: 0 }]);
        lose(&s);
        assert!(!s.win.is_moving());
        assert_eq!(s.win.shown.problem.get_untracked(), said);
        assert_eq!(s.moved_here(), [Command::KeepThread { thread: t }]);
    }

    #[test]
    fn a_move_ends_when_the_pc_is_removed() {
        a_move_lost(|s| s.here_says(Event::RemoteAccess { view: RemoteAccessView::default() }), "PC isn't connected any more.");
    }

    #[test]
    fn a_move_ends_when_a_step_is_never_answered() {
        let later = |_: &Sections| {
            zax::reactive::run_timers(std::time::Instant::now() + kapelle_core::window::moving::STEP_WAIT * 2);
        };
        a_move_lost(later, "PC didn't answer in time.");
    }

    #[test]
    fn a_move_ends_when_the_pc_is_connected_to_anew() {
        a_move_lost(|s| s.pc_says(Event::RemoteHost { name: "PC".into(), connected: true, reason: None }), "PC went away.");
    }

    #[test]
    fn a_second_move_has_its_own_time() {
        use kapelle_core::window::moving::STEP_WAIT;
        let s = sections(|ours, _| (vec![thread(ours, "Fix")], Vec::new()));
        s.lets_projects("0.11.1");
        let begin = std::time::Instant::now();
        s.win.begin_move(s.ours.id, s.there(), true, "/w");
        s.pc_says(Event::RemoteHost { name: "PC".into(), connected: false, reason: None });
        assert!(!s.win.is_moving());
        s.pc_says(Event::RemoteHost { name: "PC".into(), connected: true, reason: None });
        // The page opened anew says nothing of it, also once the first one's time is up.
        s.win.where_it_runs(s.ours.id);
        zax::reactive::run_timers(begin + STEP_WAIT * 2);
        assert_eq!(s.win.shown.moving.get_untracked(), None);
        // The next one's first step is timed too.
        s.win.begin_move(s.ours.id, s.there(), true, "/w");
        assert!(s.win.is_moving());
        zax::reactive::run_timers(begin + STEP_WAIT * 4);
        assert!(!s.win.is_moving());
        assert_eq!(s.win.shown.moving.get_untracked().map(|shown| shown.said), Some("PC didn't answer in time.".to_string()));
    }

    #[test]
    fn a_task_of_the_copy_opened_is_opened_beside_it() {
        // A thread and its task, on both computers.
        let s = sections(|ours, theirs| {
            let here = thread(ours, "Fix");
            let mut task = thread(ours, "Count");
            task.thread.task = Some(kapelle_core::model::TaskLink { parent: here.thread.id, title: "Count".into(), item: None, ended: Some(kapelle_core::model::TaskEnd::Done), told: true });
            let there = |view: &ThreadView| ThreadView { thread: kapelle_core::model::Thread { project: theirs.id, ..view.thread.clone() }, ..view.clone() };
            let both = [here, task];
            (both.to_vec(), both.iter().map(there).collect())
        });
        let (t, task) = s.win.with(&Origin::Here, |_, threads| (threads[0].thread.id, threads[1].thread.id));
        s.win.pick_thread(s.pc(), t);
        s.win.open_task(&task.to_string());
        assert_eq!((s.win.open(), s.win.open_origin()), (Some(task), s.pc()));
        s.win.go_back();
        assert_eq!((s.win.open(), s.win.open_origin()), (Some(t), s.pc()));
    }
}
