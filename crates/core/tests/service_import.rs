//! T3 Code's chats, listed and imported by the service.

use crate::common::{self, items};

use std::path::PathBuf;

use common::*;
use kapelle_core::model::{Imported, ItemBody, ModelChoice, PermissionMode, ThreadState, TitleSource};
use kapelle_core::protocol::{Command, Event, ImportFailure, ThreadView};
use kapelle_core::t3::ChatInfo;
use kapelle_core::t3::fixture::T3Home;
use serde_json::{Value, json};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0123456789";

/// A thread's payload, much as T3 writes one.
fn payload(title: &str, at: &str) -> Value {
    json!({
        "title": title,
        "createdAt": at,
        "updatedAt": at,
        "modelSelection": { "instanceId": "claudeAgent", "model": "claude-opus-5-5", "options": [{ "id": "effort", "value": "low" }, { "id": "fastMode", "value": false }] },
        "titleRenamed": null,
        "settledOverride": null,
        "settledAt": null,
        "unsettledAt": null,
        "worktreePath": null,
        "lineage": null,
    })
}

/// A chat of a question and its answer in T3's project `project`.
fn chat(t3: &T3Home, id: &str, project: &str, payload: Value) {
    t3.thread(id, project, payload);
    let run = format!("{id}-r1");
    t3.item(id, 1, Some(&run), json!({ "type": "user_message", "status": "completed", "text": format!("Ask {id}") }));
    t3.item(id, 2, Some(&run), json!({ "type": "assistant_message", "status": "completed", "text": format!("Answer {id}") }));
    t3.count(id, 2);
}

/// T3's home with chat A (session `sess-1`) and chat B, both run in the
/// harness's project.
fn with_a_and_b(h: &Harness) -> T3Home {
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    let mut a = payload("Water the beans", "2026-10-01T09:00:00.000Z");
    a["activeProviderThreadId"] = json!("pt-a");
    a["titleRenamed"] = json!(true);
    chat(&t3, "t-a", "p-kap", a);
    t3.provider_thread("pt-a", "t-a", "sess-1");
    chat(&t3, "t-b", "p-kap", payload("Prune the hedge", "2026-10-02T09:00:00.000Z"));
    t3
}

fn listed(h: &Harness) -> Vec<ChatInfo> {
    h.send(Command::ListT3Chats);
    match h.wait(|e| matches!(e, Event::T3Chats { .. } | Event::T3Unavailable { .. })) {
        Event::T3Chats { chats } => chats,
        other => panic!("{other:?}"),
    }
}

/// Imports `chats`; what the import said when done.
fn import(h: &Harness, chats: &[&str]) -> (usize, Vec<ImportFailure>) {
    h.send(Command::ImportT3Chats { chats: chats.iter().map(|id| id.to_string()).collect(), profile: None });
    match h.wait(|e| matches!(e, Event::T3ImportDone { .. })) {
        Event::T3ImportDone { imported, failed } => (imported, failed),
        _ => unreachable!(),
    }
}

/// The thread imported from T3's chat `id`, as the sidebar shows it.
fn imported(h: &Harness, id: &str) -> ThreadView {
    let found = |threads: &[ThreadView]| {
        threads.iter().find(|view| view.thread.imported.as_ref().is_some_and(|imported| imported.id == id)).cloned()
    };
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { threads, .. } if found(threads).is_some()));
    let Event::Sidebar { threads, .. } = event else { unreachable!() };
    found(&threads).unwrap()
}

