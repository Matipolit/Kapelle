//! "Review edits" for the agents that don't ask as Claude Code does: Codex, whose patches are taken
//! file by file; Antigravity, whose hook asks; and any agent of a project that runs through a
//! machine, whose edits are calls of Kapelle's own tools.

use crate::common;
use crate::machine_common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::service_review::{NOTES, answer, asks, edit_of, now, proposal, text, typed};
use common::mcp::{Client, connect};
use common::*;
use kapelle_core::model::{ApprovalState, Id, Item, ItemBody, ModelChoice, PermissionMode, ThreadState, ToolStatus};
use kapelle_core::protocol::{Command, EditAnswer, Event, ProposalBody};
use machine_common::{MACHINE, Pc};
use serde_json::{Value, json};

fn model(provider: &str) -> ModelChoice {
    let model = if provider == "codex" { "gpt-6-luna" } else { "gemini-4-neon" };
    ModelChoice { provider: provider.into(), model: model.into(), options: Default::default() }
}

fn go(h: &Harness, thread: Id, project: Id, text: &str, model: ModelChoice, mode: PermissionMode) {
    h.send(Command::Send { thread, project, text: text.into(), images: Vec::new(), files: Vec::new(), model, permission_mode: mode, profile: None });
}

fn at_rest(h: &Harness, t: Id) {
    h.wait_thread(t, |view| view.state == ThreadState::Active && !view.needs_user);
}

fn notices(h: &Harness, t: Id) -> Vec<String> {
    items(h, t).into_iter().filter_map(|item| if let ItemBody::Notice { text, .. } = item.body { Some(text) } else { None }).collect()
}

/// The row of the change of the file it is titled by.
fn row(h: &Harness, t: Id, title: &str) -> ItemBody {
    items(h, t).into_iter().map(|item| item.body).find(|body| matches!(body, ItemBody::ToolCall { title: of, .. } if of.contains(title))).unwrap()
}

// ---- Codex

/// A service with Codex, `notes.txt` and `old.txt` in its project, and a thread under review whose
/// turn `text` runs in Full access.
fn codex(said: &str) -> (Harness, Id) {
    let h = Harness::with_codex("turn", "review");
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    std::fs::write(h.project_dir().join("old.txt"), "old\n").unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    // The toggle of a thread not made yet goes by the agent its first message picks.
    go(&h, t, h.project(), said, model("codex"), PermissionMode::FullAccess);
    (h, t)
}

/// What Kapelle answered Codex's requests with, in order.
fn decisions(h: &Harness) -> Vec<String> {
    codex_lines(&h.codex_log()).iter().filter_map(|line| line["result"]["decision"].as_str().map(String::from)).collect()
}

fn decided(h: &Harness, n: usize) -> Vec<String> {
    eventually(&format!("{n} are answered"), || decisions(h).len() >= n);
    decisions(h)
}

/// What the agent was told in its running turn.
fn steered(h: &Harness) -> String {
    let told = || codex_requests(&h.codex_log()).into_iter().find(|request| request["method"] == "turn/steer");
    eventually("it is told", || told().is_some());
    told().unwrap()["params"]["input"][0]["text"].as_str().unwrap().to_string()
}

fn notes(h: &Harness) -> String {
    std::fs::read_to_string(h.project_dir().join("notes.txt")).unwrap()
}

#[test]
fn codexs_patch_waits_and_its_command_doesnt() {
    let (h, t) = codex("one");
    let item = asks(&h, &mut Vec::new());
    let start = codex_requests(&h.codex_log()).into_iter().find(|request| request["method"] == "thread/start").unwrap();
    assert_eq!((&start["params"]["approvalPolicy"], &start["params"]["sandbox"]), (&json!("untrusted"), &json!("danger-full-access")));
    assert_eq!(decisions(&h), ["accept"], "the command ran unasked");
    let edit = edit_of(&item);
    assert_eq!((edit.path.as_str(), edit.diff.as_str(), edit.added, edit.removed, edit.editable), ("notes.txt", " one\n-two\n+2\n three", 1, 1, true));
    assert!(edit.call.is_some(), "it stands in for its call's row");
    assert!(h.wait_thread(t, |view| view.needs_user).needs_user);
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert_eq!(proposal(&h, t, &item, 1), (false, text(NOTES, "one\n2\nthree\n", 1)));
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(decided(&h, 2), ["accept", "accept"], "Codex makes it itself");
    at_rest(&h, t);
    assert_eq!((now(&h, t, item.id).0, notes(&h).as_str()), (ApprovalState::Allowed, NOTES));
}

