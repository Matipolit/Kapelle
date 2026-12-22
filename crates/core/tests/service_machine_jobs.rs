//! Jobs on the PC in the threads that started them: a job's end wakes its thread with a note, as
//! Claude Code's own background shells do, and Stop kills the thread's commands there but not its
//! jobs. The agent is the fake Claude (`scenarios/pc_jobs.json`): its first turn waits for an
//! approval the test gives, so the test makes the agent's tool calls itself, through the MCP socket.

use crate::common;
use crate::machine_common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Harness, closed_sessions, send, session_argvs, user_texts};
use kapelle_core::model::{Id, ItemBody, QueuedMessage, ThreadState};
use kapelle_core::protocol::{Command, Event, ThreadView};
use kapelle_core::machine::server::store::JobStore;
use kapelle_core::machine::job::{JobInfo, JobStatus};
use kapelle_core::service::agent_note;
use machine_common::{Flaky, Gate, MACHINE, Older, Pc, Swap};
use serde_json::{Value, json};

/// What the background jobs here run: they wait for `go` in the project's folder, then write 30 lines.
/// Each loop waiting for a file also ends once the folder is gone, so a test that fails leaves none.
pub(crate) const WAIT_FOR_GO: &str = "until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done; seq 1 30";

fn config() -> Value {
    json!({ "machines": [{ "name": "PC", "ssh": "pc" }] })
}

/// A laptop service reaching the PC as `PC`, with a project in the PC's folder `work`.
struct Setup {
    h: Harness,
    project: Id,
    folder: PathBuf,
    pc: Pc,
}

impl Setup {
    fn new() -> Setup {
        let pc = Pc::start(MACHINE);
        let h = Harness::with_config("pc_jobs", config(), pc.dialer());
        Setup::with(pc, h)
    }

    /// Reached through `gate`, which the test can close.
    fn gated() -> (Setup, Arc<Gate>) {
        let pc = Pc::start(MACHINE);
        let gate = Gate::new(&pc);
        let h = Harness::with_config("pc_jobs", config(), gate.dialer());
        (Setup::with(pc, h), gate)
    }

    /// Reached through `gate`, as a PC older than the size of a job's output answers.
    fn older() -> (Setup, Arc<Gate>) {
        let pc = Pc::start(MACHINE);
        let gate = Gate::new(&pc);
        let h = Harness::with_config("pc_jobs", config(), Older::new(gate.clone()).dialer());
        (Setup::with(pc, h), gate)
    }

    fn with(pc: Pc, h: Harness) -> Setup {
        let folder = pc.folder("work");
        h.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some("PC".into()), screen: false });
        let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
        let Event::Sidebar { projects, .. } = event else { unreachable!() };
        let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
        Setup { h, project, folder, pc }
    }

    /// A thread, open, whose first turn waits for the approval returned; and a connection to the
    /// `kapelle` tools as its agent.
    fn begin(&self) -> (Id, Id, Client) {
        let thread = Id::new();
        self.h.send(Command::OpenThread { thread });
        self.h.send(send(thread, self.project, "Work."));
        let asked = self.h.wait(|e| added(e, |body| matches!(body, ItemBody::Approval { .. })));
        let Event::ItemAdded { item } = asked else { unreachable!() };
        let mut client = Client::connect(&self.h, &self.h.mcp_token(thread));
        client.initialize();
        (thread, item.id, client)
    }

    /// Gives the approval the first turn waits for: the turn ends.
    fn approve(&self, thread: Id, approval: Id) {
        self.h.send(Command::AnswerApproval { thread, item: approval, allow: true });
        self.h.wait_thread(thread, |view| !view.turn_running);
    }

    /// Lets the jobs waiting for it end.
    fn go(&self) {
        std::fs::write(self.folder.join("go"), "").unwrap();
    }

    /// The PC's record of its jobs, oldest first.
    fn pc_jobs(&self) -> Vec<JobInfo> {
        let (mut jobs, _) = JobStore::open(&self.pc.paths.remote_database()).unwrap().jobs_page(None, 0);
        jobs.reverse();
        jobs
    }

    fn pc_job(&self, job: Id) -> JobInfo {
        self.pc_jobs().into_iter().find(|info| info.id == job).expect("the PC knows the job")
    }

    /// The next note added to the open thread: its title and text.
    fn note(&self) -> (String, String) {
        let event = self.h.wait(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. })));
        let Event::ItemAdded { item } = event else { unreachable!() };
        let ItemBody::JobNote { title, text, .. } = item.body else { unreachable!() };
        (title, text)
    }

    /// Whether a note was added to the open thread so far.
    fn noted(&self) -> bool {
        self.h.history().iter().any(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. })))
    }

    fn machine_jobs(&self, count: u32) {
        self.h.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].jobs_running == count));
    }
}

pub(crate) fn added(event: &Event, wanted: impl Fn(&ItemBody) -> bool) -> bool {
    matches!(event, Event::ItemAdded { item } if wanted(&item.body))
}

fn queue_changed(event: &Event, wanted: impl Fn(&[QueuedMessage]) -> bool) -> bool {
    matches!(event, Event::QueueChanged { queue, .. } if wanted(queue))
}

/// The open thread's queue as the window was last shown it.
fn last_queue(h: &Harness) -> Vec<QueuedMessage> {
    let shown = h.history().into_iter().filter_map(|e| match e {
        Event::QueueChanged { queue, .. } => Some(queue),
        _ => None,
    });
    shown.last().unwrap_or_default()
}

/// Waits up to 5 s for `done`.
pub(crate) fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A connection to the MCP socket that showed `token`.
pub(crate) struct Client {
    lines: BufReader<UnixStream>,
    stream: UnixStream,
}

impl Client {
    pub(crate) fn connect(h: &Harness, token: &str) -> Client {
        let mut stream = UnixStream::connect(h.mcp_socket()).expect("the service listens for MCP");
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        writeln!(stream, "{token}").unwrap();
        Client { lines: BufReader::new(stream.try_clone().unwrap()), stream }
    }