#[test]
fn chats_are_listed_and_marked_once_imported() {
    let h = Harness::new("turn");
    let _t3 = with_a_and_b(&h);
    let chats = listed(&h);
    assert_eq!(chats.iter().map(|chat| (chat.id.as_str(), chat.imported)).collect::<Vec<_>>(), [("t-b", false), ("t-a", false)]);

    assert_eq!(import(&h, &["t-a"]), (1, Vec::new()));
    assert!(h.history().iter().any(|e| matches!(e, Event::T3ImportProgress { done: 1, total: 1 })));
    let view = imported(&h, "t-a");
    let thread = view.thread;
    assert_eq!(thread.project, h.project());
    assert_eq!((thread.title.as_str(), thread.title_source), ("Water the beans", TitleSource::Manual));
    assert_eq!(thread.imported, Some(Imported { from: "t3".into(), id: "t-a".into() }));
    assert_eq!(thread.session.as_deref(), Some("sess-1"));
    assert!(thread.fork_session);
    assert_eq!(thread.folder, None);
    assert_eq!((thread.provider.as_str(), thread.model.model.as_str()), ("claude", "claude-opus-5-5"));
    // Only the options Kapelle's agent takes.
    assert_eq!(thread.model.options, [("effort".to_string(), "low".to_string())].into());
    assert_eq!(thread.permission_mode, PermissionMode::FullAccess);
    assert_eq!(thread.created_at, kapelle_core::t3::parse_time("2026-10-01T09:00:00.000Z").unwrap());

    let chats = listed(&h);
    assert_eq!(chats.iter().map(|chat| (chat.id.as_str(), chat.imported)).collect::<Vec<_>>(), [("t-b", false), ("t-a", true)]);
}

#[test]
fn a_1m_context_is_named_as_kapelle_names_it() {
    let h = Harness::new("turn");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    let mut wide = payload("Read it all", "2026-10-01T09:00:00.000Z");
    wide["modelSelection"]["options"] = json!([{ "id": "effort", "value": "high" }, { "id": "contextWindow", "value": "1m" }]);
    chat(&t3, "t-w", "p-kap", wide);
    assert_eq!(import(&h, &["t-w"]), (1, Vec::new()));
    let model = imported(&h, "t-w").thread.model;
    assert_eq!(model.model, "claude-opus-5-5[1m]");
    assert_eq!(model.options, [("effort".to_string(), "high".to_string())].into());
}

#[test]
fn a_claude_chat_with_no_model_isnt_given_codexs() {
    let h = Harness::with_codex("turn", "service");
    h.send(Command::SetDefaultModel { model: ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: Default::default() } });
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    let mut bare = payload("Water the beans", "2026-10-01T09:00:00.000Z");
    bare["modelSelection"] = json!({ "instanceId": "claudeAgent" });
    chat(&t3, "t-m", "p-kap", bare);
    assert_eq!(import(&h, &["t-m"]), (1, Vec::new()));
    assert_eq!(imported(&h, "t-m").thread.model, default_model());
}

#[test]
fn importing_twice_brings_nothing_new() {
    let h = Harness::new("turn");
    let _t3 = with_a_and_b(&h);
    assert_eq!(import(&h, &["t-a"]), (1, Vec::new()));
    let thread = imported(&h, "t-a").thread.id;
    // From a window that still shows it unimported, and twice over.
    assert_eq!(import(&h, &["t-a", "t-a"]), (0, Vec::new()));
    let (_, threads) = h.sidebar();
    assert_eq!(threads.len(), 1);
    assert_eq!(items(&h, thread).len(), 2);
}

#[test]
fn a_chat_whose_folder_is_gone() {
    let h = Harness::new("turn");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    let scratch = h.t3_home().join("scratch");
    t3.project("p-none", "Loose ends", &scratch);
    let gone = h.project_dir().join("worktree-gone");
    let mut c = payload("In a worktree", "2026-10-01T09:00:00.000Z");
    c["worktreePath"] = json!(gone);
    chat(&t3, "t-c", "p-kap", c);
    let scratch_gone = scratch.join("2026-10-02-gone-abcd1234");
    let mut d = payload("Scratch, gone", "2026-10-02T09:00:00.000Z");
    d["worktreePath"] = json!(scratch_gone);
    chat(&t3, "t-d", "p-none", d);
    let scratch_here = scratch.join("2026-10-03-here-ef012345");
    std::fs::create_dir_all(&scratch_here).unwrap();
    let mut e = payload("Scratch, here", "2026-10-03T09:00:00.000Z");
    e["worktreePath"] = json!(scratch_here);
    chat(&t3, "t-e", "p-none", e);

    assert_eq!(import(&h, &["t-c", "t-d", "t-e"]), (3, Vec::new()));
    let c = imported(&h, "t-c").thread;
    assert_eq!((c.project, c.folder), (h.project(), None));
    let d = imported(&h, "t-d").thread;
    assert_eq!((d.project, d.folder), (h.scratch(), None));
    let e = imported(&h, "t-e").thread;
    assert_eq!((e.project, e.folder), (h.scratch(), Some(scratch_here)));
    // Nothing is made for a folder that is gone.
    assert!(!gone.exists() && !scratch_gone.exists());
    let (projects, _) = h.sidebar();
    assert_eq!(projects.len(), 2, "{projects:?}");
    assert!(projects.iter().any(|project| project.id == h.scratch() && project.scratch));
}

