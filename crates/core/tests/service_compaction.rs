//! The agent compacting its conversation: the thread says so while it runs
//! and how it went, and the context it fills shrinks at once.

use crate::common;

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ThreadState};
use kapelle_core::protocol::{Command, Event};

fn items(h: &Harness, thread: Id) -> Vec<Item> {
    h.send(Command::OpenThread { thread });
    match h.wait(|e| matches!(e, Event::ThreadOpened { .. })) {
        Event::ThreadOpened { items, .. } => items,
        _ => unreachable!(),
    }
}

fn working(body: &ItemBody) -> bool {
    matches!(body, ItemBody::Notice { working: true, .. })
}

#[test]
fn a_compaction_is_told_while_it_runs_and_empties_the_context() {
    let h = Harness::new("compact");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a story"));
    let full = h.wait_thread(t, |v| v.state == ThreadState::Active && v.thread.context.is_some()).thread.context.unwrap();
    h.send(send(t, h.project(), "/compact"));
    let Event::ItemAdded { item: notice } = h.wait(|e| matches!(e, Event::ItemAdded { item } if working(&item.body))) else {
        unreachable!()
    };
    assert_eq!(notice.body, ItemBody::Notice { text: "Compacting the conversation…".into(), working: true });
    let done = ItemBody::notice("Compacted the conversation: 27.4k → 10.1k tokens.");
    h.wait(|e| matches!(e, Event::ItemChanged { item } if item.id == notice.id && item.body == done));
    let view = h.wait_thread(t, |v| v.thread.context.is_some_and(|context| context.used == 10_097));
    assert_eq!(view.thread.context.unwrap().window, full.window);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // It stays as it ended.
    let items = items(&h, t);
    assert_eq!(items.iter().filter(|item| item.body == done).count(), 1);
    assert!(!items.iter().any(|item| working(&item.body)));
}

#[test]
fn a_compaction_whose_agent_dies_is_not_left_running() {
    let h = Harness::new("compact_dies");
    let t = Id::new();
    h.send(send(t, h.project(), "/compact"));
    h.wait_thread(t, |v| v.failed);
    let items = items(&h, t);
    assert!(items.iter().any(|item| item.body == ItemBody::notice("Compacting the conversation…")), "{items:#?}");
    assert!(!items.iter().any(|item| working(&item.body)));
}