    fn write(&mut self, message: &Value) {
        writeln!(self.stream, "{message}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        let read = self.lines.read_line(&mut line).expect("a line in time");
        assert!(read > 0, "the connection ended");
        serde_json::from_str(&line).unwrap()
    }

    pub(crate) fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let response = self.read();
        assert_eq!(response["id"], json!(id), "{response}");
        response
    }

    pub(crate) fn initialize(&mut self) {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2.1.332" } });
        self.request(1, "initialize", params);
        self.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    /// Starts a Bash call without waiting for its answer.
    pub(crate) fn start_bash(&mut self, id: u64, arguments: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "Bash", "arguments": arguments } }));
    }

    /// Claude Code gives up on a call.
    fn cancel(&mut self, id: u64) {
        self.write(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id, "reason": "gave up" } }));
    }

    /// A round trip: what was sent before has been read.
    pub(crate) fn ping(&mut self, id: u64) {
        assert_eq!(self.request(id, "ping", json!({}))["result"], json!({}));
    }

    /// Calls the tool `name`: the text it answers.
    pub(crate) fn call(&mut self, id: u64, name: &str, arguments: Value) -> String {
        let result = self.request(id, "tools/call", json!({ "name": name, "arguments": arguments }))["result"].clone();
        result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{result}")).to_owned()
    }

    /// Asks for the notes waiting for the agent, as its hook does after a tool call.
    fn notes(&mut self, id: u64) -> Value {
        self.request(id, "kapelle/notes", json!({}))["result"]["notes"].clone()
    }

    /// Starts `command` in the background as `label`; its job.
    pub(crate) fn background(&mut self, id: u64, label: &str, command: &str) -> Id {
        let result = self.request(id, "tools/call", json!({ "name": "Bash", "arguments": { "command": command, "description": label, "run_in_background": true } }))["result"].clone();
        let text = result["content"][0]["text"].as_str().unwrap();
        let id = text.split_once("ID: ").and_then(|(_, rest)| rest.split_once('.')).map(|(id, _)| id).unwrap_or_else(|| panic!("{text}"));
        id.parse().unwrap()
    }
}

/// A note's title and text for one job of `WAIT_FOR_GO` labelled `label` that ended well: its
/// duration is the one the title gives.
pub(crate) fn one_job_note(title: &str, label: &str, job: Id) -> String {
    let duration = title.strip_prefix(&format!("job `{label}` ended, exit 0, ")).unwrap_or_else(|| panic!("{title}"));
    assert!(duration.ends_with(" s"), "{title}");
    let lines: Vec<String> = (11..=30).map(|n| n.to_string()).collect();
    format!(
        "Job `{label}` ({job}) ended: exit 0, after {duration}. Command: {WAIT_FOR_GO}\nLast 20 lines of output:\n```\n{}\n```\n\nRead the rest with the JobOutput tool.",
        lines.join("\n")
    )
}

fn view(h: &Harness, thread: Id) -> ThreadView {
    h.sidebar().1.into_iter().find(|view| view.thread.id == thread).expect("the thread is in the sidebar")
}

#[test]
fn background_job_end_queues_note_when_idle() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    // The idle process is closed meanwhile, as any is.
    eventually("the idle session is closed", || closed_sessions(&s.h.log()) == 1);
    s.go();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    // The agent gets the text, in a process carrying the conversation on.
    eventually("the note reaches the agent", || user_texts(&s.h.log()) == ["Work.", agent_note(&text).as_str()]);
    let argvs = session_argvs(&s.h.log());
    assert_eq!(argvs.len(), 2);
    assert!(argvs[1].iter().any(|arg| arg == "--resume"), "{:?}", argvs[1]);
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 0);
    // Sent at once: it never waited in the queue.
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| !queue.is_empty())));
}

#[test]
fn note_waits_for_running_turn() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.go();
    // The turn still runs: the note waits its turn, as a message would.
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    let (title, held) = (queue[0].note.clone().expect("a note"), queue[0].held);
    assert!(!held);
    assert_eq!(queue[0].text, one_job_note(&title, "wait", job));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
    s.h.send(Command::AnswerApproval { thread, item: approval, allow: true });
    let (noted, text) = s.note();
    assert_eq!(noted, title);
    eventually("the note reaches the agent", || user_texts(&s.h.log()) == ["Work.", agent_note(&text).as_str()]);
    assert_eq!(session_argvs(&s.h.log()).len(), 1);
}

#[test]
fn a_job_whose_end_the_agent_read_gets_no_note() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.go();
    // The agent waits for it, and reads that it ended: a note would tell it nothing.
    let read = client.call(3, "JobOutput", json!({ "job_id": job.to_string(), "block": true, "timeout_ms": 10000 }));
    assert!(read.starts_with("status: exit 0\n"), "{read}");
    s.h.wait_thread(thread, |view| view.jobs_running == 0 && view.thread.pc_jobs.is_empty());
    s.h.settle(Duration::from_millis(2500));
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| !queue.is_empty())));
    s.approve(thread, approval);
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn a_queued_note_goes_once_the_agent_reads_its_job() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.go();
    s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let read = client.call(3, "JobOutput", json!({ "job_id": job.to_string() }));
    assert!(read.starts_with("status: exit 0\n"), "{read}");
    s.h.wait(|e| queue_changed(e, |queue| queue.is_empty()));
    s.approve(thread, approval);
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn a_queued_note_of_two_jobs_keeps_the_one_not_read() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let one = client.background(2, "one", WAIT_FOR_GO);
    let two = client.background(3, "two", WAIT_FOR_GO);
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert_eq!(queue[0].note.as_deref(), Some("2 jobs ended"));
    // The agent reads that one ended: the note tells of the other alone.
    client.call(4, "JobOutput", json!({ "job_id": one.to_string() }));
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1 && queue[0].note.as_deref() != Some("2 jobs ended")));
    let Event::QueueChanged { queue: retold, .. } = event else { unreachable!() };
    assert_eq!(retold[0].id, queue[0].id);
    let title = retold[0].note.clone().unwrap();
    assert_eq!(retold[0].text, one_job_note(&title, "two", two));
    s.h.send(Command::AnswerApproval { thread, item: approval, allow: true });
    let (noted, text) = s.note();
    assert_eq!((noted, text.as_str()), (title, retold[0].text.as_str()));
}

