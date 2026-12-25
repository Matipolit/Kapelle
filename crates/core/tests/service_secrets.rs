//! Secrets: an agent asks the user for a password or a token through the `kapelle` server's
//! `request_secret`, and is given a private file's path, never the value: on the PC, for a project
//! there.

use crate::common;
use crate::machine_common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::mcp::{Client, connect, idle_thread_in, thread_in};
use common::{Harness, eventually, send, user_texts};
use kapelle_core::model::{Id, ThreadState};
use kapelle_core::protocol::{Command, Event, NotifyKind, SecretAsk};
use kapelle_core::secrets::Secret;
use machine_common::{BeforeSecrets, Gate, MACHINE, Pc};
use serde_json::{Value, json};

/// Calls `request_secret` as request `id`, without waiting for its answer.
fn request(client: &mut Client, id: u64, label: &str) {
    let arguments = json!({ "label": label, "reason": format!("To log in with {label}."), "placeholder": "password" });
    client.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "request_secret", "arguments": arguments } }));
}

/// The answer to request `id`, which must be the next line: its text, and whether it is an error.
fn answer(client: &mut Client, id: u64) -> (String, bool) {
    let response = client.read();
    assert_eq!(response["id"], json!(id), "{response}");
    let result = &response["result"];
    (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"].as_bool().unwrap())
}

/// `thread`'s asks as the window was last told them, once `wanted` accepts them.
fn asks(h: &Harness, thread: Id, wanted: impl Fn(&[SecretAsk]) -> bool) -> Vec<SecretAsk> {
    loop {
        h.settle(Duration::ZERO);
        let told = h.history().into_iter().rev().find_map(|e| match e {
            Event::Secrets { thread: t, asks } if t == thread => Some(asks),
            _ => None,
        });
        if let Some(asks) = told.filter(|asks| wanted(asks)) {
            return asks;
        }
        h.wait(|e| matches!(e, Event::Secrets { thread: t, .. } if *t == thread));
    }
}

/// The one ask `thread` shows once it asked for `label`.
fn asked(h: &Harness, thread: Id, label: &str) -> SecretAsk {
    let shown = asks(h, thread, |asks| asks.iter().any(|ask| ask.label == label));
    shown.into_iter().find(|ask| ask.label == label).unwrap()
}

/// The path a given secret's answer names: in `dir`, between backticks.
fn path_in(text: &str, dir: &Path) -> PathBuf {
    let dir = dir.to_str().unwrap();
    let at = text.find(dir).unwrap_or_else(|| panic!("no path in {dir}: {text}"));
    PathBuf::from(text[at..].split('`').next().unwrap())
}

/// The files of secrets in the secrets folder, in their threads' folders or not; not the marks
/// that say a thread's secrets are on another machine (`on-<machine>`), nor the note of what each
/// was given as (`given.json`), which hold none.
fn files(h: &Harness) -> Vec<PathBuf> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if !path.file_name().unwrap().to_string_lossy().starts_with("on-") && path.file_name().unwrap() != "given.json" {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(&h.secrets_dir(), &mut found);
    found
}

/// Gives `thread`'s ask for `label` `value`, and returns the path request `id` is answered with.
fn give(h: &Harness, client: &mut Client, thread: Id, id: u64, label: &str, value: &str) -> PathBuf {
    let ask = asked(h, thread, label);
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret(value.into()) });
    let (text, error) = answer(client, id);
    assert!(!error, "{text}");
    path_in(&text, &h.secrets_dir())
}

