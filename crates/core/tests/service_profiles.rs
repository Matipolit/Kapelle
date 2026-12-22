//! Profiles: groups of projects, kept in the config, a project's profile in
//! its record.

use crate::common;

use common::*;
use kapelle_core::config::Config;
use kapelle_core::model::{Id, ThreadState};
use kapelle_core::profiles::Profile;
use kapelle_core::protocol::{Command, Event};

/// The profiles as the settings last said, once `wanted` accepts them.
fn profiles(h: &Harness, wanted: impl Fn(&[Profile]) -> bool) -> Vec<Profile> {
    let event = h.seen_or_wait(|e| matches!(e, Event::Settings { settings } if wanted(&settings.profiles)));
    let Event::Settings { settings } = event else { unreachable!() };
    settings.profiles
}

/// Work and Personal, made in that order.
fn work_and_personal(h: &Harness) -> (Profile, Profile) {
    h.send(Command::AddProfile { name: " Work ".into() });
    h.send(Command::AddProfile { name: "Personal".into() });
    h.send(Command::AddProfile { name: "  ".into() });
    let made = profiles(h, |p| p.len() == 2);
    assert_eq!(made.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Work", "Personal"]);
    (made[0].clone(), made[1].clone())
}

fn config(h: &Harness) -> Config {
    Config::load(&h.project_dir().with_file_name("config").join("config.json"))
}

#[test]
fn profiles_are_kept_in_the_config() {
    let mut h = Harness::new("turn");
    let (work, personal) = work_and_personal(&h);
    h.send(Command::RenameProfile { profile: personal.id, name: "Home".into() });
    profiles(&h, |p| p.iter().any(|p| p.name == "Home"));
    h.send(Command::SetProfileActivity { profile: work.id, activity: Some("act-1".into()) });
    profiles(&h, |p| p.first().is_some_and(|p| p.activity.is_some()));
    // An activity is one profile's: given to another, the first loses it.
    h.send(Command::SetProfileActivity { profile: personal.id, activity: Some("act-1".into()) });
    let now = profiles(&h, |p| p.get(1).is_some_and(|p| p.activity.is_some()));
    assert_eq!(now[0].activity, None);
    assert_eq!(config(&h).profiles, now);
    h.restart();
    assert_eq!(profiles(&h, |_| true), now);
}

#[test]
fn a_project_moves_between_profiles_and_survives_its_profile() {
    let h = Harness::new("turn");
    let (work, personal) = work_and_personal(&h);
    // A new project goes where it was added.
    let second = h.project_dir().with_file_name("second");
    std::fs::create_dir(&second).unwrap();
    h.send(Command::AddProject { path: second.clone(), profile: Some(personal.id), machine: None, screen: false });
    let added = h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = added else { unreachable!() };
    let second = projects.iter().find(|p| p.path == second).unwrap().clone();
    assert_eq!(second.profile, Some(personal.id));
    // Moved, and back; its threads go along by themselves.
    h.send(Command::MoveProject { project: h.project(), profile: personal.id });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project() && p.profile == Some(personal.id))));
    h.send(Command::MoveProject { project: h.project(), profile: work.id });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project() && p.profile == Some(work.id))));
    // To a profile that isn't there: nothing.
    h.send(Command::MoveProject { project: h.project(), profile: Id::new() });
    // Removing Personal removes no project: `second` is in the first profile now.
    h.send(Command::RemoveProfile { profile: personal.id });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.profiles.len() == 1));
    let (projects, _) = h.sidebar();
    assert_eq!(projects.len(), 2);
    assert_eq!(projects.iter().find(|p| p.id == h.project()).unwrap().profile, Some(work.id));
    let second = projects.iter().find(|p| p.id == second.id).unwrap();
    assert_eq!(kapelle_core::profiles::of_project(&config(&h).profiles, second), Some(work.id));
}

#[test]
fn a_scratch_chat_takes_the_profile_it_was_started_in() {
    let h = Harness::new("turn");
    let (work, personal) = work_and_personal(&h);
    let thread = Id::new();
    let Command::Send { thread: _, project, text, images, model, permission_mode, .. } = send(thread, h.scratch(), "Check the TV") else { unreachable!() };
    h.send(Command::Send { thread, project, text, images, files: Vec::new(), model, permission_mode, profile: Some(personal.id) });
    let view = h.wait_thread(thread, |v| v.state != ThreadState::Working && v.thread.session.is_some());
    assert_eq!(view.thread.profile, Some(personal.id));
    h.send(Command::MoveThread { thread, profile: work.id });
    h.wait_thread(thread, |v| v.thread.profile == Some(work.id));
    // A thread of a project has no profile of its own: it goes with the project.
    let other = Id::new();
    let Command::Send { thread: _, project, text, images, model, permission_mode, .. } = send(other, h.project(), "hi") else { unreachable!() };
    h.send(Command::Send { thread: other, project, text, images, files: Vec::new(), model, permission_mode, profile: Some(personal.id) });
    let view = h.wait_thread(other, |v| v.state != ThreadState::Working && v.thread.session.is_some());
    assert_eq!(view.thread.profile, None);
    h.send(Command::MoveThread { thread: other, profile: personal.id });
    h.settle(std::time::Duration::from_millis(100));
    assert_eq!(h.thread(other).profile, None);
}
