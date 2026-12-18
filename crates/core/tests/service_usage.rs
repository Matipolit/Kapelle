//! The usage meter's agent limits: Antigravity's are fetched only while someone can see them.

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use kapelle_core::local;
use kapelle_core::protocol::{Command, Event};
use kapelle_core::service;
use serde_json::json;

/// A stand-in for `agy`: `agy usage --json` notes that it ran in `log` and says a quarter of the
/// Gemini 5-hour limit is used; `agy acp` knows one model.
const FAKE_AGY: &str = r#"import json, sys
log = sys.argv[1]
if sys.argv[2:4] == ["usage", "--json"]:
    open(log, "a").write("usage\n")
    print(json.dumps({"groups": [{"name": "Gemini", "buckets": [{"window": "5h", "remaining_fraction": 0.75}]}]}))
    sys.exit(0)
for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message or "method" not in message:
        continue
    result = {}
    if message["method"] == "session/new":
        result = { "sessionId": "s-1", "models": { "availableModels": [{ "modelId": "gemini-4-neon", "name": "Gemini 4 Neon" }] } }
    print(json.dumps({ "jsonrpc": "2.0", "id": message["id"], "result": result }), flush=True)
"#;

/// The fake `agy` in `dir`, and where it notes each `agy usage`.
fn fake_agy(dir: &Path) -> (PathBuf, PathBuf) {
    let (program, log) = (dir.join("agy"), dir.join("usage.log"));
    std::fs::write(dir.join("agy.py"), FAKE_AGY).unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec python3 '{}' '{}' \"$@\"\n", dir.join("agy.py").display(), log.display())).unwrap();
    std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    (program, log)
}

fn usage_runs(log: &Path) -> usize {
    std::fs::read_to_string(log).unwrap_or_default().lines().count()
}

/// A service with Antigravity on the fake, `config` in its settings, once Antigravity is known
/// to be there.
fn with_agy(config: serde_json::Value) -> (Harness, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (program, log) = fake_agy(dir.path());
    let h = Harness::with_config_and_antigravity("turn", config, service::ssh_dialer(), program);
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "antigravity" && p.available && !p.models.is_empty())));
    (h, log, dir)
}

/// A window onto the service, as a window's side hands it its events.
fn open_window(h: &Harness) -> service::Handle {
    local::client::spawn(h.paths().window_socket(), std::sync::Arc::new(|_| {})).unwrap()
}

#[test]
fn antigravity_limits_wait_for_a_window_onto_the_service() {
    let (h, log, _dir) = with_agy(json!({}));
    h.settle(Duration::from_millis(500));
    assert_eq!(usage_runs(&log), 0, "fetched with no one to see them");
    let _window = open_window(&h);
    let Event::Usage { usage } = h.wait(|e| matches!(e, Event::Usage { usage } if !usage.antigravity.is_empty())) else { unreachable!() };
    assert_eq!(usage.antigravity[0].label, "Antigravity · Gemini 5-hour");
    assert_eq!(usage_runs(&log), 1);
}

#[test]
fn antigravity_limits_wait_for_their_meter() {
    let (h, log, _dir) = with_agy(json!({ "showAntigravityUsage": false }));
    let _window = open_window(&h);
    h.settle(Duration::from_millis(500));
    assert_eq!(usage_runs(&log), 0, "fetched for a hidden meter");
    h.send(Command::SetUsageShown { provider: "antigravity".into(), shown: true });
    h.wait(|e| matches!(e, Event::Usage { usage } if !usage.antigravity.is_empty()));
    assert_eq!(usage_runs(&log), 1);
}
