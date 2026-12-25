//! The laptop's end of the link to the Kapelle service on another machine: it reaches the service
//! (through ssh), says hello, and keeps calls, their results and watched output going across lost
//! connections. A call waits for its result however often the connection drops and comes back,
//! but for one holding a secret: that is written once, on the connection there is, and fails with
//! the connection rather than be sent again, so the value is never kept for later.
//!
//! All its state lives on one task. Nothing wakes it but a handle's order, a frame from the PC, the
//! end of a dial, or the time of the next reconnect.

use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::future::{Future, pending};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, ReadBuf};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, Sleep, sleep, sleep_until, timeout};

use crate::model::{Id, Ts};
use crate::machine::{CALL_ID_DAYS, MAX_FRAME, PROTOCOL_VERSION};
use crate::machine::wire::describe::describe;
use crate::machine::frame::{read_frame, write_frame};
use crate::machine::wire::{self, CallId, Decoded, Hello, Outcome, Request, ToLaptop, ToPc};
use crate::machine::job::{JobId, JobInfo};
use crate::clock::{Clock, SystemClock};

/// The answer to a call whose result the PC no longer has (`Outcome::Expired`), or which waited
/// longer than the PC remembers calls.
pub const RESULT_GONE: &str = "The PC no longer has this result (kept 7 days).";
/// The answer to a call too large for a frame.
pub const TOO_LARGE: &str = "The request was too large to send.";
/// The waits, in seconds, before each reconnect after a failure; after the last, `LAST_WAIT`.
const WAITS: [u64; 6] = [1, 2, 4, 8, 16, 32];
const LAST_WAIT: u64 = 60;
const DAY_MS: Ts = 86_400_000;
/// How many of ssh's last lines of stderr say why a connection ended.
const STDERR_LINES: usize = 5;
/// How long the end of ssh's output waits for the rest of its stderr.
const STDERR_GRACE: Duration = Duration::from_millis(500);
/// How many frames from the PC wait for the link's task.
const FRAMES_QUEUED: usize = 16;

/// A byte stream each way to the PC's service.
pub type Streams = (Box<dyn AsyncRead + Unpin + Send>, Box<dyn AsyncWrite + Unpin + Send>);

/// A way to reach the PC's service.
pub trait Dial: Send + Sync {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>>;
}

/// Reaches the service by running `kapelle --serve` on the PC through ssh.
pub struct SshDial {
    /// The program that runs ssh.
    ssh_command: String,
    /// What ssh is given to reach the PC.
    destination: String,
    /// The profile on the PC.
    profile: String,
}

impl SshDial {
    /// Refuses what would reach ssh or the PC's shell as more than it is: ssh joins the command for
    /// the PC into one line its shell reads, so the profile must be a plain word, and a destination
    /// starting with `-` would be one of ssh's options.
    pub fn new(ssh_command: &str, destination: &str, profile: &str) -> Result<SshDial, String> {
        if profile.is_empty() || !profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("A profile used on another computer is named with letters A to Z, digits, - and _ only; \"{profile}\" isn't."));
        }
        if destination.is_empty() || destination.starts_with('-') {
            return Err(format!("\"{destination}\" isn't an ssh destination: it is a host name or an alias from ~/.ssh/config, and can't start with -."));
        }
        Ok(SshDial { ssh_command: ssh_command.to_owned(), destination: destination.to_owned(), profile: profile.to_owned() })
    }

    /// ssh's arguments. Nothing else ever goes on its command line: what the PC runs travels inside the protocol.
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2"].iter().map(|arg| arg.to_string()).collect();
        args.extend([self.destination.clone(), "kapelle".into(), "--serve".into(), "--profile".into(), self.profile.clone()]);
        args
    }
}

