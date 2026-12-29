//! Threads found by what was said in them, through the service.

use crate::common;

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ThreadState, ToolKind, ToolStatus};
use kapelle_core::protocol::{Command, Event, Found};
use kapelle_core::store::Store;

/// What a search for `text` finds.
fn found(h: &Harness, text: &str) -> Vec<Found> {
    let request = Id::new();
    h.send(Command::SearchMessages { request, text: text.into() });
    let Event::MessagesFound { found, .. } = h.wait(|e| matches!(e, Event::MessagesFound { request: of, .. } if *of == request)) else { unreachable!() };
    found
}

/// A thread, with `bodies` said in it after its turn; the ids of what was added.
fn thread_with(h: &mut Harness, bodies: Vec<(ItemBody, Option<Id>)>) -> (Id, Vec<Id>) {
    let thread = Id::new();
    h.send(send(thread, h.project(), "begin"));
    h.wait_thread(thread, |v| v.state == ThreadState::Active);
    h.stop();
    let store = Store::open(&h.database()).unwrap();
    let ids = bodies
        .into_iter()
        .map(|(body, parent)| {
            let item = Item { id: Id::new(), thread, parent, created_at: 1, updated_at: 1, body };
            store.append_item(&item).unwrap();
            item.id
        })
        .collect();
    drop(store);
    h.restart();
    (thread, ids)
}

fn user(text: &str) -> (ItemBody, Option<Id>) {
    (ItemBody::UserMessage { text: text.into() }, None)
}

fn reply(text: &str) -> (ItemBody, Option<Id>) {
    (ItemBody::AssistantMessage { text: text.into(), streaming: false }, None)
}

#[test]
fn what_the_user_and_the_agent_said_is_found() {
    let mut h = Harness::new("turn");
    let tool = ItemBody::ToolCall { tool: ToolKind::Command, title: "ls gooseberry".into(), input: "gooseberry".into(), output: "gooseberry".into(), status: ToolStatus::Done, added: None, removed: None };
    let (thread, ids) = thread_with(
        &mut h,
        vec![
            user("Where do the Porzeczki grow?"),
            reply("By the fence."),
            (tool, None),
            (ItemBody::Reasoning { text: "gooseberry".into(), streaming: false }, None),
            (ItemBody::AssistantMessage { text: "gooseberry".into(), streaming: false }, Some(Id::new())),
        ],
    );
    assert_eq!(found(&h, "porzeczki"), [Found { thread, item: ids[0], line: "Where do the Porzeczki grow?".into() }]);
    assert_eq!(found(&h, "FENCE by"), [Found { thread, item: ids[1], line: "By the fence.".into() }]);
    // Not what a tool put out, what the agent thought, or a subagent said.
    assert_eq!(found(&h, "gooseberry"), []);
    // Nor words that no one message has together.
    assert_eq!(found(&h, "porzeczki fence"), []);
    assert_eq!(found(&h, "  "), []);
}

#[test]
fn a_thread_is_found_once_by_its_newest_message() {
    let mut h = Harness::new("turn");
    let (thread, ids) = thread_with(&mut h, vec![user("plum one"), reply("plum two"), user("something else")]);
    assert_eq!(found(&h, "plum"), [Found { thread, item: ids[1], line: "plum two".into() }]);
    // The turn's own words, just said, are found with no restart between.
    let other = Id::new();
    h.send(send(other, h.project(), "a quince"));
    h.wait_thread(other, |v| v.state == ThreadState::Active);
    assert_eq!(found(&h, "quince").iter().map(|found| found.thread).collect::<Vec<_>>(), [other]);
}

#[test]
fn a_newer_search_takes_an_older_ones_place() {
    let mut h = Harness::new("turn");
    let (thread, _) = thread_with(&mut h, (0..3000).map(|n| reply(&format!("{n} {}", "word ".repeat(200)))).chain([user("medlar")]).collect());
    let (first, second) = (Id::new(), Id::new());
    h.send(Command::SearchMessages { request: first, text: "nowhere".into() });
    h.send(Command::SearchMessages { request: second, text: "medlar".into() });
    let answer = h.wait(|e| matches!(e, Event::MessagesFound { .. }));
    assert!(matches!(&answer, Event::MessagesFound { request, found } if *request == second && found.len() == 1 && found[0].thread == thread), "{answer:?}");
}
