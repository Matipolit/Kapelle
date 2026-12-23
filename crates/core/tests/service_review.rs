//! "Review edits": Claude's edits of the project's files wait for the user, who may change them;
//! the rest runs as its permission mode has it.

use crate::common;

use std::time::Duration;

use common::*;
use common::mcp::{connect, idle_thread_in};
use kapelle_core::local::{self, Hello, Message};
use kapelle_core::model::{ApprovalState, EditAsked, Id, Item, ItemBody, ModelChoice, PermissionMode};
use kapelle_core::protocol::{Command, EditAnswer, Event, ProposalBody};
use serde_json::{Value, json};

const NOTES: &str = "one\ntwo\nthree\n";

/// A service on `scenario`, `notes.txt` in its project, and a thread not begun yet with the toggle
/// on.
fn reviewed(scenario: &str) -> (Harness, Id) {
    let h = Harness::new(scenario);
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    (h, t)
}

fn go(h: &Harness, t: Id, text: &str, mode: PermissionMode) {
    let Command::Send { thread, project, text, images, files, model, profile, .. } = send(t, h.project(), text) else { unreachable!() };
    h.send(Command::Send { thread, project, text, images, files, model, permission_mode: mode, profile });
}

/// The next item that asks, after those in `seen`.
fn asks(h: &Harness, seen: &mut Vec<Id>) -> Item {
    let known = seen.clone();
    let event = h.seen_or_wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. }) && !known.contains(&item.id)));
    let Event::ItemAdded { item } = event else { unreachable!() };
    seen.push(item.id);
    item
}

fn edit_of(item: &Item) -> &EditAsked {
    match &item.body {
        ItemBody::Approval { edit: Some(edit), .. } => edit,
        other => panic!("not an edit under review: {other:?}"),
    }
}

fn now(h: &Harness, t: Id, item: Id) -> (ApprovalState, EditAsked) {
    let item = items(h, t).into_iter().find(|known| known.id == item).unwrap();
    let ItemBody::Approval { state, edit: Some(edit), .. } = item.body else { panic!("{item:?}") };
    (state, edit)
}

/// What the agent was answered on the call `call`.
fn reply(h: &Harness, call: &str) -> Option<Value> {
    let id = format!("r-{call}");
    stdin_lines(&h.log()).into_iter().find(|line| line["response"]["request_id"] == id.as_str()).map(|line| line["response"]["response"].clone())
}

fn answered(h: &Harness, call: &str) -> Value {
    eventually(&format!("{call} is answered"), || reply(h, call).is_some());
    reply(h, call).unwrap()
}

fn modes(h: &Harness) -> Vec<String> {
    stdin_lines(&h.log()).iter().filter_map(|line| line["request"]["mode"].as_str().map(str::to_string)).collect()
}

fn answer(h: &Harness, t: Id, item: &Item, answer: EditAnswer) {
    h.send(Command::AnswerEdit { thread: t, item: item.id, answer });
}

fn approvals(h: &Harness, t: Id) -> usize {
    items(h, t).iter().filter(|item| matches!(item.body, ItemBody::Approval { .. })).count()
}

fn at_rest(h: &Harness, t: Id) {
    h.wait_thread(t, |view| view.state == kapelle_core::model::ThreadState::Active && !view.needs_user);
}

#[test]
fn only_edits_in_the_folder_wait_in_full_access() {
    let (h, t) = reviewed("review_mixed");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    // What Claude Code asks whatever the mode is asked as ever.
    let guarded = asks(&h, &mut seen);
    assert!(matches!(&guarded.body, ItemBody::Approval { tool, edit: None, .. } if tool == "Bash"), "{guarded:?}");
    for call in ["bash", "read", "away"] {
        assert_eq!(answered(&h, call)["behavior"], "allow", "{call} ran unasked");
    }
    h.send(Command::AnswerApproval { thread: t, item: guarded.id, allow: false });
    let item = asks(&h, &mut seen);
    let edit = edit_of(&item);
    assert_eq!((edit.path.as_str(), edit.diff.as_str(), edit.added, edit.removed, edit.editable, edit.changed), ("notes.txt", " one\n-two\n+2\n three", 1, 1, true, false));
    assert!(h.wait_thread(t, |view| view.needs_user).needs_user);
    assert_eq!(reply(&h, "in"), None);
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(answered(&h, "in")["updatedInput"]["new_string"], "2", "as it was asked");
    at_rest(&h, t);
    assert_eq!(now(&h, t, item.id).0, ApprovalState::Allowed);
}

