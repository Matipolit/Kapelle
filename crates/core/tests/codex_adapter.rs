//! The Codex adapter's sessions against the fake `codex`.

use crate::common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use kapelle_core::agent::{Adapter, AgentEvent, Answer, MachineSession, SessionCommand, SessionSpec, TurnOutcome};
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
        read_dirs: Vec::new(),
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
    // The fake logs what it reads on its own time.
    eventually_sent(&log, "turn/steer").await;
    let lines = codex_lines(&log);
    let answer = lines.iter().position(|line| line["id"] == 0 && line.get("method").is_none()).expect("the request was answered");
    assert_eq!(lines[answer]["result"], json!({ "decision": "decline" }));
    let steer = lines.iter().position(|line| line["method"] == "turn/steer").expect("the message was steered in");
    assert!(steer > answer);
    assert_eq!(lines[steer]["params"]["input"][0]["text"], "use the other file");
    assert_eq!(lines[steer]["params"]["expectedTurnId"], "turn-1");
    assert_eq!(sent(&log, "thread/start")[0]["params"]["approvalPolicy"], "untrusted");
}

/// Where each item started: its key and the key of the call it is under.
fn placed(events: &[AgentEvent]) -> Vec<(&str, Option<&str>)> {
    events.iter().filter_map(|event| if let AgentEvent::ItemStarted { key, parent, .. } = event { Some((key.as_str(), parent.as_deref())) } else { None }).collect()
}

#[tokio::test]
async fn a_subagents_work_is_under_its_call_and_its_approval_reaches_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("subagent", &log).start(SessionSpec { permission_mode: PermissionMode::Ask, ..spec(dir.path()) }, tx).unwrap();
    session.send(user("have a subagent read the notes"));
    let mut events = collect(&mut rx, |event| matches!(event, AgentEvent::ApprovalAsked { .. })).await;
    let Some(AgentEvent::ApprovalAsked { parent, body: ItemBody::Approval { request, tool, summary, .. }, .. }) = events.last() else { unreachable!() };
    assert_eq!((request.as_str(), tool.as_str(), summary.as_str(), parent.as_deref()), ("1001", "Bash", "touch made-here", Some("call-1")));
    session.send(SessionCommand::Answer { request: request.clone(), answer: Answer::Deny { message: "not here".into() } });
    events.extend(collect(&mut rx, finished).await);
    assert_eq!(placed(&events), [("call-1", None), ("child-1/cmd-1", Some("call-1")), ("child-1/msg-1", Some("call-1")), ("msg-2", None)]);
    assert_eq!(final_texts(&events), ["It says first line.", "The subagent read it."]);
    // Only the session's own turn ends it.
    assert_eq!(events.iter().filter(|event| finished(event)).count(), 1);
    let tasks: Vec<usize> = events.iter().filter_map(|event| if let AgentEvent::Tasks { tasks } = event { Some(tasks.len()) } else { None }).collect();
    assert_eq!(tasks.first(), Some(&1));
    assert_eq!(tasks.last(), Some(&0));

    // The answer went to the subagent's request, and the message to the subagent's turn.
    let lines = codex_lines(&log);
    let answer = lines.iter().find(|line| line["id"] == 1001 && line.get("method").is_none()).expect("the request was answered");
    assert_eq!(answer["result"], json!({ "decision": "decline" }));
    // The fake logs it on its own time.
    let steer = &eventually_sent(&log, "turn/steer").await[0]["params"];
    assert_eq!((steer["threadId"].as_str(), steer["expectedTurnId"].as_str()), (Some("child-1"), Some("turn-c")));
    assert_eq!(steer["input"][0]["text"], "not here");
}

#[tokio::test]
async fn closing_cancels_what_a_subagent_still_asks() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("subagent", &log).start(SessionSpec { permission_mode: PermissionMode::Ask, ..spec(dir.path()) }, tx).unwrap();
    session.send(user("have a subagent read the notes"));
    collect(&mut rx, |event| matches!(event, AgentEvent::ApprovalAsked { .. })).await;
    session.send(SessionCommand::Close);
    collect(&mut rx, exited).await;
    eventually_sent(&log, "thread/unsubscribe").await;
    let lines = codex_lines(&log);
    let answer = lines.iter().find(|line| line["id"] == 1001 && line.get("method").is_none()).expect("the request was answered");
    assert_eq!(answer["result"], json!({ "decision": "cancel" }));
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

/// A session in a project on another machine.
fn pc_spec(cwd: &Path) -> SessionSpec {
    let remote = MachineSession { tools: String::new(), prompt: "You are working on the machine `PC`.".into(), hook: String::new() };
    SessionSpec { remote: Some(remote), ..spec(cwd) }
}

