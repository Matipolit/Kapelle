//! Windows onto a running service, over its window socket: what `--headless` serves, and what a
//! window on the same computer is let do there.

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::config::Config;
use kapelle_core::local::{self, Hello, Message, Welcome};
use kapelle_core::model::ThreadState;
use kapelle_core::protocol::{Command, Event};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

const WAIT: Duration = Duration::from_secs(20);

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

/// A window's connection, raw: what it was welcomed with, and its two halves.
struct Raw {
    welcome: Welcome,
    r: OwnedReadHalf,
    w: OwnedWriteHalf,
}

impl Raw {
    async fn send(&mut self, message: Message) {
        local::write(&mut self.w, &message).await.unwrap();
    }

    async fn command(&mut self, command: Command) {
        self.send(Message::Command(Box::new(command))).await;
    }

    /// The next event `wanted` accepts, within `WAIT`.
    async fn wait(&mut self, wanted: impl Fn(&Event) -> bool) -> Event {
        let read = async {
            loop {
                match local::read(&mut self.r).await.unwrap() {
                    Some(Message::Event(event)) if wanted(&event) => return *event,
                    Some(_) => {}
                    None => panic!("the service closed the window's connection"),
                }
            }
        };
        tokio::time::timeout(WAIT, read).await.expect("waited in vain")
    }

    /// Whatever comes within `time`: an event, the end, or nothing.
    async fn next_within(&mut self, time: Duration) -> Option<Option<Message>> {
        tokio::time::timeout(time, local::read(&mut self.r)).await.ok().map(|read| read.unwrap())
    }
}

fn hello(kapelle: &str, env: &[(&str, &str)]) -> Hello {
    Hello { kapelle: kapelle.into(), env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), raise: None }
}

async fn open_window(h: &Harness, hello: Hello) -> Raw {
    let stream = UnixStream::connect(h.paths().window_socket()).await.expect("the service listens for windows");
    let (mut r, mut w) = stream.into_split();
    local::write(&mut w, &Message::Hello(hello)).await.unwrap();
    match tokio::time::timeout(WAIT, local::read(&mut r)).await.expect("a welcome in time").unwrap() {
        Some(Message::Welcome(welcome)) => Raw { welcome, r, w },
        other => panic!("not a welcome: {other:?}"),
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[test]
fn a_window_is_told_what_the_window_is_told() {
    let h = Harness::new("turn");
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        assert_eq!(window.welcome.kapelle, VERSION);
        window.wait(|e| matches!(e, Event::Providers { .. })).await;
        window.wait(|e| matches!(e, Event::Settings { .. })).await;
        window.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project()))).await;
        // Pairing and the paired keys are this computer's business: a window here is told them.
        window.wait(|e| matches!(e, Event::RemoteAccess { .. })).await;
    });
}

#[test]
fn a_window_may_change_settings() {
    let h = Harness::new("turn");
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        window.command(Command::SetTextSize { size: Some(15) }).await;
        window.wait(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(15))).await;
    });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(15)));
}

#[test]
fn a_window_that_goes_leaves_its_turn_working() {
    let h = Harness::new("slow_turn");
    let thread = kapelle_core::model::Id::new();
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        window.command(send(thread, h.project(), "take your time")).await;
        window.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|t| t.thread.id == thread && t.state == ThreadState::Working))).await;
        window.command(Command::OpenThread { thread }).await;
        window.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)).await;
        drop(window);
    });
    // The turn goes on to its end, with no window.
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
}

#[test]
fn a_window_hands_over_its_session_and_nothing_else() {
    let h = Harness::new("turn");
    let thread = kapelle_core::model::Id::new();
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[("XDG_KAPELLE_TEST", "handed"), ("KAPELLE_NOT_HANDED", "kept out")])).await;
        window.wait(|e| matches!(e, Event::Sidebar { .. })).await;
        window.command(send(thread, h.project(), "hi")).await;
    });
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    let handed: Vec<serde_json::Value> = read_log(&h.log()).into_iter().filter_map(|entry| entry.get("handed").cloned()).collect();
    assert!(handed.iter().any(|seen| seen["XDG_KAPELLE_TEST"] == "handed"), "{handed:?}");
    assert!(handed.iter().all(|seen| seen.get("KAPELLE_NOT_HANDED").is_none()), "{handed:?}");
}

