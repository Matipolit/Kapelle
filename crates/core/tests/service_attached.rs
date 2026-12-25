//! Files attached to a message: kept with it, and listed for the agent.

use crate::common;

use std::path::{Path, PathBuf};

use common::*;
use kapelle_core::attachments::attached::FOR_AGENT;
use kapelle_core::files::base64;
use kapelle_core::model::{AttachedFile, Id, ItemBody, PastedImage, PermissionMode, ThreadState};
use kapelle_core::protocol::{Command, Event};

fn send_files(thread: Id, project: Id, text: &str, images: Vec<PastedImage>, files: Vec<AttachedFile>) -> Command {
    Command::Send { thread, project, text: text.into(), images, files, model: default_model(), permission_mode: PermissionMode::FullAccess, profile: None }
}

fn file(name: &str, bytes: &[u8]) -> AttachedFile {
    AttachedFile { name: name.into(), data: base64(bytes) }
}

/// The text of the first user message the window was shown.
fn shown_message(h: &Harness) -> String {
    match h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::UserMessage { .. }))) {
        Event::ItemAdded { item: kapelle_core::model::Item { body: ItemBody::UserMessage { text }, .. } } => text,
        _ => unreachable!(),
    }
}

fn attached_dir(h: &Harness) -> PathBuf {
    h.pasted_dir().with_file_name("attached")
}

fn files_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|names| names.count()).unwrap_or(0)
}

#[test]
fn attached_files_are_kept_and_the_agent_is_told_where() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send_files(t, h.project(), "read these", vec![png()], vec![file("notes.txt", b"hello"), file("../notes.txt", b"again")]));
    let text = shown_message(&h);
    let dir = attached_dir(&h).join(t.to_string());
    let (a, b) = (dir.join("notes.txt"), dir.join("notes (2).txt"));
    assert_eq!(std::fs::read(&a).unwrap(), b"hello");
    assert_eq!(std::fs::read(&b).unwrap(), b"again");
    assert!(text.starts_with("read these\n\n![Pasted image](<"), "{text}");
    assert!(text.ends_with(&format!("[notes\\.txt](<{}> \"5 B\")\n[notes \\(2\\)\\.txt](<{}> \"5 B\")", a.display(), b.display())), "{text}");
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // The agent is given the paths instead of the links, and the image as ever.
    let told = &user_texts(&h.log())[0];
    assert!(told.ends_with(&format!("{FOR_AGENT}\n- notes.txt (5 B): {}\n- notes (2).txt (5 B): {}", a.display(), b.display())), "{told}");
    assert!(told.starts_with("read these\n\n![Pasted image](<"), "{told}");
    assert_eq!(user_images(&h.log())[0].len(), 1);
}

#[test]
fn a_message_of_files_alone_is_named_by_the_first() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send_files(t, h.project(), " ", vec![], vec![file("report.pdf", b"%PDF-1.7"), file("b.csv", b"a,b")]));
    let thread = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(thread.thread.title, "report.pdf");
    let told = &user_texts(&h.log())[0];
    assert!(told.starts_with(&format!("{FOR_AGENT}\n- report.pdf (8 B): ")), "{told}");
}

#[test]
fn a_file_too_large_is_refused_and_nothing_is_kept() {
    let h = Harness::new("turn");
    let t = Id::new();
    let big = file("big.bin", &vec![0; kapelle_core::attachments::attached::MAX_BYTES + 1]);
    let files = vec![file("small.txt", b"x"), big];
    h.send(send_files(t, h.project(), "look", vec![png()], files.clone()));
    let refused = h.wait(|e| matches!(e, Event::SendFailed { .. }));
    // Everything goes back for the composer to hold again.
    let Event::SendFailed { thread, text, message, images, files: back } = refused else { unreachable!() };
    assert_eq!((thread, text.as_str(), images, back), (t, "look", vec![png()], files));
    assert_eq!(message, "big.bin is too large to attach (10.5 MB; 10.5 MB at most).");
    assert!(h.sidebar().1.is_empty());
    assert_eq!(files_in(&h.pasted_dir()), 0);
    assert_eq!(files_in(&attached_dir(&h)), 0);
}