#[test]
fn what_the_user_made_of_codexs_patch_lands_and_it_is_told() {
    let (h, t) = codex("one");
    let item = asks(&h, &mut Vec::new());
    answer(&h, t, &item, typed(NOTES, "one\n2\nthree\nmine\n"));
    assert_eq!(decided(&h, 2), ["accept", "decline"]);
    assert_eq!(notes(&h), "one\n2\nthree\nmine\n");
    let told = steered(&h);
    assert!(told.contains("- notes.txt: changed by the user before it landed.") && told.contains("+mine") && told.contains("don't put yours back"), "{told}");
    at_rest(&h, t);
    let (state, edit) = now(&h, t, item.id);
    assert_eq!((state, edit.changed, edit.diff.as_str()), (ApprovalState::Allowed, true, " one\n-two\n+2\n three\n+mine"));
    // Its row says what landed, not that Codex's own was declined.
    let ItemBody::ToolCall { status, output, added, removed, .. } = row(&h, t, "notes.txt") else { unreachable!() };
    assert_eq!((status, added, removed), (ToolStatus::Done, Some(2), Some(1)));
    assert!(output.ends_with(" one\n-two\n+2\n three\n+mine"), "{output}");
}

#[test]
fn a_rejected_patch_says_why_and_nothing_lands() {
    let (h, t) = codex("one");
    let item = asks(&h, &mut Vec::new());
    answer(&h, t, &item, EditAnswer::Reject { why: "use a constant".into() });
    assert_eq!(decided(&h, 2)[1], "decline");
    assert_eq!(steered(&h), "The user rejected this change, and says: use a constant");
    at_rest(&h, t);
    assert_eq!((now(&h, t, item.id).0, notes(&h).as_str()), (ApprovalState::Denied, NOTES));
    let ItemBody::ToolCall { status, .. } = row(&h, t, "notes.txt") else { unreachable!() };
    assert_eq!(status, ToolStatus::Failed);
}

/// The three cards of the patch of three files, by their paths.
fn three(h: &Harness) -> [Item; 3] {
    let mut seen = Vec::new();
    let mut cards: Vec<Item> = (0..3).map(|_| asks(h, &mut seen)).collect();
    cards.sort_by_key(|card| edit_of(card).path.clone());
    assert_eq!(cards.iter().map(|card| edit_of(card).path.as_str()).collect::<Vec<_>>(), ["new/made.txt", "notes.txt", "old.txt"]);
    cards.try_into().unwrap()
}

#[test]
fn a_patch_of_three_files_is_answered_file_by_file() {
    let (h, t) = codex("three");
    let [made, notes_card, old] = three(&h);
    assert!(edit_of(&made).call.is_none(), "none of them is the call");
    assert_eq!((edit_of(&old).diff.as_str(), edit_of(&old).editable), ("-old", false), "a file that goes has no text to change");
    h.send(Command::ReadProposal { thread: t, item: old.id });
    assert!(matches!(proposal(&h, t, &old, 1), (false, ProposalBody::None { .. })));
    answer(&h, t, &made, EditAnswer::Accept);
    answer(&h, t, &notes_card, EditAnswer::Reject { why: String::new() });
    h.settle(Duration::from_millis(100));
    assert!(decisions(&h).is_empty() && !h.project_dir().join("new").exists(), "nothing lands before all are answered");
    answer(&h, t, &old, EditAnswer::Accept);
    assert_eq!(decided(&h, 1), ["decline"]);
    assert_eq!(std::fs::read_to_string(h.project_dir().join("new/made.txt")).unwrap(), "made\n");
    assert_eq!((notes(&h).as_str(), h.project_dir().join("old.txt").exists()), (NOTES, false));
    let told = steered(&h);
    for line in ["- notes.txt: rejected\n", "- new/made.txt: accepted as you wrote it\n", "- old.txt: accepted as you wrote it\n"] {
        assert!(told.contains(line), "{line:?} in {told}");
    }
    at_rest(&h, t);
    let ItemBody::ToolCall { status, output, .. } = row(&h, t, "notes.txt") else { unreachable!() };
    assert_eq!(status, ToolStatus::Done);
    assert!(output.contains("+++ b/new/made.txt\n+made") && output.contains("-old") && !output.contains("+2"), "{output}");
}

#[test]
fn all_accepted_the_patch_is_codexs_to_make() {
    let (h, t) = codex("three");
    for card in three(&h) {
        answer(&h, t, &card, EditAnswer::Accept);
    }
    assert_eq!(decided(&h, 1), ["accept"]);
    at_rest(&h, t);
    assert!(h.project_dir().join("old.txt").exists());
    // The rest of the turn.
    let (h, t) = codex("three");
    let [first, second, third] = three(&h);
    answer(&h, t, &first, EditAnswer::AcceptRest);
    eventually("it is accepted", || now(&h, t, first.id).0 == ApprovalState::Allowed);
    // Those beside it may be ones the user is changing: the window answers them.
    assert_eq!((now(&h, t, second.id).0, now(&h, t, third.id).0), (ApprovalState::Pending, ApprovalState::Pending));
    answer(&h, t, &second, EditAnswer::Accept);
    answer(&h, t, &third, EditAnswer::Accept);
    assert_eq!(decided(&h, 1), ["accept"]);
    at_rest(&h, t);
    // And what comes after it.
    let (h, t) = codex("two");
    let first = asks(&h, &mut Vec::new());
    answer(&h, t, &first, EditAnswer::AcceptRest);
    assert_eq!(decided(&h, 2), ["accept", "accept"]);
    at_rest(&h, t);
}