#[test]
fn a_window_stops_the_service() {
    let h = Harness::new("turn");
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        window.wait(|e| matches!(e, Event::Sidebar { .. })).await;
        window.send(Message::Stop { restart: false, when_idle: false }).await;
        window.wait(|e| matches!(e, Event::Stopping { restart: false })).await;
        // Its connection ends with the service, which takes no window after.
        let end = async {
            while let Some(_) = local::read(&mut window.r).await.unwrap() {}
        };
        tokio::time::timeout(WAIT, end).await.expect("the connection ends");
    });
    h.seen_or_wait(|e| matches!(e, Event::Stopping { restart: false }));
    assert!(!h.paths().window_socket().exists(), "a clean stop takes its socket away");
    // A program another test starts may hold the socket for the moment between its fork and exec.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::os::unix::net::UnixStream::connect(h.paths().window_socket()).is_ok() {
        assert!(std::time::Instant::now() < deadline, "windows are still taken");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn restarting_when_idle_waits_for_the_turn() {
    let h = Harness::new("slow_turn");
    let thread = kapelle_core::model::Id::new();
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        window.command(send(thread, h.project(), "take your time")).await;
        window.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|t| t.thread.id == thread && t.state == ThreadState::Working))).await;
        window.send(Message::Stop { restart: true, when_idle: true }).await;
    });
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    assert!(!h.has_seen(|e| matches!(e, Event::Stopping { .. })), "stopped while the turn worked");
    h.wait(|e| matches!(e, Event::Stopping { restart: true }));
}

#[test]
fn stopping_when_idle_waits_for_subagents_after_the_turn() {
    let h = Harness::new("background");
    let thread = kapelle_core::model::Id::new();
    runtime().block_on(async {
        let mut window = open_window(&h, hello(VERSION, &[])).await;
        window.command(send(thread, h.project(), "use a subagent")).await;
        // The turn ended; its subagent works on for 600 ms, and the window counts the thread.
        let working = |e: &Event| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|t| t.thread.id == thread && t.state == ThreadState::Working && !t.turn_running));
        let Event::Sidebar { threads, .. } = window.wait(working).await else { unreachable!() };
        assert_eq!(kapelle_core::window::sidebar::stop_question(&threads, &[]), "1 thread is working.");
        window.send(Message::Stop { restart: false, when_idle: true }).await;
    });
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    assert!(!h.has_seen(|e| matches!(e, Event::Stopping { .. })), "stopped while the subagent worked");
    h.wait(|e| matches!(e, Event::Stopping { restart: false }));
}

#[test]
fn a_window_of_another_version_gets_only_the_welcome() {
    let h = Harness::new("turn");
    runtime().block_on(async {
        let mut window = open_window(&h, hello("0.0.1", &[])).await;
        assert_eq!(window.welcome.kapelle, VERSION);
        assert_eq!(window.welcome.working, 0);
        assert_eq!(window.next_within(Duration::from_millis(300)).await, None, "told more than the welcome");
        // What it can't be trusted to send right is ignored; stopping isn't.
        window.command(Command::SetTextSize { size: Some(19) }).await;
        h.settle(Duration::from_millis(300));
        assert!(!h.has_seen(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(19))));
        window.send(Message::Stop { restart: true, when_idle: false }).await;
    });
    h.wait(|e| matches!(e, Event::Stopping { restart: true }));
}

