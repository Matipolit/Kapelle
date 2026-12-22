//! Codex in a project on another machine, in Ask mode: Codex approves the `kapelle` tools itself,
//! so Kapelle asks the user about each call, holding it in its MCP server until they answer. The
//! fake Codex can't call MCP tools, so the calls are made here, with the thread's token, while its
//! session lives.

use crate::common;
use crate::machine_common;

use std::path::{Path, PathBuf};

use common::mcp::{Client, connect};
use common::{Harness, default_model};
use kapelle_core::model::{ApprovalState, Id, Item, ItemBody, ModelChoice, PermissionMode};
use kapelle_core::protocol::{Command, Event};
use machine_common::{MACHINE, Pc};
use serde_json::{Value, json};

fn codex_model() -> ModelChoice {
    ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: [("effort".into(), "low".into())].into() }
}

/// A service with Codex, whose turns keep running until stopped, and a project in the PC's
/// folder `work`: the PC, the service, the project and its folder.
fn service() -> (Pc, Harness, Id, PathBuf) {
    service_on("service_hang")
}

/// As `service`, Codex following `codex`.
fn service_on(codex: &str) -> (Pc, Harness, Id, PathBuf) {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config_and_codex("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), codex);
    let folder = pc.folder("work");
    h.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some("PC".into()), screen: false });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    (pc, h, project, folder)
}

/// A thread of `model` in `project`, shown, its turn running in `mode`; and a connection for its
/// session, once it has one.
fn thread_on(h: &Harness, project: Id, model: ModelChoice, mode: PermissionMode) -> (Id, Client) {
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(Command::Send { thread, project, text: "Work.".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: mode, profile: None });
    // Its process started: a token shown before then is one the session doesn't have yet.
    h.wait_thread(thread, |view| view.turn_running && view.thread.session.is_some());
    let client = connect(h, thread);
    (thread, client)
}

fn call(client: &mut Client, id: u64, name: &str, arguments: Value) {
    client.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
}

/// The result of the call answered next.
fn result(client: &mut Client, id: u64) -> Value {
    let answer = client.read();
    assert_eq!(answer["id"], id, "{answer}");
    answer["result"].clone()
}

/// The next approval shown.
fn asked(h: &Harness) -> Item {
    let Event::ItemAdded { item } = h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. }))) else { unreachable!() };
    item
}

/// The approval `item` once it changed to `state`.
fn changed_to(h: &Harness, item: Id, state: ApprovalState) -> Item {
    let wanted = |e: &Event| matches!(e, Event::ItemChanged { item: changed } if changed.id == item && matches!(changed.body, ItemBody::Approval { state: now, .. } if now == state));
    let Event::ItemChanged { item } = h.seen_or_wait(wanted) else { unreachable!() };
    item
}

fn approvals(h: &Harness) -> usize {
    h.history().iter().filter(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. }))).count()
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap_or_default()
}

/// `echo <word> > <folder>/ran.txt`, and where it writes.
fn command(folder: &Path, word: &str) -> (String, PathBuf) {
    let ran = folder.join("ran.txt");
    (format!("echo {word} > {}", ran.display()), ran)
}

#[test]
fn ask_mode_holds_a_command_until_the_user_allows_it() {
    let (_pc, h, project, folder) = service();
    let (thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "allowed");
    call(&mut client, 2, "Bash", json!({ "command": line }));
    let item = asked(&h);
    let ItemBody::Approval { tool, summary, state, .. } = &item.body else { unreachable!() };
    assert_eq!((tool.as_str(), summary, *state), ("mcp__kapelle__Bash", &line, ApprovalState::Pending));
    // The thread waits for the user, and nothing ran on the PC.
    h.wait_thread(thread, |view| view.needs_user);
    assert!(!ran.exists());
    h.send(Command::AnswerApproval { thread, item: item.id, allow: true });
    let done = result(&mut client, 2);
    assert_eq!(done["isError"], false, "{done}");
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "allowed\n");
    changed_to(&h, item.id, ApprovalState::Allowed);
    h.wait_thread(thread, |view| !view.needs_user && view.turn_running);
}

