//! The one `codex app-server` that Kapelle's Codex threads share: JSON-RPC over its stdin and
//! stdout, one message a line. A task owns the process; what comes out of it for a thread goes to
//! that thread's receiver, by the `threadId` in it. It ends by itself once no thread has been on
//! it for a while, and when it ends every thread on it hears so.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
const NO_SUCH_THREAD: i64 = -32603;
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

type Answer = oneshot::Sender<Result<Value, RpcError>>;

enum ToServer {
    /// `open`: the thread named in the result is subscribed to it before anything after the
    /// result is read.
    Call { method: String, params: Value, reply: Option<Answer>, open: Option<UnboundedSender<FromServer>> },
    Notify { method: String, params: Value },
    Respond { id: Value, result: Value },
    Drop { thread: String },
}

/// A handle to the shared process. Cloning it shares the same process.
#[derive(Clone)]
pub struct Server {
    commands: UnboundedSender<ToServer>,
    alive: Arc<AtomicBool>,
}

impl Server {
    /// Starts `command` (its pipes are set here) and says `initialize` with `client`. Must be
    /// called inside a tokio runtime.
    pub fn spawn(mut command: Command, client: Value, idle: Duration, graces: Graces) -> std::io::Result<Server> {
        command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = command.spawn()?;
        let (commands, receiver) = unbounded_channel();
        let alive = Arc::new(AtomicBool::new(true));
        tokio::spawn(run(child, receiver, client, idle, graces, alive.clone()));
        Ok(Server { commands, alive })
    }

    /// Whether it can still take a thread: running, and not ending for want of threads.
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

    /// `thread/start`, `thread/resume` or `thread/fork`: the reply, and what comes for the thread
    /// it names.
    pub async fn open(&self, method: &str, params: Value) -> Result<(Value, UnboundedReceiver<FromServer>), RpcError> {
        let (events, receiver) = unbounded_channel();
        let (reply, answer) = oneshot::channel();
        let command = ToServer::Call { method: method.into(), params, reply: Some(reply), open: Some(events) };
        if self.commands.send(command).is_err() {
            return Err(RpcError::gone(""));
        }
        let result = answer.await.unwrap_or_else(|_| Err(RpcError::gone("")))?;
        Ok((result, receiver))
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.commands.send(ToServer::Notify { method: method.into(), params });
    }

    /// Answers a request of the app-server's.
    pub fn respond(&self, id: Value, result: Value) {
        let _ = self.commands.send(ToServer::Respond { id, result });
    }

    /// Kapelle is done with the thread for now: it is unsubscribed, and its receiver ends.
    pub fn drop_thread(&self, thread: &str) {
        let _ = self.commands.send(ToServer::Drop { thread: thread.into() });
    }
}

/// The steps of ending a process: stdin is closed first, then SIGTERM, then SIGKILL.
enum Closing {
    No,
    Closed { term_at: Instant },
    Terminated { kill_at: Instant },
    Killed,
}

struct State {
    stdin: Option<ChildStdin>,
    next_id: u64,
    /// Calls not answered yet, by id: where the answer goes, and for an `open`, where the
    /// thread's messages go.
    pending: HashMap<u64, (Option<Answer>, Option<UnboundedSender<FromServer>>)>,
    threads: HashMap<String, UnboundedSender<FromServer>>,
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

    async fn call(&mut self, method: &str, params: Value, reply: Option<Answer>, open: Option<UnboundedSender<FromServer>>) {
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
            ToServer::Drop { thread } => {
                if self.threads.remove(&thread).is_some() {
                    self.call("thread/unsubscribe", json!({ "threadId": thread }), None, None).await;
                }
            }
        }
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
                if let (Ok(result), Some(events)) = (&result, open)
                    && let Some(thread) = result["thread"]["id"].as_str()
                {
                    self.threads.insert(thread.to_string(), events);
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            (Some(method), id) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let thread = params["threadId"].as_str().and_then(|thread| self.threads.get(thread));
                match (thread, id) {
                    (Some(events), Some(id)) => {
                        let _ = events.send(FromServer::Request { id: id.clone(), method, params });
                    }
                    (Some(events), None) => {
                        let _ = events.send(FromServer::Notification { method, params });
                    }
                    (None, Some(id)) => {
                        let id = id.clone();
                        let error = json!({ "code": NO_SUCH_THREAD, "message": "Kapelle has no such thread" });
                        self.write(&json!({ "id": id, "error": error })).await;
                    }
                    (None, None) => log::debug!("codex: {method} for no thread of Kapelle's"),
                }
            }
            (None, None) => {}
        }
    }

    fn idle(&self) -> bool {
        self.threads.is_empty() && self.pending.is_empty()
    }
}

