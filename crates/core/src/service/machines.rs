//! Other machines: one link to each, started the first time it is needed, what is known of each
//! for the window, the settings' machines added, edited, removed and tested, and adding a project
//! whose folder is on one. A machine is named in the settings by its name, and known by the id it
//! answered with the first time, kept there too.
//!
//! What the window waits for (a folder to add, a folder's folders, a Test, a file for the reader)
//! is given up after `Timings::ask_wait`: a machine that hangs rather than fails would otherwise
//! keep it waiting for good.
//!
//! A link is closed `Timings::link_grace` after nothing of its machine is left: no session or
//! session starting, job, note, question, tool call or output watched. Whether anything is left is
//! looked at `LINK_LOOKS` times a grace, on a deadline, rather than after everything the service's
//! loop handles: a link closes up to a look later than a grace after the last of it went.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::access::host::ClientId;
use crate::config::MachineConfig;
use crate::model::{Id, Ts};
use crate::protocol::{Event, FileBody, ImageBody, MachineCheck, MachineView};
use crate::machine::link::{Dial, LinkConfig, LinkEvent, LinkHandle, SshDial, spawn_link};
use crate::machine::wire::{CallId, Outcome, Reply, Request};
use crate::machine::job::JobId;
use crate::machine::OWN_MACHINE;
use crate::machine::status::MachineStatus;
use crate::protocol::UNKNOWN_MACHINE_PROBLEM;

use super::{Internal, Service, secrets};

/// How many times within `Timings::link_grace` the links are looked at for what is left of their
/// machines.
const LINK_LOOKS: u32 = 4;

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
    /// The id of the computer that answered, when it was refused for being another than before:
    /// `AcceptMachine` takes the machine to be that one.
    pub answered: Option<Id>,
}

/// What a call to a machine was made for.
pub(super) enum Asked {
    /// Whether the folder `path` is there, to add it as a project in `profile`.
    Folder { machine: String, path: PathBuf, profile: Option<Id> },
    /// Whether the folder `path` is there, to be `project`'s from now on: `client` asked.
    Place { machine: String, project: Id, client: ClientId },
    Status { machine: String },
    /// What the machine says of itself, for `TestMachine`.
    Test { machine: String },
    /// The folders in a folder there, for the window's `ListFolders` `request`.
    Folders { request: Id, machine: String },
    /// The project's instructions, for `thread`'s session to start with.
    Context { thread: Id },
    /// The jobs there, after it connected.
    Jobs { machine: String },
    /// The end of the output of `job`, for a note to `thread`.
    Tail { thread: Id, job: JobId },
    /// How long the output of `thread`'s `job` is, to show the window its end.
    OutputSize { thread: Id, job: JobId },
    /// The file at `path` there, for the reader's `request`: shown relative to `folder`, at `line`.
    File { request: Id, machine: String, folder: PathBuf, path: PathBuf, line: Option<u32> },
    /// The files in a project's folder there, for the window's `ListFiles` `request`.
    Files { request: Id, machine: String },
    /// An image there, which an agent showed in `project`'s `thread` as `target`.
    Image { project: Id, thread: Option<Id>, target: String, machine: String },
    /// Where the secret `label` the user gave `thread`'s agent was written there: its call waits
    /// on `reply`.
    Secret { thread: Id, machine: String, label: String, reply: oneshot::Sender<Result<String, String>> },
    /// The value of the secret `label` that `thread` was given and `machine` has, for `back`.
    SecretBack { back: Id, thread: Id, machine: String, label: String },
    /// Where the secret `label` that came along with `thread` was written there.
    SecretMoved { thread: Id, machine: String, label: String },
    /// Where the file attached to `thread`'s message, at `path` here, was written there.
    PutFile { thread: Id, placing: Id, machine: String, path: PathBuf },
    /// The file of the edit `request` under review of `thread`'s agent, for `look`.
    EditFile { thread: Id, machine: String, request: String, look: super::review::Look },
    /// Whether the copies `machine` has of the files attached to `thread`'s messages are deleted.
    DropFiles { thread: Id, machine: Id },
}

/// A link started: its events come with its key, which stays when the machine is renamed.
struct Linked {
    key: u64,
    name: String,
    handle: LinkHandle,
    /// Since when nothing of its machine is left.
    unused_since: Option<Instant>,
}

/// A call waiting for its answer, given up `until` then if the window waits for it.
struct Waiting {
    call: CallId,
    asked: Asked,
    until: Option<Instant>,
}

impl Asked {
    /// The name of the machine asked, where it is kept.
    fn machine_mut(&mut self) -> Option<&mut String> {
        match self {
            Asked::Folder { machine, .. } | Asked::Place { machine, .. } | Asked::Status { machine } | Asked::Test { machine } | Asked::Folders { machine, .. } | Asked::Jobs { machine } => Some(machine),
            Asked::File { machine, .. } | Asked::Files { machine, .. } | Asked::Image { machine, .. } | Asked::Secret { machine, .. } | Asked::SecretBack { machine, .. } | Asked::SecretMoved { machine, .. } | Asked::EditFile { machine, .. } | Asked::PutFile { machine, .. } => Some(machine),
            Asked::Context { .. } | Asked::Tail { .. } | Asked::OutputSize { .. } | Asked::DropFiles { .. } => None,
        }
    }
}