#[test]
fn a_request_waits_and_shows_a_card() {
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password for alice");
    let shown = asks(&h, thread, |asks| !asks.is_empty());
    assert_eq!(shown.len(), 1);
    let ask = &shown[0];
    assert_eq!((ask.label.as_str(), ask.reason.as_str(), ask.placeholder.as_deref()), ("sudo password for alice", "To log in with sudo password for alice.", Some("password")));
    h.wait_thread(thread, |view| view.needs_user);
    let notified = h.seen_or_wait(|e| matches!(e, Event::Notify { thread: t, kind: NotifyKind::Waiting, .. } if *t == thread));
    let Event::Notify { body, .. } = notified else { unreachable!() };
    assert_eq!(body, "Asks for a secret: sudo password for alice");
    // The call waits: what is asked after it is answered first.
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    // The thread opened, the window is told its asks again.
    h.send(Command::OpenThread { thread });
    h.wait(|e| matches!(e, Event::ThreadOpened { thread: t, .. } if *t == thread));
    h.wait(|e| matches!(e, Event::Secrets { thread: t, asks } if *t == thread && *asks == shown));
}

#[test]
fn a_given_secret_answers_the_path_and_never_the_value() {
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    h.send(Command::OpenThread { thread });
    let mut client = connect(&h, thread);
    request(&mut client, 2, "Router login");
    let ask = asked(&h, thread, "Router login");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("pa55-w0rd!".into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(!error, "{text}");
    let path = path_in(&text, &h.secrets_dir());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "pa55-w0rd!");
    // How to use it without showing it, and not to.
    assert!(!text.contains("pa55-w0rd!"), "{text}");
    for said in ["sshpass -f", "SSH_ASKPASS", "sudo -S", "Never print"] {
        assert!(text.contains(said), "{said}: {text}");
    }
    asks(&h, thread, <[SecretAsk]>::is_empty);
    h.wait_thread(thread, |view| !view.needs_user);
    h.settle(Duration::from_millis(300));
    for event in h.history() {
        let json = serde_json::to_string(&event).unwrap();
        assert!(!json.contains("pa55-w0rd!"), "{json}");
    }
}

#[test]
fn a_refusal_says_so() {
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    request(&mut client, 2, "Router login");
    let ask = asked(&h, thread, "Router login");
    h.send(Command::RefuseSecret { thread, ask: ask.id });
    assert_eq!(answer(&mut client, 2), ("The user refused to give Router login.".to_string(), false));
    asks(&h, thread, <[SecretAsk]>::is_empty);
    h.wait_thread(thread, |view| !view.needs_user);
    assert_eq!(files(&h), Vec::<PathBuf>::new());
}

#[test]
fn two_asks_are_answered_each_on_its_own() {
    let h = Harness::new("hang");
    let (one, two) = (thread_in(&h, h.project()), thread_in(&h, h.project()));
    let (mut first, mut second) = (connect(&h, one), connect(&h, two));
    request(&mut first, 2, "sudo password");
    request(&mut first, 3, "Router login");
    request(&mut second, 2, "API token");
    asks(&h, one, |asks| asks.len() == 2);
    asked(&h, two, "API token");
    // The thread's second ask, given: its call alone is answered.
    let router = give(&h, &mut first, one, 3, "Router login", "r0uter");
    let left = asks(&h, one, |asks| asks.len() == 1);
    assert_eq!(left[0].label, "sudo password");
    h.wait_thread(one, |view| view.needs_user);
    // The other thread's, given another value.
    let token = give(&h, &mut second, two, 2, "API token", "t0ken");
    asks(&h, two, <[SecretAsk]>::is_empty);
    // The first, refused.
    h.send(Command::RefuseSecret { thread: one, ask: left[0].id });
    assert_eq!(answer(&mut first, 2), ("The user refused to give sudo password.".to_string(), false));
    asks(&h, one, <[SecretAsk]>::is_empty);
    assert_ne!(router, token);
    assert_eq!((std::fs::read_to_string(&router).unwrap(), std::fs::read_to_string(&token).unwrap()), ("r0uter".into(), "t0ken".into()));
    // An answer for an ask that is gone, or of another thread, does nothing.
    h.send(Command::GiveSecret { thread: one, ask: left[0].id, value: Secret("late".into()) });
    h.send(Command::RefuseSecret { thread: two, ask: Id::new() });
    h.settle(Duration::from_millis(200));
    assert_eq!(files(&h).len(), 2);
}

