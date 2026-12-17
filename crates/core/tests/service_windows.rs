//! Windows onto a running service, over its window socket: what `--headless` serves, and what a
//! window on the same computer is let do there.

use crate::common;

use std::time::Duration;

use common::*;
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
    let h = Harness::new("default");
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
    let h = Harness::new("default");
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
    let h = Harness::new("default");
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
