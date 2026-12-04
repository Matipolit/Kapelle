//! The one `codex app-server` that Kapelle's Codex threads share: JSON-RPC over its stdin and
//! stdout, one message a line. A task owns the process; what comes out of it for a thread goes to
//! that thread's receiver, by the `threadId` in it; what comes for a thread of Codex's own
//! subagents goes to the receiver of the thread it is a subagent of. It ends by itself once no
//! thread has been on it for a while, and when it ends every thread on it hears so.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{oneshot, watch};
use tokio::time::{Instant, sleep_until};

use crate::agent::Graces;
use crate::usage::Limit;

use super::wire::{cancelled, codex_limits, kapelle_asks, started_child, subagent_threads};

/// How many of stderr's last lines are kept to say why the process ended.
const STDERR_LINES: usize = 5;
/// The JSON-RPC error a request for a thread Kapelle doesn't have gets.
const NO_SUCH_THREAD: i64 = -32603;
/// The JSON-RPC error a request Kapelle doesn't know gets.
pub const NOT_HANDLED: i64 = -32601;
/// The code of the error a call gets when the process is gone.
pub const GONE: i64 = -1;

/// An error the app-server answered with, or `GONE`.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Value,
}

impl RpcError {
    fn gone(detail: &str) -> RpcError {
        let message = if detail.is_empty() { "Codex ended".to_string() } else { detail.to_string() };
        RpcError { code: GONE, message, data: Value::Null }
    }
}

/// What the app-server says about one thread.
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

enum ToServer {
    /// `open`: the thread named in the result is subscribed to it before anything after the
    /// result is read.
    Call { method: String, params: Value, reply: Option<Answer>, open: Option<(Token, UnboundedSender<FromServer>)> },
    Notify { method: String, params: Value },
    Respond { id: Value, result: Value },
    RespondError { id: Value, code: i64, message: String },
    Drop { thread: String, token: Token },
}

/// A handle to the shared process. Cloning it shares the same process.
#[derive(Clone)]
pub struct Server {
    commands: UnboundedSender<ToServer>,
    alive: Arc<AtomicBool>,
    /// Whether a thread is on it, or a call is waiting for its answer.
    busy: Arc<AtomicBool>,
    tokens: Arc<AtomicU64>,
}

impl Server {
    /// Starts `command` (its pipes are set here) and says `initialize` with `client`, giving it
    /// `start_wait` to answer. Must be called inside a tokio runtime.
    /// Codex's limits, as it says them, go to `limits`.
    pub fn spawn(mut command: Command, client: Value, idle: Duration, start_wait: Duration, graces: Graces, limits: Arc<watch::Sender<Vec<Limit>>>) -> std::io::Result<Server> {
        command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = command.spawn()?;
        let (commands, receiver) = unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        let busy = Arc::new(AtomicBool::new(false));
        tokio::spawn(run(child, receiver, client, Waits { idle, start: start_wait }, graces, alive.clone(), busy.clone(), limits));
        Ok(Server { commands, alive, busy, tokens: Arc::new(AtomicU64::new(1)) })
    }

