//! How long an agent's process lives, and what happens when it stops,
//! is stopped, loses its conversation or dies.

use crate::common::{self, items};

use std::time::{Duration, Instant};

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ThreadState, ToolKind};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::store::Store;

const HANDED_LOST: &str = "Claude Code no longer had this conversation; Kapelle gave the agent the thread's history.";
const HANDED: &str = "Kapelle gave the agent the thread's history.";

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
fn a_subagent_using_another_tool_changes_its_strip_and_not_the_sidebar() {
    let h = Harness::new("subagent_tools");
    let t = Id::new();
    h.send(send(t, h.project(), "use a subagent"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let history = h.history();
    let strip = |tool: &str| {
        history.iter().position(|e| matches!(e, Event::Background { thread, tasks } if *thread == t && tasks.first().is_some_and(|task| task.last_tool == tool))).expect(tool)
    };
    let ended = history.iter().position(|e| matches!(e, Event::Background { thread, tasks } if *thread == t && tasks.is_empty())).unwrap();
    let (bash, read) = (strip("Bash"), strip("Read"));
    assert!(bash < read && read < ended);
    // From the first tool it used until it ended, the sidebar had nothing new to show.
    assert!(!history[bash..ended].iter().any(|e| matches!(e, Event::Sidebar { .. })), "{:#?}", &history[bash..ended]);
}

#[test]
fn stop_adds_a_notice_and_keeps_the_session() {
    let h = Harness::new("stop");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "sleep"));
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::ToolCall { .. })));
    h.send(Command::Stop { thread: t });
    h.wait(|e| matches!(e, Event::ItemAdded { item } if item.body == ItemBody::notice("Stopped.")));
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
    assert_eq!(items.last().unwrap().body, ItemBody::notice("Stopped."));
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
    assert_eq!(items.iter().filter(|i| i.body == ItemBody::notice("Stopped.")).count(), 1);
}

#[test]
fn a_lost_session_starts_fresh_with_the_threads_history() {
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
            ItemBody::notice(HANDED_LOST),
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
        ]
    );
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 3, "{argvs:?}");
    assert!(argvs[1].contains(&"--resume".to_string()) && !argvs[1].contains(&"--session-id".to_string()));
    assert!(argvs[2].contains(&"--session-id".to_string()) && !argvs[2].contains(&"--resume".to_string()));
    // The fresh process got the message, after the thread's history, and only
    // it did. (The process that had lost the conversation may have read the
    // bare message before it ended.)
    let texts = user_texts(&h.log());
    assert_eq!(texts.iter().filter(|text| text.contains("<thread-history>")).count(), 1, "{texts:?}");
    let given = texts.last().unwrap();
    assert!(given.starts_with("<thread-history>\n"), "{given}");
    assert!(given.contains("User: a\n\nClaude: one"), "{given}");
    assert!(given.ends_with("</thread-history>\n\nb"), "{given}");
}

#[test]
fn a_thread_without_a_session_is_given_its_history() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // As an imported thread comes: its history, no session.
    h.stop();
    {
        let store = Store::open(&h.database()).unwrap();
        let mut thread = store.threads().unwrap().into_iter().find(|thread| thread.id == t).unwrap();
        thread.session = None;
        store.put_thread(&thread).unwrap();
    }
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.send(send(t, h.project(), "b"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|i| i.body).collect();
    assert_eq!(
        bodies,
        [
            ItemBody::UserMessage { text: "a".into() },
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
            ItemBody::UserMessage { text: "b".into() },
            ItemBody::notice(HANDED),
            // A new fake process replays its first reply.
            ItemBody::AssistantMessage { text: "one".into(), streaming: false },
        ]
    );
    let given = user_texts(&h.log()).last().unwrap().clone();
    assert!(given.contains("User: a\n\nClaude: one") && given.ends_with("</thread-history>\n\nb"), "{given}");
    let argvs = session_argvs(&h.log());
    assert!(argvs.last().unwrap().contains(&"--session-id".to_string()), "{argvs:?}");
}

