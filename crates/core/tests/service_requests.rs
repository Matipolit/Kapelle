//! Answering an agent in the chat, a thread's options, and its title.

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::model::{
    ApprovalState, Id, Item, ItemBody, ModelChoice, PermissionMode, RequestState, ThreadState, TitleSource,
};
use kapelle_core::protocol::{Command, Event, ThreadView};

/// A thread on `scenario` whose agent has just asked something: the thread and the item that asks.
fn asked(h: &Harness) -> (Id, Item) {
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "ask me"));
    let added = h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Question { .. } | ItemBody::Approval { .. })));
    let Event::ItemAdded { item } = added else { unreachable!() };
    let view = h.wait_thread(t, |v| v.needs_user);
    assert_eq!(view.state, ThreadState::Working);
    (t, item)
}

fn changed(h: &Harness, item: Id) -> ItemBody {
    match h.wait(|e| matches!(e, Event::ItemChanged { item: changed } if changed.id == item)) {
        Event::ItemChanged { item } => item.body,
        _ => unreachable!(),
    }
}

/// What the fake was sent in answer to its request.
fn reply(h: &Harness) -> serde_json::Value {
    stdin_lines(&h.log()).into_iter().find(|line| line["type"] == "control_response").expect("a reply")["response"]["response"].clone()
}

fn titled(h: &Harness, thread: Id, title: &str) -> ThreadView {
    h.wait_thread(thread, |v| v.thread.title == title)
}

fn one_off_argvs(h: &Harness) -> Vec<Vec<String>> {
    argvs(&h.log()).into_iter().filter(|argv| has_pair(argv, "--output-format", "json")).collect()
}

#[test]
fn a_question_is_answered_in_the_chat() {
    let h = Harness::new("question");
    let (t, item) = asked(&h);
    let ItemBody::Question { questions, state: RequestState::Pending, .. } = &item.body else { panic!("{item:?}") };
    let answers = [(questions[0].question.clone(), vec!["Tea".to_string(), "Water".to_string()])];
    h.send(Command::AnswerQuestion { thread: t, item: item.id, answers: answers.clone().into() });
    let body = changed(&h, item.id);
    assert!(matches!(&body, ItemBody::Question { state: RequestState::Answered, answers: given, .. } if *given == answers.clone().into()), "{body:?}");
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(!view.needs_user);
    let sent = reply(&h);
    assert_eq!(sent["behavior"], "allow");
    assert_eq!(sent["updatedInput"]["answers"][&questions[0].question], "Tea, Water");
}

#[test]
fn an_approval_is_allowed_or_denied() {
    for allow in [true, false] {
        let h = Harness::new("approval");
        let (t, item) = asked(&h);
        assert!(matches!(&item.body, ItemBody::Approval { tool, state: ApprovalState::Pending, .. } if tool == "Bash"));
        h.send(Command::AnswerApproval { thread: t, item: item.id, allow });
        let body = changed(&h, item.id);
        let wanted = if allow { ApprovalState::Allowed } else { ApprovalState::Denied };
        assert!(matches!(&body, ItemBody::Approval { state, .. } if *state == wanted), "{body:?}");
        h.wait_thread(t, |v| v.state == ThreadState::Active && !v.needs_user);
        let sent = reply(&h);
        if allow {
            assert_eq!((sent["behavior"].as_str(), sent["updatedInput"]["command"].as_str()), (Some("allow"), Some("echo kapelle-probe > probe.txt")));
        } else {
            assert_eq!((sent["behavior"].as_str(), sent["message"].as_str()), (Some("deny"), Some("The user said no.")));
        }
    }
}

#[test]
fn stopping_cancels_a_pending_question() {
    let h = Harness::new("question");
    let (t, item) = asked(&h);
    h.send(Command::Stop { thread: t });
    // The fake ignores the interrupt here; the agent is ended for it.
    assert!(matches!(changed(&h, item.id), ItemBody::Question { state: RequestState::Cancelled, .. }));
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(!view.needs_user);
}

