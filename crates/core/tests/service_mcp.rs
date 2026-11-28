//! The `kapelle` MCP server in the laptop's service: a connection shows a session's token first,
//! then speaks JSON-RPC a line at a time; `tools/call` is run on the thread's machine.

mod common;
mod remote_common;

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use common::{Harness, send};
use kapelle_core::model::{Id, Project};
use kapelle_core::protocol::Event;
use kapelle_core::protocol::Command;
use kapelle_core::remote::server::store::JobStore;
use remote_common::{MACHINE, Pc, Swap};
use serde_json::{Value, json};

/// A service whose agent keeps its first turn running, so the thread's session lives as long as
/// the test; and the PC it can reach as `PC`.
fn service(pc: &Pc) -> Harness {
    Harness::with_config("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer())
}

/// A thread in `project`, with its session started.
fn thread_in(h: &Harness, project: Id) -> Id {
    let thread = Id::new();
    h.send(send(thread, project, "Work."));
    h.wait_thread(thread, |view| view.turn_running);
    thread
}

/// A project in `folder` on the PC, once added.
fn project_on_pc(h: &Harness, folder: &std::path::Path) -> Id {
    h.send(Command::AddProject { path: folder.to_path_buf(), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let added: &Project = projects.iter().find(|p| p.id != h.project()).unwrap();
    assert_eq!(added.machine, MACHINE);
    added.id
}

/// A connection to the MCP socket that showed `token`.
struct Client {
    lines: BufReader<UnixStream>,
    stream: UnixStream,
}

impl Client {
    fn connect(h: &Harness, token: &str) -> Client {
        let mut stream = UnixStream::connect(h.mcp_socket()).expect("the service listens for MCP");
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        writeln!(stream, "{token}").unwrap();
        Client { lines: BufReader::new(stream.try_clone().unwrap()), stream }
    }

    fn write(&mut self, message: &Value) {
        writeln!(self.stream, "{message}").unwrap();
    }

    /// The next line, parsed.
    fn read(&mut self) -> Value {
        let mut line = String::new();
        let read = self.lines.read_line(&mut line).expect("a line in time");
        assert!(read > 0, "the connection ended");
        assert!(line.ends_with('\n'), "{line}");
        serde_json::from_str(&line).unwrap()
    }

    /// Sends a request and returns its response.
    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let response = self.read();
        assert_eq!((&response["jsonrpc"], &response["id"]), (&json!("2.0"), &json!(id)), "{response}");
        response
    }

    fn initialize(&mut self) -> Value {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        let response = self.request(1, "initialize", params);
        self.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        response
    }

    fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.request(id, "tools/call", json!({ "name": name, "arguments": arguments }))["result"].clone()
    }
}

/// Whether a connection showing `token` is closed at once.
fn refused(h: &Harness, token: &str) -> bool {
    let mut client = Client::connect(h, token);
    // Closed already, it may not take the ping.
    let _ = writeln!(client.stream, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
    let mut rest = String::new();
    match client.lines.read_line(&mut rest) {
        Ok(read) => read == 0,
        // Closed with the ping unread.
        Err(err) => err.kind() == ErrorKind::ConnectionReset,
    }
}

/// Base64 back to bytes, to check the encoder against.
fn unbase64(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let values: Vec<u32> = text.bytes().filter(|b| *b != b'=').map(|b| ALPHABET.iter().position(|a| *a == b).expect("a base64 letter") as u32).collect();
    let mut out = Vec::new();
    for chunk in values.chunks(4) {
        let n = chunk.iter().enumerate().fold(0, |n, (at, v)| n | v << (18 - 6 * at));
        out.extend(n.to_be_bytes()[1..chunk.len()].iter());
    }
    out
}

#[test]
fn mcp_initialize_and_list() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    let initialized = client.initialize();
    assert_eq!(
        initialized["result"],
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "kapelle", "version": env!("CARGO_PKG_VERSION") },
        })
    );
    assert_eq!(client.request(2, "ping", json!({}))["result"], json!({}));
    let listed = client.request(3, "tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Glob", "Grep", "Bash", "JobOutput", "JobStop", "Jobs"]);
    for tool in tools {
        assert!(tool["description"].as_str().is_some_and(|text| !text.is_empty()), "{tool}");
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
    }
    // Those that change nothing say so; the others say nothing.
    let annotated: Vec<(&str, &Value)> = tools.iter().filter(|tool| tool.get("annotations").is_some()).map(|tool| (tool["name"].as_str().unwrap(), &tool["annotations"])).collect();
    let read_only = json!({ "readOnlyHint": true });
    assert_eq!(annotated, [("Read", &read_only), ("Glob", &read_only), ("Grep", &read_only), ("JobOutput", &read_only), ("Jobs", &read_only)]);
    // The same token, made once for the thread.
    assert_eq!(h.mcp_token(thread), h.mcp_token(thread));
}

#[test]
fn mcp_call_reads_file_on_pc() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let folder = pc.folder("work");
    std::fs::write(folder.join("notes.txt"), "first\nsecond\n").unwrap();
    let project = project_on_pc(&h, &folder);
    let thread = thread_in(&h, project);
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let read = client.call(2, "Read", json!({ "file_path": folder.join("notes.txt") }));
    // As Claude Code numbers them: the end after the last newline is a line too.
    assert_eq!(read, json!({ "content": [{ "type": "text", "text": "1\tfirst\n2\tsecond\n3\t" }], "isError": false }));
    // Relative to the project's folder on the PC; a failure is the tool's, as an error result.
    let missing = client.call(3, "Read", json!({ "file_path": "nowhere.txt" }));
    let text = format!("File does not exist. Note: your current working directory is {}.", folder.display());
    assert_eq!(missing, json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
}