#[test]
fn where_a_file_really_is_decides() {
    let (h, t) = reviewed("review_linked");
    let link = h.project_dir().parent().unwrap().join("link");
    std::os::unix::fs::symlink(h.project_dir(), &link).unwrap();
    go(&h, t, link.to_str().unwrap(), PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    assert_eq!(reply(&h, "l1"), None, "through a link into the folder, it waits");
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(answered(&h, "l2")["behavior"], "allow", "beside the folder, it doesn't");
    at_rest(&h, t);
    assert_eq!(approvals(&h, t), 1);
    // In a folder not made yet.
    let (h, t) = reviewed("review_write");
    go(&h, t, "go", PermissionMode::FullAccess);
    let edit = asks(&h, &mut Vec::new());
    assert_eq!((edit_of(&edit).path.as_str(), edit_of(&edit).diff.as_str()), ("src/new/a.txt", "+new"));
}

#[test]
fn off_nothing_is_told_and_what_asks_is_as_ever() {
    let h = Harness::new("review_one");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    go(&h, t, "go", PermissionMode::Ask);
    let item = asks(&h, &mut Vec::new());
    assert!(matches!(item.body, ItemBody::Approval { edit: None, .. }), "{item:?}");
    assert!(modes(&h).is_empty());
}

#[test]
fn in_the_other_modes_edits_have_the_card_too() {
    for (mode, told) in [(PermissionMode::AcceptEdits, vec!["default"]), (PermissionMode::Ask, vec![])] {
        let (h, t) = reviewed("review_mixed");
        go(&h, t, "go", mode);
        let mut seen = Vec::new();
        // Nothing is let run that its mode asks about.
        for call in ["bash", "read", "away", "guarded"] {
            let item = asks(&h, &mut seen);
            assert!(matches!(item.body, ItemBody::Approval { edit: None, .. }), "{call}: {item:?}");
            h.send(Command::AnswerApproval { thread: t, item: item.id, allow: true });
        }
        edit_of(&asks(&h, &mut seen));
        assert_eq!(modes(&h), told);
    }
}

#[test]
fn it_is_turned_on_and_off_in_a_turn() {
    let (h, t) = reviewed("review_two");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    h.send(Command::SetReviewEdits { thread: t, on: false });
    eventually("it is told", || modes(&h) == ["default", "bypassPermissions"]);
    assert_eq!((reply(&h, "e1"), now(&h, t, first.id).0), (None, ApprovalState::Pending), "one that waits goes on waiting");
    answer(&h, t, &first, EditAnswer::Accept);
    // Asked before Claude Code heard of it: it runs.
    assert_eq!(answered(&h, "e2")["behavior"], "allow");
    at_rest(&h, t);
    h.send(Command::SetReviewEdits { thread: t, on: true });
    eventually("it is told again", || modes(&h).len() == 3);
    go(&h, t, "more", PermissionMode::FullAccess);
    asks(&h, &mut seen);
    assert_eq!(session_argvs(&h.log()).len(), 1, "never started again");
}

#[test]
fn a_new_session_reviews_from_its_first_edit() {
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    answer(&h, t, &first, EditAnswer::Accept);
    at_rest(&h, t);
    // Another model: another process.
    let Command::Send { thread, project, images, files, model, permission_mode, profile, .. } = send(t, h.project(), "") else { unreachable!() };
    h.send(Command::Send { thread, project, text: "again".into(), images, files, model: ModelChoice { model: "haiku".into(), ..model }, permission_mode, profile });
    edit_of(&asks(&h, &mut seen));
    assert_eq!((session_argvs(&h.log()).len(), modes(&h)), (2, vec!["default".to_string(); 2]));
}

#[test]
fn the_rest_of_the_turn_lands() {
    let (h, t) = reviewed("review_two");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    answer(&h, t, &first, EditAnswer::AcceptRest);
    assert_eq!(answered(&h, "e1")["behavior"], "allow");
    assert_eq!(answered(&h, "e2")["behavior"], "allow", "unasked");
    at_rest(&h, t);
    assert_eq!(approvals(&h, t), 1);
    assert!(h.thread(t).review_edits, "the toggle stays on");
    go(&h, t, "more", PermissionMode::FullAccess);
    asks(&h, &mut seen);
    assert_eq!(reply(&h, "e3"), None, "the next turn's wait again");
}

#[test]
fn a_message_that_waited_its_turn_ends_the_rest() {
    let (h, t) = reviewed("review_two");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    go(&h, t, "more", PermissionMode::FullAccess);
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.len() == 1));
    answer(&h, t, &first, EditAnswer::AcceptRest);
    assert_eq!(answered(&h, "e2")["behavior"], "allow", "of the turn it was said in");
    asks(&h, &mut seen);
    assert_eq!(reply(&h, "e3"), None, "the queued message's turn waits again");
}

