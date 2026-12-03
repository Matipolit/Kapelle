//! The Codex adapter's sessions against the fake `codex`.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use kapelle_core::agent::{Adapter, AgentEvent, Answer, SessionCommand, SessionSpec, TurnOutcome};
use kapelle_core::model::{Id, ItemBody, PermissionMode};
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

fn spec(cwd: &Path) -> SessionSpec {
    SessionSpec {
        cwd: cwd.to_path_buf(),
        model: "gpt-6.2-sol".into(),
        options: BTreeMap::from([("effort".to_string(), "low".to_string())]),
        permission_mode: PermissionMode::FullAccess,
        resume: None,
        fork: false,
        new_session: Id::new(),
        remote: None,
        usage: None,
        bridge: None,
        tasks: false,
    }
}

fn finished(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnFinished { .. })
}

fn exited(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::Exited { .. })
}

fn final_texts(events: &[AgentEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ItemUpdated { body: ItemBody::AssistantMessage { text, streaming: false }, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn user(text: &str) -> SessionCommand {
    SessionCommand::User { text: text.into(), images: Vec::new() }
}

/// The requests of `method` Kapelle sent.
fn sent(log: &Path, method: &str) -> Vec<Value> {
    codex_requests(log).into_iter().filter(|request| request["method"] == method).collect()
}

#[tokio::test]
async fn a_turn_streams_and_ends() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("turn", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("change the notes"));
    let mut events = collect(&mut rx, finished).await;
    assert_eq!(events[0], AgentEvent::SessionStarted { session: "thr-1".into() });
    assert_eq!(final_texts(&events), ["Changed the first line to done."]);
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    session.send(SessionCommand::Close);
    events.extend(collect(&mut rx, exited).await);
    assert!(exited(events.last().unwrap()));
    assert!(rx.recv().await.is_none());

    let start = &sent(&log, "thread/start")[0]["params"];
    assert_eq!(start["config"]["model_reasoning_effort"], "low");
    let turn = &sent(&log, "turn/start")[0]["params"];
    assert_eq!((turn["threadId"].as_str(), turn["input"][0]["text"].as_str()), (Some("thr-1"), Some("change the notes")));
    // The process writes it on its own time.
    for _ in 0..100 {
        if !sent(&log, "thread/unsubscribe").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(sent(&log, "thread/unsubscribe")[0]["params"]["threadId"], "thr-1");
}

#[tokio::test]
async fn two_threads_share_one_process() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("stop", &log);
    let (first_tx, mut first) = unbounded_channel();
    let (second_tx, mut second) = unbounded_channel();
    let one = adapter.start(spec(dir.path()), first_tx).unwrap();
    collect(&mut first, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    let two = adapter.start(spec(dir.path()), second_tx).unwrap();
    collect(&mut second, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    one.send(user("talk"));
    two.send(user("change the notes"));
    // The first is mid-reply when it is stopped.
    collect(&mut first, |event| matches!(event, AgentEvent::TextDelta { .. })).await;
    one.send(SessionCommand::Stop);
    let stopped = collect(&mut first, finished).await;
    assert_eq!(stopped.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }));
    let other = collect(&mut second, finished).await;
    assert_eq!(final_texts(&other), ["Changed the first line to done."]);
    assert_eq!(other.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    // Nothing of the one in the other's: each has its own turn's end only.
    assert_eq!(stopped.iter().filter(|event| finished(event)).count(), 1);
    assert!(final_texts(&stopped).iter().all(|text| !text.contains("Changed")));
    assert_eq!(codex_processes(&log), 1);
    let interrupt = &sent(&log, "turn/interrupt")[0]["params"];
    assert_eq!((interrupt["threadId"].as_str(), interrupt["turnId"].as_str()), (Some("thr-1"), Some("turn-1")));
}

#[tokio::test]
async fn stop_unanswered_ends_the_turn_anyway() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("stop_ignored", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("talk"));
    collect(&mut rx, |event| matches!(event, AgentEvent::TextDelta { .. })).await;
    let asked = Instant::now();
    session.send(SessionCommand::Stop);
    let events = collect(&mut rx, finished).await;
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }));
    assert!(asked.elapsed() < GRACE * 3, "{:?}", asked.elapsed());
}

