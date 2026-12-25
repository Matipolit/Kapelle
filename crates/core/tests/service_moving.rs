//! Changing where a project runs: its folder put elsewhere, and its threads given to another
//! service, part by part, with the test carrying them as the window does.

use crate::common;
use crate::machine_common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use kapelle_core::access::Identity;
use kapelle_core::config::Allows;
use kapelle_core::files::base64;
use kapelle_core::model::{AttachedFile, Id, Item, ItemBody, QueuedMessage, TaskEnd, TaskLink, Thread, ThreadState};
use kapelle_core::protocol::{Command, Event, MovedFile, MovedKind, ThreadPart};
use kapelle_core::service;
use kapelle_core::store::Store;
use machine_common::{MACHINE, Pc};
use serde_json::json;

/// Puts `project`'s folder at `path`, and says how that went.
pub fn place(h: &Harness, project: Id, machine: Option<&str>, path: &Path) -> Option<String> {
    h.send(Command::SetProjectPlace { project, machine: machine.map(String::from), path: path.into() });
    let Event::ProjectPlaced { problem, .. } = h.wait(|e| matches!(e, Event::ProjectPlaced { project: placed, .. } if *placed == project)) else { unreachable!() };
    problem
}

pub fn export(h: &Harness, thread: Id, part: u32) -> Result<ThreadPart, String> {
    h.send(Command::ExportThread { thread, part });
    match h.wait(|e| matches!(e, Event::ThreadExported { thread: given, .. } if *given == thread)) {
        Event::ThreadExported { part: Some(part), .. } => Ok(*part),
        Event::ThreadExported { problem, .. } => Err(problem.expect("one or the other")),
        _ => unreachable!(),
    }
}

/// Whether the thread is there whole.
pub fn import(h: &Harness, project: Id, thread: Id, part: ThreadPart) -> Result<bool, String> {
    h.send(Command::ImportThread { project, thread, part: Box::new(part) });
    match h.wait(|e| matches!(e, Event::ThreadImported { thread: taken, .. } if *taken == thread)) {
        Event::ThreadImported { problem: Some(problem), .. } => Err(problem),
        Event::ThreadImported { done, .. } => Ok(done),
        _ => unreachable!(),
    }
}

/// Gives `thread` to `to`'s `project`; it isn't removed from `from`. Its digest, and how many parts
/// there were.
fn copy(from: &Harness, to: &Harness, project: Id, thread: Id) -> (String, u32) {
    let mut digest = String::new();
    for number in 0.. {
        let part = export(from, thread, number).unwrap();
        if number == 0 {
            digest = part.digest.clone();
        }
        if import(to, project, thread, part).unwrap() {
            return (digest, number + 1);
        }
    }
    unreachable!()
}

pub fn carry(from: &Harness, to: &Harness, project: Id, thread: Id) -> u32 {
    let (digest, parts) = copy(from, to, project, thread);
    from.send(Command::ThreadMoved { thread, digest });
    from.wait(|e| matches!(e, Event::Sidebar { threads, .. } if !threads.iter().any(|view| view.thread.id == thread)));
    parts
}

/// A thread of `h`'s project with one turn done.
fn a_thread(h: &Harness, text: &str) -> Id {
    let thread = Id::new();
    h.send(send(thread, h.project(), text));
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    thread
}

/// What was said in `thread`, by whom, in order.
fn said(h: &Harness, thread: Id) -> Vec<String> {
    let text = |item: &Item| match &item.body {
        ItemBody::UserMessage { text } => Some(format!("user: {text}")),
        ItemBody::AssistantMessage { text, .. } => Some(format!("agent: {text}")),
        ItemBody::Notice { text, .. } => Some(format!("kapelle: {text}")),
        _ => None,
    };
    items(h, thread).iter().filter_map(text).collect()
}

fn folder(h: &Harness, name: &str) -> PathBuf {
    let folder = h.project_dir().with_file_name(name);
    std::fs::create_dir(&folder).unwrap();
    folder
}

const HANDED: &str = "Kapelle gave the agent the thread's history.";

// ---- The folder

#[test]
fn a_moved_folder_starts_its_next_turn_there_with_the_history() {
    let h = Harness::new("turn");
    let t = a_thread(&h, "first");
    assert!(h.thread(t).session.is_some());
    let elsewhere = folder(&h, "clone");
    assert_eq!(place(&h, h.project(), None, &elsewhere), None);
    let (projects, _) = h.sidebar();
    assert_eq!((projects.len(), &projects[0].path), (1, &elsewhere));
    assert_eq!(h.thread(t).session, None);
    h.send(send(t, h.project(), "second"));
    h.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.session.is_some());
    let argv = session_argvs(&h.log()).pop().unwrap();
    assert!(argv.iter().any(|arg| arg == "--session-id") && !argv.iter().any(|arg| arg == "--resume"), "{argv:?}");
    assert_eq!(session_cwds(&h.log()).last().map(String::as_str), elsewhere.to_str());
    let sent = user_texts(&h.log()).pop().unwrap();
    assert!(sent.starts_with("<thread-history>") && sent.contains("User: first") && sent.ends_with("second"), "{sent}");
    assert!(said(&h, t).contains(&format!("kapelle: {HANDED}")));
}