#[test]
fn a_queued_message_keeps_its_files() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    // The second arrives while the first is being answered: it waits.
    h.send(send(t, h.project(), "a"));
    h.send(send_files(t, h.project(), "b", vec![], vec![file("b.log", b"oops")]));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.len() == 1));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.is_empty()));
    h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "two")));
    let told = user_texts(&h.log());
    let path = attached_dir(&h).join(t.to_string()).join("b.log");
    assert_eq!(told[1], format!("b\n\n{FOR_AGENT}\n- b.log (4 B): {}", path.display()));
}

#[test]
fn a_file_gone_from_disk_is_named_as_not_available() {
    let h = Harness::new("turn");
    let t = Id::new();
    let gone = attached_dir(&h).join(t.to_string()).join("gone.txt");
    h.send(send(t, h.project(), &format!("look\n\n[gone.txt](<{}> \"3 B\")", gone.display())));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_texts(&h.log())[0], format!("look\n\n{FOR_AGENT}\n- gone.txt (3 B): not available, it was deleted from Kapelle's folder"));
}

#[test]
fn only_links_to_attached_files_are_listed() {
    let h = Harness::new("turn");
    let t = Id::new();
    let elsewhere = h.project_dir().join("a.txt");
    std::fs::write(&elsewhere, b"x").unwrap();
    let text = format!("see\n\n[a.txt](<{}> \"1 B\")", elsewhere.display());
    h.send(send(t, h.project(), &text));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_texts(&h.log())[0], text);
}

fn pc_config() -> serde_json::Value {
    serde_json::json!({ "machines": [{ "name": "PC", "ssh": "pc" }] })
}

/// The project in the PC's folder `work`, once added.
fn project_on_pc(h: &Harness, pc: &crate::machine_common::Pc) -> Id {
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()), screen: false });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    projects.iter().find(|p| p.id != h.project()).unwrap().id
}

