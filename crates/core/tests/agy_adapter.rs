//! The Antigravity adapter's sessions against the fake `codex`, which stands in for `agy acp`.

use crate::common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use common::*;
use kapelle_core::agent::{Adapter, AgentEvent, Answer, SessionCommand, SessionSpec, TurnOutcome};
use kapelle_core::model::{ApprovalState, Id, ItemBody, PermissionMode};
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

fn spec(cwd: &Path) -> SessionSpec {
    SessionSpec {
        cwd: cwd.to_path_buf(),
        model: "gemini-4-neon".into(),
        options: BTreeMap::from([("effort".to_string(), "low".to_string())]),
        permission_mode: PermissionMode::FullAccess,
        resume: None,
        fork: false,
        new_session: Id::new(),
        remote: None,
        usage: None,
        bridge: None,
        tasks: false,
        read_dirs: Vec::new(),
    }
}

fn started(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::SessionStarted { .. })
}

fn finished(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnFinished { .. })
}

fn exited(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::Exited { .. })
}

fn user(text: &str) -> SessionCommand {
    SessionCommand::User { text: text.into(), images: Vec::new() }
}

/// The requests of `method` Kapelle sent.
fn sent(log: &Path, method: &str) -> Vec<Value> {
    codex_requests(log).into_iter().filter(|request| request["method"] == method).collect()
}

/// Waits up to two seconds for Kapelle to have written a line with `method`: its place among
/// everything it wrote.
async fn written(log: &Path, method: &str) -> usize {
    for _ in 0..200 {
        if let Some(at) = codex_lines(log).iter().position(|line| line["method"] == method) {
            return at;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no {method}: {:?}", codex_lines(log));
}

/// Waits up to two seconds for Kapelle's answer to the fake's request `id`.
async fn answer_to(log: &Path, id: u64) -> Value {
    for _ in 0..200 {
        if let Some(answer) = codex_lines(log).into_iter().find(|line| line["id"] == id && line.get("method").is_none()) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no answer to {id}");
}

/// What comes in `time`, having waited for all of it.
async fn within(events: &mut tokio::sync::mpsc::UnboundedReceiver<AgentEvent>, time: Duration) -> Vec<AgentEvent> {
    tokio::time::sleep(time).await;
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(event);
    }
    seen
}

#[tokio::test]
async fn a_turn_streams_and_ends() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("talk"));
    let events = collect(&mut rx, finished).await;
    let [AgentEvent::SessionStarted { session: name }, AgentEvent::TurnStarted, AgentEvent::ItemStarted { key, parent: None, body }, AgentEvent::TextDelta { key: more, delta }, AgentEvent::ItemUpdated { key: whole, body: said }, AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }] =
        events.as_slice()
    else {
        panic!("{events:#?}")
    };
    assert_eq!(name, "thr-1");
    assert_eq!(*body, ItemBody::AssistantMessage { text: "Hello".into(), streaming: true });
    assert_eq!((more, delta.as_str(), whole), (key, " there.\n", key));
    assert_eq!(*said, ItemBody::AssistantMessage { text: "Hello there.".into(), streaming: false });

    // The session was opened in its folder and set up before it was said to have started.
    assert_eq!(sent(&log, "session/new")[0]["params"]["cwd"].as_str(), dir.path().to_str());
    let set: Vec<Value> = sent(&log, "session/set_config_option").into_iter().map(|request| request["params"].clone()).collect();
    assert_eq!(
        set,
        [
            json!({ "sessionId": "thr-1", "configId": "model", "value": "gemini-4-neon" }),
            json!({ "sessionId": "thr-1", "configId": "thought_level", "value": "low" }),
            json!({ "sessionId": "thr-1", "configId": "mode", "value": "accept-edits" }),
        ]
    );
    assert_eq!(sent(&log, "session/prompt")[0]["params"], json!({ "sessionId": "thr-1", "prompt": [{ "type": "text", "text": "talk" }] }));

    session.send(SessionCommand::Close);
    assert_eq!(collect(&mut rx, exited).await, [AgentEvent::Exited { detail: String::new() }]);
    assert!(rx.recv().await.is_none());
    let closed = written(&log, "session/close").await;
    assert_eq!(codex_lines(&log)[closed]["params"], json!({ "sessionId": "thr-1" }));
    // The turn was over: nothing to cancel.
    assert!(codex_lines(&log).iter().all(|line| line["method"] != "session/cancel"));
}

#[tokio::test]
async fn a_stop_agy_ignores_ends_the_turn_and_its_late_end_ends_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("late"));
    collect(&mut rx, |event| matches!(event, AgentEvent::ItemStarted { .. })).await;
    let asked = std::time::Instant::now();
    session.send(SessionCommand::Stop);
    let events = collect(&mut rx, finished).await;
    // What had streamed is closed, then the turn.
    let [AgentEvent::ItemUpdated { body: ItemBody::AssistantMessage { text, streaming: false }, .. }, AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }] = events.as_slice() else {
        panic!("{events:#?}")
    };
    assert_eq!(text, "Thinking");
    assert!(asked.elapsed() >= GRACE && asked.elapsed() < GRACE * 3, "{:?}", asked.elapsed());
    assert_eq!(codex_lines(&log)[written(&log, "session/cancel").await], json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": "thr-1" } }));

    // The next turn is running when the first one's end comes after all: it isn't the next one's.
    session.send(user("hang"));
    let events = within(&mut rx, Duration::from_millis(900)).await;
    assert_eq!(events.first(), Some(&AgentEvent::TurnStarted));
    assert!(!events.iter().any(finished), "{events:#?}");
    // A stop with no turn running does nothing; this one has one.
    session.send(SessionCommand::Stop);
    let events = collect(&mut rx, finished).await;
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }));
    session.send(SessionCommand::Stop);
    assert_eq!(within(&mut rx, GRACE * 2).await, []);
}