    /// Whether it can still take a thread: running, and not ending for want of threads.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Whether a thread is on it, or a call to it (a thread opening) is waiting for its answer, as
    /// of the last thing it did.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (reply, answer) = oneshot::channel();
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: None };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(""));
        }
        answer.await.unwrap_or_else(|_| Err(RpcError::gone("")))
    }

    /// `thread/start`, `thread/resume` or `thread/fork`: the reply, what comes for the thread it
    /// names, and the subscription's token for `drop_thread`.
    pub async fn open(&self, method: &str, params: Value) -> Result<(Value, UnboundedReceiver<FromServer>, Token), RpcError> {
        let (events, receiver) = unbounded_channel();
        let (reply, answer) = oneshot::channel();
        let token = self.tokens.fetch_add(1, Ordering::SeqCst);
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: Some((token, events)) };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(""));
        }
        let result = answer.await.unwrap_or_else(|_| Err(RpcError::gone("")))?;
        Ok((result, receiver, token))
    }

    /// A request whose answer doesn't matter, sent in order with what is sent around it.
    pub fn send(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Call { method: method.into(), params, reply: None, open: None });
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Notify { method: method.into(), params });
    }

    /// Answers a request of the app-server's.
    pub fn respond(&self, id: Value, result: Value) {
        let _ = self.commands.send(ToServer::Respond { id, result });
    }

    /// Answers a request of the app-server's that Kapelle doesn't handle with an error.
    pub fn respond_error(&self, id: Value, code: i64, message: &str) {
        let _ = self.commands.send(ToServer::RespondError { id, code, message: message.into() });
    }

    /// The session holding `token` is done with the thread for now: if it is still the one
    /// subscribed, the thread is unsubscribed and its receiver ends.
    pub fn drop_thread(&self, thread: &str, token: Token) {
        let _ = self.commands.send(ToServer::Drop { thread: thread.into(), token });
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
    /// How long it lives with no thread on it.
    idle: Duration,
    /// How long `initialize` may take.
    start: Duration,
}

struct State {
    stdin: Option<ChildStdin>,
    next_id: u64,
    /// Calls not answered yet, by id: where the answer goes, and for an `open`, where the
    /// thread's messages go.
    pending: HashMap<u64, (Option<Answer>, Option<(Token, UnboundedSender<FromServer>)>)>,
    threads: HashMap<String, (Token, UnboundedSender<FromServer>)>,
    /// Codex's subagents' threads, by the subscribed thread they report to (their parent's, or
    /// their parent's parent's).
    children: HashMap<String, String>,
    /// Subagents whose thread's session went: what they ask is answered as cancelled.
    orphans: HashSet<String>,
    /// Where Codex's limits go: they are the account's, of no thread.
    limits: Arc<watch::Sender<Vec<Limit>>>,
}

impl State {
    async fn write(&mut self, message: &Value) {
        if let Some(pipe) = &mut self.stdin {
            let mut bytes = serde_json::to_vec(message).expect("JSON");
            bytes.push(b'\n');
            if pipe.write_all(&bytes).await.is_err() || pipe.flush().await.is_err() {
                self.stdin = None;
            }
        }
    }