#[test]
fn what_an_import_makes_goes_into_the_profile_shown() {
    let h = Harness::new("turn");
    h.send(Command::AddProfile { name: "Work".into() });
    h.send(Command::AddProfile { name: "Personal".into() });
    let Event::Settings { settings } = h.wait(|e| matches!(e, Event::Settings { settings } if settings.profiles.len() == 2)) else { unreachable!() };
    let personal = settings.profiles[1].id;
    let other = tempfile::tempdir().unwrap();
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    t3.project("p-garden", "Garden", other.path());
    t3.project("p-none", "Loose ends", &h.t3_home().join("scratch"));
    chat(&t3, "t-a", "p-kap", payload("Known project", "2026-10-01T09:00:00.000Z"));
    chat(&t3, "t-f", "p-garden", payload("Plan the beds", "2026-10-02T09:00:00.000Z"));
    chat(&t3, "t-s", "p-none", payload("Scratch", "2026-10-03T09:00:00.000Z"));
    h.send(Command::ImportT3Chats { chats: vec!["t-a".into(), "t-f".into(), "t-s".into()], profile: Some(personal) });
    h.wait(|e| matches!(e, Event::T3ImportDone { .. }));
    let garden = imported(&h, "t-f").thread.project;
    let (projects, _) = h.sidebar();
    let profile_of = |id| projects.iter().find(|project| project.id == id).unwrap().profile;
    // The project Kapelle had stays where it was; the one made, and the
    // scratch chat, are in the profile shown.
    assert_eq!(profile_of(h.project()), None);
    assert_eq!(profile_of(garden), Some(personal));
    assert_eq!(imported(&h, "t-s").thread.profile, Some(personal));
    assert_eq!(imported(&h, "t-a").thread.profile, None);
}

#[test]
fn a_new_project_is_made_for_a_folder_kapelle_lacks() {
    let h = Harness::new("turn");
    let other = tempfile::tempdir().unwrap();
    let gone = other.path().join("gone");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-garden", "Garden", other.path());
    t3.project("p-gone", "Gone", &gone);
    chat(&t3, "t-f", "p-garden", payload("Plan the beds", "2026-10-01T09:00:00.000Z"));
    chat(&t3, "t-g", "p-gone", payload("Lost", "2026-10-02T09:00:00.000Z"));

    assert_eq!(import(&h, &["t-f", "t-g"]), (2, Vec::new()));
    assert!(h.history().iter().any(|e| matches!(e, Event::T3ImportProgress { done: 2, total: 2 })));
    let f = imported(&h, "t-f").thread;
    let (projects, threads) = h.sidebar();
    let project = projects.iter().find(|project| project.id == f.project).expect("the thread's project");
    assert_eq!((project.title.as_str(), project.path.as_path(), project.scratch), ("Garden", other.path(), false));
    assert!(project.color.is_some());
    // A chat whose folder and project are both gone (a project moved on
    // disk) goes to Scratch, and nothing is made for its folder.
    let g = imported(&h, "t-g").thread;
    assert_eq!((g.project, g.folder), (h.scratch(), None));
    assert!(!gone.exists());
    assert_eq!(projects.len(), 3, "{projects:?}");
    assert_eq!(threads.len(), 2);
}

