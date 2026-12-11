//! Working, active, settled; and messages that wait their turn.

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::model::{Id, ItemBody, QueuedMessage, ThreadState};
use kapelle_core::protocol::{Command, Event};

fn final_text(event: &Event, wanted: &str) -> bool {
    matches!(event, Event::ItemChanged { item }
        if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == wanted))
}

/// The next queue the window is told of.
fn next_queue(h: &Harness) -> Vec<QueuedMessage> {
    match h.wait(|e| matches!(e, Event::QueueChanged { .. })) {
        Event::QueueChanged { queue, .. } => queue,
        _ => unreachable!(),
    }
}

fn texts(queue: &[QueuedMessage]) -> Vec<(&str, bool)> {
    queue.iter().map(|message| (message.text.as_str(), message.held)).collect()
}

/// A thread on the `stop` scenario with "a" stopped mid-turn and "b" left held in the queue.
fn stopped_with_one_held(h: &Harness) -> (Id, QueuedMessage) {
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::ToolCall { .. })));
    h.send(send(t, h.project(), "b"));
    assert_eq!(texts(&next_queue(h)), [("b", false)]);
    h.send(Command::Stop { thread: t });
    let held = next_queue(h);
    assert_eq!(texts(&held), [("b", true)]);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_texts(&h.log()), ["a"]);
    (t, held[0].clone())
}

#[test]
fn settle_and_unsettle() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(Command::Settle { thread: t });
    let settled = h.wait_thread(t, |v| v.state == ThreadState::Settled);
    assert!(settled.thread.settled_at.is_some());
    h.send(Command::Unsettle { thread: t });
    let woken = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(woken.thread.settled_at.is_none() && woken.thread.unsettled_at.is_some());
    // A message to a settled thread wakes it too.
    h.send(Command::Settle { thread: t });
    h.wait_thread(t, |v| v.state == ThreadState::Settled);
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "b"));
    h.wait(|e| final_text(e, "two"));
    let after = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(after.thread.settled_at.is_none());
}

#[test]
fn settle_is_ignored_while_working() {
    let h = Harness::new("hang");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.send(Command::Settle { thread: t });
    h.send(Command::RenameProject { project: h.project(), title: "again".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects[0].title == "again"));
    let (_, threads) = h.sidebar();
    assert_eq!((threads[0].state, threads[0].thread.settled_at), (ThreadState::Working, None));
}

#[test]
fn threads_settle_after_seven_days() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.clock.advance(Duration::from_secs(7 * 86_400) - Duration::from_millis(400));
    // Any command makes the service look at the clock again.
    h.send(Command::RenameProject { project: h.project(), title: "later".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects[0].title == "later"));
    assert_eq!(h.sidebar().1[0].state, ThreadState::Active);
    // Nothing more is asked of it; the seventh day ends by itself.
    let settled = h.wait_thread(t, |v| v.state == ThreadState::Settled);
    assert!(settled.thread.settled_at.is_none());
}

#[test]
fn a_thread_found_settled_after_a_long_sleep_is_shown_so() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // The clock jumps past the day it settles (a suspended laptop); the next thing that happens shows it.
    h.clock.advance(Duration::from_secs(30 * 86_400));
    h.send(Command::CloseThread);
    h.wait_thread(t, |v| v.state == ThreadState::Settled);
}

#[test]
fn a_second_message_waits_its_turn() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    // The second arrives before the agent has said anything at all.
    h.send(send(t, h.project(), "a"));
    h.send(send(t, h.project(), "b"));
    assert_eq!(texts(&next_queue(&h)), [("b", false)]);
    assert_eq!(texts(&next_queue(&h)), []);
    h.wait(|e| final_text(e, "two"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(session_argvs(&h.log()).len(), 1);
    assert_eq!(user_texts(&h.log()), ["a", "b"]);
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, queue, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { unreachable!() };
    assert!(queue.is_empty());
    let bodies: Vec<ItemBody> = items.into_iter().map(|i| i.body).collect();
    assert_eq!(
        bodies,
        [
            ItemBody::UserMessage { text: "a".into() },
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
            ItemBody::UserMessage { text: "b".into() },
            ItemBody::AssistantMessage { text: "two".into(), streaming: false },
        ]
    );
    // While "b" waited, it wasn't in the chat yet.
    let history = h.history();
    let queued = history.iter().position(|e| matches!(e, Event::QueueChanged { queue, .. } if !queue.is_empty())).unwrap();
    let shown = history
        .iter()
        .position(|e| matches!(e, Event::ItemAdded { item } if item.body == ItemBody::UserMessage { text: "b".into() }))
        .unwrap();
    assert!(queued < shown);
}

#[test]
fn a_stop_holds_the_queue() {
    let h = Harness::new("stop");
    let (t, held) = stopped_with_one_held(&h);
    h.send(Command::SendQueuedNow { thread: t, queued: held.id });
    assert_eq!(texts(&next_queue(&h)), []);
    h.wait(|e| final_text(e, "still here"));
    assert_eq!(user_texts(&h.log()), ["a", "b"]);
}

#[test]
fn a_held_message_can_be_removed() {
    let h = Harness::new("stop");
    let (t, held) = stopped_with_one_held(&h);
    h.send(Command::RemoveQueued { thread: t, queued: held.id });
    assert_eq!(texts(&next_queue(&h)), []);
    h.settle(Duration::from_millis(100));
    assert_eq!(user_texts(&h.log()), ["a"]);
}

#[test]
fn a_new_message_passes_held_ones() {
    let h = Harness::new("stop");
    let (t, _) = stopped_with_one_held(&h);
    h.send(send(t, h.project(), "c"));
    h.wait(|e| final_text(e, "still here"));
    assert_eq!(user_texts(&h.log()), ["a", "c"]);
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { queue, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { unreachable!() };
    assert_eq!(texts(&queue), [("b", true)]);
}

#[test]
fn the_queue_survives_a_restart_held() {
    let mut h = Harness::new("hang");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    h.send(send(t, h.project(), "b"));
    assert_eq!(texts(&next_queue(&h)), [("b", false)]);
    h.restart();
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { queue, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { unreachable!() };
    assert_eq!(texts(&queue), [("b", true)]);
    assert_eq!(h.sidebar().1[0].state, ThreadState::Active);
}

#[test]
fn a_dying_agent_holds_the_queue() {
    let h = Harness::new("dies");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    h.send(send(t, h.project(), "b"));
    assert_eq!(texts(&next_queue(&h)), [("b", false)]);
    assert_eq!(texts(&next_queue(&h)), [("b", true)]);
    h.wait_thread(t, |v| v.failed);
}