#[test]
fn a_job_the_agent_stopped_gets_no_note() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    let said = client.call(3, "JobStop", json!({ "job_id": job.to_string() }));
    assert_eq!(said, format!("Stopped job {job}."));
    eventually("the job is stopped", || matches!(s.pc_job(job).status, JobStatus::Killed { .. }));
    s.h.wait_thread(thread, |view| view.jobs_running == 0 && view.thread.pc_jobs.is_empty());
    s.h.settle(Duration::from_millis(2500));
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| !queue.is_empty())));
    s.approve(thread, approval);
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
}

#[test]
fn a_job_read_by_another_thread_is_still_noted() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    let (other, _other_approval, mut other_client) = s.begin();
    s.h.send(Command::OpenThread { thread });
    s.go();
    other_client.call(3, "JobOutput", json!({ "job_id": job.to_string(), "block": true, "timeout_ms": 10000 }));
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    assert_ne!(other, thread);
}

#[test]
fn the_hook_takes_the_notes_inside_the_turn() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    // Nothing waits yet.
    let mut hook = Client::connect(&s.h, &s.h.mcp_token(thread));
    assert_eq!(hook.notes(1), Value::Null);
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    let text = queue[0].text.clone();
    assert_eq!(text, one_job_note(queue[0].note.as_ref().unwrap(), "wait", job));
    // After the agent's next tool call: the note goes to it then, not after its turn.
    assert_eq!(hook.notes(2), json!(agent_note(&text)));
    s.h.wait(|e| queue_changed(e, |queue| queue.is_empty()));
    let event = s.h.seen_or_wait(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. })));
    let Event::ItemAdded { item } = event else { unreachable!() };
    assert_eq!(item.body, ItemBody::JobNote { title: queue[0].note.clone().unwrap(), text: text.clone(), in_turn: true });
    // Once.
    assert_eq!(hook.notes(3), Value::Null);
    s.approve(thread, approval);
    s.h.settle(Duration::from_millis(500));
    assert_eq!(notes(&s.h), 1);
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn the_hook_leaves_a_held_note_alone() {
    let s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.h.send(Command::Stop { thread });
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert!(queue[0].held);
    let mut hook = Client::connect(&s.h, &s.h.mcp_token(thread));
    assert_eq!(hook.notes(1), Value::Null);
    s.h.settle(Duration::from_millis(300));
    assert!(!s.noted());
    assert_eq!(last_queue(&s.h).len(), 1);
}

#[test]
fn the_note_hook_answers_claude_code() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    let (socket, token) = (s.h.mcp_socket(), s.h.mcp_token(thread));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let hook = |input: Value| runtime.block_on(kapelle_core::mcp::note_hook(&input.to_string(), &socket, &token));
    // A subagent's call, or another event: nothing, and the note waits on.
    assert_eq!(hook(json!({ "session_id": "s", "hook_event_name": "PostToolUse", "agent_id": "a1", "agent_type": "general-purpose" })), None);
    assert_eq!(hook(json!({ "session_id": "s", "hook_event_name": "UserPromptSubmit" })), None);
    assert_eq!(last_queue(&s.h).len(), 1);
    // The agent's own call, failed: the note goes into the turn.
    let said: Value = serde_json::from_str(&hook(json!({ "session_id": "s", "hook_event_name": "PostToolUseFailure", "tool_name": "mcp__kapelle__Read" })).unwrap()).unwrap();
    let context = agent_note(&queue[0].text);
    assert_eq!(said, json!({ "hookSpecificOutput": { "hookEventName": "PostToolUseFailure", "additionalContext": context } }));
    assert_eq!(hook(json!({ "session_id": "s", "hook_event_name": "PostToolUse" })), None);
    s.approve(thread, approval);
    assert_eq!(notes(&s.h), 1);
}

#[test]
fn note_held_after_stop() {
    let s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.h.send(Command::Stop { thread });
    s.h.wait(|e| added(e, |body| matches!(body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert!(queue[0].held && queue[0].note.is_some(), "{queue:?}");
    // A stopped thread doesn't wake by itself.
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
    // Until the user sends it.
    s.h.send(Command::SendQueuedNow { thread, queued: queue[0].id });
    let (_, text) = s.note();
    assert_eq!(text, queue[0].text);
    eventually("the note reaches the agent", || user_texts(&s.h.log()) == ["Work.", agent_note(&text).as_str()]);
}

#[test]
fn two_jobs_one_note() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let one = client.background(2, "one", WAIT_FOR_GO);
    let two = client.background(3, "two", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.go();
    let (title, text) = s.note();
    assert_eq!(title, "2 jobs ended");
    for (label, job) in [("one", one), ("two", two)] {
        assert!(text.contains(&format!("Job `{label}` ({job}) ended: exit 0, after ")), "{text}");
    }
    assert_eq!(text.matches("Last 20 lines of output:\n```\n11\n").count(), 2, "{text}");
    assert_eq!(text.matches("Read the rest with the JobOutput tool.").count(), 1, "{text}");
    assert!(text.ends_with("```\n\nRead the rest with the JobOutput tool."), "{text}");
    // And no other.
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 0);
    s.h.settle(Duration::from_millis(2500));
    let notes = s.h.history().iter().filter(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. }))).count();
    assert_eq!(notes, 1);
}