pub(crate) struct Machines {
    links: Vec<Linked>,
    /// The key of the next link started.
    next_key: u64,
    states: Vec<MachineState>,
    /// The calls waiting for their answer.
    asked: Vec<Waiting>,
    /// When the service started: machines not heard from are disconnected since then.
    started_at: Ts,
    /// When the links are next looked at (`follow_links`); `None` while there are none.
    look_at: Option<Instant>,
}

impl Machines {
    pub fn new(started_at: Ts) -> Machines {
        Machines { links: Vec::new(), next_key: 0, states: Vec::new(), asked: Vec::new(), started_at, look_at: None }
    }

    fn link(&self, name: &str) -> Option<&LinkHandle> {
        self.links.iter().find(|known| known.name == name).map(|known| &known.handle)
    }

    fn state(&self, name: &str) -> Option<&MachineState> {
        self.states.iter().find(|state| state.name == name)
    }

    fn state_mut(&mut self, name: &str) -> &mut MachineState {
        match self.states.iter().position(|state| state.name == name) {
            Some(at) => &mut self.states[at],
            None => {
                let state = MachineState { name: name.to_owned(), connected: false, since: self.started_at, reason: None, status: None, refused: false, answered: None };
                self.states.push(state);
                self.states.last_mut().expect("just pushed")
            }
        }
    }
}

impl Service {
    /// The link to the machine with the id `machine`, started the first time.
    pub(crate) fn link(&mut self, machine: Id) -> Result<LinkHandle, String> {
        if machine == self.store.machine() {
            return self.link_named(OWN_MACHINE);
        }
        let name = self.config.machines.iter().find(|known| known.id == Some(machine)).map(|known| known.name.clone());
        let name = name.ok_or_else(|| UNKNOWN_MACHINE_PROBLEM.to_owned())?;
        self.link_named(&name)
    }

    /// The name the settings give the machine with the id `machine`; this one's is `OWN_MACHINE`.
    pub(crate) fn machine_name(&self, machine: Id) -> String {
        if machine == self.store.machine() {
            return OWN_MACHINE.to_owned();
        }
        self.config.machines.iter().find(|known| known.id == Some(machine)).map_or_else(|| "another computer".to_owned(), |known| known.name.clone())
    }

    /// The name of the machine `project`'s folder is on, if that isn't this one: not whether it
    /// runs through a machine (`machine_project`).
    pub(super) fn remote_machine_of(&self, project: Id) -> Option<String> {
        let project = self.projects.iter().find(|known| known.id == project)?;
        project.is_remote(self.store.machine()).then(|| self.machine_name(project.machine))
    }

    /// Whether `project` is on another machine that isn't in the settings (gone from them, or
    /// there without its id): nothing can reach it, and its name is only `machine_name`'s stand-in.
    pub(super) fn on_unknown_machine(&self, project: Id) -> bool {
        let Some(project) = self.projects.iter().find(|known| known.id == project) else { return false };
        project.is_remote(self.store.machine()) && !self.config.machines.iter().any(|known| known.id == Some(project.machine))
    }

    /// How `machine` is reached: the paired way (then ssh, if it has a destination) when it is a
    /// paired computer, else as the dialer says.
    pub(super) fn dial_for(&mut self, machine: &MachineConfig) -> Result<Arc<dyn Dial>, String> {
        let Some(key) = machine.paired else { return (self.dialer)(machine, &self.config.ssh_command) };
        let ssh = (!machine.ssh.trim().is_empty()).then(|| (self.dialer)(machine, &self.config.ssh_command)).transpose()?;
        let host = self.config.remote_hosts.iter().find(|host| host.key == key).cloned();
        let Some(host) = host else {
            return ssh.ok_or_else(|| format!("{} isn't paired with this computer any more; pair it again in Settings → Computers.", machine.name));
        };
        let me = self.paired_identity()?;
        let reach = self.config.remote_access.reach();
        Ok(Arc::new(crate::access::client::PairedDial { host, me, name: crate::access::pairing::host_name(), reach, ssh, id: self.store.machine() }))
    }

    /// The link to the machine named `name`, if there is one: none is started.
    pub(super) fn link_if_any(&self, name: &str) -> Option<LinkHandle> {
        self.machines.link(name).cloned()
    }

    /// The link to the machine named `name`, started the first time. It dials at once, and its
    /// events come to the service's loop as `Internal::Link`.
    pub(super) fn link_named(&mut self, name: &str) -> Result<LinkHandle, String> {
        if let Some(linked) = self.machines.links.iter_mut().find(|known| known.name == name) {
            // Used now: its grace starts again from the next look that finds nothing left.
            linked.unused_since = None;
            return Ok(linked.handle.clone());
        }
        let here = self.store.machine();
        let (dial, id) = if name == OWN_MACHINE {
            let own = crate::machine::serve::LocalDial { socket: self.paths.remote_socket(), starter: self.machine_starter.clone() };
            (Arc::new(own) as Arc<dyn Dial>, Some(here))
        } else {
            let machine = self.config.machines.iter().find(|known| known.name == name).ok_or_else(|| no_machine(name))?.clone();
            (self.dial_for(&machine)?, machine.id)
        };
        let mut config = LinkConfig::new(name, here, id);
        config.clock = self.clock.clone();
        let (events, mut receiver) = unbounded_channel();
        let key = self.machines.next_key;
        self.machines.next_key += 1;
        let internal = self.internal.clone();
        crate::task::spawn(async move {
            while let Some(event) = receiver.recv().await {
                if internal.send(Internal::Link { link: key, event }).is_err() {
                    return;
                }
            }
        });
        let link = spawn_link(config, dial, events);
        self.machines.links.push(Linked { key, name: name.to_owned(), handle: link.clone(), unused_since: None });
        self.machines.look_at.get_or_insert_with(|| Instant::now() + self.timings.link_grace / LINK_LOOKS);
        // Not connected since the link opened, until it is; on its first try, with no reason yet
        // why not (a refusal stays: nothing is sent to it until it is reached again).
        let now = self.clock.now();
        let state = self.machines.state_mut(name);
        if !state.connected {
            state.since = now;
        }
        if !state.refused {
            state.reason = None;
        }
        self.emit_machines();
        Ok(link)
    }