#[test]
fn a_folder_that_isnt_there_or_is_a_project_moves_nothing() {
    let h = Harness::new("turn");
    let other = folder(&h, "other");
    h.send(Command::AddProject { path: other.clone(), profile: None, machine: None, screen: false });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let missing = h.project_dir().with_file_name("missing");
    assert_eq!(place(&h, h.project(), None, &missing), Some(format!("{} isn't a folder.", missing.display())));
    assert_eq!(place(&h, h.project(), None, &other), Some(format!("{} is a project already: other.", other.display())));
    assert_eq!(place(&h, h.project(), Some("Nowhere"), &other), Some("No computer is named Nowhere in Kapelle's settings.".into()));
    assert!(h.sidebar().0.iter().any(|project| project.id == h.project() && project.path == h.project_dir()));
}

#[test]
fn a_busy_project_isnt_moved() {
    let h = Harness::new("question");
    let t = Id::new();
    h.send(send(t, h.project(), "ask me"));
    h.wait_thread(t, |view| view.needs_user);
    let elsewhere = folder(&h, "clone");
    assert_eq!(place(&h, h.project(), None, &elsewhere), Some("Threads of project are working: stop them, or wait until they finish.".into()));
    let refused = export(&h, t, 0).unwrap_err();
    assert!(refused.contains("is working: stop it"), "{refused}");
    h.send(Command::Stop { thread: t });
    h.wait_thread(t, |view| view.state == ThreadState::Active);
    assert_eq!(place(&h, h.project(), None, &elsewhere), None);
}

#[test]
fn a_folder_goes_to_another_computer_and_back() {
    let pc = Pc::start(MACHINE);
    let there = pc.folder("clone");
    let h = Harness::with_config("turn", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer());
    let t = a_thread(&h, "first");
    let missing = place(&h, h.project(), Some("PC"), &there.join("missing")).unwrap();
    assert!(missing.contains("missing"), "{missing}");
    assert_eq!(place(&h, h.project(), Some("PC"), &there), None);
    let project = h.sidebar().0[0].clone();
    assert_eq!((project.id, project.machine, &project.path), (h.project(), MACHINE, &there));
    h.send(send(t, h.project(), "second"));
    h.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.session.is_some());
    // As any project there: from a stand-in, with Kapelle's tools.
    assert_eq!(session_cwds(&h.log()).last().map(String::as_str), h.stand_in(h.project()).to_str());
    assert!(user_texts(&h.log()).pop().unwrap().starts_with("<thread-history>"));
    // The same thread's third turn, back here.
    assert_eq!(place(&h, h.project(), None, &h.project_dir()), None);
    eventually("the stand-in is gone", || !h.stand_in(h.project()).exists());
    h.send(send(t, h.project(), "third"));
    h.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.session.is_some());
    assert_eq!(session_cwds(&h.log()).last().map(String::as_str), h.project_dir().to_str());
    assert_eq!(said(&h, t).iter().filter(|line| line.starts_with("user: ")).count(), 3);
}

// ---- The threads

#[test]
fn a_thread_goes_to_another_service_and_back_with_its_ids() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    laptop.send(Command::RenameThread { thread: t, title: "The beds".into() });
    laptop.wait_thread(t, |view| view.thread.title == "The beds");
    let before = items(&laptop, t);
    assert_eq!(carry(&laptop, &pc, pc.project(), t), 1);

    let after = items(&pc, t);
    assert_eq!(after[..before.len()], before[..], "every item, under its id");
    let host = kapelle_core::access::pairing::host_name();
    assert_eq!(said(&pc, t).last().unwrap(), &format!("kapelle: Moved to {host}: its agent goes on with the history Kapelle gave it."));
    let thread = pc.thread(t);
    assert_eq!((thread.title.as_str(), thread.project, thread.session.clone()), ("The beds", pc.project(), None));
    // It goes on there.
    pc.send(send(t, pc.project(), "second"));
    pc.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.session.is_some());
    assert!(user_texts(&pc.log()).pop().unwrap().contains("User: first"));

    // And back, with what was said there.
    let before = items(&pc, t);
    carry(&pc, &laptop, laptop.project(), t);
    assert_eq!(items(&laptop, t)[..before.len()], before[..]);
    assert!(!pc.database().with_file_name("arriving").exists() || std::fs::read_dir(pc.database().with_file_name("arriving")).unwrap().next().is_none());
}