#[test]
fn an_unknown_layout_or_no_database_is_said() {
    let h = Harness::new("turn");
    h.send(Command::ListT3Chats);
    let said = h.wait(|e| matches!(e, Event::T3Chats { .. } | Event::T3Unavailable { .. }));
    assert!(matches!(&said, Event::T3Unavailable { message } if message.starts_with("No T3 Code database")), "{said:?}");
    let (count, failed) = import(&h, &["t-a"]);
    assert_eq!((count, failed.len()), (0, 1));
    assert!(failed[0].message.starts_with("No T3 Code database"), "{failed:?}");
    assert!(h.sidebar().1.is_empty());
}

#[test]
fn an_imported_chat_carries_on() {
    let mut h = Harness::new("turn");
    let _t3 = with_a_and_b(&h);
    assert_eq!(import(&h, &["t-a"]), (1, Vec::new()));
    let thread = imported(&h, "t-a").thread;
    h.send(send(thread.id, thread.project, "more"));
    h.wait_thread(thread.id, |v| v.state == ThreadState::Working);
    h.wait_thread(thread.id, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    let argv = argvs.last().expect("a session");
    assert!(has_pair(argv, "--resume", "sess-1") && argv.contains(&"--fork-session".to_string()), "{argvs:?}");
    // The fork goes by the id Kapelle gave it, and is carried on from then.
    let fork = argv.iter().position(|arg| arg == "--session-id").map(|at| argv[at + 1].clone()).expect("the fork's id");
    let stored = h.thread(thread.id);
    assert_eq!((stored.session.as_deref(), stored.fork_session), (Some(fork.as_str()), false));
    let bodies: Vec<ItemBody> = items(&h, thread.id).into_iter().map(|item| item.body).collect();
    assert_eq!(
        bodies[..3],
        [
            ItemBody::UserMessage { text: "Ask t-a".into() },
            ItemBody::AssistantMessage { text: "Answer t-a".into(), streaming: false },
            ItemBody::UserMessage { text: "more".into() },
        ]
    );
    assert!(matches!(bodies.last(), Some(ItemBody::AssistantMessage { .. })), "{bodies:?}");
    // Sent as it is: the session has the chat's history.
    assert_eq!(user_texts(&h.log()), ["more"]);

    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.send(send(thread.id, thread.project, "again"));
    h.wait_thread(thread.id, |v| v.state == ThreadState::Working);
    h.wait_thread(thread.id, |v| v.state == ThreadState::Active);
    let argvs = session_argvs(&h.log());
    let argv = argvs.last().unwrap();
    assert!(has_pair(argv, "--resume", &fork) && !argv.contains(&"--fork-session".to_string()), "{argvs:?}");
}

#[test]
fn images_come_with_the_message() {
    let h = Harness::new("turn");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    t3.thread("t-g", "p-kap", payload("Look at this", "2026-10-01T09:00:00.000Z"));
    t3.count("t-g", 1);
    let source = t3.attachment("img-1.png", PNG);
    let image = json!({ "type": "image", "id": "img-1", "name": "shot.png", "mimeType": "image/png", "sizeBytes": PNG.len() });
    t3.item("t-g", 1, Some("r1"), json!({ "type": "user_message", "status": "completed", "text": "look", "attachments": [image] }));

    assert_eq!(import(&h, &["t-g"]), (1, Vec::new()));
    let thread = imported(&h, "t-g").thread;
    let items = items(&h, thread.id);
    let ItemBody::UserMessage { text } = &items[0].body else { panic!("{items:?}") };
    let link = text.strip_prefix("look\n\n![Pasted image](<").and_then(|rest| rest.strip_suffix(">)")).expect(text);
    let path = PathBuf::from(link);
    assert_eq!(path.parent(), Some(h.pasted_dir().as_path()));
    assert_eq!(std::fs::read(&path).unwrap(), PNG);
    assert!(source.is_file(), "copied, not moved");
}