#[test]
fn note_unsettles_thread() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    // A month on: it would have settled by itself, but for its job.
    s.h.clock.advance(Duration::from_secs(30 * 86_400));
    s.h.send(Command::Settle { thread });
    s.h.settle(Duration::from_millis(200));
    assert_eq!(view(&s.h, thread).state, ThreadState::Working);
    assert_eq!(s.h.thread(thread).settled_at, None);
    s.go();
    // Still working while its note is put together.
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
    assert_eq!(view(&s.h, thread).state, ThreadState::Working);
    s.note();
    // Woken by it, as by any message.
    s.h.wait_thread(thread, |view| view.turn_running);
    let woken = s.h.wait_thread(thread, |view| !view.turn_running);
    assert_eq!(woken.state, ThreadState::Active);
    assert!(woken.thread.unsettled_at.is_some());
}

#[test]
fn cutoff_foreground_call_becomes_note() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.start_bash(5, json!({ "command": WAIT_FOR_GO, "description": "wait" }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.status == JobStatus::Running));
    // Claude Code gives up on it; nothing on the PC stops.
    client.cancel(5);
    client.ping(6);
    s.approve(thread, approval);
    s.h.settle(Duration::from_millis(300));
    assert!(s.pc_jobs().iter().all(|job| job.status == JobStatus::Running));
    s.go();
    let (title, text) = s.note();
    let job: Id = text.split_once(" (").and_then(|(_, rest)| rest.split_once(')')).unwrap().0.parse().unwrap();
    assert_eq!(text, one_job_note(&title, "wait", job));
    assert!(s.pc_job(job).foreground);
    // The answer went nowhere.
    client.ping(7);
}

#[test]
fn thread_with_running_job_is_working() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    let working = s.h.wait_thread(thread, |view| view.jobs_running == 1);
    assert_eq!(working.state, ThreadState::Working);
    assert!(!working.turn_running);
    s.machine_jobs(1);
    // Its process is closed when idle all the same; working, it can't be settled.
    eventually("the idle session is closed", || closed_sessions(&s.h.log()) == 1);
    s.h.send(Command::Settle { thread });
    s.h.settle(Duration::from_millis(200));
    assert_eq!(s.h.thread(thread).settled_at, None);
    assert_eq!(view(&s.h, thread).state, ThreadState::Working);
    s.go();
    s.machine_jobs(0);
    s.note();
    s.h.wait_thread(thread, |view| view.turn_running);
    let done = s.h.wait_thread(thread, |view| !view.turn_running);
    assert_eq!((done.state, done.jobs_running), (ThreadState::Active, 0));
}

#[test]
fn stop_cancels_foreground_not_background() {
    let s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    let background = client.background(2, "wait", WAIT_FOR_GO);
    client.start_bash(3, json!({ "command": "sleep 30", "description": "nap", "timeout": 600000 }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.command == "sleep 30" && job.status == JobStatus::Running));
    let foreground = s.pc_jobs().into_iter().find(|job| job.command == "sleep 30").unwrap().id;
    // As Claude Code does when it is interrupted.
    client.cancel(3);
    client.ping(4);
    s.h.send(Command::Stop { thread });
    s.h.wait(|e| added(e, |body| matches!(body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    // The command dies on the PC; the job doesn't.
    eventually("the command is stopped", || matches!(s.pc_job(foreground).status, JobStatus::Killed { .. }));
    assert_eq!(s.pc_job(background).status, JobStatus::Running);
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1);
    // What Kapelle stopped isn't news; the job's end waits for the user.
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| !queue.is_empty()));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert!(queue[0].held && queue[0].text.contains(&format!("({background})")), "{queue:?}");
    s.h.settle(Duration::from_millis(2500));
    assert!(!s.noted());
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| queue.len() > 1)));
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn jobs_after_reconnect_from_list() {
    let (s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    gate.close();
    gate.cut.cut();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    // It ends while the laptop is away: no one hears of it then.
    s.go();
    eventually("the job ends on the PC", || s.pc_job(job).status != JobStatus::Running);
    s.h.settle(Duration::from_millis(300));
    assert!(!s.noted());
    assert_eq!(view(&s.h, thread).jobs_running, 1);
    gate.open();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
}

#[test]
fn a_job_moved_and_ended_while_away_is_told_after_reconnecting() {
    let (s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    client.start_bash(5, json!({ "command": WAIT_FOR_GO, "description": "wait", "timeout": 500 }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.status == JobStatus::Running));
    let job = s.pc_jobs()[0].id;
    gate.close();
    gate.cut.cut();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    // Moved to the background at its timeout, and ended, while the laptop is away: the answer
    // saying it runs waits for the laptop, and its end went to no one.
    eventually("the command is moved to the background", || !s.pc_job(job).foreground);
    s.go();
    eventually("the job ends on the PC", || s.pc_job(job).status != JobStatus::Running);
    s.approve(thread, approval);
    gate.open();
    let answer = client.read();
    assert_eq!(answer["id"], json!(5), "{answer}");
    assert!(answer["result"]["content"][0]["text"].as_str().unwrap().contains("was moved to the background"), "{answer}");
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
    s.machine_jobs(0);
    // Told once.
    s.h.settle(Duration::from_millis(2500));
    assert_eq!(s.h.history().iter().filter(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. }))).count(), 1);
    assert_eq!(view(&s.h, thread).jobs_running, 0);
}