#[test]
fn answering_twice_or_the_wrong_item_does_nothing() {
    let h = Harness::new("question");
    let (t, item) = asked(&h);
    let ItemBody::Question { questions, .. } = &item.body else { unreachable!() };
    let answer = |choice: &str| Command::AnswerQuestion {
        thread: t,
        item: item.id,
        answers: [(questions[0].question.clone(), vec![choice.to_string()])].into(),
    };
    // Not an item at all, the wrong kind of answer, another thread.
    h.send(Command::AnswerQuestion { thread: t, item: Id::new(), answers: Default::default() });
    h.send(Command::AnswerApproval { thread: t, item: item.id, allow: true });
    h.send(Command::AnswerQuestion { thread: Id::new(), item: item.id, answers: Default::default() });
    h.send(answer("Tea"));
    h.send(answer("Coffee"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let replies: Vec<_> = stdin_lines(&h.log()).into_iter().filter(|line| line["type"] == "control_response").collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["response"]["response"]["updatedInput"]["answers"][&questions[0].question], "Tea");
}

fn haiku() -> ModelChoice {
    ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() }
}

#[test]
fn new_options_restart_the_session_on_the_next_message() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    let session = h.wait_thread(t, |v| v.state == ThreadState::Active).thread.session.unwrap();
    h.send(Command::SetThreadOptions { thread: t, model: haiku(), permission_mode: PermissionMode::AcceptEdits });
    let view = h.wait_thread(t, |v| v.thread.model == haiku());
    assert_eq!(view.thread.permission_mode, PermissionMode::AcceptEdits);
    // Nothing happens until there is something to send.
    h.settle(Duration::from_millis(100));
    assert_eq!(session_argvs(&h.log()).len(), 1);
    h.send(Command::Send { thread: t, project: h.project(), text: "b".into(), images: Vec::new(), files: Vec::new(), model: haiku(), permission_mode: PermissionMode::AcceptEdits, profile: None });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 2);
    for (flag, value) in [("--model", "haiku"), ("--effort", "low"), ("--permission-mode", "acceptEdits"), ("--resume", session.as_str())] {
        assert!(has_pair(&argvs[1], flag, value), "{flag} {value} in {:?}", argvs[1]);
    }
    // Resumed: it has the conversation, so no history goes with the message.
    assert_eq!(user_texts(&h.log()), ["a", "b"]);
    eventually("the first process was closed", || closed_sessions(&h.log()) >= 1);
}

#[test]
fn the_same_options_do_not_restart() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(Command::SetThreadOptions { thread: t, model: default_model(), permission_mode: PermissionMode::FullAccess });
    h.send(send(t, h.project(), "b"));
    h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "two")));
    assert_eq!(session_argvs(&h.log()).len(), 1);
}

#[test]
fn another_provider_takes_the_thread_over() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(h.thread(t).session.is_some());
    let other = ModelChoice { provider: "codex".into(), model: "gpt".into(), options: Default::default() };
    h.send(Command::SetThreadOptions { thread: t, model: other.clone(), permission_mode: PermissionMode::Ask });
    h.send(Command::RenameThread { thread: t, title: "after".into() });
    let view = titled(&h, t, "after");
    assert_eq!((view.thread.provider.as_str(), view.thread.model, view.thread.permission_mode), ("codex", other, PermissionMode::Ask));
    // Claude's conversation is left; the next agent starts its own.
    assert_eq!((view.thread.session, view.thread.switched.len()), (None, 1));
    assert_eq!(view.thread.switched[0].from, "claude");
}