#[test]
fn a_file_changed_while_the_others_waited_isnt_written_over() {
    let (h, t) = codex("three");
    let [made, notes_card, old] = three(&h);
    answer(&h, t, &notes_card, typed(NOTES, "one\nmine\nthree\n"));
    eventually("it is answered", || now(&h, t, notes_card.id).0 == ApprovalState::Allowed);
    std::fs::write(h.project_dir().join("notes.txt"), "theirs\ntwo\nthree\n").unwrap();
    answer(&h, t, &made, EditAnswer::Accept);
    answer(&h, t, &old, EditAnswer::Reject { why: "keep it".into() });
    let told = steered(&h);
    assert!(told.contains("- notes.txt: accepted, but it couldn't be written: ") && told.contains("- old.txt: rejected; the user says: keep it"), "{told}");
    assert_eq!(notes(&h), "theirs\ntwo\nthree\n");
    at_rest(&h, t);
}

#[test]
fn a_patch_elsewhere_goes_as_its_mode_has_it() {
    let (h, t) = codex("away");
    assert_eq!(decided(&h, 1), ["accept"]);
    at_rest(&h, t);
    assert!(!items(&h, t).iter().any(|item| matches!(item.body, ItemBody::Approval { .. })));
}

#[test]
fn stopped_while_a_patch_waits() {
    let (h, t) = codex("three");
    let cards = three(&h);
    answer(&h, t, &cards[0], EditAnswer::Accept);
    h.send(Command::Stop { thread: t });
    // The one accepted as well: nothing of it landed.
    eventually("they are cancelled", || cards.iter().all(|card| now(&h, t, card.id).0 == ApprovalState::Cancelled));
    assert!(notices(&h, t).iter().any(|text| text.starts_with("The patch ended before you had answered all its files")));
    at_rest(&h, t);
    answer(&h, t, &cards[1], EditAnswer::Accept);
    answer(&h, t, &cards[2], EditAnswer::Accept);
    h.settle(Duration::from_millis(100));
    assert!(!h.project_dir().join("new").exists() && h.project_dir().join("old.txt").exists(), "nothing of it landed");
}

#[test]
fn turned_on_in_a_turn_codex_asks_from_the_next() {
    let h = Harness::with_codex("turn", "review");
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    go(&h, t, h.project(), "slow", model("codex"), PermissionMode::FullAccess);
    h.wait_thread(t, |view| view.turn_running);
    h.send(Command::SetReviewEdits { thread: t, on: true });
    let said = "Review edits starts with your next message: Codex can't begin to ask in the middle of a turn.";
    eventually("it is said", || notices(&h, t).iter().any(|text| text == said));
    at_rest(&h, t);
    let policies = || codex_requests(&h.codex_log()).into_iter().filter(|request| request["method"] == "turn/start").map(|request| request["params"]["approvalPolicy"].clone()).collect::<Vec<_>>();
    go(&h, t, h.project(), "one", model("codex"), PermissionMode::FullAccess);
    let item = asks(&h, &mut Vec::new());
    answer(&h, t, &item, EditAnswer::Accept);
    at_rest(&h, t);
    // Off, its next turn runs as its mode has it.
    h.send(Command::SetReviewEdits { thread: t, on: false });
    go(&h, t, h.project(), "slow", model("codex"), PermissionMode::FullAccess);
    h.wait_thread(t, |view| view.turn_running);
    eventually("three turns", || policies().len() == 3);
    assert_eq!(policies(), [Value::Null, json!("untrusted"), json!("never")]);
    assert_eq!(codex_requests(&h.codex_log()).iter().filter(|request| request["method"] == "thread/start" || request["method"] == "thread/resume").count(), 1, "never started again");
}

#[test]
fn a_version_made_from_the_file_as_it_is_now_lands() {
    let (h, t) = codex("one");
    let item = asks(&h, &mut Vec::new());
    // The user changed it themselves, then opened the card's editor on that.
    let theirs = "zero\none\ntwo\nthree\n";
    std::fs::write(h.project_dir().join("notes.txt"), theirs).unwrap();
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert_eq!(proposal(&h, t, &item, 1), (false, text(theirs, "zero\none\n2\nthree\n", 2)));
    answer(&h, t, &item, typed(theirs, "zero\none\nmine\nthree\n"));
    assert_eq!(decided(&h, 2)[1], "decline");
    assert_eq!(notes(&h), "zero\none\nmine\nthree\n");
    at_rest(&h, t);
}

