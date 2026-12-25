//! What runs on the other machine: the service that owns jobs and the results it holds. It listens
//! on a Unix socket in the profile's runtime folder, for the relay ssh starts, and quits once it has
//! had no connection and no running job for a while.
//!
//! All its state lives on one task. Each connection has a task that writes to it and one that reads
//! from it, and they talk to the state's task by channel. Nothing wakes the service but a message, a
//! job's end, SIGTERM, the idle deadline, the sweep's, the end of a pause in taking connections, or
//! a tool call's (a Bash timeout, a JobOutput wait). What touches the file system for a tool (the
//! file tools, reading a job's log for its answer, a project's instructions) runs on tokio's
//! blocking threads and comes back as an event.
//!
//! The secrets a laptop puts here are written to private files in the runtime folder, kept by
//! thread, and deleted when the laptop drops the thread's, and all of them when the service ends.
//!
//! Each project folder has an invisible screen (`screen`), made at its first Bash call: from then on
//! its Bash jobs have `WAYLAND_DISPLAY` and `DISPLAY` for it. Its KWin starts when an app first
//! connects, and is stopped (its whole session) when the service ends.

mod calls;
mod connection;
mod input;
pub mod jobs;
mod machine;
pub mod screen;
mod screen_slots;
pub mod store;
mod tool_calls;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::future::{Future, poll_fn};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::task::Poll;
use std::time::Duration;

use futures_core::Stream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::{AbortHandle, JoinHandle, LocalSet};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::config::{Paths, ensure_private_dir};
use crate::model::{Id, Ts};
use crate::machine::{MAX_FRAME, PROTOCOL_VERSION, on_path};
use crate::machine::wire::describe::describe;
use crate::machine::frame::{read_frame, write_frame};
use crate::machine::wire::{self, CallId, Decoded, Hello, Outcome, Reply, Request, ToLaptop, ToPc};
use crate::machine::job::{JobId, JobInfo, JobStatus};
use crate::machine::output::ToolOutput;
use crate::machine::status::MachineStatus;
use crate::secrets::{self, Secret};
use crate::task::spawn_local;
use crate::clock::{Clock, SystemClock};
use crate::machine::tools::bash::{self, JobCall};
use crate::machine::tools::{ReadRecords, ToolContext, context, run_file_tool};
use jobs::{JobOutput, Jobs, Script};
use screen::{Screen, ScreenConfig, ShotEnv, Support};
use connection::*;
use machine::*;
use store::{CallRecord, JobStore};

/// The answer to a call whose job was running when the service stopped.
const STOPPED_WHILE_RUNNING: &str = "The PC's Kapelle stopped while this ran; what happened to it is unknown.";
/// The answer to a call cancelled before it came.
const CANCELLED: &str = "Cancelled.";
/// The answer to a call whose result wouldn't fit in a frame.
const TOO_LARGE: &str = "The reply was too large to send.";
/// What a `ToLaptop::Result` adds around its outcome: its variant and the call's id, with room to spare.
const RESULT_OVERHEAD: usize = 64;
const HOUR_MS: Ts = 3_600_000;
/// How much of the end of a foreground job's output comes with its result.
const TAIL: u64 = 64 * 1024;
/// The most a Unix socket's path may hold: `sun_path` is 108 bytes with a closing NUL.
const MAX_SOCKET_PATH: usize = 107;
/// How long no connection is taken after one couldn't be: what failed it (no descriptors left)
/// lasts until something closes, and trying again at once would spin.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);
/// A screen's KWin that ends sooner than this after starting didn't come up: the apps waiting are
/// turned away, and it is tried again only after a pause.
const QUICK_END: Duration = Duration::from_secs(10);
/// The longest pause before a screen whose KWin keeps ending at once is tried again.
const MAX_SCREEN_PAUSE: Duration = Duration::from_secs(60);
/// The answer to a secret put here when there is nowhere to write it.
const NO_RUNTIME_DIR: &str =
    "The Kapelle on this PC can't take a secret: XDG_RUNTIME_DIR isn't set for its service, so there is no folder in memory to put it in, and Kapelle never writes a secret to disk.";

