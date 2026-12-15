//! The part of Kapelle that runs the agents. It lives on a thread of its
//! own with a single-threaded tokio runtime and owns everything: the
//! database, the agents' processes, what every thread is doing. The window
//! sends it [`Command`]s and renders the [`Event`]s it sends back, and
//! reads nothing any other way.
//!
//! Nothing here wakes up on a clock's tick: every timer is a deadline
//! worked out from what is going on, and with nothing going on there is
//! none.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep_until};

use crate::agent::{Adapter, AgentError, AgentEvent};
use crate::config::{Config, Paths};
use crate::model::{
    BackgroundTask, Id, ModelInfo, PROJECT_COLORS, Project, ProviderInfo, SlashCommand, Thread, Ts, next_project_color, thread_state,
};
use crate::files;
use crate::mcp;
use crate::profiles::Profile;
use crate::protocol::{Command, Event, FileBody, ImageBody, NotifyKind, SettingsView, ThreadView};
use crate::remote::link::LinkEvent;
use crate::remote::wire::{CallId, Outcome};
use crate::store::{Store, StoreResult};
use crate::t3;
use crate::view::UNKNOWN_MACHINE_PROBLEM;

mod access;
mod attached_files;
mod handover;
mod import;
mod lifetime;
mod machines;
mod notify;
mod queue;
mod remote_files;
mod remote_jobs;
mod remote_sessions;
mod secrets;
mod show_me;
mod tasks;
pub mod titles;
mod turns;
mod usage;

pub use machines::{Dialer, ssh_dialer};
pub use remote_jobs::agent_note;
pub use access::host_name;
use turns::Live;