#[test]
fn a_link_that_a_patch_deletes_is_the_link() {
    let h = Harness::with_codex("turn", "review");
    let (real, link) = (h.project_dir().join("real.txt"), h.project_dir().join("old.txt"));
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    std::fs::write(&real, "old\n").unwrap();
    std::os::unix::fs::symlink("real.txt", &link).unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, h.project(), "three", model("codex"), PermissionMode::FullAccess);
    let [made, notes_card, old] = three(&h);
    answer(&h, t, &notes_card, EditAnswer::Reject { why: String::new() });
    answer(&h, t, &made, EditAnswer::Accept);
    answer(&h, t, &old, EditAnswer::Accept);
    assert_eq!(decided(&h, 1), ["decline"]);
    assert!(std::fs::symlink_metadata(&link).is_err(), "the link is gone");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "old\n", "what it led to isn't");
}

#[test]
fn a_link_out_of_the_folder_is_the_folders_and_one_to_a_file_of_the_patch_is_deleted() {
    // It leads elsewhere, and is still the project's to lose.
    let h = Harness::with_codex("turn", "review");
    let away = h.project_dir().with_file_name("away.txt");
    std::fs::write(&away, "old\n").unwrap();
    std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
    std::os::unix::fs::symlink(&away, h.project_dir().join("old.txt")).unwrap();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, h.project(), "three", model("codex"), PermissionMode::FullAccess);
    let [_, _, old] = three(&h);
    assert_eq!(edit_of(&old).diff, "-old");
    h.send(Command::Stop { thread: t });
    at_rest(&h, t);
    // One that leads to a file the same patch changes goes, though that was written first.
    let link = h.project_dir().join("old.txt");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("notes.txt", &link).unwrap();
    go(&h, t, h.project(), "three", model("codex"), PermissionMode::FullAccess);
    let mut seen: Vec<Id> = items(&h, t).iter().filter(|item| matches!(&item.body, ItemBody::Approval { state, .. } if *state != ApprovalState::Pending)).map(|item| item.id).collect();
    for _ in 0..3 {
        let card = asks(&h, &mut seen);
        let reject = edit_of(&card).path == "new/made.txt";
        answer(&h, t, &card, if reject { EditAnswer::Reject { why: String::new() } } else { EditAnswer::Accept });
    }
    eventually("the link is gone", || std::fs::symlink_metadata(&link).is_err());
    assert_eq!(notes(&h), "one\n2\nthree\n");
}

#[test]
fn a_file_that_goes_whole_is_looked_at_again_first() {
    let (h, t) = codex("three");
    let [made, notes_card, old] = three(&h);
    let file = h.project_dir().join("old.txt");
    std::fs::write(&file, "theirs\n").unwrap();
    // It isn't what the user was shown: its card says what goes now, and waits.
    answer(&h, t, &old, EditAnswer::Accept);
    let said = h.seen_or_wait(|e| matches!(e, Event::Problem { message } if message.starts_with("old.txt changed on the disk after you were shown this edit")));
    assert!(matches!(said, Event::Problem { .. }));
    let (state, edit) = now(&h, t, old.id);
    assert_eq!((state, edit.diff.as_str()), (ApprovalState::Pending, "-theirs"));
    // From a client that shows no edits, too.
    std::fs::write(&file, "again\n").unwrap();
    h.send(Command::AnswerApproval { thread: t, item: old.id, allow: true });
    eventually("its card says so", || now(&h, t, old.id).1.diff == "-again");
    answer(&h, t, &old, EditAnswer::Accept);
    eventually("now it is accepted", || now(&h, t, old.id).0 == ApprovalState::Allowed);
    // Changed once more before the others are answered: Codex isn't let delete it either.
    std::fs::write(&file, "last\n").unwrap();
    answer(&h, t, &made, EditAnswer::Accept);
    answer(&h, t, &notes_card, EditAnswer::Accept);
    assert_eq!(decided(&h, 1), ["decline"]);
    assert!(steered(&h).contains("- old.txt: accepted, but it couldn't be written: The file changed on the disk meanwhile."));
    assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), notes(&h).as_str()), ("last\n", "one\n2\nthree\n"));
}

// ---- Kapelle's own tools

/// A project in the PC's folder `work`, which holds `notes.txt`, and a thread of `provider` there
/// under review, its turn running in `mode`; and a connection for its session.
fn there(provider: &str, mode: PermissionMode) -> (Pc, Harness, Id, PathBuf, Client) {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config_and_codex("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), "service_hang");
    let folder = pc.folder("work");
    let file = folder.join("notes.txt");
    std::fs::write(&file, NOTES).unwrap();
    h.send(Command::AddProject { path: folder, profile: None, machine: Some("PC".into()), screen: false });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, project, "Work.", if provider == "claude" { default_model() } else { model(provider) }, mode);
    h.wait_thread(t, |view| view.turn_running && view.thread.session.is_some());
    let client = connect(&h, t);
    (pc, h, t, file, client)
}