#[test]
fn its_images_and_files_go_along() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = Id::new();
    // Longer than a piece, and than a part.
    let log: Vec<u8> = (0..7 << 20).map(|n: u32| (n % 251) as u8).collect();
    let file = AttachedFile { name: "build & run.log".into(), data: base64(&log) };
    let Command::Send { thread, project, text, model, permission_mode, profile, .. } = send(t, laptop.project(), "look") else { unreachable!() };
    laptop.send(Command::Send { thread, project, text, images: vec![png()], files: vec![file], model, permission_mode, profile });
    laptop.wait_thread(t, |view| view.state == ThreadState::Active);
    assert!(carry(&laptop, &pc, pc.project(), t) > 1);

    let attached = pc.paths().attached_dir().join(t.to_string()).join("build & run.log");
    assert!(std::fs::read(&attached).unwrap() == log, "byte for byte");
    let pasted: Vec<PathBuf> = std::fs::read_dir(pc.pasted_dir()).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(pasted.len(), 1);
    assert_eq!(base64(&std::fs::read(&pasted[0]).unwrap()), PNG_BASE64);
    let first = said(&pc, t).remove(0);
    assert!(first.contains(pasted[0].to_str().unwrap()) && !first.contains(laptop.paths().data_dir.to_str().unwrap()), "{first}");
    // Where its agent finds it now.
    pc.send(send(t, pc.project(), "again"));
    pc.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.session.is_some());
    let sent = user_texts(&pc.log()).pop().unwrap();
    assert!(sent.contains(&format!("at {}", attached.display())), "{sent}");
    assert!(!laptop.paths().attached_dir().join(t.to_string()).exists(), "they went with it");
}

/// A thread like `like`, written into the database of `h` while it is stopped.
fn thread_like(like: &Thread, title: &str) -> Thread {
    Thread { id: Id::new(), title: title.into(), session: None, ..like.clone() }
}

fn message(thread: Id, text: String) -> Item {
    Item { id: Id::new(), thread, parent: None, created_at: 1, updated_at: 1, body: ItemBody::AssistantMessage { text, streaming: false } }
}

#[test]
fn a_task_and_what_waits_go_with_the_thread() {
    let (mut laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let like = laptop.thread(t);
    laptop.stop();
    let task = Thread { task: Some(TaskLink { parent: t, title: "Count".into(), item: None, ended: Some(TaskEnd::Done), told: true }), ..thread_like(&like, "Count") };
    {
        let store = Store::open(&laptop.database()).unwrap();
        store.put_thread(&task).unwrap();
        store.append_item(&message(task.id, "3 files".into())).unwrap();
        store.put_queued(&QueuedMessage { id: Id::new(), thread: t, text: "next".into(), held: true, created_at: 1, note: None }).unwrap();
    }
    laptop.restart();
    laptop.wait(|e| matches!(e, Event::Sidebar { .. }));
    assert_eq!(export(&laptop, task.id, 0).unwrap_err(), "A task goes with the thread it is of.");
    carry(&laptop, &pc, pc.project(), t);
    assert!(laptop.sidebar().1.is_empty(), "both went");
    assert_eq!(pc.thread(task.id).task.map(|link| (link.parent, link.ended, link.told)), Some((t, Some(TaskEnd::Done), true)));
    assert_eq!(said(&pc, task.id), ["agent: 3 files"]);
    pc.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { queue, .. } = pc.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    assert_eq!(queue.iter().map(|message| (message.text.as_str(), message.held)).collect::<Vec<_>>(), [("next", true)]);
}

#[test]
fn a_long_thread_goes_in_parts() {
    let (mut laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    laptop.stop();
    let long: Vec<Item> = (0..120).map(|n| message(t, format!("{n} {}", "x".repeat(250_000)))).collect();
    {
        let store = Store::open(&laptop.database()).unwrap();
        long.iter().for_each(|item| store.append_item(item).unwrap());
    }
    laptop.restart();
    laptop.wait(|e| matches!(e, Event::Sidebar { .. }));
    // 30 MB: each part far from what a connection takes in one message.
    let mut most = 0;
    for number in 0.. {
        let part = export(&laptop, t, number).unwrap();
        most = most.max(serde_json::to_vec(&part).unwrap().len());
        if import(&pc, pc.project(), t, part).unwrap() {
            assert!(number >= 6, "{number} parts");
            break;
        }
    }
    assert!(most < 8 << 20, "{most} bytes");
    let there = items(&pc, t);
    assert!(there.windows(long.len()).any(|items| items == long), "all of it, in order");
}

#[test]
fn a_moving_thread_takes_no_message() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let at = laptop.thread(t).last_activity_at;
    let (digest, _) = copy(&laptop, &pc, pc.project(), t);
    laptop.send(send(t, laptop.project(), "wait for me"));
    let Event::SendFailed { text, message, .. } = laptop.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert_eq!((text.as_str(), message.as_str()), ("wait for me", "This thread is moving to another computer."));
    laptop.send(Command::DeleteThread { thread: t });
    laptop.wait(|e| matches!(e, Event::Problem { message } if message == "This thread is moving to another computer."));
    // Given up: it takes them again.
    laptop.send(Command::KeepThread { thread: t });
    laptop.send(send(t, laptop.project(), "second"));
    laptop.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    // And what was said since isn't lost to a removal that comes late.
    laptop.send(Command::ThreadMoved { thread: t, digest });
    let Event::Problem { message } = laptop.wait(|e| matches!(e, Event::Problem { .. })) else { unreachable!() };
    assert!(message.contains("went on here since it was moved"), "{message}");
    assert_eq!(said(&laptop, t).iter().filter(|line| line.starts_with("user: ")).count(), 2);
}

#[test]
fn a_thread_already_there_is_said_to_be() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let at = laptop.thread(t).last_activity_at;
    copy(&laptop, &pc, pc.project(), t);
    laptop.send(Command::KeepThread { thread: t });
    // It went on there: still it came whole, and what is here is what left.
    pc.send(send(t, pc.project(), "there"));
    pc.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    let before = items(&pc, t).len();
    assert_eq!(import(&pc, pc.project(), t, export(&laptop, t, 0).unwrap()), Ok(true));
    assert_eq!(items(&pc, t).len(), before, "not brought in again");
    // It went on on both: nothing says which is the thread.
    laptop.send(Command::KeepThread { thread: t });
    laptop.send(send(t, laptop.project(), "here"));
    laptop.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    let refused = import(&pc, pc.project(), t, export(&laptop, t, 0).unwrap()).unwrap_err();
    assert!(refused.contains("went on on both computers"), "{refused}");
}

