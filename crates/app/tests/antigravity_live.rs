//! The real Antigravity, once, with the `kapelle` server, through the whole service: `agy` starts
//! the bridge (this build's `kapelle --mcp-bridge`; the core crate's tests have no Kapelle to name),
//! calls a task tool, and reads its answer. One short turn, so it only runs when asked:
//!
//!   KAPELLE_LIVE=1 cargo test -p kapelle --test integration antigravity_live:: -- --ignored --nocapture
//!
//! `RUST_LOG=kapelle_core::agent::antigravity=debug` shows each tool call's name, kind and status and
//! each permission it asks for. What a run on agy 1.5.23 showed: given `mcpServers` on
//! `session/new`, agy starts the server at once and sends `server/discover` (answered with
//! method-not-found), `initialize` (protocolVersion `2025-11-25`), `notifications/initialized` and
//! `tools/list`. It names Kapelle's tools `mcp_kapelle_<tool>`: the call came as `mcp_kapelle_agents`,
//! kind `other`, title `Run mcp_kapelle_agents`, with a `toolSummary` agy adds to the tool's input
//! (`rawInput: {"toolSummary": "List available Kapelle agents"}`). It asks permission for the call
//! (a `tool_call` with `status: pending`), which Kapelle allows at once.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use kapelle_core::agent::Adapter;
use kapelle_core::agent::antigravity::AntigravityAdapter;
use kapelle_core::config::Paths;
use kapelle_core::model::{ApprovalState, Id, Item, ItemBody, ModelChoice, PermissionMode, ThreadState, ToolKind};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::clock::SystemClock;
use kapelle_core::service::{self, Handle, ServiceConfig, Timings};
use serde_json::json;

/// How long the real thing may take for one step.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long the turn may take.
const TURN: Duration = Duration::from_secs(180);

struct Live {
    _dir: tempfile::TempDir,
    handle: Option<Handle>,
    events: Receiver<Event>,
    seen: RefCell<Vec<Event>>,
}

impl Live {
    fn send(&self, command: Command) {
        self.handle.as_ref().unwrap().send(command);
    }

    /// The next event `wanted` accepts, or `None` after `time`.
    fn wait_for(&self, time: Duration, wanted: impl Fn(&Event) -> bool) -> Option<Event> {
        let deadline = Instant::now() + time;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) => {
                    self.seen.borrow_mut().push(event.clone());
                    if wanted(&event) {
                        return Some(event);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => panic!("the service ended; seen: {:#?}", self.seen.borrow()),
            }
        }
    }

    fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        self.wait_for(PATIENCE, wanted).unwrap_or_else(|| panic!("waited {PATIENCE:?} in vain; seen: {:#?}", self.seen.borrow()))
    }
}

#[test]
#[ignore = "runs the real agy; set KAPELLE_LIVE=1"]
fn agy_calls_agents() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let _ = env_logger::builder().is_test(true).parse_default_env().try_init();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(dir.path().join("config.json"), json!({ "titleModel": null }).to_string()).unwrap();
    let config = ServiceConfig {
        paths: Paths { data_dir: dir.path().join("data"), config_file: dir.path().join("config.json"), runtime_dir: dir.path().join("run") },
        adapters: vec![Arc::new(AntigravityAdapter::new("agy".into())) as Arc<dyn Adapter>],
        clock: Arc::new(SystemClock),
        timings: Timings::default(),
        t3_home: dir.path().join("t3"),
        dialer: service::ssh_dialer(),
        bridge_program: env!("CARGO_BIN_EXE_kapelle").into(),
        usage: None,
        secrets: None,
        waypipe: "waypipe".into(),
    };
    let (sender, events) = channel();
    let handle = service::spawn(config, Arc::new(move |event| {
        let _ = sender.send(event);
    }))
    .expect("the service starts");
    let live = Live { _dir: dir, handle: Some(handle), events, seen: RefCell::default() };

    live.send(Command::AddProject { path: project, profile: None, machine: None });
    let Event::Sidebar { projects, .. } = live.wait(|e| matches!(e, Event::Sidebar { projects, .. } if !projects.is_empty())) else { unreachable!() };
    let project = projects[0].id;
    let Event::Providers { providers } = live.wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())))
    else {
        unreachable!()
    };
    let agy = providers.iter().find(|p| p.id == "antigravity").expect("Antigravity is listed");
    assert!(agy.available, "{}", agy.problem);
    // A Flash if there is one, at its lowest effort: the turn is short either way.
    let model = agy.models.iter().find(|m| m.id.contains("flash")).unwrap_or(&agy.models[0]);
    let mut options = BTreeMap::new();
    if let Some(effort) = model.options.iter().find(|o| o.id == "effort") {
        options.insert("effort".to_string(), effort.values[0].clone());
    }
    eprintln!("model: {} {options:?}", model.id);

    let t = Id::new();
    live.send(Command::OpenThread { thread: t });
    live.send(Command::Send {
        thread: t,
        project,
        text: "Call the kapelle agents tool and say what it lists.".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "antigravity".into(), model: model.id.clone(), options },
        // A task tool isn't asked about even here.
        permission_mode: PermissionMode::Ask,
        profile: None,
    });
    live.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|v| v.thread.id == t && v.state == ThreadState::Working)));
    // Until the turn ends, or the user is asked something: no one here answers.
    let mut items: BTreeMap<Id, Item> = BTreeMap::new();
    let deadline = Instant::now() + TURN;
    let ended = loop {
        let Some(event) = live.wait_for(deadline.saturating_duration_since(Instant::now()), |_| true) else { break "the turn didn't end within three minutes" };
        match event {
            Event::ItemAdded { item } | Event::ItemChanged { item } if item.thread == t => {
                let asked = matches!(item.body, ItemBody::Approval { state: ApprovalState::Pending, .. });
                items.insert(item.id, item);
                if asked {
                    break "agy asked the user";
                }
            }
            Event::Sidebar { threads, .. } if threads.iter().any(|v| v.thread.id == t && v.state != ThreadState::Working) => {
                break "the turn ended";
            }
            _ => {}
        }
    };
    live.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items: opened, .. } = live.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in opened {
        items.insert(item.id, item);
    }
    let mut items: Vec<Item> = items.into_values().collect();
    items.sort_by_key(|item| item.created_at);

    // What agy reported, for this test's comment: every tool call's kind and title, and every
    // permission it asked the user for.
    eprintln!("{ended}");
    let mut report = Vec::new();
    for item in &items {
        match &item.body {
            ItemBody::ToolCall { tool, title, status, output, .. } => report.push(format!("tool call: {tool:?} {title:?} {status:?} -> {output:?}")),
            ItemBody::Approval { tool, summary, state, .. } => report.push(format!("asked: {tool:?} {summary:?} {state:?}")),
            _ => {}
        }
    }
    let report = report.join("\n");
    eprintln!("{report}");

    assert_eq!(ended, "the turn ended", "{report}");
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Approval { .. })), "{report}");
    let called = items.iter().any(|item| matches!(&item.body, ItemBody::ToolCall { tool: ToolKind::Other, title, .. } if title == "agents"));
    assert!(called, "no call recognised as agents:\n{report}");
    let answer = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
        _ => None,
    });
    assert!(answer.as_deref().is_some_and(|text| ["Claude", "Codex", "Antigravity"].iter().any(|agent| text.contains(agent))), "{answer:?}\n{report}");
}
