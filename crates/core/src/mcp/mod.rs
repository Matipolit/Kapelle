//! The `kapelle` MCP server: how an agent's session reaches Kapelle's own tools. A session of a
//! project on another machine is offered the ten tools of that machine; a session that isn't
//! itself a task is offered the task tools, to hand work to another agent; every session is
//! offered `request_secret`, to ask the user for a password or a token. The agent starts
//! `kapelle --mcp-bridge <socket> <token>` as a stdio MCP server ([`bridge`]). The bridge connects
//! to the service's socket, shows the token of the thread's session on the first line, and from
//! then on carries MCP's JSON-RPC both ways, one message a line.
//!
//! Here each connection is a task of its own. The service says, when the token is shown, which
//! tools the connection is offered. `initialize`, `ping` and `tools/list` are answered at once;
//! each `tools/call` gets a task of its own too, so a long call holds nothing else up. A call of
//! one of the ten goes to the thread's machine over the service's link: the service is asked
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
use crate::machine::MAX_FRAME;
use crate::machine::link::{LinkHandle, RESULT_GONE};
use crate::machine::wire::{Outcome, Reply, Request};
use crate::machine::output::Block;
use crate::service::Internal;

/// The method by which a session's hook asks for the notes waiting for its agent: Kapelle's own,
/// not MCP's.
const NOTES: &str = "kapelle/notes";

mod bridge;
mod connection;

pub use bridge::{bridge, note_hook};
use connection::*;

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

/// The ten tools of a project on another machine, as `tools/list` gives them.
static TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../machine/tools/schemas.json")).expect("schemas.json is JSON"));
/// The five task tools, as `tools/list` gives them.
static TASK_TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("task_schemas.json")).expect("task_schemas.json is JSON"));
/// `request_secret`, as `tools/list` gives it.
static SECRET_TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("secret_schema.json")).expect("secret_schema.json is JSON"));

/// What a session's connection is offered.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Offer {
    /// The ten tools: the thread's project is on another machine.
    pub pc: bool,
    /// The task tools: the thread isn't itself a task.
    pub tasks: bool,
    /// `request_secret`: every thread is.
    pub secrets: bool,
}

impl Offer {
    /// The tools offered, as `tools/list` gives them: the ten first, then the task tools, then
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

/// Whether `name` is one of the ten tools of a project on another machine.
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

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;

    use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, duplex, split};
    use tokio::net::unix::OwnedReadHalf;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use tokio::time::timeout;

    use super::*;
    use crate::machine::PROTOCOL_VERSION;
    use crate::machine::frame::{read_frame, write_frame};
    use crate::machine::link::{Dial, LinkConfig, Streams, spawn_link};
    use crate::machine::wire::{CallId, Decoded, Hello, ToLaptop, ToPc, decode, encode};
    use crate::machine::output::ToolOutput;

    const THREAD: Id = Id(uuid::Uuid::from_bytes([0x7e; 16]));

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
