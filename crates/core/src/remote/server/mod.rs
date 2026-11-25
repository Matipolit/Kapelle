//! What runs on the other machine: the service that owns jobs and the results it holds. It listens
//! on a Unix socket in the profile's runtime folder, for the relay ssh starts, and quits once it has
//! had no connection and no running job for a while.
//!
//! All its state lives on one task. Each connection has a task that writes to it and one that reads
//! from it, and they talk to the state's task by channel. Nothing wakes the service but a message, a
//! job's end, SIGTERM, the idle deadline or the sweep's.

pub mod jobs;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::future::{Future, poll_fn};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use futures_core::Stream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::{AbortHandle, JoinHandle, LocalSet, spawn_local};
use tokio::time::{Instant, sleep, sleep_until};

use crate::config::{Paths, ensure_private_dir};
use crate::model::{Id, Ts};
use crate::remote::{MAX_FRAME, PROTOCOL_VERSION};
use crate::remote::decode::describe;
use crate::remote::frame::{read_frame, write_frame};
use crate::remote::wire::{self, CallId, Decoded, Hello, JobId, JobInfo, JobStatus, MachineStatus, Outcome, Reply, Request, ToLaptop, ToPc};
use crate::service::{Clock, SystemClock};
use jobs::{JobOutput, Jobs};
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
}

impl ServerConfig {
    /// Quits after 30 idle minutes; keeps 7 days and 1 GiB of logs.
    pub fn new(paths: Paths, machine: Id) -> ServerConfig {
        ServerConfig {
            paths,
            machine,
            kapelle: env!("CARGO_PKG_VERSION").to_owned(),
            clock: Arc::new(SystemClock),
            idle_quit: Duration::from_secs(30 * 60),
            keep_days: 7,
            max_log_bytes: 1 << 30,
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
    ensure_private_dir(&paths.runtime_dir)?;
    let _lock = lock(&paths.remote_lock())?;
    let store = Rc::new(JobStore::open(&paths.remote_database()).map_err(|err| ServeError::Store(err.to_string()))?);
    let (ended_sender, ended) = unbounded_channel();
    let mut jobs = Jobs::new(store.clone(), paths.job_logs(), config.clock.clone(), ended_sender);
    find_gpus();
    jobs.adopt_on_start();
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
        idle_since: None,
        sweep_at: None,
    };
    server.note_idle();
    server.run(listener, events, ended, terminate).await;
    // The lock is still held, so this socket is this service's.
    if let Err(err) = std::fs::remove_file(&socket) {
        log::warn!("remote: couldn't remove {}: {err}", socket.display());
    }
    Ok(())
}

/// Takes the profile's lock, which is held while the returned file is open.
fn lock(path: &Path) -> Result<File, ServeError> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(path)?;
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let err = io::Error::last_os_error();
        return Err(if err.raw_os_error() == Some(libc::EWOULDBLOCK) { ServeError::AlreadyRunning } else { ServeError::Io(err) });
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
    /// Since when there has been no connection and no running job.
    idle_since: Option<Instant>,
    /// When to let go of old jobs and results next, by the clock: the whole hour after the first
    /// job end since the last sweep.
    sweep_at: Option<Ts>,
}

