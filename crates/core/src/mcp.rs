//! The `kapelle` MCP server: how an agent's session reaches Kapelle's own tools. A session of a
//! project on another machine is offered the nine tools of that machine; a session that isn't
//! itself a task is offered the task tools, to hand work to another agent; every session is
//! offered `request_secret`, to ask the user for a password or a token. The agent starts
//! `kapelle --mcp-bridge <socket> <token>` as a stdio MCP server ([`bridge`]). The bridge connects
//! to the service's socket, shows the token of the thread's session on the first line, and from
//! then on carries MCP's JSON-RPC both ways, one message a line.
//!
//! Here each connection is a task of its own. The service says, when the token is shown, which
//! tools the connection is offered. `initialize`, `ping` and `tools/list` are answered at once;
//! each `tools/call` gets a task of its own too, so a long call holds nothing else up. A call of
//! one of the nine goes to the thread's machine over the service's link: the service is asked
//! where the session's calls go and whether each may go (for an agent that doesn't ask the user
//! itself, it may hold the call until the user answers), and hears when each starts and ends. A
//! call of a task tool, or of `request_secret`, is the service's to answer.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use crate::config::ensure_private_dir;
use crate::model::Id;
use crate::remote::MAX_FRAME;
use crate::remote::link::{LinkHandle, RESULT_GONE};
use crate::remote::wire::{Block, Outcome, Reply, Request};
use crate::service::Internal;

/// The MCP version answered to a client that names none: the one Claude Code 2.1.332 asks for.
const MCP_VERSION: &str = "2025-11-25";
/// How long a connection has to show its token.
const TOKEN_WAIT: Duration = Duration::from_secs(10);
/// How long no connection is taken after one couldn't be: what failed it (no descriptors left)
/// lasts until something closes, and trying again at once would spin.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);
/// A token's line is short: a longer one isn't a token.
const MAX_TOKEN_LINE: usize = 128;
/// The longest message taken: a Write's whole file, escaped as JSON. The link couldn't carry more.
const MAX_LINE: usize = 2 * MAX_FRAME;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The nine tools of a project on another machine, as `tools/list` gives them.
static TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("tools/schemas.json")).expect("schemas.json is JSON"));
/// The five task tools, as `tools/list` gives them.
static TASK_TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("tools/task_schemas.json")).expect("task_schemas.json is JSON"));
/// `request_secret`, as `tools/list` gives it.
static SECRET_TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("tools/secret_schema.json")).expect("secret_schema.json is JSON"));

/// What a session's connection is offered.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Offer {
    /// The nine tools: the thread's project is on another machine.
    pub pc: bool,
    /// The task tools: the thread isn't itself a task.
    pub tasks: bool,
    /// `request_secret`: every thread is.
    pub secrets: bool,
}

impl Offer {
    /// The tools offered, as `tools/list` gives them: the nine first, then the task tools, then
    /// `request_secret`.
    fn tools(self) -> impl Iterator<Item = &'static Value> {
        let listed = |offered: bool, tools: &'static Value| tools.as_array().filter(|_| offered).into_iter().flatten();
        listed(self.pc, &TOOLS).chain(listed(self.tasks, &TASK_TOOLS)).chain(listed(self.secrets, &SECRET_TOOLS))
    }

    /// Whether any tool is: the session is given the server.
    pub(crate) fn any(self) -> bool {
        self.pc || self.tasks || self.secrets
    }

    fn offers(self, name: &str) -> bool {
        self.tools().any(|tool| tool["name"] == *name)
    }
}

/// Whether `name` is one of the nine tools of a project on another machine.
pub(crate) fn is_pc_tool(name: &str) -> bool {
    TOOLS.as_array().is_some_and(|tools| tools.iter().any(|tool| tool["name"] == *name))
}

/// Whether `name` is one of the tools the service answers itself: a task tool, or
/// `request_secret`. None of them is ever asked about: `request_secret` asks the user itself.
pub(crate) fn is_task_tool(name: &str) -> bool {
    [&TASK_TOOLS, &SECRET_TOOLS].into_iter().any(|listed| listed.as_array().is_some_and(|tools| tools.iter().any(|tool| tool["name"] == *name)))
}

/// Where a session's tool calls go.
pub(crate) struct Route {
    pub thread: Id,
    /// The link to the machine the thread's project is on.
    pub link: LinkHandle,
    /// The project's folder there.
    pub dir: String,
}

/// A token for a session's bridge: two v4 uuids' hex, 64 characters, 244 of their bits random.
pub(crate) fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// The socket file a service made, told from one put in its place later: its device, inode and
/// change time (an inode freed by removing the first can be the next one's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SocketFile(u64, u64, i64, i64);

