//! What the service tells of a thread that starts waiting for the user or ends its turn.

use crate::common;
use crate::remote_common;

use std::time::Duration;

use common::mcp::{connect, idle_thread_in};
use common::*;
use kapelle_core::model::{Id, ItemBody, ThreadState};
use kapelle_core::protocol::{Command, Event, NotifyKind};
use remote_common::{Gate, MACHINE, Pc};
use serde_json::json;

/// Every notification told so far, with its thread.
fn notified(h: &Harness) -> Vec<(Id, NotifyKind, String, String)> {
    h.settle(Duration::ZERO);
    h.history()
        .into_iter()
        .filter_map(|event| match event {
            Event::Notify { thread, kind, title, body } => Some((thread, kind, title, body)),
            _ => None,
        })
        .collect()
}

/// Waits for the notification `wanted` accepts.
fn wait_notify(h: &Harness, wanted: impl Fn(&Event) -> bool) -> Event {
    h.wait(|e| matches!(e, Event::Notify { .. }) && wanted(e))
}

#[test]
fn a_turn_that_ends_is_notified_with_its_reply() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.turn_running);
    let Event::Notify { thread, kind, title, body } = wait_notify(&h, |_| true) else { unreachable!() };
    assert_eq!((thread, kind, title.as_str(), body.as_str()), (t, NotifyKind::Finished, "a", "one"));
    h.settle(Duration::from_millis(500));
    assert_eq!(notified(&h).len(), 1);
}

#[test]
fn a_question_is_notified_once_with_its_text() {
    let h = Harness::new("question");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "ask me"));
    let added = h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Question { .. })));
    let Event::ItemAdded { item } = added else { unreachable!() };
    let ItemBody::Question { questions, .. } = &item.body else { unreachable!() };
    let Event::Notify { thread, kind, body, .. } = wait_notify(&h, |_| true) else { unreachable!() };
    assert_eq!((thread, kind, body.as_str()), (t, NotifyKind::Waiting, questions[0].question.as_str()));
    // Answered, it is not told of again as waiting; its turn's end is another telling.
    let answers = [(questions[0].question.clone(), vec!["Tea".to_string()])];
    h.send(Command::AnswerQuestion { thread: t, item: item.id, answers: answers.into() });
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.settle(Duration::from_millis(500));
    let told = notified(&h);
    assert_eq!(told.iter().filter(|told| told.1 == NotifyKind::Waiting).count(), 1, "{told:?}");
    assert!(told.iter().all(|told| told.0 == t));
}

#[test]
fn the_first_sidebar_notifies_nothing() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    wait_notify(&h, |_| true);
    // Started again on a store whose thread has just finished.
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.settle(Duration::from_millis(500));
    assert_eq!(notified(&h), []);
    // The service goes on as before: a turn that ends later is told.
    h.send(send(t, h.project(), "b"));
    let Event::Notify { thread, kind, .. } = wait_notify(&h, |_| true) else { unreachable!() };
    assert_eq!((thread, kind), (t, NotifyKind::Finished));
}

#[test]
fn a_queued_message_gives_one_finished_not_two() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    h.send(send(t, h.project(), "b"));
    h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "two")));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.settle(Duration::from_millis(500));
    let told = notified(&h);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!((told[0].1, told[0].3.as_str()), (NotifyKind::Finished, "two"));
}

#[test]
fn settling_is_not_a_turn_ending() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    wait_notify(&h, |_| true);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(Command::Settle { thread: t });
    h.wait_thread(t, |v| v.state == ThreadState::Settled);
    h.send(Command::Unsettle { thread: t });
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.settle(Duration::from_millis(500));
    assert_eq!(notified(&h).len(), 1);
}

#[test]
fn a_task_never_notifies_but_its_parent_does() {
    let h = Harness::new("turn");
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let parent = idle_thread_in(&h, h.project());
    let before = notified(&h).len();
    let mut client = connect(&h, parent);
    let result = client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files" }));
    let task: Id = result["content"][0]["text"].as_str().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.ended.is_some()));
    // The parent is told of the end in a note, which starts a turn of its own.
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    h.wait_thread(parent, |v| !v.turn_running && v.state == ThreadState::Active);
    h.settle(Duration::from_millis(500));
    let told = notified(&h);
    assert!(told.len() > before, "the parent was not told of: {told:?}");
    assert!(told.iter().all(|told| told.0 == parent), "{told:?}");
}

#[test]
fn a_pc_project_whose_link_drops_mid_turn_is_not_finished() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let h = Harness::with_config("long_turn", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), gate.dialer());
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    let t = Id::new();
    h.send(send(t, project, "a"));
    eventually("the session starts", || !session_argvs(&h.log()).is_empty());
    // The PC goes away and stays away, while the agent, which runs here, goes on with its turn.
    gate.close();
    gate.cut.cut();
    h.wait(|e| matches!(e, Event::Machines { machines } if !machines[0].connected));
    let view = h.wait_thread(t, |v| v.turn_running);
    assert_eq!(view.state, ThreadState::Working);
    assert_eq!(notified(&h), []);
    // Told when the turn ends, and not before.
    let Event::Notify { thread, kind, .. } = wait_notify(&h, |_| true) else { unreachable!() };
    assert_eq!((thread, kind), (t, NotifyKind::Finished));
    assert!(!h.sidebar().1.iter().find(|v| v.thread.id == t).unwrap().turn_running);
}
