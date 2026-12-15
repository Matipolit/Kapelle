//! The real agents, once each, through the whole service. Claude Code: a first message,
//! a streamed reply, a generated title. Costs about a cent on Haiku, so it
//! only runs when asked:
//!
//!   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live:: -- --ignored

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::model::{Id, ItemBody, ModelChoice, PermissionMode, ThreadState, TitleSource};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::secrets::Secret;

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_real_turn_on_haiku() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let h = Harness::with_program("turn", "claude".into());
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    assert!(providers[0].available, "{}", providers[0].problem);
    assert!(providers[0].models.iter().any(|m| m.id == "haiku"));

    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Reply with exactly: ok".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    // The real thing takes its time.
    let patient = |wanted: &dyn Fn(&Event) -> bool| {
        for _ in 0..12 {
            h.settle(Duration::from_secs(5));
            if let Some(found) = h.history().into_iter().rev().find(|e| wanted(e)) {
                return found;
            }
        }
        panic!("nothing after a minute; seen: {:#?}", h.history());
    };
    let reply = patient(&|e| {
        matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { streaming: false, .. }))
    });
    let Event::ItemChanged { item } = reply else { unreachable!() };
    assert!(matches!(&item.body, ItemBody::AssistantMessage { text, .. } if text.trim().eq_ignore_ascii_case("ok")), "{item:?}");
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(view.thread.session.is_some() && !view.failed);
    // The title model (Haiku, by default) wrote a title.
    let titled = h.wait_thread(t, |v| v.thread.title_source == TitleSource::Generated);
    assert!(!titled.thread.title.is_empty() && titled.thread.title.chars().count() <= 60, "{:?}", titled.thread.title);
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Error { .. }))));
}

/// The real Codex, once, through the whole service: a turn that reads and changes a file, on a
/// model that calls its tools from code. Costs a few cents on the user's Codex account. With
/// `$KAPELLE_CODEX` set, that program runs in `codex`'s place (a wrapper that records the
/// traffic, say).
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live::a_real_codex_turn -- --ignored --nocapture
#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn a_real_codex_turn() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let program = std::env::var_os("KAPELLE_CODEX").map_or_else(|| "codex".into(), Into::into);
    let h = Harness::with_codex_program("turn", program);
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "codex" && !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    let codex = providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(codex.available, "{}", codex.problem);
    // The smallest of the models that run in code mode.
    let model = codex.models.iter().find(|m| m.id.contains("luna")).unwrap_or(&codex.models[0]).id.clone();
    eprintln!("on {model}");
    std::fs::write(h.project_dir().join("notes.txt"), "first line\nsecond line\n").unwrap();

    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Run `cat notes.txt`, then change its first line to `done`. Reply with one word.".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "codex".into(), model, options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // The real thing takes its time: up to three minutes.
    let mut done = None;
    for _ in 0..36 {
        h.settle(Duration::from_secs(5));
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    let view = done.expect("the turn ended within three minutes");
    assert!(!view.failed, "{:#?}", h.history());
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{:?}", item.body);
    }
    let tools: Vec<&ItemBody> = items.iter().map(|item| &item.body).filter(|body| matches!(body, ItemBody::ToolCall { .. })).collect();
    // The read, and the change (a patch or a command: the model picks): a row each at least.
    assert!(tools.len() >= 2, "{tools:#?}");
    assert!(tools.iter().all(|body| matches!(body, ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Done, .. })), "{tools:#?}");
    assert!(std::fs::read_to_string(h.project_dir().join("notes.txt")).unwrap().starts_with("done"));
    assert!(h.thread(t).context.is_some(), "no context came");
}

/// The real Claude Code, once, with the `kapelle` server: it starts the bridge (`/usr/bin/kapelle
/// --mcp-bridge`, as the harness names it; any Kapelle with the bridge carries the lines), calls
/// a task tool without the user being asked, and reads its answer. Costs about a cent on Haiku.
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live::claude_calls_agents -- --ignored --nocapture
#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn claude_calls_agents() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let h = Harness::with_program("turn", "claude".into());
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Call the kapelle agents tool and say what it lists.".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        // A task tool isn't asked about even here.
        permission_mode: PermissionMode::Ask,
        profile: None,
    });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // The real thing takes its time: up to two minutes.
    let mut done = None;
    for _ in 0..24 {
        h.settle(Duration::from_secs(5));
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    let view = done.expect("the turn ended within two minutes");
    assert!(!view.failed, "{:#?}", h.history());
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{:?}", item.body);
    }
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Approval { .. })), "{items:#?}");
    let called = items.iter().any(|item| {
        matches!(&item.body, ItemBody::ToolCall { title, status: kapelle_core::model::ToolStatus::Done, .. } if title == "agents")
    });
    assert!(called, "no call of agents");
    let answer = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
        _ => None,
    });
    assert!(answer.as_deref().is_some_and(|text| text.contains("Claude")), "{answer:?}");
}