#[tokio::test]
async fn approval_deny_steers_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("approval", &log).start(SessionSpec { permission_mode: PermissionMode::Ask, ..spec(dir.path()) }, tx).unwrap();
    session.send(user("make a file"));
    let events = collect(&mut rx, |event| matches!(event, AgentEvent::ApprovalAsked { .. })).await;
    let Some(AgentEvent::ApprovalAsked { body: ItemBody::Approval { request, tool, .. }, .. }) = events.last() else { unreachable!() };
    assert_eq!(tool, "Bash");
    session.send(SessionCommand::Answer { request: request.clone(), answer: Answer::Deny { message: "use the other file".into() } });
    collect(&mut rx, finished).await;
    let lines = codex_lines(&log);
    let answer = lines.iter().position(|line| line["id"] == 0 && line.get("method").is_none()).expect("the request was answered");
    assert_eq!(lines[answer]["result"], json!({ "decision": "decline" }));
    let steer = lines.iter().position(|line| line["method"] == "turn/steer").expect("the message was steered in");
    assert!(steer > answer);
    assert_eq!(lines[steer]["params"]["input"][0]["text"], "use the other file");
    assert_eq!(lines[steer]["params"]["expectedTurnId"], "turn-1");
    assert_eq!(sent(&log, "thread/start")[0]["params"]["approvalPolicy"], "untrusted");
}

#[tokio::test]
async fn missing_thread_hands_back_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("missing", &log).start(SessionSpec { resume: Some("01a2ffff".into()), ..spec(dir.path()) }, tx).unwrap();
    // Sent before the resume has answered.
    session.send(user("carry on"));
    let events = collect(&mut rx, exited).await;
    assert_eq!(events, [AgentEvent::SessionMissing, AgentEvent::Exited { detail: String::new() }]);
    assert!(sent(&log, "turn/start").is_empty());
}

#[tokio::test]
async fn resume_and_fork_use_their_methods() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("resume", &log);
    let (tx, mut rx) = unbounded_channel();
    let resumed = adapter.start(SessionSpec { resume: Some("thr-9".into()), ..spec(dir.path()) }, tx).unwrap();
    let events = collect(&mut rx, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    assert_eq!(events.last(), Some(&AgentEvent::SessionStarted { session: "thr-9".into() }));
    resumed.send(user("again"));
    collect(&mut rx, finished).await;
    assert_eq!(sent(&log, "thread/resume")[0]["params"]["threadId"], "thr-9");
    assert_eq!(sent(&log, "turn/start")[0]["params"]["threadId"], "thr-9");

    let (tx, mut rx) = unbounded_channel();
    let _forked = adapter.start(SessionSpec { resume: Some("thr-9".into()), fork: true, ..spec(dir.path()) }, tx).unwrap();
    let events = collect(&mut rx, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    assert_eq!(events.last(), Some(&AgentEvent::SessionStarted { session: "thr-1".into() }));
    assert_eq!(sent(&log, "thread/fork")[0]["params"]["threadId"], "thr-9");
}

#[tokio::test]
async fn a_session_ends_when_codex_dies() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("dies", &log);
    let (first_tx, mut first) = unbounded_channel();
    let (second_tx, mut second) = unbounded_channel();
    let _one = adapter.start(spec(dir.path()), first_tx).unwrap();
    collect(&mut first, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    let _two = adapter.start(spec(dir.path()), second_tx).unwrap();
    for events in [&mut first, &mut second] {
        let got = tokio::time::timeout(Duration::from_secs(3), collect(events, exited)).await.unwrap();
        let Some(AgentEvent::Exited { detail }) = got.last() else { unreachable!() };
        assert!(detail.contains("boom"), "{detail}");
        assert!(events.recv().await.is_none());
    }
}

/// Waits up to a second for the fake to have been sent `method`.
async fn eventually_sent(log: &Path, method: &str) -> Vec<Value> {
    for _ in 0..100 {
        if !sent(log, method).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sent(log, method)
}

#[tokio::test]
async fn close_mid_turn_ends_the_turn_too() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("stop", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("talk"));
    collect(&mut rx, |event| matches!(event, AgentEvent::TextDelta { .. })).await;
    session.send(SessionCommand::Close);
    collect(&mut rx, exited).await;
    eventually_sent(&log, "thread/unsubscribe").await;
    let methods: Vec<String> = codex_requests(&log).iter().map(|request| request["method"].as_str().unwrap().to_string()).collect();
    let interrupt = methods.iter().position(|method| method == "turn/interrupt").expect("the turn was interrupted");
    let unsubscribe = methods.iter().position(|method| method == "thread/unsubscribe").unwrap();
    assert!(interrupt < unsubscribe, "{methods:?}");
}

#[tokio::test]
async fn a_turn_given_up_on_says_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("stop_late", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("talk"));
    collect(&mut rx, |event| matches!(event, AgentEvent::TextDelta { .. })).await;
    session.send(SessionCommand::Stop);
    let events = collect(&mut rx, finished).await;
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }));
    // The fake goes on with the turn regardless: none of it comes through.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let mut late = Vec::new();
    while let Ok(event) = rx.try_recv() {
        late.push(event);
    }
    assert!(late.is_empty(), "{late:?}");
}