#[test]
fn another_agent_picked_in_a_turn_leaves_this_ones_edits_waiting() {
    let h = Harness::with_codex("review_two", "service");
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    let codex = ModelChoice { provider: "codex".into(), model: "gpt-6.2-sol".into(), options: Default::default() };
    h.send(Command::SetThreadOptions { thread: t, model: codex, permission_mode: PermissionMode::FullAccess });
    // Nor can it hand its work to one whose edits wouldn't wait.
    let handed = connect(&h, t).request(7, "tools/call", json!({ "name": "delegate_task", "arguments": { "title": "Tidy", "task": "Tidy it.", "agent": "codex" } }));
    assert_eq!(handed["result"]["isError"], true, "{handed}");
    answer(&h, t, &first, EditAnswer::Accept);
    edit_of(&asks(&h, &mut seen));
    assert_eq!(reply(&h, "e2"), None, "it is Claude that is at work still");
}

#[test]
fn the_rest_covers_a_subagent_still_at_work_after_the_turns_end() {
    let (h, t) = reviewed("review_subagent");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    assert!(first.parent.is_some(), "a subagent's");
    answer(&h, t, &first, EditAnswer::AcceptRest);
    assert_eq!(answered(&h, "e2")["behavior"], "allow", "the main turn is over, the subagent isn't");
    at_rest(&h, t);
    go(&h, t, "more", PermissionMode::FullAccess);
    asks(&h, &mut seen);
    assert_eq!(reply(&h, "e3"), None);
}

#[test]
fn stopped_while_it_waits() {
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    h.send(Command::Stop { thread: t });
    eventually("it is cancelled", || now(&h, t, first.id).0 == ApprovalState::Cancelled);
    answer(&h, t, &first, EditAnswer::Accept);
    go(&h, t, "again", PermissionMode::FullAccess);
    edit_of(&asks(&h, &mut seen));
    assert_eq!(now(&h, t, first.id).0, ApprovalState::Cancelled, "an answer to what no longer waits does nothing");
}

#[test]
fn a_rejection_says_why() {
    for (why, message) in [("", "The user rejected this change."), (" use a constant ", "The user rejected this change, and says: use a constant")] {
        let (h, t) = reviewed("review_one");
        go(&h, t, "go", PermissionMode::FullAccess);
        let item = asks(&h, &mut Vec::new());
        answer(&h, t, &item, EditAnswer::Reject { why: why.into() });
        assert_eq!(answered(&h, "e1"), json!({ "behavior": "deny", "message": message }));
        at_rest(&h, t);
        assert_eq!(now(&h, t, item.id).0, ApprovalState::Denied);
    }
}

#[test]
fn a_refused_mode_turns_it_off() {
    let (h, t) = reviewed("review_refused");
    go(&h, t, "go", PermissionMode::FullAccess);
    eventually("it says why", || items(&h, t).iter().any(|item| matches!(&item.body, ItemBody::Error { message } if message.contains("no such mode"))));
    assert!(!h.thread(t).review_edits);
}

#[test]
fn a_mode_it_wont_go_back_to_is_said_as_that() {
    let (h, t) = reviewed("review_refused_off");
    go(&h, t, "go", PermissionMode::FullAccess);
    at_rest(&h, t);
    h.send(Command::SetReviewEdits { thread: t, on: false });
    eventually("it says why", || items(&h, t).iter().any(|item| matches!(&item.body, ItemBody::Error { message } if message == "The agent goes on asking, though Review edits is off (no such mode).")));
}

