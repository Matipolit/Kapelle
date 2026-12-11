//! The shared Codex app-server against the fake `codex`.

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::agent::codex::CodexAdapter;
use kapelle_core::agent::codex::server::FromServer;
use serde_json::json;

fn start(cwd: &std::path::Path) -> serde_json::Value {
    json!({ "cwd": cwd, "model": "gpt-6.2-sol" })
}

/// The next message for a thread, waiting at most a second.
async fn next(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<FromServer>) -> Option<FromServer> {
    tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await.expect("something comes")
}

#[tokio::test]
async fn two_threads_on_one_process() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("two_threads", &log);
    let server = adapter.server().unwrap();
    let (first, mut first_events, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (second, mut second_events, _) = adapter.server().unwrap().open("thread/start", start(dir.path())).await.unwrap();
    assert_eq!((first["thread"]["id"].as_str(), second["thread"]["id"].as_str()), (Some("thr-1"), Some("thr-2")));
    assert_eq!(codex_processes(&log), 1);
    // Each hears only of its own thread.
    for (events, thread) in [(&mut first_events, "thr-1"), (&mut second_events, "thr-2")] {
        match next(events).await {
            Some(FromServer::Notification { method, params }) => {
                assert_eq!(method, "thread/status/changed");
                assert_eq!(params["threadId"], thread);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(first_events.try_recv().is_err() && second_events.try_recv().is_err());
}

#[tokio::test]
async fn initialize_comes_first() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("two_threads", &log).server().unwrap();
    server.open("thread/start", start(dir.path())).await.unwrap();
    let lines = codex_lines(&log);
    assert_eq!(lines[0]["method"], "initialize");
    assert_eq!(lines[0]["params"]["clientInfo"]["name"], "kapelle");
    assert_eq!(lines[0]["params"]["clientInfo"]["title"], "Kapelle");
    assert_eq!(lines[0]["params"]["capabilities"]["optOutNotificationMethods"], json!(["remoteControl/status/changed"]));
    assert_eq!(lines[1], json!({ "method": "initialized" }));
    assert_eq!(lines[2]["method"], "thread/start");
}

#[tokio::test]
async fn a_dead_server_ends_every_session() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("dies", &log);
    let server = adapter.server().unwrap();
    let (_, mut first, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (_, mut second, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    for events in [&mut first, &mut second] {
        match next(events).await {
            Some(FromServer::Gone { detail }) => assert!(detail.contains("boom"), "{detail}"),
            other => panic!("{other:?}"),
        }
        // Exactly once: the receiver ends after it.
        assert_eq!(next(events).await, None);
    }
    assert!(!server.is_alive());
    assert!(server.call("model/list", json!({})).await.is_err());
    // The next asks for a new process.
    let again = adapter.server().unwrap();
    again.open("thread/start", start(dir.path())).await.unwrap();
    assert_eq!(codex_processes(&log), 2);
}

#[tokio::test]
async fn idle_server_closes() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("two_threads", &log).server().unwrap();
    let (_, _events, token) = server.open("thread/start", start(dir.path())).await.unwrap();
    server.drop_thread("thr-1", token);
    tokio::time::sleep(CODEX_IDLE + GRACE).await;
    let entries = read_log(&log);
    assert!(entries.iter().any(|entry| entry["eof"] == true), "{entries:?}");
    let lines = codex_lines(&log);
    assert_eq!(lines.last().unwrap()["method"], "thread/unsubscribe");
    assert_eq!(lines.last().unwrap()["params"]["threadId"], "thr-1");
    assert!(!server.is_alive());
}

#[tokio::test]
async fn a_dropped_session_leaves_the_next_on_its_thread() {
    // A model change ends one session and resumes the same thread in the next.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("two_threads", &log).server().unwrap();
    let (_, mut old, old_token) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (_, mut new, _) = server.open("thread/resume", json!({ "threadId": "thr-1" })).await.unwrap();
    server.drop_thread("thr-1", old_token);
    match next(&mut new).await {
        Some(FromServer::Notification { method, .. }) => assert_eq!(method, "thread/status/changed"),
        other => panic!("{other:?}"),
    }
    // The old one hears nothing more, and Codex wasn't told to drop the thread.
    while let Ok(message) = old.try_recv() {
        assert!(matches!(message, FromServer::Notification { .. }), "{message:?}");
    }
    assert!(codex_requests(&log).iter().all(|request| request["method"] != "thread/unsubscribe"));
}

#[tokio::test]
async fn a_codex_that_never_answers_is_given_up_on() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("silent", &log);
    let started = std::time::Instant::now();
    let err = tokio::time::timeout(Duration::from_secs(3), adapter.server().unwrap().open("thread/start", start(dir.path())))
        .await
        .expect("it doesn't wait for ever")
        .err()
        .expect("it fails");
    assert!(err.message.contains("didn't answer"), "{}", err.message);
    assert!(started.elapsed() < CODEX_START_WAIT + GRACE * 4, "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_child_holding_stderr_doesnt_hold_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("dies_orphan", &log).server().unwrap();
    let (_, mut events, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    let started = std::time::Instant::now();
    match tokio::time::timeout(Duration::from_millis(1500), events.recv()).await.expect("the end is told before the child ends") {
        Some(FromServer::Gone { detail }) => assert!(detail.contains("boom"), "{detail}"),
        other => panic!("{other:?}"),
    }
    assert!(started.elapsed() < Duration::from_millis(1500));
}

#[tokio::test]
async fn missing_program_is_said_plainly() {
    let err = CodexAdapter::new("no-such-codex".into()).server().err().expect("it fails");
    assert!(err.0.contains("didn't find"), "{}", err.0);
}

#[tokio::test]
async fn a_subagents_thread_comes_with_its_parents_and_is_cancelled_without_it() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("subagent_orphan", &log).server().unwrap();
    let (opened, mut events, token) = server.open("thread/start", start(dir.path())).await.unwrap();
    let thread = opened["thread"]["id"].as_str().unwrap().to_string();
    server.call("turn/start", json!({ "threadId": thread, "input": [] })).await.unwrap();
    // The subagent's start comes on the parent's receiver.
    match next(&mut events).await {
        Some(FromServer::Notification { method, params }) => {
            assert_eq!(method, "thread/started");
            assert_eq!(params["thread"]["id"], "child-1");
        }
        other => panic!("{other:?}"),
    }
    // Its parent's session goes: what it asks after is answered as cancelled.
    server.drop_thread(&thread, token);
    let mut answer = None;
    for _ in 0..200 {
        answer = codex_lines(&log).into_iter().find(|line| line["id"] == 1001 && line.get("method").is_none());
        if answer.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(answer.expect("answered")["result"], json!({ "decision": "cancel" }));
}

/// Waits up to two seconds for the fake's answer to its request `id`.
async fn answer_to(log: &std::path::Path, id: u64) -> serde_json::Value {
    for _ in 0..200 {
        if let Some(answer) = codex_lines(log).into_iter().find(|line| line["id"] == id && line.get("method").is_none()) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no answer to {id}");
}

#[tokio::test]
async fn a_subagent_goes_only_to_its_parents_session() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("subagent_two", &log).server().unwrap();
    let (_, mut first, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (_, mut second, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    server.call("turn/start", json!({ "threadId": "thr-2", "input": [], "case": "children" })).await.unwrap();
    let mut heard = Vec::new();
    while heard.len() < 3 {
        match next(&mut second).await {
            Some(FromServer::Notification { method, params }) => heard.push((method, params["threadId"].as_str().or(params["thread"]["id"].as_str()).unwrap_or_default().to_string())),
            Some(FromServer::Request { id, params, .. }) => {
                heard.push(("request".into(), params["threadId"].as_str().unwrap_or_default().to_string()));
                assert_eq!(id, json!(1002));
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(heard, [("thread/started".to_string(), "child-b".to_string()), ("thread/status/changed".into(), "child-b".into()), ("request".into(), "child-b".into())]);
    // The thread of no session's was refused; the other session heard nothing.
    assert_eq!(answer_to(&log, 1001).await["error"]["code"], -32603);
    assert!(first.try_recv().is_err());
}

#[tokio::test]
async fn a_subagents_thread_with_a_session_of_its_own_is_that_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let server = fake_codex_adapter("subagent_two", &log).server().unwrap();
    let (_, mut parent, _) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (_, mut own, token) = server.open("thread/start", start(dir.path())).await.unwrap();
    server.call("turn/start", json!({ "threadId": "thr-2", "input": [], "case": "resumed" })).await.unwrap();
    match next(&mut own).await {
        Some(FromServer::Notification { method, .. }) => assert_eq!(method, "thread/started"),
        other => panic!("{other:?}"),
    }
    // Its session goes: what comes for it after goes to nobody, not to its parent's session.
    server.drop_thread("thr-2", token);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(parent.try_recv().is_err());
}