/// The live tests' logger: everything logged at debug level and up in this process is kept, to
/// look for a value in, and what Kapelle's Codex adapter logs (the raw messages of Codex's
/// subagents' threads) is printed too. One for them all, as a process has a single logger and
/// the live tests may run in one.
struct LiveLog;

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

impl log::Log for LiveLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        if record.target().starts_with("kapelle_core::agent::codex") {
            eprintln!("[{}] {}", record.level(), record.args());
        }
        LOGGED.lock().unwrap().push(format!("[{}] {}: {}", record.level(), record.target(), record.args()));
    }

    fn flush(&self) {}
}

/// Makes `LiveLog` the process's logger, at debug level, unless a live test that ran before did.
fn watch_log() {
    static LIVE_LOG: LiveLog = LiveLog;
    let _ = log::set_logger(&LIVE_LOG);
    log::set_max_level(log::LevelFilter::Debug);
}

/// The real Claude Code on Haiku asks for a secret, is given one, and reads the file it is
/// told of with `wc -c`. The value must be in that file and nowhere else: not in the database,
/// not in what was logged at debug level, and the file goes when the thread settles. Costs a
/// cent. (The window's part, the card, was seen in a real run of the app; here the give is the
/// command the card sends.)
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live::claude_is_given_a_secret -- --ignored --nocapture
#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn claude_is_given_a_secret() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    const VALUE: &str = "kapelle-live-check-value";
    let mut h = Harness::with_program("turn", "claude".into());
    watch_log();
    // The logger works: this is the one line it must have.
    const PROBE: &str = "watching the log for the secret's value";
    log::debug!("{PROBE}");
    assert!(LOGGED.lock().unwrap().iter().any(|line| line.contains(PROBE)), "the log isn't watched: another logger took it first");
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Call the kapelle request_secret tool with label \"test secret\" and reason \"live check of Kapelle\". When it answers, run `wc -c` on the file path it gives (never print the file), then reply with the path and the number wc printed.".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    let Event::Secrets { asks, .. } = h.wait(|e| matches!(e, Event::Secrets { thread, asks } if *thread == t && !asks.is_empty())) else { unreachable!() };
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].label, "test secret");
    assert_eq!(asks[0].reason, "live check of Kapelle");
    h.send(Command::GiveSecret { thread: t, ask: asks[0].id, value: Secret(VALUE.into()) });
    let mut done = None;
    for _ in 0..24 {
        h.settle(Duration::from_secs(5));
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    assert!(done.is_some_and(|view| !view.failed), "{:#?}", h.history());
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{:?}", item.body);
    }
    // What the agent saw of the call, and of `wc -c`.
    let secrets = h.secrets_dir();
    let outputs: Vec<&str> = items.iter().filter_map(|item| match &item.body {
        ItemBody::ToolCall { output, .. } => Some(output.as_str()),
        _ => None,
    }).collect();
    let told = outputs.iter().find(|output| output.contains(secrets.to_str().unwrap())).expect("the call's answer names a path in the secrets folder");
    eprintln!("the call's answer: {told}");
    let wc = format!("{} ", VALUE.len());
    assert!(outputs.iter().any(|output| output.trim_start().starts_with(&wc) || output.contains(&format!("{} {}", VALUE.len(), secrets.display()))), "wc -c said nothing of {} bytes: {outputs:?}", VALUE.len());
    // The file held the value while the agent read it; nothing else does.
    let wrote = std::fs::read_dir(&secrets).unwrap().map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
    assert_eq!(wrote.len(), 1, "{wrote:?}");
    assert_eq!(std::fs::read_to_string(&wrote[0]).unwrap(), VALUE);
    assert!(!outputs.iter().any(|output| output.contains(VALUE)) && !items.iter().any(|item| format!("{:?}", item.body).contains(VALUE)));
    assert!(!h.history().iter().any(|e| format!("{e:?}").contains(VALUE)));
    h.send(Command::Settle { thread: t });
    h.settle(Duration::from_secs(2));
    assert!(std::fs::read_dir(&secrets).map_or(true, |mut dir| dir.next().is_none()), "the file outlived the thread");
    h.stop();
    let count = |path: &std::path::Path| std::fs::read(path).map_or(0, |bytes| bytes.windows(VALUE.len()).filter(|window| *window == VALUE.as_bytes()).count());
    let database = h.database();
    let in_files: usize = ["", "-wal", "-shm"].iter().map(|ext| count(&std::path::PathBuf::from(format!("{}{ext}", database.display())))).sum();
    let in_log = LOGGED.lock().unwrap().iter().filter(|line| line.contains(VALUE)).count();
    eprintln!("occurrences of the value: database files {in_files}, debug log ({} lines) {in_log}", LOGGED.lock().unwrap().len());
    assert_eq!((in_files, in_log), (0, 0));
}

