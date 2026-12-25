//! A process that several of Kapelle's threads share, spoken to in JSON-RPC over its stdin and
//! stdout, one message a line: `codex app-server` and `agy acp`. A task owns the process; what
//! comes out of it for a thread goes to the receiver of the session that opened that thread, found
//! by the key the message names (a `Dialect` says which). It ends by itself once no session has
//! been on it for a while, and when it ends every session on it hears so.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep_until};

use crate::agent::Graces;

/// How many of stderr's last lines are kept to say why the process ended.
const STDERR_LINES: usize = 5;
/// The JSON-RPC error a request for a thread Kapelle doesn't have gets.
const NO_SUCH: i64 = -32603;
/// The JSON-RPC error a request Kapelle doesn't know gets.
pub const NOT_HANDLED: i64 = -32601;
/// The code of the error a call gets when the process is gone.
const GONE: i64 = -1;

/// What one program's JSON-RPC is like: how it names what a message is about, and what it is
/// told when a session lets go of it.
pub trait Dialect: Send + 'static {
    /// The program as the user knows it, in what is said when it fails ("Codex ended").
    const NAME: &'static str;
    /// The log target of its lines, and their first word.
    const TARGET: &'static str;
    const LOG: &'static str;
    /// Whether every message says `"jsonrpc": "2.0"`.
    const JSONRPC: bool;
    /// What a request about something no session has is answered with.
    const NO_SUCH: &'static str;
    /// The notification sent once `initialize` is answered, before anything else.
    const INITIALIZED: Option<&'static str>;

    /// The key the result of an open names: the thread or session it made or resumed.
    fn opened(&self, result: &Value) -> Option<String>;

    /// The call that tells the program no session waits on `key` any more. `key` was let go of:
    /// what the dialect knew hangs from it goes too.
    fn close(&mut self, key: &str) -> (&'static str, Value);

    /// What a message of the program's is about: the key it names, and the subscribed key it goes
    /// to (itself, or what it reports to). `None`: the dialect took it and it goes nowhere.
    fn route(&mut self, method: &str, id: Option<&Value>, params: &Value, subscribed: &dyn Fn(&str) -> bool) -> Option<(Option<String>, Option<String>)>;

    /// The answer to a request about `key` that no session waits for, if not an error.
    fn unclaimed(&self, _key: Option<&str>, _method: &str) -> Option<Value> {
        None
    }

    /// A message's params in a line, for the debug log.
    fn summary(&self, params: &Value) -> String {
        params.to_string().chars().take(160).collect()
    }
}

/// An error the program answered with, or that it is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    fn gone(name: &str, detail: &str) -> RpcError {
        let message = if detail.is_empty() { format!("{name} ended") } else { detail.to_string() };
        RpcError { code: GONE, message }
    }
}

/// What the program says about one session's thread.
#[derive(Clone, Debug, PartialEq)]
pub enum FromServer {
    Notification { method: String, params: Value },
    /// It asks something of Kapelle; answered with `Server::respond`.
    Request { id: Value, method: String, params: Value },
    /// The process is gone; always the last.
    Gone { detail: String },
}

/// Which of the sessions that opened a thread is subscribed to it: a session that ends drops only
/// its own subscription, not a newer one's on the same thread.
pub type Token = u64;

type Answer = oneshot::Sender<Result<Value, RpcError>>;
/// Where an open's thread's messages go: the subscription's token, the key it already knows
/// (resuming), and the receiver's sender.
type Opening = (Token, Option<String>, UnboundedSender<FromServer>);

enum ToServer {
    /// `open`: the key named in the result (or the one known) is subscribed before anything after
    /// the result is read; a known one already as the call goes out.
    Call { method: String, params: Value, reply: Option<Answer>, open: Option<Opening> },
    Notify { method: String, params: Value },
    Respond { id: Value, result: Value },
    RespondError { id: Value, code: i64, message: String },
    Close { key: String, token: Token },
}