    async fn call(&mut self, method: &str, params: Value, reply: Option<Answer>, open: Option<(Token, UnboundedSender<FromServer>)>) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, (reply, open));
        self.write(&json!({ "id": id, "method": method, "params": params })).await;
    }

    async fn command(&mut self, command: ToServer) {
        match command {
            ToServer::Call { method, params, reply, open } => self.call(&method, params, reply, open).await,
            ToServer::Notify { method, params } => self.write(&json!({ "method": method, "params": params })).await,
            ToServer::Respond { id, result } => self.write(&json!({ "id": id, "result": result })).await,
            ToServer::RespondError { id, code, message } => self.write(&json!({ "id": id, "error": { "code": code, "message": message } })).await,
            ToServer::Drop { thread, token } => {
                if self.threads.get(&thread).is_some_and(|(subscribed, _)| *subscribed == token) {
                    self.unsubscribe(thread).await;
                }
            }
        }
    }

    async fn unsubscribe(&mut self, thread: String) {
        self.threads.remove(&thread);
        let orphans: Vec<String> = self.children.iter().filter(|(_, root)| **root == thread).map(|(child, _)| child.clone()).collect();
        for child in orphans {
            self.children.remove(&child);
            self.orphans.insert(child);
        }
        self.call("thread/unsubscribe", json!({ "threadId": thread }), None, None).await;
    }

    /// A line from the app-server.
    async fn line(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            log::debug!("codex: not JSON: {line}");
            return;
        };
        let method = message["method"].as_str().map(str::to_string);
        match (method, message.get("id")) {
            // An answer to one of ours.
            (None, Some(id)) => {
                let Some((reply, open)) = id.as_u64().and_then(|id| self.pending.remove(&id)) else { return };
                let result = match message.get("error") {
                    Some(error) => Err(RpcError {
                        code: error["code"].as_i64().unwrap_or(0),
                        message: error["message"].as_str().unwrap_or_default().to_string(),
                        data: error.get("data").cloned().unwrap_or(Value::Null),
                    }),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                if let (Ok(result), Some(subscription)) = (&result, open)
                    && let Some(thread) = result["thread"]["id"].as_str()
                {
                    self.threads.insert(thread.to_string(), subscription);
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            (Some(method), id) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                if method == "account/rateLimits/updated" && id.is_none() {
                    let limits = codex_limits(&params);
                    // None given says nothing new: the last ones stand.
                    if !limits.is_empty() {
                        self.limits.send_replace(limits);
                    }
                    return;
                }
                // `thread/started` names its thread inside.
                let thread = params["threadId"].as_str().or_else(|| params["thread"]["id"].as_str()).map(str::to_string);
                // A subagent's thread is its parent's session's from its start, or from the
                // parent's item that names it, whichever comes first.
                if method == "thread/started"
                    && let Some((child, parent)) = started_child(&params)
                    && let Some(root) = self.root(parent)
                {
                    self.adopt(child, &root);
                }
                let root = thread.as_deref().and_then(|thread| self.root(thread));
                if let Some(root) = &root
                    && method.starts_with("item/")
                {
                    for child in subagent_threads(&params["item"]) {
                        self.adopt(&child, root);
                    }
                }
                let events = root.as_deref().and_then(|root| self.threads.get(root)).map(|(_, events)| events.clone());
                let Some(events) = events else {
                    let orphan = thread.as_deref().is_some_and(|thread| self.orphans.contains(thread));
                    match id {
                        // A subagent left without its session: nobody is there to answer.
                        Some(id) if orphan && kapelle_asks(&method) => self.write(&json!({ "id": id.clone(), "result": cancelled() })).await,
                        Some(id) => {
                            let error = json!({ "code": NO_SUCH_THREAD, "message": "Kapelle has no such thread" });
                            self.write(&json!({ "id": id.clone(), "error": error })).await;
                        }
                        None => log::debug!("codex: {method} for no thread of Kapelle's: {params}"),
                    }
                    return;
                };
                if root.as_deref() != thread.as_deref() {
                    log::debug!("codex: {method} of the subagent {} of {}: {params}", thread.as_deref().unwrap_or_default(), root.as_deref().unwrap_or_default());
                } else if log::log_enabled!(log::Level::Debug) {
                    log::debug!("codex: {method} of {}: {}", thread.as_deref().unwrap_or_default(), summary(&params));
                }
                let delivered = match id {
                    Some(id) => events.send(FromServer::Request { id: id.clone(), method: method.clone(), params }).is_ok(),
                    None => events.send(FromServer::Notification { method: method.clone(), params }).is_ok(),
                };
                // A session that went away without dropping its thread (it gave up waiting for
                // the open) is dropped now.
                if !delivered {
                    self.unsubscribe(root.unwrap_or_default()).await;
                    if let Some(id) = id {
                        let error = json!({ "code": NO_SUCH_THREAD, "message": "Kapelle has no such thread" });
                        self.write(&json!({ "id": id.clone(), "error": error })).await;
                    }
                }
            }
            (None, None) => {}
        }
    }

    /// `child` is a subagent's thread reporting to `root`: unless it is a thread a session has
    /// itself (a resumed subagent, say), or already reports to another.
    fn adopt(&mut self, child: &str, root: &str) {
        if child == root || self.threads.contains_key(child) || self.children.get(child).is_some_and(|known| known != root) {
            return;
        }
        self.orphans.remove(child);
        self.children.insert(child.to_string(), root.to_string());
    }

    /// The subscribed thread that what comes for `thread` goes to: its own, or, for a subagent's,
    /// the one it reports to.
    fn root(&self, thread: &str) -> Option<String> {
        if self.threads.contains_key(thread) {
            return Some(thread.to_string());
        }
        self.children.get(thread).cloned()
    }

    fn idle(&self) -> bool {
        self.threads.is_empty() && self.pending.is_empty()
    }
}

