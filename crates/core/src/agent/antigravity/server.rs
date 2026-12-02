//! The one `agy acp` process that Kapelle's Antigravity threads share: JSON-RPC 2.0 over stdin and
//! stdout, one message a line. A task owns the process; what comes out of it for a session goes to
//! that session's receiver, by `params.sessionId`. It ends by itself once no session has been on
//! it for a while, and when it ends every session on it hears so.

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
/// The JSON-RPC error a request for a session Kapelle doesn't have gets.
const NO_SUCH_SESSION: i64 = -32603;
/// The JSON-RPC error a request Kapelle doesn't know gets.
pub const NOT_HANDLED: i64 = -32601;
/// The code of the error a call gets when the process is gone.
pub const GONE: i64 = -1;

/// An error the ACP server answered with, or `GONE`.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Value,
}

impl RpcError {
    fn gone(detail: &str) -> RpcError {
        let message = if detail.is_empty() { "Antigravity ended".to_string() } else { detail.to_string() };
        RpcError { code: GONE, message, data: Value::Null }
    }
}

/// What the ACP server says about one session.
#[derive(Clone, Debug, PartialEq)]
pub enum FromServer {
    Notification { method: String, params: Value },
    /// It asks something of Kapelle; answered with `Server::respond`.
    Request { id: Value, method: String, params: Value },
    /// The process is gone; always the last.
    Gone { detail: String },
}

/// Which opener holds the subscription to a session.
pub type Token = u64;

type Answer = oneshot::Sender<Result<Value, RpcError>>;

enum ToServer {
    /// `open`: the session named in `result.sessionId` (or `known_session` for `session/resume`)
    /// is subscribed before anything after the result is read.
    Call {
        method: String,
        params: Value,
        reply: Option<Answer>,
        open: Option<(Token, Option<String>, UnboundedSender<FromServer>)>,
    },
    Notify { method: String, params: Value },
    Respond { id: Value, result: Value },
    RespondError { id: Value, code: i64, message: String },
    Drop { session: String, token: Token },
}

/// A handle to the shared `agy acp` process. Cloning it shares the same process.
#[derive(Clone)]
pub struct Server {
    commands: UnboundedSender<ToServer>,
    alive: Arc<AtomicBool>,
    tokens: Arc<AtomicU64>,
}

impl Server {
    /// Starts `command` (its pipes are set here) and says `initialize` with `client`, giving it
    /// `start_wait` to answer. Must be called inside a tokio runtime.
    pub fn spawn(mut command: Command, client: Value, idle: Duration, start_wait: Duration, graces: Graces) -> std::io::Result<Server> {
        command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = command.spawn()?;
        let (commands, receiver) = unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        tokio::spawn(run(child, receiver, client, Waits { idle, start: start_wait }, graces, alive.clone()));
        Ok(Server { commands, alive, tokens: Arc::new(AtomicU64::new(1)) })
    }

    /// Whether it can still take a session: running, and not ending for want of sessions.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (reply, answer) = oneshot::channel();
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: None };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(""));
        }
        answer.await.unwrap_or_else(|_| Err(RpcError::gone("")))
    }

    /// `session/new` or `session/resume`: the reply, what comes for the session it names, and the
    /// subscription's token for `drop_session`.
    pub async fn open(&self, method: &str, params: Value, known_session: Option<String>) -> Result<(Value, UnboundedReceiver<FromServer>, Token), RpcError> {
        let (events, receiver) = unbounded_channel();
        let (reply, answer) = oneshot::channel();
        let token = self.tokens.fetch_add(1, Ordering::SeqCst);
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: Some((token, known_session, events)) };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(""));
        }
        let result = answer.await.unwrap_or_else(|_| Err(RpcError::gone("")))?;
        Ok((result, receiver, token))
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Notify { method: method.into(), params });
    }

    /// Answers a request of the ACP server's.
    pub fn respond(&self, id: Value, result: Value) {
        let _ = self.commands.send(ToServer::Respond { id, result });
    }

    /// Answers a request of the ACP server's that Kapelle doesn't handle with an error.
    pub fn respond_error(&self, id: Value, code: i64, message: &str) {
        let _ = self.commands.send(ToServer::RespondError { id, code, message: message.into() });
    }

    /// The session holding `token` is done for now: unsubscribes and closes it on the server.
    pub fn drop_session(&self, session: &str, token: Token) {
        let _ = self.commands.send(ToServer::Drop { session: session.into(), token });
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
    idle: Duration,
    start: Duration,
}

struct State {
    stdin: Option<ChildStdin>,
    next_id: u64,
    pending: HashMap<u64, (Option<Answer>, Option<(Token, Option<String>, UnboundedSender<FromServer>)>)>,
    sessions: HashMap<String, (Token, UnboundedSender<FromServer>)>,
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

    async fn call(&mut self, method: &str, params: Value, reply: Option<Answer>, open: Option<(Token, Option<String>, UnboundedSender<FromServer>)>) {
        let id = self.next_id;
        self.next_id += 1;
        // If resuming a known session, subscribe before the call returns so any notifications sent
        // during resume aren't dropped.
        if let Some((token, Some(session), events)) = &open {
            self.sessions.insert(session.clone(), (*token, events.clone()));
        }
        self.pending.insert(id, (reply, open));
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await;
    }