impl SocketFile {
    fn of(socket: &Path) -> io::Result<SocketFile> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(socket)?;
        Ok(SocketFile(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
    }
}

/// Listens on `socket`, replacing one an earlier run left behind. One that answers is another
/// Kapelle's, using the same runtime folder: it is left alone, as removing it would leave that
/// Kapelle's agents without their tools. Its folder is the user's alone.
pub(crate) fn listen(socket: &Path) -> io::Result<(UnixListener, SocketFile)> {
    if let Some(folder) = socket.parent() {
        ensure_private_dir(folder)?;
    }
    match std::os::unix::net::UnixStream::connect(socket) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AddrInUse, "another Kapelle is listening there")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        // Left behind (refused), or something else in its place, which removing tells about.
        Err(_) => std::fs::remove_file(socket)?,
    }
    let listener = UnixListener::bind(socket)?;
    Ok((listener, SocketFile::of(socket)?))
}

/// Removes `socket` if it is still the file `ours` (`listen`), not one another Kapelle put there since.
pub(crate) fn remove_if_ours(socket: &Path, ours: SocketFile) -> io::Result<()> {
    match SocketFile::of(socket) {
        Ok(found) if found == ours => std::fs::remove_file(socket),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Takes the bridges' connections, each on a task of its own, for as long as the service runs.
pub(crate) async fn serve(listener: UnixListener, service: UnboundedSender<Internal>) {
    let listener = &listener;
    take_connections(move || listener.accept(), |(stream, _)| {
        tokio::spawn(connection(stream, service.clone()));
    })
    .await
}

/// Hands each connection `accept` takes to `take`, for good; after one it couldn't take, it waits
/// `ACCEPT_PAUSE` before the next.
async fn take_connections<T, Accepting: Future<Output = io::Result<T>>>(mut accept: impl FnMut() -> Accepting, mut take: impl FnMut(T)) {
    loop {
        match accept().await {
            Ok(accepted) => take(accepted),
            Err(err) => {
                log::warn!("mcp: couldn't take a connection: {err}; trying again in {} s", ACCEPT_PAUSE.as_secs());
                tokio::time::sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

/// `kapelle --mcp-bridge <socket> <token>`, what Claude Code starts as the `kapelle` MCP server:
/// connects to the service, shows the token, then copies stdin to the socket and the socket to
/// stdout until either ends.
pub async fn bridge(socket: &Path, token: &str) -> io::Result<()> {
    let (mut from_service, mut to_service) = UnixStream::connect(socket).await?.into_split();
    to_service.write_all(format!("{token}\n").as_bytes()).await?;
    let up = async {
        tokio::io::copy(&mut tokio::io::stdin(), &mut to_service).await?;
        Ok(())
    };
    let down = async {
        let mut stdout = tokio::io::stdout();
        let mut buf = vec![0; 64 * 1024];
        loop {
            let read = from_service.read(&mut buf).await?;
            if read == 0 {
                return Ok(());
            }
            stdout.write_all(&buf[..read]).await?;
            stdout.flush().await?;
        }
    };
    tokio::select! {
        done = up => done,
        done = down => done,
    }
}

/// The method by which a session's hook asks for the notes waiting for its agent: Kapelle's own,
/// not MCP's.
const NOTES: &str = "kapelle/notes";
/// How long the hook waits for its notes: past it, they wait in the queue, for after the turn.
const NOTES_WAIT: Duration = Duration::from_secs(5);

/// `kapelle --note-hook <socket> <token>`, what Claude Code runs after each tool call of a session
/// that has the `kapelle` server: given the hook's JSON `input`, the hook's answer carrying the
/// notes waiting for the agent (that jobs, or tasks, ended), taken from the service at `socket` as
/// the session with `token`; `None` when there are none, or on anything wrong. A subagent's call
/// gets none: a note is for the agent that started the work.
pub async fn note_hook(input: &str, socket: &Path, token: &str) -> Option<String> {
    let event = notes_wanted(input)?;
    let notes = match tokio::time::timeout(NOTES_WAIT, take_notes(socket, token)).await {
        Ok(Ok(notes)) => notes?,
        Ok(Err(err)) => {
            eprintln!("kapelle: no notes from {}: {err}", socket.display());
            return None;
        }
        Err(_) => return None,
    };
    Some(json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": notes } }).to_string())
}

/// The hook's event, if its `input` is one that notes go with: after a tool call of the session's
/// own agent, that succeeded or failed.
fn notes_wanted(input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let event = input["hook_event_name"].as_str().filter(|event| matches!(*event, "PostToolUse" | "PostToolUseFailure"))?;
    input.get("agent_id").is_none_or(Value::is_null).then(|| event.to_owned())
}

/// The notes waiting for the session with `token`, from the service at `socket`.
async fn take_notes(socket: &Path, token: &str) -> io::Result<Option<String>> {
    let (read, mut write) = UnixStream::connect(socket).await?.into_split();
    let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": NOTES });
    write.write_all(format!("{token}\n{ask}\n").as_bytes()).await?;
    let Some(line) = read_line(&mut BufReader::new(read), MAX_LINE).await? else {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the service closed the connection"));
    };
    let answer: Value = serde_json::from_slice(&line).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if let Some(error) = answer.get("error") {
        return Err(io::Error::other(error.to_string()));
    }
    Ok(answer["result"]["notes"].as_str().map(str::to_owned))
}

/// One bridge's connection, shared by its reader and its calls.
struct Connection {
    token: String,
    /// The tools this connection is offered, as the service said when the token was shown.
    offer: Offer,
    service: UnboundedSender<Internal>,
    writer: tokio::sync::Mutex<OwnedWriteHalf>,
    /// The calls still to be answered, by their request's id as JSON. A cancelled request leaves,
    /// and every one when the connection ends.
    waiting: Mutex<HashMap<String, Waiting>>,
}

/// A call still to be answered.
enum Waiting {
    /// A call of one of the nine, not sent yet: the service is asked whether it may go. Dropped,
    /// it lets go of the service's answer, which the service sees.
    Held { _let_go: oneshot::Sender<()> },
    /// A call of one of the nine, sent to the thread's machine.
    Pc,
    /// A task tool's call, or `request_secret`'s. Dropped, it lets go of the service's answer,
    /// which the service sees.
    Task { _let_go: oneshot::Sender<()> },
}

async fn connection(stream: UnixStream, service: UnboundedSender<Internal>) {
    let (read, write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let token = match tokio::time::timeout(TOKEN_WAIT, read_line(&mut reader, MAX_TOKEN_LINE)).await {
        Ok(Ok(Some(line))) => String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned(),
        Ok(Ok(None)) => return,
        Ok(Err(err)) => return log::warn!("mcp: a connection's first line isn't a token ({err}); closed"),
        Err(_) => return log::warn!("mcp: a connection showed no token in {} s; closed", TOKEN_WAIT.as_secs()),
    };
    let Some(offer) = ask(&service, |reply| Internal::McpHello { token: token.clone(), reply }).await.flatten() else {
        return log::warn!("mcp: a connection showed a token no session has; closed");
    };
    let connection = Arc::new(Connection { token, offer, service, writer: tokio::sync::Mutex::new(write), waiting: Mutex::default() });
    loop {
        match read_line(&mut reader, MAX_LINE).await {
            Ok(Some(line)) => connection.message(&line).await,
            Ok(None) => break,
            Err(err) => {
                log::warn!("mcp: {err}; the connection is closed");
                break;
            }
        }
    }
    // Calls still running can't be answered any more; the service's answers to task tools and held
    // calls are let go of.
    connection.waiting.lock().unwrap().clear();
    let _ = connection.writer.lock().await.shutdown().await;
}

/// The next line, without its newline; `None` at the end. A line over `max` bytes is an error.
async fn read_line(reader: &mut BufReader<OwnedReadHalf>, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    if (&mut *reader).take(max as u64 + 1).read_until(b'\n', &mut line).await? == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message over {max} bytes")));
    }
    Ok(Some(line))
}

impl Connection {
    async fn message(self: &Arc<Self>, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let message: Value = match serde_json::from_slice(line) {
            Ok(message) => message,
            Err(err) => return self.answer(&Value::Null, Err((PARSE_ERROR, format!("Not JSON: {err}")))).await,
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // Something else than a request, or a response: nothing is asked of the client.
            if !(message.get("result").is_some() || message.get("error").is_some()) {
                self.answer(&Value::Null, Err((INVALID_REQUEST, "Not a JSON-RPC request.".into()))).await;
            }
            return;
        };
        let params = message.get("params").unwrap_or(&Value::Null);
        // A notification: never answered.
        let Some(id) = message.get("id") else {
            if method == "notifications/cancelled"
                && let Some(request) = params.get("requestId")
            {
                self.cancelled(request).await;
            }
            return;
        };
        let result = match method {
            "initialize" => Ok(initialized(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.offer.tools().collect::<Vec<_>>() })),
            "tools/call" => return self.call(id, params).await,
            NOTES => {
                let notes = ask(&self.service, |reply| Internal::McpNotes { token: self.token.clone(), reply }).await.flatten();
                Ok(json!({ "notes": notes }))
            }
            _ => Err((METHOD_NOT_FOUND, format!("Method not found: {method}"))),
        };
        self.answer(id, result).await;
    }

    /// Starts a `tools/call` on a task of its own.
    async fn call(self: &Arc<Self>, id: &Value, params: &Value) {
        let name = params.get("name").and_then(Value::as_str);
        let Some(name) = name.filter(|name| self.offer.offers(name)) else {
            return self.answer(id, Err((INVALID_PARAMS, format!("Unknown tool: {}", name.unwrap_or_default())))).await;
        };
        let input = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(arguments) => arguments.clone(),
        };
        let key = id.to_string();
        if is_task_tool(name) {
            let (let_go, gone) = oneshot::channel();
            self.waiting.lock().unwrap().insert(key.clone(), Waiting::Task { _let_go: let_go });
            tokio::spawn(self.clone().run_task_tool(id.clone(), key, name.to_owned(), input, gone));
        } else {
            let (let_go, gone) = oneshot::channel();
            self.waiting.lock().unwrap().insert(key.clone(), Waiting::Held { _let_go: let_go });
            tokio::spawn(self.clone().run_call(id.clone(), key, name.to_owned(), input, gone));
        }
    }

    /// Has the service answer a task tool's call, and answers with that if the request is still
    /// waiting. Once `gone`, the request isn't: the service's answer is let go of, and the service
    /// is told to look (what it shows the user for the call, a secret's card, goes).
    async fn run_task_tool(self: Arc<Self>, id: Value, key: String, name: String, input: Value, gone: oneshot::Receiver<()>) {
        let asked = ask(&self.service, |reply| Internal::TaskTool { token: self.token.clone(), name, input, reply });
        // The question is dropped with the select: the service's answer is let go of before it looks.
        let answer = tokio::select! {
            answer = asked => Some(answer),
            _ = gone => None,
        };
        let Some(answer) = answer else {
            let _ = self.service.send(Internal::McpLetGo);
            return;
        };
        let result = match answer.unwrap_or_else(|| Err("Kapelle is quitting.".into())) {
            Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
            Err(message) => tool_error(&message),
        };
        self.answer_call(&id, &key, result).await;
    }

    /// Asks the service where the call goes and whether it may go, makes it there and answers with
    /// its outcome if the request is still waiting. Until the service says it may go, the request
    /// going away (`gone`) ends it, and the service is told to look; once sent, calls that went
    /// away keep waiting for their outcome, which the service is told of.
    async fn run_call(self: Arc<Self>, id: Value, key: String, name: String, input: Value, gone: oneshot::Receiver<()>) {
        let route = ask(&self.service, |reply| Internal::McpRoute { token: self.token.clone(), reply }).await;
        let Route { thread, link, dir } = match route.unwrap_or_else(|| Err("Kapelle is quitting.".into())) {
            Ok(route) => route,
            Err(message) => {
                self.answer_call(&id, &key, tool_error(&message)).await;
                return;
            }
        };
        let asked = ask(&self.service, |reply| Internal::McpMayRun { token: self.token.clone(), name: name.clone(), input: input.clone(), reply });
        // The question is dropped with the select: the service's answer is let go of before it looks.
        let may = tokio::select! {
            may = asked => Some(may),
            _ = gone => None,
        };
        let Some(may) = may else {
            let _ = self.service.send(Internal::McpLetGo);
            return;
        };
        if let Err(message) = may.unwrap_or_else(|| Err("Kapelle is quitting.".into())) {
            self.answer_call(&id, &key, tool_error(&message)).await;
            return;
        }
        // It goes: from here on it waits for its outcome. A request gone meanwhile isn't sent.
        match self.waiting.lock().unwrap().get_mut(&key) {
            Some(waiting) => *waiting = Waiting::Pc,
            None => return,
        }
        let (call, outcome) = link.call(Request::Tool { session: thread, dir, name: name.clone(), input: input.to_string() });
        let _ = self.service.send(Internal::ToolCallStarted { thread, call, name });
        let outcome = outcome.await.ok();
        let delivered = self.answer_call(&id, &key, call_result(outcome.as_ref())).await;
        let _ = self.service.send(Internal::ToolCallEnded { thread, call, outcome, delivered });
    }

    /// The agent gave up on a call: its answer isn't wanted any more. A task tool's call, and a
    /// call held for the user, let go of the service's answer, which drops what it held for it. A
    /// call sent to the thread's machine goes on, and its end is still heard of; if it waits for a
    /// machine that is away, the agent is told so, in case it still listens.
    async fn cancelled(&self, request: &Value) {
        let key = request.to_string();
        {
            let mut waiting = self.waiting.lock().unwrap();
            match waiting.get(&key) {
                None => return,
                Some(Waiting::Task { .. } | Waiting::Held { .. }) => {
                    waiting.remove(&key);
                    return;
                }
                Some(Waiting::Pc) => {}
            }
        }
        match ask(&self.service, |reply| Internal::McpAway { token: self.token.clone(), reply }).await.flatten() {
            Some(machine) => {
                self.answer_call(request, &key, tool_error(&format!("{machine} disconnected."))).await;
            }
            None => {
                self.waiting.lock().unwrap().remove(&key);
            }
        }
    }

    /// Answers a call if its request is still waiting; whether the answer went.
    async fn answer_call(&self, id: &Value, key: &str, result: Value) -> bool {
        let waiting = self.waiting.lock().unwrap().remove(key).is_some();
        waiting && self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result })).await
    }

    async fn answer(&self, id: &Value, result: Result<Value, (i64, String)>) {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        };
        self.write(&message).await;
    }

    /// Writes one message; whether it was written.
    async fn write(&self, message: &Value) -> bool {
        let mut line = message.to_string();
        line.push('\n');
        self.writer.lock().await.write_all(line.as_bytes()).await.is_ok()
    }
}

/// The answer to `initialize`: the client's own version of MCP, and tools.
fn initialized(params: &Value) -> Value {
    let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(MCP_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kapelle", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// A `tools/call` result from the machine's outcome; `None`: the call was given up.
fn call_result(outcome: Option<&Outcome>) -> Value {
    match outcome {
        Some(Outcome::Done(Reply::Tool(output))) => {
            let content: Vec<Value> = output
                .blocks
                .iter()
                .map(|block| match block {
                    Block::Text(text) => json!({ "type": "text", "text": text }),
                    Block::Image { mime, data } => json!({ "type": "image", "data": base64(data), "mimeType": mime }),
                })
                .collect();
            json!({ "content": content, "isError": output.is_error })
        }
        Some(Outcome::Failed { message }) => tool_error(message),
        Some(Outcome::Expired) => tool_error(RESULT_GONE),
        Some(Outcome::Done(_)) => tool_error("The other machine answered with something else than the tool's result."),
        None => tool_error("The call was given up before it was answered."),
    }
}

fn tool_error(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// Asks the service a question; `None` if it has ended.
async fn ask<T>(service: &UnboundedSender<Internal>, question: impl FnOnce(oneshot::Sender<T>) -> Internal) -> Option<T> {
    let (reply, answer) = oneshot::channel();
    service.send(question(reply)).ok()?;
    answer.await.ok()
}

/// Standard base64 (RFC 4648), padded.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (at, byte)| n | u32::from(*byte) << (16 - 8 * at));
        for at in 0..4 {
            out.push(if at <= chunk.len() { LETTERS[(n >> (18 - 6 * at) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;

    use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, duplex, split};
    use tokio::net::unix::OwnedReadHalf;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use tokio::time::timeout;

    use super::*;
    use crate::remote::PROTOCOL_VERSION;
    use crate::remote::frame::{read_frame, write_frame};
    use crate::remote::link::{Dial, LinkConfig, Streams, spawn_link};
    use crate::remote::wire::{CallId, Decoded, Hello, ToLaptop, ToPc, ToolOutput, decode, encode};

    const THREAD: Id = Id(uuid::Uuid::from_bytes([0x7e; 16]));

    #[test]
    fn base64_known_vectors() {
        // RFC 4648, section 10, and the two letters past `z` and `9`.
        let vectors: [(&[u8], &str); 9] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff], "+/8="),
            (&[0x00, 0x10, 0x83, 0x10, 0x51, 0x87, 0x20, 0x92, 0x8b, 0x30, 0xd3, 0x8f, 0x41, 0x14, 0x93, 0x51, 0x55, 0x97, 0x61, 0x96, 0x9b, 0x71, 0xd7, 0x9f, 0x82, 0x18, 0xa3, 0x92, 0x59, 0xa7, 0xa2, 0x9a, 0xab, 0xb2, 0xdb, 0xaf, 0xc3, 0x1c, 0xb3, 0xd3, 0x5d, 0xb7, 0xe3, 0x9e, 0xbb, 0xf3, 0xdf, 0xbf], "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"),
        ];
        for (bytes, text) in vectors {
            assert_eq!(base64(bytes), text, "{bytes:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_accept_pauses_taking_connections() {
        let start = tokio::time::Instant::now();
        let tries = Mutex::new(Vec::new());
        let mut taken = Vec::new();
        let accept = || {
            let mut tries = tries.lock().unwrap();
            let n = tries.len();
            tries.push((tokio::time::Instant::now() - start).as_secs());
            async move {
                match n {
                    0 | 3 => Err(io::Error::from_raw_os_error(libc::EMFILE)),
                    1 | 2 => Ok(n),
                    _ => std::future::pending().await,
                }
            }
        };
        let forever = timeout(Duration::from_secs(60), take_connections(accept, |n| taken.push(n))).await;
        assert!(forever.is_err(), "it takes connections for good");
        // A second after each failure; at once after each connection taken.
        assert_eq!(*tries.lock().unwrap(), [0, 1, 1, 1, 2]);
        assert_eq!(taken, [1, 2]);
    }

    #[test]
    fn tokens_are_long_and_new() {
        let (one, two) = (new_token(), new_token());
        assert_eq!(one.len(), 64);
        assert!(one.bytes().all(|b| b.is_ascii_hexdigit()), "{one}");
        assert_ne!(one, two);
    }

    #[tokio::test]
    async fn a_socket_that_answers_is_left_to_its_kapelle() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("run/mcp.sock");
        let (first, ours) = listen(&socket).unwrap();
        // A second Kapelle with the same runtime folder neither takes the socket nor removes it.
        let err = listen(&socket).err().expect("a second listener");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok(), "the first still answers");
        // One no one listens on any longer is replaced; the first's leaving then keeps the new one.
        drop(first);
        let (_second, theirs) = listen(&socket).unwrap();
        assert_ne!(ours, theirs);
        remove_if_ours(&socket, ours).unwrap();
        assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok(), "the second still answers");
        remove_if_ours(&socket, theirs).unwrap();
        assert!(!socket.exists());
        // Already gone: nothing to do.
        remove_if_ours(&socket, theirs).unwrap();
    }

    /// The one connection a link dials, whose other end the test plays the PC on.
    struct OneWay(Mutex<Option<DuplexStream>>);

    impl Dial for OneWay {
        fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
            let laptop = self.0.lock().unwrap().take();
            Box::pin(async move {
                let (read, write) = split(laptop.ok_or_else(|| io::Error::other("dialed again"))?);
                Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
            })
        }
    }

    /// The PC's end of the link.
    struct Pc(DuplexStream);

    impl Pc {
        /// The next call the laptop makes.
        async fn call(&mut self) -> (CallId, Request) {
            loop {
                let frame = timeout(Duration::from_secs(5), read_frame(&mut self.0)).await.expect("a call in time").unwrap().expect("a call");
                if let Ok(Decoded::Message(ToPc::Call { call, request })) = decode::<ToPc>(&frame) {
                    return (call, request);
                }
            }
        }

        async fn answer(&mut self, call: CallId, text: &str) {
            let outcome = Outcome::Done(Reply::Tool(ToolOutput::text(text)));
            write_frame(&mut self.0, &encode(&ToLaptop::Result { call, outcome })).await.unwrap();
        }
    }

    /// A link to a PC the test plays, connected.
    async fn link() -> (LinkHandle, Pc) {
        let (laptop, mut pc) = duplex(1 << 20);
        let (events, mut connected) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), Arc::new(OneWay(Mutex::new(Some(laptop)))), events);
        read_frame(&mut pc).await.unwrap().expect("the laptop's hello");
        let hello = Hello { machine: Id::new(), kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION };
        write_frame(&mut pc, &encode(&hello)).await.unwrap();
        connected.recv().await.expect("connected");
        tokio::spawn(async move { while connected.recv().await.is_some() {} });
        (link, Pc(pc))
    }

    /// Plays the service: `good` is the one session's token, offered every tool, and its calls go
    /// to `link`; a task tool's call is answered with its name and input, or an error for
    /// `task_cancel`. What it is told of the calls comes out of the receiver.
    fn service(link: Option<LinkHandle>) -> (UnboundedSender<Internal>, UnboundedReceiver<Internal>) {
        service_with(link, None)
    }

    /// As `service`, with the thread's machine `away` if it names one. A `task_wait` call isn't
    /// answered: it comes out of the receiver, its reply held there.
    fn service_with(link: Option<LinkHandle>, away: Option<&'static str>) -> (UnboundedSender<Internal>, UnboundedReceiver<Internal>) {
        let (service, mut asked) = unbounded_channel();
        let (told, heard) = unbounded_channel();
        tokio::spawn(async move {
            while let Some(question) = asked.recv().await {
                match question {
                    Internal::McpHello { token, reply } => {
                        let _ = reply.send((token == "good").then_some(Offer { pc: true, tasks: true, secrets: true }));
                    }
                    Internal::TaskTool { token, name, input, reply } => {
                        assert_eq!(token, "good");
                        if name == "task_wait" {
                            let _ = told.send(Internal::TaskTool { token, name, input, reply });
                            continue;
                        }
                        let _ = reply.send(if name == "task_cancel" { Err("No such task.".into()) } else { Ok(format!("{name} {input}")) });
                    }
                    Internal::McpRoute { reply, .. } => {
                        let route = link.clone().map(|link| Route { thread: THREAD, link, dir: "/w".into() });
                        let _ = reply.send(route.ok_or_else(|| "No machine.".to_owned()));
                    }
                    Internal::McpAway { reply, .. } => {
                        let _ = reply.send(away.map(str::to_owned));
                    }
                    // A command is the test's to allow or refuse; anything else runs unasked.
                    Internal::McpMayRun { token, name, input, reply } if name == "Bash" => {
                        let _ = told.send(Internal::McpMayRun { token, name, input, reply });
                    }
                    Internal::McpMayRun { reply, .. } => {
                        let _ = reply.send(Ok(()));
                    }
                    other => {
                        let _ = told.send(other);
                    }
                }
            }
        });
        (service, heard)
    }

    /// A bridge's end of a connection.
    struct Client {
        lines: BufReader<OwnedReadHalf>,
        writer: OwnedWriteHalf,
    }

    impl Client {
        /// Connected to a connection's task, having shown nothing yet.
        fn start(service: UnboundedSender<Internal>) -> Client {
            let (ours, theirs) = UnixStream::pair().unwrap();
            tokio::spawn(connection(theirs, service));
            let (read, writer) = ours.into_split();
            Client { lines: BufReader::new(read), writer }
        }

        async fn connect(service: UnboundedSender<Internal>) -> Client {
            let mut client = Client::start(service);
            client.line("good").await;
            client
        }

        async fn line(&mut self, line: &str) {
            self.writer.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        }

        async fn send(&mut self, message: Value) {
            self.line(&message.to_string()).await;
        }

        /// The next message within 5 s; `None` once the connection has ended.
        async fn read(&mut self) -> Option<Value> {
            self.read_within(Duration::from_secs(5)).await
        }

        async fn read_within(&mut self, within: Duration) -> Option<Value> {
            let mut line = String::new();
            let read = timeout(within, self.lines.read_line(&mut line)).await.expect("a line in time").unwrap();
            (read > 0).then(|| serde_json::from_str(&line).unwrap())
        }

        async fn ping(&mut self, id: u64) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "ping" })).await;
            assert_eq!(self.read().await, Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })));
        }

        async fn call_read(&mut self, id: u64) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "Read", "arguments": { "file_path": "a" } } })).await;
        }
    }

    async fn started(heard: &mut UnboundedReceiver<Internal>) -> CallId {
        match heard.recv().await {
            Some(Internal::ToolCallStarted { thread: THREAD, call, name }) if name == "Read" => call,
            _ => panic!("not the call's start"),
        }
    }

    async fn ended(heard: &mut UnboundedReceiver<Internal>) -> (CallId, Option<Outcome>, bool) {
        match heard.recv().await {
            Some(Internal::ToolCallEnded { thread: THREAD, call, outcome, delivered }) => (call, outcome, delivered),
            _ => panic!("not the call's end"),
        }
    }

    #[tokio::test]
    async fn a_call_holds_up_no_other_request() {
        let (link, mut pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_read(1).await;
        let (call, request) = pc.call().await;
        assert_eq!(request, Request::Tool { session: THREAD, dir: "/w".into(), name: "Read".into(), input: r#"{"file_path":"a"}"#.into() });
        assert_eq!(started(&mut heard).await, call);
        // Answered while the call waits.
        client.ping(2).await;
        pc.answer(call, "done").await;
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": "done" }], "isError": false } });
        assert_eq!(client.read().await, Some(answer));
        let (ended_call, outcome, delivered) = ended(&mut heard).await;
        assert_eq!((ended_call, delivered), (call, true));
        assert_eq!(outcome, Some(Outcome::Done(Reply::Tool(ToolOutput::text("done")))));
    }

    #[tokio::test]
    async fn a_call_whose_connection_ended_is_not_delivered() {
        let (link, mut pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_read(1).await;
        let (call, _) = pc.call().await;
        started(&mut heard).await;
        // The bridge's side ends; the connection's end closes too.
        client.writer.shutdown().await.unwrap();
        assert_eq!(client.read().await, None);
        // The outcome still comes, and the service is told it reached no one.
        pc.answer(call, "late").await;
        let (ended_call, outcome, delivered) = ended(&mut heard).await;
        assert_eq!((ended_call, delivered), (call, false));
        assert_eq!(outcome, Some(Outcome::Done(Reply::Tool(ToolOutput::text("late")))));
    }

    #[tokio::test]
    async fn a_cancelled_call_is_not_answered() {
        let (link, mut pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_read(1).await;
        let (call, _) = pc.call().await;
        started(&mut heard).await;
        client.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1, "reason": "gave up" } })).await;
        client.ping(2).await;
        pc.answer(call, "late").await;
        let (_, outcome, delivered) = ended(&mut heard).await;
        assert!(outcome.is_some() && !delivered);
        // Nothing came for the call: the next line is this ping's.
        client.ping(3).await;
    }

    #[tokio::test]
    async fn a_cancelled_task_tool_call_lets_go_of_its_answer() {
        // The thread's machine is away, which a call to it would be told; a task tool's isn't.
        let (service, mut heard) = service_with(None, Some("PC"));
        let mut client = Client::connect(service).await;
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "task_wait", "arguments": { "tasks": ["t"] } } })).await;
        let Some(Internal::TaskTool { name, mut reply, .. }) = heard.recv().await else { panic!("not the task tool's call") };
        assert_eq!(name, "task_wait");
        client.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1, "reason": "gave up" } })).await;
        // The service sees no one waits for the answer any more, and is told to look.
        timeout(Duration::from_secs(5), reply.closed()).await.expect("the answer let go of in time");
        assert!(matches!(heard.recv().await, Some(Internal::McpLetGo)));
        // Nothing came for the call: the next line is this ping's.
        client.ping(2).await;
    }

    impl Client {
        async fn call_bash(&mut self, id: u64) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "Bash", "arguments": { "command": "ls" } } })).await;
        }
    }

    /// The service asked whether the session's `Bash` call may run: its reply.
    async fn may_run(heard: &mut UnboundedReceiver<Internal>) -> oneshot::Sender<Result<(), String>> {
        match heard.recv().await {
            Some(Internal::McpMayRun { token, name, input, reply }) => {
                assert_eq!((token.as_str(), name.as_str(), input), ("good", "Bash", json!({ "command": "ls" })));
                reply
            }
            _ => panic!("not the call's question"),
        }
    }

    #[tokio::test]
    async fn a_call_held_for_the_user_goes_once_allowed() {
        let (link, mut pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_bash(1).await;
        let reply = may_run(&mut heard).await;
        // Answered while the call is held; nothing has gone to the machine.
        client.ping(2).await;
        assert!(heard.try_recv().is_err());
        reply.send(Ok(())).unwrap();
        let (call, request) = pc.call().await;
        assert_eq!(request, Request::Tool { session: THREAD, dir: "/w".into(), name: "Bash".into(), input: r#"{"command":"ls"}"#.into() });
        pc.answer(call, "a").await;
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": "a" }], "isError": false } });
        assert_eq!(client.read().await, Some(answer));
    }

    #[tokio::test]
    async fn a_call_the_user_refused_goes_nowhere() {
        let (link, _pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_bash(1).await;
        may_run(&mut heard).await.send(Err("The user said no.".into())).unwrap();
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": "The user said no." }], "isError": true } });
        assert_eq!(client.read().await, Some(answer));
        client.ping(2).await;
        // It never started.
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_held_call_given_up_on_lets_go_of_its_wait() {
        let (link, _pc) = link().await;
        let (service, mut heard) = service(Some(link));
        let mut client = Client::connect(service).await;
        client.call_bash(1).await;
        let mut reply = may_run(&mut heard).await;
        client.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1, "reason": "gave up" } })).await;
        // The service sees no one waits for its answer, and is told to look.
        timeout(Duration::from_secs(5), reply.closed()).await.expect("the wait let go of in time");
        assert!(matches!(heard.recv().await, Some(Internal::McpLetGo)));
        // Nothing came for the call: the next line is this ping's.
        client.ping(2).await;
        // The same with the connection's end.
        client.call_bash(3).await;
        let mut reply = may_run(&mut heard).await;
        client.writer.shutdown().await.unwrap();
        timeout(Duration::from_secs(5), reply.closed()).await.expect("the wait let go of in time");
        assert!(matches!(heard.recv().await, Some(Internal::McpLetGo)));
    }

    #[tokio::test]
    async fn a_call_with_nowhere_to_go_is_an_error_result() {
        let (service, mut heard) = service(None);
        let mut client = Client::connect(service).await;
        client.call_read(1).await;
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": "No machine." }], "isError": true } });
        assert_eq!(client.read().await, Some(answer));
        // Nothing was sent, so nothing started.
        client.ping(2).await;
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_task_tool_is_answered_by_the_service() {
        let (service, mut heard) = service(None);
        let mut client = Client::connect(service).await;
        client.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "task_status", "arguments": { "tasks": ["t"] } } })).await;
        let answer = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": r#"task_status {"tasks":["t"]}"# }], "isError": false } });
        assert_eq!(client.read().await, Some(answer));
        client.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "task_cancel" } })).await;
        let answer = json!({ "jsonrpc": "2.0", "id": 2, "result": { "content": [{ "type": "text", "text": "No such task." }], "isError": true } });
        assert_eq!(client.read().await, Some(answer));
        // Neither went to a machine.
        client.ping(3).await;
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn an_offer_lists_its_tools_in_order() {
        let names = |offer: Offer| offer.tools().map(|tool| tool["name"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(names(Offer::default()), Vec::<&str>::new());
        assert!(!Offer::default().any());
        assert_eq!(names(Offer { pc: false, tasks: true, secrets: true }), ["agents", "delegate_task", "task_status", "task_wait", "task_cancel", "request_secret"]);
        assert_eq!(names(Offer { pc: true, tasks: false, secrets: false }), ["Read", "Edit", "Write", "Glob", "Grep", "Bash", "JobOutput", "JobStop", "Jobs", "Screenshot"]);
        assert_eq!(names(Offer { pc: false, tasks: false, secrets: true }), ["request_secret"]);
        let pc = Offer { pc: true, tasks: false, secrets: true };
        assert!(pc.offers("Read") && pc.offers("request_secret") && !pc.offers("agents"));
        assert!(is_task_tool("request_secret") && !is_pc_tool("request_secret"));
    }

    #[tokio::test]
    async fn notifications_and_responses_are_not_answered() {
        let (service, _heard) = service(None);
        let mut client = Client::connect(service).await;
        client.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
        client.send(json!({ "jsonrpc": "2.0", "id": 9, "result": {} })).await;
        client.line("").await;
        client.ping(1).await;
    }

    #[tokio::test]
    async fn what_isnt_json_rpc_is_an_error() {
        let (service, _heard) = service(None);
        let mut client = Client::connect(service).await;
        client.line("not json").await;
        assert_eq!(client.read().await.unwrap()["error"]["code"], PARSE_ERROR);
        client.send(json!([1, 2])).await;
        assert_eq!(client.read().await.unwrap()["error"]["code"], INVALID_REQUEST);
        // The connection carries on.
        client.ping(1).await;
    }

    #[tokio::test]
    async fn a_bad_first_line_closes_the_connection() {
        for first in ["bad".to_owned(), "x".repeat(MAX_TOKEN_LINE + 1)] {
            let (service, _heard) = service(None);
            let mut client = Client::start(service);
            client.line(&first).await;
            client.ping_unanswered().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_shows_no_token_is_closed() {
        let (service, _heard) = service(None);
        let mut client = Client::start(service);
        assert_eq!(client.read_within(TOKEN_WAIT + Duration::from_secs(1)).await, None);
    }

    impl Client {
        /// A ping, and the connection's end instead of its answer.
        async fn ping_unanswered(&mut self) {
            let _ = self.writer.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n").await;
            let mut rest = String::new();
            match timeout(Duration::from_secs(5), self.lines.read_line(&mut rest)).await.expect("the end in time") {
                Ok(read) => assert_eq!(read, 0, "{rest}"),
                Err(err) => assert_eq!(err.kind(), io::ErrorKind::ConnectionReset, "{err}"),
            }
        }
    }
}