/// The process's life: lines out of it are routed, commands become lines into it, until it has
/// ended and its stdout is drained.
async fn run(mut child: Child, mut commands: UnboundedReceiver<ToServer>, client: Value, waits: Waits, graces: Graces, alive: Arc<AtomicBool>, busy: Arc<AtomicBool>, limits: Arc<watch::Sender<Vec<Limit>>>) {
    let stdout = child.stdout.take().expect("stdout is piped");
    // Kept as they come: a child of Codex's may hold stderr open long after it ended.
    let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
    tokio::spawn(last_lines(child.stderr.take().expect("stderr is piped"), stderr.clone()));
    let mut lines = BufReader::new(stdout).lines();
    let mut state = State { stdin: child.stdin.take(), next_id: 1, pending: HashMap::new(), threads: HashMap::new(), children: HashMap::new(), orphans: HashSet::new(), limits };
    // Its end is waited for on the side: stdout may outlive it.
    let pid = child.id();
    let (ended_tx, mut ended) = oneshot::channel();
    tokio::spawn(async move {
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
                    state.write(&json!({ "method": "initialized" })).await;
                    while let Some(command) = held.pop_front() {
                        state.command(command).await;
                    }
                }
                Err(err) => {
                    failed = Some(format!("Codex didn't start: {}", err.message));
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
                    // No thread for a while, or no answer to `initialize`: it ends.
                    Closing::No => {
                        if initialized.is_some() {
                            failed = Some(format!("Codex didn't answer when it was started (waited {} s).", waits.start.as_secs_f32()));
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
        detail = format!("Codex ended: {status}");
    }
    let detail = detail.trim().to_string();
    for (_, (_, events)) in state.threads.drain() {
        let _ = events.send(FromServer::Gone { detail: detail.clone() });
    }
    for (_, (reply, open)) in state.pending.drain() {
        if let Some(reply) = reply {
            let _ = reply.send(Err(RpcError::gone(&detail)));
        }
        if let Some((_, events)) = open {
            let _ = events.send(FromServer::Gone { detail: detail.clone() });
        }
    }
    // What came after the end is told so too.
    commands.close();
    while let Some(command) = held.pop_front().or_else(|| commands.try_recv().ok()) {
        if let ToServer::Call { reply, open, .. } = command {
            if let Some(reply) = reply {
                let _ = reply.send(Err(RpcError::gone(&detail)));
            }
            if let Some((_, events)) = open {
                let _ = events.send(FromServer::Gone { detail: detail.clone() });
            }
        }
    }
}

/// A message of a thread's in a line, for the debug log: an item's type, id and status (the
/// whole of a subagent's activity or a collab call, whose fields only a live run shows), a
/// turn's status, or the start of the rest.
fn summary(params: &Value) -> String {
    let item = &params["item"];
    if matches!(item["type"].as_str(), Some("subAgentActivity" | "collabAgentToolCall")) {
        return params.to_string();
    }
    if item.is_object() {
        return format!("{} {} {}", item["type"].as_str().unwrap_or("?"), item["id"].as_str().unwrap_or("?"), item["status"].as_str().unwrap_or(""));
    }
    if let Some(status) = params["turn"]["status"].as_str() {
        return format!("turn {} {status}", params["turn"]["id"].as_str().unwrap_or("?"));
    }
    params.to_string().chars().take(160).collect()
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

/// Codex's logs come coloured.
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
