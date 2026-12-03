//! What the tests of the `kapelle` MCP server share: a thread with its session started, and a
//! connection to the server.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use kapelle_core::model::Id;
use serde_json::{Value, json};

use super::{Harness, send};

/// A thread in `project`, with its session started.
pub fn thread_in(h: &Harness, project: Id) -> Id {
    let thread = Id::new();
    h.send(send(thread, project, "Work."));
    h.wait_thread(thread, |view| view.turn_running);
    thread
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
        let mut line = String::new();
        let read = self.lines.read_line(&mut line).expect("a line in time");
        assert!(read > 0, "the connection ended");
        assert!(line.ends_with('\n'), "{line}");
        serde_json::from_str(&line).unwrap()
    }

    /// Sends a request and returns its response.
    pub fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let response = self.read();
        assert_eq!((&response["jsonrpc"], &response["id"]), (&json!("2.0"), &json!(id)), "{response}");
        response
    }

    pub fn initialize(&mut self) -> Value {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        let response = self.request(1, "initialize", params);
        self.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        response
    }

    /// A `tools/call`'s result.
    pub fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.request(id, "tools/call", json!({ "name": name, "arguments": arguments }))["result"].clone()
    }
}