    /// When it is time to (`link_deadline`): notes, for each link, whether anything of its
    /// machine is left, and since when nothing is; and closes those nothing has been left of for
    /// `link_grace`.
    pub(super) fn follow_links(&mut self, now: Instant) {
        if self.machines.look_at.is_none_or(|at| at > now) {
            return;
        }
        let used: Vec<bool> = self.machines.links.iter().map(|linked| self.machine_in_use(&linked.name)).collect();
        for (linked, used) in self.machines.links.iter_mut().zip(used) {
            if used {
                linked.unused_since = None;
            } else {
                linked.unused_since.get_or_insert(now);
            }
        }
        self.close_unused_links(now);
        self.machines.look_at = (!self.machines.links.is_empty()).then(|| now + self.timings.link_grace / LINK_LOOKS);
    }

    /// Whether anything of the machine named `machine` is left: a session of a thread there, or
    /// one starting, a job, a note, a question or a tool call waiting for its answer, or output
    /// shown.
    fn machine_in_use(&self, machine: &str) -> bool {
        let there = |thread: &Id| self.machine_of(*thread).as_deref() == Some(machine);
        let session = self.live.iter().any(|(thread, live)| (live.session.is_some() || live.starting.is_some()) && there(thread));
        let asked = self.machines.asked.iter().any(|waiting| match &waiting.asked {
            Asked::Folder { machine: of, .. } | Asked::Place { machine: of, .. } | Asked::Status { machine: of } | Asked::Test { machine: of } | Asked::Folders { machine: of, .. } | Asked::Jobs { machine: of } => of == machine,
            Asked::File { machine: of, .. } | Asked::Files { machine: of, .. } | Asked::Image { machine: of, .. } | Asked::Secret { machine: of, .. } | Asked::SecretBack { machine: of, .. } | Asked::SecretMoved { machine: of, .. } | Asked::EditFile { machine: of, .. } | Asked::PutFile { machine: of, .. } => of == machine,
            Asked::Context { thread } | Asked::Tail { thread, .. } | Asked::OutputSize { thread, .. } => there(thread),
            // Told again when it next connects.
            Asked::DropFiles { .. } => false,
        });
        session || asked || self.jobs_use(machine)
    }

    /// When the links are next looked at, which is when one is closed.
    pub(super) fn link_deadline(&self) -> Option<Instant> {
        self.machines.look_at
    }

    /// Closes the links nothing has been left of for `link_grace` until `now`: not connected from
    /// then on, and not tried again until something of their machine is wanted. Why a try failed
    /// is forgotten with the link; a refusal is kept.
    fn close_unused_links(&mut self, now: Instant) {
        let grace = self.timings.link_grace;
        let (closed, kept): (Vec<Linked>, Vec<Linked>) =
            std::mem::take(&mut self.machines.links).into_iter().partition(|linked| linked.unused_since.is_some_and(|since| since + grace <= now));
        self.machines.links = kept;
        if closed.is_empty() {
            return;
        }
        let at = self.clock.now();
        for linked in closed {
            log::info!("remote: nothing of {} is left, so its link is closed", linked.name);
            // Dropping its handle ends the link, and its connection.
            let state = self.machines.state_mut(&linked.name);
            (state.connected, state.since) = (false, at);
            if !state.refused {
                state.reason = None;
            }
        }
        self.emit_machines();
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
        self.ask_until(call, Asked::Folder { machine, path, profile }, outcome, self.timings.ask_wait);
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
        self.wait_for(call, asked, outcome, None);
    }

    /// As `ask`, for an answer the window waits for: past `wait`, the call is given up on its link
    /// and answered that the machine didn't answer in time.
    pub(super) fn ask_until(&mut self, call: CallId, asked: Asked, outcome: oneshot::Receiver<Outcome>, wait: Duration) {
        self.wait_for(call, asked, outcome, Some(Instant::now() + wait));
    }

    fn wait_for(&mut self, call: CallId, asked: Asked, outcome: oneshot::Receiver<Outcome>, until: Option<Instant>) {
        self.machines.asked.push(Waiting { call, asked, until });
        let internal = self.internal.clone();
        crate::task::spawn(async move {
            let _ = internal.send(Internal::Answered { call, outcome: outcome.await.ok() });
        });
    }

    /// When the first call the window waits for is given up.
    pub(super) fn ask_deadline(&self) -> Option<Instant> {
        self.machines.asked.iter().filter_map(|waiting| waiting.until).min()
    }