#[test]
fn a_copy_nobody_touched_is_replaced_by_the_thread_as_it_went_on() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let at = laptop.thread(t).last_activity_at;
    copy(&laptop, &pc, pc.project(), t);
    // The move was cut there, and the user went on here.
    laptop.send(Command::KeepThread { thread: t });
    laptop.send(send(t, laptop.project(), "here"));
    laptop.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    let before = items(&laptop, t);
    carry(&laptop, &pc, pc.project(), t);
    let there = items(&pc, t);
    assert_eq!(there[..before.len()], before[..], "all that was said here");
    assert_eq!(there.len(), before.len() + 1, "once, with where it moved");
    assert_eq!(pc.sidebar().1.iter().filter(|view| view.thread.id == t).count(), 1);
}

#[test]
fn an_older_copy_never_replaces_a_newer_one() {
    let (a, b, c) = (Harness::new("turn"), Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&a, "first");
    let at = a.thread(t).last_activity_at;
    // Cut on its way from A to B: both have it.
    copy(&a, &b, b.project(), t);
    a.send(Command::KeepThread { thread: t });
    // It goes on on B, and moves whole to C.
    b.send(send(t, b.project(), "said on B"));
    b.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    carry(&b, &c, c.project(), t);
    let before = items(&c, t);
    // A's is given to C. C's is as it came, and has what A's hasn't.
    let refused = import(&c, c.project(), t, export(&a, t, 0).unwrap()).unwrap_err();
    assert!(refused.contains("went on on both computers"), "{refused}");
    assert_eq!(items(&c, t), before);
    assert!(said(&c, t).contains(&"user: said on B".to_string()));
}

#[test]
fn who_has_the_replaced_copy_open_goes_on_seeing_it() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let at = laptop.thread(t).last_activity_at;
    copy(&laptop, &pc, pc.project(), t);
    laptop.send(Command::KeepThread { thread: t });
    items(&pc, t);
    laptop.send(send(t, laptop.project(), "here"));
    laptop.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
    copy(&laptop, &pc, pc.project(), t);
    let says = |item: &Item, said: &str| matches!(&item.body, ItemBody::UserMessage { text } if text == said);
    // Opened anew by itself, in the course of the move.
    assert!(pc.has_seen(|e| matches!(e, Event::ThreadOpened { items, .. } if items.iter().any(|item| says(item, "here")))));
    pc.send(send(t, pc.project(), "there"));
    pc.wait(|e| matches!(e, Event::ItemAdded { item } if says(item, "there")));
}