#[tokio::test]
async fn close_mid_turn_cancels_it_first() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("hang"));
    collect(&mut rx, |event| matches!(event, AgentEvent::ItemStarted { .. })).await;
    session.send(SessionCommand::Close);
    let events = collect(&mut rx, exited).await;
    assert_eq!(events, [AgentEvent::Exited { detail: String::new() }]);
    assert!(rx.recv().await.is_none());
    let closed = written(&log, "session/close").await;
    assert!(written(&log, "session/cancel").await < closed);
}

#[tokio::test]
async fn a_missing_session_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(SessionSpec { resume: Some("s-gone".into()), ..spec(dir.path()) }, tx).unwrap();
    // Sent before the resume has answered.
    session.send(user("carry on"));
    let events = collect(&mut rx, exited).await;
    assert_eq!(events, [AgentEvent::SessionMissing, AgentEvent::Exited { detail: String::new() }]);
    assert!(rx.recv().await.is_none());
    assert!(sent(&log, "session/prompt").is_empty());
}

#[tokio::test]
async fn a_resumed_session_is_the_one_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    // Sent before the resume has answered: it waits for it.
    let session = fake_agy_adapter("session", &log).start(SessionSpec { resume: Some("s-9".into()), permission_mode: PermissionMode::Ask, ..spec(dir.path()) }, tx).unwrap();
    session.send(user("talk"));
    let events = collect(&mut rx, finished).await;
    // agy's reply names no session.
    assert_eq!(events[..2], [AgentEvent::SessionStarted { session: "s-9".into() }, AgentEvent::TurnStarted]);
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    assert_eq!(sent(&log, "session/resume")[0]["params"]["sessionId"], "s-9");
    assert_eq!(sent(&log, "session/set_config_option")[2]["params"], json!({ "sessionId": "s-9", "configId": "mode", "value": "default" }));
    assert_eq!(sent(&log, "session/prompt")[0]["params"]["sessionId"], "s-9");
}

#[tokio::test]
async fn close_while_opening_ends_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(SessionSpec { resume: Some("s-hangs".into()), ..spec(dir.path()) }, tx).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    session.send(SessionCommand::Close);
    let events = tokio::time::timeout(GRACE * 3, collect(&mut rx, exited)).await.expect("it ends without the resume's answer");
    assert_eq!(events, [AgentEvent::Exited { detail: String::new() }]);
}

#[tokio::test]
async fn stop_while_opening_ends_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(SessionSpec { resume: Some("s-hangs".into()), ..spec(dir.path()) }, tx).unwrap();
    session.send(user("carry on"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    session.send(SessionCommand::Stop);
    let events = tokio::time::timeout(GRACE * 3, collect(&mut rx, finished)).await.expect("the turn ends without the resume's answer");
    assert_eq!(events, [AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }]);
    assert!(sent(&log, "session/prompt").is_empty());
}

#[tokio::test]
async fn a_session_ends_when_agy_dies() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_agy_adapter("dies", &log);
    let (first_tx, mut first) = unbounded_channel();
    let (second_tx, mut second) = unbounded_channel();
    let _one = adapter.start(spec(dir.path()), first_tx).unwrap();
    collect(&mut first, started).await;
    let _two = adapter.start(spec(dir.path()), second_tx).unwrap();
    for events in [&mut first, &mut second] {
        let got = tokio::time::timeout(Duration::from_secs(3), collect(events, exited)).await.unwrap();
        let Some(AgentEvent::Exited { detail }) = got.last() else { unreachable!() };
        assert!(detail.contains("boom"), "{detail}");
        assert!(events.recv().await.is_none());
    }
}

#[tokio::test]
async fn an_approval_is_answered_with_agys_option() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_agy_adapter("session", &log);
    for (answer, option) in [(Answer::Allow, "yes"), (Answer::Deny { message: "Don't.".into() }, "no")] {
        let (tx, mut rx) = unbounded_channel();
        let session = adapter.start(SessionSpec { permission_mode: PermissionMode::Ask, ..spec(dir.path()) }, tx).unwrap();
        session.send(user("ask"));
        let events = collect(&mut rx, |event| matches!(event, AgentEvent::ApprovalAsked { .. })).await;
        let Some(AgentEvent::ApprovalAsked { body: ItemBody::Approval { request, tool, summary, state: ApprovalState::Pending }, input, .. }) = events.last() else { unreachable!() };
        assert_eq!((tool.as_str(), summary.as_str(), input), ("run_command", "ls", &json!({ "CommandLine": "ls" })));
        session.send(SessionCommand::Answer { request: request.clone(), answer });
        let events = collect(&mut rx, finished).await;
        assert_eq!(events, [AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }]);
        let id: u64 = request.parse().unwrap();
        assert_eq!(answer_to(&log, id).await, json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "selected", "optionId": option } } }));
    }
}

#[tokio::test]
async fn full_access_allows_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("ask"));
    let events = collect(&mut rx, finished).await;
    assert_eq!(events, [AgentEvent::SessionStarted { session: "thr-1".into() }, AgentEvent::TurnStarted, AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }]);
    assert_eq!(answer_to(&log, 1001).await["result"], json!({ "outcome": { "outcome": "selected", "optionId": "yes" } }));
}

#[tokio::test]
async fn an_unknown_request_is_refused_with_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_agy_adapter("session", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("odd"));
    let events = collect(&mut rx, finished).await;
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    assert_eq!(answer_to(&log, 1001).await, json!({ "jsonrpc": "2.0", "id": 1001, "error": { "code": -32601, "message": "Kapelle doesn't handle this request" } }));
}
