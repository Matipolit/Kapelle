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
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep_until};

use crate::agent::{Adapter, AgentError, AgentEvent};
use crate::clock::Clock;
use crate::config::{Config, Paths};
use crate::model::{
    BackgroundTask, Id, ModelInfo, PROJECT_COLORS, Project, ProviderInfo, SlashCommand, Thread, Ts, next_project_color, thread_state,
};
use crate::files;
use crate::mcp;
use crate::profiles::Profile;
use crate::protocol::{Command, Event, FileBody, ImageBody, NotifyKind, SettingsView, ThreadView};
use crate::machine::link::LinkEvent;
use crate::machine::wire::{CallId, Outcome};
use crate::store::Store;
use crate::t3;
use crate::protocol::UNKNOWN_MACHINE_PROBLEM;

mod access;
mod copies;
mod dispatch;
mod handover;
mod import;
mod jobs_here;
mod lifetime;
mod listing;
mod machine_attached;
mod machine_files;
mod machine_jobs;
mod machine_sessions;
mod machines;
mod moving;
mod notify;
mod projects;
mod queue;
mod reader;
mod review;
mod search;
mod secrets;
mod secrets_moved;
mod settings;
mod show_me;
mod tasks;
pub mod titles;
mod tools_socket;
mod turns;
pub mod unit;
mod usage;
mod windows;

pub use machines::{Dialer, ssh_dialer};
pub use machine_jobs::agent_note;
use turns::Live;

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
    /// Starts this computer's machine service for a paired computer's `work` connection when it
    /// isn't running; `None`: it must be running.
    pub machine_starter: Option<Arc<dyn crate::machine::serve::Starter>>,
    /// Where windows on this computer open onto the service (`Paths::window_socket`): only a
    /// service without a window of its own listens there. `None`: nowhere.
    pub window_socket: Option<PathBuf>,
    /// Where "Keep running without a window" puts its user unit, and what enables it; `None`:
    /// the switch isn't offered (`unit::Unit::for_user`).
    pub unit: Option<unit::Unit>,
}

/// Where events go. Called on the service's thread.
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

/// A running service. Dropping it shuts the service down and waits for it.
pub struct Handle {
    commands: UnboundedSender<Command>,
    internal: UnboundedSender<Internal>,
    thread: Option<JoinHandle<()>>,
    /// Set before the `Shutdown` when Kapelle starts again at once (`restart`); the service reads
    /// it as it ends.
    restarting: Arc<AtomicBool>,
}