fn call(client: &mut Client, id: u64, name: &str, arguments: Value) {
    client.write(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
}

/// The texts of the answer to call `id`, and whether it is an error.
fn result(client: &mut Client, id: u64) -> (String, bool) {
    let answer = client.read();
    assert_eq!(answer["id"], id, "{answer}");
    let texts: Vec<&str> = answer["result"]["content"].as_array().unwrap().iter().filter_map(|block| block["text"].as_str()).collect();
    (texts.join("\n"), answer["result"]["isError"].as_bool().unwrap())
}

fn edit(old: &str, new: &str) -> Value {
    json!({ "file_path": "notes.txt", "old_string": old, "new_string": new })
}

#[test]
fn an_edit_on_another_machine_waits_whoevers_it_is() {
    for (provider, mode) in [("codex", PermissionMode::FullAccess), ("claude", PermissionMode::FullAccess), ("codex", PermissionMode::Ask)] {
        let (_pc, h, t, file, mut client) = there(provider, mode);
        call(&mut client, 2, "Edit", edit("two", "2"));
        let mut seen = Vec::new();
        let item = asks(&h, &mut seen);
        let asked = edit_of(&item);
        assert_eq!((asked.path.as_str(), asked.diff.as_str(), asked.editable), ("notes.txt", " one\n-two\n+2\n three", true), "{provider}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), NOTES);
        h.send(Command::ReadProposal { thread: t, item: item.id });
        assert_eq!(proposal(&h, t, &item, 1), (false, text(NOTES, "one\n2\nthree\n", 1)));
        answer(&h, t, &item, EditAnswer::Accept);
        let (said, error) = result(&mut client, 2);
        assert!(!error && !said.contains("The user changed"), "{said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n2\nthree\n");
        // What the user makes of the next one lands instead of it.
        let before = "one\n2\nthree\n";
        call(&mut client, 3, "Edit", edit("three", "3"));
        let item = asks(&h, &mut seen);
        answer(&h, t, &item, typed(before, "one\n2\nmine\n"));
        let (said, error) = result(&mut client, 3);
        assert!(!error && said.contains("The user changed this edit before it landed"), "{said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n2\nmine\n");
        assert!(now(&h, t, item.id).1.changed);
        // And none of one that is rejected.
        call(&mut client, 4, "Write", json!({ "file_path": "notes.txt", "content": "gone\n" }));
        let item = asks(&h, &mut seen);
        answer(&h, t, &item, EditAnswer::Reject { why: "no".into() });
        assert_eq!(result(&mut client, 4), ("The user rejected this change, and says: no".into(), true));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n2\nmine\n");
    }
}

#[test]
fn a_file_there_that_changed_meanwhile_isnt_written_over() {
    let (_pc, h, t, file, mut client) = there("codex", PermissionMode::FullAccess);
    call(&mut client, 2, "Edit", edit("two", "2"));
    let item = asks(&h, &mut Vec::new());
    std::fs::write(&file, "zero\none\ntwo\nthree\n").unwrap();
    answer(&h, t, &item, typed(NOTES, "one\nmine\nthree\n"));
    assert_eq!(proposal(&h, t, &item, 1), (true, text("zero\none\ntwo\nthree\n", "zero\none\n2\nthree\n", 2)));
    assert_eq!(now(&h, t, item.id).0, ApprovalState::Pending);
    answer(&h, t, &item, EditAnswer::Accept);
    assert!(!result(&mut client, 2).1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "zero\none\n2\nthree\n");
}

#[test]
fn a_whole_write_there_over_a_changed_file_is_asked_about_anew() {
    let (_pc, h, t, file, mut client) = there("codex", PermissionMode::FullAccess);
    call(&mut client, 2, "Write", json!({ "file_path": "notes.txt", "content": "new\n" }));
    let item = asks(&h, &mut Vec::new());
    std::fs::write(&file, "theirs\n").unwrap();
    answer(&h, t, &item, EditAnswer::Accept);
    eventually("its card says what it goes over now", || now(&h, t, item.id).1.diff == "-theirs\n+new");
    // The agent never read that: what is typed over it couldn't land, and that is said first.
    h.send(Command::ReadProposal { thread: t, item: item.id });
    assert!(matches!(proposal(&h, t, &item, 1), (false, ProposalBody::None { why }) if why.contains("Reject this")));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
    // Seen, and accepted as it is.
    answer(&h, t, &item, EditAnswer::Accept);
    assert!(!result(&mut client, 2).1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
}

#[test]
fn the_rest_of_a_turn_there_lands_and_what_isnt_an_edit_never_waits() {
    let (pc, h, t, file, mut client) = there("claude", PermissionMode::FullAccess);
    // Neither a command nor an edit elsewhere is held.
    let away = pc.folder("away").join("b.txt");
    call(&mut client, 2, "Bash", json!({ "command": "true" }));
    assert!(!result(&mut client, 2).1);
    call(&mut client, 3, "Write", json!({ "file_path": away, "content": "b" }));
    assert!(!result(&mut client, 3).1);
    // Two at once: one is answered for itself.
    call(&mut client, 4, "Edit", edit("one", "1"));
    call(&mut client, 5, "Write", json!({ "file_path": "b.txt", "content": "b" }));
    let mut seen = Vec::new();
    let first = asks(&h, &mut seen);
    let second = asks(&h, &mut seen);
    answer(&h, t, &first, EditAnswer::AcceptRest);
    answer(&h, t, &second, EditAnswer::Accept);
    let mut answered: Vec<Value> = (0..2).map(|_| client.read()["id"].clone()).collect();
    answered.sort_by_key(Value::as_u64);
    assert_eq!(answered, [4, 5]);
    call(&mut client, 6, "Edit", edit("three", "3"));
    assert!(!result(&mut client, 6).1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\ntwo\n3\n");
    // Off, at once.
    h.send(Command::SetReviewEdits { thread: t, on: false });
    call(&mut client, 7, "Edit", edit("two", "2"));
    assert!(!result(&mut client, 7).1);
    assert_eq!(seen.len(), 2);
    // And on again, at once too: Kapelle holds the calls itself.
    h.send(Command::SetReviewEdits { thread: t, on: true });
    call(&mut client, 8, "Edit", edit("2", "two"));
    let item = asks(&h, &mut seen);
    h.send(Command::Stop { thread: t });
    eventually("it is cancelled", || now(&h, t, item.id).0 == ApprovalState::Cancelled);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\n2\n3\n");
}

#[test]
fn an_edit_claude_was_let_make_because_it_would_wait_waits() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("pc_review", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer());
    let folder = pc.folder("work");
    let file = folder.join("notes.txt");
    std::fs::write(&file, NOTES).unwrap();
    h.send(Command::AddProject { path: folder, profile: None, machine: Some("PC".into()), screen: false });
    let Event::Sidebar { projects, .. } = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2)) else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, project, "Work.", default_model(), PermissionMode::Ask);
    // Claude's own question is answered at once, its card being Kapelle's to show.
    eventually("it is let", || stdin_lines(&h.log()).iter().any(|line| line["response"]["request_id"] == "r-edit"));
    assert!(!items(&h, t).iter().any(|item| matches!(item.body, ItemBody::Approval { .. })));
    // The toggle goes off before the call comes: nobody has said yes to it.
    h.send(Command::SetReviewEdits { thread: t, on: false });
    let mut client = connect(&h, t);
    call(&mut client, 2, "Edit", edit("two", "2"));
    let item = asks(&h, &mut Vec::new());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NOTES);
    answer(&h, t, &item, EditAnswer::Accept);
    assert!(!result(&mut client, 2).1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n2\nthree\n");
}