#[test]
fn a_task_takes_the_toggle_or_is_refused() {
    let h = Harness::with_codex("turn", "service");
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().filter(|p| !p.models.is_empty()).count() == 2));
    let parent = idle_thread_in(&h, h.project());
    h.send(Command::SetReviewEdits { thread: parent, on: true });
    h.wait_thread(parent, |view| view.thread.review_edits);
    let mut client = connect(&h, parent);
    let mut delegate = |agent: &str| client.request(7, "tools/call", json!({ "name": "delegate_task", "arguments": { "title": "Tidy", "task": "Tidy it.", "agent": agent } }))["result"].clone();
    let threads = h.sidebar().1.len();
    let refused = delegate("codex");
    assert_eq!(refused["isError"], true);
    let words = refused["content"][0]["text"].as_str().unwrap();
    assert!(words.starts_with("The user is reviewing the edits made in this thread, and Codex's can't be reviewed.") && words.contains("claude"), "{words}");
    assert_eq!(h.sidebar().1.len(), threads, "no thread is left");
    assert_ne!(delegate("claude")["isError"], true);
    let task = h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.iter().any(|view| view.thread.task.is_some())));
    let Event::Sidebar { threads, .. } = task else { unreachable!() };
    assert!(threads.iter().find(|view| view.thread.task.is_some()).unwrap().thread.review_edits);
    h.send(Command::SetReviewEdits { thread: parent, on: false });
    h.wait_thread(parent, |view| !view.thread.review_edits);
    assert_ne!(delegate("codex")["isError"], true, "off, it runs");
}

#[test]
fn it_is_only_turned_on_where_it_works() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    let model = ModelChoice { provider: "codex".into(), model: "gpt-6.2-sol".into(), options: Default::default() };
    let Command::Send { thread, project, text, images, files, permission_mode, profile, .. } = send(t, h.project(), "hi") else { unreachable!() };
    h.send(Command::SetReviewEdits { thread: t, on: true });
    h.send(Command::Send { thread, project, text, images, files, model, permission_mode, profile });
    h.wait_thread(t, |_| true);
    h.settle(Duration::from_millis(100));
    assert!(!h.thread(t).review_edits);
}

// The user's version.

/// What the service says an edit would make of the file, the `n`th time it says it.
fn proposal(h: &Harness, t: Id, item: &Item, n: usize) -> (bool, ProposalBody) {
    let said = || h.history().iter().filter_map(|e| match e {
        Event::Proposal { thread, item: about, stale, body } if (*thread, *about) == (t, item.id) => Some((*stale, body.clone())),
        _ => None,
    }).collect::<Vec<_>>();
    if said().len() < n {
        let wanted = item.id;
        for _ in said().len()..n {
            h.wait(|e| matches!(e, Event::Proposal { item, .. } if *item == wanted));
        }
    }
    said()[n - 1].clone()
}

fn text(before: &str, after: &str, first_line: usize) -> ProposalBody {
    ProposalBody::Text { before: before.into(), after: after.into(), first_line }
}

/// The user's version `text`, made from the file as `before`.
fn typed(before: &str, text: &str) -> EditAnswer {
    EditAnswer::Text { text: text.into(), before: before.into() }
}

#[test]
fn what_the_user_typed_lands() {
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert_eq!(proposal(&h, t, &item, 1), (false, text(NOTES, "one\n2\nthree\n", 1)));
    answer(&h, t, &item, typed(NOTES, "one\n2\nthree\nmine\n"));
    let sent = answered(&h, "e1");
    assert_eq!(sent, json!({ "behavior": "allow", "updatedInput": { "file_path": "notes.txt", "old_string": NOTES, "new_string": "one\n2\nthree\nmine\n" } }));
    at_rest(&h, t);
    let (state, edit) = now(&h, t, item.id);
    assert_eq!((state, edit.changed, edit.diff.as_str(), edit.added), (ApprovalState::Allowed, true, " one\n-two\n+2\n three\n+mine", 2));
}

#[test]
fn the_agents_own_text_goes_back_untouched_and_the_files_is_a_rejection() {
    for (text, behavior, state) in [("one\n2\nthree\n", "allow", ApprovalState::Allowed), (NOTES, "deny", ApprovalState::Denied)] {
        let (h, t) = reviewed("review_one");
        go(&h, t, "go", PermissionMode::FullAccess);
        let item = asks(&h, &mut Vec::new());
        // Without having read the proposal first, too.
        answer(&h, t, &item, typed(NOTES, text));
        let sent = answered(&h, "e1");
        assert_eq!(sent["behavior"], behavior);
        if behavior == "allow" {
            assert_eq!(sent["updatedInput"]["old_string"], "two");
        } else {
            assert_eq!(sent["message"], "The user kept the file as it was.");
        }
        at_rest(&h, t);
        let (now, edit) = now(&h, t, item.id);
        assert_eq!((now, edit.changed), (state, false));
    }
}