    /// Gives up the calls the window waited for until `now` or before: each is failed on its link,
    /// so an answer that comes later is dropped, and the window is told.
    pub(super) fn give_up_asks(&mut self, now: Instant) {
        let asked = std::mem::take(&mut self.machines.asked);
        let (late, waiting): (Vec<_>, Vec<_>) = asked.into_iter().partition(|waiting| waiting.until.is_some_and(|until| until <= now));
        self.machines.asked = waiting;
        for Waiting { call, asked, .. } in late {
            let machine = match &asked {
                Asked::Folder { machine, .. } | Asked::Place { machine, .. } | Asked::Status { machine } | Asked::Test { machine } | Asked::Folders { machine, .. } | Asked::Jobs { machine } => Some(machine.clone()),
                Asked::File { machine, .. } | Asked::Files { machine, .. } | Asked::Image { machine, .. } | Asked::Secret { machine, .. } | Asked::SecretBack { machine, .. } | Asked::SecretMoved { machine, .. } | Asked::EditFile { machine, .. } | Asked::PutFile { machine, .. } => Some(machine.clone()),
                Asked::Context { thread } | Asked::Tail { thread, .. } | Asked::OutputSize { thread, .. } => self.machine_of(*thread),
                Asked::DropFiles { machine, .. } => Some(self.machine_name(*machine)),
            };
            // Its thread is gone, and with it the way to its machine.
            let Some(machine) = machine else {
                log::info!("remote: call {call} of a thread that is gone was given up");
                continue;
            };
            let path = match &asked {
                Asked::Folder { path, .. } => Some(path.as_path()),
                _ => None,
            };
            let message = match &asked {
                // A PC that took the secret answers at once, and a link that drops fails it: one
                // still waiting reached a Kapelle that skipped the request.
                Asked::Secret { .. } => secrets::too_old(&machine),
                _ => self.no_answer(&machine, path),
            };
            log::info!("remote: {message}");
            if let Some(link) = self.machines.link(&machine) {
                link.fail(call, message.clone());
            }
            match asked {
                Asked::Folder { .. } => self.emit(Event::Problem { message }),
                Asked::Place { project, client, .. } => self.placed(client, project, Err(message)),
                Asked::Test { machine } => self.emit(Event::MachineTested { name: machine, check: None, problem: Some(message) }),
                Asked::Folders { request, machine } => self.no_folders(request, machine, message),
                Asked::File { request, folder, path, line, .. } => self.file_opened(request, &folder, path, line, FileBody::Unreadable { message }),
                Asked::Files { request, .. } => self.files_listed(request, Err(message)),
                Asked::Image { project, thread, target, .. } => self.emit(Event::ImageRead { project, thread, target, body: ImageBody::Unreadable { message } }),
                Asked::Secret { reply, .. } => {
                    let _ = reply.send(Err(message));
                }
                Asked::PutFile { thread, placing, machine, path } => self.file_put(thread, placing, &machine, &path, Some(Outcome::Failed { message })),
                Asked::SecretBack { back, thread, label, .. } => self.secret_back(back, thread, label, None),
                Asked::SecretMoved { thread, machine, label } => self.secret_moved(thread, &machine, label, None),
                Asked::EditFile { thread, request, look, .. } => self.edit_file_read(thread, &request, look, None),
                // Nobody waits for these in the window: they go on as without an answer.
                Asked::Status { .. } | Asked::DropFiles { .. } => {}
                Asked::Context { thread } => self.context_answered(thread, call, None),
                Asked::Jobs { machine } => self.jobs_listed(&machine, call, None),
                Asked::Tail { thread, job } => self.tail_read(thread, job, None),
                // The window is told, if it still waits for the output.
                Asked::OutputSize { job, .. } => self.output_sized(job, call, Some(Outcome::Failed { message })),
            }
        }
    }

    /// What the window is told of the machine named `machine` that didn't answer in time: about
    /// adding `path`, if it was asked for that; and why it isn't connected, if it said.
    pub(super) fn no_answer(&self, machine: &str, path: Option<&Path>) -> String {
        let mut message = match path {
            Some(path) => format!("{machine} didn't answer in time, so {} wasn't added.", path.display()),
            None => format!("{machine} didn't answer in time."),
        };
        if let Some(reason) = self.machines.state(machine).filter(|state| !state.connected).and_then(|state| state.reason.as_deref()) {
            message.push_str(" The last try: ");
            message.push_str(reason);
        }
        message
    }