/// A handle to the shared process. Cloning it shares the same process.
#[derive(Clone)]
pub struct Server {
    name: &'static str,
    commands: UnboundedSender<ToServer>,
    alive: Arc<AtomicBool>,
    /// Whether a session is on it, or a call is waiting for its answer.
    busy: Arc<AtomicBool>,
    tokens: Arc<AtomicU64>,
}

impl Server {
    /// Starts `command` (its pipes are set here) and says `initialize` with `client`, giving it
    /// `start_wait` to answer. Must be called inside a tokio runtime.
    pub fn spawn<D: Dialect>(mut command: Command, client: Value, dialect: D, idle: Duration, start_wait: Duration, graces: Graces) -> std::io::Result<Server> {
        command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = command.spawn()?;
        let (commands, receiver) = unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        let busy = Arc::new(AtomicBool::new(false));
        crate::task::spawn(run(child, receiver, client, dialect, Waits { idle, start: start_wait }, graces, alive.clone(), busy.clone()));
        Ok(Server { name: D::NAME, commands, alive, busy, tokens: Arc::new(AtomicU64::new(1)) })
    }

    /// Whether it can still take a session: running, and not ending for want of sessions.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Whether a session is on it, or a call to it (a session opening) is waiting for its answer,
    /// as of the last thing it did.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (reply, answer) = oneshot::channel();
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: None };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(self.name, ""));
        }
        answer.await.unwrap_or_else(|_| Err(RpcError::gone(self.name, "")))
    }

    /// Opens a thread (`thread/start`, `session/new`, a resume…): the reply, what comes for the
    /// thread it names, and the subscription's token for `close`. `known`: the key of the thread
    /// being resumed, when what it says while resuming must already reach the session.
    pub async fn open(&self, method: &str, params: Value, known: Option<String>) -> Result<(Value, UnboundedReceiver<FromServer>, Token), RpcError> {
        let (events, receiver) = unbounded_channel();
        let (reply, answer) = oneshot::channel();
        let token = self.tokens.fetch_add(1, Ordering::SeqCst);
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: Some((token, known, events)) };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(self.name, ""));
        }
        let result = answer.await.unwrap_or_else(|_| Err(RpcError::gone(self.name, "")))?;
        Ok((result, receiver, token))
    }

    /// A request whose answer doesn't matter, sent in order with what is sent around it.
    pub fn send(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Call { method: method.into(), params, reply: None, open: None });
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Notify { method: method.into(), params });
    }

    /// Answers a request of the program's.
    pub fn respond(&self, id: Value, result: Value) {
        let _ = self.commands.send(ToServer::Respond { id, result });
    }

    /// Answers a request of the program's that Kapelle doesn't handle with an error.
    pub fn respond_error(&self, id: Value, code: i64, message: &str) {
        let _ = self.commands.send(ToServer::RespondError { id, code, message: message.into() });
    }

    /// The session holding `token` is done with the thread `key` for now: if it is still the one
    /// subscribed, the program is told so and the receiver ends.
    pub fn close(&self, key: &str, token: Token) {
        let _ = self.commands.send(ToServer::Close { key: key.into(), token });
    }
}

/// The steps of ending a process: stdin is closed first, then SIGTERM, then SIGKILL.
enum Closing {
    No,
    Closed { term_at: Instant },
    Terminated { kill_at: Instant },
    Killed,
}

#[derive(Clone, Copy)]
struct Waits {
    /// How long it lives with no session on it.
    idle: Duration,
    /// How long `initialize` may take.
    start: Duration,
}

struct State<D> {
    dialect: D,
    stdin: Option<ChildStdin>,
    next_id: u64,
    /// Calls not answered yet, by id: where the answer goes, and for an open, where the thread's
    /// messages go.
    pending: HashMap<u64, (Option<Answer>, Option<Opening>)>,
    subscribed: HashMap<String, (Token, UnboundedSender<FromServer>)>,
}

impl<D: Dialect> State<D> {
    async fn write(&mut self, mut message: Value) {
        if D::JSONRPC {
            message["jsonrpc"] = json!("2.0");
        }
        if let Some(pipe) = &mut self.stdin {
            let mut bytes = serde_json::to_vec(&message).expect("JSON");
            bytes.push(b'\n');
            if pipe.write_all(&bytes).await.is_err() || pipe.flush().await.is_err() {
                self.stdin = None;
            }
        }
    }