#[test]
fn an_imported_session_is_forked_once() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // As an imported thread comes: a session of its own to fork.
    h.stop();
    let original = {
        let store = Store::open(&h.database()).unwrap();
        let mut thread = store.threads().unwrap().into_iter().find(|thread| thread.id == t).unwrap();
        thread.fork_session = true;
        store.put_thread(&thread).unwrap();
        thread.session.expect("a session")
    };
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.send(send(t, h.project(), "b"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    let second = argvs.last().unwrap();
    assert!(has_pair(second, "--resume", &original) && second.contains(&"--fork-session".to_string()), "{argvs:?}");
    // The fork is stored under the id Kapelle gave it.
    let fork = second.iter().position(|arg| arg == "--session-id").map(|at| second[at + 1].clone()).expect("the fork's id");
    assert_ne!(fork, original);
    let stored = h.thread(t);
    assert_eq!((stored.session.as_deref(), stored.fork_session), (Some(fork.as_str()), false));
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.send(send(t, h.project(), "c"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    let third = argvs.last().unwrap();
    assert!(has_pair(third, "--resume", &fork) && !third.contains(&"--fork-session".to_string()), "{argvs:?}");
}

#[test]
fn a_first_message_is_sent_as_it_is() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_texts(&h.log()), ["a"]);
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|i| i.body).collect();
    assert!(!bodies.iter().any(|body| matches!(body, ItemBody::Notice { .. })), "{bodies:?}");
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
    assert_eq!(items.last().unwrap().body, ItemBody::notice("Stopped because Kapelle quit."));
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

#[test]
fn what_an_unclean_end_left_running_is_brought_to_rest() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.stop();
    // As a crash or a logout mid-turn leaves it: a reply still arriving, a tool still running, a question still asked.
    {
        let store = Store::open(&h.database()).unwrap();
        let item = |body: ItemBody| Item { id: Id::new(), thread: t, parent: None, created_at: 5, updated_at: 5, body };
        store.append_item(&item(ItemBody::AssistantMessage { text: "half a rep".into(), streaming: true })).unwrap();
        store
            .append_item(&item(ItemBody::ToolCall {
                tool: ToolKind::Command,
                title: "sleep 60".into(),
                input: String::new(),
                output: String::new(),
                status: kapelle_core::model::ToolStatus::Running,
                added: None,
                removed: None,
            }))
            .unwrap();
        store
            .append_item(&item(ItemBody::Question {
                request: "r".into(),
                questions: vec![],
                state: kapelle_core::model::RequestState::Pending,
                answers: Default::default(),
            }))
            .unwrap();
    }
    h.restart();
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|i| i.body).collect();
    assert_eq!(bodies[2], ItemBody::AssistantMessage { text: "half a rep".into(), streaming: false });
    assert!(matches!(bodies[3], ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Failed, .. }), "{bodies:?}");
    assert!(matches!(bodies[4], ItemBody::Question { state: kapelle_core::model::RequestState::Cancelled, .. }), "{bodies:?}");
    assert_eq!(bodies[5], ItemBody::notice("Kapelle ended while this was running."));
    assert_eq!(bodies.len(), 6);
    // Once: opening it again changes nothing more.
    assert_eq!(items(&h, t).len(), 6);
    h.stop();
    let stored = Store::open(&h.database()).unwrap().items(t).unwrap();
    assert!(matches!(stored[2].body, ItemBody::AssistantMessage { streaming: false, .. }));
}

#[test]
fn a_session_that_is_replaced_leaves_nothing_looking_busy() {
    let h = Harness::new("background");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "use a subagent"));
    // The first turn is over; its subagent is in the middle of a command.
    h.wait(|e| matches!(e, Event::ItemAdded { item } if item.parent.is_some() && matches!(item.body, ItemBody::ToolCall { .. })));
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.settle(Duration::from_millis(150));
    // Another model: the next message goes to a new process, and the old one's work ends with it.
    let haiku = kapelle_core::model::ModelChoice { provider: "claude".into(), model: "haiku".into(), options: Default::default() };
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "never mind".into(),
        images: Vec::new(),
        files: Vec::new(),
        model: haiku,
        permission_mode: kapelle_core::model::PermissionMode::FullAccess,
        profile: None,
    });
    h.wait(|e| matches!(e, Event::ItemAdded { item } if item.body == ItemBody::UserMessage { text: "never mind".into() }));
    let before: Vec<Item> = h
        .history()
        .into_iter()
        .filter_map(|e| match e {
            Event::ItemChanged { item } if item.parent.is_some() => Some(item),
            _ => None,
        })
        .collect();
    // The subagent's command was told to stop being "running".
    assert!(
        before.iter().any(|i| matches!(i.body, ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Failed, .. })),
        "{before:#?}"
    );
}