#[test]
fn what_was_said_in_a_task_since_isnt_lost() {
    let (mut laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = a_thread(&laptop, "first");
    let like = laptop.thread(t);
    laptop.stop();
    let task = Thread { task: Some(TaskLink { parent: t, title: "Count".into(), item: None, ended: Some(TaskEnd::Done), told: true }), ..thread_like(&like, "Count") };
    let open = |laptop: &Harness| Store::open(&laptop.database()).unwrap();
    open(&laptop).put_thread(&task).unwrap();
    laptop.restart();
    laptop.wait(|e| matches!(e, Event::Sidebar { .. }));
    let (first, _) = copy(&laptop, &pc, pc.project(), t);
    // Cut there. Something is said in the task, and the thread it is of says nothing of it.
    laptop.stop();
    open(&laptop).append_item(&message(task.id, "3 files, and a fourth".into())).unwrap();
    laptop.restart();
    laptop.wait(|e| matches!(e, Event::Sidebar { .. }));
    assert_eq!(laptop.thread(t).last_activity_at, like.last_activity_at);
    // A removal that comes late takes nothing.
    laptop.send(Command::ThreadMoved { thread: t, digest: first });
    laptop.wait(|e| matches!(e, Event::Problem { message } if message.contains("went on here")));
    assert_eq!(laptop.sidebar().1.len(), 2);
    // Moved again, it goes along.
    carry(&laptop, &pc, pc.project(), t);
    assert_eq!(said(&pc, task.id), ["agent: 3 files, and a fourth"]);
}

#[test]
fn a_mover_that_leaves_lets_the_thread_go_on() {
    let me = Identity::generate();
    let port = crate::service_access::free_port();
    let h = crate::service_access::host(port, &[&me]);
    let t = a_thread(&h, "first");
    let mut c = crate::service_access::connected(&h, port, me);
    c.send(Command::ExportThread { thread: t, part: 0 });
    // Told to it alone.
    c.wait(|e| matches!(e, Event::ThreadExported { part: Some(_), .. }));
    assert!(!h.has_seen(|e| matches!(e, Event::ThreadExported { .. })));
    let at = h.thread(t).last_activity_at;
    h.send(send(t, h.project(), "too soon"));
    h.wait(|e| matches!(e, Event::SendFailed { .. }));
    drop(c);
    crate::service_access::view(&h, |view| view.paired.iter().all(|paired| paired.connected == 0));
    h.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().all(|paired| paired.connected == 0)));
    h.send(send(t, h.project(), "second"));
    h.wait_thread(t, |view| view.state == ThreadState::Active && view.thread.last_activity_at > at);
}

#[test]
fn a_thread_whose_title_is_being_written_waits_for_it() {
    let (laptop, pc) = (Harness::new("title_slow"), Harness::new("turn"));
    let t = Id::new();
    laptop.send(send(t, laptop.project(), "fix the list"));
    laptop.wait_thread(t, |view| !view.turn_running);
    assert_eq!(laptop.thread(t).title, "fix the list", "its title isn't written yet");
    carry(&laptop, &pc, pc.project(), t);
    assert_ne!(pc.thread(t).title, "fix the list");
}

#[test]
fn an_import_given_up_leaves_nothing() {
    let (laptop, mut pc) = (Harness::new("turn"), Harness::new("turn"));
    let t = Id::new();
    let Command::Send { thread, project, text, model, permission_mode, profile, .. } = send(t, laptop.project(), "look") else { unreachable!() };
    let file = AttachedFile { name: "a.log".into(), data: base64(&vec![7; 6 << 20]) };
    laptop.send(Command::Send { thread, project, text, images: Vec::new(), files: vec![file], model, permission_mode, profile });
    laptop.wait_thread(t, |view| view.state == ThreadState::Active);
    let first = export(&laptop, t, 0).unwrap();
    assert!(!first.last);
    assert_eq!(import(&pc, pc.project(), t, first.clone()), Ok(false));
    let aside = pc.paths().data_dir.join("arriving").join(t.to_string());
    assert!(aside.exists() && !pc.sidebar().1.iter().any(|view| view.thread.id == t));
    // A part out of turn ends it.
    let third = ThreadPart { part: 2, last: true, ..ThreadPart::default() };
    assert!(import(&pc, pc.project(), t, third).unwrap_err().contains("interrupted"));
    assert!(!aside.exists());
    // And what a Kapelle that ended meanwhile left goes as it starts.
    assert_eq!(import(&pc, pc.project(), t, first), Ok(false));
    std::fs::create_dir_all(&aside).unwrap();
    pc.restart();
    pc.wait(|e| matches!(e, Event::Sidebar { .. }));
    assert!(!aside.exists() && !pc.paths().attached_dir().join(t.to_string()).exists());
}

