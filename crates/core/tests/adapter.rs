//! The Claude adapter against the fake `claude`.

use crate::common;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::agent::{Adapter, AgentEvent, SessionCommand, SessionSpec, TextRequest, TurnOutcome};
use kapelle_core::model::{ItemBody, PermissionMode};
use serde_json::json;
use tokio::sync::mpsc::unbounded_channel;

fn spec(cwd: &Path) -> SessionSpec {
    SessionSpec { options: BTreeMap::from([("effort".to_string(), "low".to_string())]), ..SessionSpec::new(cwd, "haiku") }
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

#[tokio::test]
async fn two_turns_on_one_process() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let spec = spec(dir.path());
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("turn", &log).start(spec.clone(), tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    let mut events = collect(&mut rx, finished).await;
    session.send(SessionCommand::User { text: "b".into(), images: Vec::new() });
    events.extend(collect(&mut rx, finished).await);
    session.send(SessionCommand::Close);
    events.extend(collect(&mut rx, exited).await);

    assert_eq!(final_texts(&events), ["one", "two"]);
    assert_eq!(events.iter().filter(|e| matches!(e, AgentEvent::SessionStarted { .. })).count(), 1);
    assert!(exited(events.last().unwrap()));
    // Nothing after the exit.
    assert!(rx.recv().await.is_none());

    let argvs = argvs(&log);
    assert_eq!(argvs.len(), 1, "{argvs:?}");
    let argv = &argvs[0];
    assert_eq!(argv[0], "-p");
    for (flag, value) in [
        ("--input-format", "stream-json"),
        ("--output-format", "stream-json"),
        ("--permission-prompt-tool", "stdio"),
        ("--model", "haiku"),
        ("--effort", "low"),
        ("--permission-mode", "bypassPermissions"),
        ("--session-id", &spec.new_session.to_string()),
    ] {
        assert!(has_pair(argv, flag, value), "{flag} {value} in {argv:?}");
    }
    assert!(argv.contains(&"--verbose".to_string()) && argv.contains(&"--include-partial-messages".to_string()));
    assert!(!argv.contains(&"--resume".to_string()));
    let started = &read_log(&log)[0];
    assert_eq!(Path::new(started["cwd"].as_str().unwrap()).canonicalize().unwrap(), dir.path().canonicalize().unwrap());
    let stdin = stdin_lines(&log);
    assert_eq!(stdin[0]["request"]["subtype"], "initialize");
    assert_eq!(user_texts(&log), ["a", "b"]);
}

#[tokio::test]
async fn resume_passes_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let spec = SessionSpec { resume: Some("abc".into()), options: BTreeMap::new(), ..spec(dir.path()) };
    let session = fake_adapter("turn", &log).start(spec, tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    collect(&mut rx, finished).await;
    drop(session);
    // A dropped handle closes the session too.
    collect(&mut rx, exited).await;
    let argv = &argvs(&log)[0];
    assert!(has_pair(argv, "--resume", "abc"), "{argv:?}");
    assert!(!argv.contains(&"--session-id".to_string()) && !argv.contains(&"--effort".to_string()), "{argv:?}");
}

#[tokio::test]
async fn permission_modes_map_to_flags() {
    for (mode, flag) in [(PermissionMode::AcceptEdits, "acceptEdits"), (PermissionMode::Ask, "manual")] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let (tx, mut rx) = unbounded_channel();
        let session =
            fake_adapter("turn", &log).start(SessionSpec { permission_mode: mode, ..spec(dir.path()) }, tx).unwrap();
        session.send(SessionCommand::Close);
        collect(&mut rx, exited).await;
        assert!(has_pair(&argvs(&log)[0], "--permission-mode", flag));
    }
}

/// The modes a process was told to go to, and how many lines came before the first.
fn modes_told(log: &Path) -> Vec<(usize, String)> {
    let lines = stdin_lines(log);
    lines.iter().enumerate().filter(|(_, line)| line["request"]["subtype"] == "set_permission_mode").map(|(at, line)| (at, line["request"]["mode"].as_str().unwrap().to_string())).collect()
}

