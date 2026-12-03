//! What the tests of the `kapelle` MCP server share: a thread with its session started, and a
//! connection to the server.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::protocol::Event;
use serde_json::{Value, json};

use super::{Harness, send};

/// A thread in `project`, with its session started.
pub fn thread_in(h: &Harness, project: Id) -> Id {
    let thread = Id::new();
    h.send(send(thread, project, "Work."));
    h.wait_thread(thread, |view| view.turn_running);
    thread
}

/// A thread in `project` whose first turn has ended and whose session has closed since (an idle
/// one is closed 300 ms after its turn), for a scenario whose turn ends. The token it is given from
/// then on stays good: the server checks it on every call, and nothing drops it until the thread
/// has a session again.
pub fn idle_thread_in(h: &Harness, project: Id) -> Id {
    let thread = thread_in(h, project);
    // A session's end is told as its background work, gone with it, after its token is dropped;
    // the scenarios these tests play have no background work to tell of before that.
    h.seen_or_wait(|e| matches!(e, Event::Background { thread: ended, .. } if *ended == thread));
    thread
}

/// A connection for `thread`'s session, initialized. A session that has just ended takes its
/// token with it (an idle one is closed 300 ms after its turn): a connection refused for that
/// is made again with the token the thread has now.
pub fn connect(h: &Harness, thread: Id) -> Client {
    for _ in 0..5 {
        let token = h.mcp_token(thread);
        let mut client = Client::connect(h, &token);
        // Still the thread's once initialized: dropped meanwhile, its calls would go nowhere.
        if client.try_initialize().is_some() && h.mcp_token(thread) == token {
            return client;
        }
    }
    panic!("the server refused every connection for {thread}");
}

/// A connection to the MCP socket that showed `token`.
pub struct Client {
    pub lines: BufReader<UnixStream>,
    pub stream: UnixStream,
}

impl Client {
    pub fn connect(h: &Harness, token: &str) -> Client {
        let mut stream = UnixStream::connect(h.mcp_socket()).expect("the service listens for MCP");
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        writeln!(stream, "{token}").unwrap();
        Client { lines: BufReader::new(stream.try_clone().unwrap()), stream }
    }

    pub fn write(&mut self, message: &Value) {
        writeln!(self.stream, "{message}").unwrap();
    }

    /// The next line, parsed.
    pub fn read(&mut self) -> Value {
        self.try_read().expect("the connection ended")
    }

    /// The next line, parsed; `None` if the server closed the connection, with what was sent
    /// to it read or not.
    pub fn try_read(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) => return None,
            Err(err) if err.kind() == ErrorKind::ConnectionReset => return None,
            read => read.expect("a line in time"),
        };
        assert!(line.ends_with('\n'), "{line}");
        Some(serde_json::from_str(&line).unwrap())
    }

    /// Sends a request and returns its response.
    pub fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let response = self.read();
        assert_eq!((&response["jsonrpc"], &response["id"]), (&json!("2.0"), &json!(id)), "{response}");
        response
    }

    pub fn initialize(&mut self) -> Value {
        self.try_initialize().expect("the connection ended")
    }

    /// As `initialize`; `None` if the server closed the connection instead, as it does for a
    /// token it doesn't know.
    pub fn try_initialize(&mut self) -> Option<Value> {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params });
        // Closed already, it may not take what is written.
        writeln!(self.stream, "{request}").ok()?;
        let response = self.try_read()?;
        assert_eq!((&response["jsonrpc"], &response["id"]), (&json!("2.0"), &json!(1)), "{response}");
        writeln!(self.stream, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).ok()?;
        Some(response)
    }

    /// A `tools/call`'s result.
    pub fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.request(id, "tools/call", json!({ "name": name, "arguments": arguments }))["result"].clone()
    }
}