    /// A machine answered a call. `None`: the call was given up.
    pub(super) fn answered(&mut self, call: CallId, outcome: Option<Outcome>) {
        let Some(at) = self.machines.asked.iter().position(|waiting| waiting.call == call) else { return };
        let asked = self.machines.asked.remove(at).asked;
        match (asked, outcome) {
            (Asked::Folder { machine, profile, .. }, Some(Outcome::Done(Reply::Dir { path, .. }))) => {
                // Connected came before any answer, and with it the machine's id.
                match self.config.machines.iter().find(|known| known.name == machine).and_then(|known| known.id) {
                    Some(id) => self.keep_project(id, PathBuf::from(path), profile, false),
                    None => {
                        log::error!("{machine} answered before saying which computer it is");
                        self.emit(Event::Problem { message: format!("{path} wasn't added: {machine} hadn't said which computer it is yet. Add it again.") });
                    }
                }
            }
            (Asked::Folder { .. }, Some(Outcome::Failed { message })) => self.emit(Event::Problem { message }),
            (Asked::Place { machine, project, client }, outcome) => self.place_answered(client, project, &machine, outcome),
            (Asked::Status { machine }, Some(Outcome::Done(Reply::Status(status)))) => self.learned_status(&machine, status),
            (Asked::Test { machine }, Some(Outcome::Done(Reply::Status(status)))) => self.tested(machine, status),
            (Asked::Test { machine }, Some(Outcome::Failed { message })) => self.emit(Event::MachineTested { name: machine, check: None, problem: Some(message) }),
            (Asked::Folders { request, machine }, Some(Outcome::Done(Reply::Dir { path, folders }))) => {
                self.emit(Event::Folders { request, machine, path, folders, problem: None });
            }
            (Asked::Folders { request, machine }, Some(Outcome::Failed { message })) => self.no_folders(request, machine, message),
            (Asked::Context { thread }, outcome) => self.context_answered(thread, call, outcome),
            (Asked::Jobs { machine }, outcome) => self.jobs_listed(&machine, call, outcome),
            (Asked::Tail { thread, job }, outcome) => self.tail_read(thread, job, outcome),
            (Asked::OutputSize { job, .. }, outcome) => self.output_sized(job, call, outcome),
            (Asked::File { request, machine, folder, path, line }, outcome) => self.file_read(request, &machine, &folder, path, line, outcome),
            (Asked::Files { request, machine }, outcome) => self.remote_files_listed(request, &machine, outcome),
            (Asked::Image { project, thread, target, machine }, outcome) => self.image_read(project, thread, target, &machine, outcome),
            (Asked::Secret { thread, machine, label, reply }, outcome) => self.secret_put(thread, &machine, &label, reply, outcome),
            (Asked::PutFile { thread, placing, machine, path }, outcome) => self.file_put(thread, placing, &machine, &path, outcome),
            (Asked::SecretBack { back, thread, label, .. }, outcome) => self.secret_back(back, thread, label, outcome),
            (Asked::SecretMoved { thread, machine, label }, outcome) => self.secret_moved(thread, &machine, label, outcome),
            (Asked::EditFile { thread, request, look, .. }, outcome) => self.edit_file_read(thread, &request, look, outcome),
            (Asked::DropFiles { thread, machine }, outcome) => self.copies_dropped(thread, machine, outcome),
            (Asked::Folder { machine, .. } | Asked::Status { machine } | Asked::Test { machine } | Asked::Folders { machine, .. }, Some(outcome)) => {
                log::warn!("{machine} answered with something else than was asked: {outcome:?}");
            }
            (_, None) => {}
        }
    }

    /// What the machine named `machine` said of itself, for its Test.
    fn tested(&mut self, machine: String, status: MachineStatus) {
        self.learned_status(&machine, status.clone());
        // Connected came before any answer, and with it the machine's id.
        let Some(id) = self.config.machines.iter().find(|known| known.name == machine).and_then(|known| known.id) else {
            log::error!("{machine} answered before saying which computer it is");
            let problem = format!("{machine} hadn't said which computer it is yet. Test it again.");
            return self.emit(Event::MachineTested { name: machine, check: None, problem: Some(problem) });
        };
        let check = MachineCheck {
            kapelle: status.kapelle,
            id,
            os: status.os,
            cpus: status.cpus,
            gpus: status.gpus,
            lingering: status.lingering,
            waypipe_there: status.waypipe,
            waypipe_here: self.waypipe_here(),
            screen_there: status.screen,
            screen_missing: status.screen_missing,
        };
        self.emit(Event::MachineTested { name: machine, check: Some(check), problem: None });
    }

    /// The link with the key `link` says what happened. One let go of (its machine removed) says
    /// nothing any more.
    pub(super) fn link_event(&mut self, link: u64, event: LinkEvent) {
        let Some(machine) = self.machines.links.iter().find(|known| known.key == link).map(|known| known.name.clone()) else { return };
        let now = self.clock.now();
        match event {
            LinkEvent::Connected { machine: id, kapelle } => {
                log::info!("remote: connected to {machine}, Kapelle {kapelle}");
                self.learned_id(&machine, id);
                let state = self.machines.state_mut(&machine);
                *state = MachineState { since: now, connected: true, reason: None, refused: false, answered: None, status: state.status.take(), name: machine.clone() };
                if let Some(link) = self.machines.link(&machine).cloned() {
                    let (call, outcome) = link.call(Request::Status);
                    self.ask(call, Asked::Status { machine: machine.clone() }, outcome);
                }
                self.emit_machines();
                self.list_jobs(&machine);
                self.drop_copies_on(&machine);
            }
            // After a refusal, a try that failed says nothing of which computer answers there: the
            // link tries again by itself, and what waits for the machine waits again.
            LinkEvent::Disconnected { reason } => {
                let state = self.machines.state_mut(&machine);
                if state.connected {
                    state.since = now;
                }
                if state.connected || state.refused || state.reason.as_ref() != Some(&reason) {
                    (state.connected, state.reason, state.refused, state.answered) = (false, Some(reason), false, None);
                    self.emit_machines();
                }
            }
            LinkEvent::Refused { message, answered } => {
                let state = self.machines.state_mut(&machine);
                if state.connected {
                    state.since = now;
                }
                (state.connected, state.reason, state.refused, state.answered) = (false, Some(message.clone()), true, answered);
                self.emit_machines();
                self.fail_waiting(&machine, &message);
                self.give_up_folders(&machine, message);
            }
            LinkEvent::JobEnded { job } => self.pc_job_ended(&machine, job),
            LinkEvent::Output { job, bytes, .. } => self.job_output(job, bytes),
        }
    }

