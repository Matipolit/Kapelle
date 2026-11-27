//! Other machines: one link to each, started the first time it is needed, what is known of each
//! for the window, and adding a project whose folder is on one. A machine is named in the
//! settings by its name, and known by the id it answered with the first time, kept there too.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::oneshot;

use crate::config::MachineConfig;
use crate::model::{Id, Ts};
use crate::protocol::{Event, MachineView};
use crate::remote::link::{Dial, LinkConfig, LinkEvent, LinkHandle, SshDial, spawn_link};
use crate::remote::wire::{CallId, JobId, MachineStatus, Outcome, Reply, Request};

use super::{Internal, Service};

/// How a machine is reached, given it and the program that runs ssh.
pub type Dialer = Arc<dyn Fn(&MachineConfig, &str) -> Result<Arc<dyn Dial>, String> + Send + Sync>;

/// Reaches each machine through ssh, using the data its `profile` names there (`default` if none).
pub fn ssh_dialer() -> Dialer {
    Arc::new(|machine: &MachineConfig, ssh_command: &str| {
        let dial = SshDial::new(ssh_command, &machine.ssh, machine.profile.as_deref().unwrap_or("default"))?;
        Ok(Arc::new(dial) as Arc<dyn Dial>)
    })
}

/// What is known of a machine in the settings.
pub(crate) struct MachineState {
    pub name: String,
    pub connected: bool,
    /// Since when it is connected, or not.
    pub since: Ts,
    /// Why it isn't connected, after a failed try or a refusal.
    pub reason: Option<String>,
    /// What it said of itself when it last connected.
    pub status: Option<MachineStatus>,
    /// Nothing is tried again until asked.
    pub refused: bool,
}

/// What a call to a machine was made for.
pub(super) enum Asked {
    /// Whether a folder is there, to add it as a project in `profile`.
    Folder { machine: String, profile: Option<Id> },
    Status { machine: String },
    /// The project's instructions, for `thread`'s session to start with.
    Context { thread: Id },
    /// The jobs there, after it connected.
    Jobs { machine: String },
    /// The end of the output of `job`, for a note to `thread`.
    Tail { thread: Id, job: JobId },
}

pub(crate) struct Machines {
    /// The links started, by machine name.
    links: Vec<(String, LinkHandle)>,
    states: Vec<MachineState>,
    /// The calls waiting for their answer.
    asked: Vec<(CallId, Asked)>,
    /// When the service started: machines not heard from are disconnected since then.
    started_at: Ts,
}

impl Machines {
    pub fn new(started_at: Ts) -> Machines {
        Machines { links: Vec::new(), states: Vec::new(), asked: Vec::new(), started_at }
    }

    fn link(&self, name: &str) -> Option<&LinkHandle> {
        self.links.iter().find(|(known, _)| known == name).map(|(_, link)| link)
    }

    fn state(&self, name: &str) -> Option<&MachineState> {
        self.states.iter().find(|state| state.name == name)
    }

    fn state_mut(&mut self, name: &str) -> &mut MachineState {
        match self.states.iter().position(|state| state.name == name) {
            Some(at) => &mut self.states[at],
            None => {
                let state = MachineState { name: name.to_owned(), connected: false, since: self.started_at, reason: None, status: None, refused: false };
                self.states.push(state);
                self.states.last_mut().expect("just pushed")
            }
        }
    }
}

impl Service {
    /// The link to the machine with the id `machine`, started the first time.
    pub(crate) fn link(&mut self, machine: Id) -> Result<LinkHandle, String> {
        let name = self.config.machines.iter().find(|known| known.id == Some(machine)).map(|known| known.name.clone());
        let name = name.ok_or_else(|| "This project's machine isn't in Kapelle's settings any more.".to_owned())?;
        self.link_named(&name)
    }

    /// The name the settings give the machine with the id `machine`.
    pub(crate) fn machine_name(&self, machine: Id) -> String {
        self.config.machines.iter().find(|known| known.id == Some(machine)).map_or_else(|| "another machine".to_owned(), |known| known.name.clone())
    }

    /// The name of the machine `project` lives on, if that isn't this one.
    pub(super) fn remote_machine_of(&self, project: Id) -> Option<String> {
        let project = self.projects.iter().find(|known| known.id == project)?;
        project.is_remote(self.store.machine()).then(|| self.machine_name(project.machine))
    }