    async fn call(&mut self, method: &str, params: Value, reply: Option<Answer>, open: Option<Opening>) {
        let id = self.next_id;
        self.next_id += 1;
        // Resuming a known thread: subscribed before the call goes, so that what the program says
        // while resuming isn't dropped.
        if let Some((token, Some(key), events)) = &open {
            self.subscribed.insert(key.clone(), (*token, events.clone()));
        }
        self.pending.insert(id, (reply, open));
        self.write(json!({ "id": id, "method": method, "params": params })).await;
    }

    async fn command(&mut self, command: ToServer) {
        match command {
            ToServer::Call { method, params, reply, open } => self.call(&method, params, reply, open).await,
            ToServer::Notify { method, params } => self.write(json!({ "method": method, "params": params })).await,
            ToServer::Respond { id, result } => self.write(json!({ "id": id, "result": result })).await,
            ToServer::RespondError { id, code, message } => self.write(json!({ "id": id, "error": { "code": code, "message": message } })).await,
            ToServer::Close { key, token } => {
                if self.subscribed.get(&key).is_some_and(|(subscribed, _)| *subscribed == token) {
                    self.close(key).await;
                }
            }
        }
    }

    async fn close(&mut self, key: String) {
        self.subscribed.remove(&key);
        let (method, params) = self.dialect.close(&key);
        self.call(method, params, None, None).await;
    }

    async fn refuse(&mut self, id: &Value) {
        let error = json!({ "code": NO_SUCH, "message": D::NO_SUCH });
        self.write(json!({ "id": id.clone(), "error": error })).await;
    }