    /// What the machine named `machine` said of itself, the last time.
    pub(super) fn learned_status(&mut self, machine: &str, status: MachineStatus) {
        let state = self.machines.state_mut(machine);
        if state.status.as_ref() != Some(&status) {
            let gpus = if status.gpus.is_empty() { "no GPU found".to_owned() } else { status.gpus.join(", ") };
            log::info!("remote: {machine} is {}, {gpus}, {} CPUs, Kapelle {}", status.os, status.cpus, status.kapelle);
            let lingering = state.status.as_ref().map(|known| known.lingering) != Some(status.lingering);
            let waypipe = state.status.as_ref().map(|known| known.waypipe) != Some(status.waypipe);
            state.status = Some(status);
            // The window says when it is off, and what Show me lacks.
            if lingering || waypipe {
                self.emit_machines();
            }
        }
    }

    /// Whether the machine named `machine` is connected.
    pub(super) fn machine_connected(&self, machine: &str) -> bool {
        self.machines.state(machine).is_some_and(|state| state.connected)
    }

    /// Whether Kapelle keeps a link to the machine named `machine` that lost it or failed to reach
    /// it, and says why: the window shows it disconnected (`protocol::machine_away`). A link still on
    /// its first dial isn't.
    pub(super) fn machine_lost(&self, machine: &str) -> bool {
        let reason = |state: &MachineState| state.reason.as_deref().is_some_and(|reason| !reason.is_empty());
        self.machines.link(machine).is_some() && self.machines.state(machine).is_some_and(|state| !state.connected && reason(state))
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
        let asked = self.machines.asked.iter().filter(|waiting| match &waiting.asked {
            // `give_up_folders`.
            Asked::Folder { .. } => false,
            Asked::Place { machine: of, .. } | Asked::Status { machine: of } | Asked::Test { machine: of } | Asked::Folders { machine: of, .. } | Asked::Jobs { machine: of } => of == machine,
            Asked::File { machine: of, .. } | Asked::Files { machine: of, .. } | Asked::Image { machine: of, .. } | Asked::Secret { machine: of, .. } | Asked::SecretBack { machine: of, .. } | Asked::SecretMoved { machine: of, .. } | Asked::EditFile { machine: of, .. } | Asked::PutFile { machine: of, .. } => of == machine,
            Asked::Context { thread } | Asked::Tail { thread, .. } | Asked::OutputSize { thread, .. } => self.machine_of(*thread).as_deref() == Some(machine),
            Asked::DropFiles { machine: of, .. } => self.machine_name(*of) == machine,
        });
        let mut calls: Vec<CallId> = asked.map(|waiting| waiting.call).collect();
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
        let (given_up, waiting): (Vec<_>, Vec<_>) = asked.into_iter().partition(|waiting| matches!(&waiting.asked, Asked::Folder { machine: of, .. } if of == machine));
        self.machines.asked = waiting;
        if given_up.is_empty() {
            return;
        }
        if let Some(link) = self.machines.link(machine) {
            for waiting in &given_up {
                link.cancel(waiting.call);
            }
        }
        self.emit(Event::Problem { message });
    }

    pub(super) fn emit_machines(&self) {
        // Looked for once, not once a machine.
        let waypipe_here = self.waypipe_here();
        let view = |name: &str, id: Option<Id>, ssh: &str, data: Option<&String>, show_me: String| {
            let state = self.machines.state(name);
            MachineView {
                name: name.to_owned(),
                id,
                connected: state.is_some_and(|state| state.connected),
                since: state.map_or(self.machines.started_at, |state| state.since),
                reason: state.and_then(|state| state.reason.clone()),
                jobs_running: self.jobs_running_on(name),
                ssh: ssh.to_owned(),
                data: data.cloned(),
                linked: self.machines.link(name).is_some(),
                refused: state.is_some_and(|state| state.refused),
                lingering: state.and_then(|state| state.status.as_ref()).map(|status| status.lingering),
                calls_running: self.calls_running_on(name),
                other_id_answered: state.is_some_and(|state| state.refused && state.answered.is_some()),
                show_me,
            }
        };
        let machines = self
            .config
            .machines
            .iter()
            .map(|machine| view(&machine.name, machine.id, &machine.ssh, machine.profile.as_ref(), self.show_me_missing(&machine.name, waypipe_here)))
            .collect();
        // Its programs open here, at this computer, without waypipe.
        let own = (self.projects.iter().any(|project| project.screen) || self.machines.link(OWN_MACHINE).is_some())
            .then(|| Box::new(view(OWN_MACHINE, Some(self.store.machine()), "", None, String::new())));
        self.emit(Event::Machines { machines, own });
    }
}

// ---- The machines in the settings