    /// The link to the machine named `name`, started the first time. It dials at once, and its
    /// events come to the service's loop as `Internal::Link`.
    pub(super) fn link_named(&mut self, name: &str) -> Result<LinkHandle, String> {
        if let Some(link) = self.machines.link(name) {
            return Ok(link.clone());
        }
        let machine = self.config.machines.iter().find(|known| known.name == name);
        let machine = machine.ok_or_else(|| format!("No machine is named {name} in Kapelle's settings."))?;
        let dial = (self.dialer)(machine, &self.config.ssh_command)?;
        let mut config = LinkConfig::new(name, self.store.machine(), machine.id);
        config.clock = self.clock.clone();
        let (events, mut receiver) = unbounded_channel();
        let (internal, named) = (self.internal.clone(), name.to_owned());
        tokio::spawn(async move {
            while let Some(event) = receiver.recv().await {
                if internal.send(Internal::Link { machine: named.clone(), event }).is_err() {
                    return;
                }
            }
        });
        let link = spawn_link(config, dial, events);
        self.machines.links.push((name.to_owned(), link.clone()));
        Ok(link)
    }

    /// Asks the machine named `machine` whether `path` is a folder there; the project is added
    /// when it answers, by the path it answers with.
    pub(super) fn add_project_on(&mut self, path: PathBuf, profile: Option<Id>, machine: String) {
        // Refused, it would never be asked.
        if let Some(MachineState { refused: true, reason: Some(reason), .. }) = self.machines.state(&machine) {
            return self.emit(Event::Problem { message: reason.clone() });
        }
        let link = match self.link_named(&machine) {
            Ok(link) => link,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        let (call, outcome) = link.call(Request::ListDir { path: path.to_string_lossy().into_owned() });
        self.ask(call, Asked::Folder { machine, profile }, outcome);
    }

    /// Connects to the machine named `name` at once.
    pub(super) fn reconnect_machine(&mut self, name: String) {
        if let Some(link) = self.machines.link(&name) {
            return link.reconnect_now();
        }
        // A link dials as it starts.
        if let Err(message) = self.link_named(&name) {
            self.emit(Event::Problem { message });
        }
    }

    /// Waits, off the loop, for the answer to `call`, which comes back as `Internal::Answered`.
    pub(super) fn ask(&mut self, call: CallId, asked: Asked, outcome: oneshot::Receiver<Outcome>) {
        self.machines.asked.push((call, asked));
        let internal = self.internal.clone();
        tokio::spawn(async move {
            let _ = internal.send(Internal::Answered { call, outcome: outcome.await.ok() });
        });
    }

    /// A machine answered a call. `None`: the call was given up.
    pub(super) fn answered(&mut self, call: CallId, outcome: Option<Outcome>) {
        let Some(at) = self.machines.asked.iter().position(|(known, _)| *known == call) else { return };
        let (_, asked) = self.machines.asked.remove(at);
        match (asked, outcome) {
            (Asked::Folder { machine, profile }, Some(Outcome::Done(Reply::Dir { path, .. }))) => {
                // Connected came before any answer, and with it the machine's id.
                match self.config.machines.iter().find(|known| known.name == machine).and_then(|known| known.id) {
                    Some(id) => self.keep_project(id, PathBuf::from(path), profile),
                    None => {
                        log::error!("{machine} answered before saying which computer it is");
                        self.emit(Event::Problem { message: format!("{path} wasn't added: {machine} hadn't said which computer it is yet. Add it again.") });
                    }
                }
            }
            (Asked::Folder { .. }, Some(Outcome::Failed { message })) => self.emit(Event::Problem { message }),
            (Asked::Status { machine }, Some(Outcome::Done(Reply::Status(status)))) => self.learned_status(&machine, status),
            (Asked::Context { thread }, outcome) => self.context_answered(thread, call, outcome),
            (Asked::Jobs { machine }, outcome) => self.jobs_listed(&machine, call, outcome),
            (Asked::Tail { thread, job }, outcome) => self.tail_read(thread, job, outcome),
            (Asked::Folder { machine, .. } | Asked::Status { machine }, Some(outcome)) => {
                log::warn!("{machine} answered with something else than was asked: {outcome:?}");
            }
            (_, None) => {}
        }
    }

    /// The link to the machine named `machine` says what happened.
    pub(super) fn link_event(&mut self, machine: String, event: LinkEvent) {
        let now = self.clock.now();
        match event {
            LinkEvent::Connected { machine: id, kapelle } => {
                log::info!("remote: connected to {machine}, Kapelle {kapelle}");
                self.learned_id(&machine, id);
                let state = self.machines.state_mut(&machine);
                *state = MachineState { since: now, connected: true, reason: None, refused: false, status: state.status.take(), name: machine.clone() };
                if let Some(link) = self.machines.link(&machine).cloned() {
                    let (call, outcome) = link.call(Request::Status);
                    self.ask(call, Asked::Status { machine: machine.clone() }, outcome);
                }
                self.emit_machines();
                self.list_jobs(&machine);
            }
            // After a refusal, a try that failed says nothing of which computer answers there: the
            // link tries again by itself, and what waits for the machine waits again.
            LinkEvent::Disconnected { reason } => {
                let state = self.machines.state_mut(&machine);
                if state.connected {
                    state.since = now;
                }
                if state.connected || state.refused || state.reason.as_ref() != Some(&reason) {
                    (state.connected, state.reason, state.refused) = (false, Some(reason), false);
                    self.emit_machines();
                }
            }
            LinkEvent::Refused { message } => {
                let state = self.machines.state_mut(&machine);
                if state.connected {
                    state.since = now;
                }
                (state.connected, state.reason, state.refused) = (false, Some(message.clone()), true);
                self.emit_machines();
                self.fail_waiting(&machine, &message);
                self.give_up_folders(&machine, message);
            }
            LinkEvent::JobEnded { job } => self.pc_job_ended(&machine, job),
            // No job's output is watched yet.
            LinkEvent::Output { .. } => {}
        }
    }

    /// What the machine named `machine` said of itself, the last time.
    pub(super) fn learned_status(&mut self, machine: &str, status: MachineStatus) {
        let state = self.machines.state_mut(machine);
        if state.status.as_ref() != Some(&status) {
            let gpus = if status.gpus.is_empty() { "no GPU found".to_owned() } else { status.gpus.join(", ") };
            log::info!("remote: {machine} is {}, {gpus}, {} CPUs, Kapelle {}", status.os, status.cpus, status.kapelle);
            state.status = Some(status);
        }
    }

    /// Whether the machine named `machine` is connected.
    pub(super) fn machine_connected(&self, machine: &str) -> bool {
        self.machines.state(machine).is_some_and(|state| state.connected)
    }

    /// Why the machine named `machine` was refused, if it was: nothing is sent to it until it is
    /// reached again.
    pub(super) fn machine_refused(&self, machine: &str) -> Option<&str> {
        self.machines.state(machine).filter(|state| state.refused)?.reason.as_deref()
    }

    /// What the machine named `machine` said of itself when it last did.
    pub(super) fn machine_status(&self, machine: &str) -> Option<&MachineStatus> {
        self.machines.state(machine)?.status.as_ref()
    }

    /// The first id a machine answered with is the one it keeps: saved in the settings, and a
    /// machine answering with another later is refused.
    fn learned_id(&mut self, machine: &str, id: Id) {
        let Some(known) = self.config.machines.iter_mut().find(|known| known.name == machine) else { return };
        if known.id.is_some() {
            return;
        }
        known.id = Some(id);
        if let Err(err) = self.config.save_machine_id(&self.paths.config_file, machine, id) {
            self.emit(Event::Problem { message: format!("Kapelle couldn't save its settings: {err}") });
        }
    }

    /// A refused machine won't answer: what else waits for it fails at once with `message`, as it
    /// would wait for good. A session waiting for its instructions starts without them, a note
    /// waiting for its job's output goes without it, and the agent's tool calls are answered.
    fn fail_waiting(&mut self, machine: &str, message: &str) {
        let asked = self.machines.asked.iter().filter(|(_, asked)| match asked {
            // `give_up_folders`.
            Asked::Folder { .. } => false,
            Asked::Status { machine: of } | Asked::Jobs { machine: of } => of == machine,
            Asked::Context { thread } | Asked::Tail { thread, .. } => self.machine_of(*thread).as_deref() == Some(machine),
        });
        let mut calls: Vec<CallId> = asked.map(|(call, _)| *call).collect();
        calls.extend(self.pc_tool_calls(machine));
        if calls.is_empty() {
            return;
        }
        let Some(link) = self.machines.link(machine) else { return };
        for call in calls {
            link.fail(call, message.to_owned());
        }
    }

    /// A refused machine won't answer: the folders asked of it are given up, and the person who
    /// asked is told why.
    fn give_up_folders(&mut self, machine: &str, message: String) {
        let asked = std::mem::take(&mut self.machines.asked);
        let (given_up, waiting): (Vec<_>, Vec<_>) = asked.into_iter().partition(|(_, asked)| matches!(asked, Asked::Folder { machine: of, .. } if of == machine));
        self.machines.asked = waiting;
        if given_up.is_empty() {
            return;
        }
        if let Some(link) = self.machines.link(machine) {
            for (call, _) in &given_up {
                link.cancel(*call);
            }
        }
        self.emit(Event::Problem { message });
    }

    pub(super) fn emit_machines(&self) {
        let machines = self
            .config
            .machines
            .iter()
            .map(|machine| {
                let state = self.machines.state(&machine.name);
                MachineView {
                    name: machine.name.clone(),
                    id: machine.id,
                    connected: state.is_some_and(|state| state.connected),
                    since: state.map_or(self.machines.started_at, |state| state.since),
                    reason: state.and_then(|state| state.reason.clone()),
                    jobs_running: self.jobs_running_on(&machine.name),
                }
            })
            .collect();
        self.emit(Event::Machines { machines });
    }
}

/// What the reader says of a file on another machine.
pub(super) fn reading_later(machine: &str) -> String {
    format!("Reading files on {machine} comes in a later version.")
}