    /// A line from the program.
    async fn line(&mut self, line: &str) {
        let Ok(mut message) = serde_json::from_str::<Value>(line) else {
            log::debug!(target: D::TARGET, "{}: not JSON: {line}", D::LOG);
            return;
        };
        let method = message["method"].as_str().map(str::to_string);
        // Taken out, as what it carries is: the message is dropped after.
        let id = message.get_mut("id").map(Value::take);
        match (method, id.as_ref()) {
            // An answer to one of ours.
            (None, Some(id)) => {
                let Some((reply, open)) = id.as_u64().and_then(|id| self.pending.remove(&id)) else { return };
                let result = match message.get("error") {
                    Some(error) => Err(RpcError { code: error["code"].as_i64().unwrap_or(0), message: error["message"].as_str().unwrap_or_default().to_string() }),
                    None => Ok(message.get_mut("result").map(Value::take).unwrap_or(Value::Null)),
                };
                match (&result, open) {
                    (Ok(result), Some((token, known, events))) => {
                        if let Some(key) = self.dialect.opened(result).or(known) {
                            self.subscribed.insert(key, (token, events));
                        }
                    }
                    // A resume that failed leaves nothing subscribed.
                    (Err(_), Some((token, Some(known), _))) => {
                        if self.subscribed.get(&known).is_some_and(|(subscribed, _)| *subscribed == token) {
                            self.subscribed.remove(&known);
                        }
                    }
                    _ => {}
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            (Some(method), id) => {
                let params = message.get_mut("params").map(Value::take).unwrap_or(Value::Null);
                let subscribed = &self.subscribed;
                let Some((key, root)) = self.dialect.route(&method, id, &params, &|key| subscribed.contains_key(key)) else { return };
                let events = root.as_deref().and_then(|root| self.subscribed.get(root)).map(|(_, events)| events.clone());
                let Some(events) = events else {
                    match id {
                        Some(id) => match self.dialect.unclaimed(key.as_deref(), &method) {
                            Some(result) => self.write(json!({ "id": id.clone(), "result": result })).await,
                            None => self.refuse(id).await,
                        },
                        None => log::debug!(target: D::TARGET, "{}: {method} for no thread of Kapelle's: {params}", D::LOG),
                    }
                    return;
                };
                if root != key {
                    log::debug!(target: D::TARGET, "{}: {method} of the subagent {} of {}: {params}", D::LOG, key.as_deref().unwrap_or_default(), root.as_deref().unwrap_or_default());
                } else if log::log_enabled!(target: D::TARGET, log::Level::Debug) {
                    log::debug!(target: D::TARGET, "{}: {method} of {}: {}", D::LOG, key.as_deref().unwrap_or_default(), self.dialect.summary(&params));
                }
                let delivered = match id {
                    Some(id) => events.send(FromServer::Request { id: id.clone(), method, params }).is_ok(),
                    None => events.send(FromServer::Notification { method, params }).is_ok(),
                };
                // A session that went away without letting go of its thread (it gave up waiting
                // for the open) is let go of now.
                if !delivered {
                    self.close(root.unwrap_or_default()).await;
                    if let Some(id) = id {
                        self.refuse(id).await;
                    }
                }
            }
            (None, None) => {}
        }
    }

    fn idle(&self) -> bool {
        self.subscribed.is_empty() && self.pending.is_empty()
    }
}

/// The process's life: lines out of it are routed, commands become lines into it, until it has
/// ended and its stdout is drained.
#[allow(clippy::too_many_arguments)]
async fn run<D: Dialect>(mut child: Child, mut commands: UnboundedReceiver<ToServer>, client: Value, dialect: D, waits: Waits, graces: Graces, alive: Arc<AtomicBool>, busy: Arc<AtomicBool>) {
    let stdout = child.stdout.take().expect("stdout is piped");
    // Kept as they come: a child of the program's may hold stderr open long after it ended.
    let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
    crate::task::spawn(last_lines(child.stderr.take().expect("stderr is piped"), stderr.clone()));
    let mut lines = BufReader::new(stdout).lines();
    let mut state = State { dialect, stdin: child.stdin.take(), next_id: 1, pending: HashMap::new(), subscribed: HashMap::new() };
    // Its end is waited for on the side: stdout may outlive it.
    let pid = child.id();
    let (ended_tx, mut ended) = oneshot::channel();
    crate::task::spawn(async move {
        let _ = ended_tx.send(child.wait().await.ok());
    });

    // Nothing else is sent until `initialize` is answered.
    let (reply, initialized) = oneshot::channel();
    state.call("initialize", client, Some(reply), None).await;
    let mut initialized = Some(initialized);
    let start_by = Instant::now() + waits.start;
    let mut held: VecDeque<ToServer> = VecDeque::new();
    let mut failed: Option<String> = None;

    let mut closing = Closing::No;
    let mut idle_since: Option<Instant> = None;
    let mut listening = true;
    // When the process has ended, what is left of its stdout is read until this.
    let mut drain_by: Option<Instant> = None;
    let mut status = None;
    loop {
        if let Some(answer) = &mut initialized
            && let Ok(result) = answer.try_recv()
        {
            initialized = None;
            match result {
                Ok(_) => {
                    if let Some(method) = D::INITIALIZED {
                        state.write(json!({ "method": method })).await;
                    }
                    while let Some(command) = held.pop_front() {
                        state.command(command).await;
                    }
                }
                Err(err) => {
                    failed = Some(format!("{} didn't start: {}", D::NAME, err.message));
                    alive.store(false, Ordering::SeqCst);
                    state.stdin = None;
                    closing = Closing::Closed { term_at: Instant::now() + graces.close };
                }
            }
        }
        busy.store(!(state.idle() && held.is_empty()), Ordering::SeqCst);
        if matches!(closing, Closing::No) && initialized.is_none() {
            idle_since = match (state.idle() && held.is_empty(), idle_since) {
                (true, None) => Some(Instant::now()),
                (true, since) => since,
                (false, _) => None,
            };
        }
        let deadline = match &closing {
            _ if drain_by.is_some() => drain_by,
            Closing::Closed { term_at } => Some(*term_at),
            Closing::Terminated { kill_at } => Some(*kill_at),
            Closing::No if initialized.is_some() => Some(start_by),
            Closing::No => idle_since.map(|since| since + waits.idle),
            Closing::Killed => None,
        };
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => state.line(&line).await,
                // The process closed its stdout: it is ending, or gone.
                _ => break,
            },
            exit = &mut ended, if status.is_none() => {
                status = Some(exit.ok().flatten());
                drain_by = Some(Instant::now() + graces.close);
            },
            command = commands.recv(), if listening => match command {
                Some(command) if initialized.is_some() => held.push_back(command),
                Some(command) => state.command(command).await,
                // Every handle is gone: nothing more can come.
                None => listening = false,
            },
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                if drain_by.is_some() {
                    // Ended, and something of its own still holds its stdout.
                    break;
                }
                match closing {
                    // No session for a while, or no answer to `initialize`: it ends.
                    Closing::No => {
                        if initialized.is_some() {
                            failed = Some(format!("{} didn't answer when it was started (waited {} s).", D::NAME, waits.start.as_secs_f32()));
                        }
                        alive.store(false, Ordering::SeqCst);
                        state.stdin = None;
                        closing = Closing::Closed { term_at: Instant::now() + graces.close };
                    }
                    Closing::Closed { .. } => {
                        signal(pid, libc::SIGTERM);
                        closing = Closing::Terminated { kill_at: Instant::now() + graces.close };
                    }
                    Closing::Terminated { .. } | Closing::Killed => {
                        signal(pid, libc::SIGKILL);
                        closing = Closing::Killed;
                    }
                }
            },
        }
    }
    alive.store(false, Ordering::SeqCst);
    state.stdin = None;
    let status = match status {
        Some(status) => status,
        None => match tokio::time::timeout(graces.close, &mut ended).await {
            Ok(status) => status.ok().flatten(),
            Err(_) => {
                signal(pid, libc::SIGKILL);
                ended.await.ok().flatten()
            }
        },
    };
    // What stderr said by now: its last lines may still be on their way.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let mut detail = match failed {
        Some(failed) => failed,
        None => strip_ansi(&Vec::from(stderr.lock().expect("not poisoned").clone()).join("\n")),
    };
    if detail.trim().is_empty()
        && let Some(status) = status
        && !status.success()
        && matches!(closing, Closing::No)
    {
        detail = format!("{} ended: {status}", D::NAME);
    }
    let detail = detail.trim().to_string();
    let gone = |reply: Option<Answer>, open: Option<Opening>| {
        if let Some(reply) = reply {
            let _ = reply.send(Err(RpcError::gone(D::NAME, &detail)));
        }
        if let Some((_, _, events)) = open {
            let _ = events.send(FromServer::Gone { detail: detail.clone() });
        }
    };
    for (_, (_, events)) in state.subscribed.drain() {
        let _ = events.send(FromServer::Gone { detail: detail.clone() });
    }
    for (_, (reply, open)) in state.pending.drain() {
        gone(reply, open);
    }
    // What came after the end is told so too.
    commands.close();
    while let Some(command) = held.pop_front().or_else(|| commands.try_recv().ok()) {
        if let ToServer::Call { reply, open, .. } = command {
            gone(reply, open);
        }
    }
}

/// Signals the process, while it is still there to be signalled.
fn signal(pid: Option<u32>, signal: libc::c_int) {
    if let Some(pid) = pid {
        // SAFETY: a signal to a process we started; the waiting task hasn't reaped it yet, or
        // the end would have come first, so the id is still ours.
        unsafe {
            libc::kill(pid as libc::pid_t, signal);
        }
    }
}

/// Keeps the last few lines of a stream in `last`, until the stream ends.
async fn last_lines(stream: impl tokio::io::AsyncRead + Unpin, last: Arc<Mutex<VecDeque<String>>>) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut last = last.lock().expect("not poisoned");
        if last.len() == STDERR_LINES {
            last.pop_front();
        }
        last.push_back(line);
    }
}

/// The programs' logs come coloured.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_taken_out() {
        assert_eq!(strip_ansi("\u{1b}[2m2026\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m boom"), "2026 ERROR boom");
    }
}