#[test]
fn mcp_call_in_a_local_project_is_an_error() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let read = client.call(2, "Read", json!({ "file_path": h.project_dir().join("a.txt") }));
    let text = "This thread's project is on this computer; the kapelle tools are for projects on another machine.";
    assert_eq!(read, json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
}

#[test]
fn mcp_call_on_a_machine_no_longer_configured_is_an_error() {
    let pc = Pc::start(MACHINE);
    let mut h = service(&pc);
    let folder = pc.folder("work");
    let project = project_on_pc(&h, &folder);
    // The machine is taken out of the settings.
    h.stop();
    std::fs::write(h.config_file(), "{}").unwrap();
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let thread = thread_in(&h, project);
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let read = client.call(2, "Read", json!({ "file_path": folder.join("notes.txt") }));
    let text = "This project's machine isn't in Kapelle's settings any more.";
    assert_eq!(read, json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
}

#[test]
fn mcp_unknown_token_closed() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let token = h.mcp_token(thread);
    assert!(refused(&h, "0123456789abcdef0123456789abcdef"));
    assert!(refused(&h, &token[1..]));
    assert!(!refused(&h, &token));
}

#[test]
fn mcp_token_ends_with_the_session() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer());
    let thread = Id::new();
    h.send(send(thread, h.project(), "Work."));
    h.wait_thread(thread, |view| !view.turn_running);
    // Asked before its idle session is closed (the harness closes it after 300 ms).
    let token = h.mcp_token(thread);
    assert!(!refused(&h, &token));
    common::eventually("the token is dropped with its session", || refused(&h, &token));
}

#[test]
fn mcp_token_ends_with_its_thread() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let token = h.mcp_token(thread);
    let mut client = Client::connect(&h, &token);
    client.initialize();
    h.send(Command::DeleteThread { thread });
    h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.is_empty()));
    // A connection made before can still talk, but its calls go nowhere.
    let read = client.call(2, "Read", json!({ "file_path": "a.txt" }));
    let text = "This Claude Code session has ended in Kapelle.";
    assert_eq!(read, json!({ "content": [{ "type": "text", "text": text }], "isError": true }));
    assert!(refused(&h, &token));
}

#[test]
fn mcp_unknown_method_error() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let response = client.request(2, "resources/list", json!({}));
    assert_eq!(response["error"]["code"], -32601, "{response}");
    assert!(response.get("result").is_none(), "{response}");
    // A notification is never answered, known or not: the next line is the ping's.
    client.write(&json!({ "jsonrpc": "2.0", "method": "notifications/whatever" }));
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    // An unknown tool is the caller's mistake.
    let unknown = client.request(4, "tools/call", json!({ "name": "Delete", "arguments": {} }));
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
}

#[test]
fn mcp_server_discover_probe_errors() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    // What Claude Code 2.1.332 sends first, before `initialize`.
    let probe = client.request(0, "server/discover", json!({}));
    assert_eq!(probe["error"]["code"], -32601, "{probe}");
    assert_eq!(client.initialize()["result"]["serverInfo"]["name"], "kapelle");
}

#[test]
fn mcp_image_result_is_base64() {
    let pc = Pc::start(MACHINE);
    let h = service(&pc);
    let folder = pc.folder("work");
    let mut png = Vec::new();
    let image = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8 * 80, y as u8 * 120, 7, 255]));
    image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    std::fs::write(folder.join("shot.png"), &png).unwrap();
    let project = project_on_pc(&h, &folder);
    let thread = thread_in(&h, project);
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let read = client.call(2, "Read", json!({ "file_path": "shot.png" }));
    assert_eq!(read["isError"], false, "{read}");
    let content = read["content"].as_array().unwrap();
    assert_eq!(content.len(), 1, "{read}");
    assert_eq!((&content[0]["type"], &content[0]["mimeType"]), (&json!("image"), &json!("image/png")));
    assert_eq!(unbase64(content[0]["data"].as_str().unwrap()), png);
}

/// What Kapelle says of a PC that answers as another computer.
const ANOTHER: &str = "PC answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Machines.";

/// A service with a project on `pc`, and a thread in it with its session started; reached
/// through `swap`, so the test can make the PC answer as another computer.
fn swapped_service(pc: &Pc, swap: &std::sync::Arc<Swap>) -> (Harness, Id) {
    let h = Harness::with_config("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), swap.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = thread_in(&h, project);
    (h, thread)
}

/// Waits for the PC to be refused.
fn refusal(h: &Harness) {
    h.wait(|e| matches!(e, Event::Machines { machines } if machines[0].reason.as_deref() == Some(ANOTHER)));
}

#[test]
fn mcp_call_to_a_refused_machine_fails_at_once() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let (h, thread) = swapped_service(&pc, &swap);
    swap.to(&other);
    refusal(&h);
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let asked = Instant::now();
    let read = client.call(2, "Read", json!({ "file_path": "notes.txt" }));
    assert!(asked.elapsed() < Duration::from_secs(2), "answered after {:?}", asked.elapsed());
    assert_eq!(read, json!({ "content": [{ "type": "text", "text": ANOTHER }], "isError": true }));
}

#[test]
fn mcp_call_waiting_when_its_machine_is_refused_fails() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let (h, thread) = swapped_service(&pc, &swap);
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    client.write(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "Bash", "arguments": { "command": "sleep 10" } } }));
    // Sent: the PC runs it.
    common::eventually("the command runs on the PC", || JobStore::open(&pc.paths.remote_database()).is_ok_and(|store| !store.running().is_empty()));
    swap.to(&other);
    refusal(&h);
    let answer = client.read();
    assert_eq!(answer["id"], 2, "{answer}");
    assert_eq!(answer["result"], json!({ "content": [{ "type": "text", "text": ANOTHER }], "isError": true }));
}