#[test]
fn a_second_start_raises_the_open_window() {
    let h = Harness::new("turn");
    runtime().block_on(async {
        let raise = || Hello { raise: Some(local::Raise { activation_token: Some("tok".into()) }), ..hello(VERSION, &[]) };
        // With no window open, a start that would raise one only learns so.
        let mut looking = open_window(&h, raise()).await;
        assert!(!looking.welcome.raised);
        assert_eq!(looking.welcome.windows, 0);
        assert_eq!(looking.next_within(WAIT).await, Some(None), "a look isn't a window");
        let mut first = open_window(&h, hello(VERSION, &[])).await;
        first.wait(|e| matches!(e, Event::Sidebar { .. })).await;
        let mut second = open_window(&h, raise()).await;
        assert!(second.welcome.raised);
        assert_eq!(second.welcome.windows, 1);
        first.wait(|e| matches!(e, Event::Raise { activation_token: Some(token) } if token == "tok")).await;
        assert_eq!(second.next_within(WAIT).await, Some(None), "the raising start's connection ends");
    });
}

/// What a window's side hands its window, in a channel.
fn window_side(h: &Harness) -> (kapelle_core::service::Handle, std::sync::mpsc::Receiver<Event>) {
    let (sender, events) = std::sync::mpsc::channel();
    let handle = local::client::spawn(h.paths().window_socket(), std::sync::Arc::new(move |event| {
        let _ = sender.send(event);
    }))
    .unwrap();
    (handle, events)
}

fn next(events: &std::sync::mpsc::Receiver<Event>, wanted: impl Fn(&Event) -> bool) -> Event {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let event = events.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).expect("waited in vain");
        if wanted(&event) {
            return event;
        }
    }
}

#[test]
fn a_window_comes_back_after_the_service_restarts() {
    let mut h = Harness::new("turn");
    let thread = kapelle_core::model::Id::new();
    h.send(send(thread, h.project(), "hi"));
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    let (window, events) = window_side(&h);
    next(&events, |e| matches!(e, Event::Service { connected: true, .. }));
    window.send(Command::OpenThread { thread });
    next(&events, |e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread));
    h.restart();
    next(&events, |e| matches!(e, Event::Service { connected: false, reason: Some(_) }));
    next(&events, |e| matches!(e, Event::Service { connected: true, .. }));
    // The thread it showed is shown again.
    next(&events, |e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread));
}

#[test]
fn closing_a_window_doesnt_stop_the_service() {
    let h = Harness::new("turn");
    let (window, events) = window_side(&h);
    next(&events, |e| matches!(e, Event::Sidebar { .. }));
    drop(window);
    h.send(Command::RenameProject { project: h.project(), title: "still here".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "still here")));
}

#[test]
fn look_says_absent_running_or_raised() {
    use local::client::{Look, look};
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(look(&dir.path().join("none.sock"), None), Look::Absent);
    // Left by a service that was killed: nothing answers, and it goes.
    let stale = dir.path().join("stale.sock");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    assert_eq!(look(&stale, None), Look::Absent);
    // Left for the service that binds there next: taking it away here could take a restarting
    // service's new socket.
    assert!(stale.exists());
    let h = Harness::new("turn");
    assert_eq!(look(&h.paths().window_socket(), None), Look::There);
    let (_window, events) = window_side(&h);
    next(&events, |e| matches!(e, Event::Sidebar { .. }));
    assert_eq!(look(&h.paths().window_socket(), Some("tok".into())), Look::Raised);
}

#[test]
fn an_older_service_is_said_and_stopped_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("window.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let (heard, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        runtime().block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::UnixListener::from_std(listener).unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let (mut r, mut w) = stream.into_split();
            let Some(Message::Hello(_)) = local::read(&mut r).await.unwrap() else { panic!("no hello") };
            let welcome = Welcome { kapelle: "0.0.1".into(), windows: 0, working: 2, raised: false };
            local::write(&mut w, &Message::Welcome(welcome)).await.unwrap();
            while let Ok(Some(message)) = local::read(&mut r).await {
                let _ = heard.send(message);
            }
        })
    });
    let (sender, events) = std::sync::mpsc::channel();
    let window = local::client::spawn(socket, std::sync::Arc::new(move |event| {
        let _ = sender.send(event);
    }))
    .unwrap();
    next(&events, |e| matches!(e, Event::ServiceOutdated { kapelle, working: 2 } if kapelle == "0.0.1"));
    // What it can't be trusted to read right isn't sent.
    window.send(Command::SetTextSize { size: Some(19) });
    window.send(Command::StopService { restart: true, when_idle: false });
    assert_eq!(said.recv_timeout(WAIT).unwrap(), Message::Stop { restart: true, when_idle: false });
}