#[test]
fn in_a_project_on_another_machine_files_are_copied_there_first() {
    use crate::machine_common::{MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", pc_config(), pc.dialer());
    let project = project_on_pc(&h, &pc);
    let t = Id::new();
    h.send(send_files(t, project, "read it", vec![], vec![file("data.csv", b"a,b\n1,2\n")]));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let there = pc.paths.attached_dir().join(t.to_string()).join("data.csv");
    assert_eq!(std::fs::read(&there).unwrap(), b"a,b\n1,2\n");
    // The agent, whose tools run there, is told the path there, not the one here.
    assert_eq!(user_texts(&h.log()), [format!("read it\n\n{FOR_AGENT}\n- data.csv (8 B): {}", there.display())]);
    assert!(attached_dir(&h).join(t.to_string()).join("data.csv").is_file());
}

#[test]
fn a_deleted_thread_takes_its_files_with_it() {
    let h = Harness::new("turn");
    let (t, other) = (Id::new(), Id::new());
    h.send(send_files(t, h.project(), "a", vec![], vec![file("a.txt", b"a")]));
    h.send(send_files(other, h.project(), "b", vec![], vec![file("b.txt", b"b")]));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.wait_thread(other, |v| v.state == ThreadState::Active);
    let folder = attached_dir(&h).join(t.to_string());
    assert!(folder.join("a.txt").is_file());
    h.send(Command::DeleteThread { thread: t });
    eventually_gone(&folder);
    assert!(attached_dir(&h).join(other.to_string()).join("b.txt").is_file());
}

fn eventually_gone(path: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while path.exists() {
        assert!(std::time::Instant::now() < deadline, "{} is still there", path.display());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_pc_too_old_for_files_has_them_named_as_not_available() {
    use crate::machine_common::{BeforeSecrets, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let older = BeforeSecrets::files(&pc, false);
    let h = Harness::with_config("turn", pc_config(), older.dialer());
    let project = project_on_pc(&h, &pc);
    let t = Id::new();
    h.send(send_files(t, project, "read it", vec![], vec![file("data.csv", b"a,b")]));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let told = format!("read it\n\n{FOR_AGENT}\n- data.csv (3 B): not available, the Kapelle on PC is too old to take attached files; update it");
    assert_eq!(user_texts(&h.log()), [told]);
}

#[test]
fn a_pc_that_never_answers_for_a_file_is_waited_for_a_while() {
    use crate::machine_common::{BeforeSecrets, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let silent = BeforeSecrets::files(&pc, true);
    let h = Harness::with_ask_wait("turn", pc_config(), silent.dialer(), std::time::Duration::from_millis(300));
    let project = project_on_pc(&h, &pc);
    let t = Id::new();
    h.send(send_files(t, project, "read it", vec![], vec![file("data.csv", b"a,b")]));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let told = &user_texts(&h.log())[0];
    assert!(told.starts_with(&format!("read it\n\n{FOR_AGENT}\n- data.csv (3 B): not available, PC didn't answer in time.")), "{told}");
}

#[test]
fn a_thread_stopped_while_its_files_are_on_the_way_never_sends_the_message() {
    use crate::machine_common::{BeforeSecrets, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let silent = BeforeSecrets::files(&pc, true);
    let h = Harness::with_config("turn", pc_config(), silent.dialer());
    let project = project_on_pc(&h, &pc);
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send_files(t, project, "read it", vec![], vec![file("data.csv", b"a,b")]));
    h.wait_thread(t, |v| v.turn_running);
    // The session has started and waits for the file.
    h.settle(std::time::Duration::from_millis(300));
    h.send(Command::Stop { thread: t });
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(&item.body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    h.wait_thread(t, |v| !v.turn_running);
    h.settle(std::time::Duration::from_millis(300));
    assert!(user_texts(&h.log()).is_empty());
}

#[test]
fn a_message_refused_after_its_files_were_saved_leaves_nothing_and_goes_back_whole() {
    let h = Harness::with_program("turn", "/nonexistent/claude".into());
    let t = Id::new();
    let files = vec![file("notes.txt", b"hello")];
    h.send(send_files(t, h.project(), "look", vec![png()], files.clone()));
    let Event::SendFailed { text, message, images, files: back, .. } = h.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert!(message.starts_with("Couldn't start Claude Code:"), "{message}");
    // As it was sent, for the composer to hold again: not its links.
    assert_eq!((text.as_str(), images, back), ("look", vec![png()], files));
    assert_eq!(files_in(&h.pasted_dir()), 0);
    assert_eq!(files_in(&attached_dir(&h)), 0);
}

#[test]
fn answers_for_a_stopped_messages_files_are_not_the_next_ones() {
    use crate::machine_common::{BeforeSecrets, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let silent = BeforeSecrets::files(&pc, true);
    let h = Harness::with_ask_wait("hang", pc_config(), silent.dialer(), std::time::Duration::from_secs(2));
    let project = project_on_pc(&h, &pc);
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send_files(t, project, "first", vec![], vec![file("a.txt", b"a")]));
    // Its process started, and with it the copy of its file, which goes unanswered.
    common::eventually("the session started", || !common::session_argvs(&h.log()).is_empty());
    h.send(Command::Stop { thread: t });
    h.wait_thread(t, |v| !v.turn_running);
    // The first file's call is given up while the second's still waits: that answer isn't the
    // second message's.
    h.send(send_files(t, project, "second", vec![], vec![file("b.txt", b"b")]));
    h.wait_thread(t, |v| v.turn_running);
    // Its file waits up to the 2 s `ask_wait` for the silent PC first.
    common::eventually_within("the second message went", std::time::Duration::from_secs(10), || !user_texts(&h.log()).is_empty());
    let told = user_texts(&h.log());
    assert_eq!(told.len(), 1, "{told:?}");
    // After the history the session owed, the first message among it.
    assert!(told[0].ends_with(&format!("</thread-history>\n\nsecond\n\n{FOR_AGENT}\n- b.txt (1 B): not available, PC didn't answer in time.")), "{told:?}");
}

/// A project on the PC with a thread whose message had a file: the thread, and its copy there.
fn copied(h: &Harness, pc: &crate::machine_common::Pc) -> (Id, Id, PathBuf) {
    let project = project_on_pc(h, pc);
    let t = Id::new();
    h.send(send_files(t, project, "read it", vec![], vec![file("data.csv", b"a,b\n")]));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let there = pc.paths.attached_dir().join(t.to_string());
    assert!(there.join("data.csv").is_file());
    (project, t, there)
}

/// Nothing is marked as still to be deleted elsewhere.
fn nothing_owed(h: &Harness) {
    let marks = attached_dir(h).with_file_name("copied");
    common::eventually("the marks went", || std::fs::read_dir(&marks).into_iter().flatten().flatten().all(|machine| files_in(&machine.path()) == 0));
}

#[test]
fn a_deleted_threads_copies_on_another_machine_go_too() {
    use crate::machine_common::{MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", pc_config(), pc.dialer());
    let (project, t, there) = copied(&h, &pc);
    let other = Id::new();
    h.send(send_files(other, project, "and it", vec![], vec![file("b.txt", b"b")]));
    h.wait_thread(other, |v| v.state == ThreadState::Active);
    h.send(Command::DeleteThread { thread: t });
    eventually_gone(&there);
    // Another thread's stay until its project is removed.
    let others = pc.paths.attached_dir().join(other.to_string());
    assert!(others.join("b.txt").is_file());
    h.send(Command::RemoveProject { project });
    eventually_gone(&others);
    eventually_gone(&attached_dir(&h).join(other.to_string()));
    nothing_owed(&h);
}

#[test]
fn a_machine_that_was_away_deletes_the_copies_once_it_is_back() {
    use crate::machine_common::{Gate, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let h = Harness::with_config("turn", pc_config(), gate.dialer());
    let (_, t, there) = copied(&h, &pc);
    gate.close();
    gate.cut.cut();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC" && !m.connected)));
    h.send(Command::DeleteThread { thread: t });
    h.settle(std::time::Duration::from_millis(200));
    assert!(there.join("data.csv").is_file());
    gate.open();
    h.send(Command::ReconnectMachine { name: "PC".into() });
    eventually_gone(&there);
    nothing_owed(&h);
}

#[test]
fn copies_of_a_thread_the_machine_has_itself_stay() {
    use crate::machine_common::{MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", pc_config(), pc.dialer());
    let (_, t, there) = copied(&h, &pc);
    // Moved there: the Kapelle of that computer has it now.
    let store = kapelle_core::store::Store::open(&pc.paths.database()).unwrap();
    let mut project = h.sidebar().0.remove(0);
    let mut thread = h.thread(t);
    (project.id, thread.project) = (Id::new(), project.id);
    thread.project = project.id;
    store.put_project(&project).unwrap();
    store.put_thread(&thread).unwrap();
    h.send(Command::DeleteThread { thread: t });
    eventually_gone(&attached_dir(&h).join(t.to_string()));
    nothing_owed(&h);
    assert!(there.join("data.csv").is_file());
}

#[test]
fn a_folder_put_elsewhere_leaves_no_copies() {
    use crate::machine_common::{MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", pc_config(), pc.dialer());
    let (project, t, there) = copied(&h, &pc);
    h.wait_thread(t, |v| !v.turn_running);
    let here = h.project_dir().join("sub");
    std::fs::create_dir_all(&here).unwrap();
    h.send(Command::SetProjectPlace { project, machine: None, path: here });
    eventually_gone(&there);
    assert!(attached_dir(&h).join(t.to_string()).join("data.csv").is_file(), "its own stay");
    nothing_owed(&h);
}

#[test]
fn a_pc_too_old_to_delete_the_copies_is_told_again() {
    use crate::machine_common::{BeforeSecrets, MACHINE, Pc};
    let pc = Pc::start(MACHINE);
    let older = BeforeSecrets::dropping_files(&pc);
    let h = Harness::with_config("turn", pc_config(), older.dialer());
    let (_, t, there) = copied(&h, &pc);
    h.send(Command::DeleteThread { thread: t });
    eventually_gone(&attached_dir(&h).join(t.to_string()));
    h.settle(std::time::Duration::from_millis(200));
    assert!(there.join("data.csv").is_file());
    let marks = attached_dir(&h).with_file_name("copied").join(MACHINE.to_string());
    assert_eq!(files_in(&marks), 1, "still owed");
}