#[test]
fn a_part_cant_write_elsewhere() {
    let (laptop, pc) = (Harness::new("turn"), Harness::new("turn"));
    let (t, theirs) = (a_thread(&laptop, "first"), a_thread(&pc, "mine"));
    let first = export(&laptop, t, 0).unwrap();
    let file = |folder: &str, name: &str| MovedFile { kind: MovedKind::Attached, folder: folder.into(), name: name.into(), data: base64(b"x") };
    let with = |files: Vec<MovedFile>| ThreadPart { files, ..first.clone() };
    for (folder, name) in [("..", "config.json"), (&*t.to_string(), "../../x"), (&*t.to_string(), "/tmp/kapelle-x")] {
        assert_eq!(import(&pc, pc.project(), t, with(vec![file(folder, name)])), Err("A file of the thread has a name Kapelle doesn't take.".into()));
    }
    // Not over another thread's, nor in its folder.
    let stolen = ThreadPart { threads: vec![Thread { id: theirs, ..first.threads[0].clone() }], ..first.clone() };
    assert!(import(&pc, pc.project(), theirs, stolen).unwrap_err().contains("already"));
    // Nor in a later part, once the first was let in.
    for later in [
        ThreadPart { part: 1, threads: vec![Thread { id: theirs, ..first.threads[0].clone() }], last: true, ..ThreadPart::default() },
        ThreadPart { part: 1, queue: vec![QueuedMessage { id: Id::new(), thread: theirs, text: "x".into(), held: true, created_at: 1, note: None }], last: true, ..ThreadPart::default() },
    ] {
        assert_eq!(import(&pc, pc.project(), t, ThreadPart { last: false, ..first.clone() }), Ok(false));
        assert_eq!(import(&pc, pc.project(), t, later), Err("Only the first part of a thread names it.".into()));
    }
    // Nor under a task's name.
    let as_task = Thread { id: theirs, task: Some(TaskLink { parent: t, title: "x".into(), item: None, ended: None, told: false }), ..first.threads[0].clone() };
    let with_it = ThreadPart { threads: vec![first.threads[0].clone(), as_task], ..first.clone() };
    assert!(import(&pc, pc.project(), t, with_it).unwrap_err().contains("already"));
    assert_eq!(pc.thread(theirs).title, "mine");
    let items = vec![message(theirs, "I said this".into())];
    assert_eq!(import(&pc, pc.project(), t, ThreadPart { items, ..first.clone() }), Err("A thread comes with its own messages only.".into()));
    assert_eq!(import(&pc, pc.project(), t, with(vec![file(&theirs.to_string(), "x")])), Ok(true));
    assert!(!pc.paths().attached_dir().join(theirs.to_string()).exists());
    assert_eq!(said(&pc, theirs).iter().filter(|line| line.contains("I said this")).count(), 0);
}

#[test]
fn a_moved_project_goes_only_when_it_is_empty() {
    let h = Harness::new("turn");
    let t = a_thread(&h, "first");
    h.send(Command::ProjectMoved { project: h.project() });
    h.settle(Duration::from_millis(100));
    assert_eq!(h.sidebar().0.len(), 1);
    h.send(Command::DeleteThread { thread: t });
    h.send(Command::ProjectMoved { project: h.project() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.is_empty()));
    assert!(h.project_dir().is_dir());
}

#[test]
fn a_key_without_add_projects_moves_nothing() {
    let me = Identity::generate();
    let port = crate::service_access::free_port();
    let device = json!({ "name": "phone", "key": me.key().to_string(), "paired": 0, "may": Allows { steer: true, files: true, projects: false } });
    let config = json!({ "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{port}"), "devices": [device] } });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    let t = a_thread(&h, "first");
    let mut c = crate::service_access::connected(&h, port, me);
    let why = |problem: &Option<String>| problem.as_ref().is_some_and(|problem| problem.contains("add projects"));
    c.send(Command::SetProjectPlace { project: h.project(), machine: None, path: "/".into() });
    c.wait(|e| matches!(e, Event::ProjectPlaced { problem, .. } if why(problem)));
    c.send(Command::ExportThread { thread: t, part: 0 });
    c.wait(|e| matches!(e, Event::ThreadExported { part: None, problem, .. } if why(problem)));
    c.send(Command::ImportThread { project: h.project(), thread: t, part: Box::default() });
    c.wait(|e| matches!(e, Event::ThreadImported { done: false, problem, .. } if why(problem)));
    c.send(Command::ThreadMoved { thread: t, digest: String::new() });
    c.wait(|e| matches!(e, Event::Problem { message } if message.contains("add projects")));
    assert!(h.sidebar().1.iter().any(|view| view.thread.id == t));
}

// ---- The whole move, as the window does it

mod by_the_window {
    use super::*;
    use crate::service_access::machine_service_of;
    use crate::service_sections::{Two, Window, paired};

    use std::time::Instant;

    use kapelle_core::model::Project;
    use kapelle_core::window::computers::Origin;
    use kapelle_core::window::moving::{MoveState, Moving, Seen, Wanted};

    /// A window on the laptop with a connection to the PC, moving a project between them.
    struct Mover {
        two: Two,
        window: Window,
        seen_here: usize,
        /// The PC's sidebar as last said.
        pc: Seen,
    }