#[test]
fn no_answer_in_time_withdraws_the_ask() {
    let h = Harness::with_secret_wait("hang", Duration::from_millis(300));
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    request(&mut client, 2, "Router login");
    asked(&h, thread, "Router login");
    assert_eq!(answer(&mut client, 2), ("No answer yet; ask again when you need it.".to_string(), false));
    asks(&h, thread, <[SecretAsk]>::is_empty);
    h.wait_thread(thread, |view| !view.needs_user);
}

#[test]
fn a_stopped_turn_or_a_deleted_thread_takes_the_card_away() {
    let h = Harness::new("hang");
    // Stopped.
    let stopped = thread_in(&h, h.project());
    let mut client = connect(&h, stopped);
    request(&mut client, 2, "sudo password");
    asked(&h, stopped, "sudo password");
    h.send(Command::Stop { thread: stopped });
    asks(&h, stopped, <[SecretAsk]>::is_empty);
    let (text, error) = answer(&mut client, 2);
    assert!(error && text.contains("stopped"), "{text}");
    // Its call given up on by the agent.
    let cancelled = thread_in(&h, h.project());
    let mut client = connect(&h, cancelled);
    request(&mut client, 2, "Router login");
    asked(&h, cancelled, "Router login");
    client.write(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 2, "reason": "gave up" } }));
    asks(&h, cancelled, <[SecretAsk]>::is_empty);
    h.wait_thread(cancelled, |view| !view.needs_user);
    // Nothing came for the call: the next line is this ping's.
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
    // Deleted.
    let deleted = thread_in(&h, h.project());
    let mut client = connect(&h, deleted);
    request(&mut client, 2, "API token");
    let ask = asked(&h, deleted, "API token");
    h.send(Command::DeleteThread { thread: deleted });
    asks(&h, deleted, <[SecretAsk]>::is_empty);
    // The connection outlives the thread: the call is answered, not left hanging.
    let (text, error) = answer(&mut client, 2);
    assert!(error && text.contains("deleted"), "{text}");
    // Given after all, too late: nothing is written.
    h.send(Command::GiveSecret { thread: deleted, ask: ask.id, value: Secret("late".into()) });
    h.settle(Duration::from_millis(200));
    assert_eq!(files(&h), Vec::<PathBuf>::new());
}

#[test]
fn settling_deleting_and_quitting_remove_the_files() {
    let mut h = Harness::new("turn");
    let (settled, deleted, kept) = (idle_thread_in(&h, h.project()), idle_thread_in(&h, h.project()), idle_thread_in(&h, h.project()));
    let given = |thread: Id, label: &str| {
        let mut client = connect(&h, thread);
        request(&mut client, 2, label);
        give(&h, &mut client, thread, 2, label, "s3cret")
    };
    let (one, two, three) = (given(settled, "one"), given(deleted, "two"), given(kept, "three"));
    assert!(one.exists() && two.exists() && three.exists());
    h.send(Command::Settle { thread: settled });
    eventually("the settled thread's file is deleted", || !one.exists());
    h.send(Command::DeleteThread { thread: deleted });
    eventually("the deleted thread's file is deleted", || !two.exists());
    assert!(three.exists());
    // Quitting with an ask up doesn't wait for it.
    let waiting = idle_thread_in(&h, h.project());
    let mut client = connect(&h, waiting);
    request(&mut client, 2, "four");
    asked(&h, waiting, "four");
    let quitting = Instant::now();
    h.stop();
    assert!(quitting.elapsed() < Duration::from_secs(3), "{:?}", quitting.elapsed());
    assert!(!three.exists());
    assert_eq!(files(&h), Vec::<PathBuf>::new());
    // The call is answered that Kapelle quits, unless the connection's task ended with the
    // service's runtime before it wrote that: then the connection is closed. Either way it doesn't
    // hang, which `try_read` would fail on (it gives up after 10 s).
    if let Some(response) = client.try_read() {
        assert_eq!((&response["id"], &response["result"]["isError"]), (&json!(2), &json!(true)), "{response}");
    }
}