// ---- Antigravity

/// A stand-in for `agy acp`: logs what it is asked, says it is about to edit in each turn, and ends
/// a turn when it is cancelled, or when `go` is beside the log.
const FAKE_AGY: &str = r#"import json, os, sys, threading, time
path = sys.argv[1]
log = open(path, "a", buffering=1)
lock = threading.Lock()
sessions, ended = 0, {}
def say(message):
    with lock:
        print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)
def turn(rid, session, stop):
    say({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "tool_call", "toolCallId": f"call_{rid}", "name": "edit_file", "kind": "edit", "status": "in_progress", "title": "notes.txt", "rawInput": {"Path": "notes.txt"}}}})
    while not stop.is_set() and not os.path.exists(path + ".go"):
        time.sleep(0.02)
    say({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "tool_call_update", "toolCallId": f"call_{rid}", "name": "edit_file", "kind": "edit", "status": "completed", "title": "notes.txt", "rawInput": {"Path": "notes.txt"}}}})
    say({"id": rid, "result": {"stopReason": "cancelled" if stop.is_set() else "end_turn"}})
for line in sys.stdin:
    message = json.loads(line)
    log.write(json.dumps(message) + "\n")
    method, params = message.get("method"), message.get("params", {})
    if method == "session/cancel":
        ended[params["sessionId"]].set()
    if "id" not in message or method is None:
        continue
    if method == "session/prompt":
        stop = ended[params["sessionId"]] = threading.Event()
        threading.Thread(target=turn, args=(message["id"], params["sessionId"], stop), daemon=True).start()
        continue
    result = {}
    if method == "session/new":
        sessions += 1
        result = {"sessionId": f"s-{sessions}", "models": {"availableModels": [{"modelId": "gemini-4-neon", "name": "Gemini 4 Neon"}]}}
    say({"id": message["id"], "result": result})
"#;

struct Agy {
    dir: tempfile::TempDir,
}

