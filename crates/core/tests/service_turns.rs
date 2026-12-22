//! Projects, threads and one turn end to end, on the fake `claude`.

use crate::common;

use common::*;
use kapelle_core::model::{Id, ItemBody, ThreadState, TitleSource};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::store::Store;

fn final_text(event: &Event, wanted: &str) -> bool {
    matches!(event, Event::ItemChanged { item }
        if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == wanted))
}

#[test]
fn adding_projects() {
    let h = Harness::new("turn");
    h.send(Command::AddProject { path: h.project_dir(), profile: None, machine: None, screen: false });
    h.send(Command::AddProject { path: "/nonexistent/folder".into(), profile: None, machine: None, screen: false });
    let problem = h.wait(|e| matches!(e, Event::Problem { .. }));
    assert!(matches!(problem, Event::Problem { message } if message.contains("/nonexistent/folder")));
    let (projects, threads) = h.sidebar();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].title, "project");
    assert_eq!(projects[0].path, h.project_dir());
    assert!(threads.is_empty());

    h.send(Command::RenameProject { project: h.project(), title: "Mine".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects[0].title == "Mine"));
    h.send(Command::RemoveProject { project: h.project() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.is_empty()));
}

#[test]
fn a_first_message_makes_a_thread_and_streams_a_reply() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    assert!(matches!(h.wait(|e| matches!(e, Event::ThreadOpened { .. })), Event::ThreadOpened { items, .. } if items.is_empty()));
    h.send(send(t, h.project(), "fix the list\nplease"));
    h.wait(|e| final_text(e, "one"));
    let before = h.history();
    let thread = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(thread.thread.title, "fix the list");
    assert_eq!(thread.thread.title_source, TitleSource::FirstLine);
    assert_eq!(thread.thread.project, h.project());
    assert!(thread.thread.session.is_some());
    assert!(!thread.failed && !thread.needs_user);

    // What came before the finished reply, in order.
    let place = |wanted: &dyn Fn(&Event) -> bool| before.iter().position(|e| wanted(e)).expect("in the history");
    let user = place(&|e| {
        matches!(e, Event::ItemAdded { item } if matches!(&item.body, ItemBody::UserMessage { text } if text == "fix the list\nplease"))
    });
    let working = place(&|e| {
        matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|v| v.thread.id == t && v.state == ThreadState::Working))
    });
    let reply = place(&|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::AssistantMessage { streaming: true, .. })));
    assert!(user < working && working < reply, "{user} {working} {reply}");
    let streamed: String = before
        .iter()
        .filter_map(|e| match e {
            Event::TextAppended { thread, delta, .. } if *thread == t => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, "one");
    assert_eq!(user_texts(&h.log()), ["fix the list\nplease"]);
}

#[test]
fn text_is_flushed_in_batches() {
    let h = Harness::new("stream");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "go"));
    let done = h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(item.body, ItemBody::AssistantMessage { streaming: false, .. })));
    let Event::ItemChanged { item } = done else { unreachable!() };
    let ItemBody::AssistantMessage { text, .. } = &item.body else { unreachable!() };
    assert_eq!(text.len(), 200);
    let deltas: Vec<String> = h
        .history()
        .into_iter()
        .filter_map(|e| match e {
            Event::TextAppended { item: of, delta, .. } if of == item.id => Some(delta),
            _ => None,
        })
        .collect();
    // 200 characters arrived one by one, a millisecond apart; they were handed on in batches.
    assert!(deltas.len() > 1 && deltas.len() < 50, "{} batches", deltas.len());
    assert!(text.starts_with(&deltas.concat()));
}

#[test]
fn history_survives_a_restart() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.restart();
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { thread, items, queue, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { unreachable!() };
    assert_eq!(thread, t);
    assert!(queue.is_empty());
    let bodies: Vec<&ItemBody> = items.iter().map(|item| &item.body).collect();
    assert_eq!(
        bodies,
        [
            &ItemBody::UserMessage { text: "hello".into() },
            &ItemBody::AssistantMessage { text: "one".into(), streaming: false }
        ]
    );
    assert!(items.iter().all(|item| item.thread == t));
    assert_eq!(h.sidebar().1.len(), 1);
}