#[test]
fn a_thread_that_settles_by_itself_loses_its_files() {
    let h = Harness::new("turn");
    let (first, second) = (idle_thread_in(&h, h.project()), idle_thread_in(&h, h.project()));
    let given = |thread: Id, label: &str| {
        let mut client = connect(&h, thread);
        request(&mut client, 2, label);
        give(&h, &mut client, thread, 2, label, "s3cret")
    };
    let (one, two) = (given(first, "one"), given(second, "two"));
    // Eight days later both have settled by themselves; the next thing that happens shows it.
    h.clock.advance(Duration::from_secs(8 * 86_400));
    h.send(Command::CloseThread);
    h.wait_thread(first, |view| view.state == ThreadState::Settled);
    h.wait_thread(second, |view| view.state == ThreadState::Settled);
    eventually("the settled threads' files are deleted", || !one.exists() && !two.exists());
    assert_eq!(files(&h), Vec::<PathBuf>::new());
}

#[test]
fn a_restart_keeps_the_files_and_settling_after_it_deletes_them() {
    let mut h = Harness::new("turn");
    let thread = idle_thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let file = give(&h, &mut client, thread, 2, "sudo password", "s3cret");
    // An ask still up when Kapelle restarts is answered so.
    let waiting = idle_thread_in(&h, h.project());
    let mut asking = connect(&h, waiting);
    request(&mut asking, 2, "Router login");
    asked(&h, waiting, "Router login");
    h.restart_itself();
    if let Some(response) = asking.try_read() {
        assert_eq!(response["result"]["isError"], json!(true), "{response}");
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("restarting"), "{text}");
    }
    // The thread didn't end with Kapelle: its agent still finds its secret where it was told.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "s3cret");
    // The Kapelle started again knows whose it is: settling the thread takes it away.
    h.send(Command::Settle { thread });
    eventually("the settled thread's file is deleted after the restart", || !file.exists());
    assert_eq!(files(&h), Vec::<PathBuf>::new());
}

#[test]
fn starting_keeps_only_the_files_of_threads_not_settled() {
    let mut h = Harness::new("turn");
    let fresh = idle_thread_in(&h, h.project());
    let mut client = connect(&h, fresh);
    request(&mut client, 2, "fresh");
    let kept = give(&h, &mut client, fresh, 2, "fresh", "s3cret");
    // What a Kapelle that crashed may have left: a file in a settled thread's folder, one outside
    // any thread's folder (as before secrets had their thread's), and the folder of a thread that
    // is gone.
    let old = idle_thread_in(&h, h.project());
    h.send(Command::Settle { thread: old });
    h.wait_thread(old, |view| view.state == ThreadState::Settled);
    let dir = h.secrets_dir();
    std::fs::create_dir(dir.join(old.to_string())).unwrap();
    let left = dir.join(old.to_string()).join("00112233445566778899aabbccddeeff");
    std::fs::write(&left, "settled").unwrap();
    std::fs::write(dir.join("0123456789abcdef0123456789abcdef"), "loose").unwrap();
    let gone = dir.join(Id::new().to_string());
    std::fs::create_dir(&gone).unwrap();
    std::fs::write(gone.join("fedcba9876543210fedcba9876543210"), "orphan").unwrap();
    std::fs::create_dir(dir.join("not-a-thread")).unwrap();
    h.restart_itself();
    h.seen_or_wait(|e| matches!(e, Event::Sidebar { .. }));
    h.wait_thread(fresh, |view| view.state != ThreadState::Settled);
    eventually("only the unsettled thread's file is left", || files(&h) == vec![kept.clone()]);
    assert!(!left.exists() && !gone.exists() && !dir.join("not-a-thread").exists());
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "s3cret");
}