/// What time it is, so that tests can say.
pub trait Clock: Send + Sync {
    fn now(&self) -> Ts;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Ts {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as Ts)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Timings {
    /// Streamed text is handed to the window at most this often.
    pub flush: Duration,
    /// A streaming item is written to the database this often.
    pub persist: Duration,
    /// How long an agent's process is kept with nothing to do; `None`: the
    /// config's `idle_close_minutes`.
    pub idle_close: Option<Duration>,
    /// How long a new session of a project on another machine waits for the
    /// project's instructions before it starts without them.
    pub context_wait: Duration,
    /// How long the window waits for another machine's answer (adding a
    /// project there, Test) before it is given up. Longer than a link
    /// waits for a hello, so a dial that hangs says so first.
    pub ask_wait: Duration,
    /// How long a link to another machine is kept once nothing of that
    /// machine is left, so that what comes back to it soon finds it open.
    pub link_grace: Duration,
    /// How long an agent's request for a secret waits for the user before
    /// it is answered that none came: under the time Claude Code and Codex
    /// give a call of the `kapelle` server.
    pub secret_wait: Duration,
}

impl Default for Timings {
    fn default() -> Timings {
        Timings {
            flush: Duration::from_millis(50),
            persist: Duration::from_secs(2),
            idle_close: None,
            context_wait: Duration::from_secs(15),
            ask_wait: Duration::from_secs(35),
            link_grace: Duration::from_secs(5 * 60),
            secret_wait: Duration::from_secs(30 * 60),
        }
    }
}

/// The chat's text size can be set from here to here, in points.
pub const MIN_TEXT_SIZE: u32 = 7;
pub const MAX_TEXT_SIZE: u32 = 24;

pub struct ServiceConfig {
    pub paths: Paths,
    pub adapters: Vec<Arc<dyn Adapter>>,
    pub clock: Arc<dyn Clock>,
    pub timings: Timings,
    /// T3 Code's home, whose chats can be imported: `t3::default_home()`.
    pub t3_home: PathBuf,
    /// How other machines are reached: `ssh_dialer()`.
    pub dialer: Dialer,
    /// What Claude Code starts, as `<it> --mcp-bridge <socket> <token>`, to reach the `kapelle`
    /// tools: this program.
    pub bridge_program: PathBuf,
    /// How the plan's usage is fetched; `None`: it isn't.
    pub usage: Option<crate::usage::Fetcher>,
    /// Where the secrets the user gives agents are written: `secrets::dir_for(&paths)`, in this
    /// instance's runtime folder. `None`: nowhere, and an agent's request for one is refused.
    pub secrets: Option<PathBuf>,
    /// What runs waypipe for "Show me": `waypipe`, looked for on `PATH`, or a path.
    pub waypipe: String,
}

/// Where events go. Called on the service's thread.
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

/// A running service. Dropping it shuts the service down and waits for it.
pub struct Handle {
    commands: UnboundedSender<Command>,
    internal: UnboundedSender<Internal>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    /// A handle whose commands go to `commands`, read on `thread`, which ends at a `Shutdown`: a
    /// connection to another Kapelle's service (`access::client`).
    pub fn detached(commands: UnboundedSender<Command>, thread: JoinHandle<()>) -> Handle {
        let (internal, _) = unbounded_channel();
        Handle { commands, internal, thread: Some(thread) }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// For tests: the token the `kapelle --mcp-bridge` of `thread`'s session shows, made if the
    /// thread has none. Waits for the service.
    #[doc(hidden)]
    pub fn mcp_token(&self, thread: Id) -> String {
        let (reply, token) = oneshot::channel();
        let _ = self.internal.send(Internal::McpToken { thread, reply });
        token.blocking_recv().unwrap_or_default()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Starts the service. An `Err` says why it couldn't: the database.
impl Service {
    /// Whether waypipe is installed on this computer, for Test and Show me.
    fn waypipe_here(&self) -> bool {
        program_there(&self.waypipe)
    }
}

/// Whether `program` can be run: an executable file at its path, or on `PATH` if it is a bare name.
fn program_there(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if program.contains('/') {
        std::fs::metadata(program).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    } else {
        crate::remote::on_path(program)
    }
}

pub fn spawn(config: ServiceConfig, sink: EventSink) -> Result<Handle, String> {
    let (commands, receiver) = unbounded_channel();
    let (started, starting) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("kapelle-service".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let service = Service::open(config, sink);
            match (runtime, service) {
                (Ok(runtime), Ok(service)) => {
                    let _ = started.send(Ok(service.internal.clone()));
                    runtime.block_on(service.run(receiver));
                }
                (Err(err), _) => {
                    let _ = started.send(Err(format!("couldn't start the service: {err}")));
                }
                (_, Err(err)) => {
                    let _ = started.send(Err(err));
                }
            }
        })
        .map_err(|err| format!("couldn't start the service's thread: {err}"))?;
    match starting.recv() {
        Ok(Ok(internal)) => Ok(Handle { commands, internal, thread: Some(thread) }),
        Ok(Err(err)) => {
            let _ = thread.join();
            Err(err)
        }
        Err(_) => Err("the service ended as it started".into()),
    }
}

/// What reaches the service's loop besides commands.
pub(crate) enum Internal {
    /// From remote access's tasks.
    Access(crate::access::host::ToService),
    /// A pairing with another Kapelle ended: the host to keep, or why not.
    PairedWithHost(Result<crate::config::RemoteHost, String>),
    /// From a thread's agent. `epoch` tells its processes apart.
    Agent { thread: Id, epoch: u64, event: AgentEvent },
    /// The title model answered, or couldn't.
    Titled { thread: Id, replace: bool, result: Result<String, AgentError> },
    /// An adapter said what it offers, or why it can't.
    Described { provider: &'static str, result: Result<(String, Vec<ModelInfo>), AgentError> },
    /// The commands the agent takes in a project's folder, or why not.
    Commands { project: Id, result: Result<Vec<SlashCommand>, AgentError> },
    /// T3 Code's chats, or why they can't be read.
    T3Listed { result: Result<Vec<t3::ChatInfo>, String> },
    /// T3 Code's chat `id`, read and made into items for the thread chosen
    /// for it, or why it couldn't be.
    T3Read { id: String, result: Result<Box<import::Read>, String> },
    /// From the link with the key `link`, whatever its machine is named now.
    Link { link: u64, event: LinkEvent },
    /// A machine answered a call; `None`: the call was given up.
    Answered { call: CallId, outcome: Option<Outcome> },
    /// A bridge's connection showed `token`: the tools its session is offered; `None`: no session
    /// has the token.
    McpHello { token: String, reply: oneshot::Sender<Option<mcp::Offer>> },
    /// Where the `kapelle` tool calls of the session with `token` go, or why they can't.
    McpRoute { token: String, reply: oneshot::Sender<Result<mcp::Route, String>> },
    /// `Handle::mcp_token`.
    McpToken { thread: Id, reply: oneshot::Sender<String> },
    /// The name of the machine the session with `token` works on, if it is away.
    McpAway { token: String, reply: oneshot::Sender<Option<String>> },
    /// Whether the call of `name`, with `input`, by the session with `token` may go to its machine:
    /// at once, or once the user has answered; or why not.
    McpMayRun { token: String, name: String, input: Value, reply: oneshot::Sender<Result<(), String>> },
    /// A call held for the user, or a call of a task tool, went away: the held calls no one waits
    /// for any more are cancelled, and the secrets no one waits for any more aren't asked for.
    McpLetGo,
    /// The hook of the session with `token` asks, after a tool call of its agent's, for the notes
    /// waiting for it: their text, to go into the turn, or `None`.
    McpNotes { token: String, reply: oneshot::Sender<Option<String>> },
    /// A call of the task tool `name` by the session with `token`: the text it answers, or an
    /// error's.
    TaskTool { token: String, name: String, input: Value, reply: oneshot::Sender<Result<String, String>> },
    /// A `kapelle` tool call of `thread`'s was sent to its machine.
    ToolCallStarted { thread: Id, call: CallId, name: String },
    /// It ended: `outcome` is the machine's answer (`None`: the call was given up), and `delivered`
    /// whether it reached Claude Code (not if the request or its connection went away first).
    ToolCallEnded { thread: Id, call: CallId, outcome: Option<Outcome>, delivered: bool },
    /// The shared usage reading, as just read; `None`: Claude Code isn't signed in here.
    Usage(Option<crate::usage::UsageFile>),
    /// A Show me with the key `key` ended, well or not.
    ShowMeEnded { key: u64, ok: bool },
    /// An agent's own limits, as it last said them: Codex's.
    /// Limits reported by an agent (`codex` or `antigravity`).
    AgentLimits { provider: &'static str, limits: Vec<crate::usage::Limit> },
}

pub(crate) struct Service {
    store: Store,
    config: Config,
    paths: Paths,
    adapters: Vec<Arc<dyn Adapter>>,
    clock: Arc<dyn Clock>,
    timings: Timings,
    /// Where events go: the window and the remote clients.
    sink: access::Hub,
    projects: Vec<Project>,
    threads: HashMap<Id, Thread>,
    providers: Vec<ProviderInfo>,
    /// What each thread with something going on is doing.
    live: HashMap<Id, Live>,
    /// The commands the agent takes in each project, once asked for.
    commands: HashMap<Id, Vec<SlashCommand>>,
    /// Projects whose commands are being listed.
    listing: std::collections::HashSet<Id>,
    internal: UnboundedSender<Internal>,
    internal_events: Option<UnboundedReceiver<Internal>>,
    /// When text gathered for the window is handed over.
    flush_at: Option<Instant>,
    /// When streaming items are next written to the database.
    persist_at: Option<Instant>,
    /// Something the sidebar shows has changed.
    sidebar_dirty: bool,
    /// What the clock said when the sidebar was last sent.
    sidebar_sent_at: Cell<Ts>,
    /// What the last sidebar showed of each top-level thread, for noticing what changed.
    last_seen: RefCell<HashMap<Id, notify::Seen>>,
    next_epoch: u64,
    t3_home: PathBuf,
    /// The import from T3 Code under way.
    importing: Option<import::Importing>,
    dialer: Dialer,
    /// The links to other machines, and what is known of them.
    machines: machines::Machines,
    /// The token each session's bridge shows, and the session's thread.
    mcp_tokens: HashMap<String, Id>,
    /// Jobs and tool calls of threads on other machines.
    remote_jobs: remote_jobs::RemoteJobs,
    bridge_program: PathBuf,
    /// What runs waypipe, for Show me; whether it is installed is asked each time (`waypipe_here`).
    waypipe: String,
    /// The Show me processes running.
    shown: show_me::Shown,
    /// How the plan's usage is fetched, until the task that does it starts.
    usage_fetcher: Option<crate::usage::Fetcher>,
    /// What the shared usage reading last held, and Codex's limits.
    usage: usage::Usage,
    /// The `task_wait` calls not answered yet.
    waits: Vec<tasks::Wait>,
    /// Where the secrets the user gives agents are written; `None`: nowhere.
    secrets_dir: Option<PathBuf>,
    /// The files of the secrets each thread was given, until it settles or is deleted.
    secret_files: HashMap<Id, Vec<PathBuf>>,
    /// The threads of projects on other machines given secrets, each with its machine's id: the
    /// files there go when the thread settles or is deleted.
    secrets_on_machines: HashMap<Id, Id>,
    /// The socket the service listens on for the bridges, once it does: without, no session is
    /// given one.
    tools_socket: Option<mcp::SocketFile>,
    /// The tasks that need the user whose parents have been told so, until they no longer do.
    needs_told: HashSet<Id>,
    /// The note of each task's end waiting in its parent's queue, by task: it goes if the parent
    /// learns of the end by itself first. Not kept over a restart.
    task_notes: HashMap<Id, Id>,
    /// The `kapelle` tool calls held until the user answers, by their approval's request.
    held: HashMap<String, remote_sessions::Held>,
    /// The rows of its running or waiting tasks each parent's strip was last sent with.
    task_strips: HashMap<Id, Vec<BackgroundTask>>,
    /// A task used a tool: its parent's strip may show another.
    tasks_dirty: bool,
    /// Remote access: the clients beside the window, and pairing.
    access: access::Access,
}

impl Service {
    fn open(config: ServiceConfig, sink: EventSink) -> Result<Service, String> {
        let store = Store::open(&config.paths.database()).map_err(|err| err.to_string())?;
        let load = |what: &str, err: crate::store::StoreError| format!("couldn't read the {what}: {err}");
        let mut projects = store.projects().map_err(|err| load("projects", err))?;
        // Projects from before tiles had colours get theirs, oldest first.
        projects.sort_by_key(|project| (project.created_at, project.id));
        for at in 0..projects.len() {
            if projects[at].color.is_none_or(|color| color >= PROJECT_COLORS) {
                projects[at].color = Some(next_project_color(&projects));
                store.put_project(&projects[at]).map_err(|err| load("projects", err))?;
            }
        }
        let threads = store.threads().map_err(|err| load("threads", err))?;
        let cached = store.providers().map_err(|err| load("providers", err))?;
        // Whatever was waiting when Kapelle last ended waits for the user now.
        store.hold_all_queued().map_err(|err| load("queue", err))?;
        // Every adapter is listed from the start, with what was last known of it.
        let providers = config
            .adapters
            .iter()
            .map(|adapter| {
                cached.iter().find(|known| known.id == adapter.provider()).cloned().unwrap_or_else(|| ProviderInfo {
                    id: adapter.provider().into(),
                    name: adapter.name().into(),
                    account: String::new(),
                    available: true,
                    problem: String::new(),
                    models: Vec::new(),
                    permission_modes: adapter.permission_modes(),
                })
            })
            .collect();
        let (internal, internal_events) = unbounded_channel();
        let started_at = config.clock.now();
        let usage_cache = config.paths.data_dir.join("usage-cache.json");
        Ok(Service {
            store,
            config: Config::load(&config.paths.config_file),
            paths: config.paths,
            adapters: config.adapters,
            clock: config.clock,
            timings: config.timings,
            sink: access::Hub::new(sink),
            projects,
            threads: threads.into_iter().map(|thread| (thread.id, thread)).collect(),
            providers,
            live: HashMap::new(),
            commands: HashMap::new(),
            listing: Default::default(),
            internal,
            internal_events: Some(internal_events),
            flush_at: None,
            persist_at: None,
            sidebar_dirty: false,
            sidebar_sent_at: Cell::new(Ts::MIN),
            last_seen: RefCell::new(HashMap::new()),
            next_epoch: 1,
            t3_home: config.t3_home,
            importing: None,
            dialer: config.dialer,
            machines: machines::Machines::new(started_at),
            mcp_tokens: HashMap::new(),
            remote_jobs: Default::default(),
            bridge_program: config.bridge_program,
            waypipe: config.waypipe,
            shown: Default::default(),
            usage: usage::Usage::new(config.usage.as_ref().map(|fetcher| fetcher.shared.clone()), usage_cache),
            usage_fetcher: config.usage,
            waits: Vec::new(),
            secrets_dir: config.secrets,
            secret_files: HashMap::new(),
            secrets_on_machines: HashMap::new(),
            needs_told: HashSet::new(),
            task_notes: HashMap::new(),
            held: HashMap::new(),
            tools_socket: None,
            task_strips: HashMap::new(),
            tasks_dirty: false,
            access: Default::default(),
        })
    }

    async fn run(mut self, mut commands: UnboundedReceiver<Command>) {
        let mut internal = self.internal_events.take().expect("run is called once");
        self.restore_pc_jobs();
        self.restore_tasks();
        self.emit(Event::Providers { providers: self.providers.clone() });
        self.emit_settings();
        self.emit_machines();
        self.emit_sidebar();
        self.start_access();
        self.describe_providers();
        self.listen_for_tools();
        self.watch_usage();
        loop {
            // After each thing handled, as before the first.
            self.follow_links();
            let deadline = self.next_deadline();
            tokio::select! {
                command = commands.recv() => match command {
                    None | Some(Command::Shutdown) => break,
                    Some(command) => self.command_from(access::WINDOW_CLIENT, command),
                },
                Some(event) = internal.recv() => self.internal(event),
                _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => self.on_deadline(),
            }
            // Every change of a thread has the sidebar sent: a task may have ended with it.
            if self.sidebar_dirty {
                self.settle_tasks();
            }
            // A task's state can only have changed with a thread; its last tool, with `tasks_dirty`.
            let tools_used = std::mem::take(&mut self.tasks_dirty);
            if self.sidebar_dirty || tools_used {
                self.follow_task_strips();
            }
            if std::mem::take(&mut self.sidebar_dirty) {
                // A thread that settles by itself has the sidebar sent: then its secrets go.
                self.forget_settled_secret_files();
                self.emit_sidebar();
            }
        }
        self.shutdown(&mut internal).await;
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::AddProject { path, profile, machine: Some(machine) } => self.add_project_on(path, profile, machine),
            Command::AddProject { path, profile, machine: None } => self.add_project(path, profile),
            Command::RenameProject { project, .. } | Command::SetProjectColor { project, .. } | Command::RemoveProject { project }
                if self.projects.iter().any(|known| known.id == project && known.scratch) =>
            {
                self.emit(Event::Problem { message: "Scratch can't be renamed, recoloured or removed.".into() })
            }
            Command::RenameProject { project, title } => self.rename_project(project, title),
            Command::SetProjectColor { project, color } => self.set_project_color(project, color),
            Command::RemoveProject { project } => self.remove_project(project),
            Command::MoveProject { project, profile } => self.move_project(project, profile),
            Command::MoveThread { thread, profile } => self.move_thread(thread, profile),
            Command::AddProfile { name } => self.add_profile(name),
            Command::RenameProfile { profile, name } => self.rename_profile(profile, name),
            Command::RemoveProfile { profile } => self.remove_profile(profile),
            Command::SetProfileActivity { profile, activity } => self.set_profile_activity(profile, activity),
            // `command_from` handles them, knowing who sent them.
            Command::OpenThread { .. } | Command::CloseThread => {}
            Command::Send { thread, project, text, images, files, model, permission_mode, profile } => {
                self.send(thread, project, text, images, files, model, permission_mode, profile)
            }
            Command::Stop { thread } => self.stop(thread),
            Command::AnswerQuestion { thread, item, answers } => self.answer_question(thread, item, answers),
            Command::AnswerApproval { thread, item, allow } => self.answer_approval(thread, item, allow),
            Command::GiveSecret { thread, ask, value } => self.give_secret(thread, ask, value),
            Command::RefuseSecret { thread, ask } => self.refuse_secret(thread, ask),
            Command::SetThreadOptions { thread, model, permission_mode } => {
                self.set_thread_options(thread, model, permission_mode);
            }
            Command::RenameThread { thread, title } => self.rename_thread(thread, title),
            Command::RegenerateTitle { thread } => self.regenerate_title(thread),
            Command::SetTitleModel { model } => self.set_title_model(model),
            Command::Settle { thread } => self.settle(thread),
            Command::Unsettle { thread } => self.unsettle(thread),
            Command::SendQueuedNow { thread, queued } => self.send_queued_now(thread, queued),
            Command::RemoveQueued { thread, queued } => self.remove_queued(thread, queued),
            Command::DeleteThread { thread } => self.delete_thread(thread),
            Command::RefreshProviders => self.describe_providers(),
            Command::ReadFile { request, project, thread, target } => self.read_file(request, project, thread, &target),
            Command::ReadImage { project, thread, target } => self.read_image(project, thread, target),
            Command::ListCommands { project } => self.list_commands(project),
            Command::SetTextSize { size } => self.set_text_size(size),
            Command::SetUsageShown { provider, shown } => self.set_usage_shown(&provider, shown),
            Command::ListT3Chats => self.list_t3_chats(),
            Command::ImportT3Chats { chats, profile } => self.import_t3_chats(chats, profile),
            Command::ReconnectMachine { name } => self.reconnect_machine(name),
            Command::AddMachine { name, ssh, data } => self.add_machine(name, ssh, data),
            Command::EditMachine { name, new_name, ssh, data } => self.edit_machine(&name, new_name, ssh, data),
            Command::RemoveMachine { name } => self.remove_machine(&name),
            Command::AcceptMachine { name } => self.accept_machine(&name),
            Command::TestMachine { name } => self.test_machine(name),
            Command::ListFolders { request, machine, path } => self.list_folders(request, machine, path),
            Command::StopJob { thread, job } => self.stop_job(thread, job),
            Command::ShowJob { thread, job } => self.show_job(thread, job),
            Command::WatchJob { thread, job, watch } => self.watch_job(thread, job, watch),
            Command::SetRemoteAccess { enabled, listen, relay } => self.set_remote_access(enabled, listen, relay),
            Command::SetRelayPassword { password } => self.set_relay_password(password.map(|password| password.expose().to_string())),
            Command::PairDevice => self.pair_device(),
            Command::CancelPairing => self.cancel_pairing(),
            Command::RemoveDevice { key } => self.remove_device(&key),
            Command::PairWithHost { link } => self.pair_with_host(link),
            Command::RemoveRemoteHost { name } => self.remove_remote_host(&name),
            // The loop itself handles it.
            Command::Shutdown => {}
        }
    }

    /// A command from the window or a remote client: which thread each has open is theirs.
    fn command_from(&mut self, client: crate::access::host::ClientId, command: Command) {
        match command {
            Command::OpenThread { thread } => self.open_thread(client, thread),
            Command::CloseThread => self.close_thread_for(client),
            // A client can't quit the host.
            Command::Shutdown => {}
            command => self.command(command),
        }
    }

    fn internal(&mut self, event: Internal) {
        match event {
            Internal::Agent { thread, epoch, event } => self.agent_event(thread, epoch, event),
            Internal::Described { provider, result } => self.described(provider, result),
            Internal::Commands { project, result } => {
                self.listing.remove(&project);
                match result {
                    Ok(commands) => self.commands_listed(project, commands),
                    Err(err) => log::warn!("couldn't list the commands: {err}"),
                }
            }
            Internal::Titled { thread, replace, result } => match result {
                Ok(raw) => self.titled(thread, replace, raw),
                Err(err) => log::warn!("no title was written: {err}"),
            },
            Internal::T3Listed { result } => self.t3_listed(result),
            Internal::T3Read { id, result } => self.t3_read(id, result),
            Internal::Link { link, event } => self.link_event(link, event),
            Internal::Answered { call, outcome } => self.answered(call, outcome),
            Internal::ShowMeEnded { key, ok } => self.show_me_ended(key, ok),
            Internal::McpHello { token, reply } => {
                let _ = reply.send(self.mcp_tokens.get(&token).map(|thread| self.offer(*thread)));
            }
            Internal::McpRoute { token, reply } => {
                let _ = reply.send(self.tools_route(&token));
            }
            Internal::McpToken { thread, reply } => {
                let _ = reply.send(self.mcp_token_for(thread));
            }
            Internal::McpAway { token, reply } => {
                let _ = reply.send(self.machine_away(&token));
            }
            Internal::McpMayRun { token, name, input, reply } => self.may_run(&token, &name, input, reply),
            Internal::McpLetGo => {
                self.let_go_of_held();
                self.let_go_of_secrets();
            }
            // A hook that went away (its time was up) leaves the notes in the queue.
            Internal::McpNotes { token, reply } if !reply.is_closed() => {
                if let Err(Some(_)) = reply.send(self.take_notes(&token)) {
                    log::warn!("mcp: a hook went as its notes were taken; the agent wasn't told them");
                }
            }
            Internal::McpNotes { .. } => {}
            Internal::TaskTool { token, name, input, reply } => self.task_tool(&token, &name, input, reply),
            Internal::ToolCallStarted { thread, call, name } => self.tool_call_started(thread, call, name),
            Internal::ToolCallEnded { thread, call, outcome, delivered } => self.tool_call_ended(thread, call, outcome, delivered),
            Internal::Usage(file) => self.usage_read(file),
            Internal::AgentLimits { provider, limits } => self.agent_limits(provider, limits),
            Internal::Access(message) => self.access_message(message),
            Internal::PairedWithHost(result) => self.paired_with_host(result),
        }
    }

    /// The earliest moment something is due.
    fn next_deadline(&self) -> Option<Instant> {
        [
            self.flush_at,
            self.persist_at,
            self.idle_deadline(),
            self.expectation_deadline(),
            self.settle_deadline(),
            self.context_deadline(),
            self.note_deadline(),
            self.ask_deadline(),
            self.link_deadline(),
            self.wait_deadline(),
            self.secret_deadline(),
        ]
            .into_iter()
            .flatten()
            .min()
    }

    fn on_deadline(&mut self) {
        let now = Instant::now();
        if self.flush_at.is_some_and(|at| at <= now) {
            self.flush();
        }
        if self.persist_at.is_some_and(|at| at <= now) {
            self.persist();
        }
        self.drop_expectations(now);
        self.start_without_context(now);
        self.gather_notes(now);
        self.give_up_asks(now);
        self.withdraw_late_secrets(now);
        self.close_idle(now);
        self.close_unused_links(now);
        // Waits that time out, and what a wait dropped unanswered leaves untold.
        self.settle_tasks();
        self.show_newly_settled();
    }

    /// Ends every agent and waits for them to be gone.
    async fn shutdown(&mut self, internal: &mut UnboundedReceiver<Internal>) {
        self.stop_for_quitting();
        let drops = self.secrets_for_quitting();
        self.persist();
        let mut ending: Vec<u64> = self.live.values().filter_map(|live| live.session.as_ref()).map(|session| session.epoch).collect();
        // Dropping a session's handle closes it.
        self.live.clear();
        if let Some(ours) = self.tools_socket
            && let Err(err) = mcp::remove_if_ours(&self.paths.mcp_socket(), ours)
        {
            log::warn!("couldn't remove {}: {err}", self.paths.mcp_socket().display());
        }
        // While the agents end.
        secrets::wait_for_drops(drops).await;
        while !ending.is_empty() {
            match tokio::time::timeout(Duration::from_secs(30), internal.recv()).await {
                Ok(Some(Internal::Agent { epoch, event: AgentEvent::Exited { .. }, .. })) => ending.retain(|e| *e != epoch),
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
    }

    // ---- Projects

    fn add_project(&mut self, path: PathBuf, profile: Option<Id>) {
        if !path.is_dir() {
            return self.emit(Event::Problem { message: format!("{} isn't a folder.", path.display()) });
        }
        self.keep_project(self.store.machine(), path, profile);
    }

    /// The project in the folder `path` on `machine`, made if it is new.
    fn keep_project(&mut self, machine: Id, path: PathBuf, profile: Option<Id>) {
        let now = self.clock.now();
        let project = match self.projects.iter_mut().find(|project| project.machine == machine && project.path == path) {
            // Added again where it isn't listed: it is wanted there.
            Some(known) => {
                known.last_used_at = now;
                if profile.is_some() {
                    known.profile = profile;
                }
                known.clone()
            }
            None => {
                let title = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
                let color = Some(next_project_color(&self.projects));
                let project = Project {
                    id: Id::new(),
                    machine,
                    title,
                    path,
                    created_at: now,
                    last_used_at: now,
                    color,
                    scratch: false,
                    profile,
                };
                self.projects.push(project.clone());
                project
            }
        };
        let stored = self.store.put_project(&project);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    fn rename_project(&mut self, id: Id, title: String) {
        let title = title.trim();
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else { return };
        if title.is_empty() {
            return;
        }
        project.title = title.to_string();
        let stored = self.store.put_project(project);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    fn set_project_color(&mut self, id: Id, color: u8) {
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else { return };
        if color >= PROJECT_COLORS || project.color == Some(color) {
            return;
        }
        project.color = Some(color);
        let stored = self.store.put_project(project);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    fn move_project(&mut self, id: Id, profile: Id) {
        if !self.config.profiles.iter().any(|known| known.id == profile) {
            return;
        }
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id && !project.scratch) else { return };
        if project.profile == Some(profile) {
            return;
        }
        project.profile = Some(profile);
        let stored = self.store.put_project(project);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    /// Only a scratch chat has a profile of its own.
    fn move_thread(&mut self, id: Id, profile: Id) {
        if !self.config.profiles.iter().any(|known| known.id == profile) {
            return;
        }
        let Some(thread) = self.threads.get_mut(&id) else { return };
        if thread.profile == Some(profile) || !self.projects.iter().any(|project| project.id == thread.project && project.scratch) {
            return;
        }
        thread.profile = Some(profile);
        let stored = self.store.put_thread(thread);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    fn remove_project(&mut self, id: Id) {
        let gone: Vec<Id> = self.threads.values().filter(|thread| thread.project == id).map(|thread| thread.id).collect();
        for thread in &gone {
            self.forget_thread(*thread);
        }
        if self.projects.iter().any(|project| project.id == id && project.is_remote(self.store.machine())) {
            self.remove_stand_in(id);
        }
        self.projects.retain(|project| project.id != id);
        self.commands.remove(&id);
        let deleted = self.store.delete_project(id);
        self.check(deleted);
        self.sidebar_dirty = true;
    }

    /// Drops what is held in memory for a thread; its agent is closed.
    fn forget_thread(&mut self, thread: Id) {
        self.cancel_held(thread, "The thread was deleted.");
        self.withdraw_secrets(thread, "The thread was deleted.");
        self.forget_secret_files(thread);
        if let Some(starting) = self.live.remove(&thread).and_then(|live| live.starting) {
            starting.give_up();
        }
        self.forget_jobs_of(thread);
        self.drop_mcp_token(thread);
        self.threads.remove(&thread);
        self.sink.forget(thread);
    }

    /// Reads a file for the reader: the one `target` means in a project.
    /// Anew each time, as an agent may be changing it.
    /// Where a thread works: its own folder if it has one, else its
    /// project's. The scratch project's folder is known before it is made.
    pub(super) fn folder(&self, project: Id, thread: Option<Id>) -> Option<PathBuf> {
        if let Some(folder) = thread.and_then(|thread| self.threads.get(&thread)).and_then(|thread| thread.folder.clone()) {
            return Some(folder);
        }
        match self.projects.iter().find(|known| known.id == project) {
            Some(known) => Some(known.path.clone()),
            None if project == self.store.scratch() => Some(self.paths.scratch_dir()),
            None => None,
        }
    }

    fn read_file(&mut self, request: Id, project: Id, thread: Option<Id>, target: &str) {
        let Some(folder) = self.folder(project, thread) else {
            return self.emit(Event::FileOpened {
                request,
                path: target.into(),
                display: target.into(),
                line: None,
                markdown: false,
                body: FileBody::Missing,
            });
        };
        if self.on_unknown_machine(project) {
            let found = files::resolve_target(&folder, Path::new("~"), target);
            return self.file_opened(request, &folder, found.path, found.line, FileBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() });
        }
        if let Some(machine) = self.remote_machine_of(project) {
            return self.read_remote_file(request, machine, folder, target);
        }
        let home = dirs::home_dir().unwrap_or_default();
        let found = files::resolve_target(&folder, &home, target);
        self.emit(Event::FileOpened {
            request,
            display: files::display_path(&folder, &found.path),
            line: found.line,
            markdown: files::is_markdown(&found.path),
            body: files::read(&found.path),
            path: found.path,
        });
    }

    /// Reads an image an agent showed: `target` as its Markdown wrote it.
    fn read_image(&mut self, project: Id, thread: Option<Id>, target: String) {
        let body = match (self.remote_machine_of(project), self.folder(project, thread)) {
            (Some(_), _) if self.on_unknown_machine(project) => ImageBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() },
            (Some(machine), Some(folder)) => return self.read_remote_image(project, thread, target, machine, folder),
            (None, Some(folder)) => {
                let home = dirs::home_dir().unwrap_or_default();
                files::read_image(&files::resolve_image(&folder, &home, &target))
            }
            (_, None) => ImageBody::Missing,
        };
        self.emit(Event::ImageRead { project, thread, target, body });
    }

    /// The commands the agent takes in a project: known ones at once, else
    /// asked for in the background.
    fn list_commands(&mut self, project: Id) {
        if let Some(commands) = self.commands.get(&project) {
            return self.emit(Event::Commands { project, commands: commands.clone() });
        }
        // A project on another machine has those its sessions take, in its
        // stand-in folder here: its own `.claude` there isn't loaded.
        let (folder, made) = match self.remote_machine_of(project) {
            Some(_) => (self.paths.stand_in(project), true),
            None => match self.folder(project, None) {
                Some(folder) => {
                    let scratch = folder == self.paths.scratch_dir();
                    (folder, scratch)
                }
                None => return,
            },
        };
        if made && let Err(err) = std::fs::create_dir_all(&folder) {
            return self.emit(Event::Problem { message: format!("Kapelle couldn't make {}: {err}", folder.display()) });
        }
        let Some(adapter) = self.adapter(&self.config.default_model.provider).or_else(|| self.adapters.first().cloned()) else {
            return;
        };
        if !self.listing.insert(project) {
            return;
        }
        let (listing, internal) = (adapter.commands(folder), self.internal.clone());
        tokio::spawn(async move {
            let _ = internal.send(Internal::Commands { project, result: listing.await });
        });
    }

    pub(crate) fn commands_listed(&mut self, project: Id, commands: Vec<SlashCommand>) {
        if self.commands.get(&project) == Some(&commands) {
            return;
        }
        self.commands.insert(project, commands.clone());
        self.emit(Event::Commands { project, commands });
    }

    fn set_text_size(&mut self, size: Option<u32>) {
        self.config.text_size = size.map(|size| size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE));
        self.save_config();
    }

    fn set_usage_shown(&mut self, provider: &str, shown: bool) {
        match provider {
            "claude" => self.config.show_claude_usage = shown,
            "codex" => self.config.show_codex_usage = shown,
            "antigravity" => self.config.show_antigravity_usage = shown,
            _ => return,
        }
        self.save_config();
    }

    /// Writes the config and tells the window.
    fn save_config(&mut self) {
        if let Err(err) = self.config.save(&self.paths.config_file) {
            self.emit(Event::Problem { message: format!("Kapelle couldn't save its settings: {err}") });
        }
        self.emit_settings();
    }

    // ---- The `kapelle` tools: the task tools, and the tools of projects on other machines

    /// Listens for the bridges the agents start for the `kapelle` tools (`mcp`). Without them no
    /// session is given the server, which an agent might fail to start without (Codex is told it is
    /// required): sessions of projects on other machines have no tools at all, and no thread can
    /// hand a task to another agent; the rest works.
    fn listen_for_tools(&mut self) {
        let socket = self.paths.mcp_socket();
        match mcp::listen(&socket) {
            Ok((listener, file)) => {
                self.tools_socket = Some(file);
                tokio::spawn(mcp::serve(listener, self.internal.clone()));
            }
            Err(err) => {
                log::error!("couldn't listen on {}: {err}", socket.display());
                self.emit(Event::Problem { message: format!("Kapelle couldn't listen on {}, so projects on other machines have no tools and no thread can hand off a task: {err}", socket.display()) });
            }
        }
    }

    /// The token the bridge of `thread`'s session shows, made the first time; it is dropped when
    /// the session ends.
    pub(crate) fn mcp_token_for(&mut self, thread: Id) -> String {
        if let Some((token, _)) = self.mcp_tokens.iter().find(|(_, known)| **known == thread) {
            return token.clone();
        }
        let token = mcp::new_token();
        self.mcp_tokens.insert(token.clone(), thread);
        token
    }

    /// `thread`'s session ended: its bridge's token is no longer good.
    pub(super) fn drop_mcp_token(&mut self, thread: Id) {
        self.mcp_tokens.retain(|_, known| *known != thread);
    }

    /// Where the tool calls of the session with `token` go: its thread's machine, in its
    /// project's folder there.
    fn tools_route(&mut self, token: &str) -> Result<mcp::Route, String> {
        let thread = *self.mcp_tokens.get(token).ok_or("This session has ended in Kapelle.")?;
        let project = self.threads.get(&thread).map(|known| known.project).ok_or("This thread is gone.")?;
        let project = self.projects.iter().find(|known| known.id == project).ok_or("This thread's project is gone.")?;
        if !project.is_remote(self.store.machine()) {
            return Err("This thread's project is on this computer, where its agent's own tools work; of the kapelle tools, only the task tools are for it.".into());
        }
        let (machine, dir) = (project.machine, project.path.to_string_lossy().into_owned());
        // It would wait for good.
        if let Some(reason) = self.machine_refused(&self.machine_name(machine)) {
            return Err(reason.to_owned());
        }
        Ok(mcp::Route { thread, link: self.link(machine)?, dir })
    }

    // ---- Profiles

    fn add_profile(&mut self, name: String) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.config.profiles.push(Profile { id: Id::new(), name: name.to_string(), activity: None });
        self.save_config();
        self.sidebar_dirty = true;
    }

    fn rename_profile(&mut self, id: Id, name: String) {
        let name = name.trim();
        let Some(profile) = self.config.profiles.iter_mut().find(|profile| profile.id == id) else { return };
        if name.is_empty() || profile.name == name {
            return;
        }
        profile.name = name.to_string();
        self.save_config();
    }

    /// What was in it is in the first profile after, by itself: a project
    /// naming no profile there is.
    fn remove_profile(&mut self, id: Id) {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|profile| profile.id != id);
        if self.config.profiles.len() == before {
            return;
        }
        self.save_config();
        self.sidebar_dirty = true;
    }

    fn set_profile_activity(&mut self, id: Id, activity: Option<String>) {
        if !self.config.profiles.iter().any(|profile| profile.id == id) {
            return;
        }
        let activity = activity.filter(|activity| !activity.is_empty());
        for profile in &mut self.config.profiles {
            if profile.id == id {
                profile.activity = activity.clone();
            } else if activity.is_some() && profile.activity == activity {
                profile.activity = None;
            }
        }
        self.save_config();
    }

    // ---- Providers

    /// Asks every adapter, in the background, what it offers.
    fn describe_providers(&self) {
        for adapter in &self.adapters {
            let (provider, describing, internal) = (adapter.provider(), adapter.describe(), self.internal.clone());
            tokio::spawn(async move {
                let _ = internal.send(Internal::Described { provider, result: describing.await });
            });
        }
    }

    fn described(&mut self, provider: &'static str, result: Result<(String, Vec<ModelInfo>), AgentError>) {
        let Some(info) = self.providers.iter_mut().find(|info| info.id == provider) else { return };
        match result {
            Ok((account, models)) => {
                info.account = account;
                info.models = models;
                info.available = true;
                info.problem.clear();
            }
            // What was last known of its models stays.
            Err(err) => {
                info.available = false;
                info.problem = err.0;
            }
        }
        let stored = self.store.set_providers(&self.providers);
        self.check(stored);
        self.emit(Event::Providers { providers: self.providers.clone() });
    }

    pub(crate) fn adapter(&self, provider: &str) -> Option<Arc<dyn Adapter>> {
        self.adapters.iter().find(|adapter| adapter.provider() == provider).cloned()
    }

    // ---- What the window is told

    fn emit(&self, event: Event) {
        self.sink.emit(event);
    }

    fn emit_settings(&self) {
        self.emit(Event::Settings {
            settings: SettingsView {
                title_model: self.config.title_model.clone(),
                default_model: self.config.default_model.clone(),
                default_permission_mode: self.config.default_permission_mode,
                text_size: self.config.text_size,
                show_claude_usage: self.config.show_claude_usage,
                show_codex_usage: self.config.show_codex_usage,
                show_antigravity_usage: self.config.show_antigravity_usage,
                profiles: self.config.profiles.clone(),
            },
        });
    }

    fn emit_sidebar(&self) {
        let now = self.clock.now();
        let tasks = self.parents_by_tasks();
        let mut threads: Vec<ThreadView> = self
            .threads
            .values()
            .map(|thread| {
                let live = self.live.get(&thread.id);
                // A parent works while its tasks do, and needs the user while one does.
                let (tasks_working, tasks_need_user) = tasks.get(&thread.id).copied().unwrap_or_default();
                ThreadView {
                    state: thread_state(thread, live.is_some_and(Live::working) || tasks_working, now, self.config.auto_settle_days),
                    needs_user: live.is_some_and(Live::needs_user) || tasks_need_user,
                    failed: live.is_some_and(|live| live.failed),
                    turn_running: live.is_some_and(|live| live.turn_running),
                    jobs_running: live.map_or(0, |live| live.pc_jobs),
                    thread: thread.clone(),
                }
            })
            .collect();
        threads.sort_by_key(|view| (view.thread.created_at, view.thread.id));
        self.sidebar_sent_at.set(now);
        let notices = self.notices(&threads);
        self.emit(Event::Sidebar { projects: self.projects.clone(), threads, scratch: Some(self.store.scratch()), here: Some(self.store.machine()) });
        for notice in notices {
            self.emit(notice);
        }
    }

    /// The notifications `threads`, as the sidebar is about to show them, give since the last
    /// sidebar. The first sidebar only becomes what later ones are compared with.
    fn notices(&self, threads: &[ThreadView]) -> Vec<Event> {
        let mut seen = self.last_seen.borrow_mut();
        seen.retain(|id, _| self.threads.get(id).is_some_and(|thread| thread.task.is_none()));
        let mut notices = Vec::new();
        for view in threads.iter().filter(|view| view.thread.task.is_none()) {
            let id = view.thread.id;
            let now = notify::Seen { working: self.in_turn(id), needs_user: view.needs_user, failed: view.failed };
            let kind = notify::transition(seen.get(&id), &now);
            seen.insert(id, now);
            let Some(kind) = kind else { continue };
            let project = self.projects.iter().find(|project| project.id == view.thread.project);
            let body = if kind == NotifyKind::Waiting {
                let pending = self.live.get(&id).and_then(Live::pending_request).map(|item| &item.body);
                let task = self.threads.values().find_map(|known| {
                    let link = known.task.as_ref().filter(|link| link.parent == id)?;
                    (self.task_state(known.id) == tasks::TaskState::NeedsUser).then(|| (link.title.as_str(), self.secret_asked(known.id)))
                });
                notify::waiting_body(self.secret_asked(id), pending, task)
            } else {
                let reply = self.store.last_reply(id).ok().flatten();
                let error = if kind == NotifyKind::Failed { self.store.last_error(id).ok().flatten() } else { None };
                notify::finished_body(kind, reply.as_deref(), error.as_deref())
            };
            notices.push(Event::Notify { thread: id, kind, title: notify::title(&view.thread, project), body });
        }
        notices
    }

    /// Whether `thread`'s agent is in a turn the user waits for the end of (`Live::in_turn`), or
    /// one of its tasks is: what they find comes back to it in a turn of its own.
    fn in_turn(&self, thread: Id) -> bool {
        self.live.get(&thread).is_some_and(Live::in_turn)
            || self.threads.values().any(|known| {
                known.task.as_ref().is_some_and(|link| link.parent == thread) && self.live.get(&known.id).is_some_and(Live::in_turn)
            })
    }

    /// A database call's result; a failure is told and logged, and `None`.
    fn check<T>(&self, result: StoreResult<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                log::error!("{err}");
                self.emit(Event::Problem { message: format!("Kapelle couldn't save: {err}") });
                None
            }
        }
    }
}