pub struct ServerConfig {
    pub paths: Paths,
    /// This machine's id, as the hello gives it.
    pub machine: Id,
    /// This Kapelle's version.
    pub kapelle: String,
    pub clock: Arc<dyn Clock>,
    /// How long the service stays with no connection and no running job.
    pub idle_quit: Duration,
    /// How long finished jobs and results no laptop has acknowledged are kept.
    pub keep_days: u32,
    /// The most the logs of finished jobs may take together.
    pub max_log_bytes: u64,
    /// How long a Bash job moved to the background at its timeout may run there before it is
    /// stopped, as Claude Code stops its own. Jobs started in the background run until they end.
    pub background_limit: Duration,
    /// Finds the GPUs' names; run once as the service starts, on a thread of its own.
    pub find_gpus: Arc<dyn Fn() -> Vec<String> + Send + Sync>,
    /// Whether waypipe is installed here; asked once as the service starts.
    pub has_waypipe: Arc<dyn Fn() -> bool + Send + Sync>,
    /// How long a connection has to say hello before it is closed.
    pub hello_wait: Duration,
    /// The home folder that folders are listed from (`ListDir`'s `""` and `~`), and `ReadFile`'s
    /// `~/…` read from; `None`: this process's.
    pub home: Option<PathBuf>,
    /// Where the secrets a laptop puts here are written: `secrets::dir_for(&paths)`, in the
    /// service's own runtime folder. `None`: nowhere, and a secret put here is refused.
    pub secrets: Option<PathBuf>,
    /// What this machine has for an invisible screen, as the status says.
    pub screen_support: Support,
    /// Where projects' invisible screens go and what runs them; `None`: there are none, and apps
    /// open where the service's own environment says (the desktop, if one is logged in).
    pub screens: Option<ScreenConfig>,
    /// What takes screenshots.
    pub spectacle: String,
}

impl ServerConfig {
    /// Quits after 30 idle minutes; keeps 7 days and 1 GiB of logs; waits 30 s for a hello.
    pub fn new(paths: Paths, machine: Id) -> ServerConfig {
        let secrets = secrets::dir_for(&paths);
        let screen_support = Support::probe();
        let screens = screen_support.usable().then(|| ScreenConfig::new(paths.runtime_dir.join("screens"), screen_support.xwayland)).flatten();
        ServerConfig {
            paths,
            machine,
            kapelle: env!("CARGO_PKG_VERSION").to_owned(),
            clock: Arc::new(SystemClock),
            idle_quit: Duration::from_secs(30 * 60),
            keep_days: 7,
            max_log_bytes: 1 << 30,
            background_limit: Duration::from_secs(30 * 60),
            find_gpus: Arc::new(find_gpu_names),
            has_waypipe: Arc::new(|| on_path("waypipe")),
            hello_wait: Duration::from_secs(30),
            home: None,
            secrets,
            screen_support,
            screens,
            spectacle: "spectacle".into(),
        }
    }
}

#[derive(Debug)]
pub enum ServeError {
    /// Another service holds this profile's lock.
    AlreadyRunning,
    Io(io::Error),
    Store(String),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServeError::AlreadyRunning => write!(f, "Kapelle's service is already running for this profile."),
            ServeError::Io(err) => write!(f, "{err}"),
            ServeError::Store(err) => write!(f, "Kapelle's service couldn't open its database: {err}"),
        }
    }
}

impl std::error::Error for ServeError {}

impl From<io::Error> for ServeError {
    fn from(err: io::Error) -> ServeError {
        ServeError::Io(err)
    }
}

/// Runs the service until it has been idle for `idle_quit`, or until SIGTERM. Jobs still running
/// are left running; the next service takes them over. Only one service runs per profile.
pub async fn serve(config: ServerConfig) -> Result<(), ServeError> {
    // Its own LocalSet: everything the service spawned goes when it does.
    LocalSet::new().run_until(run(config)).await
}