impl Server {
    async fn run(&mut self, listener: UnixListener, mut events: UnboundedReceiver<Event>, mut ended: UnboundedReceiver<JobInfo>, mut terminate: Signal) {
        loop {
            let deadline = self.idle_since.map(|since| since + self.config.idle_quit);
            // Computed again on each wake-up, so a clock that moved is followed.
            let sweep_in = self.sweep_at.map(|at| Duration::from_millis(u64::try_from(at - self.config.clock.now()).unwrap_or(0)));
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => self.accept(stream),
                    Err(err) => log::warn!("remote: couldn't take a connection: {err}"),
                },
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
        let task = spawn_local(connection(key, stream, self.hello.clone(), self.events.clone()));
        self.connections.insert(key, task.abort_handle());
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Hello { key, laptop, out } => self.hello(key, laptop, out),
            Event::Message { key, laptop, msg } => self.message(key, laptop, msg),
            Event::Unknown { laptop, call } => {
                self.owners.insert(call, laptop);
                match self.store.call(call) {
                    Some(record) => self.call_again(call, record),
                    None => {
                        let message = format!("The Kapelle on this PC is {} and doesn't know this request; update it.", self.config.kapelle);
                        self.deliver(call, Outcome::Failed { message });
                    }
                }
            }
            Event::Gone { key } => self.close(key),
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
                client.send_result(call, outcome);
            }
        }
        self.clients.insert(key, client);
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
        if let Some(record) = self.store.call(call) {
            return self.call_again(call, record);
        }
        let outcome = match request {
            Request::Ping => Outcome::Done(Reply::Pong),
            Request::Status => Outcome::Done(Reply::Status(machine_status(&self.config.kapelle))),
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
            // Answered by the tools' handlers, which come later.
            Request::Tool { .. } | Request::ProjectContext { .. } | Request::ListDir { .. } => Outcome::Failed { message: "Not supported yet.".into() },
            Request::ReadOutput { job, from, max } => match self.jobs.read(job, from, max) {
                Ok((bytes, ended)) => Outcome::Done(Reply::Output { from, bytes: bytes.into(), ended }),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    Outcome::Failed { message: "The PC no longer has this job's output (finished jobs' output is kept 7 days, and 1 GB of it at most).".into() }
                }
                Err(err) => Outcome::Failed { message: format!("Couldn't read the job's output on the PC: {err}") },
            },
        };
        self.deliver(call, outcome);
    }

    /// Stops a foreground call's job; background jobs are stopped by StopJob alone. A call not seen
    /// yet is remembered, and answered `Cancelled.` when it comes, without running.
    fn cancel(&mut self, call: CallId) {
        // A foreground call waiting here is stopped whatever the store says, or can't say.
        let waiting = self.foreground.iter().find(|(_, waiting)| **waiting == call).map(|(job, _)| *job);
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

    /// A call this service has seen before is never run again.
    fn call_again(&mut self, call: CallId, record: CallRecord) {
        match record {
            CallRecord { result: Some(outcome), .. } => self.send_result(call, outcome),
            // Its result has gone; its id is kept longer, so it isn't run again.
            CallRecord { expired: true, .. } => self.send_result(call, Outcome::Expired),
            // A foreground call whose job still runs, maybe from before a restart: answered when it ends.
            CallRecord { job: Some(job), result: None, .. } if self.running.contains(&job) => {
                self.foreground.insert(job, call);
            }
            CallRecord { job: Some(job), result: None, .. } => {
                let outcome = match self.store.job(job) {
                    Some(info) if !matches!(info.status, JobStatus::Running | JobStatus::Lost { .. }) => self.finished(info),
                    _ => Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() },
                };
                self.deliver(call, outcome);
            }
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
        let Some(key) = self.laptops.get(laptop) else { return };
        if let Some(client) = self.clients.get_mut(key) {
            client.send_result(call, outcome);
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

    fn job_ended(&mut self, info: JobInfo) {
        self.running.remove(&info.id);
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
            Ok((bytes, _)) => bytes,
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
    fn send_result(&mut self, call: CallId, outcome: Outcome) {
        if self.sent.insert(call) {
            let _ = self.out.send(Out::Send(ToLaptop::Result { call, outcome }));
        }
    }
}

/// A connection: hello both ways, then a task reading while this one writes.
async fn connection(key: u64, stream: UnixStream, ours: Hello, events: UnboundedSender<Event>) {
    let (mut reader, mut writer) = stream.into_split();
    if let Some(laptop) = handshake(&mut reader, &mut writer, &ours).await {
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

fn machine_status(kapelle: &str) -> MachineStatus {
    let os = std::fs::read_to_string("/etc/os-release").ok().and_then(|text| pretty_name(&text)).unwrap_or_else(|| "Linux".to_owned());
    let cpus = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    let lingering = std::env::var_os("USER").is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists());
    MachineStatus { kapelle: kapelle.to_owned(), os, cpus, lingering, gpus: gpus() }
}

static GPUS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Starts looking for the GPUs' names on a thread of its own (once per process); `gpus` has them when it's done.
fn find_gpus() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("gpu-names".into()).spawn(|| {
            let names = run_for_five_seconds("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"])
                .map(|text| nvidia_names(&text))
                .filter(|names| !names.is_empty())
                .or_else(|| run_for_five_seconds("lspci", &["-mm"]).map(|text| lspci_gpus(&text)))
                .unwrap_or_default();
            let _ = GPUS.set(names);
        });
        if let Err(err) = spawned {
            log::warn!("remote: couldn't start looking for GPUs: {err}");
        }
    });
}

/// The GPUs' names if they are found already, else none.
fn gpus() -> Vec<String> {
    GPUS.get().cloned().unwrap_or_default()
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
