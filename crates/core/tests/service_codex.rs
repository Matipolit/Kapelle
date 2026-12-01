//! Codex threads through the whole service, on the fake `codex` beside the fake `claude`.

mod common;

use std::path::Path;

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ModelChoice, PermissionMode, ThreadState};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::t3::fixture::T3Home;
use serde_json::{Value, json};

fn codex_model() -> ModelChoice {
    ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: [("effort".into(), "low".into())].into() }
}

/// A message to `thread` on Codex.
fn send_codex(thread: Id, project: Id, text: &str) -> Command {
    Command::Send { thread, project, text: text.into(), images: Vec::new(), model: codex_model(), permission_mode: PermissionMode::FullAccess, profile: None }
}

fn items(h: &Harness, thread: Id) -> Vec<Item> {
    h.send(Command::OpenThread { thread });
    match h.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)) {
        Event::ThreadOpened { items, .. } => items,
        _ => unreachable!(),
    }
}

/// The requests of `method` Kapelle sent the fake Codex.
fn sent(log: &Path, method: &str) -> Vec<Value> {
    codex_requests(log).into_iter().filter(|request| request["method"] == method).collect()
}

/// Sends, and waits for the turn to come and go.
fn turn(h: &Harness, thread: Id, text: &str) {
    h.send(send_codex(thread, h.project(), text));
    h.wait_thread(thread, |v| v.state == ThreadState::Working);
    h.wait_thread(thread, |v| v.state == ThreadState::Active);
}

#[test]
fn a_codex_thread_end_to_end() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    turn(&h, t, "change the notes");
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|item| item.body).collect();
    assert_eq!(bodies[0], ItemBody::UserMessage { text: "change the notes".into() });
    assert!(bodies.contains(&ItemBody::AssistantMessage { text: "Changed the first line to done.".into(), streaming: false }), "{bodies:?}");
    let stored = h.thread(t);
    assert_eq!((stored.provider.as_str(), stored.session.as_deref()), ("codex", Some("thr-1")));
    let start = &sent(&h.codex_log(), "thread/start")[0]["params"];
    assert_eq!((start["model"].as_str(), start["config"]["model_reasoning_effort"].as_str()), (Some("gpt-6-luna"), Some("low")));
    assert_eq!(start["cwd"].as_str(), h.project_dir().to_str());
    // Claude wasn't asked to run it.
    assert!(session_argvs(&h.log()).is_empty());
}

#[test]
fn codex_is_listed_with_its_models() {
    let h = Harness::with_codex("turn", "service");
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "codex" && !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    let codex = providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(codex.available, "{}", codex.problem);
    assert_eq!((codex.name.as_str(), codex.account.as_str()), ("Codex", "user@example.com"));
    assert_eq!(codex.models[0].id, "gpt-6.2-sol");
    assert_eq!(codex.permission_modes, [PermissionMode::FullAccess, PermissionMode::Ask]);
}

#[test]
fn codex_thread_resumes_after_the_server_died() {
    let h = Harness::with_codex("turn", "service_dies");
    let t = Id::new();
    turn(&h, t, "change the notes");
    // The process dies 100 ms after the turn; the thread's session with it.
    std::thread::sleep(std::time::Duration::from_millis(400));
    turn(&h, t, "and again");
    assert_eq!(codex_processes(&h.codex_log()), 2);
    let resumed = sent(&h.codex_log(), "thread/resume");
    assert_eq!(resumed.len(), 1, "{resumed:?}");
    assert_eq!(resumed[0]["params"]["threadId"], "thr-1");
}

#[test]
fn codex_missing_keeps_the_message() {
    let h = Harness::with_codex_program("turn", "/nonexistent/codex".into());
    let t = Id::new();
    h.send(send_codex(t, h.project(), "hello"));
    let Event::SendFailed { text, message, .. } = h.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert_eq!(text, "hello");
    assert!(message.starts_with("Couldn't start Codex:") && message.ends_with("Run `codex` in a terminal to fix this."), "{message}");
    assert!(h.sidebar().1.is_empty());
}

#[test]
fn imported_codex_chat_carries_on() {
    let h = Harness::with_codex("turn", "service");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    t3.thread(
        "t-c",
        "p-kap",
        json!({
            "title": "Prune the hedge",
            "createdAt": "2026-10-03T09:00:00.000Z",
            "updatedAt": "2026-10-03T09:00:00.000Z",
            "modelSelection": { "instanceId": "codex_0a1b2c3d", "model": "gpt-6.2-sol" },
            "activeProviderThreadId": "pt-c",
            "titleRenamed": null, "settledOverride": null, "settledAt": null, "unsettledAt": null, "worktreePath": null, "lineage": null,
        }),
    );
    t3.item("t-c", 1, Some("t-c-r1"), json!({ "type": "user_message", "status": "completed", "text": "How tall?" }));
    t3.item("t-c", 2, Some("t-c-r1"), json!({ "type": "assistant_message", "status": "completed", "text": "Two metres." }));
    t3.count("t-c", 2);
    t3.provider_thread("pt-c", "t-c", "thr-7");
    h.send(Command::ImportT3Chats { chats: vec!["t-c".into()], profile: None });
    h.wait(|e| matches!(e, Event::T3ImportDone { imported: 1, .. }));
    let found = |threads: &[kapelle_core::protocol::ThreadView]| threads.iter().find(|view| view.thread.imported.as_ref().is_some_and(|imported| imported.id == "t-c")).cloned();
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { threads, .. } if found(threads).is_some()));
    let Event::Sidebar { threads, .. } = event else { unreachable!() };
    let thread = found(&threads).unwrap().thread;
    assert_eq!(thread.provider, "codex");
    let model = ModelChoice { provider: "codex".into(), model: "gpt-6.2-sol".into(), options: Default::default() };
    h.send(Command::Send { thread: thread.id, project: thread.project, text: "shorter".into(), images: Vec::new(), model, permission_mode: PermissionMode::FullAccess, profile: None });
    h.wait_thread(thread.id, |v| v.state == ThreadState::Working);
    h.wait_thread(thread.id, |v| v.state == ThreadState::Active);
    let forked = sent(&h.codex_log(), "thread/fork");
    assert_eq!(forked[0]["params"]["threadId"], "thr-7");
    let stored = h.thread(thread.id);
    assert_eq!((stored.session.as_deref(), stored.fork_session), (Some("thr-1"), false));
}