impl Handle {
    /// A handle whose commands go to `commands`, read on `thread`, which ends at a `Shutdown`: a
    /// connection to another Kapelle's service (`access::client`).
    pub fn detached(commands: UnboundedSender<Command>, thread: JoinHandle<()>) -> Handle {
        let (internal, _) = unbounded_channel();
        Handle { commands, internal, thread: Some(thread), restarting: Arc::default() }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Shuts the service down as dropping the handle does, for Kapelle to start again at once (an
    /// update, Restart now): what the threads go on with after it is kept, the files of the
    /// secrets given to them. A service that isn't this process's (`detached`) only closes.
    pub fn restart(self) {
        self.restarting.store(true, Ordering::Relaxed);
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
        crate::machine::program_there(&self.waypipe)
    }
}

pub fn spawn(config: ServiceConfig, sink: EventSink) -> Result<Handle, String> {
    let (commands, receiver) = unbounded_channel();
    let (started, starting) = std::sync::mpsc::channel();
    let restarting = Arc::new(AtomicBool::new(false));
    let restart_asked = restarting.clone();
    let thread = std::thread::Builder::new()
        .name("kapelle-service".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let service = Service::open(config, sink);
            match (runtime, service) {
                (Ok(runtime), Ok(service)) => {
                    let _ = started.send(Ok(service.internal.clone()));
                    runtime.block_on(service.run(receiver, restart_asked));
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
        Ok(Ok(internal)) => Ok(Handle { commands, internal, thread: Some(thread), restarting }),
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
    /// A Kapelle this one opens was asked who it is and what it lets this one do: its
    /// welcome, or what it said instead.
    ComputerChecked { key: crate::access::Key, result: Result<crate::access::Welcome, String> },
    /// The machine service here started a job: whose, it doesn't say.
    JobHereStarted,
    /// A job a paired computer started on this one ended.
    JobHereEnded { job: Id },
    /// From the window socket's tasks.
    Window(windows::WindowMessage),
    /// `systemctl` or `loginctl` ended.
    Unit(unit::UnitDone),
    /// From a thread's agent. `epoch` tells its processes apart.
    Agent { thread: Id, epoch: u64, event: AgentEvent },
    /// The title model answered, or couldn't.
    Titled { thread: Id, replace: bool, result: Result<String, AgentError> },
    /// An adapter said what it offers, or why it can't.
    Described { provider: &'static str, result: Result<(String, Vec<ModelInfo>), AgentError> },
    /// The files in a project's folder here, for the window's `request`, or why not.
    FilesListed { request: Id, listed: Result<crate::listing::Listing, String> },
    /// What `client`'s search, its `search`th, found for its `request`.
    Searched { client: crate::access::host::ClientId, search: u64, request: Id, found: Vec<crate::protocol::Found> },
    /// The commands an agent takes in a project's folder, or why not.
    Commands { project: Id, provider: &'static str, result: Result<Vec<SlashCommand>, AgentError> },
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
    McpMayRun { token: String, name: String, input: Value, reply: oneshot::Sender<mcp::Verdict> },
    /// The hook of the session with `token` asks about an edit its agent is about to make with its own
    /// `tool`, in its call `call`: once the user has answered, if it is under review.
    McpReview { token: String, call: String, tool: String, input: Value, reply: oneshot::Sender<mcp::Verdict> },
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
    /// One over a paired connection ended: `said`, if not well, and whether it was `refused`, not
    /// started at all.
    ShowMeStreamed { key: u64, refused: bool, said: Option<String> },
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
    /// What each thread that had something going on is doing (`Live`).
    live: HashMap<Id, Live>,
    /// The commands each agent takes in each project, once asked for.
    commands: HashMap<Id, HashMap<String, Vec<SlashCommand>>>,
    /// Projects, and the agents whose commands there are being listed.
    listing: HashSet<(Id, &'static str)>,
    /// How many searches each client asked for: the newest is the one that counts.
    searches: HashMap<crate::access::host::ClientId, Arc<std::sync::atomic::AtomicU64>>,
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
    /// How many threads stopping the service would stop, as the last sidebar showed them
    /// (`sidebar::threads_stopped`).
    working_shown: Cell<u32>,
    /// What the last sidebar showed of each top-level thread, for noticing what changed.
    last_seen: RefCell<HashMap<Id, notify::Seen>>,
    next_epoch: u64,
    t3_home: PathBuf,
    /// The import from T3 Code under way.
    importing: Option<import::Importing>,
    /// The threads on their way to another computer, or from one.
    moving: moving::Moving,
    /// How many titles the title model is writing for each thread.
    titling: HashMap<Id, u32>,
    /// The jobs paired computers started here.
    jobs_here: jobs_here::JobsHere,
    dialer: Dialer,
    machine_starter: Option<Arc<dyn crate::machine::serve::Starter>>,
    window_socket: Option<PathBuf>,
    unit: Option<unit::Unit>,
    /// Why the switch or lingering couldn't be changed, as last tried.
    unit_problem: Option<String>,
    /// A window asked the service to stop: with `restart`, at once (`stop_now`) or once no turn
    /// runs (`stop_when_idle`).
    stop_now: Option<bool>,
    stop_when_idle: Option<bool>,
    /// The task taking windows, and what ends once every window's task has.
    window_listener: Option<(tokio::task::JoinHandle<()>, tokio::sync::mpsc::Receiver<()>)>,
    /// The links to other machines, and what is known of them.
    machines: machines::Machines,
    /// The token each session's bridge shows, and the session's thread.
    mcp_tokens: HashMap<String, Id>,
    /// Jobs and tool calls of threads on other machines.
    machine_jobs: machine_jobs::MachineJobs,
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
    /// What each thread was given, and where it is.
    secrets_given: HashMap<Id, Vec<crate::secrets::Given>>,
    /// The secrets being read back from other machines, to go along with a thread or a folder.
    reading_back: Vec<secrets_moved::ReadingBack>,
    /// The socket the service listens on for the bridges, once it does: without, no session is
    /// given one.
    tools_socket: Option<mcp::SocketFile>,
    /// The tasks that need the user whose parents have been told so, until they no longer do.
    needs_told: HashSet<Id>,
    /// The note of each task's end waiting in its parent's queue, by task: it goes if the parent
    /// learns of the end by itself first. Not kept over a restart.
    task_notes: HashMap<Id, Id>,
    /// The `kapelle` tool calls held until the user answers, by their approval's request.
    held: HashMap<String, machine_sessions::Held>,
    /// Threads not made yet whose agents' edits are to be reviewed (`set_review_edits`).
    review_wanted: HashSet<Id>,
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
                let known = cached.iter().find(|known| known.id == adapter.provider()).cloned().unwrap_or_else(|| ProviderInfo {
                    id: adapter.provider().into(),
                    name: adapter.name().into(),
                    account: String::new(),
                    available: true,
                    problem: String::new(),
                    models: Vec::new(),
                    permission_modes: adapter.permission_modes(),
                    reviews_edits: false,
                    reviews_everywhere: false,
                });
                ProviderInfo { reviews_edits: adapter.reviews_edits(), reviews_everywhere: adapter.reviews_edits(), ..known }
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
            searches: HashMap::new(),
            internal,
            internal_events: Some(internal_events),
            flush_at: None,
            persist_at: None,
            sidebar_dirty: false,
            sidebar_sent_at: Cell::new(Ts::MIN),
            working_shown: Cell::new(0),
            last_seen: RefCell::new(HashMap::new()),
            next_epoch: 1,
            t3_home: config.t3_home,
            importing: None,
            moving: Default::default(),
            titling: HashMap::new(),
            jobs_here: Default::default(),
            dialer: config.dialer,
            machine_starter: config.machine_starter,
            window_socket: config.window_socket,
            unit: config.unit,
            unit_problem: None,
            stop_now: None,
            stop_when_idle: None,
            window_listener: None,
            machines: machines::Machines::new(started_at),
            mcp_tokens: HashMap::new(),
            machine_jobs: Default::default(),
            bridge_program: config.bridge_program,
            waypipe: config.waypipe,
            shown: Default::default(),
            usage: usage::Usage::new(config.usage.as_ref().map(|fetcher| fetcher.shared.clone()), usage_cache),
            usage_fetcher: config.usage,
            waits: Vec::new(),
            secrets_dir: config.secrets,
            secret_files: HashMap::new(),
            secrets_on_machines: HashMap::new(),
            secrets_given: HashMap::new(),
            reading_back: Vec::new(),
            needs_told: HashSet::new(),
            task_notes: HashMap::new(),
            held: HashMap::new(),
            review_wanted: HashSet::new(),
            tools_socket: None,
            task_strips: HashMap::new(),
            tasks_dirty: false,
            access: Default::default(),
        })
    }

    /// Runs until a `Shutdown`, or a window asks it to stop; `restarting` set by then (or a window
    /// asking for a restart) says Kapelle starts again at once.
    async fn run(mut self, mut commands: UnboundedReceiver<Command>, restarting: Arc<AtomicBool>) {
        let mut internal = self.internal_events.take().expect("run is called once");
        self.restore_pc_jobs();
        self.restore_tasks();
        self.forget_arriving();
        self.emit(Event::Providers { providers: self.providers.clone() });
        self.emit_settings();
        self.emit_machines();
        self.emit_sidebar();
        self.start_access();
        self.listen_for_windows();
        self.check_computers();
        self.describe_providers();
        self.listen_for_tools();
        self.watch_usage();
        self.take_back_secret_files();
        let mut restart = false;
        loop {
            // After each thing handled, as before the first.
            self.want_limits();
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
            if let Some(asked) = self.stop_due() {
                log::info!("{} as a window asked", if asked { "restarting" } else { "stopping" });
                self.emit(Event::Stopping { restart: asked });
                restart = asked;
                break;
            }
        }
        self.shutdown(&mut internal, restart || restarting.load(Ordering::Relaxed)).await;
        self.close_windows().await;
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
        self.follow_links(now);
        // Waits that time out, and what a wait dropped unanswered leaves untold.
        self.settle_tasks();
        self.show_newly_settled();
    }

    /// Ends every agent and waits for them to be gone; with `restart`, Kapelle starts again at once.
    async fn shutdown(&mut self, internal: &mut UnboundedReceiver<Internal>, restart: bool) {
        self.stop_for_quitting();
        let drops = self.secrets_for_quitting(restart);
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

    // ---- What the window is told

    fn emit(&self, event: Event) {
        self.sink.emit(event);
    }

    fn emit_settings(&self) {
        self.emit(Event::Settings {
            settings: SettingsView {
                title_model: self.config.title_model.clone(),
                default_model: self.config.default_model.clone(),
                // As the default agent works in it: a mode it lacks isn't offered as its own.
                default_permission_mode: self.mode_of(&self.config.default_model.provider, self.config.default_permission_mode),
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
        // Counted as the window counts them for its question, from the same views.
        self.working_shown.set(crate::window::sidebar::threads_stopped(&threads) as u32);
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
}
