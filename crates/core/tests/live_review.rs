//! "Review edits" with the real Claude Code, through the whole service: that it asks when it is
//! told to, lands what the user made of an edit, and builds on it. What the stand-in agent's
//! scenarios take for granted. A few cents on Haiku, so it only runs when asked:
//!
//!   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live_review:: -- --ignored --nocapture

use crate::common;

use std::time::{Duration, Instant};

use common::*;
use kapelle_core::model::{ApprovalState, EditAsked, Id, Item, ItemBody, ModelChoice, PermissionMode, ThreadState, ToolKind};
use kapelle_core::protocol::{Command, EditAnswer, Event};

pub const NOTES: &str = "one\ntwo\nthree\n";
/// For a step of a turn: the real thing takes its time.
const STEP: Duration = Duration::from_secs(90);

/// A thread of the real Claude's, with `files` in its project and the toggle as `on` says; `None`
/// unless live tests were asked for.
fn live(files: &[(&str, &str)], on: bool, text: &str) -> Option<(Harness, Id)> {
    live_with("claude".into(), files, on, text)
}

fn live_with(program: std::path::PathBuf, files: &[(&str, &str)], on: bool, text: &str) -> Option<(Harness, Id)> {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return None;
    }
    let h = Harness::with_program("turn", program);
    for (name, text) in files {
        std::fs::create_dir_all(h.project_dir().join(name).parent().unwrap()).unwrap();
        std::fs::write(h.project_dir().join(name), text).unwrap();
    }
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.reviews_edits && !p.models.is_empty())));
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    if on {
        h.send(Command::SetReviewEdits { thread: t, on: true });
    }
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: text.into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    Some((h, t))
}

fn until<T>(h: &Harness, t: Id, what: &str, found: impl Fn(&[Item]) -> Option<T>) -> T {
    let deadline = Instant::now() + STEP;
    loop {
        let items = items(h, t);
        if let Some(found) = found(&items) {
            return found;
        }
        if Instant::now() > deadline {
            panic!("never happened: {what}\n{:#?}", items.iter().map(|item| &item.body).collect::<Vec<_>>());
        }
        h.settle(Duration::from_millis(300));
    }
}

/// The edit that waits now: its item, and what is asked. Anything else that asks is a failure.
pub fn waits(h: &Harness, t: Id) -> (Id, EditAsked) {
    until(h, t, "an edit waits", |items| {
        items.iter().find_map(|item| match &item.body {
            ItemBody::Approval { state: ApprovalState::Pending, edit: Some(edit), .. } => Some((item.id, edit.clone())),
            ItemBody::Approval { state: ApprovalState::Pending, edit: None, summary, .. } => panic!("asked on the old card: {summary}"),
            _ => None,
        })
    })
}

/// Waits for the edit of `path`, reads the proposal as the window does, and answers.
pub fn answers(h: &Harness, t: Id, path: &str, answer: EditAnswer) {
    let (item, edit) = waits(h, t);
    assert_eq!((edit.path.as_str(), edit.editable), (path, true));
    h.send(Command::ReadProposal { thread: t, item });
    h.seen_or_wait(|e| matches!(e, Event::Proposal { item: read, .. } if *read == item));
    h.send(Command::AnswerEdit { thread: t, item, answer });
    until(h, t, "it is answered", |items| items.iter().any(|i| i.id == item && !matches!(i.body, ItemBody::Approval { state: ApprovalState::Pending, .. })).then_some(()));
}

fn state(h: &Harness, t: Id) -> ThreadState {
    h.sidebar().1.into_iter().find(|view| view.thread.id == t).expect("the thread is listed").state
}

/// Waits for the turn's end and gives Claude's last words.
pub fn ends(h: &Harness, t: Id) -> String {
    let deadline = Instant::now() + STEP;
    while state(h, t) != ThreadState::Active {
        assert!(Instant::now() < deadline, "the turn didn't end: {:#?}", items(h, t));
        h.settle(Duration::from_millis(300));
    }
    let items = items(h, t);
    assert!(!items.iter().any(|item| matches!(item.body, ItemBody::Error { .. })), "{items:#?}");
    let last = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
        _ => None,
    });
    let last = last.expect("Claude said something");
    eprintln!("Claude: {last}");
    last
}

