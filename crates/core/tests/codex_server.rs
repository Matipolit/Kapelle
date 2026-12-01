//! The shared Codex app-server against the fake `codex`.

mod common;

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
    let (first, mut first_events) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (second, mut second_events) = adapter.server().unwrap().open("thread/start", start(dir.path())).await.unwrap();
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
    let (_, mut first) = server.open("thread/start", start(dir.path())).await.unwrap();
    let (_, mut second) = server.open("thread/start", start(dir.path())).await.unwrap();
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
    server.open("thread/start", start(dir.path())).await.unwrap();
    server.drop_thread("thr-1");
    tokio::time::sleep(CODEX_IDLE + GRACE).await;
    let entries = read_log(&log);
    assert!(entries.iter().any(|entry| entry["eof"] == true), "{entries:?}");
    let lines = codex_lines(&log);
    assert_eq!(lines.last().unwrap()["method"], "thread/unsubscribe");
    assert_eq!(lines.last().unwrap()["params"]["threadId"], "thr-1");
    assert!(!server.is_alive());
}

#[tokio::test]
async fn missing_program_is_said_plainly() {
    let err = CodexAdapter::new("no-such-codex".into()).server().err().expect("it fails");
    assert!(err.0.contains("didn't find"), "{}", err.0);
}