/// The process's life: lines out of it are routed, commands become lines into it, until its
/// stdout ends.
async fn run(mut child: Child, mut commands: UnboundedReceiver<ToServer>, client: Value, idle: Duration, graces: Graces, alive: Arc<AtomicBool>) {
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = tokio::spawn(last_lines(child.stderr.take().expect("stderr is piped")));
    let mut lines = BufReader::new(stdout).lines();
    let mut state = State { stdin: child.stdin.take(), next_id: 1, pending: HashMap::new(), threads: HashMap::new() };

    // Nothing else is sent until `initialize` is answered.
    let (reply, initialized) = oneshot::channel();
    state.call("initialize", client, Some(reply), None).await;
    let mut initialized = Some(initialized);
    let mut held: VecDeque<ToServer> = VecDeque::new();
    let mut failed: Option<String> = None;

    let mut closing = Closing::No;
    let mut idle_since: Option<Instant> = None;
    let mut listening = true;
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
        if matches!(closing, Closing::No) && initialized.is_none() {
            idle_since = match (state.idle() && held.is_empty(), idle_since) {
                (true, None) => Some(Instant::now()),
                (true, since) => since,
                (false, _) => None,
            };
        }
        let deadline = match &closing {
            Closing::Closed { term_at } => Some(*term_at),
            Closing::Terminated { kill_at } => Some(*kill_at),
            Closing::No => idle_since.map(|since| since + idle),
            Closing::Killed => None,
        };
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => state.line(&line).await,
                // The process closed its stdout: it is ending, or gone.
                _ => break,
            },
            command = commands.recv(), if listening => match command {
                Some(command) if initialized.is_some() => held.push_back(command),
                Some(command) => state.command(command).await,
                // Every handle is gone: nothing more can come.
                None => listening = false,
            },
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => match closing {
                // No thread for a while: it ends.
                Closing::No => {
                    alive.store(false, Ordering::SeqCst);
                    state.stdin = None;
                    closing = Closing::Closed { term_at: Instant::now() + graces.close };
                }
                Closing::Closed { .. } => {
                    terminate(&child);
                    closing = Closing::Terminated { kill_at: Instant::now() + graces.close };
                }
                Closing::Terminated { .. } | Closing::Killed => {
                    let _ = child.start_kill();
                    closing = Closing::Killed;
                }
            },
        }
    }
    alive.store(false, Ordering::SeqCst);
    state.stdin = None;
    let status = match tokio::time::timeout(graces.close, child.wait()).await {
        Ok(status) => status.ok(),
        Err(_) => {
            let _ = child.start_kill();
            child.wait().await.ok()
        }
    };
    let mut detail = match failed {
        Some(failed) => failed,
        None => strip_ansi(&stderr.await.unwrap_or_default()),
    };
    if detail.is_empty()
        && let Some(status) = status
        && !status.success()
        && matches!(closing, Closing::No)
    {
        detail = format!("Codex ended: {status}");
    }
    let detail = detail.trim().to_string();
    for (_, events) in state.threads.drain() {
        let _ = events.send(FromServer::Gone { detail: detail.clone() });
    }
    for (_, (reply, open)) in state.pending.drain() {
        if let Some(reply) = reply {
            let _ = reply.send(Err(RpcError::gone(&detail)));
        }
        if let Some(events) = open {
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
            if let Some(events) = open {
                let _ = events.send(FromServer::Gone { detail: detail.clone() });
            }
        }
    }
}

fn terminate(child: &Child) {
    if let Some(pid) = child.id() {
        // SAFETY: a signal to a process we started and haven't waited for yet, so the id is
        // still ours.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
}

/// The last few lines of a stream, read to its end.
async fn last_lines(stream: impl tokio::io::AsyncRead + Unpin) -> String {
    let mut lines = BufReader::new(stream).lines();
    let mut last = VecDeque::with_capacity(STDERR_LINES);
    while let Ok(Some(line)) = lines.next_line().await {
        if last.len() == STDERR_LINES {
            last.pop_front();
        }
        last.push_back(line);
    }
    Vec::from(last).join("\n")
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