#[test]
fn a_parent_whose_task_waits_keeps_its_files() {
    let h = Harness::new("turn");
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    request(&mut client, 2, "one");
    let file = give(&h, &mut client, parent, 2, "one", "s3cret");
    let delegated = client.call(3, "delegate_task", json!({ "title": "Count files", "task": "count the files" }));
    let task: Id = delegated["content"][0]["text"].as_str().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    // The task waits for a secret of its own: its parent works meanwhile, as the sidebar shows.
    let mut asking = connect(&h, task);
    request(&mut asking, 2, "two");
    let ask = asked(&h, task, "two");
    h.clock.advance(Duration::from_secs(8 * 86_400));
    h.send(Command::CloseThread);
    h.settle(Duration::from_millis(300));
    h.wait_thread(parent, |view| view.state == ThreadState::Working);
    assert!(file.exists(), "a parent whose task works lost its secret's file");
    // The task answered, its parent is told and goes quiet; left alone long enough, it settles,
    // and its file goes.
    h.send(Command::RefuseSecret { thread: task, ask: ask.id });
    h.wait_thread(parent, |view| view.state == ThreadState::Active);
    h.clock.advance(Duration::from_secs(8 * 86_400));
    h.send(Command::CloseThread);
    h.wait_thread(parent, |view| view.state == ThreadState::Settled);
    eventually("the settled parent's file is deleted", || !file.exists());
}

#[test]
fn without_a_runtime_dir_the_request_is_refused() {
    let h = Harness::without_runtime_dir("hang");
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let (text, error) = answer(&mut client, 2);
    assert!(error && text.contains("XDG_RUNTIME_DIR"), "{text}");
    h.settle(Duration::from_millis(200));
    assert!(!h.history().iter().any(|e| matches!(e, Event::Secrets { asks, .. } if !asks.is_empty())));
    assert!(!h.secrets_dir().exists());
}

#[test]
fn a_request_needs_a_label_and_a_reason() {
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    for (id, arguments) in [(2, json!({ "reason": "To log in." })), (3, json!({ "label": " ", "reason": "To log in." })), (4, json!({ "label": "sudo password" }))] {
        let result: Value = client.call(id, "request_secret", arguments);
        assert_eq!(result["isError"], json!(true), "{result}");
    }
    h.settle(Duration::from_millis(200));
    assert!(!h.history().iter().any(|e| matches!(e, Event::Secrets { .. })));
}

#[test]
fn an_over_long_label_reason_or_hint_is_refused() {
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    let long = "ä".repeat(201);
    let cases = [
        (2, json!({ "label": long, "reason": "To log in." }), "label"),
        (3, json!({ "label": "sudo password", "reason": long }), "reason"),
        (4, json!({ "label": "sudo password", "reason": "To log in.", "placeholder": long }), "placeholder"),
    ];
    for (id, arguments, name) in cases {
        let result: Value = client.call(id, "request_secret", arguments);
        assert_eq!(result["isError"], json!(true), "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains(name) && text.contains("200 characters"), "{text}");
    }
    h.settle(Duration::from_millis(200));
    assert!(!h.history().iter().any(|e| matches!(e, Event::Secrets { .. })));
    // 200 is as long as one may be, in characters, not bytes.
    let full = "ä".repeat(200);
    let arguments = json!({ "label": full, "reason": full, "placeholder": full });
    client.write(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "request_secret", "arguments": arguments } }));
    let ask = asks(&h, thread, |asks| !asks.is_empty()).remove(0);
    assert_eq!((ask.label.as_str(), ask.reason.as_str(), ask.placeholder.as_deref()), (full.as_str(), full.as_str(), Some(full.as_str())));
}

// ---- Projects on another machine

fn machines() -> Value {
    json!({ "machines": [{ "name": "PC", "ssh": "pc" }] })
}

/// A project in `folder` on the PC, once added.
fn project_on_pc(h: &Harness, folder: &Path) -> Id {
    h.send(Command::AddProject { path: folder.to_path_buf(), profile: None, machine: Some("PC".into()), screen: false });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    projects.iter().find(|p| p.id != h.project()).unwrap().id
}