    fn mover(may: Allows) -> Mover {
        let two = paired(may);
        let mut window = Window::new(two.me.clone());
        window.computers.sync(std::slice::from_ref(&two.host));
        let mut mover = Mover { seen_here: 0, pc: Seen::default(), two, window };
        mover.connected();
        mover
    }

    impl Mover {
        fn there(&self) -> Origin {
            Origin::Computer(self.two.host.key.to_string())
        }

        fn connected(&mut self) {
            let (_, event) = self.window.wait(|e| matches!(e, Event::Sidebar { projects, .. } if !projects.is_empty()));
            self.pc = seen(&event);
        }

        fn here(&self) -> Seen {
            self.two.laptop.settle(Duration::ZERO);
            seen(&self.two.laptop.seen_or_wait(|e| matches!(e, Event::Sidebar { .. })))
        }

        fn wanted(&self, project: &Project, to_pc: bool, machine: Option<(&str, Id)>, path: &Path) -> Wanted {
            let (from, to) = if to_pc { (Origin::Here, self.there()) } else { (self.there(), Origin::Here) };
            let to_name = if to_pc { "PC" } else { "this computer" }.to_string();
            Wanted { project: project.clone(), from, to, to_name, other_name: "PC".into(), machine: machine.map(|(name, id)| (name.to_string(), id)), path: path.display().to_string(), profile: None }
        }

        /// Runs the move until it is over, or `cut` says to leave it there, given each command
        /// before it is sent.
        fn run(&mut self, wanted: Wanted, cut: impl Fn(&Command) -> bool) -> MoveState {
            let (here, pc) = (self.here(), self.pc.clone());
            let (from, to) = if wanted.from == Origin::Here { (here, pc) } else { (pc, here) };
            self.seen_here = self.two.laptop.history().len();
            let (mut moving, commands) = Moving::begin(wanted, from, to);
            let mut commands: std::collections::VecDeque<_> = commands.into();
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                while let Some((origin, command)) = commands.pop_front() {
                    if cut(&command) {
                        return moving.state().clone();
                    }
                    match origin {
                        Origin::Here => self.two.laptop.send(command),
                        Origin::Computer(key) => self.window.computers.send(&key, command),
                    }
                }
                if !matches!(moving.state(), MoveState::Going { .. }) {
                    return moving.state().clone();
                }
                assert!(Instant::now() < until, "the move got no further: {:?}", moving.state());
                self.two.laptop.settle(Duration::from_millis(5));
                let news = self.two.laptop.history()[self.seen_here..].to_vec();
                self.seen_here += news.len();
                for event in news {
                    commands.extend(moving.take(&Origin::Here, &event));
                }
                while let Some((origin, event)) = self.window.try_next() {
                    if matches!(event, Event::Sidebar { .. }) {
                        self.pc = seen(&event);
                    }
                    commands.extend(moving.take(&origin, &event));
                }
            }
        }