#[test]
fn a_call_given_up_while_disconnected_says_so_then_becomes_a_note() {
    let (s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    client.start_bash(5, json!({ "command": WAIT_FOR_GO, "description": "wait" }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.status == JobStatus::Running));
    gate.close();
    gate.cut.cut();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    // The call waits; given up on, it says why, if it still can.
    client.cancel(5);
    let answer = json!({ "jsonrpc": "2.0", "id": 5, "result": { "content": [{ "type": "text", "text": "PC disconnected." }], "isError": true } });
    assert_eq!(client.read(), answer);
    s.approve(thread, approval);
    // The command went on, and ended while the laptop was away; its result comes after reconnecting.
    s.go();
    eventually("the command ends on the PC", || s.pc_jobs().iter().all(|job| job.status != JobStatus::Running));
    gate.open();
    let (title, text) = s.note();
    let job = s.pc_jobs()[0].id;
    assert_eq!(text, one_job_note(&title, "wait", job));
}

#[test]
fn a_job_whose_thread_is_deleted_is_forgotten() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.machine_jobs(1);
    s.h.send(Command::DeleteThread { thread });
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].jobs_running == 0));
    s.go();
    s.h.settle(Duration::from_millis(2500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
    assert!(!s.h.history().iter().any(|e| matches!(e, Event::Problem { .. })));
}

/// How many notes the open thread was given so far.
fn notes(h: &Harness) -> usize {
    h.history().iter().filter(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. }))).count()
}

#[test]
fn jobs_survive_a_restart() {
    let mut s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.h.wait_thread(thread, |view| view.jobs_running == 1);
    s.h.restart();
    // Known from the start.
    let first = s.h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let Event::Sidebar { threads, .. } = first else { unreachable!() };
    let restored = threads.into_iter().find(|view| view.thread.id == thread).expect("the thread is in the sidebar");
    assert_eq!((restored.state, restored.jobs_running), (ThreadState::Working, 1));
    assert_eq!(restored.thread.pc_jobs.len(), 1);
    assert_eq!((restored.thread.pc_jobs[0].id, restored.thread.pc_jobs[0].ended), (job, false));
    // The PC is reached for them, with nothing asked of it.
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].connected));
    s.h.send(Command::OpenThread { thread });
    s.go();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    eventually("the note reaches the agent", || user_texts(&s.h.log()) == ["Work.", agent_note(&text).as_str()]);
    let done = s.h.wait_thread(thread, |view| view.jobs_running == 0 && !view.turn_running);
    assert!(done.thread.pc_jobs.is_empty());
}

#[test]
fn a_job_that_ended_while_kapelle_was_closed_is_noted() {
    let mut s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.h.wait_thread(thread, |view| view.jobs_running == 1);
    s.h.stop();
    s.go();
    eventually("the job ends on the PC", || s.pc_job(job).status != JobStatus::Running);
    s.h.restart();
    s.h.send(Command::OpenThread { thread });
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    // Once.
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
    s.h.settle(Duration::from_millis(2500));
    assert_eq!(notes(&s.h), 1);
}

#[test]
fn a_stopped_thread_stays_held_after_a_restart() {
    let mut s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.h.send(Command::Stop { thread });
    s.h.wait(|e| added(e, |body| matches!(body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1 && view.thread.held);
    s.h.restart();
    s.h.send(Command::OpenThread { thread });
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert!(queue[0].held && queue[0].note.is_some(), "{queue:?}");
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn a_thread_held_after_a_restart_lets_notes_through_once_the_user_sends() {
    let mut s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.h.send(Command::Stop { thread });
    s.h.wait_thread(thread, |view| !view.turn_running && view.jobs_running == 1 && view.thread.held);
    s.h.restart();
    s.h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.id == thread && view.thread.held)));
    s.h.send(Command::OpenThread { thread });
    // The user writes again: what comes by itself goes to the agent from then on.
    s.h.send(send(thread, s.project, "Go on."));
    eventually("the message reaches the agent", || user_texts(&s.h.log()) == ["Work.", "Go on."]);
    s.h.wait_thread(thread, |view| !view.thread.held);
    s.go();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    eventually("the note reaches the agent", || user_texts(&s.h.log()) == ["Work.", "Go on.", agent_note(&text).as_str()]);
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| queue.iter().any(|message| message.held))));
}

#[test]
fn quitting_mid_turn_holds_the_thread() {
    let mut s = Setup::new();
    let (thread, _approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.h.wait_thread(thread, |view| view.turn_running && view.jobs_running == 1);
    s.h.restart();
    s.h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.id == thread && view.thread.held)));
    s.h.send(Command::OpenThread { thread });
    s.go();
    let event = s.h.wait(|e| queue_changed(e, |queue| queue.len() == 1));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert!(queue[0].held && queue[0].note.is_some(), "{queue:?}");
    s.h.settle(Duration::from_millis(500));
    assert!(!s.noted());
    assert_eq!(user_texts(&s.h.log()), ["Work."]);
}