/// The files in a folder, none if it isn't there.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|dir| dir.map(|entry| entry.unwrap().path()).collect()).unwrap_or_default()
}

#[test]
fn a_pc_projects_secret_is_written_on_the_pc() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("hang", machines(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password for alice");
    let ask = asked(&h, thread, "sudo password for alice");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("pc-pa55".into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(!error, "{text}");
    // The PC's path, where the agent's commands run; nothing is written here.
    let path = path_in(&text, &pc.secrets);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "pc-pa55");
    assert!(!text.contains("pc-pa55") && text.contains("sshpass -f"), "{text}");
    assert_eq!(files(&h), Vec::<PathBuf>::new());
    asks(&h, thread, <[SecretAsk]>::is_empty);
    h.wait_thread(thread, |view| !view.needs_user);
    for event in h.history() {
        let json = serde_json::to_string(&event).unwrap();
        assert!(!json.contains("pc-pa55"), "{json}");
    }
}

#[test]
fn settling_or_deleting_a_pc_thread_drops_its_secrets_there() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", machines(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let (settled, deleted, kept) = (idle_thread_in(&h, project), idle_thread_in(&h, project), idle_thread_in(&h, project));
    let given = |thread: Id, label: &str| {
        let mut client = connect(&h, thread);
        request(&mut client, 2, label);
        let ask = asked(&h, thread, label);
        h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
        let (text, error) = answer(&mut client, 2);
        assert!(!error, "{text}");
        path_in(&text, &pc.secrets)
    };
    let (one, two, three) = (given(settled, "one"), given(deleted, "two"), given(kept, "three"));
    assert!(one.exists() && two.exists() && three.exists());
    h.send(Command::Settle { thread: settled });
    eventually("the settled thread's file on the PC is deleted", || !one.exists());
    h.send(Command::DeleteThread { thread: deleted });
    eventually("the deleted thread's file on the PC is deleted", || !two.exists());
    assert!(three.exists());
    assert_eq!(files(&h), Vec::<PathBuf>::new());
}

