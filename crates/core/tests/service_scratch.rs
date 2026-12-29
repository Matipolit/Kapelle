//! Scratch chats: chats with no project, each in a folder of its own.

use crate::common;

use std::time::Duration;

use common::*;
use kapelle_core::model::{Id, ThreadState};
use kapelle_core::protocol::{Command, Event};

#[test]
fn commands_for_an_unsent_scratch_chat_are_listed_in_the_scratch_root() {
    let h = Harness::new("turn");
    h.send(Command::ListCommands { project: h.scratch(), provider: None });
    h.wait(|e| matches!(e, Event::Commands { project, .. } if *project == h.scratch()));
    let root = h.scratch_root();
    assert!(read_log(&h.log()).iter().any(|entry| entry["cwd"] == root.to_str().unwrap()), "{:?}", read_log(&h.log()));
}

#[test]
fn the_sidebar_names_this_computer_before_scratch_is_made() {
    // The window can't learn it from Scratch's project until a scratch chat is sent.
    let h = Harness::new("turn");
    h.send(Command::AddProject { path: h.project_dir().parent().unwrap().join("t3"), profile: None, machine: None, screen: false });
    let event = h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, here, .. } = event else { unreachable!() };
    assert!(!projects.iter().any(|p| p.scratch));
    assert_eq!(here, Some(projects.iter().find(|p| p.id == h.project()).unwrap().machine));
}

fn answered(h: &Harness, thread: Id) {
    h.wait_thread(thread, |view| view.thread.session.is_some() && !view.turn_running && view.state != ThreadState::Working);
}

#[test]
fn the_first_scratch_message_makes_the_project_and_a_folder() {
    let h = Harness::new("turn");
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "Check the LG TV"));
    answered(&h, thread);
    let (projects, _) = h.sidebar();
    let scratch = projects.iter().find(|p| p.id == h.scratch()).expect("Scratch is made");
    assert_eq!((scratch.title.as_str(), scratch.scratch, &scratch.path), ("Scratch", true, &h.scratch_root()));
    let folder = h.thread(thread).folder.expect("the chat has its own folder");
    assert_eq!(folder.parent().unwrap(), h.scratch_root());
    assert!(folder.file_name().unwrap().to_str().unwrap().contains("-check-the-lg-tv-"), "{folder:?}");
    assert_eq!(session_cwds(&h.log()), vec![folder.display().to_string()]);
}

#[test]
fn two_scratch_chats_get_two_folders() {
    let h = Harness::new("turn");
    let (one, two) = (Id::new(), Id::new());
    h.send(send(one, h.scratch(), "hello"));
    answered(&h, one);
    h.send(send(two, h.scratch(), "hello"));
    answered(&h, two);
    let (projects, _) = h.sidebar();
    assert_eq!(projects.iter().filter(|p| p.scratch).count(), 1);
    let (a, b) = (h.thread(one).folder.unwrap(), h.thread(two).folder.unwrap());
    assert_ne!(a, b);
    assert!(a.is_dir() && b.is_dir());
}

#[test]
fn a_scratch_chat_keeps_its_folder() {
    let h = Harness::new("turn");
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "first"));
    answered(&h, thread);
    let folder = h.thread(thread).folder.unwrap();
    // Its process is closed for idleness (300 ms here) and resumed by the next message.
    eventually("the idle process is closed", || closed_sessions(&h.log()) == 1);
    h.send(send(thread, h.scratch(), "second"));
    eventually("a second process", || session_cwds(&h.log()).len() == 2);
    assert_eq!(session_cwds(&h.log()), vec![folder.display().to_string(); 2]);
    assert_eq!(h.thread(thread).folder, Some(folder));
}

#[test]
fn a_scratch_chat_whose_folder_was_deleted_gets_it_back() {
    let h = Harness::new("turn");
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "first"));
    answered(&h, thread);
    let folder = h.thread(thread).folder.unwrap();
    eventually("the idle process is closed", || closed_sessions(&h.log()) == 1);
    std::fs::remove_dir(&folder).unwrap();
    h.send(send(thread, h.scratch(), "second"));
    eventually("a second process", || session_cwds(&h.log()).len() == 2);
    // The same folder, so Claude Code finds the conversation it filed under it.
    assert!(folder.is_dir());
    assert_eq!(session_cwds(&h.log())[1], folder.display().to_string());
}

#[test]
fn a_file_in_a_thread_with_its_own_folder() {
    let h = Harness::new("turn");
    let (scratch, thread) = (h.scratch(), Id::new());
    h.send(send(thread, scratch, "make notes"));
    answered(&h, thread);
    let folder = h.thread(thread).folder.unwrap();
    std::fs::write(folder.join("notes.md"), "# N\n").unwrap();
    let request = Id::new();
    h.send(Command::ReadFile { request, project: scratch, thread: Some(thread), target: "notes.md".into() });
    let Event::FileOpened { path, .. } = h.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request)) else {
        unreachable!()
    };
    assert_eq!(path, folder.join("notes.md"));
}

#[test]
fn a_refused_first_scratch_message_leaves_nothing() {
    let h = Harness::with_program("turn", "/nonexistent/claude".into());
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "hello"));
    h.wait(|e| matches!(e, Event::SendFailed { thread: t, .. } if *t == thread));
    // A sidebar sent after the refusal, to see what the service holds now.
    h.send(Command::RenameProject { project: h.project(), title: "after".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "after")));
    let (projects, threads) = h.sidebar();
    assert!(!projects.iter().any(|p| p.scratch), "{projects:?}");
    assert!(threads.is_empty());
    let left: Vec<_> = std::fs::read_dir(h.scratch_root()).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn the_scratch_project_cant_be_renamed_recoloured_or_removed() {
    let h = Harness::new("turn");
    let thread = Id::new();
    h.send(send(thread, h.scratch(), "hello"));
    answered(&h, thread);
    let before = h.sidebar().0.into_iter().find(|p| p.scratch).unwrap();
    for command in [
        Command::RenameProject { project: h.scratch(), title: "Mine".into() },
        Command::SetProjectColor { project: h.scratch(), color: (before.color.unwrap() + 1) % 8 },
        Command::RemoveProject { project: h.scratch() },
    ] {
        h.send(command);
        h.wait(|e| matches!(e, Event::Problem { message } if message.contains("Scratch")));
    }
    h.settle(Duration::from_millis(100));
    let (projects, threads) = h.sidebar();
    assert_eq!(projects.into_iter().find(|p| p.scratch), Some(before));
    assert_eq!(threads.len(), 1);
}