#[test]
fn restart_with_the_pc_away_notes_once_after_reconnect() {
    let (mut s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.h.wait_thread(thread, |view| view.jobs_running == 1);
    gate.close();
    s.h.restart();
    s.h.send(Command::OpenThread { thread });
    // It ends while the PC can't be reached.
    s.go();
    eventually("the job ends on the PC", || s.pc_job(job).status != JobStatus::Running);
    s.h.settle(Duration::from_millis(300));
    assert!(!s.noted());
    assert_eq!(view(&s.h, thread).jobs_running, 1);
    gate.open();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
    s.h.settle(Duration::from_millis(2500));
    assert_eq!(notes(&s.h), 1);
}

#[test]
fn a_note_being_put_together_survives_a_restart() {
    let mut s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.start_bash(5, json!({ "command": WAIT_FOR_GO, "description": "wait" }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.status == JobStatus::Running));
    client.cancel(5);
    client.ping(6);
    s.approve(thread, approval);
    s.go();
    // Quit while its note gathers jobs: the note is still owed.
    let noting = s.h.wait_thread(thread, |view| view.thread.pc_jobs.iter().any(|job| job.ended));
    let job = noting.thread.pc_jobs[0].id;
    assert!(s.pc_job(job).foreground);
    s.h.restart();
    s.h.send(Command::OpenThread { thread });
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    s.h.wait_thread(thread, |view| view.jobs_running == 0 && view.thread.pc_jobs.is_empty());
    s.h.settle(Duration::from_millis(2500));
    assert_eq!(notes(&s.h), 1);
}

/// The one note queued for the open thread, held, once it comes: its text.
fn held_note(h: &Harness) -> (Id, String) {
    let event = h.wait(|e| queue_changed(e, |queue| !queue.is_empty()));
    let Event::QueueChanged { queue, .. } = event else { unreachable!() };
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert!(queue[0].held && queue[0].note.is_some(), "{queue:?}");
    (queue[0].id, queue[0].text.clone())
}

/// A foreground command waiting on the PC for `go`, its call in flight as Kapelle quits mid-turn.
fn command_in_flight(s: &Setup) -> (Id, Id) {
    let (thread, _approval, mut client) = s.begin();
    client.start_bash(5, json!({ "command": WAIT_FOR_GO, "description": "wait", "timeout": 600000 }));
    eventually("the command runs on the PC", || s.pc_jobs().iter().any(|job| job.status == JobStatus::Running));
    let job = s.pc_jobs()[0].id;
    assert!(s.pc_job(job).foreground);
    (thread, job)
}

/// Once held after a restart, the note is sent by hand: it is the job's, and the only one.
fn send_held_note(s: &Setup, thread: Id, queued: Id, text: &str, job: Id) {
    s.h.settle(Duration::from_millis(2500));
    assert!(!s.noted());
    assert!(!s.h.history().iter().any(|e| queue_changed(e, |queue| queue.len() > 1)));
    s.h.send(Command::SendQueuedNow { thread, queued });
    let (title, noted) = s.note();
    assert_eq!(noted, text);
    assert_eq!(noted, one_job_note(&title, "wait", job));
    s.h.settle(Duration::from_millis(500));
    assert_eq!(notes(&s.h), 1);
}

#[test]
fn a_command_running_as_kapelle_quit_is_noted_when_it_ends() {
    let mut s = Setup::new();
    let (thread, job) = command_in_flight(&s);
    // The settings count it, for the quit question: a command waited for, not a job.
    s.h.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if (machines[0].calls_running, machines[0].jobs_running) == (1, 0)));
    s.h.restart();
    s.h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.id == thread && view.thread.held)));
    s.h.send(Command::OpenThread { thread });
    // No call waits for it any more: it is the thread's job now.
    let running = s.h.wait_thread(thread, |view| view.jobs_running == 1);
    s.h.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if (machines[0].calls_running, machines[0].jobs_running) == (0, 1)));
    assert_eq!(running.thread.pc_jobs.iter().map(|job| (job.id, job.ended)).collect::<Vec<_>>(), [(job, false)]);
    s.go();
    let (queued, text) = held_note(&s.h);
    s.h.wait_thread(thread, |view| view.jobs_running == 0 && view.thread.pc_jobs.is_empty() && view.thread.held);
    send_held_note(&s, thread, queued, &text, job);
}

#[test]
fn a_command_that_ended_while_kapelle_was_closed_is_noted() {
    let mut s = Setup::new();
    let (thread, job) = command_in_flight(&s);
    s.h.stop();
    s.go();
    eventually("the command ends on the PC", || s.pc_job(job).status != JobStatus::Running);
    s.h.restart();
    s.h.send(Command::OpenThread { thread });
    let (queued, text) = held_note(&s.h);
    s.h.wait_thread(thread, |view| view.jobs_running == 0 && view.thread.pc_jobs.is_empty() && view.thread.held);
    send_held_note(&s, thread, queued, &text, job);
}

#[test]
fn commands_waited_for_on_the_computer_before_are_dropped_when_another_is_used() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let flaky = Flaky::new(swap.clone());
    let h = Harness::with_config("pc_jobs", config(), flaky.dialer());
    let mut s = Setup::with(pc, h);
    let (thread, _job) = command_in_flight(&s);
    // Quit while it waits; started again, another computer answers: refused before it could
    // list its jobs, so the command is still owed.
    s.h.stop();
    swap.to(&other);
    s.h.restart();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].refused && machines[0].other_id_answered));
    s.h.wait_thread(thread, |view| !view.thread.pc_calls.is_empty());
    // Taken as the computer that answers, which isn't reached after: the command lived on the
    // one before, and is dropped.
    flaky.set_down(true);
    s.h.send(Command::AcceptMachine { name: "PC".into() });
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].refused));
    s.h.wait_thread(thread, |view| view.thread.pc_calls.is_empty());
}