#[tokio::test]
async fn review_is_a_mode_sent_to_the_process() {
    use PermissionMode::*;
    for (mode, flag, told) in [(FullAccess, "bypassPermissions", vec!["default", "bypassPermissions"]), (AcceptEdits, "acceptEdits", vec!["default", "acceptEdits"]), (Ask, "manual", vec![])] {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let (tx, mut rx) = unbounded_channel();
        let session = fake_adapter("turn", &log).start(SessionSpec { permission_mode: mode, review: true, ..spec(dir.path()) }, tx).unwrap();
        session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
        collect(&mut rx, finished).await;
        session.send(SessionCommand::Review(false));
        session.send(SessionCommand::Close);
        collect(&mut rx, exited).await;
        assert!(has_pair(&argvs(&log)[0], "--permission-mode", flag), "started as ever");
        let modes = modes_told(&log);
        assert_eq!(modes.iter().map(|(_, mode)| mode.as_str()).collect::<Vec<_>>(), told);
        // Right after `initialize`, before anything the agent could act on.
        assert!(modes.first().is_none_or(|(at, _)| *at == 1), "{modes:?}");
        // And, in each, a rule to ask before edits, or the user's own rules might let them by.
        let lines = stdin_lines(&log);
        let rules: Vec<_> = lines.iter().enumerate().filter(|(_, line)| line["request"]["subtype"] == "apply_flag_settings").map(|(at, line)| (at, line["request"]["settings"]["permissions"]["ask"].clone())).collect();
        assert_eq!(rules.iter().map(|(_, rules)| rules.clone()).collect::<Vec<_>>(), [json!(["Edit", "Write", "NotebookEdit"]), json!([])]);
        let user = lines.iter().position(|line| line["type"] == "user").unwrap();
        assert!(rules[0].0 < user);
        assert!(session_argvs(&log).len() == 1);
    }
}

#[tokio::test]
async fn without_review_nothing_differs() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("turn", &log).start(spec(dir.path()), tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    collect(&mut rx, finished).await;
    drop(session);
    collect(&mut rx, exited).await;
    assert!(modes_told(&log).is_empty());
    assert!(!stdin_lines(&log).iter().any(|line| line["request"]["subtype"] == "apply_flag_settings"));
}

#[tokio::test]
async fn a_refused_mode_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("review_refused", &log).start(SessionSpec { review: true, ..spec(dir.path()) }, tx).unwrap();
    let events = collect(&mut rx, |event| matches!(event, AgentEvent::ReviewRefused { .. })).await;
    assert_eq!(events.last(), Some(&AgentEvent::ReviewRefused { message: "no such mode".into() }));
    drop(session);
}

#[tokio::test]
async fn a_stop_that_is_ignored_ends_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("stop_ignored", &log).start(spec(dir.path()), tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    collect(&mut rx, |e| matches!(e, AgentEvent::ItemStarted { body: ItemBody::ToolCall { .. }, .. })).await;
    let asked = Instant::now();
    session.send(SessionCommand::Stop);
    let rest = collect(&mut rx, exited).await;
    // The stop grace, then the close grace, then SIGTERM.
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    assert!(asked.elapsed() >= GRACE * 2, "{:?}", asked.elapsed());
    assert!(!rest.iter().any(finished));
    assert!(stdin_lines(&log).iter().any(|line| line["request"]["subtype"] == "interrupt"));
}

#[tokio::test]
async fn a_process_that_dies_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("dies", &dir.path().join("log")).start(spec(dir.path()), tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    let events = collect(&mut rx, exited).await;
    assert!(!events.iter().any(finished));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::TextDelta { .. })));
    assert!(matches!(events.last(), Some(AgentEvent::Exited { detail }) if detail.contains("boom")), "{events:?}");
    // Sending to a session that is gone does nothing.
    session.send(SessionCommand::User { text: "b".into(), images: Vec::new() });
}