#[test]
fn a_file_changed_meanwhile_isnt_written_over() {
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    h.send(Command::ReadProposal { thread: t, item: item.id });
    proposal(&h, t, &item, 1);
    let theirs = "zero\none\ntwo\nthree\n";
    std::fs::write(h.project_dir().join("notes.txt"), theirs).unwrap();
    answer(&h, t, &item, typed(NOTES, "one\nmine\nthree\n"));
    assert_eq!(proposal(&h, t, &item, 2), (true, text(theirs, "zero\none\n2\nthree\n", 2)));
    assert_eq!((reply(&h, "e1"), now(&h, t, item.id).0), (None, ApprovalState::Pending));
    // Now made from the file as it is.
    answer(&h, t, &item, typed(theirs, "zero\none\nmine\nthree\n"));
    assert_eq!(answered(&h, "e1")["updatedInput"]["old_string"], theirs);
}

#[test]
fn a_version_made_from_another_file_doesnt_land() {
    // Another window was shown the file since: that doesn't make this one's version newer.
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    let theirs = "zero\none\ntwo\nthree\n";
    std::fs::write(h.project_dir().join("notes.txt"), theirs).unwrap();
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert!(!proposal(&h, t, &item, 1).0);
    answer(&h, t, &item, typed(NOTES, "one\nmine\nthree\n"));
    assert!(proposal(&h, t, &item, 2).0);
    assert_eq!(reply(&h, "e1"), None);
}

#[test]
fn a_write_over_a_file_changed_since_has_no_editor() {
    // Claude Code refuses it, whatever the user makes of it.
    let (h, t) = reviewed("review_write");
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    std::fs::create_dir_all(h.project_dir().join("src/new")).unwrap();
    std::fs::write(h.project_dir().join("src/new/a.txt"), "theirs\n").unwrap();
    for (n, stale) in [(1, true), (2, false)] {
        if stale { answer(&h, t, &item, typed("", "mine\n")) } else { h.send(Command::ReadProposal { thread: t, item: item.id }) }
        let (was, body) = proposal(&h, t, &item, n);
        assert!(was == stale && matches!(&body, ProposalBody::None { why } if why.contains("changed")), "{body:?}");
    }
    assert_eq!(reply(&h, "w1"), None);
}

#[test]
fn what_cant_be_changed_here_says_why() {
    let (h, t) = reviewed("review_one");
    std::fs::write(h.project_dir().join("notes.txt"), b"two \xff").unwrap();
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    assert_eq!((edit_of(&item).editable, edit_of(&item).diff.as_str()), (false, "-two\n+2"));
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert!(matches!(proposal(&h, t, &item, 1).1, ProposalBody::None { why } if why.contains("UTF-8")));
    answer(&h, t, &item, typed("", "x"));
    h.settle(Duration::from_millis(100));
    assert_eq!(reply(&h, "e1"), None);
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(answered(&h, "e1")["behavior"], "allow");
}

#[test]
fn a_proposal_goes_to_the_window_that_asked() {
    let (h, t) = reviewed("review_one");
    go(&h, t, "go", PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let (mut r, mut w) = tokio::net::UnixStream::connect(h.paths().window_socket()).await.unwrap().into_split();
        local::write(&mut w, &Message::Hello(Hello { kapelle: env!("CARGO_PKG_VERSION").into(), env: Default::default(), raise: None })).await.unwrap();
        for command in [Command::OpenThread { thread: t }, Command::ReadProposal { thread: t, item: item.id }] {
            local::write(&mut w, &Message::Command(Box::new(command))).await.unwrap();
        }
        let read = async {
            loop {
                match local::read(&mut r).await.unwrap() {
                    Some(Message::Event(event)) if matches!(*event, Event::Proposal { .. }) => break,
                    Some(_) => {}
                    None => panic!("the service closed the connection"),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), read).await.expect("it is told");
    });
    h.settle(Duration::from_millis(100));
    assert!(!h.has_seen(|e| matches!(e, Event::Proposal { .. })), "the one that didn't ask isn't, though it shows the thread");
}