#[test]
fn a_note_owed_from_before_a_restart_is_no_job_running() {
    let (mut s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.go();
    // Quit while its note gathers jobs, the PC out of reach after.
    s.h.wait_thread(thread, |view| view.thread.pc_jobs.iter().any(|job| job.ended));
    gate.close();
    s.h.restart();
    let first = s.h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let Event::Sidebar { threads, .. } = first else { unreachable!() };
    let restored = threads.into_iter().find(|view| view.thread.id == thread).expect("the thread is in the sidebar");
    // Still to be told of it, so working; but nothing runs there.
    assert_eq!((restored.state, restored.jobs_running), (ThreadState::Working, 0));
    assert_eq!(restored.thread.pc_jobs.iter().map(|job| (job.id, job.ended)).collect::<Vec<_>>(), [(job, true)]);
    s.machine_jobs(0);
    assert!(!s.h.history().iter().any(|e| matches!(e, Event::Machines { machines, .. } if machines[0].jobs_running > 0)));
    s.h.send(Command::OpenThread { thread });
    gate.open();
    let (title, text) = s.note();
    assert_eq!(text, one_job_note(&title, "wait", job));
    s.h.settle(Duration::from_millis(2500));
    assert_eq!(notes(&s.h), 1);
}

#[test]
fn jobs_on_a_machine_gone_from_the_settings_are_dropped() {
    let mut s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.h.wait_thread(thread, |view| view.jobs_running == 1);
    s.h.stop();
    std::fs::write(s.h.config_file(), r#"{ "machines": [] }"#).unwrap();
    s.h.restart();
    let first = s.h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let Event::Sidebar { threads, .. } = first else { unreachable!() };
    let restored = threads.into_iter().find(|view| view.thread.id == thread).expect("the thread is in the sidebar");
    assert!(restored.thread.pc_jobs.is_empty(), "{:?}", restored.thread.pc_jobs);
    assert_eq!((restored.state, restored.jobs_running), (ThreadState::Active, 0));
    // And written down so.
    s.h.restart();
    let first = s.h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let Event::Sidebar { threads, .. } = first else { unreachable!() };
    assert!(threads.iter().find(|view| view.thread.id == thread).unwrap().thread.pc_jobs.is_empty());
}

/// The output of the open thread's job `job` shown so far, joined.
fn shown(h: &Harness, job: Id) -> String {
    let texts = h.history().into_iter().filter_map(|e| match e {
        Event::JobOutput { job: of, text, .. } if of == job => Some(text),
        _ => None,
    });
    texts.collect()
}

/// The output of `job` shown once it is as long as `want`, or more.
fn shown_until(h: &Harness, job: Id, want: &str) -> String {
    loop {
        let shown = shown(h, job);
        if shown.len() >= want.len() {
            return shown;
        }
        h.wait(|e| matches!(e, Event::JobOutput { job: of, .. } if *of == job));
    }
}

#[test]
fn stopping_a_job_from_its_row() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    s.h.send(Command::StopJob { thread, job });
    eventually("the job is stopped", || matches!(s.pc_job(job).status, JobStatus::Killed { signal: 15, .. }));
    // Its end is told as any job's.
    let (title, text) = s.note();
    assert!(title.starts_with("job `wait` killed by signal 15, "), "{title}");
    assert!(text.starts_with(&format!("Job `wait` ({job}) ended: killed by signal 15, after ")), "{text}");
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
}

/// A stand-in waypipe where the service looks for it: it writes its pid and then its arguments,
/// one a line, to `waypipe.args` beside it, and then runs `body`.
pub(crate) fn stand_in_waypipe(h: &Harness, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let (path, args) = (h.waypipe(), h.waypipe().with_extension("args"));
    let _ = std::fs::remove_file(&args);
    let script = format!("#!/bin/sh\n{{ echo $$; printf '%s\\n' \"$@\"; }} > {}.part && mv {0}.part {0}\n{body}\n", args.display());
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    args
}

#[test]
fn show_me_starts_the_jobs_command_again_through_waypipe() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    // No waypipe on this computer: the machine's page and the button say so, and so does asking.
    s.h.send(Command::ShowJob { thread, job });
    s.h.wait(|e| matches!(e, Event::Problem { message } if message == "Show me can't start `wait`: waypipe isn't installed on this computer."));
    s.h.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].show_me == "waypipe isn't installed on this computer"));

    // With waypipe: the job's command, in its folder, through ssh to the machine.
    let args = stand_in_waypipe(&s.h, "exec sleep 60");
    s.h.send(Command::ShowJob { thread, job });
    eventually("waypipe is started", || args.exists());
    let said = std::fs::read_to_string(&args).unwrap();
    let mut lines = said.lines();
    let pid: i32 = lines.next().unwrap().parse().unwrap();
    let inner = format!("cd -- {} && exec bash -lc '{}'", s.folder.display(), WAIT_FOR_GO.replace('\'', "'\\''"));
    let remote = format!("sh -c '{}'", inner.replace('\'', "'\\''"));
    assert_eq!(
        lines.collect::<Vec<_>>(),
        ["--ssh-bin", "ssh", "ssh", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2", "pc", remote.as_str()]
    );
    // It isn't one of the agent's jobs.
    s.h.settle(Duration::from_millis(200));
    assert_eq!(s.pc_jobs().len(), 1);

    // One that fails at once says why, with what it printed.
    stand_in_waypipe(&s.h, "echo 'ssh: connect to host pc port 22: Connection refused' >&2; exit 255");
    s.h.send(Command::ShowJob { thread, job });
    s.h.wait(|e| matches!(e, Event::Problem { message } if message == "Show me couldn't start `wait`:\nssh: connect to host pc port 22: Connection refused"));

    // Kapelle quitting stops the one still running.
    let mut s = s;
    // SAFETY: signal 0 only asks whether the stand-in still runs.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    s.go();
    s.h.stop();
    eventually("Show me is stopped with Kapelle", || std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| stat.contains(") Z ")));
}

#[test]
fn stopping_another_threads_job_does_nothing() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    // Another thread of the same project, and one there isn't.
    let (other, _, _other_client) = s.begin();
    s.h.send(Command::StopJob { thread: other, job });
    s.h.send(Command::StopJob { thread: Id::new(), job });
    s.h.settle(Duration::from_millis(500));
    assert_eq!(s.pc_job(job).status, JobStatus::Running);
    assert_eq!(view(&s.h, thread).jobs_running, 1);
    s.go();
    eventually("the job ends by itself", || matches!(s.pc_job(job).status, JobStatus::Exited { code: 0, .. }));
}

/// Writes in three steps, each after a file in its folder says so, and waits for `end` (or for the
/// folder to go).
const IN_STEPS: &str = "seq 1 3; touch one; until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done; seq 4 6; touch two; \
    until [ -e again ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done; seq 7 9; touch three; until [ -e end ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done";

#[test]
fn watching_a_job_streams_its_output() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "steps", IN_STEPS);
    s.approve(thread, approval);
    eventually("the job writes", || s.folder.join("one").exists());
    s.h.send(Command::WatchJob { thread, job, watch: true });
    // What it wrote so far, then what it writes next.
    assert_eq!(shown_until(&s.h, job, "1\n2\n3\n"), "1\n2\n3\n");
    s.go();
    assert_eq!(shown_until(&s.h, job, "1\n2\n3\n4\n5\n6\n"), "1\n2\n3\n4\n5\n6\n");
    assert!(s.h.history().iter().all(|e| !matches!(e, Event::JobOutput { thread: of, .. } if *of != thread)));
    // Not watched any more: nothing more comes.
    s.h.send(Command::WatchJob { thread, job, watch: false });
    s.h.settle(Duration::from_millis(100));
    std::fs::write(s.folder.join("again"), "").unwrap();
    eventually("the job writes more", || s.folder.join("three").exists());
    s.h.settle(Duration::from_millis(500));
    assert_eq!(shown(&s.h, job), "1\n2\n3\n4\n5\n6\n");
    std::fs::write(s.folder.join("end"), "").unwrap();
    s.note();
}