#[test]
fn a_new_thread_gets_a_generated_title() {
    let h = Harness::new("oneoff");
    let t = Id::new();
    h.send(send(t, h.project(), "the member list jumps\nwhen I scroll"));
    let first = h.wait_thread(t, |_| true);
    assert_eq!((first.thread.title.as_str(), first.thread.title_source), ("the member list jumps", TitleSource::FirstLine));
    let view = titled(&h, t, "Member list jumps");
    assert_eq!(view.thread.title_source, TitleSource::Generated);
    let runs = one_off_argvs(&h);
    assert_eq!(runs.len(), 1);
    assert!(has_pair(&runs[0], "--model", "haiku"));
    let prompt = runs[0].iter().position(|arg| arg == "--system-prompt").map(|at| runs[0][at + 1].as_str()).unwrap();
    assert!(prompt.contains("don't answer it") && prompt.contains("at most 60 characters"), "{prompt}");
    // The message is set apart from the task, so that it is named, not answered.
    let sent: Vec<String> = read_log(&h.log()).iter().filter_map(|e| e["stdin_text"].as_str().map(String::from)).collect();
    assert_eq!(sent[..4], ["<conversation>", "User: the member list jumps", "when I scroll", "</conversation>"]);
    assert!(sent.last().unwrap().starts_with("Write the title of the conversation above"), "{sent:?}");
    // A second message doesn't ask again.
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(send(t, h.project(), "more"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(one_off_argvs(&h).len(), 1);
}

#[test]
fn a_hand_edited_title_is_not_replaced() {
    let h = Harness::new("title_slow");
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    h.wait_thread(t, |_| true);
    h.send(Command::RenameThread { thread: t, title: "  Mine  ".into() });
    let view = titled(&h, t, "Mine");
    assert_eq!(view.thread.title_source, TitleSource::Manual);
    // The title run ends 400 ms after it began, and changes nothing.
    h.settle(Duration::from_millis(700));
    assert_eq!(h.sidebar().1[0].thread.title, "Mine");
    // An empty name is no name.
    h.send(Command::RenameThread { thread: t, title: "   ".into() });
    h.send(Command::Settle { thread: t });
    assert_eq!(h.wait_thread(t, |v| v.state == ThreadState::Settled).thread.title, "Mine");
}

#[test]
fn regenerate_replaces_even_a_hand_edited_title() {
    let h = Harness::new("oneoff");
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    titled(&h, t, "Member list jumps");
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(Command::RenameThread { thread: t, title: "Mine".into() });
    titled(&h, t, "Mine");
    h.send(Command::RegenerateTitle { thread: t });
    let view = titled(&h, t, "Member list jumps");
    assert_eq!(view.thread.title_source, TitleSource::Generated);
    // This time the model was given the conversation.
    let sent: Vec<String> = read_log(&h.log()).iter().filter_map(|e| e["stdin_text"].as_str().map(String::from)).collect();
    assert!(sent.contains(&"User: hello".to_string()) && sent.contains(&"Assistant: one".to_string()), "{sent:?}");
}

#[test]
fn a_useless_title_answer_changes_nothing() {
    let h = Harness::new("title_bad");
    let t = Id::new();
    h.send(send(t, h.project(), "hello there"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.settle(Duration::from_millis(200));
    let view = &h.sidebar().1[0];
    assert_eq!((view.thread.title.as_str(), view.thread.title_source), ("hello there", TitleSource::FirstLine));
    assert_eq!(one_off_argvs(&h).len(), 1);
}

#[test]
fn titles_can_be_turned_off() {
    let mut h = Harness::new("oneoff");
    h.send(Command::SetTitleModel { model: None });
    let Event::Settings { settings } = h.wait(|e| matches!(e, Event::Settings { settings } if settings.title_model.is_none())) else { unreachable!() };
    assert_eq!(settings.default_model, default_model());
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.settle(Duration::from_millis(200));
    assert!(one_off_argvs(&h).is_empty());
    assert_eq!(h.sidebar().1[0].thread.title, "hello");
    // It is a setting: it is still off after a restart.
    h.restart();
    assert!(matches!(h.wait(|e| matches!(e, Event::Settings { .. })), Event::Settings { settings } if settings.title_model.is_none()));
    // And can be turned on again, with another model.
    h.send(Command::SetTitleModel { model: Some(haiku()) });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.title_model == Some(haiku())));
}

#[test]
fn the_default_model_is_set_and_kept() {
    let mut h = Harness::with_codex("turn", "service");
    let codex = ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: [("effort".into(), "high".into())].into() };
    h.send(Command::SetDefaultModel { model: codex.clone() });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.default_model == codex));
    h.restart();
    assert!(matches!(h.wait(|e| matches!(e, Event::Settings { .. })), Event::Settings { settings } if settings.default_model == codex));
}

#[test]
fn a_default_mode_the_agent_lacks_is_said_as_the_one_it_works_in() {
    let config = serde_json::json!({ "defaultPermissionMode": "acceptEdits" });
    let h = Harness::with_config_and_codex("turn", config, kapelle_core::service::ssh_dialer(), "service");
    h.seen_or_wait(|e| matches!(e, Event::Settings { settings } if settings.default_permission_mode == PermissionMode::AcceptEdits));
    // Codex has no Accept edits.
    h.send(Command::SetDefaultModel { model: ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: Default::default() } });
    let Event::Settings { settings } = h.wait(|e| matches!(e, Event::Settings { settings } if settings.default_model.provider == "codex")) else { unreachable!() };
    assert_eq!(settings.default_permission_mode, PermissionMode::Ask);
    // What was set is kept, for when the default is an agent that has it.
    h.send(Command::SetDefaultModel { model: default_model() });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.default_model == default_model() && settings.default_permission_mode == PermissionMode::AcceptEdits));
}