impl Dial for SshDial {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        let mut command = Command::new(&self.ssh_command);
        command.args(self.args()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let program = self.ssh_command.clone();
        Box::pin(async move {
            let mut child = command.spawn().map_err(|err| start_error(&program, err))?;
            let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
                return Err(io::Error::other("ssh was started without its pipes"));
            };
            let lines = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_LINES)));
            let stderr = crate::task::spawn(keep_last_lines(stderr, lines.clone()));
            let output = SshOutput { stdout, _child: child, stderr: Some(stderr), lines, grace: None };
            Ok((Box::new(output) as Box<dyn AsyncRead + Unpin + Send>, Box::new(stdin) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

fn start_error(program: &str, err: io::Error) -> io::Error {
    let message = match err.kind() {
        io::ErrorKind::NotFound if !program.contains('/') => format!("Kapelle looked for `{program}` on PATH and didn't find it."),
        io::ErrorKind::NotFound => format!("Kapelle looked for `{program}` and didn't find it."),
        _ => format!("`{program}` couldn't be started: {err}"),
    };
    io::Error::new(err.kind(), message)
}

/// Keeps the last lines of ssh's stderr until it ends.
async fn keep_last_lines(stderr: ChildStderr, last: Arc<Mutex<VecDeque<String>>>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut last = last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.len() == STDERR_LINES {
            last.pop_front();
        }
        last.push_back(line);
    }
}

/// ssh's stdout. It owns the ssh process, so dropping it ends ssh. Where the stream ends, ssh's last
/// lines of stderr, if it wrote any, become an error, so the link can say why.
struct SshOutput {
    stdout: ChildStdout,
    _child: Child,
    /// The task reading stderr, until it is done or the grace is over.
    stderr: Option<JoinHandle<()>>,
    lines: Arc<Mutex<VecDeque<String>>>,
    grace: Option<Pin<Box<Sleep>>>,
}

impl AsyncRead for SshOutput {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.stdout).poll_read(cx, buf))?;
        if buf.filled().len() > before || buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if let Some(stderr) = &mut this.stderr {
            let grace = this.grace.get_or_insert_with(|| Box::pin(sleep(STDERR_GRACE)));
            if Pin::new(stderr).poll(cx).is_pending() && grace.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            this.stderr = None;
        }
        let lines = this.lines.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if lines.is_empty() {
            return Poll::Ready(Ok(()));
        }
        Poll::Ready(Err(io::Error::other(Vec::from(lines.clone()).join("\n"))))
    }
}

pub struct LinkConfig {
    /// The machine's name, as the person calls it.
    pub name: String,
    /// This machine's id, the same on every connection.
    pub local_machine: Id,
    /// The id the PC answered with before; a PC answering with another is refused. `None`: the
    /// first id the link meets, which it then keeps.
    pub expected: Option<Id>,
    /// This Kapelle's version.
    pub kapelle: String,
    pub clock: Arc<dyn Clock>,
    /// How long the PC keeps a result: a result taken is remembered as long, so one the PC sends
    /// again is acknowledged, not delivered twice.
    pub keep_days: u32,
    /// Where each connection's frames are written, for `kapelle --decode`.
    pub capture: Option<PathBuf>,
    /// How long a dial has to reach the PC and hear its hello before it is given up.
    pub hello_wait: Duration,
    /// How long a connection must have lasted for the waits before a reconnect to start over.
    pub healthy: Duration,
}

