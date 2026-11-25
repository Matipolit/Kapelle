//! What the tests that run the fake `claude` share.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::agent::{AgentEvent, Graces};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

pub fn fake_program() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py")
}

pub fn scenario(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios").join(format!("{name}.json"))
}

/// Short, so that tests of stopping and closing don't wait seconds.
pub const GRACE: Duration = Duration::from_millis(200);

/// An adapter on the fake, following `name`, logging to `log`.
pub fn fake_adapter(name: &str, log: &Path) -> ClaudeAdapter {
    ClaudeAdapter::new(fake_program())
        .env("FAKE_CLAUDE_SCENARIO", scenario(name).to_str().unwrap())
        .env("FAKE_CLAUDE_LOG", log.to_str().unwrap())
        .graces(Graces { stop: GRACE, close: GRACE })
}

/// What the fake wrote down: see `fake_claude.py`.
pub fn read_log(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// The command lines the fake was started with, in order.
pub fn argvs(log: &Path) -> Vec<Vec<String>> {
    read_log(log)
        .iter()
        .filter_map(|entry| entry["argv"].as_array())
        .map(|argv| argv.iter().map(|arg| arg.as_str().unwrap().to_string()).collect())
        .collect()
}

/// Whether `argv` has `flag` followed by `value`.
pub fn has_pair(argv: &[String], flag: &str, value: &str) -> bool {
    argv.windows(2).any(|pair| pair[0] == flag && pair[1] == value)
}

/// The JSON lines the fake read on stdin.
pub fn stdin_lines(log: &Path) -> Vec<Value> {
    read_log(log).into_iter().filter_map(|mut entry| entry.get_mut("stdin").map(Value::take)).collect()
}

/// The texts of the user messages the fake was sent.
pub fn user_texts(log: &Path) -> Vec<String> {
    stdin_lines(log)
        .iter()
        .filter(|line| line["type"] == "user")
        .map(|line| line["message"]["content"][0]["text"].as_str().unwrap().to_string())
        .collect()
}

/// Events up to and including the first that `until` accepts.
pub async fn collect(events: &mut UnboundedReceiver<AgentEvent>, until: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv()).await {
            Ok(Some(event)) => {
                let done = until(&event);
                seen.push(event);
                if done {
                    return seen;
                }
            }
            Ok(None) => panic!("the events ended; seen: {seen:#?}"),
            Err(_) => panic!("nothing for 10 s; seen: {seen:#?}"),
        }
    }
}