async fn run(config: ServerConfig) -> Result<(), ServeError> {
    let paths = config.paths.clone();
    ensure_private_dir(&paths.runtime_dir).map_err(|err| io::Error::new(err.kind(), format!("Couldn't make {}: {err}", paths.runtime_dir.display())))?;
    let _lock = lock(&paths.remote_lock())?;
    let store = Rc::new(JobStore::open(&paths.remote_database()).map_err(|err| ServeError::Store(err.to_string()))?);
    let (ended_sender, ended) = unbounded_channel();
    let mut jobs = Jobs::new(store.clone(), paths.job_logs(), config.clock.clone(), ended_sender);
    let gpus = find_gpus(config.find_gpus.clone());
    let waypipe = (config.has_waypipe)();
    jobs.adopt_on_start();
    if let Some(screens) = config.screens.clone() {
        // Before any screen of this run is made: every session noted is a dead service's.
        let _ = crate::task::spawn_blocking(move || screen::sweep_stale(&screens)).await;
    }
    if let Err(err) = store.sweep(config.clock.now(), &paths.job_logs(), config.keep_days, config.max_log_bytes) {
        log::error!("remote: couldn't let go of old jobs and results: {err}");
    }
    let socket = paths.remote_socket();
    let listener = listen(&socket)?;
    let terminate = signal(SignalKind::terminate())?;
    log::info!("remote: serving on {}", socket.display());
    let (events_sender, events) = unbounded_channel();
    let running = store.running().into_iter().map(|(info, _)| info.id).collect();
    let mut server = Server {
        hello: Hello { machine: config.machine, kapelle: config.kapelle.clone(), protocol: PROTOCOL_VERSION },
        config,
        store,
        jobs,
        events: events_sender,
        next_key: 0,
        connections: HashMap::new(),
        clients: HashMap::new(),
        laptops: HashMap::new(),
        owners: HashMap::new(),
        running,
        foreground: HashMap::new(),
        records: Arc::default(),
        pending: HashSet::new(),
        bash: HashMap::new(),
        output_waits: HashMap::new(),
        inputs: HashMap::new(),
        moved: HashMap::new(),
        read_to: HashMap::new(),
        gpus,
        waypipe,
        idle_since: None,
        sweep_at: None,
        accept_paused_until: None,
        secret_files: HashMap::new(),
        screens: HashMap::new(),
    };
    server.note_idle();
    server.run(listener, events, ended, terminate).await;
    // The screens' sessions are stopped together, off the task.
    let sessions: Vec<i32> = server.screens.values_mut().filter_map(|slot| slot.screen.ended()).collect();
    if !sessions.is_empty() {
        let _ = crate::task::spawn_blocking(move || screen::kill_sessions(&sessions)).await;
    }
    for (_, paths) in server.secret_files.drain() {
        secrets::remove(&paths);
    }
    // The lock is still held, so this socket is this service's.
    if let Err(err) = std::fs::remove_file(&socket) {
        log::warn!("remote: couldn't remove {}: {err}", socket.display());
    }
    Ok(())
}

/// Takes the profile's lock, which is held while the returned file is open.
fn lock(path: &Path) -> Result<File, ServeError> {
    let opened = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(path);
    let file = opened.map_err(|err| io::Error::new(err.kind(), format!("Couldn't open {}: {err}", path.display())))?;
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let err = io::Error::last_os_error();
        return Err(if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
            ServeError::AlreadyRunning
        } else {
            ServeError::Io(io::Error::new(err.kind(), format!("Couldn't lock {}: {err}", path.display())))
        });
    }
    Ok(file)
}

/// Listens on `path`, replacing a socket an earlier service left behind.
fn listen(path: &Path) -> Result<UnixListener, ServeError> {
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(ServeError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("The socket path {} is too long for a Unix socket (at most {MAX_SOCKET_PATH} bytes); use a shorter runtime folder or profile name.", path.display()),
        )));
    }
    if let Err(err) = std::fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        return Err(err.into());
    }
    UnixListener::bind(path).map_err(|err| ServeError::Io(io::Error::new(err.kind(), format!("Couldn't listen on {}: {err}", path.display()))))
}