impl Agy {
    fn new() -> (Agy, Harness) {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("agy");
        std::fs::write(dir.path().join("agy.py"), FAKE_AGY).unwrap();
        std::fs::write(&program, format!("#!/bin/sh\nexec python3 '{0}/agy.py' '{0}/log'\n", dir.path().display())).unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let h = Harness::with_config_and_antigravity("turn", json!({}), kapelle_core::service::ssh_dialer(), program);
        std::fs::write(h.project_dir().join("notes.txt"), NOTES).unwrap();
        (Agy { dir }, h)
    }

    fn asked(&self, method: &str) -> Vec<Value> {
        let log = std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default();
        let lines = log.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok());
        lines.filter(|line| line["method"] == method).map(|line| line["params"].clone()).collect()
    }

    /// Ends the turns that run, and those to come at once.
    fn let_go(&self, go: bool) {
        let file = self.dir.path().join("log.go");
        if go { std::fs::write(&file, "").unwrap() } else { std::fs::remove_file(&file).unwrap() }
    }
}

/// The folder a session was given for its hook.
fn hook_folder(opened: &Value) -> PathBuf {
    PathBuf::from(opened["additionalDirectories"][0].as_str().unwrap_or_else(|| panic!("no folder for the hook: {opened}")))
}

/// Runs what Antigravity's hook runs before its call `call_<n>` of `tool` with `args`, for `thread`'s
/// session: its answer, once there is one.
fn hook(h: &Harness, thread: Id, n: u64, tool: &str, args: Value) -> std::thread::JoinHandle<Value> {
    let (socket, token) = (h.mcp_socket(), h.mcp_token(thread));
    let input = json!({ "toolCall": { "id": format!("call_{n}"), "name": tool, "args": args }, "hookEventName": "PreToolUse" }).to_string();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        serde_json::from_str(&runtime.block_on(kapelle_core::mcp::review_hook(&input, &socket, &token))).unwrap()
    })
}

fn agy_edit(file: &Path, old: &str, new: &str) -> Value {
    json!({ "Path": file, "Target": old, "Replacement": new })
}

#[test]
fn antigravitys_edits_wait_for_its_hook_to_be_answered() {
    let (agy, h) = Agy::new();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, h.project(), "go", model("antigravity"), PermissionMode::FullAccess);
    eventually("its turn began", || !agy.asked("session/prompt").is_empty());
    let opened = agy.asked("session/new").into_iter().find(|params| params["cwd"].as_str() == h.project_dir().to_str() && params.get("additionalDirectories").is_some()).unwrap();
    // Its hook is in a folder of Kapelle's own, which the agent is told to leave alone; nothing is
    // written in the project.
    let folder = hook_folder(&opened);
    let hooks = std::fs::read_to_string(folder.join(".agents/hooks.json")).unwrap();
    assert!(hooks.contains("--review-hook") && hooks.contains(&h.mcp_token(t)), "{hooks}");
    assert!(opened["_meta"]["antigravity"]["systemPrompt"]["append"].as_str().unwrap().contains(folder.to_str().unwrap()));
    assert!(!h.project_dir().join(".agents").exists());

    let file = h.project_dir().join("notes.txt");
    let mut seen = Vec::new();
    // Accepted, it goes as it is.
    let asking = hook(&h, t, 1, "edit_file", agy_edit(&file, "two", "2"));
    let item = asks(&h, &mut seen);
    assert_eq!((edit_of(&item).path.as_str(), edit_of(&item).diff.as_str(), edit_of(&item).editable), ("notes.txt", " one\n-two\n+2\n three", true));
    h.wait_thread(t, |view| view.needs_user);
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(asking.join().unwrap(), json!({ "decision": "allow" }));
    // Changed, its fields are written over.
    let asking = hook(&h, t, 2, "edit_file", agy_edit(&file, "two", "2"));
    let item = asks(&h, &mut seen);
    answer(&h, t, &item, typed(NOTES, "one\nmine\nthree\n"));
    let said = asking.join().unwrap();
    assert_eq!((&said["decision"], &said["overwrite"]), (&json!("allow"), &json!({ "Target": NOTES, "Replacement": "one\nmine\nthree\n" })));
    let asking = hook(&h, t, 3, "write_file", json!({ "Path": file, "Content": "all new\n" }));
    let item = asks(&h, &mut seen);
    answer(&h, t, &item, typed(NOTES, "all mine\n"));
    assert_eq!(asking.join().unwrap()["overwrite"], json!({ "Content": "all mine\n" }));
    // Rejected, it is told why.
    let asking = hook(&h, t, 4, "write_file", json!({ "Path": h.project_dir().join("new/a.txt"), "Content": "a" }));
    let item = asks(&h, &mut seen);
    answer(&h, t, &item, EditAnswer::Reject { why: "no".into() });
    assert_eq!(asking.join().unwrap(), json!({ "decision": "deny", "reason": "The user rejected this change, and says: no" }));
    // Beside the folder it goes; one Kapelle can't read as text waits all the same.
    assert_eq!(hook(&h, t, 5, "write_file", json!({ "Path": "/nonexistent/x", "Content": "a" })).join().unwrap(), json!({ "decision": "allow" }));
    let asking = hook(&h, t, 6, "replace_file_content", json!({ "TargetFile": file, "ReplacementChunks": [] }));
    let item = asks(&h, &mut seen);
    assert!(!edit_of(&item).editable);
    answer(&h, t, &item, EditAnswer::AcceptRest);
    assert_eq!(asking.join().unwrap(), json!({ "decision": "allow" }));
    assert_eq!(hook(&h, t, 7, "edit_file", agy_edit(&file, "two", "2")).join().unwrap(), json!({ "decision": "allow" }), "the rest of the turn");
    // Another session's, or none's, is refused.
    let refused = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(kapelle_core::mcp::review_hook("{\"toolCall\": {}}", &h.mcp_socket(), "nobody"));
    assert_eq!(serde_json::from_str::<Value>(&refused).unwrap()["decision"], "deny");
}