#[tokio::test]
async fn close_while_opening_ends_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("resume_hangs", &log).start(SessionSpec { resume: Some("thr-9".into()), ..spec(dir.path()) }, tx).unwrap();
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
    let session = fake_codex_adapter("resume_hangs", &log).start(SessionSpec { resume: Some("thr-9".into()), ..spec(dir.path()) }, tx).unwrap();
    session.send(user("carry on"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    session.send(SessionCommand::Stop);
    let events = tokio::time::timeout(GRACE * 3, collect(&mut rx, finished)).await.expect("the turn ends without the resume's answer");
    assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped }));
    assert!(sent(&log, "turn/start").is_empty());
}

#[tokio::test]
async fn an_unknown_request_is_refused_with_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("unknown_request", &log).start(spec(dir.path()), tx).unwrap();
    session.send(user("go"));
    let events = collect(&mut rx, finished).await;
    assert!(events.iter().any(|event| matches!(event, AgentEvent::ItemStarted { body: ItemBody::Notice { .. }, .. })), "{events:?}");
    let answer = codex_lines(&log).into_iter().find(|line| line["id"] == 1001 && line.get("method").is_none()).expect("answered");
    assert!(answer.get("error").is_some() && answer.get("result").is_none(), "{answer}");
}

#[tokio::test]
async fn codex_refuses_a_project_on_another_machine() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, _rx) = unbounded_channel();
    let remote = kapelle_core::agent::RemoteSession { tools: String::new(), mcp_config: String::new(), prompt: String::new() };
    let err = fake_codex_adapter("turn", &log).start(SessionSpec { remote: Some(remote), ..spec(dir.path()) }, tx).err().expect("refused");
    assert!(err.0.contains("another machine"), "{}", err.0);
    assert_eq!(codex_processes(&log), 0);
}

#[tokio::test]
async fn describe_lists_account_and_models() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("describe", &log);
    let (account, models) = adapter.describe().await.unwrap();
    assert_eq!(account, "user@example.com");
    assert_eq!(models[0].id, "gpt-6.2-sol");
    assert!(models.iter().all(|model| model.options.iter().any(|option| option.id == "effort")));
    let commands = adapter.commands(dir.path().to_path_buf()).await.unwrap();
    assert!(commands.iter().any(|command| command.name == "imagegen"));
    assert_eq!(sent(&log, "skills/list")[0]["params"]["cwds"], json!([dir.path()]));
    // One process for all of it.
    assert_eq!(codex_processes(&log), 1);
}

#[tokio::test]
async fn not_signed_in() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let err = fake_codex_adapter("logged_out", &log).describe().await.unwrap_err();
    assert!(err.0.contains("codex login"), "{}", err.0);
}

#[tokio::test]
async fn a_title() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let request = kapelle_core::agent::TextRequest { model: "gpt-6-luna".into(), instructions: "Write a title.".into(), input: "The hedge is too tall.".into() };
    let title = fake_codex_adapter("title", &log).generate_text(request).await.unwrap();
    assert_eq!(title, "Prune the hedge");
    let start = &sent(&log, "thread/start")[0]["params"];
    assert_eq!((start["ephemeral"].as_bool(), start["baseInstructions"].as_str()), (Some(true), Some("Write a title.")));
    let turn = &sent(&log, "turn/start")[0]["params"];
    assert_eq!((turn["effort"].as_str(), turn["input"][0]["text"].as_str()), (Some("low"), Some("The hedge is too tall.")));
}

#[tokio::test]
async fn codex_limits_reach_the_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("rate_limits", &log);
    let mut limits = adapter.limits().expect("Codex tells its limits");
    assert!(limits.borrow().is_empty());
    let (tx, mut rx) = unbounded_channel();
    let session = adapter.start(spec(dir.path()), tx).unwrap();
    session.send(user("talk"));
    collect(&mut rx, finished).await;
    tokio::time::timeout(Duration::from_secs(5), limits.wait_for(|limits| !limits.is_empty())).await.expect("in time").unwrap();
    let labels: Vec<(String, f64)> = limits.borrow().iter().map(|limit| (limit.label.clone(), limit.percent)).collect();
    assert_eq!(labels, [("Codex · 5-hour".to_string(), 42.0), ("Codex · weekly".to_string(), 7.0)]);
    session.send(SessionCommand::Close);
    collect(&mut rx, exited).await;
}