/// What a connection's tasks tell the service.
enum Event {
    /// The connection said hello as `laptop`; what is sent on `out` goes to it.
    Hello { key: u64, laptop: Id, out: UnboundedSender<Out> },
    Message { key: u64, laptop: Id, msg: ToPc },
    /// A call whose request this build doesn't know.
    Unknown { laptop: Id, call: CallId },
    Gone { key: u64 },
    /// A call answered off the service's task; a JobOutput answer also says how far it read.
    Answered { call: CallId, outcome: Outcome, read: Option<ReadTo> },
    /// A foreground Bash call's timeout.
    BashTimeout { job: JobId },
    /// A blocking JobOutput call's deadline.
    OutputTimeout { job: JobId, call: CallId },
    /// The end of the time a job moved to the background may run there.
    BackgroundLimit { job: JobId },
    /// An app connected to the invisible screen of the project in `dir` while its KWin wasn't running.
    ScreenWanted { dir: String },
    /// The KWin of the invisible screen of the project in `dir` ended.
    ScreenEnded { dir: String },
    /// The pause after the KWin of the screen of `dir` ended at once is over.
    ScreenRetry { dir: String },
}

/// A project's invisible screen, with what waits for an app to want it, for its KWin to end, or
/// for the pause after it ended at once.
struct ScreenSlot {
    waiting: Option<AbortOnDrop>,
    running: Option<AbortOnDrop>,
    retry: Option<AbortOnDrop>,
    /// When its KWin last started.
    started: Option<Instant>,
    /// How many times in a row its KWin ended within `QUICK_END`.
    quick_ends: u32,
    /// Held by the call whose clicks and keys go to it: two at once would mix.
    input: Arc<std::sync::Mutex<()>>,
    screen: Screen,
}

/// How far a session has read a job's output.
struct ReadTo {
    session: Id,
    job: JobId,
    to: u64,
}

/// A foreground Bash call waiting for its job.
struct BashWait {
    call: CallId,
    session: Id,
    timeout: Duration,
    /// Its timeout, called off when it is dropped.
    _deadline: AbortOnDrop,
}

/// A blocking JobOutput call waiting for its job's end.
struct OutputWait {
    call: CallId,
    session: Id,
    _deadline: AbortOnDrop,
}

/// What the service tells a connection's writer.
enum Out {
    Send(ToLaptop),
    /// Stream this job's output; `ended` is the job's end when it had already ended.
    Watch { job: JobId, output: JobOutput, ended: Option<JobInfo> },
    Unwatch(JobId),
    Ended(JobInfo),
}

/// A connection that said hello.
struct Client {
    laptop: Id,
    out: UnboundedSender<Out>,
    /// The results already sent on this connection, so a call sent again isn't answered twice.
    sent: HashSet<CallId>,
}

struct Server {
    config: ServerConfig,
    hello: Hello,
    store: Rc<JobStore>,
    jobs: Jobs,
    events: UnboundedSender<Event>,
    next_key: u64,
    /// Every open connection's task, hello or not.
    connections: HashMap<u64, AbortHandle>,
    clients: HashMap<u64, Client>,
    /// Each laptop's connection.
    laptops: HashMap<Id, u64>,
    /// The laptop each call of this run came from.
    owners: HashMap<CallId, Id>,
    /// The jobs running here, started or taken over, whose end hasn't been handled yet.
    running: HashSet<JobId>,
    /// The foreground call waiting for each job.
    foreground: HashMap<JobId, CallId>,
    /// The files each tool session has read, shared with the threads the file tools run on.
    records: Arc<ReadRecords>,
    /// Calls being answered off the task or waiting for a job or a deadline. One sent again
    /// meanwhile isn't run again; it gets the result when there is one.
    pending: HashSet<CallId>,
    /// The foreground Bash call waiting for each job.
    bash: HashMap<JobId, BashWait>,
    /// The ScreenInput calls being done, each with what stops it.
    inputs: HashMap<CallId, Arc<std::sync::atomic::AtomicBool>>,
    /// The blocking JobOutput calls waiting for each job.
    output_waits: HashMap<JobId, Vec<OutputWait>>,
    /// The jobs a Bash timeout moved to the background, each with the deadline that stops it.
    moved: HashMap<JobId, AbortOnDrop>,
    /// How far each session has read each job's output with JobOutput.
    read_to: HashMap<(Id, JobId), u64>,
    /// The GPUs' names, once they are found.
    gpus: Arc<OnceLock<Vec<String>>>,
    /// Whether waypipe is installed here.
    waypipe: bool,
    /// Since when there has been no connection and no running job.
    idle_since: Option<Instant>,
    /// When to let go of old jobs and results next, by the clock: the whole hour after the first
    /// job end since the last sweep.
    sweep_at: Option<Ts>,
    /// No connection is taken until then, after one couldn't be.
    accept_paused_until: Option<Instant>,
    /// The files of the secrets put here, by the thread they were given to.
    secret_files: HashMap<Id, Vec<PathBuf>>,
    /// Each project folder's invisible screen, from its first Bash call or screenshot on.
    screens: HashMap<String, ScreenSlot>,
}