#[test]
fn only_the_open_thread_gets_item_events() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { .. } | Event::ItemChanged { .. } | Event::TextAppended { .. })));
    h.send(Command::OpenThread { thread: t });
    assert!(matches!(h.wait(|e| matches!(e, Event::ThreadOpened { .. })), Event::ThreadOpened { items, .. } if items.len() == 2));
    // And none after it is closed again.
    h.send(Command::CloseThread);
    h.send(send(t, h.project(), "again"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { .. } | Event::TextAppended { .. })));
}

#[test]
fn a_thread_opened_mid_reply_has_the_text_so_far() {
    let h = Harness::new("stream");
    let t = Id::new();
    h.send(send(t, h.project(), "go"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // Shown the thread, the window is told of the reply as it comes: once it has begun, the
    // thread is opened again, mid-reply.
    h.send(Command::OpenThread { thread: t });
    h.wait(|e| matches!(e, Event::TextAppended { .. }));
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { unreachable!() };
    let ItemBody::AssistantMessage { text: so_far, streaming: true } = &items[1].body else { panic!("{items:?}") };
    assert!(!so_far.is_empty());
    let done = h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(item.body, ItemBody::AssistantMessage { streaming: false, .. })));
    let Event::ItemChanged { item } = done else { unreachable!() };
    let ItemBody::AssistantMessage { text, .. } = &item.body else { unreachable!() };
    // What was there when it opened plus what was appended since is the whole reply: nothing twice, nothing lost.
    let history = h.history();
    let opened = history.iter().rposition(|e| matches!(e, Event::ThreadOpened { .. })).unwrap();
    let appended: String = history[opened..]
        .iter()
        .filter_map(|e| match e {
            Event::TextAppended { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(&format!("{so_far}{appended}"), text);
}

#[test]
fn a_missing_folder_fails_the_send_and_keeps_the_text() {
    let h = Harness::new("turn");
    std::fs::remove_dir(h.project_dir()).unwrap();
    let t = Id::new();
    h.send(send(t, h.project(), "do the thing"));
    let Event::SendFailed { thread, text, message, .. } = h.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert_eq!((thread, text.as_str()), (t, "do the thing"));
    assert!(message.contains("folder is missing") && message.contains("project"), "{message}");
    assert!(h.sidebar().1.is_empty());
    assert!(session_argvs(&h.log()).is_empty());
}

#[test]
fn a_claude_that_is_not_there() {
    let mut h = Harness::with_program("turn", "/nonexistent/claude".into());
    let missing = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.available)));
    let Event::Providers { providers } = missing else { unreachable!() };
    assert_eq!((providers[0].id.as_str(), providers[0].name.as_str()), ("claude", "Claude"));
    assert!(providers[0].problem.contains("didn't find it"), "{}", providers[0].problem);
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    let Event::SendFailed { text, message, .. } = h.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert_eq!(text, "hello");
    assert!(message.starts_with("Couldn't start Claude Code:") && message.ends_with("Run `claude` in a terminal to fix this."), "{message}");
    assert!(h.sidebar().1.is_empty());
    h.stop();
    let store = Store::open(&h.database()).unwrap();
    assert!(store.threads().unwrap().is_empty() && store.items(t).unwrap().is_empty());
}

#[test]
fn providers_are_listed_and_cached() {
    let mut h = Harness::new("oneoff");
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    assert!(providers[0].available);
    assert_eq!(providers[0].account, "user@example.com");
    assert_eq!(providers[0].models.len(), 5);
    assert_eq!(providers[0].permission_modes.len(), 3);
    h.restart();
    // The very first thing said after a restart: the providers as last known.
    let first = h.wait(|_| true);
    assert!(matches!(first, Event::Providers { providers } if providers[0].models.len() == 5));
    // The settings and the sidebar follow.
    h.wait(|e| matches!(e, Event::Settings { .. }));
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
}