pub fn text(h: &Harness, name: &str) -> String {
    std::fs::read_to_string(h.project_dir().join(name)).unwrap()
}

/// The user's version `text` of the file as `before`.
pub fn typed(before: &str, text: &str) -> EditAnswer {
    EditAnswer::Text { text: text.into(), before: before.into() }
}

fn asked(h: &Harness, t: Id) -> usize {
    items(h, t).iter().filter(|item| matches!(item.body, ItemBody::Approval { .. })).count()
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn each_answer_lands_as_it_says() {
    let files = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"].map(|name| (name, NOTES));
    let ask = "Run `ls` with Bash. Then, with the Edit tool and one edit at a time, change the line `two` to `2` in a.txt, b.txt, c.txt, d.txt and e.txt, in that order. \
               If one is rejected, do as the rejection says and go on. At the end say what the second line of each file is now.";
    let Some((h, t)) = live(&files, true, ask) else { return };
    answers(&h, t, "a.txt", EditAnswer::Accept);
    answers(&h, t, "b.txt", typed(NOTES, "zero\none\nmine\nthree\nfour\n"));
    answers(&h, t, "c.txt", EditAnswer::Reject { why: "Leave c.txt as it is.".into() });
    answers(&h, t, "d.txt", EditAnswer::AcceptRest);
    ends(&h, t);
    assert_eq!(asked(&h, t), 4, "e.txt's landed unasked, and Bash never asked");
    let now = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"].map(|name| text(&h, name));
    assert_eq!(now, ["one\n2\nthree\n", "zero\none\nmine\nthree\nfour\n", NOTES, "one\n2\nthree\n", "one\n2\nthree\n"], "and Claude put none back");
    // The row of the changed one shows what landed.
    let row = items(&h, t).into_iter().find_map(|item| match item.body {
        ItemBody::ToolCall { tool: ToolKind::FileChange, title, input, .. } if title.ends_with("b.txt") => Some(input),
        _ => None,
    });
    let row = row.expect("b.txt's row");
    assert!(row.contains("landed") && row.contains("+mine") && row.contains("+zero"), "{row}");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn the_toggle_works_in_the_middle_of_a_turn() {
    let files = ["a.txt", "b.txt", "c.txt"].map(|name| (name, NOTES));
    let ask = "Do these one at a time, in this order: 1. with the Edit tool change `two` to `2` in a.txt. 2. Run `sleep 6` with Bash, in the foreground. 3. The same edit in b.txt. 4. Run `sleep 6` with Bash again. 5. The same edit in c.txt.";
    let Some((h, t)) = live(&files, false, ask) else { return };
    eventually_within("a.txt's lands unasked", STEP, || text(&h, "a.txt") != NOTES);
    h.send(Command::SetReviewEdits { thread: t, on: true });
    let (item, edit) = waits(&h, t);
    assert_eq!(edit.path, "b.txt");
    h.send(Command::SetReviewEdits { thread: t, on: false });
    h.settle(Duration::from_secs(1));
    assert_eq!(text(&h, "b.txt"), NOTES, "that one still waits");
    h.send(Command::AnswerEdit { thread: t, item, answer: EditAnswer::Accept });
    ends(&h, t);
    assert_eq!(asked(&h, t), 1);
    assert_eq!(["a.txt", "b.txt", "c.txt"].map(|name| text(&h, name)), ["one\n2\nthree\n"; 3]);
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn edit_with_crlf() {
    let Some((h, t)) = live(&[("a.txt", "one\r\ntwo\r\nthree\r\n")], true, "With the Edit tool change `two` to `2` in a.txt.") else { return };
    answers(&h, t, "a.txt", typed(NOTES, "one\nmine\nthree\nfour\n"));
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "one\r\nmine\r\nthree\r\nfour\r\n");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn write_with_crlf() {
    let ask = "Read a.txt. Then replace the whole file with the Write tool (not Edit): the same three lines, with `two` changed to `2`.";
    let Some((h, t)) = live(&[("a.txt", "one\r\ntwo\r\nthree\r\n")], true, ask) else { return };
    answers(&h, t, "a.txt", typed(NOTES, "one\nmine\nthree\nfour\n"));
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "one\r\nmine\r\nthree\r\nfour\r\n");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_new_file_and_an_emptied_one() {
    let ask = "Two steps. 1. Make a new file sub/new.txt with the Write tool, holding the one line `hello`. 2. With one Edit in a.txt, change `two` to `2`. Don't do anything else, whatever comes of them.";
    let Some((h, t)) = live(&[("a.txt", NOTES)], true, ask) else { return };
    answers(&h, t, "sub/new.txt", typed("", "mine, with no line break at its end"));
    answers(&h, t, "a.txt", typed(NOTES, ""));
    ends(&h, t);
    assert_eq!((text(&h, "sub/new.txt").as_str(), text(&h, "a.txt").as_str()), ("mine, with no line break at its end", ""));
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_subagents_edit_waits_too() {
    let ask = "Start one general-purpose subagent with the Agent tool, in the foreground, and have it change `two` to `2` in a.txt of this folder with the Edit tool. Don't edit anything yourself.";
    let Some((h, t)) = live(&[("a.txt", NOTES)], true, ask) else { return };
    answers(&h, t, "a.txt", typed(NOTES, "one\nmine\nthree\n"));
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "one\nmine\nthree\n");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_file_changed_while_its_edit_waits() {
    let theirs = "zero\none\ntwo\nthree\n";
    let ask = "With one Edit in a.txt, change `two` to `2`. Don't do anything else, whatever comes of it.";
    let Some((h, t)) = live(&[("a.txt", NOTES)], true, ask) else { return };
    let (item, _) = waits(&h, t);
    std::fs::write(h.project_dir().join("a.txt"), theirs).unwrap();
    h.send(Command::AnswerEdit { thread: t, item, answer: typed(NOTES, "one\nmine\nthree\n") });
    h.wait(|e| matches!(e, Event::Proposal { stale: true, .. }));
    assert_eq!(text(&h, "a.txt"), theirs, "not written over");
    // Made from the file as it is now, it lands, though Claude never read that.
    h.send(Command::AnswerEdit { thread: t, item, answer: typed(theirs, "zero\none\nmine\nthree\n") });
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "zero\none\nmine\nthree\n");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_write_accepted_over_a_changed_file_is_refused_by_claude_code() {
    let ask = "Read a.txt. Then with one Write call (not Edit) replace the whole file with the lines one, 2, three. Whatever comes of it, don't try again: stop.";
    let Some((h, t)) = live(&[("a.txt", NOTES)], true, ask) else { return };
    let (item, _) = waits(&h, t);
    std::fs::write(h.project_dir().join("a.txt"), "theirs\n").unwrap();
    h.send(Command::AnswerEdit { thread: t, item, answer: EditAnswer::Accept });
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "theirs\n");
}

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn the_users_own_rules_dont_let_an_edit_by_nor_are_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("claude-with-a-rule");
    // As a rule to allow edits in the user's settings.
    std::fs::write(&program, "#!/bin/sh\nexec claude \"$@\" --allowedTools Edit,Write\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let rules = r#"{"permissions": {"ask": ["Bash(whoami)", "Bash(whoami:*)"]}}"#;
    let ask = "First, with one Edit in a.txt, change `two` to `2`. Then run `whoami` with Bash, once. Don't do anything else, whatever comes of them.";
    let Some((h, t)) = live_with(program, &[("a.txt", NOTES), (".claude/settings.json", rules)], true, ask) else { return };
    answers(&h, t, "a.txt", EditAnswer::Accept);
    let asked = until(&h, t, "the command asks", |items| {
        items.iter().find_map(|item| match &item.body {
            ItemBody::Approval { state: ApprovalState::Pending, edit: None, tool, .. } => Some((item.id, tool.clone())),
            _ => None,
        })
    });
    assert_eq!(asked.1, "Bash");
    h.send(Command::AnswerApproval { thread: t, item: asked.0, allow: false });
    ends(&h, t);
    assert_eq!(text(&h, "a.txt"), "one\n2\nthree\n");
}