/// The real Claude Code reads a file attached to a message, from where Kapelle kept it, in the
/// Ask mode, without asking to: a rule in its settings lets it read Kapelle's folder for them. An
/// approval it asks for anyway is allowed, printed, and fails the test once the turn is done.
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live::claude_reads_an_attached_file -- --ignored --nocapture
#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn claude_reads_an_attached_file() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let h = Harness::with_program("turn", "claude".into());
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "What is the word in the attached file? Reply with the word alone.".into(),
        images: Vec::new(),
        files: vec![kapelle_core::model::AttachedFile { name: "word.txt".into(), data: kapelle_core::files::base64(b"pelican-42\n") }],
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::Ask,
        profile: None,
    });
    let mut asked = Vec::new();
    let mut done = None;
    for _ in 0..120 {
        h.settle(Duration::from_millis(500));
        for event in h.history() {
            if let Event::ItemAdded { item } | Event::ItemChanged { item } = &event
                && let ItemBody::Approval { tool, state: kapelle_core::model::ApprovalState::Pending, .. } = &item.body
                && !asked.contains(&item.id)
            {
                eprintln!("asked to run {tool}: {:?}", item.body);
                asked.push(item.id);
                h.send(Command::AnswerApproval { thread: t, item: item.id, allow: true });
            }
        }
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    assert!(done.is_some_and(|view| !view.failed), "{:#?}", h.history());
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{:?}", item.body);
    }
    eprintln!("approvals asked: {}", asked.len());
    let replied = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
        _ => None,
    });
    assert!(replied.as_deref().is_some_and(|text| text.contains("pelican-42")), "{replied:?}");
    assert!(asked.is_empty(), "Claude Code asked before reading the file");
}

/// The real Codex, once, spawning a subagent of its own: its items come under the call that
/// started it. Every raw message of a subagent's thread (routed, or of no thread Kapelle knows)
/// is printed, and each of the thread's own in a line, as only a live run shows what Codex
/// really sends for them. If the thread is still at work after five minutes, its last view and
/// the background work it was said to have are printed. Costs a few cents.
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live::codex_runs_a_subagent -- --ignored --nocapture
#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn codex_runs_a_subagent() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    watch_log();
    let program = std::env::var_os("KAPELLE_CODEX").map_or_else(|| "codex".into(), Into::into);
    let h = Harness::with_codex_program("turn", program);
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "codex" && !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    let codex = providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(codex.available, "{}", codex.problem);
    let model = codex.models.iter().find(|m| m.id.contains("luna")).unwrap_or(&codex.models[0]).id.clone();
    eprintln!("on {model}");
    std::fs::write(h.project_dir().join("notes.txt"), "the owl flies at noon\nsecond line\n").unwrap();

    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Use your own built-in collab tool (spawn_agent) to spawn a subagent, not the kapelle delegate_task tool, \
               and have it read notes.txt and tell you its first line. Don't read the file yourself. Then reply with that line."
            .into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "codex".into(), model, options: [("effort".into(), "medium".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // Up to five minutes.
    let mut done = None;
    for _ in 0..60 {
        h.settle(Duration::from_secs(5));
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{} under {:?}: {:?}", item.id, item.parent, item.body);
    }
    let Some(view) = done else {
        let last = h.sidebar().1.into_iter().find(|v| v.thread.id == t);
        eprintln!("still at work; its view: {last:#?}");
        let background = h.history().into_iter().rev().find(|e| matches!(e, Event::Background { thread, .. } if *thread == t));
        eprintln!("its background work, as last said: {background:#?}");
        panic!("the turn didn't end within five minutes");
    };
    assert!(!view.failed, "{:#?}", h.history());
    let calls: Vec<Id> = items
        .iter()
        .filter(|item| matches!(item.body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::Subagent, .. }))
        .map(|item| item.id)
        .collect();
    assert!(!calls.is_empty(), "no Subagent call");
    assert!(items.iter().any(|item| item.parent.is_some_and(|parent| calls.contains(&parent))), "nothing under the Subagent call");
}