#[test]
fn a_file_antigravity_writes_whole_is_looked_at_again_first() {
    let (agy, h) = Agy::new();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, h.project(), "go", model("antigravity"), PermissionMode::FullAccess);
    eventually("its turn began", || !agy.asked("session/prompt").is_empty());
    let file = h.project_dir().join("notes.txt");
    let asking = hook(&h, t, 1, "write_file", json!({ "Path": file, "Content": "new\n" }));
    let item = asks(&h, &mut Vec::new());
    std::fs::write(&file, "theirs\n").unwrap();
    answer(&h, t, &item, EditAnswer::Accept);
    eventually("its card says what it goes over now", || now(&h, t, item.id).1.diff == "-theirs\n+new");
    assert!(!asking.is_finished());
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(asking.join().unwrap(), json!({ "decision": "allow" }));
}

#[test]
fn stopped_or_over_antigravitys_edit_is_refused() {
    let (agy, h) = Agy::new();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    go(&h, t, h.project(), "go", model("antigravity"), PermissionMode::FullAccess);
    eventually("its turn began", || !agy.asked("session/prompt").is_empty());
    let asking = hook(&h, t, 1, "edit_file", agy_edit(&h.project_dir().join("notes.txt"), "two", "2"));
    let item = asks(&h, &mut Vec::new());
    h.send(Command::Stop { thread: t });
    assert_eq!(asking.join().unwrap()["decision"], "deny");
    assert_eq!(now(&h, t, item.id).0, ApprovalState::Cancelled);
}

#[test]
fn turned_on_in_a_turn_antigravity_asks_from_the_next_message() {
    let (agy, h) = Agy::new();
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    go(&h, t, h.project(), "go", model("antigravity"), PermissionMode::AcceptEdits);
    eventually("its turn began", || !agy.asked("session/prompt").is_empty());
    let first = agy.asked("session/new").into_iter().rfind(|params| params["cwd"].as_str() == h.project_dir().to_str()).unwrap();
    assert_eq!(first.get("additionalDirectories"), None, "without the toggle, nothing is told");
    h.send(Command::SetReviewEdits { thread: t, on: true });
    let said = "Review edits starts with your next message: Antigravity can't begin to ask in the middle of a turn.";
    eventually("it is said", || notices(&h, t).iter().any(|text| text == said));
    agy.let_go(true);
    at_rest(&h, t);
    agy.let_go(false);
    // The conversation goes on in a session that has the hook.
    go(&h, t, h.project(), "more", model("antigravity"), PermissionMode::AcceptEdits);
    eventually("its session was opened again", || !agy.asked("session/resume").is_empty());
    let again = &agy.asked("session/resume")[0];
    assert_eq!(again["sessionId"], h.thread(t).session.unwrap().as_str());
    assert!(hook_folder(again).join(".agents/hooks.json").is_file());
    eventually("its turn began", || agy.asked("session/prompt").len() == 2);
    let edit = || agy_edit(&h.project_dir().join("notes.txt"), "two", "2");
    let asking = hook(&h, t, 1, "edit_file", edit());
    let item = asks(&h, &mut Vec::new());
    answer(&h, t, &item, EditAnswer::Accept);
    assert_eq!(asking.join().unwrap()["decision"], "allow");
    // Off, at once: as the mode has it.
    h.send(Command::SetReviewEdits { thread: t, on: false });
    assert_eq!(hook(&h, t, 2, "edit_file", edit()).join().unwrap(), json!({ "decision": "allow" }));
    assert_eq!(hook(&h, t, 3, "write_file", json!({ "Path": "/nonexistent/x", "Content": "a" })).join().unwrap(), json!({ "decision": "ask" }), "outside the folder Antigravity asks, as ever");
}
