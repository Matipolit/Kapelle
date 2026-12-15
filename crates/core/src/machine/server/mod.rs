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

pub mod jobs;
pub mod screen;
pub mod store;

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
use tokio::task::{AbortHandle, JoinHandle, LocalSet, spawn_local};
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
use crate::clock::{Clock, SystemClock};
use crate::machine::tools::bash::{self, JobCall};
use crate::machine::tools::{ReadRecords, ToolContext, context, run_file_tool};
use jobs::{JobOutput, Jobs, Script};
use screen::{Screen, ScreenConfig, ShotEnv, Support};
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
        let _ = tokio::task::spawn_blocking(move || screen::sweep_stale(&screens)).await;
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
        let _ = tokio::task::spawn_blocking(move || screen::kill_sessions(&sessions)).await;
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

    fn call(&mut self, laptop: Id, call: CallId, request: Request) {
        self.owners.insert(call, laptop);
        // Still being answered: the result goes to this laptop when it is there.
        if self.pending.contains(&call) {
            return;
        }
        if let Some(record) = self.store.call(call) {
            return self.call_again(call, record, Some(&request));
        }
        let outcome = match request {
            Request::Ping => Outcome::Done(Reply::Pong),
            // At once, with the GPUs found so far.
            Request::Status => Outcome::Done(Reply::Status(machine_status(&self.config.kapelle, &self.gpus.get().cloned().unwrap_or_default(), self.waypipe, &self.config.screen_support))),
            Request::RunJob { dir, command, label, thread, foreground } => match self.jobs.start(&dir, &command, &label, thread, foreground, Some(call)) {
                Err(message) => Outcome::Failed { message },
                Ok(info) => {
                    self.running.insert(info.id);
                    if foreground {
                        // Answered when the job ends.
                        self.foreground.insert(info.id, call);
                        return;
                    }
                    Outcome::Done(Reply::JobStarted { job: info.id })
                }
            },
            Request::StopJob { job } => {
                self.jobs.stop(job);
                Outcome::Done(Reply::Stopped)
            }
            Request::ListJobs { ended_since, page } => {
                let (jobs, more) = self.list_jobs(ended_since, page.unwrap_or(0));
                Outcome::Done(Reply::Jobs { jobs, more })
            }
            Request::Tool { session, dir, name, input } => return self.tool(call, session, dir, &name, &input),
            Request::ProjectContext { dir } => {
                let (kapelle, gpus, waypipe, support) = (self.config.kapelle.clone(), self.gpus.clone(), self.waypipe, self.config.screen_support.clone());
                return self.off_task(call, move || {
                    let files = context::instructions(Path::new(&dir));
                    // The agent's prompt says which GPUs there are: it waits for them to be found
                    // (seconds at most, once per service), on this thread, not the service's task.
                    (Outcome::Done(Reply::ProjectContext { files, status: machine_status(&kapelle, gpus.wait(), waypipe, &support) }), None)
                });
            }
            Request::ListDir { path } => {
                let home = self.config.home.clone();
                return self.off_task(call, move || match context::list_dir(&path, home.as_deref()) {
                    Ok((path, folders)) => (Outcome::Done(Reply::Dir { path, folders }), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::ReadFile { path, max } => {
                let home = self.config.home.clone();
                return self.off_task(call, move || match context::read_file(&path, max, home.as_deref()) {
                    Ok((path, kind, size, bytes)) => (Outcome::Done(Reply::File { path, kind, size, bytes: bytes.into() }), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::PutSecret { thread, value } => self.put_secret(thread, value),
            Request::PutFile { thread, name, data } => {
                let dir = self.config.paths.attached_dir().join(thread.to_string());
                return self.off_task(call, move || match crate::attachments::attached::write_over(&dir, &name, &data) {
                    Ok(path) => (Outcome::Done(Reply::FilePath(path.to_string_lossy().into_owned())), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::DropSecrets { thread } => {
                if let Some(paths) = self.secret_files.remove(&thread) {
                    secrets::remove(&paths);
                }
                Outcome::Done(Reply::Done)
            }
            Request::ReadOutput { job, from, max } => match self.jobs.read(job, from, max) {
                Ok((bytes, ended, size)) => Outcome::Done(Reply::Output { from, bytes: bytes.into(), ended, size: Some(size) }),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    Outcome::Failed { message: "The PC no longer has this job's output (finished jobs' output is kept 7 days, and 1 GB of it at most).".into() }
                }
                Err(err) => Outcome::Failed { message: format!("Couldn't read the job's output on the PC: {err}") },
            },
        };
        self.deliver(call, outcome);
    }

    /// Writes a secret put here for `thread`'s agent to a private file, which is kept until the
    /// thread's are dropped or the service ends; the value is dropped once written. The file's path.
    fn put_secret(&mut self, thread: Id, value: Secret) -> Outcome {
        let Some(dir) = &self.config.secrets else { return Outcome::Failed { message: NO_RUNTIME_DIR.into() } };
        let written = secrets::write(dir, &value);
        drop(value);
        match written {
            Ok(path) => {
                let answer = path.to_string_lossy().into_owned();
                self.secret_files.entry(thread).or_default().push(path);
                Outcome::Done(Reply::SecretPath(answer))
            }
            Err(err) => {
                log::warn!("remote: couldn't write a secret in {}: {err}", dir.display());
                Outcome::Failed { message: format!("Kapelle couldn't write the secret to a file on this PC: {err}") }
            }
        }
    }

    /// Stops a foreground call's job; background jobs are stopped by StopJob alone. A call not seen
    /// yet is remembered, and answered `Cancelled.` when it comes, without running.
    fn cancel(&mut self, call: CallId) {
        // A foreground call waiting here is stopped whatever the store says, or can't say.
        let waiting = self.foreground.iter().find(|(_, waiting)| **waiting == call).map(|(job, _)| *job);
        let waiting = waiting.or_else(|| self.bash.iter().find(|(_, waiting)| waiting.call == call).map(|(job, _)| *job));
        let job = match (waiting, self.store.call(call)) {
            (Some(job), _) => Some(job),
            // Answered already, a background job's start among them.
            (None, Some(CallRecord { result: Some(_), .. } | CallRecord { expired: true, .. })) => return,
            (None, Some(record)) => record.job,
            (None, None) => None,
        };
        if let Err(err) = self.store.cancel(call, self.config.clock.now()) {
            log::error!("remote: couldn't note that call {call} was cancelled: {err}");
        }
        // A job without its call's result is a foreground one.
        if let Some(job) = job.filter(|job| self.running.contains(job)) {
            self.jobs.stop(job);
        }
    }

    /// A call this service has seen before is never run again. `request` is the call as sent again,
    /// if this build knows it: a Bash call is answered as one.
    fn call_again(&mut self, call: CallId, record: CallRecord, request: Option<&Request>) {
        let bash = match request {
            Some(Request::Tool { session, name, input, .. }) if name == "Bash" => Some((*session, bash::timeout_of(input))),
            _ => None,
        };
        match record {
            CallRecord { result: Some(outcome), .. } => self.send_result(call, outcome),
            // Its result has gone; its id is kept longer, so it isn't run again.
            CallRecord { expired: true, .. } => self.send_result(call, Outcome::Expired),
            // A foreground call whose job still runs, from before a restart: answered when it ends.
            CallRecord { job: Some(job), result: None, .. } if self.running.contains(&job) => match bash {
                Some((session, timeout)) => self.wait_for_bash(call, session, job, timeout),
                None => {
                    self.foreground.insert(job, call);
                }
            },
            CallRecord { job: Some(job), result: None, .. } => match self.store.job(job) {
                Some(info) if !matches!(info.status, JobStatus::Running | JobStatus::Lost { .. }) => match bash {
                    Some((session, _)) => self.answer_bash(call, session, info),
                    None => {
                        let outcome = self.finished(info);
                        self.deliver(call, outcome);
                    }
                },
                _ => self.deliver(call, Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() }),
            },
            CallRecord { job: None, cancelled: true, .. } => self.deliver(call, Outcome::Failed { message: CANCELLED.into() }),
            CallRecord { job: None, .. } => self.deliver(call, Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() }),
        }
    }

    /// Holds a call's result until it is acknowledged, and sends it to its laptop if connected. One
    /// too large for a frame is a failure instead, or it would end the connection each time it is sent.
    fn deliver(&mut self, call: CallId, outcome: Outcome) {
        let size = wire::encode(&outcome).len();
        let outcome = if size + RESULT_OVERHEAD > MAX_FRAME {
            log::warn!("remote: the result of call {call} takes {size} bytes, more than a frame holds");
            Outcome::Failed { message: TOO_LARGE.into() }
        } else {
            outcome
        };
        if let Err(err) = self.store.finish_call(call, &outcome, self.config.clock.now()) {
            log::error!("remote: couldn't keep the result of call {call}: {err}");
        }
        self.send_result(call, outcome);
    }

    fn send_result(&mut self, call: CallId, outcome: Outcome) {
        let Some(laptop) = self.owners.get(&call) else { return };
        let Some(key) = self.laptops.get(laptop).copied() else { return };
        let ended = self.ended_since(&outcome);
        if let Some(client) = self.clients.get_mut(&key) {
            client.send_result(call, outcome, ended);
        }
    }

    fn ack(&mut self, calls: &[CallId]) {
        if let Err(err) = self.store.ack(calls) {
            log::error!("remote: couldn't forget acknowledged results: {err}");
        }
        for call in calls {
            self.owners.remove(call);
            for client in self.clients.values_mut() {
                client.sent.remove(call);
            }
        }
    }

    fn job_ended(&mut self, mut info: JobInfo) {
        self.running.remove(&info.id);
        // A Bash call's timeout may have moved it to the background as it ended.
        if let Some(stored) = self.store.job(info.id) {
            info.foreground = stored.foreground;
        }
        if let Some(wait) = self.bash.remove(&info.id) {
            self.answer_bash(wait.call, wait.session, info.clone());
        }
        // A job moved to the background leaves the session's folder alone: the folder it recorded goes.
        if self.moved.remove(&info.id).is_some() {
            let job_cwd_file = self.job_cwd_file(info.id);
            tokio::task::spawn_blocking(move || {
                if let Err(err) = std::fs::remove_file(&job_cwd_file) && err.kind() != io::ErrorKind::NotFound {
                    log::warn!("remote: couldn't remove {}: {err}", job_cwd_file.display());
                }
            });
        }
        for wait in self.output_waits.remove(&info.id).unwrap_or_default() {
            self.answer_output(wait.call, wait.session, info.id, Some(info.clone()));
        }
        for client in self.clients.values() {
            let _ = client.out.send(Out::Ended(info.clone()));
        }
        if let Some(call) = self.foreground.remove(&info.id) {
            let outcome = match info.status {
                JobStatus::Lost { .. } => Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() },
                _ => self.finished(info),
            };
            self.deliver(call, outcome);
        }
        // Jobs end often, one per command; sweeping after each would read every log's size each time.
        if self.sweep_at.is_none() {
            let now = self.config.clock.now();
            self.sweep_at = Some((now.div_euclid(HOUR_MS) + 1) * HOUR_MS);
        }
    }

    /// Answers a call on one of tokio's blocking threads: `answer` gives the outcome, and for a
    /// JobOutput call how far it read.
    fn off_task(&mut self, call: CallId, answer: impl FnOnce() -> (Outcome, Option<ReadTo>) + Send + 'static) {
        self.pending.insert(call);
        let events = self.events.clone();
        tokio::task::spawn_blocking(move || {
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

    fn tool(&mut self, call: CallId, session: Id, dir: String, name: &str, input: &str) {
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let input: serde_json::Value = match serde_json::from_str(input) {
            Ok(input) => input,
            Err(err) => return self.deliver(call, done(ToolOutput::error(format!("<tool_use_error>The tool's input isn't JSON: {err}</tool_use_error>")))),
        };
        if name == "Bash" {
            return self.start_bash(call, session, dir, &input);
        }
        if name == "Screenshot" {
            return self.screenshot(call, &dir, &input);
        }
        if let Some(job_call) = bash::job_call(name, &input) {
            return match job_call {
                Ok(job_call) => self.job_tool(call, session, &dir, job_call),
                Err(out) => self.deliver(call, done(out)),
            };
        }
        // Noted before it runs: one sent again after a restart isn't run twice.
        if let Err(err) = self.store.note_call(call, self.config.clock.now()) {
            log::error!("remote: couldn't note call {call}: {err}");
        }
        let (records, name) = (self.records.clone(), name.to_owned());
        self.off_task(call, move || {
            let ctx = ToolContext { session, dir: Path::new(&dir), records: &records };
            // Claude Code's words for a tool it doesn't have.
            let out = run_file_tool(&name, &input, &ctx).unwrap_or_else(|| ToolOutput::error(format!("<tool_use_error>Error: No such tool available: {name}</tool_use_error>")));
            (done(out), None)
        });
    }

    /// The file keeping a tool session's shell folder.
    fn cwd_file(&self, session: Id) -> std::path::PathBuf {
        self.config.paths.remote_shells().join(format!("{session}.cwd"))
    }

    /// The file a foreground Bash job records its final folder in, for its call to carry over.
    fn job_cwd_file(&self, job: JobId) -> std::path::PathBuf {
        self.config.paths.remote_shells().join(format!("{job}.cwd"))
    }

    fn log_of(&self, job: JobId) -> std::path::PathBuf {
        self.config.paths.job_logs().join(format!("{job}.log"))
    }

    /// A Bash call is a job: a background one is answered at once, a foreground one when it ends
    /// or at its timeout.
    fn start_bash(&mut self, call: CallId, session: Id, dir: String, input: &serde_json::Value) {
        let failed = |message: String| Outcome::Done(Reply::Tool(ToolOutput::error(message)));
        let bash = match bash::parse(input) {
            Ok(bash) => bash,
            Err(out) => return self.deliver(call, Outcome::Done(Reply::Tool(out))),
        };
        let shells = self.config.paths.remote_shells();
        if let Err(err) = ensure_private_dir(&shells) {
            return self.deliver(call, failed(format!("Couldn't keep the shell's folder in {}: {err}", shells.display())));
        }
        let (id, cwd_file) = (Id::new(), self.cwd_file(session));
        let runs = if bash.background {
            bash::wrap_background(&bash.command, &cwd_file, &dir)
        } else {
            bash::wrap(&bash.command, &cwd_file, &self.job_cwd_file(id), &dir)
        };
        let (env, unset) = self.screen(&dir).map(Screen::job_env).unwrap_or_default();
        // Where the session's shell is: Show me starts the command again there. A small file, read
        // as the script will.
        let cwd = std::fs::read_to_string(&cwd_file).ok().and_then(|text| text.lines().next().map(str::to_owned)).filter(|cwd| !cwd.is_empty() && *cwd != dir);
        let script = Script { id, command: &bash.command, runs: &runs, cwd: cwd.as_deref(), env: &env, unset: &unset };
        let info = match self.jobs.start_script(&dir, script, &bash.label, Some(session), !bash.background, Some(call)) {
            Ok(info) => info,
            Err(message) => return self.deliver(call, failed(message)),
        };
        self.running.insert(info.id);
        if bash.background {
            self.deliver(call, Outcome::Done(Reply::Tool(bash::background_started(&info))));
        } else {
            self.wait_for_bash(call, session, info.id, bash.timeout);
        }
    }

    /// The invisible screen of the project in `dir`, made (its sockets bound) if it has none; `None`
    /// if this machine has none, or it couldn't be made.
    fn screen(&mut self, dir: &str) -> Option<&Screen> {
        let config = self.config.screens.as_ref()?;
        if !self.screens.contains_key(dir) {
            let screen = Screen::open(config).inspect_err(|err| log::warn!("remote: couldn't make an invisible screen for {dir}: {err}")).ok()?;
            log::info!("remote: the invisible screen of {dir} is {} ({})", screen.name(), screen.display().unwrap_or_else(|| "no X display".into()));
            self.screens.insert(dir.to_owned(), ScreenSlot { waiting: None, running: None, retry: None, started: None, quick_ends: 0, screen });
            self.wait_for_app(dir);
        }
        self.screens.get(dir).map(|slot| &slot.screen)
    }

    /// Watches the screen of `dir` for an app connecting while its KWin isn't running.
    fn wait_for_app(&mut self, dir: &str) {
        let events = self.events.clone();
        let Some(slot) = self.screens.get_mut(dir) else { return };
        match slot.screen.wanted() {
            Ok(wanted) => {
                let dir = dir.to_owned();
                slot.waiting = Some(AbortOnDrop(spawn_local(async move {
                    wanted.await;
                    let _ = events.send(Event::ScreenWanted { dir });
                })));
            }
            Err(err) => log::warn!("remote: can't watch the invisible screen of {dir}, so nothing will start it: {err}"),
        }
    }

    /// An app wants the screen of `dir`: its KWin starts and takes the app's connection. If it
    /// can't start, the apps waiting are turned away.
    fn start_screen(&mut self, dir: &str) {
        let (Some(config), Some(slot)) = (self.config.screens.as_ref(), self.screens.get_mut(dir)) else { return };
        slot.waiting = None;
        match slot.screen.start(config) {
            Ok(mut child) => {
                slot.started = Some(Instant::now());
                let (events, dir) = (self.events.clone(), dir.to_owned());
                slot.running = Some(AbortOnDrop(spawn_local(async move {
                    let _ = child.wait().await;
                    let _ = events.send(Event::ScreenEnded { dir });
                })));
            }
            Err(err) => {
                log::error!("remote: the invisible screen of {dir} couldn't start: {err}");
                slot.screen.refuse_waiting();
                self.wait_for_app(dir);
            }
        }
    }

    /// The KWin of the screen of `dir` ended: what is left of its session is killed, and the next
    /// app to connect starts it again. One that ended at once didn't take the connection waiting
    /// for it, which would start it again at once, and again: the apps waiting are turned away,
    /// and the next one is waited for after a pause that doubles each time, up to a minute.
    fn screen_ended(&mut self, dir: &str) {
        let Some(slot) = self.screens.get_mut(dir) else { return };
        slot.running = None;
        let ran = slot.started.take().map(|started| started.elapsed());
        log::warn!("remote: the invisible screen {} of {dir} ended after {:.1} s; its log ends:\n{}", slot.screen.name(), ran.unwrap_or_default().as_secs_f32(), slot.screen.log_tail());
        if let Some(session) = slot.screen.ended() {
            tokio::task::spawn_blocking(move || screen::kill_session(session));
        }
        if ran.is_some_and(|ran| ran >= QUICK_END) {
            slot.quick_ends = 0;
            return self.wait_for_app(dir);
        }
        slot.quick_ends += 1;
        slot.screen.refuse_waiting();
        let pause = Duration::from_secs(1 << (slot.quick_ends - 1).min(6)).min(MAX_SCREEN_PAUSE);
        log::warn!("remote: the invisible screen of {dir} ended at once, so the apps waiting were turned away; the next is waited for in {} s", pause.as_secs());
        let retry = self.after(pause, Event::ScreenRetry { dir: dir.to_owned() });
        if let Some(slot) = self.screens.get_mut(dir) {
            slot.retry = Some(retry);
        }
    }

    /// A Screenshot call: a picture of the invisible screen of the project in `dir`, taken off the
    /// task; with no screen on this machine, of its desktop.
    fn screenshot(&mut self, call: CallId, dir: &str, input: &serde_json::Value) {
        use crate::machine::tools::screenshot as answer;
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let shot = match answer::parse(input) {
            Ok(shot) => shot,
            Err(out) => return self.deliver(call, done(out)),
        };
        let (spectacle, out) = (self.config.spectacle.clone(), self.config.paths.runtime_dir.join("screens").join(format!("shot-{}.png", Id::new())));
        let kept = self.config.paths.data_dir.join("screenshots");
        let desktop_home = self.config.paths.runtime_dir.join("screens").join("desktop.home");
        let (env, what) = match self.config.screens.clone() {
            Some(config) => {
                let Some(screen) = self.screen(dir) else {
                    return self.deliver(call, done(ToolOutput::error("Kapelle couldn't make an invisible screen for this project on the PC; its service's log says why.")));
                };
                let (name, display) = (screen.name().to_owned(), screen.display());
                if !screen.is_running() {
                    return self.deliver(call, done(answer::nothing_yet(&name, display.as_deref())));
                }
                (Some(screen.shot_source()), answer::of_screen(&name, display.as_deref(), config.width, config.height))
            }
            None => {
                let missing = self.config.screen_support.missing();
                let desktop = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|var| std::env::var_os(var).is_some_and(|value| !value.is_empty()));
                if !desktop {
                    return self.deliver(call, done(answer::no_screen(&missing)));
                }
                (None, answer::of_desktop(&missing))
            }
        };
        self.off_task(call, move || {
            let env = match env {
                // KWin may have only just started.
                Some(source) => match source.env(Duration::from_secs(10)) {
                    Some(env) => env,
                    None => return (done(ToolOutput::error("The invisible screen is still starting; try again in a moment.")), None),
                },
                None => match ShotEnv::desktop(&desktop_home) {
                    Ok(env) => env,
                    Err(err) => return (done(ToolOutput::error(format!("Couldn't make {}: {err}", desktop_home.display()))), None),
                },
            };
            if let Some(folder) = out.parent()
                && let Err(err) = ensure_private_dir(folder)
            {
                return (done(ToolOutput::error(format!("Couldn't make {}: {err}", folder.display()))), None);
            }
            let out = match screen::screenshot(&spectacle, &env, shot, &out) {
                Ok(png) => {
                    // Kept, for the user to open from the chat (and the agent to read again).
                    let what = match answer::keep(&kept, &png) {
                        Ok(path) => format!("{what} {}", answer::kept_as(&path)),
                        Err(err) => {
                            log::warn!("remote: couldn't keep a screenshot in {}: {err}", kept.display());
                            what
                        }
                    };
                    answer::taken(png, shot, &what)
                }
                Err(message) => ToolOutput::error(message),
            };
            (done(out), None)
        });
    }

    fn wait_for_bash(&mut self, call: CallId, session: Id, job: JobId, timeout: Duration) {
        self.pending.insert(call);
        let deadline = self.after(timeout, Event::BashTimeout { job });
        self.bash.insert(job, BashWait { call, session, timeout, _deadline: deadline });
    }

    /// A foreground Bash call's answer, from its job's log, once the job has ended.
    fn answer_bash(&mut self, call: CallId, session: Id, info: JobInfo) {
        let (log, cwd_file, job_cwd_file) = (self.log_of(info.id), self.cwd_file(session), self.job_cwd_file(info.id));
        self.off_task(call, move || (Outcome::Done(Reply::Tool(bash::finished(&info, &log, &cwd_file, &job_cwd_file))), None));
    }

    /// A foreground Bash call still running at its timeout: its job goes on in the background, for
    /// `background_limit` at most, and the call is answered with what it wrote so far.
    fn bash_timed_out(&mut self, job: JobId) {
        let Some(wait) = self.bash.remove(&job) else { return };
        self.jobs.to_background(job);
        let limit = self.config.background_limit;
        let deadline = self.after(limit, Event::BackgroundLimit { job });
        self.moved.insert(job, deadline);
        let (log, info) = (self.log_of(job), self.store.job(job));
        self.off_task(wait.call, move || (Outcome::Done(Reply::Tool(bash::moved_to_background(&log, wait.timeout, limit, job, info.as_ref()))), None));
    }

    fn job_tool(&mut self, call: CallId, session: Id, dir: &str, job_call: JobCall) {
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let known = |job: Result<JobId, String>| match job {
            Ok(job) => self.store.job(job).ok_or_else(|| bash::no_job(&job.to_string())),
            Err(given) => Err(bash::no_job(&given)),
        };
        match job_call {
            JobCall::Output { job, wait } => {
                let info = match known(job) {
                    Ok(info) => info,
                    Err(out) => return self.deliver(call, done(out)),
                };
                match wait {
                    Some(wait) if self.running.contains(&info.id) => {
                        self.pending.insert(call);
                        let deadline = self.after(wait, Event::OutputTimeout { job: info.id, call });
                        self.output_waits.entry(info.id).or_default().push(OutputWait { call, session, _deadline: deadline });
                    }
                    _ => self.answer_output(call, session, info.id, Some(info)),
                }
            }
            // The answer says how the job stood: the laptop learns that the agent knows of its end.
            JobCall::Stop { job } => {
                let out = match known(job) {
                    Ok(info) if self.running.contains(&info.id) => {
                        self.jobs.stop(info.id);
                        ToolOutput { job_info: Some(Box::new(info.clone())), ..bash::stopped(info.id) }
                    }
                    Ok(info) => ToolOutput { job_info: Some(Box::new(info.clone())), ..bash::already_ended(info.id, &info.status) },
                    Err(out) => out,
                };
                self.deliver(call, done(out));
            }
            JobCall::List => {
                let jobs = self.jobs_in(dir);
                self.deliver(call, done(bash::jobs_list(dir, &jobs)));
            }
        }
    }

    /// A JobOutput answer: the job's output since `session` last read it, and the job as it stands
    /// (`info`; running if it isn't known), which tells the laptop when the agent learns of its end.
    fn answer_output(&mut self, call: CallId, session: Id, job: JobId, info: Option<JobInfo>) {
        let from = self.read_to.get(&(session, job)).copied().unwrap_or(0);
        let log = self.log_of(job);
        self.off_task(call, move || {
            let status = info.as_ref().map_or(JobStatus::Running, |info| info.status.clone());
            let (out, to) = bash::job_output(&log, from, &status, job);
            let out = ToolOutput { job_info: info.map(Box::new), ..out };
            (Outcome::Done(Reply::Tool(out)), Some(ReadTo { session, job, to }))
        });
    }

    /// The jobs of the project in `dir`, newest first, `bash::JOBS_LISTED` at most: the background
    /// ones and every running one, a foreground call's among them (another session may be waiting on
    /// it). A foreground call that ended was a call, not a job: its output was its answer.
    fn jobs_in(&self, dir: &str) -> Vec<JobInfo> {
        let mut found = Vec::new();
        for page in 0.. {
            let (jobs, more) = self.store.jobs_page(None, page);
            found.extend(jobs.into_iter().filter(|job| job.dir == dir && (!job.foreground || self.running.contains(&job.id))));
            if !more || found.len() >= bash::JOBS_LISTED {
                break;
            }
        }
        found.truncate(bash::JOBS_LISTED);
        found
    }

    fn sweep_if_due(&mut self) {
        let now = self.config.clock.now();
        if self.sweep_at.is_none_or(|at| now < at) {
            return;
        }
        self.sweep_at = None;
        if let Err(err) = self.store.sweep(now, &self.config.paths.job_logs(), self.config.keep_days, self.config.max_log_bytes) {
            log::error!("remote: couldn't let go of old jobs and results: {err}");
        }
    }

    /// A foreground call's result: how its job ended, and the end of its output.
    fn finished(&self, job: JobInfo) -> Outcome {
        let tail = match self.jobs.read(job.id, job.output_bytes.saturating_sub(TAIL), TAIL as u32) {
            Ok((bytes, ..)) => bytes,
            Err(err) => {
                log::warn!("remote: no output of job {} to send with its end: {err}", job.id);
                Vec::new()
            }
        };
        Outcome::Done(Reply::JobFinished { job, tail: tail.into() })
    }

    /// The jobs, with what running ones have written so far.
    fn list_jobs(&self, ended_since: Option<Ts>, page: u32) -> (Vec<JobInfo>, bool) {
        let (mut jobs, more) = self.store.jobs_page(ended_since, page);
        for job in jobs.iter_mut().filter(|job| job.status == JobStatus::Running) {
            job.output_bytes = std::fs::metadata(self.config.paths.job_logs().join(format!("{}.log", job.id))).map_or(0, |meta| meta.len());
        }
        (jobs, more)
    }
}

impl Client {
    /// Sends a result once per connection, and after it `ended`, the end of the job it names.
    fn send_result(&mut self, call: CallId, outcome: Outcome, ended: Option<JobInfo>) {
        if self.sent.insert(call) {
            let _ = self.out.send(Out::Send(ToLaptop::Result { call, outcome }));
            if let Some(info) = ended {
                let _ = self.out.send(Out::Ended(info));
            }
        }
    }
}

/// A connection: hello both ways, within `hello_wait`, then a task reading while this one writes.
/// One that says nothing is closed, or it would keep the service from ever quitting.
async fn connection(key: u64, stream: UnixStream, ours: Hello, hello_wait: Duration, events: UnboundedSender<Event>) {
    let (mut reader, mut writer) = stream.into_split();
    let laptop = timeout(hello_wait, handshake(&mut reader, &mut writer, &ours)).await.unwrap_or_else(|_| {
        log::info!("remote: a connection said no hello in time, so it is closed");
        None
    });
    if let Some(laptop) = laptop {
        let (out, outgoing) = unbounded_channel();
        let _ = events.send(Event::Hello { key, laptop, out });
        let _reading = AbortOnDrop(spawn_local(read_messages(key, laptop, reader, events.clone())));
        write_messages(writer, outgoing).await;
    }
    let _ = events.send(Event::Gone { key });
}

/// Reads the laptop's hello and answers with ours; the laptop's machine id if the protocols match.
async fn handshake(reader: &mut OwnedReadHalf, writer: &mut OwnedWriteHalf, ours: &Hello) -> Option<Id> {
    let body = match read_frame(reader).await {
        Ok(Some(body)) => body,
        Ok(None) => return None,
        Err(err) => {
            log::debug!("remote: a connection broke before its hello: {err}");
            return None;
        }
    };
    let theirs = match wire::decode::<Hello>(&body) {
        Ok(Decoded::Message(hello)) => hello,
        Ok(Decoded::Skipped) | Err(_) => {
            log::warn!("remote: a connection didn't start with a hello, so it is closed");
            return None;
        }
    };
    log::debug!("remote: from laptop: {}", describe(&theirs));
    log::debug!("remote: to laptop: {}", describe(ours));
    if let Err(err) = write_frame(writer, &wire::encode(ours)).await {
        log::debug!("remote: a connection broke during its hello: {err}");
        return None;
    }
    if theirs.protocol != PROTOCOL_VERSION {
        log::info!("remote: Kapelle {} speaks protocol {}, this one {PROTOCOL_VERSION}; its connection is closed", theirs.kapelle, theirs.protocol);
        return None;
    }
    Some(theirs.machine)
}

/// Hands each message from the laptop to the service until the connection ends.
async fn read_messages(key: u64, laptop: Id, mut reader: OwnedReadHalf, events: UnboundedSender<Event>) {
    loop {
        let body = match read_frame(&mut reader).await {
            Ok(Some(body)) => body,
            Ok(None) => break,
            Err(err) => {
                log::debug!("remote: a connection broke: {err}");
                break;
            }
        };
        match wire::decode::<ToPc>(&body) {
            Ok(Decoded::Message(msg)) => {
                log::debug!("remote: from laptop: {}", describe(&msg));
                let _ = events.send(Event::Message { key, laptop, msg });
            }
            Ok(Decoded::Skipped) => {
                if let Some(call) = wire::skipped_call(&body) {
                    let _ = events.send(Event::Unknown { laptop, call });
                }
            }
            Err(err) => {
                log::warn!("remote: a message from the laptop doesn't decode, so its connection is closed: {err}");
                break;
            }
        }
    }
    let _ = events.send(Event::Gone { key });
}

/// A job's output on its way to one connection.
struct Watching {
    output: JobOutput,
    /// The job's end, sent once all its output has been.
    ended: Option<JobInfo>,
}

/// Writes what the service sends and the output of watched jobs, until the service lets go of the
/// connection or it breaks. A job's end goes out after the last of its output.
async fn write_messages(mut writer: OwnedWriteHalf, mut outgoing: UnboundedReceiver<Out>) {
    let mut watches: HashMap<JobId, Watching> = HashMap::new();
    loop {
        let msg = tokio::select! {
            // Results first, so a long output doesn't hold them back.
            biased;
            out = outgoing.recv() => match out {
                None => return,
                Some(Out::Send(msg)) => msg,
                Some(Out::Watch { job, output, ended }) => {
                    // A job's end held for the watch this one replaces still goes out after its output.
                    let ended = ended.or_else(|| watches.remove(&job).and_then(|watching| watching.ended));
                    watches.insert(job, Watching { output, ended });
                    continue;
                }
                // Its output stops, but not the end the laptop was owed.
                Some(Out::Unwatch(job)) => match watches.remove(&job).and_then(|watching| watching.ended) {
                    Some(info) => ToLaptop::JobEnded { job: info },
                    None => continue,
                },
                Some(Out::Ended(info)) => match watches.get_mut(&info.id) {
                    Some(watching) => {
                        watching.ended = Some(info);
                        continue;
                    }
                    None => ToLaptop::JobEnded { job: info },
                },
            },
            (job, piece) = next_piece(&mut watches) => match piece {
                Some((from, bytes)) => ToLaptop::Output { job, from, bytes: bytes.into() },
                None => match watches.remove(&job).and_then(|watching| watching.ended) {
                    Some(info) => ToLaptop::JobEnded { job: info },
                    None => continue,
                },
            },
        };
        log::debug!("remote: to laptop: {}", describe(&msg));
        match write_frame(&mut writer, &wire::encode(&msg)).await {
            Ok(()) => {}
            // Too large for a frame, refused before anything was written: the connection is fine.
            Err(err) if err.kind() == io::ErrorKind::InvalidInput => log::error!("remote: a message wasn't sent: {err}"),
            Err(err) => {
                log::debug!("remote: a connection broke: {err}");
                return;
            }
        }
    }
}

/// The next piece of any watched job's output, or `None` with the job whose output has all been sent.
fn next_piece(watches: &mut HashMap<JobId, Watching>) -> impl Future<Output = (JobId, Option<(u64, Vec<u8>)>)> + '_ {
    poll_fn(move |cx| {
        for (job, watching) in watches.iter_mut() {
            if let Poll::Ready(piece) = Pin::new(&mut watching.output).poll_next(cx) {
                return Poll::Ready((*job, piece));
            }
        }
        Poll::Pending
    })
}

/// Ends a task when dropped.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn machine_status(kapelle: &str, gpus: &[String], waypipe: bool, screen: &Support) -> MachineStatus {
    let os = std::fs::read_to_string("/etc/os-release").ok().and_then(|text| pretty_name(&text)).unwrap_or_else(|| "Linux".to_owned());
    let cpus = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    let lingering = std::env::var_os("USER").is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists());
    MachineStatus { kapelle: kapelle.to_owned(), os, cpus, lingering, gpus: gpus.to_vec(), waypipe: Some(waypipe), screen: Some(screen.usable()), screen_missing: screen.missing() }
}

/// Runs `find` on a thread of its own; what it finds goes into the cell returned, empty if it can't run.
fn find_gpus(find: Arc<dyn Fn() -> Vec<String> + Send + Sync>) -> Arc<OnceLock<Vec<String>>> {
    let gpus = Arc::new(OnceLock::new());
    let found = gpus.clone();
    let spawned = std::thread::Builder::new().name("gpu-names".into()).spawn(move || {
        let names = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| find())).unwrap_or_default();
        let _ = found.set(names);
    });
    if let Err(err) = spawned {
        log::warn!("remote: couldn't start looking for GPUs: {err}");
        let _ = gpus.set(Vec::new());
    }
    gpus
}

/// The GPUs' names, from `nvidia-smi` or else `lspci`; none if neither finds any.
fn find_gpu_names() -> Vec<String> {
    run_for_five_seconds("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"])
        .map(|text| nvidia_names(&text))
        .filter(|names| !names.is_empty())
        .or_else(|| run_for_five_seconds("lspci", &["-mm"]).map(|text| lspci_gpus(&text)))
        .unwrap_or_default()
}

/// A program's output if it succeeds within 5 s; past that it is killed.
fn run_for_five_seconds(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let mut bytes = Vec::new();
        if stdout.read_to_end(&mut bytes).is_ok() {
            text = String::from_utf8_lossy(&bytes).into_owned();
        }
        let _ = sender.send(text);
    });
    match receiver.recv_timeout(Duration::from_secs(5)) {
        Ok(text) => child.wait().ok()?.success().then_some(text),
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// The lines of `nvidia-smi --query-gpu=name --format=csv,noheader`.
fn nvidia_names(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

/// The device names of the display controllers in `lspci -mm`: each line is
/// `slot "class" "vendor" "device" ...`, with quoted fields.
fn lspci_gpus(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('"').skip(1).step_by(2);
            let class = fields.next()?;
            let _vendor = fields.next()?;
            let device = fields.next()?;
            (class.starts_with("VGA") || class.starts_with("3D") || class.starts_with("Display")).then(|| device.to_owned())
        })
        .collect()
}

/// `PRETTY_NAME` from an os-release file.
fn pretty_name(os_release: &str) -> Option<String> {
    let value = os_release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="))?.trim();
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_os_is_its_pretty_name() {
        assert_eq!(pretty_name("NAME=\"Fedora Linux\"\nPRETTY_NAME=\"Fedora Linux 43 (KDE Plasma)\"\n"), Some("Fedora Linux 43 (KDE Plasma)".into()));
        assert_eq!(pretty_name("PRETTY_NAME=Arch Linux\n"), Some("Arch Linux".into()));
        assert_eq!(pretty_name("NAME=x\n"), None);
    }

    #[test]
    fn gpus_are_read_from_either_tool() {
        assert_eq!(nvidia_names("NVIDIA GeForce RTX 4090\nNVIDIA GeForce RTX 3080\n\n"), ["NVIDIA GeForce RTX 4090", "NVIDIA GeForce RTX 3080"]);
        let lspci = "00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"UHD Graphics 630\" -r02 \"Dell\" \"0a\"\n01:00.0 \"3D controller\" \"NVIDIA Corporation\" \"GA102 [RTX 3090]\" -ra1 \"x\" \"y\"\n00:1f.3 \"Audio device\" \"Intel\" \"Smart Sound\" \"a\" \"b\"\n";
        assert_eq!(lspci_gpus(lspci), ["UHD Graphics 630", "GA102 [RTX 3090]"]);
    }
}