impl Server {
    async fn run(&mut self, listener: UnixListener, mut events: UnboundedReceiver<Event>, mut ended: UnboundedReceiver<JobInfo>, mut terminate: Signal) {
        loop {
            let deadline = self.idle_since.map(|since| since + self.config.idle_quit);
            // Computed again on each wake-up, so a clock that moved is followed.
            let sweep_in = self.sweep_at.map(|at| Duration::from_millis(u64::try_from(at - self.config.clock.now()).unwrap_or(0)));
            let accept_paused_until = self.accept_paused_until;
            tokio::select! {
                accepted = listener.accept(), if accept_paused_until.is_none() => match accepted {
                    Ok((stream, _)) => self.accept(stream),
                    Err(err) => {
                        log::warn!("remote: couldn't take a connection: {err}; trying again in {} s", ACCEPT_PAUSE.as_secs());
                        self.accept_paused_until = Some(Instant::now() + ACCEPT_PAUSE);
                    }
                },
                () = sleep_until(accept_paused_until.unwrap_or_else(Instant::now)), if accept_paused_until.is_some() => self.accept_paused_until = None,
                Some(event) = events.recv() => self.event(event),
                Some(info) = ended.recv() => self.job_ended(info),
                _ = terminate.recv() => {
                    log::info!("remote: told to stop");
                    break;
                }
                () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    log::info!("remote: nothing to do for {} minutes, quitting", self.config.idle_quit.as_secs() / 60);
                    break;
                }
                () = sleep(sweep_in.unwrap_or_default()), if sweep_in.is_some() => self.sweep_if_due(),
            }
            self.note_idle();
        }
    }

    fn note_idle(&mut self) {
        if !self.connections.is_empty() || !self.running.is_empty() {
            self.idle_since = None;
        } else if self.idle_since.is_none() {
            self.idle_since = Some(Instant::now());
        }
    }

    fn accept(&mut self, stream: UnixStream) {
        let key = self.next_key;
        self.next_key += 1;
        let task = spawn_local(connection(key, stream, self.hello.clone(), self.config.hello_wait, self.events.clone()));
        self.connections.insert(key, task.abort_handle());
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Hello { key, laptop, out } => self.hello(key, laptop, out),
            Event::Message { key, laptop, msg } => self.message(key, laptop, msg),
            Event::Unknown { laptop, call } => {
                self.owners.insert(call, laptop);
                match self.store.call(call) {
                    Some(record) => self.call_again(call, record, None),
                    None => {
                        let message = format!("The Kapelle on this PC is {} and doesn't know this request; update it.", self.config.kapelle);
                        self.deliver(call, Outcome::Failed { message });
                    }
                }
            }
            Event::Gone { key } => self.close(key),
            Event::Answered { call, outcome, read } => {
                self.pending.remove(&call);
                self.inputs.remove(&call);
                if let Some(ReadTo { session, job, to }) = read {
                    let at = self.read_to.entry((session, job)).or_insert(0);
                    *at = (*at).max(to);
                }
                self.deliver(call, outcome);
            }
            Event::BashTimeout { job } => self.bash_timed_out(job),
            Event::BackgroundLimit { job } => {
                if self.moved.contains_key(&job) && self.running.contains(&job) {
                    log::info!("remote: job {job} ran {} min in the background, so it is stopped", self.config.background_limit.as_secs() / 60);
                    self.jobs.stop(job);
                }
            }
            Event::ScreenWanted { dir } => self.start_screen(&dir),
            Event::ScreenEnded { dir } => self.screen_ended(&dir),
            Event::ScreenRetry { dir } => {
                if let Some(slot) = self.screens.get_mut(&dir) {
                    slot.retry = None;
                }
                self.wait_for_app(&dir);
            }
            Event::OutputTimeout { job, call } => {
                let Some(waits) = self.output_waits.get_mut(&job) else { return };
                let Some(at) = waits.iter().position(|wait| wait.call == call) else { return };
                let wait = waits.remove(at);
                if waits.is_empty() {
                    self.output_waits.remove(&job);
                }
                let info = self.store.job(job);
                self.answer_output(wait.call, wait.session, job, info);
            }
        }
    }

    /// A laptop said hello: its earlier connection, if any, is closed, and it gets the results it
    /// hasn't acknowledged.
    fn hello(&mut self, key: u64, laptop: Id, out: UnboundedSender<Out>) {
        if !self.connections.contains_key(&key) {
            return;
        }
        if let Some(old) = self.laptops.insert(laptop, key) {
            log::info!("remote: laptop {laptop} connected again; its earlier connection is closed");
            // The laptop's entry already names the new connection, so it stays.
            self.close(old);
        }
        let mut client = Client { laptop, out, sent: HashSet::new() };
        for (call, outcome) in self.store.unacked_results() {
            // A result whose laptop isn't known, from before a restart, goes to whoever connects.
            if self.owners.get(&call).is_none_or(|owner| *owner == laptop) {
                let ended = self.ended_since(&outcome);
                client.send_result(call, outcome, ended);
            }
        }
        self.clients.insert(key, client);
    }

    /// The job a Bash answer says runs, if it has ended since: the laptop that gets the answer late
    /// missed its end, which went only to the laptops connected then.
    fn ended_since(&self, outcome: &Outcome) -> Option<JobInfo> {
        let Outcome::Done(Reply::Tool(ToolOutput { job_info: Some(info), .. })) = outcome else { return None };
        if info.status != JobStatus::Running || self.running.contains(&info.id) {
            return None;
        }
        self.store.job(info.id).filter(|job| job.status != JobStatus::Running)
    }

    /// Closes a connection; its tasks end.
    fn close(&mut self, key: u64) {
        if let Some(task) = self.connections.remove(&key) {
            task.abort();
        }
        if let Some(client) = self.clients.remove(&key)
            && self.laptops.get(&client.laptop) == Some(&key)
        {
            self.laptops.remove(&client.laptop);
        }
    }

    fn message(&mut self, key: u64, laptop: Id, msg: ToPc) {
        match msg {
            ToPc::Call { call, request } => self.call(laptop, call, request),
            ToPc::Ack { calls } => self.ack(&calls),
            ToPc::Cancel { call } => self.cancel(call),
            ToPc::Watch { job, from } => {
                if !self.clients.contains_key(&key) {
                    return;
                }
                let output = self.jobs.watch(job, from);
                let ended = if self.running.contains(&job) { None } else { self.store.job(job) };
                self.to_client(key, Out::Watch { job, output, ended });
            }
            ToPc::Unwatch { job } => self.to_client(key, Out::Unwatch(job)),
        }
    }

    fn to_client(&self, key: u64, out: Out) {
        if let Some(client) = self.clients.get(&key) {
            let _ = client.out.send(out);
        }
    }

    /// Answers a call on one of tokio's blocking threads: `answer` gives the outcome, and for a
    /// JobOutput call how far it read.
    fn off_task(&mut self, call: CallId, answer: impl FnOnce() -> (Outcome, Option<ReadTo>) + Send + 'static) {
        self.pending.insert(call);
        let events = self.events.clone();
        crate::task::spawn_blocking(move || {
            let (outcome, read) = answer();
            let _ = events.send(Event::Answered { call, outcome, read });
        });
    }

    /// Sends `event` after `wait`, unless the returned guard is dropped first.
    fn after(&self, wait: Duration, event: Event) -> AbortOnDrop {
        let events = self.events.clone();
        AbortOnDrop(spawn_local(async move {
            sleep(wait).await;
            let _ = events.send(event);
        }))
    }
}