/// Fake `systemctl` and `loginctl` beside the harness's folders, writing their arguments to a log;
/// `fail`: they say so on stderr and exit 1.
fn fake_session_tools(h: &Harness, fail: bool) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = h.paths().data_dir.parent().unwrap().to_path_buf();
    let log = dir.join("session-tools.log");
    for tool in ["systemctl", "loginctl"] {
        let body = if fail { "echo \"Failed to do it: no session\" >&2\nexit 1".to_string() } else { "exit 0".to_string() };
        let script = format!("#!/bin/sh\necho \"{tool} $*\" >> '{}'\n{body}\n", log.display());
        let path = dir.join(tool);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    log
}

fn keep_running(h: &Harness, wanted: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let event = h.wait(|e| matches!(e, Event::RemoteAccess { view } if wanted(&serde_json::to_value(&view.keep_running).unwrap())));
    let Event::RemoteAccess { view } = event else { unreachable!() };
    serde_json::to_value(&view.keep_running).unwrap()
}

#[test]
fn keep_running_installs_and_enables_the_unit() {
    let h = Harness::new("turn");
    let log = fake_session_tools(&h, false);
    let unit = h.paths().data_dir.parent().unwrap().join("systemd/kapelle-test.service");
    h.send(Command::SetKeepRunning { on: true });
    let view = keep_running(&h, |view| view["on"] == true);
    assert_eq!(view["offered"], true);
    let text = std::fs::read_to_string(&unit).expect("the unit is written");
    assert!(text.contains("ExecStart=\"/usr/bin/kapelle\" --headless --data test --from-unit"), "{text}");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "systemctl --user daemon-reload\nsystemctl --user enable kapelle-test.service\n");
    assert_eq!(Config::load(&h.config_file()).keep_running, true);
    h.send(Command::SetKeepRunning { on: false });
    keep_running(&h, |view| view["on"] == false);
    assert!(std::fs::read_to_string(&log).unwrap().ends_with("systemctl --user disable kapelle-test.service\n"));
    assert!(!unit.exists());
    assert_eq!(Config::load(&h.config_file()).keep_running, false);
}

#[test]
fn a_unit_that_cant_be_enabled_says_why() {
    let h = Harness::new("turn");
    fake_session_tools(&h, true);
    h.send(Command::SetKeepRunning { on: true });
    let view = keep_running(&h, |view| view["problem"].is_string());
    assert_eq!(view["on"], false);
    assert!(view["problem"].as_str().unwrap().contains("Failed to do it: no session"), "{view}");
    assert_eq!(Config::load(&h.config_file()).keep_running, false);
}

#[test]
fn lingering_is_read_and_turned_on() {
    let h = Harness::new("turn");
    let log = fake_session_tools(&h, false);
    let linger = h.paths().data_dir.parent().unwrap().join("linger");
    // As the service told at its start.
    let started = h.seen_or_wait(|e| matches!(e, Event::RemoteAccess { .. }));
    let Event::RemoteAccess { view } = started else { unreachable!() };
    assert!(view.keep_running.offered && !view.keep_running.lingering && !view.keep_running.on, "{:?}", view.keep_running);
    // It takes windows: turning the switch off leaves it running until it is stopped.
    assert!(view.keep_running.windowless, "{:?}", view.keep_running);
    h.send(Command::EnableLinger);
    // The fake did nothing; the next view says what is so.
    keep_running(&h, |_| std::fs::read_to_string(&log).is_ok_and(|log| log.contains("loginctl enable-linger")));
    std::fs::write(&linger, "").unwrap();
    h.send(Command::EnableLinger);
    keep_running(&h, |view| view["lingering"] == true);
}
