//! How long an agent's process lives, and what happens when it stops,
//! is stopped, loses its conversation or dies.

mod common;

use std::time::{Duration, Instant};

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ThreadState, ToolKind};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::store::Store;

const LOST: &str = "Claude Code no longer has this conversation; the agent starts without the earlier context.";

/// The thread's items as the service has them now.
fn items(h: &Harness, thread: Id) -> Vec<Item> {
    h.send(Command::OpenThread { thread });
    match h.wait(|e| matches!(e, Event::ThreadOpened { .. })) {
        Event::ThreadOpened { items, .. } => items,
        _ => unreachable!(),
    }
}

fn closed_processes(h: &Harness) -> usize {
    closed_sessions(&h.log())
}

#[test]
fn an_idle_session_is_closed_and_resumed() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    let session = h.wait_thread(t, |v| v.state == ThreadState::Active).thread.session.expect("a session");
    assert_eq!(closed_processes(&h), 0);
    // Idle for longer than the harness's 300 ms: its stdin is closed.
    eventually("the idle agent's stdin is closed", || closed_processes(&h) == 1);
    assert_eq!(session_argvs(&h.log()).len(), 1);
    h.send(send(t, h.project(), "b"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 2);
    assert!(has_pair(&argvs[1], "--resume", &session), "{:?}", argvs[1]);
    assert_eq!(items(&h, t).len(), 4);
}

#[test]
fn a_background_task_keeps_the_thread_working() {
    let h = Harness::new("background");
    let t = Id::new();
    h.send(send(t, h.project(), "use a subagent"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // The first turn ends 600 ms before the subagent does: longer than the idle time.
    h.settle(Duration::from_millis(450));
    assert_eq!(h.sidebar().1[0].state, ThreadState::Working);
    assert_eq!(closed_processes(&h), 0);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // From the message until the agent's own last turn ended it never looked idle.
    let states: Vec<ThreadState> = h
        .history()
        .iter()
        .filter_map(|e| match e {
            Event::Sidebar { threads, .. } => threads.first().map(|v| v.state),
            _ => None,
        })
        .collect();
    assert_eq!(states.iter().filter(|s| **s == ThreadState::Active).count(), 1, "{states:?}");
    assert_eq!(session_argvs(&h.log()).len(), 1);
    let items = items(&h, t);
    let agent = items.iter().find(|i| matches!(i.body, ItemBody::ToolCall { tool: ToolKind::Subagent, .. })).expect("the Agent call");
    assert!(items.iter().any(|i| i.parent == Some(agent.id) && matches!(i.body, ItemBody::ToolCall { tool: ToolKind::Command, .. })));
    assert!(matches!(&items.last().unwrap().body, ItemBody::AssistantMessage { text, streaming: false } if text.contains("from-subagent")), "{:#?}", items.iter().map(|i| (&i.parent, &i.body)).collect::<Vec<_>>());
    // Nothing is left looking unfinished.
    assert!(!items.iter().any(|i| matches!(i.body, ItemBody::AssistantMessage { streaming: true, .. } | ItemBody::Reasoning { streaming: true, .. })));
}

#[test]
fn stop_adds_a_notice_and_keeps_the_session() {
    let h = Harness::new("stop");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "sleep"));
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::ToolCall { .. })));
    h.send(Command::Stop { thread: t });
    h.wait(|e| matches!(e, Event::ItemAdded { item } if item.body == ItemBody::Notice { text: "Stopped.".into() }));
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(!view.failed);
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Error { .. }))));
    h.send(send(t, h.project(), "still there?"));
    h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "still here")));
    assert_eq!(session_argvs(&h.log()).len(), 1);
}

#[test]
fn an_ignored_stop_still_ends_the_turn() {
    let h = Harness::new("stop_ignored");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "sleep"));
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::ToolCall { .. })));
    let asked = Instant::now();
    h.send(Command::Stop { thread: t });
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    // It was the user who stopped it: no failure, no error.
    assert!(!view.failed);
    let items = items(&h, t);
    assert_eq!(items.last().unwrap().body, ItemBody::Notice { text: "Stopped.".into() });
    assert!(!items.iter().any(|i| matches!(i.body, ItemBody::Error { .. })));
    // The tool that was running isn't left running.
    assert!(!items.iter().any(|i| matches!(i.body, ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Running, .. })));
}

#[test]
fn stopping_also_ends_background_work() {
    let h = Harness::new("stop_background");
    let t = Id::new();
    h.send(send(t, h.project(), "go"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.settle(Duration::from_millis(100));
    h.send(Command::Stop { thread: t });
    // The turn stops, but a subagent is still running: the process is closed, and with it the subagent.
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    eventually("the agent's stdin is closed", || closed_processes(&h) == 1);
    let items = items(&h, t);
    assert_eq!(items.iter().filter(|i| i.body == ItemBody::Notice { text: "Stopped.".into() }).count(), 1);
}

#[test]
fn a_lost_session_starts_fresh_with_the_notice() {
    let h = Harness::new("resume_missing");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // Idle until its process is closed; the next message resumes, and the fake has lost the conversation.
    eventually("the idle agent's stdin is closed", || closed_sessions(&h.log()) == 1);
    h.send(send(t, h.project(), "b"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(view.thread.session.is_some() && !view.failed);
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|i| i.body).collect();
    assert_eq!(
        bodies,
        [
            ItemBody::UserMessage { text: "a".into() },
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
            ItemBody::UserMessage { text: "b".into() },
            ItemBody::Notice { text: LOST.into() },
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
        ]
    );
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 3, "{argvs:?}");
    assert!(argvs[1].contains(&"--resume".to_string()) && !argvs[1].contains(&"--session-id".to_string()));
    assert!(argvs[2].contains(&"--session-id".to_string()) && !argvs[2].contains(&"--resume".to_string()));
    // The process that had lost the conversation ended without reading; the fresh one got the message.
    assert_eq!(user_texts(&h.log()).last().map(String::as_str), Some("b"));
}

#[test]
fn a_dying_process_fails_the_thread() {
    let h = Harness::new("dies");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    let view = h.wait_thread(t, |v| v.failed);
    assert_eq!(view.state, ThreadState::Active);
    let items = items(&h, t);
    assert!(matches!(&items.last().unwrap().body, ItemBody::Error { message } if message.starts_with("Claude Code stopped unexpectedly: ") && message.contains("boom")), "{items:?}");
    assert!(matches!(items[1].body, ItemBody::AssistantMessage { streaming: false, .. }), "{items:?}");
    // The next message clears the mark.
    h.send(send(t, h.project(), "again"));
    h.wait_thread(t, |v| !v.failed && v.state == ThreadState::Working);
}

#[test]
fn quitting_stops_working_threads() {
    let mut h = Harness::new("hang");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    // The reply has begun to stream.
    h.wait(|e| matches!(e, Event::TextAppended { .. }));
    let asked = Instant::now();
    h.stop();
    // Stopping waits for the agents to be gone, within their graces.
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    let store = Store::open(&h.database()).unwrap();
    let items = store.items(t).unwrap();
    assert_eq!(items.last().unwrap().body, ItemBody::Notice { text: "Stopped because Kapelle quit.".into() });
    assert!(matches!(&items[1].body, ItemBody::AssistantMessage { text, streaming: false } if !text.is_empty()), "{items:?}");
}

#[test]
fn deleting_a_thread_closes_its_agent() {
    let h = Harness::new("hang");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.send(Command::DeleteThread { thread: t });
    h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.is_empty()));
    eventually("the agent's stdin is closed", || closed_processes(&h) == 1);
}