#[tokio::test]
async fn a_missing_session_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = unbounded_channel();
    let spec = SessionSpec { resume: Some("gone".into()), ..spec(dir.path()) };
    let session = fake_adapter("resume_missing", &dir.path().join("log")).start(spec, tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    let events = collect(&mut rx, exited).await;
    assert!(matches!(events.as_slice(), [AgentEvent::SessionMissing, AgentEvent::Exited { .. }]), "{events:?}");
}

#[tokio::test]
async fn a_program_that_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, _rx) = unbounded_channel();
    let err = ClaudeAdapter::new("/nonexistent/claude".into()).start(spec(dir.path()), tx).err().expect("no such program");
    assert!(err.to_string().contains("/nonexistent/claude"), "{err}");
}

#[tokio::test]
async fn a_line_of_any_length() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = unbounded_channel();
    let session = fake_adapter("big_line", &dir.path().join("log")).start(spec(dir.path()), tx).unwrap();
    session.send(SessionCommand::User { text: "a".into(), images: Vec::new() });
    let events = collect(&mut rx, finished).await;
    let output = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::ItemUpdated { body: ItemBody::ToolCall { output, .. }, .. } => Some(output),
            _ => None,
        })
        .expect("the tool's result");
    assert!(output.ends_with("… (truncated)") && output.len() < 300 * 1024, "{}", output.len());
    assert!(matches!(events.last(), Some(AgentEvent::TurnFinished { outcome: TurnOutcome::Completed })));
    drop(session);
}

#[tokio::test]
async fn describe_lists_models_without_a_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let (account, models) = fake_adapter("oneoff", &log).describe().await.unwrap();
    assert_eq!(account, "user@example.com");
    assert_eq!(models.len(), 5);
    let argv = &argvs(&log)[0];
    assert!(has_pair(argv, "--output-format", "stream-json") && has_pair(argv, "--permission-mode", "manual"));
    assert!(!argv.contains(&"--resume".to_string()) && !argv.contains(&"--session-id".to_string()));
    assert!(user_texts(&log).is_empty());
    let cwd = read_log(&log)[0]["cwd"].as_str().unwrap().to_string();
    assert_ne!(Path::new(&cwd).canonicalize().unwrap(), std::env::temp_dir().canonicalize().unwrap());
    assert!(ClaudeAdapter::new("/nonexistent/claude".into()).describe().await.is_err());
}

#[tokio::test]
async fn one_off_text() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let request = TextRequest { model: "haiku".into(), instructions: "I".into(), input: "the text\nof it".into() };
    let text = fake_adapter("oneoff", &log).generate_text(request).await.unwrap();
    assert_eq!(text, "Member list jumps");
    let argv = &argvs(&log)[0];
    for (flag, value) in [
        ("--model", "haiku"),
        ("--output-format", "json"),
        ("--tools", ""),
        ("--system-prompt", "I"),
        ("--setting-sources", ""),
    ] {
        assert!(has_pair(argv, flag, value), "{flag} {value:?} in {argv:?}");
    }
    assert!(argv.contains(&"--no-session-persistence".to_string()) && argv.contains(&"--strict-mcp-config".to_string()));
    let entries = read_log(&log);
    let cwd = Path::new(entries[0]["cwd"].as_str().unwrap());
    assert!(!cwd.starts_with(env!("CARGO_MANIFEST_DIR")), "{cwd:?}");
    // Not the shared temporary folder either, where anyone can leave settings for Claude Code to pick up.
    assert_ne!(cwd.canonicalize().unwrap(), std::env::temp_dir().canonicalize().unwrap());
    let sent: Vec<&str> = entries.iter().filter_map(|e| e["stdin_text"].as_str()).collect();
    assert_eq!(sent, ["the text", "of it"]);
}

#[tokio::test]
async fn a_one_off_run_that_fails() {
    let dir = tempfile::tempdir().unwrap();
    // The dying scenario has no "oneoff" part: its default waits for an initialize that never comes, then stdin closes.
    let request = TextRequest { model: "haiku".into(), instructions: "I".into(), input: "x".into() };
    let err = fake_adapter("dies", &dir.path().join("log")).generate_text(request).await.err().expect("no JSON came");
    assert!(!err.to_string().is_empty());
}