#[test]
fn quitting_drops_the_secrets_on_the_pc() {
    let pc = Pc::start(MACHINE);
    let mut h = Harness::with_config("turn", machines(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = idle_thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let ask = asked(&h, thread, "sudo password");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(!error, "{text}");
    let path = path_in(&text, &pc.secrets);
    assert!(path.exists());
    // The PC's service goes on: its file goes because Kapelle told it to before it quit.
    let quitting = Instant::now();
    h.stop();
    assert!(quitting.elapsed() < Duration::from_secs(4), "{:?}", quitting.elapsed());
    assert!(!path.exists(), "the PC's file outlived Kapelle");
}

#[test]
fn a_restart_keeps_the_secrets_on_the_pc_and_settling_after_it_drops_them() {
    let pc = Pc::start(MACHINE);
    let mut h = Harness::with_config("turn", machines(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = idle_thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let ask = asked(&h, thread, "sudo password");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(!error, "{text}");
    let path = path_in(&text, &pc.secrets);
    h.restart_itself();
    assert!(path.exists(), "a restart dropped the secret on the PC");
    // The Kapelle started again knows the thread has secrets there.
    h.send(Command::Settle { thread });
    eventually("the settled thread's file on the PC is deleted after the restart", || !path.exists());
}

#[test]
fn a_pc_too_old_to_take_a_secret_is_named() {
    let pc = Pc::start(MACHINE);
    // So old it skips the request without a word: the answer is given up at the ask deadline.
    let older = BeforeSecrets::new(&pc, true);
    let h = Harness::with_ask_wait("hang", machines(), older.dialer(), Duration::from_millis(500));
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let ask = asked(&h, thread, "sudo password");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
    assert_eq!(answer(&mut client, 2), ("The Kapelle on PC is too old to take a secret; update it.".to_string(), true));
    asks(&h, thread, <[SecretAsk]>::is_empty);
    assert_eq!((files_in(&pc.secrets), files(&h)), (Vec::new(), Vec::new()));
    // The call goes on as usual after it.
    assert_eq!(client.request(3, "ping", json!({}))["result"], json!({}));
}

#[test]
fn a_pc_that_does_not_know_the_request_is_named_too_old() {
    let pc = Pc::start(MACHINE);
    let older = BeforeSecrets::new(&pc, false);
    let h = Harness::with_config("hang", machines(), older.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let ask = asked(&h, thread, "sudo password");
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
    assert_eq!(answer(&mut client, 2), ("The Kapelle on PC is too old to take a secret; update it.".to_string(), true));
    assert_eq!((files_in(&pc.secrets), files(&h)), (Vec::new(), Vec::new()));
}

#[test]
fn a_secret_for_a_pc_that_is_away_is_not_sent() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let h = Harness::with_config("hang", machines(), gate.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = thread_in(&h, project);
    let mut client = connect(&h, thread);
    request(&mut client, 2, "sudo password");
    let ask = asked(&h, thread, "sudo password");
    // The PC goes away before the user gives it.
    gate.close();
    gate.cut.cut();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC" && !m.connected)));
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret("s3cret".into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(error && text.contains("PC isn't connected"), "{text}");
    asks(&h, thread, <[SecretAsk]>::is_empty);
    // Back, it isn't sent then either.
    gate.open();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC" && m.connected)));
    h.settle(Duration::from_millis(300));
    assert_eq!((files_in(&pc.secrets), files(&h)), (Vec::new(), Vec::new()));
}

// ---- Going along

/// An idle thread in `project` whose agent was given `value` as `label`, and the file it is in, in
/// `dir`.
fn thread_given(h: &Harness, project: Id, label: &str, value: &str, dir: &Path) -> (Id, PathBuf) {
    let thread = idle_thread_in(h, project);
    let mut client = connect(h, thread);
    request(&mut client, 2, label);
    let ask = asked(h, thread, label);
    h.send(Command::GiveSecret { thread, ask: ask.id, value: Secret(value.into()) });
    let (text, error) = answer(&mut client, 2);
    assert!(!error, "{text}");
    asks(h, thread, <[SecretAsk]>::is_empty);
    (thread, path_in(&text, dir))
}

/// The file the next message of `thread` tells its agent `label` is in.
fn told_path(h: &Harness, thread: Id, project: Id, label: &str) -> PathBuf {
    let before = user_texts(&h.log()).len();
    h.send(send(thread, project, "go on"));
    eventually("the agent is told", || user_texts(&h.log()).len() > before);
    let told = user_texts(&h.log()).pop().unwrap();
    assert!(told.ends_with("go on"), "{told}");
    let line = told.lines().find(|line| line.starts_with(&format!("- {label}: `"))).unwrap_or_else(|| panic!("not told of {label}: {told}"));
    PathBuf::from(line.split('`').nth(1).unwrap())
}

#[test]
fn a_moved_threads_secret_goes_along() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let (t, before) = thread_given(&laptop, laptop.project(), "sudo password", "hunter2", &laptop.secrets_dir());
    let part = crate::service_moving::export(&laptop, t, 0).unwrap();
    assert!(!format!("{part:?}").contains("hunter2"), "never shown");
    laptop.send(Command::KeepThread { thread: t });
    crate::service_moving::carry(&laptop, &pc, pc.project(), t);
    eventually("its file here is deleted", || !before.exists());
    // Its agent is told where it is there.
    let after = told_path(&pc, t, pc.project(), "sudo password");
    assert!(after.starts_with(pc.secrets_dir()), "{}", after.display());
    assert_eq!(std::fs::read_to_string(&after).unwrap(), "hunter2");
    // Gone with the thread there.
    pc.send(Command::DeleteThread { thread: t });
    eventually("its file there is deleted", || !after.exists());
    for (h, json) in [&laptop, &pc].into_iter().flat_map(|h| h.history().into_iter().map(move |e| (h, serde_json::to_string(&e).unwrap()))) {
        assert!(!json.contains("hunter2") || json.contains("threadExported") && std::ptr::eq(h, &laptop), "{json}");
    }
}

#[test]
fn a_secret_follows_its_projects_folder_to_another_machine_and_back() {
    let pc = Pc::start(MACHINE);
    let there = pc.folder("clone");
    let mut h = Harness::with_config("turn", machines(), pc.dialer());
    let (t, here) = thread_given(&h, h.project(), "token", "t0ken", &h.secrets_dir());
    assert_eq!(crate::service_moving::place(&h, h.project(), Some("PC"), &there), None);
    eventually("it is on the PC", || files_in(&pc.secrets).len() == 1 && !here.exists());
    let path = told_path(&h, t, h.project(), "token");
    assert_eq!((path.parent(), std::fs::read_to_string(&path).unwrap()), (Some(pc.secrets.as_path()), "t0ken".to_string()));
    h.wait_thread(t, |view| view.state == ThreadState::Active);
    // Kapelle restarted meanwhile knows of it too.
    h.restart_itself();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC")));
    h.send(Command::ReconnectMachine { name: "PC".into() });
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC" && m.connected)));
    assert_eq!(crate::service_moving::place(&h, h.project(), None, &h.project_dir()), None);
    eventually("it is here again", || files_in(&pc.secrets).is_empty() && files(&h).len() == 1);
    let path = told_path(&h, t, h.project(), "token");
    assert_eq!((path.starts_with(h.secrets_dir()), std::fs::read_to_string(&path).unwrap()), (true, "t0ken".to_string()));
    // What the PC keeps of its answers doesn't have it.
    for name in ["remote.sqlite", "remote.sqlite-wal"] {
        let kept = std::fs::read(pc.paths.remote_database().with_file_name(name)).unwrap_or_default();
        assert!(!kept.windows(6).any(|w| w == b"t0ken\0" || w.starts_with(b"t0ken")), "{name}");
    }
}

#[test]
fn a_secret_that_cant_go_along_is_said_to_be_left() {
    let pc = Pc::start(MACHINE);
    let there = pc.folder("clone");
    let older = BeforeSecrets::new(&pc, false);
    let h = Harness::with_config("turn", machines(), older.dialer());
    let (t, here) = thread_given(&h, h.project(), "token", "t0ken", &h.secrets_dir());
    assert_eq!(crate::service_moving::place(&h, h.project(), Some("PC"), &there), None);
    eventually("the file here goes", || !here.exists());
    let said = "You gave this thread “token”, which didn't come along (the Kapelle on PC is too old to take it). Its agent has to ask for it again.";
    eventually("it is said", || common::items(&h, t).iter().any(|item| matches!(&item.body, kapelle_core::model::ItemBody::Notice { text, .. } if text == said)));
    assert_eq!(files_in(&pc.secrets), Vec::<PathBuf>::new());
}

#[test]
fn a_thread_told_that_a_secret_was_left_is_still_one_nobody_touched() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let (t, _) = thread_given(&laptop, laptop.project(), "token", "t0ken", &laptop.secrets_dir());
    let mut part = crate::service_moving::export(&laptop, t, 0).unwrap();
    part.secrets[0].value = None;
    assert!(crate::service_moving::import(&pc, pc.project(), t, part).unwrap());
    let said = |h: &Harness| common::items(h, t).iter().any(|item| matches!(&item.body, kapelle_core::model::ItemBody::Notice { text, .. } if text.contains("“token”, which didn't come along")));
    assert!(said(&pc));
    // The move was cut there; the thread went on where it was, and is moved again.
    laptop.send(Command::KeepThread { thread: t });
    laptop.send(send(t, laptop.project(), "more"));
    eventually("it went on", || user_texts(&laptop.log()).iter().any(|text| text.ends_with("more")));
    laptop.wait_thread(t, |view| view.state == ThreadState::Active);
    crate::service_moving::carry(&laptop, &pc, pc.project(), t);
    let path = told_path(&pc, t, pc.project(), "token");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "t0ken");
}