impl LinkConfig {
    /// This Kapelle's version, the system's clock, 7 days, captures in `KAPELLE_REMOTE_CAPTURE` if
    /// it is set, 30 s for a hello and a minute to be healthy.
    pub fn new(name: &str, local_machine: Id, expected: Option<Id>) -> LinkConfig {
        LinkConfig {
            name: name.to_owned(),
            local_machine,
            expected,
            kapelle: env!("CARGO_PKG_VERSION").to_owned(),
            clock: Arc::new(SystemClock),
            keep_days: 7,
            capture: std::env::var_os("KAPELLE_REMOTE_CAPTURE").filter(|dir| !dir.is_empty()).map(PathBuf::from),
            hello_wait: Duration::from_secs(30),
            healthy: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    Connected { machine: Id, kapelle: String },
    /// A connection was lost or couldn't be made; another is tried after a wait.
    Disconnected { reason: String },
    /// The PC can't be talked to; nothing is tried again until `reconnect_now`. `answered`: the
    /// id of the computer that answered, when it was refused for being another than before.
    Refused { message: String, answered: Option<Id> },
    /// A watched job's output from offset `from`; each byte comes once, in order.
    Output { job: JobId, from: u64, bytes: Vec<u8> },
    JobEnded { job: JobInfo },
}

/// What a handle asks of the link's task.
enum Order {
    Call { call: CallId, request: Request, reply: oneshot::Sender<Outcome> },
    Cancel(CallId),
    Fail { call: CallId, message: String },
    Watch { job: JobId, from: u64 },
    Unwatch(JobId),
    ReconnectNow,
    Reconfigure { name: String, dial: Option<Arc<dyn Dial>>, forget: bool },
}

/// Talks to a running link. The link ends when every handle is dropped.
#[derive(Clone)]
pub struct LinkHandle {
    orders: UnboundedSender<Order>,
}

impl LinkHandle {
    /// Makes a call; the receiver gets its outcome, which waits across lost connections.
    pub fn call(&self, request: Request) -> (CallId, oneshot::Receiver<Outcome>) {
        let call = Id::new();
        let (reply, outcome) = oneshot::channel();
        let _ = self.orders.send(Order::Call { call, request, reply });
        (call, outcome)
    }

    /// Stops a foreground call's job. A call not sent yet is dropped instead, and its receiver ends without an outcome.
    pub fn cancel(&self, call: CallId) {
        let _ = self.orders.send(Order::Cancel(call));
    }

    /// Answers a call at once as failed with `message`, sent or not: for a PC that won't be
    /// talked to. One the PC was sent is stopped there if it can be told, and its result, if it
    /// comes, is acknowledged and dropped.
    pub fn fail(&self, call: CallId, message: String) {
        let _ = self.orders.send(Order::Fail { call, message });
    }

    /// Streams a job's output from `from` on, as `Output` events, across lost connections.
    pub fn watch(&self, job: JobId, from: u64) {
        let _ = self.orders.send(Order::Watch { job, from });
    }

    pub fn unwatch(&self, job: JobId) {
        let _ = self.orders.send(Order::Unwatch(job));
    }

    /// Dials at once if there is no connection, also after a refusal.
    pub fn reconnect_now(&self) {
        let _ = self.orders.send(Order::ReconnectNow);
    }

    /// The machine is called `name` from now on. With `dial`, it is reached that way: the
    /// connection there is is dropped and the new way dialed at once, also after a refusal; calls
    /// wait across, as for a lost connection. The PC it answered as before is still the only one
    /// it talks to, unless `forget`: then it is whichever answers next.
    pub fn reconfigure(&self, name: String, dial: Option<Arc<dyn Dial>>, forget: bool) {
        let _ = self.orders.send(Order::Reconfigure { name, dial, forget });
    }
}

/// Starts the link on the current runtime. It dials at once.
pub fn spawn_link(config: LinkConfig, dial: Arc<dyn Dial>, events: UnboundedSender<LinkEvent>) -> LinkHandle {
    let (orders, receiver) = unbounded_channel();
    let link = Link {
        hello: Hello { machine: config.local_machine, kapelle: config.kapelle.clone(), protocol: PROTOCOL_VERSION },
        config,
        dial,
        events,
        calls: Vec::new(),
        done: HashMap::new(),
        watches: HashMap::new(),
        opening: None,
        connection: None,
        retry_at: None,
        failures: 0,
        disconnected_at: None,
    };
    crate::task::spawn(link.run(receiver));
    LinkHandle { orders }
}

/// A call without its result yet.
struct Pending {
    call: CallId,
    request: Request,
    reply: oneshot::Sender<Outcome>,
    /// Whether it was ever written to a connection.
    sent: bool,
    cancelled: bool,
}

impl Pending {
    /// Fails it with `message`, which says why. One that was sent is taken as answered, so its
    /// result, if the PC sends it later, is acknowledged and dropped.
    fn fail(self, message: &str, done: &mut HashMap<CallId, Ts>, now: Ts) {
        if self.sent {
            done.insert(self.call, now);
        }
        let _ = self.reply.send(Outcome::Failed { message: message.to_owned() });
    }
}

/// A connection that said hello.
struct Opened {
    reader: Box<dyn AsyncRead + Unpin + Send>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    theirs: Hello,
    /// Their hello as it came.
    body: Vec<u8>,
}

type Opening = Pin<Box<dyn Future<Output = Result<Opened, String>> + Send>>;

/// The connection in use.
struct Connection {
    /// When it said hello.
    since: Instant,
    /// `None` once a write failed; the reader's end then says why.
    writer: Option<Box<dyn AsyncWrite + Unpin + Send>>,
    /// Frames from the PC, then why the stream ended.
    frames: mpsc::Receiver<Result<Vec<u8>, String>>,
    _reading: AbortOnDrop,
    capture: Option<Capture>,
}

struct Link {
    config: LinkConfig,
    hello: Hello,
    dial: Arc<dyn Dial>,
    events: UnboundedSender<LinkEvent>,
    /// The calls waiting for a result, in the order they were made.
    calls: Vec<Pending>,
    /// The calls answered, and when, so a result the PC sends again is acknowledged and not delivered twice.
    done: HashMap<CallId, Ts>,
    /// The watched jobs, each with the offset of the next byte wanted.
    watches: HashMap<JobId, u64>,
    opening: Option<Opening>,
    connection: Option<Connection>,
    /// When to dial again; with no connection and none being made, `None` means after a refusal.
    retry_at: Option<Instant>,
    /// Failures since the last connection that lasted `healthy`.
    failures: usize,
    /// When the last connection that said hello ended, until the next hello.
    disconnected_at: Option<Ts>,
}

impl Link {
    async fn run(mut self, mut orders: UnboundedReceiver<Order>) {
        self.dial_now();
        loop {
            let retry_at = self.retry_at;
            tokio::select! {
                order = orders.recv() => match order {
                    Some(order) => self.order(order).await,
                    None => break,
                },
                opened = opened(&mut self.opening) => {
                    self.opening = None;
                    match opened {
                        Ok(opened) => self.connected(opened).await,
                        Err(reason) => self.lost(reason),
                    }
                }
                frame = next_frame(&mut self.connection) => match frame {
                    Some(Ok(body)) => self.frame(&body).await,
                    Some(Err(reason)) => self.lost(reason),
                    None => self.lost(format!("The connection to {} ended.", self.config.name)),
                },
                () = sleep_until(retry_at.unwrap_or_else(Instant::now)), if retry_at.is_some() => self.dial_now(),
            }
        }
    }

    fn dial_now(&mut self) {
        self.retry_at = None;
        self.opening = Some(Box::pin(open(self.dial.clone(), self.hello.clone(), self.config.name.clone(), self.config.hello_wait)));
    }

    /// A connection was lost or couldn't be made: another is tried after a wait that grows with each
    /// failure. The waits start over only after a connection that lasted: a PC that says hello and
    /// then breaks at once would otherwise be dialed every second.
    fn lost(&mut self, reason: String) {
        self.fail_secrets(&reason);
        if let Some(connection) = self.connection.take() {
            self.disconnected_at = Some(self.config.clock.now());
            if connection.since.elapsed() >= self.config.healthy {
                self.failures = 0;
            }
        }
        let wait = WAITS.get(self.failures).copied().unwrap_or(LAST_WAIT);
        self.failures = self.failures.saturating_add(1);
        self.retry_at = Some(Instant::now() + Duration::from_secs(wait));
        log::info!("remote: {}: {reason}; trying again in {wait} s", self.config.name);
        let _ = self.events.send(LinkEvent::Disconnected { reason });
    }

    /// The PC can't be talked to: nothing is tried again until asked.
    fn refuse(&mut self, message: String, answered: Option<Id>) {
        log::warn!("remote: {message}");
        self.fail_secrets(&message);
        self.connection = None;
        self.retry_at = None;
        let _ = self.events.send(LinkEvent::Refused { message, answered });
    }

    async fn connected(&mut self, opened: Opened) {
        let Opened { reader, writer, theirs, body } = opened;
        let name = self.config.name.clone();
        log::debug!("remote: from {name}: {}", describe(&theirs));
        let capture = self.config.capture.as_deref().and_then(|dir| Capture::start(dir, &name, self.config.clock.now(), &wire::encode(&self.hello), &body));
        if theirs.protocol != PROTOCOL_VERSION {
            return self.refuse(format!("The Kapelle on {name} is {}, this one is {}; update the older one.", theirs.kapelle, self.config.kapelle), None);
        }
        if self.config.expected.is_some_and(|expected| expected != theirs.machine) {
            return self.refuse(another_computer(&name), Some(theirs.machine));
        }
        // From now on this link talks to this computer alone.
        self.config.expected.get_or_insert(theirs.machine);
        let away_since = self.disconnected_at.take();
        let (frames_sender, frames) = mpsc::channel(FRAMES_QUEUED);
        let reading = AbortOnDrop(crate::task::spawn(read_frames(reader, frames_sender, name)));
        self.connection = Some(Connection { since: Instant::now(), writer: Some(writer), frames, _reading: reading, capture });
        let _ = self.events.send(LinkEvent::Connected { machine: theirs.machine, kapelle: theirs.kapelle });
        self.catch_up(away_since).await;
    }

    /// After a hello: every call still waiting is sent again, in order, and every watch from where it
    /// was. `away_since` is when the previous connection ended, if there was one. The PC remembers
    /// the calls it was sent longer than it keeps their results: one it has seen isn't run again,
    /// and one whose result is gone is answered `Expired`. But a call it was sent, by a link away
    /// longer than `CALL_ID_DAYS`, may have been forgotten and would run again, so it is given up.
    async fn catch_up(&mut self, away_since: Option<Ts>) {
        let now = self.config.clock.now();
        self.forget_old_results(now);
        // Failed as their connection ended; none is ever sent again.
        self.fail_secrets(&format!("The connection to {} ended.", self.config.name));
        let away_too_long = away_since.is_some_and(|at| now - at > Ts::from(CALL_ID_DAYS) * DAY_MS);
        let (gone, waiting) = std::mem::take(&mut self.calls).into_iter().partition::<Vec<_>, _>(|pending| away_too_long && pending.sent);
        self.calls = waiting;
        for pending in gone {
            log::info!("remote: away from {} longer than it remembers calls, so call {} is given up", self.config.name, pending.call);
            self.done.insert(pending.call, now);
            let _ = pending.reply.send(Outcome::Failed { message: RESULT_GONE.into() });
        }
        for at in 0..self.calls.len() {
            let (call, request, cancelled) = (self.calls[at].call, self.calls[at].request.clone(), self.calls[at].cancelled);
            if self.send(ToPc::Call { call, request }).await {
                self.calls[at].sent = true;
            }
            if cancelled {
                self.send(ToPc::Cancel { call }).await;
            }
        }
        let watches: Vec<(JobId, u64)> = self.watches.iter().map(|(job, from)| (*job, *from)).collect();
        for (job, from) in watches {
            self.send(ToPc::Watch { job, from }).await;
        }
    }

    /// How long the PC keeps a result, in milliseconds.
    fn keep(&self) -> Ts {
        Ts::from(self.config.keep_days) * DAY_MS
    }

    /// The PC no longer has these results, so it won't send them again.
    fn forget_old_results(&mut self, now: Ts) {
        let keep = self.keep();
        self.done.retain(|_, at| now - *at <= keep);
    }

    async fn order(&mut self, order: Order) {
        match order {
            Order::Call { call, request, reply } => {
                let msg = ToPc::Call { call, request: request.clone() };
                let body = wire::encode(&msg);
                // Never sendable, so never queued: sent again after each reconnect it would hold up
                // everything behind it.
                if body.len() > MAX_FRAME {
                    log::warn!("remote: call {call} to {} takes {} bytes, more than a frame holds", self.config.name, body.len());
                    let _ = reply.send(Outcome::Failed { message: TOO_LARGE.into() });
                    return;
                }
                let sent = self.write(&msg, &body).await;
                let pending = Pending { call, request, reply, sent, cancelled: false };
                // A secret isn't kept for a connection to come.
                if !sent && pending.request.holds_secret() {
                    let message = format!("Kapelle isn't connected to {}, so it wasn't sent.", self.config.name);
                    return pending.fail(&message, &mut self.done, self.config.clock.now());
                }
                self.calls.push(pending);
            }
            Order::Cancel(call) => {
                let Some(at) = self.calls.iter().position(|pending| pending.call == call) else { return };
                if !self.calls[at].sent {
                    // Nothing on the PC to stop.
                    self.calls.remove(at);
                    return;
                }
                self.calls[at].cancelled = true;
                self.send(ToPc::Cancel { call }).await;
            }
            Order::Fail { call, message } => {
                let Some(at) = self.calls.iter().position(|pending| pending.call == call) else { return };
                let pending = self.calls.remove(at);
                if pending.sent {
                    self.done.insert(call, self.config.clock.now());
                    self.send(ToPc::Cancel { call }).await;
                }
                let _ = pending.reply.send(Outcome::Failed { message });
            }
            Order::Watch { job, from } => {
                self.watches.insert(job, from);
                self.send(ToPc::Watch { job, from }).await;
            }
            Order::Unwatch(job) => {
                self.watches.remove(&job);
                self.send(ToPc::Unwatch { job }).await;
            }
            Order::ReconnectNow => {
                if self.connection.is_none() && self.opening.is_none() {
                    self.dial_now();
                }
            }
            Order::Reconfigure { name, dial, forget } => {
                self.config.name = name;
                if forget {
                    self.config.expected = None;
                }
                let Some(dial) = dial else { return };
                log::info!("remote: {} is reached another way now", self.config.name);
                self.dial = dial;
                self.fail_secrets(&format!("The connection to {} was closed to reach it another way.", self.config.name));
                if self.connection.take().is_some() {
                    self.disconnected_at = Some(self.config.clock.now());
                }
                // A new way starts with the shortest wait.
                self.failures = 0;
                self.dial_now();
            }
        }
    }

    /// The connection the calls holding a secret were sent on ended, for `reason`: they fail
    /// with it, and are never sent again.
    fn fail_secrets(&mut self, reason: &str) {
        let (secrets, others) = std::mem::take(&mut self.calls).into_iter().partition::<Vec<_>, _>(|pending| pending.request.holds_secret());
        self.calls = others;
        let now = self.config.clock.now();
        for pending in secrets {
            log::info!("remote: call {} to {} fails, and isn't sent again: {reason}", pending.call, self.config.name);
            pending.fail(reason, &mut self.done, now);
        }
    }

    /// Writes a message if there is a connection; whether it was written.
    async fn send(&mut self, msg: ToPc) -> bool {
        let body = wire::encode(&msg);
        self.write(&msg, &body).await
    }

    /// Writes `msg`, encoded as `body`, if there is a connection; whether it was written.
    async fn write(&mut self, msg: &ToPc, body: &[u8]) -> bool {
        let Some(connection) = &mut self.connection else { return false };
        let Some(writer) = &mut connection.writer else { return false };
        log::debug!("remote: to {}: {}", self.config.name, describe(msg));
        match write_frame(writer, body).await {
            Ok(()) => {
                if let Some(capture) = &mut connection.capture {
                    // A capture never holds a secret's value.
                    match msg.without_secret() {
                        Some(kept) => capture.out(&wire::encode(&kept)),
                        None => capture.out(body),
                    }
                }
                true
            }
            // Too large for a frame, refused before anything was written: the connection is fine.
            Err(err) if err.kind() == io::ErrorKind::InvalidInput => {
                log::error!("remote: a message to {} wasn't sent: {err}", self.config.name);
                false
            }
            Err(err) => {
                log::debug!("remote: couldn't write to {}: {err}", self.config.name);
                connection.writer = None;
                false
            }
        }
    }

    async fn frame(&mut self, body: &[u8]) {
        let decoded = wire::decode::<ToLaptop>(body);
        if let Some(capture) = self.connection.as_mut().and_then(|connection| connection.capture.as_mut()) {
            // As what goes out: never a secret's value.
            match &decoded {
                Ok(Decoded::Message(msg)) if let Some(kept) = msg.without_secret() => capture.incoming(&wire::encode(&kept)),
                _ => capture.incoming(body),
            }
        }
        let msg = match decoded {
            Ok(Decoded::Message(msg)) => msg,
            // A result this build can't read still answers its call, or the call would wait forever.
            Ok(Decoded::Skipped) => match wire::skipped_call(body) {
                Some(call) => {
                    let message = format!("The Kapelle on {} is newer than this one and answered in a way this one can't read; update this one.", self.config.name);
                    return self.result(call, Outcome::Failed { message }).await;
                }
                None => return,
            },
            Err(err) => return self.lost(format!("{} sent a message this Kapelle can't read: {err}", self.config.name)),
        };
        log::debug!("remote: from {}: {}", self.config.name, describe(&msg));
        match msg {
            ToLaptop::Result { call, outcome } => self.result(call, outcome).await,
            ToLaptop::Output { job, from, bytes } => self.output(job, from, bytes.into()),
            ToLaptop::JobEnded { job } => {
                // A watch has all of the job's output once it has reached the job's end.
                if self.watches.get(&job.id).is_some_and(|next| *next >= job.output_bytes) {
                    self.watches.remove(&job.id);
                }
                let _ = self.events.send(LinkEvent::JobEnded { job });
            }
        }
    }

    /// A result is delivered once and acknowledged each time it comes. One for a call this link
    /// didn't make is left alone: the laptop that made it may still collect it.
    async fn result(&mut self, call: CallId, outcome: Outcome) {
        if let Some(at) = self.calls.iter().position(|pending| pending.call == call) {
            let pending = self.calls.remove(at);
            let outcome = match outcome {
                Outcome::Expired => Outcome::Failed { message: RESULT_GONE.into() },
                outcome => outcome,
            };
            let _ = pending.reply.send(outcome);
            let now = self.config.clock.now();
            self.forget_old_results(now);
            self.done.insert(call, now);
        } else if !self.done.contains_key(&call) {
            log::debug!("remote: {} sent the result of call {call}, which isn't this laptop's", self.config.name);
            return;
        }
        self.send(ToPc::Ack { calls: vec![call] }).await;
    }

    /// Passes on the output not had yet of a watched job.
    fn output(&mut self, job: JobId, from: u64, mut bytes: Vec<u8>) {
        let Some(next) = self.watches.get_mut(&job) else { return };
        let end = from + bytes.len() as u64;
        if end <= *next {
            return;
        }
        let from = if from < *next {
            bytes.drain(..(*next - from) as usize);
            *next
        } else {
            if from > *next {
                log::warn!("remote: output of job {job} skipped from {} to {from}", *next);
            }
            from
        };
        *next = end;
        let _ = self.events.send(LinkEvent::Output { job, from, bytes });
    }
}

/// What is said of the machine named `name` when another computer than before answers there.
pub fn another_computer(name: &str) -> String {
    format!("{name} answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Computers.")
}

/// `say_hello` within `wait`: a PC that hangs (asleep, no route, ssh waiting on a connect) is
/// given up, and dialed again after the usual wait.
async fn open(dial: Arc<dyn Dial>, ours: Hello, name: String, wait: Duration) -> Result<Opened, String> {
    match timeout(wait, say_hello(dial, ours, &name)).await {
        Ok(opened) => opened,
        Err(_) => Err(format!("{name} didn't say hello in time.")),
    }
}

/// Dials, sends our hello and reads theirs.
async fn say_hello(dial: Arc<dyn Dial>, ours: Hello, name: &str) -> Result<Opened, String> {
    let (mut reader, mut writer) = dial.dial().await.map_err(|err| err.to_string())?;
    log::debug!("remote: to {name}: {}", describe(&ours));
    if let Err(err) = write_frame(&mut writer, &wire::encode(&ours)).await {
        // The reading end says better why, when ssh has written something.
        return Err(match read_frame(&mut reader).await {
            Err(why) => why.to_string(),
            Ok(_) => format!("Couldn't write to {name}: {err}"),
        });
    }
    let body = match read_frame(&mut reader).await {
        Ok(Some(body)) => body,
        Ok(None) => return Err(format!("{name} closed the connection before saying hello.")),
        Err(err) => return Err(err.to_string()),
    };
    match wire::decode::<Hello>(&body) {
        Ok(Decoded::Message(theirs)) => Ok(Opened { reader, writer, theirs, body }),
        Ok(Decoded::Skipped) | Err(_) => Err(format!("{name} didn't answer like a Kapelle service.")),
    }
}

/// The end of the dial in progress; never, without one.
async fn opened(opening: &mut Option<Opening>) -> Result<Opened, String> {
    match opening {
        Some(opening) => opening.as_mut().await,
        None => pending().await,
    }
}

/// The next frame from the connection; never, without one.
async fn next_frame(connection: &mut Option<Connection>) -> Option<Result<Vec<u8>, String>> {
    match connection {
        Some(connection) => connection.frames.recv().await,
        None => pending().await,
    }
}

/// Hands the PC's frames to the link's task, then why the stream ended.
async fn read_frames(mut reader: Box<dyn AsyncRead + Unpin + Send>, frames: mpsc::Sender<Result<Vec<u8>, String>>, name: String) {
    loop {
        let frame = match read_frame(&mut reader).await {
            Ok(Some(body)) => Ok(body),
            Ok(None) => Err(format!("The connection to {name} ended.")),
            Err(err) => Err(format!("The connection to {name} broke: {err}")),
        };
        let end = frame.is_err();
        if frames.send(frame).await.is_err() || end {
            return;
        }
    }
}

/// A connection's frames both ways, in files `kapelle --decode` reads.
struct Capture {
    out: File,
    incoming: File,
}

impl Capture {
    /// `<dir>/<name>-<started>.out` and `.in`, starting with the two hellos. Readable by their owner
    /// alone: they hold everything that went over the link.
    fn start(dir: &Path, name: &str, started: Ts, ours: &[u8], theirs: &[u8]) -> Option<Capture> {
        let stem = name.replace('/', "_");
        let open = |extension: &str| {
            std::fs::create_dir_all(dir).and_then(|()| OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(dir.join(format!("{stem}-{started}.{extension}"))))
        };
        match (open("out"), open("in")) {
            (Ok(out), Ok(incoming)) => {
                let mut capture = Capture { out, incoming };
                capture.out(ours);
                capture.incoming(theirs);
                Some(capture)
            }
            (Err(err), _) | (_, Err(err)) => {
                log::warn!("remote: couldn't capture the traffic in {}: {err}", dir.display());
                None
            }
        }
    }

    fn out(&mut self, body: &[u8]) {
        write_framed(&mut self.out, body);
    }

    fn incoming(&mut self, body: &[u8]) {
        write_framed(&mut self.incoming, body);
    }
}

fn write_framed(file: &mut File, body: &[u8]) {
    if let Err(err) = file.write_all(&(body.len() as u32).to_be_bytes()).and_then(|()| file.write_all(body)) {
        log::warn!("remote: couldn't capture a frame: {err}");
    }
}

/// Ends a task when dropped.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