        /// The threads in the PC's `project`, and in the laptop's, by the services themselves.
        fn on(&self, h: &Harness, title: &str) -> Vec<Id> {
            h.settle(Duration::from_millis(100));
            let (projects, threads) = h.sidebar();
            let Some(project) = projects.iter().find(|project| project.title == title) else { return Vec::new() };
            let mut ids: Vec<Id> = threads.iter().filter(|view| view.thread.project == project.id).map(|view| view.thread.id).collect();
            ids.sort();
            ids
        }
    }

    fn seen(event: &Event) -> Seen {
        let Event::Sidebar { projects, threads, here, .. } = event else { unreachable!() };
        Seen { projects: projects.clone(), threads: threads.clone(), here: *here }
    }

    fn sorted(mut ids: Vec<Id>) -> Vec<Id> {
        ids.sort();
        ids
    }

    fn named(h: &Harness, title: &str) -> Project {
        h.sidebar().0.into_iter().find(|project| project.title == title).unwrap_or_else(|| panic!("no {title}"))
    }

    /// The laptop's project, renamed and coloured, with `count` threads.
    fn beds(h: &Harness, count: usize) -> (Project, Vec<Id>) {
        h.send(Command::RenameProject { project: h.project(), title: "Beds".into() });
        h.send(Command::SetProjectColor { project: h.project(), color: 5 });
        let threads = (0..count).map(|n| a_thread(h, &format!("thread {n}"))).collect();
        h.settle(Duration::from_millis(50));
        (named(h, "Beds"), sorted(threads))
    }

    #[test]
    fn a_projects_agent_moves_to_the_pc_and_back() {
        let mut m = mover(Allows { steer: true, files: true, projects: true });
        let _service = machine_service_of(&m.two.pc, pc_id(&m), tempfile::tempdir().unwrap().path());
        let (project, threads) = beds(&m.two.laptop, 3);
        let before: Vec<Vec<Item>> = threads.iter().map(|t| items(&m.two.laptop, *t)).collect();
        let clone = folder(&m.two.pc, "clone");
        let wanted = m.wanted(&project, true, None, &clone);
        assert_eq!(m.run(wanted, |_| false), MoveState::Done);
        assert_eq!(m.on(&m.two.pc, "Beds"), threads);
        eventually("it is gone from the laptop", || !m.two.laptop.sidebar().0.iter().any(|known| known.id == project.id));
        assert!(m.two.laptop.sidebar().1.is_empty());
        let there = named(&m.two.pc, "Beds");
        assert_eq!((there.color, there.path.as_path(), there.screen), (Some(5), clone.as_path(), true));
        for (thread, before) in threads.iter().zip(&before) {
            assert_eq!(items(&m.two.pc, *thread)[..before.len()], before[..]);
        }

        // Back, its folder still on the PC: "files on PC".
        let machine = kapelle_core::config::Config::load(&m.two.laptop.config_file()).machines.into_iter().next().expect("the PC holds folders for this one").name;
        let wanted = m.wanted(&there, false, Some((&machine, there.machine)), &clone);
        assert_eq!(m.run(wanted, |_| false), MoveState::Done);
        assert_eq!(m.on(&m.two.laptop, "Beds"), threads);
        eventually("it is gone from the PC", || !m.two.pc.sidebar().0.iter().any(|known| known.id == there.id));
        let back = named(&m.two.laptop, "Beds");
        assert_eq!((back.machine, back.path.as_path()), (there.machine, clone.as_path()));
        for (thread, before) in threads.iter().zip(&before) {
            assert_eq!(items(&m.two.laptop, *thread)[..before.len()], before[..]);
        }
    }

    fn pc_id(m: &Mover) -> Id {
        m.pc.here.expect("the PC said its id")
    }

    /// Each thread is on exactly one of the two.
    fn on_one_side(m: &Mover, threads: &[Id]) -> (usize, usize) {
        let (there, here) = (m.on(&m.two.pc, "Beds"), m.on(&m.two.laptop, "Beds"));
        assert_eq!(sorted(there.iter().chain(&here).copied().collect()), threads, "there {there:?}, here {here:?}");
        (there.len(), here.len())
    }

    #[test]
    fn a_move_cut_halfway_leaves_each_thread_on_one_side_and_is_finished_later() {
        let mut m = mover(Allows::PHONE);
        let (project, threads) = beds(&m.two.laptop, 3);
        let clone = folder(&m.two.pc, "clone");
        // The PC goes away as the second thread is about to be given to it.
        let wanted = m.wanted(&project, true, None, &clone);
        let given = std::cell::Cell::new(0);
        let state = m.run(wanted.clone(), |command| {
            given.set(given.get() + usize::from(matches!(command, Command::ImportThread { .. })));
            given.get() == 2
        });
        assert_eq!(state, MoveState::Going { total: 3, done: 1 });
        m.two.pc.restart();
        m.two.laptop.send(Command::KeepThread { thread: threads[0] });
        assert_eq!(on_one_side(&m, &threads), (1, 2));
        // Asked for again: the project is found there, and the rest goes.
        m.connected();
        assert_eq!(m.run(wanted, |_| false), MoveState::Done);
        assert_eq!(on_one_side(&m, &threads), (3, 0));
        assert_eq!(m.two.pc.sidebar().0.iter().filter(|project| project.title == "Beds").count(), 1);
    }

    #[test]
    fn a_move_cut_before_the_removal_is_finished_later() {
        let mut m = mover(Allows::PHONE);
        let (project, threads) = beds(&m.two.laptop, 2);
        let clone = folder(&m.two.pc, "clone");
        let wanted = m.wanted(&project, true, None, &clone);
        m.run(wanted.clone(), |command| matches!(command, Command::ThreadMoved { .. }));
        // For the moment it is on both; never on neither.
        assert_eq!((m.on(&m.two.pc, "Beds").len(), m.on(&m.two.laptop, "Beds")), (1, threads.clone()));
        let long = m.on(&m.two.pc, "Beds")[0];
        let count = items(&m.two.pc, long).len();
        assert_eq!(m.run(wanted, |_| false), MoveState::Done);
        assert_eq!(on_one_side(&m, &threads), (2, 0));
        assert_eq!(items(&m.two.pc, long).len(), count, "not brought in twice");
    }

    #[test]
    fn a_folder_that_isnt_there_moves_no_thread() {
        let mut m = mover(Allows::PHONE);
        let (project, threads) = beds(&m.two.laptop, 1);
        let missing = m.two.pc.project_dir().with_file_name("missing");
        let wanted = m.wanted(&project, true, None, &missing);
        let MoveState::Failed(why) = m.run(wanted, |_| false) else { panic!("it can't be done") };
        assert!(why.contains("isn't a folder"), "{why}");
        assert_eq!(m.on(&m.two.laptop, "Beds"), threads);
    }
}