#[test]
fn ask_mode_runs_a_read_inside_the_folder_unasked() {
    let (_pc, h, project, folder) = service();
    std::fs::write(folder.join("notes.txt"), "first line\n").unwrap();
    let (_thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let read = client.call(2, "Read", json!({ "file_path": folder.join("notes.txt") }));
    assert_eq!(read["isError"], false, "{read}");
    assert!(text(&read).contains("first line"), "{read}");
    assert_eq!(approvals(&h), 0);
}

#[test]
fn ask_mode_reads_an_attached_file_where_it_was_copied_unasked() {
    let (pc, h, project, _folder) = service();
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    let files = vec![kapelle_core::model::AttachedFile { name: "notes.txt".into(), data: kapelle_core::files::base64(b"attached line\n") }];
    h.send(Command::Send { thread, project, text: "Work.".into(), images: Vec::new(), files, model: codex_model(), permission_mode: PermissionMode::Ask, profile: None });
    h.wait_thread(thread, |view| view.turn_running && view.thread.session.is_some());
    let there = pc.paths.attached_dir().join(thread.to_string()).join("notes.txt");
    common::eventually("the file is on the PC", || there.is_file());
    let mut client = connect(&h, thread);
    // Codex is handed the message once the file is there: the read is let through then.
    common::eventually("the message went", || !common::codex_requests(&h.codex_log()).iter().all(|request| request["method"] != "turn/start"));
    let read = client.call(2, "Read", json!({ "file_path": there }));
    assert_eq!(read["isError"], false, "{read}");
    assert!(text(&read).contains("attached line"), "{read}");
    assert_eq!(approvals(&h), 0);
    // Another file of the folder is asked about, as before.
    std::fs::write(there.with_file_name("other.txt"), "x").unwrap();
    call(&mut client, 3, "Read", json!({ "file_path": there.with_file_name("other.txt") }));
    asked(&h);
}

#[test]
fn a_denied_call_is_an_error_and_runs_nothing() {
    let (_pc, h, project, folder) = service();
    let (thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "denied");
    call(&mut client, 2, "Bash", json!({ "command": line }));
    let item = asked(&h);
    h.send(Command::AnswerApproval { thread, item: item.id, allow: false });
    let refused = result(&mut client, 2);
    assert_eq!(refused, json!({ "content": [{ "type": "text", "text": "The user said no." }], "isError": true }));
    changed_to(&h, item.id, ApprovalState::Denied);
    // The connection carries on, and the command never went.
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    assert!(!ran.exists());
}

#[test]
fn stop_while_a_call_waits_cancels_it() {
    let (_pc, h, project, folder) = service();
    let (thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "stopped");
    call(&mut client, 2, "Bash", json!({ "command": line }));
    let item = asked(&h);
    h.send(Command::Stop { thread });
    let cancelled = result(&mut client, 2);
    assert_eq!(cancelled["isError"], true, "{cancelled}");
    assert_eq!(text(&cancelled), "The user stopped the thread.");
    changed_to(&h, item.id, ApprovalState::Cancelled);
    h.wait_thread(thread, |view| !view.turn_running && !view.needs_user);
    assert!(!ran.exists());
}

#[test]
fn a_call_waiting_when_the_turn_ends_is_cancelled() {
    // The turn ends 1.5 s after it began.
    let (_pc, h, project, folder) = service_on("service_turn_ends");
    let (thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "late");
    call(&mut client, 2, "Bash", json!({ "command": line }));
    let item = asked(&h);
    let cancelled = result(&mut client, 2);
    assert_eq!(cancelled, json!({ "content": [{ "type": "text", "text": "The call was cancelled before the user answered." }], "isError": true }));
    changed_to(&h, item.id, ApprovalState::Cancelled);
    h.wait_thread(thread, |view| !view.turn_running && !view.needs_user);
    assert!(!ran.exists());
}

#[test]
fn a_call_given_up_on_while_it_waits_is_cancelled() {
    let (_pc, h, project, folder) = service();
    let (thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "given up");
    call(&mut client, 2, "Bash", json!({ "command": line }));
    let item = asked(&h);
    client.write(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 2, "reason": "gave up" } }));
    changed_to(&h, item.id, ApprovalState::Cancelled);
    h.wait_thread(thread, |view| !view.needs_user && view.turn_running);
    // Nothing came for the call: the next line is this ping's.
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    assert!(!ran.exists());
    // A second call, its connection closed while it waits.
    call(&mut client, 4, "Bash", json!({ "command": line }));
    let item = asked(&h);
    drop(client);
    changed_to(&h, item.id, ApprovalState::Cancelled);
    h.wait_thread(thread, |view| !view.needs_user);
    assert!(!ran.exists());
}

#[test]
fn full_access_asks_nothing() {
    let (_pc, h, project, folder) = service();
    let (_thread, mut client) = thread_on(&h, project, codex_model(), PermissionMode::FullAccess);
    let (line, ran) = command(&folder, "full");
    let done = client.call(2, "Bash", json!({ "command": line }));
    assert_eq!(done["isError"], false, "{done}");
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "full\n");
    assert_eq!(approvals(&h), 0);
}

#[test]
fn a_claude_pc_threads_calls_are_never_held() {
    let (_pc, h, project, folder) = service();
    // Claude Code asks about its calls itself, before they come to the server.
    let (_thread, mut client) = thread_on(&h, project, default_model(), PermissionMode::Ask);
    let (line, ran) = command(&folder, "claude");
    let done = client.call(2, "Bash", json!({ "command": line }));
    assert_eq!(done["isError"], false, "{done}");
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "claude\n");
    assert_eq!(approvals(&h), 0);
}

#[test]
fn a_pc_thread_codex_couldnt_start_says_why_and_only_that() {
    let (_pc, h, project, _folder) = service_on("catalog_changed");
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(Command::Send { thread, project, text: "Work.".into(), images: Vec::new(), files: Vec::new(), model: codex_model(), permission_mode: PermissionMode::Ask, profile: None });
    let event = h.wait(|e| matches!(e, Event::ItemAdded { item } if item.thread == thread && matches!(item.body, ItemBody::Error { .. })));
    let Event::ItemAdded { item } = event else { unreachable!() };
    let ItemBody::Error { message } = item.body else { unreachable!() };
    // It never began: no "Codex stopped unexpectedly" before the reason.
    assert_eq!(
        message,
        "Codex can't work in a project on another computer here: its model catalog (`codex debug models`) isn't as Kapelle knows it, \
so Kapelle can't take its `apply_patch` tool away (it has no `models` list)."
    );
    h.wait_thread(thread, |view| !view.turn_running);
}