#[test]
fn watching_a_big_job_sends_only_its_tail() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let big = "head -c 200000 /dev/zero | tr '\\0' a; printf '\\n\\xff\\xfe not text\\nthe last line\\n'; touch written; \
        until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done";
    let job = client.background(2, "big", big);
    s.approve(thread, approval);
    eventually("the job writes", || s.folder.join("written").exists());
    s.h.send(Command::WatchJob { thread, job, watch: true });
    let mut output = vec![b'a'; 200_000];
    output.extend_from_slice(b"\n\xff\xfe not text\nthe last line\n");
    let tail = String::from_utf8_lossy(&output[output.len() - 64 * 1024..]).into_owned();
    let first = shown_until(&s.h, job, &tail);
    // No more than its last 64 KiB crossed, decoded lossily.
    s.h.settle(Duration::from_millis(300));
    assert_eq!(shown(&s.h, job), first);
    assert!(first.chars().count() <= 64 * 1024, "{} characters", first.chars().count());
    assert!(first.ends_with("\u{fffd}\u{fffd} not text\nthe last line\n"), "{:?}", &first[first.len() - 40..]);
    assert_eq!(first, tail);
    s.go();
    s.note();
}

#[test]
fn a_watch_ends_when_another_thread_is_opened() {
    let s = Setup::new();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "steps", IN_STEPS);
    s.approve(thread, approval);
    eventually("the job writes", || s.folder.join("one").exists());
    s.h.send(Command::WatchJob { thread, job, watch: true });
    assert_eq!(shown_until(&s.h, job, "1\n2\n3\n"), "1\n2\n3\n");
    s.h.send(Command::OpenThread { thread: Id::new() });
    s.h.settle(Duration::from_millis(100));
    s.go();
    eventually("the job writes more", || s.folder.join("two").exists());
    s.h.settle(Duration::from_millis(500));
    assert_eq!(shown(&s.h, job), "1\n2\n3\n");
    // Watched again, it starts over from the end of its output; not for a thread that isn't open.
    s.h.send(Command::WatchJob { thread, job, watch: true });
    s.h.settle(Duration::from_millis(300));
    assert_eq!(shown(&s.h, job), "1\n2\n3\n");
    s.h.send(Command::OpenThread { thread });
    s.h.send(Command::WatchJob { thread, job, watch: true });
    assert_eq!(shown_until(&s.h, job, "1\n2\n3\n1\n2\n3\n4\n5\n6\n"), "1\n2\n3\n1\n2\n3\n4\n5\n6\n");
    for name in ["again", "end"] {
        std::fs::write(s.folder.join(name), "").unwrap();
    }
    s.note();
}

#[test]
fn an_older_pc_shows_the_end_of_what_it_last_listed() {
    let (s, gate) = Setup::older();
    let (thread, approval, mut client) = s.begin();
    let big = "head -c 200000 /dev/zero | tr '\\0' a; printf '\\nthe last line\\n'; touch written; \
        until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done";
    let job = client.background(2, "big", big);
    s.approve(thread, approval);
    eventually("the job writes", || s.folder.join("written").exists());
    // Listed again on connecting: with what it has written so far.
    gate.cut.cut();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].connected));
    s.h.settle(Duration::from_millis(500));
    // The PC doesn't say how long the output is: it is shown from the end of what it listed.
    s.h.send(Command::WatchJob { thread, job, watch: true });
    let mut output = vec![b'a'; 200_000];
    output.extend_from_slice(b"\nthe last line\n");
    let tail = String::from_utf8_lossy(&output[output.len() - 64 * 1024..]).into_owned();
    assert_eq!(shown_until(&s.h, job, &tail), tail);
    s.h.settle(Duration::from_millis(300));
    assert_eq!(shown(&s.h, job), tail);
    s.go();
    s.note();
}

#[test]
fn an_older_pc_that_says_nothing_of_the_output_shows_none() {
    let (s, _gate) = Setup::older();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    s.approve(thread, approval);
    // Nothing is known of its output: all of it would cross.
    s.h.send(Command::WatchJob { thread, job, watch: true });
    s.h.wait(|e| matches!(e, Event::Problem { message } if message == "Update Kapelle on PC to see a job's output."));
    s.go();
    s.note();
    assert_eq!(shown(&s.h, job), "");
}

#[test]
fn a_watch_ends_when_the_pc_no_longer_knows_the_job() {
    let (s, gate) = Setup::gated();
    let (thread, approval, mut client) = s.begin();
    let job = client.background(2, "steps", IN_STEPS);
    s.approve(thread, approval);
    eventually("the job writes", || s.folder.join("one").exists());
    s.h.send(Command::WatchJob { thread, job, watch: true });
    assert_eq!(shown_until(&s.h, job, "1\n2\n3\n"), "1\n2\n3\n");
    // Its record goes while the laptop is away.
    gate.close();
    gate.cut.cut();
    s.h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    JobStore::open(&s.pc.paths.remote_database()).unwrap().forget_job(job).unwrap();
    gate.open();
    s.h.wait_thread(thread, |view| view.jobs_running == 0);
    // What it writes from then on isn't shown.
    s.go();
    eventually("the job writes more", || s.folder.join("two").exists());
    s.h.settle(Duration::from_millis(500));
    assert_eq!(shown(&s.h, job), "1\n2\n3\n");
    for name in ["again", "end"] {
        std::fs::write(s.folder.join(name), "").unwrap();
    }
}