    async fn command(&mut self, command: ToServer) {
        match command {
            ToServer::Call { method, params, reply, open } => self.call(&method, params, reply, open).await,
            ToServer::Notify { method, params } => self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params })).await,
            ToServer::Respond { id, result } => self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result })).await,
            ToServer::RespondError { id, code, message } => self.write(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })).await,
            ToServer::Drop { session, token } => {
                if self.sessions.get(&session).is_some_and(|(subscribed, _)| *subscribed == token) {
                    self.close_session(session).await;
                }
            }
        }
    }

    async fn close_session(&mut self, session: String) {
        self.sessions.remove(&session);
        self.call("session/close", json!({ "sessionId": session }), None, None).await;
    }

    /// A line from the ACP server.
    async fn line(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            log::debug!("antigravity: not JSON: {line}");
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
                match (&result, open) {
                    (Ok(result), Some((token, known, events))) => {
                        if let Some(session) = result["sessionId"].as_str().map(String::from).or(known) {
                            self.sessions.insert(session, (token, events));
                        }
                    }
                    (Err(_), Some((token, Some(known), _))) => {
                        if self.sessions.get(&known).is_some_and(|(subscribed, _)| *subscribed == token) {
                            self.sessions.remove(&known);
                        }
                    }
                    _ => {}
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            (Some(method), id) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let session = params["sessionId"].as_str().map(str::to_string);
                let events = session.as_deref().and_then(|session| self.sessions.get(session)).map(|(_, events)| events.clone());
                let delivered = match (&events, id) {
                    (Some(events), Some(id)) => events.send(FromServer::Request { id: id.clone(), method: method.clone(), params }).is_ok(),
                    (Some(events), None) => events.send(FromServer::Notification { method: method.clone(), params }).is_ok(),
                    (None, _) => false,
                };
                if events.is_some() && !delivered {
                    self.close_session(session.clone().unwrap_or_default()).await;
                }
                if !delivered {
                    match id {
                        Some(id) => {
                            let error = json!({ "code": NO_SUCH_SESSION, "message": "Kapelle has no such session" });
                            self.write(&json!({ "jsonrpc": "2.0", "id": id.clone(), "error": error })).await;
                        }
                        None => log::debug!("antigravity: {method} for no session of Kapelle's"),
                    }
                }
            }
            (None, None) => {}
        }
    }

    fn idle(&self) -> bool {
        self.sessions.is_empty() && self.pending.is_empty()
    }
}

/// The process's life: lines out of it are routed, commands become lines into it, until it has
/// ended and its stdout is drained.
async fn run(mut child: Child, mut commands: UnboundedReceiver<ToServer>, client: Value, waits: Waits, graces: Graces, alive: Arc<AtomicBool>) {
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr: Arc<Mutex<VecDeque<String>>> = Arc::default();
    tokio::spawn(last_lines(child.stderr.take().expect("stderr is piped"), stderr.clone()));
    let mut lines = BufReader::new(stdout).lines();
    let mut state = State { stdin: child.stdin.take(), next_id: 1, pending: HashMap::new(), sessions: HashMap::new() };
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
    let mut drain_by: Option<Instant> = None;
    let mut status = None;
    loop {
        if let Some(answer) = &mut initialized
            && let Ok(result) = answer.try_recv()
        {
            initialized = None;
            match result {
                Ok(_) => {
                    while let Some(command) = held.pop_front() {
                        state.command(command).await;
                    }
                }
                Err(err) => {
                    failed = Some(format!("Antigravity didn't start: {}", err.message));
                    alive.store(false, Ordering::SeqCst);
                    state.stdin = None;
                    closing = Closing::Closed { term_at: Instant::now() + graces.close };
                }
            }
        }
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
                _ => break,
            },
            exit = &mut ended, if status.is_none() => {
                status = Some(exit.ok().flatten());
                drain_by = Some(Instant::now() + graces.close);
            },
            command = commands.recv(), if listening => match command {
                Some(command) if initialized.is_some() => held.push_back(command),
                Some(command) => state.command(command).await,
                None => listening = false,
            },
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                if drain_by.is_some() {
                    break;
                }
                match closing {
                    Closing::No => {
                        if initialized.is_some() {
                            failed = Some(format!("Antigravity didn't answer when it was started (waited {} s).", waits.start.as_secs_f32()));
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
        detail = format!("Antigravity ended: {status}");
    }
    let detail = detail.trim().to_string();
    for (_, (_, events)) in state.sessions.drain() {
        let _ = events.send(FromServer::Gone { detail: detail.clone() });
    }
    for (_, (reply, open)) in state.pending.drain() {
        if let Some(reply) = reply {
            let _ = reply.send(Err(RpcError::gone(&detail)));
        }
        if let Some((_, _, events)) = open {
            let _ = events.send(FromServer::Gone { detail: detail.clone() });
        }
    }
    commands.close();
    while let Some(command) = held.pop_front().or_else(|| commands.try_recv().ok()) {
        if let ToServer::Call { reply, open, .. } = command {
            if let Some(reply) = reply {
                let _ = reply.send(Err(RpcError::gone(&detail)));
            }
            if let Some((_, _, events)) = open {
                let _ = events.send(FromServer::Gone { detail: detail.clone() });
            }
        }
    }
}

fn signal(pid: Option<u32>, signal: libc::c_int) {
    if let Some(pid) = pid {
        // SAFETY: a signal to a process we started; the waiting task hasn't reaped it yet, so the
        // id is still ours.
        unsafe {
            libc::kill(pid as libc::pid_t, signal);
        }
    }
}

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