impl Service {
    /// A machine to reach by `ssh`, using the data `data` there. Nothing is dialed until it is used.
    pub(super) fn add_machine(&mut self, name: String, ssh: String, data: Option<String>) {
        let machine = match self.checked_machine(None, &name, &ssh, data) {
            Ok(machine) => machine,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        self.config.machines.push(machine);
        self.save_config();
        self.emit_machines();
    }

    /// The machine named `name` is named `new_name`, reached by `ssh` with the data `data`. Its
    /// work goes on under the new name; a new way to it is dialed at once, and the computer that
    /// answers there must be the one it was, if a project is on it. With none, it is whichever
    /// answers: a mistaken first destination is corrected so, and its id is learned again.
    pub(super) fn edit_machine(&mut self, name: &str, new_name: String, ssh: String, data: Option<String>) {
        let Some(at) = self.config.machines.iter().position(|known| known.name == name) else {
            return self.emit(Event::Problem { message: no_machine(name) });
        };
        let mut machine = match self.checked_machine(Some(name), &new_name, &ssh, data) {
            Ok(machine) => machine,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        let current = &self.config.machines[at];
        let moved = machine.ssh != current.ssh || machine.profile != current.profile;
        let here = self.store.machine();
        let used = current.id.is_some_and(|id| id != here && self.projects.iter().any(|project| project.machine == id));
        // Reached another way with nothing on it, it is what that way finds.
        let forget = moved && !used && current.id.is_some();
        machine.id = if forget { None } else { current.id };
        // The paired way stays: the same computer, whatever its ssh destination is called.
        machine.paired = current.paired;
        let before = std::mem::replace(&mut self.config.machines[at], machine.clone());
        self.save_config();
        let renamed = machine.name != before.name;
        if renamed {
            self.rename_machine(&before.name, &machine.name);
        }
        // Reached another way, it is what that way finds: not connected until it says hello, and
        // neither refused nor failed yet.
        let now = self.clock.now();
        if moved && let Some(state) = self.machines.states.iter_mut().find(|state| state.name == machine.name) {
            (state.connected, state.since, state.reason, state.refused, state.answered) = (false, now, None, false, None);
        }
        if let Some(link) = self.machines.link(&machine.name).cloned() {
            let dial = match moved.then(|| self.dial_for(&machine)) {
                Some(Ok(dial)) => Some(dial),
                Some(Err(message)) => {
                    self.emit(Event::Problem { message });
                    None
                }
                None => None,
            };
            if renamed || dial.is_some() {
                link.reconfigure(machine.name.clone(), dial, forget);
            }
        }
        self.emit_machines();
    }

    /// Everything known by the machine's name follows it to its new one.
    fn rename_machine(&mut self, from: &str, to: &str) {
        let machines = &mut self.machines;
        machines.states.retain(|state| state.name != to);
        for linked in machines.links.iter_mut().filter(|linked| linked.name == from) {
            linked.name = to.to_owned();
        }
        for state in machines.states.iter_mut().filter(|state| state.name == from) {
            state.name = to.to_owned();
        }
        for machine in machines.asked.iter_mut().filter_map(|waiting| waiting.asked.machine_mut()) {
            if machine == from {
                *machine = to.to_owned();
            }
        }
        self.machine_jobs.machine_renamed(from, to);
    }

    /// Refused while projects are on it: they would be left with no way to their folders.
    pub(super) fn remove_machine(&mut self, name: &str) {
        let Some(machine) = self.config.machines.iter().find(|known| known.name == name) else {
            return self.emit(Event::Problem { message: no_machine(name) });
        };
        let here = self.store.machine();
        let titles: Vec<&str> = match machine.id {
            Some(id) if id != here => self.projects.iter().filter(|project| project.machine == id).map(|project| project.title.as_str()).collect(),
            _ => Vec::new(),
        };
        if !titles.is_empty() {
            return self.emit(Event::Problem { message: format!("{name} still has projects: {}. Remove them first.", titles.join(", ")) });
        }
        self.config.machines.retain(|known| known.name != name);
        // Dropping its handle ends the link, once no tool call holds it.
        let machines = &mut self.machines;
        machines.links.retain(|linked| linked.name != name);
        machines.states.retain(|state| state.name != name);
        // What the window waits for is answered, as for a machine it never had.
        let mut unanswered = Vec::new();
        for mut waiting in std::mem::take(&mut machines.asked) {
            if waiting.asked.machine_mut().is_some_and(|machine| machine == name) {
                unanswered.push(waiting.asked);
            } else {
                machines.asked.push(waiting);
            }
        }
        self.save_config();
        self.emit_machines();
        for asked in unanswered {
            let message = no_machine(name);
            match asked {
                Asked::Folders { request, .. } => self.no_folders(request, name.to_owned(), message),
                Asked::Place { project, client, .. } => self.placed(client, project, Err(message)),
                Asked::File { request, folder, path, line, .. } => self.file_opened(request, &folder, path, line, FileBody::Unreadable { message }),
                Asked::Files { request, .. } => self.files_listed(request, Err(message)),
                Asked::Image { project, thread, target, .. } => self.emit(Event::ImageRead { project, thread, target, body: ImageBody::Unreadable { message } }),
                Asked::Secret { reply, .. } => {
                    let _ = reply.send(Err(message));
                }
                Asked::SecretBack { back, thread, label, .. } => self.secret_back(back, thread, label, None),
                Asked::SecretMoved { thread, label, .. } => self.secret_moved(thread, name, label, None),
                Asked::EditFile { thread, request, look, .. } => self.edit_file_read(thread, &request, look, None),
                Asked::PutFile { thread, placing, path, .. } => self.file_put(thread, placing, name, &path, Some(Outcome::Failed { message })),
                // Nobody waits for the rest in the window.
                _ => {}
            }
        }
    }

    /// The machine named `name`, refused because another computer than before answered there, is
    /// that computer from now on: its id is the new one in the settings, its projects move to it,
    /// and it is dialed again. What its threads had going on the one before (jobs, notes, output
    /// watched, commands) is dropped: it lived on another computer.
    pub(super) fn accept_machine(&mut self, name: &str) {
        let Some(at) = self.config.machines.iter().position(|known| known.name == name) else {
            return self.emit(Event::Problem { message: no_machine(name) });
        };
        let Some(answered) = self.machines.state(name).filter(|state| state.refused).and_then(|state| state.answered) else {
            return self.emit(Event::Problem { message: format!("{name} wasn't refused for answering as a different computer, so there is nothing to change.") });
        };
        if answered == self.store.machine() {
            return self.emit(Event::Problem { message: format!("{name} answers as this computer itself, so its projects can't be moved to it.") });
        }
        if let Some(other) = self.config.machines.iter().find(|known| known.id == Some(answered)) {
            return self.emit(Event::Problem { message: format!("The computer answering as {name} is {} in Kapelle's settings already.", other.name) });
        }
        let before = self.config.machines[at].id;
        // Found through the projects' machine, which is the id before: while it is configured.
        let calls = self.pc_tool_calls(name);
        let owed = self.owed_threads_on(name);
        self.config.machines[at].id = Some(answered);
        if let Err(err) = self.config.replace_machine_id(&self.paths.config_file, name, answered) {
            self.config.machines[at].id = before;
            return self.emit(Event::Problem { message: format!("Kapelle couldn't save its settings: {err}") });
        }
        log::info!("remote: {name} is the computer {answered} from now on, no longer {before:?}");
        if let Some(link) = self.machines.link(name).cloned() {
            let message = format!("{name} is another computer now, so what was asked of the one before was dropped.");
            for call in calls {
                link.fail(call, message.clone());
            }
        }
        self.forget_jobs_on(name, owed);
        // A machine that first answered as this computer has none of its projects: those are
        // this computer's.
        if let Some(before) = before.filter(|before| *before != self.store.machine()) {
            let moved: Vec<usize> = (0..self.projects.len()).filter(|at| self.projects[*at].machine == before).collect();
            for at in moved {
                self.projects[at].machine = answered;
                self.sink.check(self.store.put_project(&self.projects[at]));
            }
            self.sidebar_dirty = true;
        }
        // The link knew the computer before as the only one to talk to: a new one dials the new.
        self.machines.links.retain(|linked| linked.name != name);
        let now = self.clock.now();
        let state = self.machines.state_mut(name);
        (state.connected, state.since, state.reason, state.refused, state.answered) = (false, now, None, false, None);
        if let Err(message) = self.link_named(name) {
            self.emit(Event::Problem { message });
        }
        self.emit_machines();
    }

    /// The settings of a machine to be named `name`, or why they can't be: `current` is the
    /// machine's name now, if it is in the settings already.
    fn checked_machine(&self, current: Option<&str>, name: &str, ssh: &str, data: Option<String>) -> Result<MachineConfig, String> {
        let (name, ssh) = (name.trim(), ssh.trim());
        if name.is_empty() {
            return Err("A computer needs a name.".into());
        }
        // `--add-project <machine>:<path>` takes the name up to the first ":".
        if name.contains(':') {
            return Err("A computer's name can't have \":\" in it.".into());
        }
        if name.eq_ignore_ascii_case(OWN_MACHINE) || self.config.machines.iter().any(|known| known.name == name && Some(known.name.as_str()) != current) {
            return Err(format!("There is already a computer named {name}."));
        }
        let data = data.map(|data| data.trim().to_owned()).filter(|data| !data.is_empty());
        SshDial::new(&self.config.ssh_command, ssh, data.as_deref().unwrap_or("default"))?;
        Ok(MachineConfig { name: name.to_owned(), ssh: ssh.to_owned(), profile: data, id: None, paired: None })
    }

    /// Asks the machine named `name` what it is, through its own link: a second connection would
    /// end the first (the PC keeps one per laptop). One not connected is dialed at once, refused
    /// or waiting to try again, rather than at the end of its wait.
    pub(super) fn test_machine(&mut self, name: String) {
        if let Some(link) = self.machines.link(&name) {
            link.reconnect_now();
        }
        let link = match self.link_named(&name) {
            Ok(link) => link,
            Err(message) => return self.emit(Event::MachineTested { name, check: None, problem: Some(message) }),
        };
        let (call, outcome) = link.call(Request::Status);
        self.ask_until(call, Asked::Test { machine: name }, outcome, self.timings.ask_wait);
    }
}

// ---- Folders on a machine

impl Service {
    /// Asks the machine named `machine` for the folders in `path` (`""`: its home folder), for the
    /// window to browse: `Event::Folders` answers `request`. Machine `""` is this computer, for a
    /// client on a phone, which has no folder dialog of its own to pick them with.
    pub(super) fn list_folders(&mut self, request: Id, machine: String, path: String) {
        if machine.is_empty() {
            let event = match crate::machine::tools::context::list_dir(&path, None) {
                Ok((path, folders)) => Event::Folders { request, machine, path, folders, problem: None },
                Err(problem) => Event::Folders { request, machine, path: String::new(), folders: Vec::new(), problem: Some(problem) },
            };
            return self.emit(event);
        }
        // Refused, it would never be asked.
        if let Some(reason) = self.machine_refused(&machine) {
            let reason = reason.to_owned();
            return self.no_folders(request, machine, reason);
        }
        let link = match self.link_named(&machine) {
            Ok(link) => link,
            Err(message) => return self.no_folders(request, machine, message),
        };
        let (call, outcome) = link.call(Request::ListDir { path });
        self.ask_until(call, Asked::Folders { request, machine }, outcome, self.timings.ask_wait);
    }

    /// Tells the window why the folders it asked the machine named `machine` for didn't come.
    fn no_folders(&self, request: Id, machine: String, problem: String) {
        self.emit(Event::Folders { request, machine, path: String::new(), folders: Vec::new(), problem: Some(problem) });
    }
}

/// What is said of a machine the settings don't have.
pub(super) fn no_machine(name: &str) -> String {
    format!("No computer is named {name} in Kapelle's settings.")
}