/// The fake processes' ids, in the order they started.
fn pids(log: &Path) -> Vec<u64> {
    read_log(log).iter().filter(|entry| entry.get("argv").is_some()).map(|entry| entry["pid"].as_u64().unwrap()).collect()
}

/// The requests of `method` that the process `pid` was sent.
fn sent_to(log: &Path, pid: u64, method: &str) -> Vec<Value> {
    read_log(log).into_iter().filter(|entry| entry["pid"] == pid && entry["in"]["method"] == method && entry["in"].get("id").is_some()).map(|entry| entry["in"].clone()).collect()
}

/// Whether the process `pid` saw its stdin closed.
fn ended(log: &Path, pid: u64) -> bool {
    read_log(log).iter().any(|entry| entry["pid"] == pid && entry.get("eof").is_some())
}

#[tokio::test]
async fn a_project_on_another_machine_has_a_process_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let adapter = fake_codex_adapter("service", &log);
    let (local_tx, mut local) = unbounded_channel();
    let (pc_tx, mut pc) = unbounded_channel();
    let (more_tx, mut more) = unbounded_channel();
    let here = adapter.start(spec(dir.path()), local_tx).unwrap();
    collect(&mut local, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    let there = adapter.start(pc_spec(dir.path()), pc_tx).unwrap();
    collect(&mut pc, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    let also_there = adapter.start(pc_spec(dir.path()), more_tx).unwrap();
    collect(&mut more, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;

    // Two processes: the second, for both PC threads, with a catalog that leaves `apply_patch` out.
    let [first, second] = pids(&log)[..] else { panic!("{:?}", argvs(&log)) };
    let catalog = log.with_file_name("codex-models.json");
    let option = format!("model_catalog_json={}", json!(catalog));
    assert_eq!(argvs(&log), [vec!["app-server".to_string()], vec!["app-server".to_string(), "-c".into(), option]]);
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&catalog).unwrap()).unwrap();
    let models: Vec<(&str, &Value)> = written["models"].as_array().unwrap().iter().map(|model| (model["slug"].as_str().unwrap(), &model["apply_patch_tool_type"])).collect();
    assert_eq!(models, [("gpt-6-luna", &Value::Null), ("gpt-5.5", &Value::Null)]);
    assert_eq!(written["models"][0]["tool_mode"], "code_mode_only");
    assert_eq!(sent_to(&log, first, "thread/start").len(), 1);
    assert_eq!(sent_to(&log, second, "thread/start").len(), 2);
    let local_start = &sent_to(&log, first, "thread/start")[0]["params"];
    assert!(local_start["config"].get("features").is_none(), "{local_start}");
    for start in sent_to(&log, second, "thread/start") {
        assert_eq!(start["params"]["config"]["features"], json!({ "shell_tool": false, "view_image": false }));
        assert!(start["params"]["developerInstructions"].as_str().unwrap().ends_with("You are working on the machine `PC`."));
    }

    // The models and the account are the local process's to say.
    adapter.describe().await.unwrap();
    assert_eq!((sent_to(&log, first, "model/list").len(), sent_to(&log, second, "model/list").len()), (1, 0));

    // The PC process ends once its last thread has gone; the local one, with a thread, stays.
    there.send(SessionCommand::Close);
    collect(&mut pc, exited).await;
    tokio::time::sleep(CODEX_IDLE * 2).await;
    assert!(!ended(&log, second), "it ended with a thread on it");
    also_there.send(SessionCommand::Close);
    collect(&mut more, exited).await;
    let deadline = Instant::now() + CODEX_IDLE * 2 + Duration::from_secs(2);
    while !ended(&log, second) {
        assert!(Instant::now() < deadline, "the PC process lived on");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!ended(&log, first));

    // A PC thread after that starts it again, with the catalog written anew.
    std::fs::remove_file(&catalog).unwrap();
    let (again_tx, mut again) = unbounded_channel();
    let _again = adapter.start(pc_spec(dir.path()), again_tx).unwrap();
    collect(&mut again, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    assert_eq!(codex_processes(&log), 3);
    assert!(catalog.exists());
    drop(here);
}

/// Codex's model catalog of the models `slugs`, as `codex debug models` prints it.
fn models(slugs: &[&str]) -> String {
    let models: Vec<Value> = slugs.iter().map(|slug| json!({ "slug": slug, "display_name": slug, "apply_patch_tool_type": "freeform" })).collect();
    json!({ "models": models }).to_string()
}

/// A PC session with `model`, its events, once it has started.
async fn pc_thread(adapter: &kapelle_core::agent::codex::CodexAdapter, cwd: &Path, model: &str) -> (kapelle_core::agent::SessionHandle, tokio::sync::mpsc::UnboundedReceiver<AgentEvent>) {
    let (tx, mut rx) = unbounded_channel();
    let session = adapter.start(SessionSpec { model: model.into(), ..pc_spec(cwd) }, tx).unwrap();
    collect(&mut rx, |event| matches!(event, AgentEvent::SessionStarted { .. })).await;
    (session, rx)
}

/// The slugs in the catalog the PC process was given.
fn catalog_slugs(log: &Path) -> Vec<String> {
    let written: Value = serde_json::from_str(&std::fs::read_to_string(log.with_file_name("codex-models.json")).unwrap()).unwrap();
    written["models"].as_array().unwrap().iter().map(|model| model["slug"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_pc_thread_with_a_model_new_to_codex_waits_for_the_pc_process_to_be_free() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let listed = dir.path().join("listed.json");
    std::fs::write(&listed, models(&["gpt-6-luna"])).unwrap();
    // A long idle: the PC process doesn't end on its own while the test runs.
    let adapter = fake_codex_adapter("service", &log).env("FAKE_CODEX_MODELS", listed.to_str().unwrap()).idle(Duration::from_secs(60));
    let (first, mut first_events) = pc_thread(&adapter, dir.path(), "gpt-6-luna").await;
    assert_eq!(catalog_slugs(&log), ["gpt-6-luna"]);

    // A model Codex lists now, but the running process's catalog doesn't: with a thread on that
    // process, the start is refused.
    std::fs::write(&listed, models(&["gpt-6-luna", "gpt-7-sol"])).unwrap();
    let (tx, mut rx) = unbounded_channel();
    let _refused = adapter.start(SessionSpec { model: "gpt-7-sol".into(), ..pc_spec(dir.path()) }, tx).unwrap();
    let events = collect(&mut rx, exited).await;
    let [AgentEvent::NotStarted { reason }, AgentEvent::Exited { detail }] = &events[..] else { panic!("{events:?}") };
    assert_eq!(detail, "");
    assert_eq!(
        reason,
        "Codex can't start a thread with `gpt-7-sol` in a project on another machine yet: Codex's process for those projects was started before it listed that model, \
and other Codex threads on another machine are on it. Kapelle will pick the model up once they have ended."
    );
    assert_eq!(codex_processes(&log), 1);
    assert_eq!(catalog_slugs(&log), ["gpt-6-luna"]);

    // A model Codex doesn't list at all: a new process wouldn't know it either, so the thread goes
    // on the running one.
    let (_unknown, _) = pc_thread(&adapter, dir.path(), "gpt-unlisted").await;
    assert_eq!(codex_processes(&log), 1);
    drop(_unknown);

    // Once the threads on it have gone, the new model starts a process anew, with the new catalog.
    first.send(SessionCommand::Close);
    collect(&mut first_events, exited).await;
    let [pid] = pids(&log)[..] else { panic!() };
    let deadline = Instant::now() + Duration::from_secs(5);
    while sent_to(&log, pid, "thread/unsubscribe").len() < 2 {
        assert!(Instant::now() < deadline, "the threads weren't let go");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (_second, _) = pc_thread(&adapter, dir.path(), "gpt-7-sol").await;
    let [_, new] = pids(&log)[..] else { panic!("{:?}", argvs(&log)) };
    assert_eq!(catalog_slugs(&log), ["gpt-6-luna", "gpt-7-sol"]);
    assert_eq!(sent_to(&log, new, "thread/start")[0]["params"]["model"], "gpt-7-sol");
}

#[tokio::test]
async fn a_catalog_kapelle_doesnt_know_starts_no_pc_thread() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_codex_adapter("catalog_changed", &log).start(pc_spec(dir.path()), tx).unwrap();
    session.send(user("hello"));
    let events = collect(&mut rx, exited).await;
    let [AgentEvent::NotStarted { reason }, AgentEvent::Exited { detail }] = &events[..] else { panic!("{events:?}") };
    assert_eq!(detail, "");
    assert_eq!(
        reason,
        "Codex can't work in a project on another machine here: its model catalog (`codex debug models`) isn't as Kapelle knows it, \
so Kapelle can't take its `apply_patch` tool away (it has no `models` list)."
    );
    assert_eq!(codex_processes(&log), 0);
    assert!(rx.recv().await.is_none());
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
