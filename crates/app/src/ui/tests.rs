use kapelle_core::model::{Item, ItemBody, PcJob, TaskLink, Thread, TitleSource, ToolKind, ToolStatus};

use super::*;
use kapelle_core::window::chat::{Panel, Stripe};
use kapelle_core::window::sidebar::SideKind;

#[test]
fn a_new_thread_keeps_its_id_until_it_is_sent_to() {
    let (a, b) = (Id::new(), Id::new());
    let mut pending = NewThreads::default();
    let first = pending.for_project(a, |_| false);
    // "+" again on the same project, after looking elsewhere: the same thread, so its draft is still there.
    assert_eq!(pending.for_project(a, |_| false), first);
    // Another project has its own.
    assert_ne!(pending.for_project(b, |_| false), first);
    // Once it was sent to, it is a thread like any other, and "+" starts a fresh one.
    let next = pending.for_project(a, |thread| thread == first);
    assert_ne!(next, first);
    assert_eq!(pending.for_project(a, |thread| thread == first), next);
}

#[test]
fn pasted_images_come_from_the_composer_as_it_holds_them() {
    let held = json!([{"mediaType": "image/png", "data": "AAAA", "url": "data:image/png;base64,AAAA"}]);
    assert_eq!(pasted_images(held), [PastedImage { media_type: "image/png".into(), data: "AAAA".into() }]);
    assert!(pasted_images(Value::Null).is_empty());
    assert!(pasted_images(json!([{"nothing": 1}])).is_empty());
}

#[test]
fn refused_images_go_back_to_the_composer_ready_to_show() {
    let images = [PastedImage { media_type: "image/png".into(), data: "Zm9v".into() }];
    assert_eq!(held_images(&images), json!([{"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}]));
    assert_eq!(held_images(&[]), json!([]));
}

#[test]
fn a_pasted_image_is_offered_to_the_composer_ready_to_show() {
    let encoded = crate::clipboard::Encoded { media_type: "image/png".into(), bytes: b"foo".to_vec() };
    assert_eq!(pasted_image(encoded), json!({"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}));
}

#[test]
fn attached_files_go_and_come_back_as_the_composer_holds_them() {
    let held = json!([{"name": "a.txt", "size": "3 B", "data": "Zm9v"}, {"nothing": 1}]);
    let files = attached_files(held);
    assert_eq!(files, [AttachedFile { name: "a.txt".into(), data: "Zm9v".into() }]);
    assert_eq!(held_files(&files), json!([{"name": "a.txt", "size": "3 B", "data": "Zm9v"}]));
    assert_eq!(held_files(&[AttachedFile { name: "b".into(), data: "Zm8=".into() }])[0]["size"], "2 B");
    assert!(attached_files(Value::Null).is_empty());
}

#[test]
fn picked_files_are_images_or_files_or_a_problem() {
    let dir = tempfile::tempdir().unwrap();
    let (shot, notes, big, folder) = (dir.path().join("shot.png"), dir.path().join("notes.txt"), dir.path().join("big.bin"), dir.path().join("logs"));
    std::fs::write(&shot, b"png").unwrap();
    std::fs::write(&notes, b"foo").unwrap();
    std::fs::File::create(&big).unwrap().set_len(attached::MAX_BYTES as u64 + 1).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let image = |path: &Path| (path.extension()? == "png").then(|| crate::clipboard::Encoded { media_type: "image/png".into(), bytes: b"foo".to_vec() });
    let held = attach_paths([shot, notes, big, folder, dir.path().join("gone.txt"), PathBuf::from("/dev/null")], image);
    assert_eq!(held["images"], json!([{"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}]));
    assert_eq!(held["files"], json!([{"name": "notes.txt", "size": "3 B", "data": "Zm9v"}]));
    let problems: Vec<&str> = held["problem"].as_str().unwrap().lines().collect();
    assert_eq!(problems[..2], ["big.bin is too large to attach (10.5 MB; 10.5 MB at most).", "logs is a folder; attach the files in it instead."]);
    assert!(problems[2].starts_with("Kapelle couldn't read gone.txt: "), "{problems:?}");
    assert_eq!(problems[3], "null isn't a file Kapelle can attach.");
    assert_eq!(attach_paths([], image), json!({"images": [], "files": [], "problem": ""}));
}

#[test]
fn the_chat_holds_the_rows_newest_first() {
    // A change to the view's rows, made to the chat's (the same rows,
    // the other way round), keeps the two each other's reverse.
    let row = |text: &str| ChatRow { text: text.into(), ..ChatRow::default() };
    let mut view: Vec<ChatRow> = ["a", "b", "c"].map(row).to_vec();
    let mut chat: Vec<ChatRow> = view.iter().rev().cloned().collect();
    let ops = [
        RowOp::Insert(3, row("d")),
        RowOp::Insert(0, row("first")),
        RowOp::Insert(2, row("middle")),
        RowOp::Set(0, row("first, changed")),
        RowOp::Set(5, row("d, changed")),
        RowOp::Remove(2),
        RowOp::Remove(4),
        RowOp::Remove(0),
    ];
    for op in ops {
        match op.clone() {
            RowOp::Set(at, row) => view[at] = row,
            RowOp::Insert(at, row) => view.insert(at, row),
            RowOp::Remove(at) => drop(view.remove(at)),
        }
        match newest_first(op, chat.len()) {
            RowOp::Set(at, row) => chat[at] = row,
            RowOp::Insert(at, row) => chat.insert(at, row),
            RowOp::Remove(at) => drop(chat.remove(at)),
        }
        assert_eq!(chat.iter().rev().cloned().collect::<Vec<_>>(), view);
    }
}

#[test]
fn commands_kapelle_carries_out_itself() {
    assert_eq!(local_command("/model opus"), Some(Local::Model("opus".into())));
    assert_eq!(local_command("  /model  "), Some(Local::Model(String::new())));
    assert_eq!(local_command("/effort High"), Some(Local::Effort("High".into())));
    assert_eq!(local_command("/clear"), Some(Local::Clear));
    assert_eq!(local_command("/rename Fix the  list"), Some(Local::Rename("Fix the  list".into())));
    // Everything else goes to the agent.
    for text in ["/compact", "/context", "/clear the cache please", "model opus", "say /model", "/modelx"] {
        assert_eq!(local_command(text), None, "{text}");
    }
}

#[test]
fn images_kept_are_bounded() {
    let project = (Id::new(), None);
    let mut images = Images::default();
    let big = "x".repeat(IMAGE_CACHE_BYTES / 2 + 1);
    images.keep((project, "a".into()), Ok(big.clone()));
    images.keep((project, "b".into()), Err("isn't there".into()));
    images.keep((project, "c".into()), Ok(big.clone()));
    // The oldest let go; the newest always kept.
    assert!(!images.read.contains_key(&(project, "a".into())));
    assert!(images.read.contains_key(&(project, "c".into())));
    assert_eq!(images.bytes, big.len());
    // Read again: counted once.
    images.keep((project, "c".into()), Ok(big.clone()));
    assert_eq!(images.bytes, big.len());
}

#[test]
fn dialog_urls_become_paths() {
    assert_eq!(path_from_url("file:///home/me/my%20code"), PathBuf::from("/home/me/my code"));
    assert_eq!(path_from_url("file:///a/%C3%A9"), PathBuf::from("/a/é"));
    assert_eq!(path_from_url("/plain/path"), PathBuf::from("/plain/path"));
    assert_eq!(path_from_url("file:///odd%2"), PathBuf::from("/odd%2"));
}

/// The bridge's state with no window and no service: what QML would
/// read is in `ui.session`.
fn bare_ui() -> Ui {
    Ui::new(Rc::default(), Rc::default(), Rc::default(), Rc::default(), PathBuf::from("/nowhere/ui.json"))
}

fn ask(label: &str) -> SecretAsk {
    SecretAsk { id: Id::new(), label: label.into(), reason: "to log in".into(), placeholder: None }
}

#[test]
fn secrets_shown_are_the_open_threads() {
    let ui = bare_ui();
    let (mine, other) = (Id::new(), Id::new());
    let labels = |ui: &Ui| ui.session.borrow().secrets.as_array().map(|asks| asks.iter().map(|ask| ask["label"].as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    ui.open_thread(mine);
    ui.service_event(Event::Secrets { thread: mine, asks: vec![ask("sudo password")] });
    assert_eq!(labels(&ui), ["sudo password"]);
    // Another thread's ask isn't the open thread's.
    ui.service_event(Event::Secrets { thread: other, asks: vec![ask("router login")] });
    assert_eq!(labels(&ui), ["sudo password"]);
    // Opened, it shows its own, and not the other's.
    ui.open_thread(other);
    ui.service_event(Event::Secrets { thread: other, asks: vec![ask("router login")] });
    assert_eq!(labels(&ui), ["router login"]);
    ui.open_thread(mine);
    assert_eq!(labels(&ui), ["sudo password"]);
    // Answered: the card goes.
    ui.service_event(Event::Secrets { thread: mine, asks: vec![] });
    assert!(labels(&ui).is_empty());
}

#[test]
fn giving_sends_the_value_once() {
    let ui = bare_ui();
    let (thread, asked) = (Id::new(), Id::new());
    ui.open_thread(thread);
    ui.service_event(Event::Secrets { thread, asks: vec![SecretAsk { id: asked, label: "token".into(), reason: "r".into(), placeholder: None }] });
    ui.sent.borrow_mut().clear();
    ui.give_secret(&asked.to_string(), "kapelle-test-value".into());
    assert_eq!(*ui.sent.borrow(), [Command::GiveSecret { thread, ask: asked, value: Secret("kapelle-test-value".into()) }]);
    // The session holds the ask, not what was typed, and nothing shows the value.
    assert!(!ui.session.borrow().secrets.to_string().contains("kapelle-test-value"));
    assert!(!format!("{:?}", ui.sent.borrow()).contains("kapelle-test-value"));
    // Nothing is sent for an ask that is no id, or with no thread open.
    ui.sent.borrow_mut().clear();
    ui.give_secret("nonsense", "x".into());
    assert!(ui.sent.borrow().is_empty());
}

fn t3_chat(id: &str, title: &str) -> ChatInfo {
    ChatInfo {
        id: id.into(),
        title: title.into(),
        project_title: "Beans".into(),
        folder: "/w/beans".into(),
        project_root: "/w/beans".into(),
        scratch: false,
        provider: "claude".into(),
        last_activity_at: 1_700_000_000_000,
        items: 12,
        imported: false,
    }
}

#[test]
fn t3_chats_and_the_import_reach_the_session() {
    let ui = bare_ui();
    let chats = vec![t3_chat("t-a", "Water the beans"), t3_chat("t-b", "Prune the hedge")];
    ui.service_event(Event::T3Chats { chats: chats.clone() });
    assert_eq!(ui.session.borrow().t3_chats, serde_json::to_value(&chats).unwrap());
    assert_eq!(ui.session.borrow().t3_chats[0]["projectTitle"], "Beans");
    assert_eq!(ui.session.borrow().t3_problem, "");

    ui.service_event(Event::T3ImportProgress { done: 2, total: 5 });
    {
        let session = ui.session.borrow();
        assert!(session.t3_importing);
        assert_eq!(session.t3_progress, "Importing 2 of 5…");
    }

    ui.service_event(Event::T3ImportDone { imported: 1, failed: Vec::new() });
    {
        let session = ui.session.borrow();
        assert!(!session.t3_importing);
        assert_eq!(session.t3_done, "Imported 1 chat");
    }

    // A chat that couldn't be read is named by its id: the window says its title.
    let failed = vec![
        ImportFailure { title: "Lost".into(), message: "Its folder /w no longer exists.".into() },
        ImportFailure { title: "t-b".into(), message: "T3 Code has no chat t-b.".into() },
    ];
    ui.service_event(Event::T3ImportDone { imported: 3, failed });
    assert_eq!(
        ui.session.borrow().t3_done,
        "Imported 3 chats\nLost: Its folder /w no longer exists.\nPrune the hedge: T3 Code has no chat t-b."
    );

    ui.service_event(Event::T3Unavailable { message: "No T3 Code database at /h/.t3/userdata/statev2.sqlite.".into() });
    {
        let session = ui.session.borrow();
        assert_eq!(session.t3_problem, "No T3 Code database at /h/.t3/userdata/statev2.sqlite.");
        assert_eq!(session.t3_chats, json!([]));
    }
}

fn profile(name: &str, activity: &str) -> Profile {
    Profile { id: Id::new(), name: name.into(), activity: Some(activity.into()) }
}

fn project(title: &str, profile: Option<Id>) -> Project {
    Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/w".into(), created_at: 0, last_used_at: 0, color: None, scratch: false, profile }
}

fn profile_thread(project: &Project, title: &str, needs_user: bool) -> ThreadView {
    ThreadView {
        thread: Thread {
            id: Id::new(),
            project: project.id,
            title: title.into(),
            title_source: TitleSource::Manual,
            provider: "claude".into(),
            session: None,
            model: ModelChoice { provider: "claude".into(), model: "default".into(), options: Default::default() },
            permission_mode: PermissionMode::FullAccess,
            created_at: 0,
            last_activity_at: 0,
            settled_at: None,
            unsettled_at: None,
            context: None,
            folder: None,
            imported: None,
            fork_session: false,
            profile: None,
            pc_jobs: Vec::new(),
            pc_calls: Vec::new(),
            held: false,
            switched: Vec::new(),
            task: None,
        },
        state: ThreadState::Active,
        needs_user,
        failed: false,
        turn_running: false,
        jobs_running: 0,
    }
}

fn settings_with(profiles: Vec<Profile>) -> Event {
    Event::Settings {
        settings: SettingsView {
            title_model: None,
            default_model: ModelChoice { provider: "claude".into(), model: "default".into(), options: Default::default() },
            default_permission_mode: PermissionMode::FullAccess,
            text_size: None,
            show_claude_usage: true,
            show_codex_usage: true,
            show_antigravity_usage: true,
            profiles,
        },
    }
}

fn sidebar_with(projects: &[&Project], threads: &[&ThreadView]) -> Event {
    Event::Sidebar { projects: projects.iter().map(|p| (*p).clone()).collect(), threads: threads.iter().map(|t| (*t).clone()).collect(), scratch: None, here: None }
}

fn notify_event(thread: &ThreadView, kind: NotifyKind) -> Event {
    Event::Notify { thread: thread.thread.id, kind, title: thread.thread.title.clone(), body: "Which one?".into() }
}

#[test]
fn a_notification_for_the_thread_shown_in_an_active_window_is_dropped() {
    let ui = bare_ui();
    let garden = project("Garden", None);
    let (a, b) = (profile_thread(&garden, "Plan the beds", false), profile_thread(&garden, "Water", false));
    ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
    ui.open_thread(a.thread.id);
    ui.window_active.set(true);
    ui.service_event(notify_event(&a, NotifyKind::Finished));
    assert!(ui.notified.borrow().is_empty());
    // Another thread than the one shown is not looked at.
    ui.service_event(notify_event(&b, NotifyKind::Finished));
    assert_eq!(ui.notified.borrow().get(&b.thread.id), Some(&NotifyKind::Finished));
    // The window isn't active: the shown thread is not looked at either.
    ui.window_active.set(false);
    ui.service_event(notify_event(&a, NotifyKind::Waiting));
    assert_eq!(ui.notified.borrow().get(&a.thread.id), Some(&NotifyKind::Waiting));
}

#[test]
fn a_waiting_notification_closes_when_the_thread_stops_waiting() {
    let ui = bare_ui();
    let garden = project("Garden", None);
    let (a, b) = (profile_thread(&garden, "Plan the beds", true), profile_thread(&garden, "Water", false));
    ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
    ui.service_event(notify_event(&a, NotifyKind::Waiting));
    ui.service_event(notify_event(&b, NotifyKind::Finished));
    // Still waiting: it stays.
    ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
    assert_eq!(ui.notified.borrow().len(), 2);
    let answered = ThreadView { needs_user: false, ..a.clone() };
    ui.service_event(sidebar_with(&[&garden], &[&answered, &b]));
    // The finished one says what happened, which stays true.
    assert_eq!(*ui.notified.borrow(), HashMap::from([(b.thread.id, NotifyKind::Finished)]));
    // A thread deleted takes its notification with it.
    ui.service_event(sidebar_with(&[&garden], &[&answered]));
    assert!(ui.notified.borrow().is_empty());
}

#[test]
fn opening_the_thread_closes_its_notification() {
    let ui = bare_ui();
    let garden = project("Garden", None);
    let (a, b) = (profile_thread(&garden, "Plan the beds", false), profile_thread(&garden, "Water", false));
    ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
    ui.service_event(notify_event(&a, NotifyKind::Finished));
    ui.pick_thread(a.thread.id);
    assert!(ui.notified.borrow().is_empty());
    // Picked again while it is shown: the same.
    ui.service_event(notify_event(&a, NotifyKind::Finished));
    ui.pick_thread(a.thread.id);
    assert!(ui.notified.borrow().is_empty());
    // Shown already, the window not active: the notification stays until the window is looked at.
    ui.service_event(notify_event(&a, NotifyKind::Finished));
    ui.service_event(notify_event(&b, NotifyKind::Finished));
    assert_eq!(ui.notified.borrow().len(), 2);
    ui.set_window_active(true);
    assert_eq!(*ui.notified.borrow(), HashMap::from([(b.thread.id, NotifyKind::Finished)]));
}

#[test]
fn a_thread_opened_without_anyone_looking_keeps_its_notification() {
    let ui = bare_ui();
    let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
    let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
    let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", false));
    ui.service_event(settings_with(vec![work.clone(), home.clone()]));
    ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
    ui.show_profile(home.id);
    ui.open_thread(beds.thread.id);
    ui.show_profile(work.id);
    ui.service_event(notify_event(&beds, NotifyKind::Finished));
    // The activity changes while Kapelle is in the background: the thread the profile had open
    // is open again, and nobody has seen it.
    ui.show_profile(home.id);
    assert_eq!(ui.open.get(), Some(beds.thread.id));
    assert_eq!(*ui.notified.borrow(), HashMap::from([(beds.thread.id, NotifyKind::Finished)]));
}

#[test]
fn a_click_opens_the_thread_in_its_profile() {
    let ui = bare_ui();
    let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
    let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
    let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", true));
    let water = profile_thread(&garden, "Water", false);
    ui.service_event(settings_with(vec![work.clone(), home.clone()]));
    ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds, &water]));
    // The other profile had another of its threads open.
    ui.show_profile(home.id);
    ui.open_thread(water.thread.id);
    ui.show_profile(work.id);
    ui.open_thread(invoice.thread.id);
    ui.service_event(notify_event(&beds, NotifyKind::Waiting));
    ui.service_event(notify_event(&water, NotifyKind::Finished));
    ui.open_notified(beds.thread.id, Some("tok".into()));
    assert_eq!(ui.shown_profile(), Some(home.id));
    assert_eq!(ui.open.get(), Some(beds.thread.id));
    // Only the clicked one is closed: the profile's thread opened on the way wasn't seen.
    assert_eq!(*ui.notified.borrow(), HashMap::from([(water.thread.id, NotifyKind::Finished)]));
    assert_eq!(ui.shown_with_token.borrow().as_deref(), Some("tok"));
}

#[test]
fn a_click_for_a_deleted_thread_only_shows_the_window() {
    let ui = bare_ui();
    let garden = project("Garden", None);
    let a = profile_thread(&garden, "Plan the beds", false);
    ui.service_event(sidebar_with(&[&garden], &[&a]));
    ui.open_thread(a.thread.id);
    ui.open_notified(Id::new(), None);
    assert_eq!(ui.open.get(), Some(a.thread.id));
}

#[test]
fn a_profile_shows_its_projects_and_follows_the_activity() {
    let ui = bare_ui();
    let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
    let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
    let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", true));
    // Kapelle started on the Personal activity.
    *ui.activity.borrow_mut() = Some("act-p".into());
    ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
    ui.service_event(settings_with(vec![work.clone(), home.clone()]));
    let titles = |ui: &Ui| ui.sidebar.borrow().items().iter().map(|item| item.title.clone()).collect::<Vec<_>>();
    assert_eq!(ui.session.borrow().profile, home.id.to_string());
    assert_eq!(titles(&ui), ["Garden", "Plan the beds"]);
    assert_eq!(ui.session.borrow().elsewhere_waiting, 0);
    assert_eq!(ui.session.borrow().profiles[1]["waiting"], 1);
    ui.open_thread(beds.thread.id);

    // To work: its projects, nothing open there yet; a chat waits at home.
    ui.activity_changed("act-w".into());
    assert_eq!(titles(&ui), ["Billing", "Fix the invoice"]);
    assert_eq!(ui.open.get(), None);
    assert_eq!(ui.session.borrow().elsewhere_waiting, 1);
    ui.open_thread(invoice.thread.id);
    // An activity tied to no profile changes nothing.
    ui.activity_changed("act-other".into());
    assert_eq!(ui.session.borrow().profile, work.id.to_string());
    // Home again, by hand: the thread open there is back.
    ui.show_profile(home.id);
    assert_eq!(ui.open.get(), Some(beds.thread.id));
    ui.show_profile(work.id);
    assert_eq!(ui.open.get(), Some(invoice.thread.id));
}

#[test]
fn what_is_open_is_remembered_by_its_own_profile() {
    let ui = bare_ui();
    let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
    let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
    let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", false));
    // Last time, Work had the invoice open and Personal the beds; Kapelle
    // starts on Personal's activity. The settings come before the threads.
    {
        let mut state = ui.state.borrow_mut();
        state.profile = Some(work.id);
        state.open_threads = [(work.id, invoice.thread.id), (home.id, beds.thread.id)].into();
    }
    *ui.activity.borrow_mut() = Some("act-p".into());
    ui.service_event(settings_with(vec![work.clone(), home.clone()]));
    assert_eq!(ui.session.borrow().profile, work.id.to_string());
    ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
    assert_eq!(ui.session.borrow().profile, home.id.to_string());
    assert_eq!(ui.open.get(), Some(beds.thread.id));
    ui.show_profile(work.id);
    assert_eq!(ui.open.get(), Some(invoice.thread.id));

    // The invoice's project moves to Personal while it is open: it stays
    // open, and going to Personal keeps it open there.
    let billing = Project { profile: Some(home.id), ..billing };
    ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
    assert_eq!(ui.open.get(), Some(invoice.thread.id));
    ui.show_profile(home.id);
    assert_eq!(ui.open.get(), Some(invoice.thread.id));
    ui.show_profile(work.id);
    assert_eq!(ui.open.get(), None);
    ui.show_profile(home.id);
    assert_eq!(ui.open.get(), Some(invoice.thread.id));

    // A new chat not sent yet is kept for its profile too.
    let fresh = Id::new();
    ui.open_thread(fresh);
    ui.new_in.set(Some(garden.id));
    ui.show_profile(work.id);
    assert_eq!(ui.open.get(), None);
    ui.show_profile(home.id);
    assert_eq!((ui.open.get(), ui.new_in.get()), (Some(fresh), Some(garden.id)));
}

#[test]
fn a_remembered_task_opens_its_parent_and_tasks_are_not_counted() {
    let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
    let garden = project("Garden", Some(home.id));
    // The parent works and waits while its task does.
    let parent = ThreadView { state: ThreadState::Working, ..profile_thread(&garden, "Plan the beds", true) };
    let mut task = ThreadView { state: ThreadState::Working, ..profile_thread(&garden, "Count the seeds", true) };
    task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: None, ended: None, told: false });
    let start = |threads: &[&ThreadView]| {
        let ui = bare_ui();
        {
            let mut state = ui.state.borrow_mut();
            state.profile = Some(work.id);
            state.open_threads = [(home.id, task.thread.id)].into();
        }
        *ui.activity.borrow_mut() = Some("act-p".into());
        ui.service_event(settings_with(vec![work.clone(), home.clone()]));
        ui.service_event(sidebar_with(&[&garden], threads));
        ui
    };
    let ui = start(&[&parent, &task]);
    assert_eq!(ui.session.borrow().profile, home.id.to_string());
    assert_eq!(ui.open.get(), Some(parent.thread.id));
    let session = ui.session.borrow();
    assert_eq!((session.working_count, session.waiting_count), (1, 1));
    assert_eq!(session.profiles[1]["waiting"], 1);
    drop(session);
    // Its parent is gone: nothing is opened.
    let ui = start(&[&task]);
    assert_eq!(ui.session.borrow().profile, home.id.to_string());
    assert_eq!(ui.open.get(), None);
}

fn provider(id: &str, name: &str) -> ProviderInfo {
    ProviderInfo {
        id: id.into(),
        name: name.into(),
        account: String::new(),
        available: true,
        problem: String::new(),
        models: Vec::new(),
        permission_modes: Vec::new(),
    }
}

fn subagent_call(thread: Id, parent: Option<Id>, title: &str, at: i64) -> Item {
    Item {
        id: Id::new(),
        thread,
        parent,
        created_at: at,
        updated_at: at,
        body: ItemBody::ToolCall {
            tool: ToolKind::Subagent,
            title: title.into(),
            input: "{\"prompt\": \"Look.\"}".into(),
            output: String::new(),
            status: ToolStatus::Running,
            added: None,
            removed: None,
        },
    }
}

/// A Claude thread with two subagents: one a Codex task, one Claude's
/// own; the thread open, its rows in.
struct Subagents {
    ui: Ui,
    garden: Project,
    parent: ThreadView,
    task: ThreadView,
    task_call: Id,
    native_call: Id,
    /// The native subagent's own subagent, linked to no task.
    inner_call: Id,
    /// The parent's items.
    items: Vec<Item>,
}

/// The parent's rows come in, as the service sends them on opening it.
fn rows_in(ui: &Ui, thread: Id, items: &[Item]) {
    ui.handle(opened(&ui.known_open, thread, items.to_vec(), Vec::new()));
}

fn subagents() -> Subagents {
    let ui = bare_ui();
    ui.service_event(Event::Providers { providers: vec![provider("claude", "Claude"), provider("codex", "Codex")] });
    let garden = project("Garden", None);
    let parent = profile_thread(&garden, "Plan the beds", false);
    let task_item = subagent_call(parent.thread.id, None, "Count the seeds", 1);
    let native = subagent_call(parent.thread.id, None, "Explore the shed", 2);
    let inner = subagent_call(parent.thread.id, Some(native.id), "Look under the bench", 3);
    let mut task = profile_thread(&garden, "Count the seeds", false);
    task.thread.provider = "codex".into();
    task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: Some(task_item.id), ended: None, told: false });
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    ui.open_thread(parent.thread.id);
    let (task_call, native_call, inner_call) = (task_item.id, native.id, inner.id);
    let items = vec![task_item, native, inner];
    rows_in(&ui, parent.thread.id, &items);
    Subagents { ui, garden, parent, task, task_call, native_call, inner_call, items }
}

#[test]
fn a_thread_is_read_with_what_the_window_knows_of_it() {
    let Subagents { ui, parent, task_call, items, .. } = subagents();
    let header = |ui: &Ui| ui.view.borrow().rows().into_iter().find(|row| row.kind == RowKind::Speaker).map(|row| row.text);
    let task_agent = |ui: &Ui| chat_row(ui, task_call).extra["agent"].clone();
    assert_eq!((header(&ui).as_deref(), task_agent(&ui)), (Some("Claude"), json!("Codex · default")));

    // Read on the service's thread with what the window knows: taking it in
    // renders nothing again.
    ui.open_thread(parent.thread.id);
    let UiEvent::Opened { view, .. } = opened(&ui.known_open, parent.thread.id, items.clone(), Vec::new()) else { unreachable!() };
    let mut view = *view;
    let known = ui.open_known();
    assert!(view.set_running(known.running).is_empty());
    assert!(view.set_speakers(known.speakers).is_empty());
    assert!(view.set_tasks(known.tasks).is_empty());

    // What the window knows changed after it was read: its rows follow all the same.
    let event = opened(&ui.known_open, parent.thread.id, items.clone(), Vec::new());
    ui.service_event(Event::Providers { providers: vec![provider("claude", "Claude Code"), provider("codex", "OpenAI Codex")] });
    ui.handle(event);
    assert_eq!((header(&ui).as_deref(), task_agent(&ui)), (Some("Claude Code"), json!("OpenAI Codex · default")));

    // With no thread open, nothing is known for a reading.
    ui.close_thread();
    assert!(ui.known_open.lock().unwrap().is_none());
}

#[test]
fn a_tasks_text_is_headed_by_its_parents_agent() {
    let ui = bare_ui();
    ui.service_event(Event::Providers { providers: vec![provider("claude", "Claude"), provider("codex", "Codex")] });
    let garden = project("Garden", None);
    // The parent was Codex's when it gave the task, Claude's since.
    let mut parent = profile_thread(&garden, "Plan the beds", false);
    parent.thread.switched = vec![kapelle_core::model::AgentSwitch { at: 5_000, from: "codex".into(), handed: true, session: None, fork_session: false }];
    let mut task = profile_thread(&garden, "Count the seeds", false);
    task.thread.created_at = 1_000;
    task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: None, ended: None, told: false });
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    ui.open_thread(task.thread.id);
    let message = |text: &str, at: i64| Item { id: Id::new(), thread: task.thread.id, parent: None, created_at: at, updated_at: at, body: ItemBody::UserMessage { text: text.into() } };
    let answer = |text: &str, at: i64| Item { body: ItemBody::AssistantMessage { text: text.into(), streaming: false }, ..message("", at) };
    let items = vec![message("Count the seeds.", 1_000), answer("Twelve.", 1_100), message("And the beans?", 6_000), answer("Eight.", 6_100)];
    rows_in(&ui, task.thread.id, &items);
    let speakers: Vec<String> = ui.view.borrow().rows().into_iter().filter(|row| row.kind == RowKind::Speaker).map(|row| row.text).collect();
    assert_eq!(speakers, ["Codex", "Claude", "You", "Claude"]);
}

#[test]
fn a_subagents_view_opens_and_goes_back() {
    let Subagents { ui, parent, task, task_call, native_call, inner_call, items, .. } = subagents();
    let at = |ui: &Ui| (ui.open.get(), ui.view.borrow().focus(), ui.back.get());
    let shown = |ui: &Ui| {
        let session = ui.session.borrow();
        (session.thread_title.clone(), session.subagent_of.clone(), session.subagent_agent.clone(), session.subagent_read_only, session.read_only_reason.clone())
    };
    let (p, t) = (parent.thread.id, task.thread.id);
    assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));

    // The task's row opens the task's thread; back is the parent.
    ui.open_subagent(task_call);
    assert_eq!(at(&ui), (Some(t), None, Some(Back { thread: p, focus: None })));
    assert_eq!(shown(&ui), ("Count the seeds".into(), "Plan the beds".into(), "Codex".into(), false, String::new()));
    assert_eq!(ui.session.borrow().thread_id, t.to_string());
    ui.go_back();
    assert_eq!(at(&ui), (Some(p), None, None));
    assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));
    rows_in(&ui, p, &items);

    // Claude's own subagent is shown in the thread, read only; the thread
    // is still the parent's, for Settle and Stop.
    ui.open_subagent(native_call);
    assert_eq!(at(&ui), (Some(p), Some(native_call), Some(Back { thread: p, focus: None })));
    assert_eq!(
        shown(&ui),
        (
            "Explore the shed".into(),
            "Plan the beds".into(),
            "Claude".into(),
            true,
            "This subagent belongs to Claude's conversation; write to Plan the beds instead.".into()
        )
    );
    assert_eq!(ui.session.borrow().thread_id, p.to_string());
    assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());
    // One step back only: its own subagent's view goes back to it.
    ui.open_subagent(inner_call);
    assert_eq!(at(&ui), (Some(p), Some(inner_call), Some(Back { thread: p, focus: Some(native_call) })));
    assert_eq!(ui.go_back(), Some(inner_call));
    assert_eq!(at(&ui), (Some(p), Some(native_call), None));
    // With no step kept, back still leads out of the subagent.
    assert_eq!(ui.go_back(), Some(native_call));
    assert_eq!(at(&ui), (Some(p), None, None));
    assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));
    assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());

    // A task opened from a subagent's view goes back to that view, once
    // the parent's rows are in again.
    ui.open_subagent(native_call);
    ui.open_task(t);
    assert_eq!(at(&ui), (Some(t), None, Some(Back { thread: p, focus: Some(native_call) })));
    assert_eq!(ui.go_back(), None);
    rows_in(&ui, p, &items);
    assert_eq!(at(&ui), (Some(p), Some(native_call), None));
    assert!(ui.session.borrow().subagent_read_only);

    // Something not a call of the thread's opens nothing.
    ui.go_back();
    ui.open_subagent(Id::new());
    assert_eq!(at(&ui), (Some(p), None, None));
}

/// The row of the call `call` in the open view, as the chat has it.
fn chat_row(ui: &Ui, call: Id) -> ChatItem {
    assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());
    ui.view.borrow().rows().into_iter().find(|row| row.item == call.to_string() && row.kind == RowKind::Tool).map(ChatItem::from).unwrap()
}

#[test]
fn a_tasks_row_follows_its_task() {
    let Subagents { ui, garden, parent, mut task, task_call, items, .. } = subagents();
    let said = |ui: &Ui| {
        let row = chat_row(ui, task_call);
        assert_eq!(row.extra["subagent"], true);
        (row.extra["state"].as_str().unwrap().to_string(), row.extra["agent"].as_str().unwrap().to_string(), row.extra["lastTool"].as_str().unwrap().to_string())
    };
    let run = |state: &str, tool: &str| (state.to_string(), "Codex · default".to_string(), tool.to_string());
    let link = |task: &mut ThreadView, ended: Option<TaskEnd>| task.thread.task.as_mut().unwrap().ended = ended;
    task.state = ThreadState::Working;
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    assert_eq!(said(&ui), run("running", ""));
    // The strip says what it used last.
    let strip = |tool: &str, state: &str| Event::Background {
        thread: parent.thread.id,
        tasks: vec![BackgroundTask {
            id: task.thread.id.to_string(),
            kind: "task".into(),
            agent: "Codex · default".into(),
            description: "Count the seeds".into(),
            item: Some(task_call),
            last_tool: tool.into(),
            started_at: 0,
            state: state.into(),
        }],
    };
    ui.service_event(strip("ls", "running"));
    assert_eq!(said(&ui), run("running", "ls"));
    task.needs_user = true;
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    ui.service_event(strip("ls", "needs the user"));
    assert_eq!(said(&ui), run("needs the user", "ls"));
    assert_eq!(ui.session.borrow().background[0]["state"], "needs the user");
    // It ends; the strip drops it, its row keeps what it used last.
    task.needs_user = false;
    task.state = ThreadState::Active;
    link(&mut task, Some(TaskEnd::Done));
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    ui.service_event(Event::Background { thread: parent.thread.id, tasks: vec![] });
    assert_eq!(said(&ui), run("done", "ls"));
    for (end, word) in [(TaskEnd::Failed, "failed"), (TaskEnd::Stopped, "stopped")] {
        link(&mut task, Some(end));
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        assert_eq!(said(&ui).0, word);
    }
    // Opened anew, the thread's rows say so from the start.
    rows_in(&ui, parent.thread.id, &items);
    assert_eq!(said(&ui).0, "stopped");
}

#[test]
fn the_strip_and_the_window_around_an_agents_own_subagent() {
    let Subagents { ui, garden, parent, task, native_call, inner_call, items, .. } = subagents();
    let p = parent.thread.id;
    // Its own subagent's command, in the strip with the subagent.
    let command = Item {
        parent: Some(native_call),
        body: ItemBody::ToolCall {
            tool: ToolKind::Command,
            title: "sleep 60".into(),
            input: "sleep 60".into(),
            output: String::new(),
            status: ToolStatus::Running,
            added: None,
            removed: None,
        },
        ..subagent_call(p, None, "", 4)
    };
    let items = [items, vec![command.clone()]].concat();
    rows_in(&ui, p, &items);
    let line = |kind: &str, item: Id| BackgroundTask {
        id: item.to_string(),
        kind: kind.into(),
        agent: String::new(),
        description: String::new(),
        item: Some(item),
        last_tool: String::new(),
        started_at: 0,
        state: "running".into(),
    };
    ui.service_event(Event::Background { thread: p, tasks: vec![line("subagent", native_call), line("command", command.id)] });
    let listed = |ui: &Ui| ui.session.borrow().background.as_array().unwrap().iter().map(|task| (task["kind"].as_str().unwrap().to_string(), task["state"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    let line_of = |kind: &str, state: &str| (kind.to_string(), state.to_string());
    assert_eq!(listed(&ui), [line_of("subagent", "running"), line_of("command", "running")]);
    // The subagent asks: its line says it waits.
    let ask = Item {
        parent: Some(inner_call),
        body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: kapelle_core::model::ApprovalState::Pending },
        ..subagent_call(p, None, "", 5)
    };
    ui.service_event(Event::ItemAdded { item: ask.clone() });
    assert_eq!(listed(&ui), [line_of("subagent", "needs the user"), line_of("command", "running")]);
    // Asked in the thread too, under the subagent's row.
    let rows = ui.view.borrow().rows();
    let at = rows.iter().position(|row| row.item == native_call.to_string() && row.kind == RowKind::Tool).unwrap();
    assert_eq!((rows[at + 1].kind, rows[at + 1].item.clone()), (RowKind::Approval, ask.id.to_string()));
    assert_eq!(chat_row(&ui, native_call).extra["state"], "needs the user");

    // In the subagent's view, the strip doesn't list it.
    ui.open_subagent(native_call);
    assert_eq!(listed(&ui), [line_of("command", "running")]);
    // Its command is shown there; the thread's own view shows a command
    // that isn't, and back leads to the subagent.
    ui.reveal(command.id);
    assert_eq!((ui.view.borrow().focus(), ui.view.borrow().rows().iter().any(|row| row.item == command.id.to_string() && row.open)), (Some(native_call), true));
    let other = Item { parent: None, ..command.clone() };
    let other = Item { id: Id::new(), ..other };
    ui.service_event(Event::ItemAdded { item: other.clone() });
    ui.reveal(other.id);
    assert_eq!((ui.view.borrow().focus(), ui.back.get()), (None, None));
    assert!(ui.view.borrow().row_of(other.id).is_some());
    assert_eq!(listed(&ui).len(), 2);
    ui.open_subagent(native_call);
    ui.go_back();
    assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());

    // Removing the project counts the threads the sidebar shows.
    assert_eq!(ui.threads_shown_in(garden.id), 1);
    let _ = task;
}

#[test]
fn the_sidebar_leaves_a_subagents_view() {
    let Subagents { ui, parent, task_call, native_call, items, .. } = subagents();
    let p = parent.thread.id;
    ui.open_subagent(task_call);
    // The parent picked in the sidebar: no way back is kept.
    ui.pick_thread(p);
    assert_eq!((ui.open.get(), ui.back.get()), (Some(p), None));
    // Picked while its own subagent is shown: the thread itself again.
    rows_in(&ui, p, &items);
    ui.open_subagent(native_call);
    ui.pick_thread(p);
    assert_eq!((ui.open.get(), ui.view.borrow().focus(), ui.back.get()), (Some(p), None, None));
    assert!(!ui.session.borrow().subagent_read_only);
}

#[test]
fn a_task_deleted_while_shown_gives_way_to_its_parent() {
    let Subagents { ui, garden, parent, task, task_call, .. } = subagents();
    let (p, t) = (parent.thread.id, task.thread.id);
    ui.open_subagent(task_call);
    assert_eq!(ui.open.get(), Some(t));
    ui.service_event(sidebar_with(&[&garden], &[&parent]));
    assert_eq!((ui.open.get(), ui.back.get()), (Some(p), None));
    assert_eq!(ui.session.borrow().subagent_of, "");
    // With its parent gone too, nothing is shown.
    ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
    ui.open_task(t);
    assert_eq!(ui.open.get(), Some(t));
    ui.service_event(sidebar_with(&[&garden], &[]));
    assert_eq!(ui.open.get(), None);
    assert_eq!(ui.session.borrow().thread_id, "");
}

#[test]
fn a_codex_chat_from_t3_is_read_only() {
    let ui = bare_ui();
    let thread = |provider: &str| ThreadView {
        thread: Thread {
            id: Id::new(),
            project: Id::new(),
            title: "From T3".into(),
            title_source: TitleSource::Generated,
            provider: provider.into(),
            session: None,
            model: ModelChoice { provider: provider.into(), model: "default".into(), options: Default::default() },
            permission_mode: PermissionMode::FullAccess,
            created_at: 0,
            last_activity_at: 0,
            settled_at: None,
            unsettled_at: None,
            context: None,
            folder: None,
            imported: None,
            fork_session: false,
            profile: None,
            pc_jobs: Vec::new(),
            pc_calls: Vec::new(),
            held: false,
            switched: Vec::new(),
            task: None,
        },
        state: ThreadState::Active,
        needs_user: false,
        failed: false,
        turn_running: false,
        jobs_running: 0,
    };
    let (codex, claude) = (thread("codex"), thread("claude"));
    let claude_info = ProviderInfo {
        id: "claude".into(),
        name: "Claude".into(),
        account: String::new(),
        available: true,
        problem: String::new(),
        models: Vec::new(),
        permission_modes: Vec::new(),
    };
    ui.service_event(Event::Providers { providers: vec![claude_info.clone()] });
    ui.service_event(Event::Sidebar { projects: Vec::new(), threads: vec![codex.clone(), claude.clone()], scratch: None, here: None });
    ui.open_thread(codex.thread.id);
    assert!(ui.session.borrow().thread_read_only);
    ui.open_thread(claude.thread.id);
    assert!(!ui.session.borrow().thread_read_only);
    // Once Kapelle has Codex, its chats are carried on like any other.
    let codex_info = ProviderInfo { id: "codex".into(), name: "Codex".into(), ..claude_info.clone() };
    ui.service_event(Event::Providers { providers: vec![claude_info.clone(), codex_info] });
    ui.open_thread(codex.thread.id);
    assert!(!ui.session.borrow().thread_read_only);
    // What its agent said is headed with its name, not Claude's.
    let said = Item {
        id: Id::new(),
        thread: codex.thread.id,
        parent: None,
        created_at: 1,
        updated_at: 1,
        body: ItemBody::AssistantMessage { text: "hi".into(), streaming: false },
    };
    ui.handle(UiEvent::Opened { thread: codex.thread.id, view: Box::new(ChatView::open("", vec![said], Vec::new())) });
    let header = |ui: &Ui| ui.view.borrow().rows().iter().find(|row| row.kind == RowKind::Speaker).map(|row| row.text.clone());
    assert_eq!(header(&ui).as_deref(), Some("Codex"));
    ui.service_event(Event::Providers { providers: vec![claude_info] });
    assert!(ui.session.borrow().thread_read_only);
    // An agent Kapelle doesn't have goes by its id.
    assert_eq!(header(&ui).as_deref(), Some("codex"));
    // Nothing is open: nothing to be read only.
    ui.open.set(None);
    ui.refresh_thread();
    assert!(!ui.session.borrow().thread_read_only);
}

#[test]
fn rows_keep_their_names_for_qml() {
    let item = ChatItem::from(ChatRow { kind: RowKind::Tool, added: 12, removed: -1, ..ChatRow::default() });
    assert_eq!(
        (item.kind.as_str(), &item.extra),
        ("tool", &json!({"added": 12, "removed": -1, "stripe": "", "panel": ""}))
    );
    // A subagent's row says so, beside what every tool row has.
    let item = ChatItem::from(ChatRow { kind: RowKind::Tool, added: -1, removed: -1, data: json!({"subagent": true}), ..ChatRow::default() });
    assert_eq!(item.extra, json!({"added": -1, "removed": -1, "subagent": true, "stripe": "", "panel": ""}));
    let item = ChatItem::from(ChatRow {
        kind: RowKind::Detail,
        hidden_lines: 60,
        stripe: Stripe::Agent,
        panel: Panel::Bottom,
        ..ChatRow::default()
    });
    assert_eq!(item.extra, json!({"hiddenLines": 60, "stripe": "agent", "panel": "bottom"}));
    let runs = json!([{"first": 1, "count": 2, "added": true}]);
    let item = ChatItem::from(ChatRow { kind: RowKind::Diff, hidden_lines: 3, data: runs.clone(), ..ChatRow::default() });
    assert_eq!((item.kind.as_str(), &item.extra), ("diff", &json!({"hiddenLines": 3, "runs": runs, "stripe": "", "panel": ""})));
    let item = ChatItem::from(ChatRow { kind: RowKind::Question, data: json!({"questions": []}), ..ChatRow::default() });
    assert_eq!(item.extra, json!({"questions": [], "stripe": "", "panel": ""}));
    assert_eq!(ChatItem::from(ChatRow { kind: RowKind::Turn, ..ChatRow::default() }).kind, "turn");
    assert_eq!(ChatItem::from(ChatRow { kind: RowKind::JobNote, ..ChatRow::default() }).kind, "jobNote");
    let side = SideItem::from(SideRow {
        id: "settled:x".into(),
        kind: SideKind::SettledHeader,
        project: "x".into(),
        thread: String::new(),
        title: "Settled".into(),
        needs_user: false,
        failed: false,
        count: 4,
        open: true,
        color: -1,
        project_title: String::new(),
        scratch: false,
        machine: String::new(),
        away: false,
        unknown_machine: false,
        detail: String::new(),
    });
    assert_eq!((side.kind.as_str(), side.count, side.key()), ("settledHeader", 4, "settled:x"));
    let scratch = SideItem::from(SideRow {
        id: "project:s".into(),
        kind: SideKind::Project,
        project: "s".into(),
        thread: String::new(),
        title: "Scratch".into(),
        needs_user: false,
        failed: false,
        count: 0,
        open: true,
        color: 3,
        project_title: String::new(),
        scratch: true,
        machine: "PC".into(),
        away: true,
        unknown_machine: false,
        detail: String::new(),
    });
    assert!(scratch.scratch);
    assert_eq!((scratch.machine.as_str(), scratch.away.as_str()), ("PC", "PC is disconnected"));
    assert_eq!(permission_name(PermissionMode::AcceptEdits), "acceptEdits");
}

fn machine(name: &str, id: Option<Id>) -> MachineView {
    MachineView {
        name: name.into(),
        id,
        connected: false,
        since: 5,
        reason: None,
        jobs_running: 0,
        ssh: name.to_lowercase(),
        data: None,
        linked: false,
        refused: false,
        lingering: None,
        calls_running: 0,
        other_id_answered: false,
        show_me: String::new(),
    }
}

fn check(gpus: &[&str], lingering: bool, waypipe_there: Option<bool>, waypipe_here: bool) -> MachineCheck {
    MachineCheck {
        kapelle: "0.5.1".into(),
        id: "6f1c0f3e-0000-4000-8000-000000000001".parse().unwrap(),
        os: "Fedora Linux 43".into(),
        cpus: 16,
        gpus: gpus.iter().map(|gpu| gpu.to_string()).collect(),
        lingering,
        waypipe_there,
        waypipe_here,
        screen_there: Some(true),
        screen_missing: Vec::new(),
    }
}

#[test]
fn machines_reach_the_session_with_their_projects() {
    let ui = bare_ui();
    let (pc, here) = (Id::new(), Id::new());
    let render = Project { machine: pc, ..project("render", None) };
    let notes = Project { machine: pc, ..project("notes", None) };
    let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
    let local = Project { machine: here, ..project("Billing", None) };
    let away = MachineView {
        connected: false,
        linked: true,
        reason: Some("ssh: connect to host pc port 22: No route to host".into()),
        jobs_running: 2,
        data: Some("dev".into()),
        lingering: Some(false),
        ..machine("PC", Some(pc))
    };
    // A machine set up as this very computer has none of its projects.
    let machines = vec![away, machine("Lab", None), machine("Self", Some(here))];
    ui.service_event(Event::Machines { machines: machines.clone() });
    ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render, local, notes], threads: Vec::new(), scratch: Some(scratch.id), here: None });
    assert_eq!(*ui.machines.borrow(), machines);
    let shown = ui.session.borrow().machines.clone();
    assert_eq!(
        shown[0],
        json!({
            "name": "PC", "ssh": "pc", "data": "dev", "connected": false, "linked": true, "refused": false, "since": 5,
            "reason": "ssh: connect to host pc port 22: No route to host", "lingering": false, "jobsRunning": 2,
            "projects": ["render", "notes"], "testing": false, "test": null, "otherIdAnswered": false,
        })
    );
    assert_eq!(shown[1]["projects"], json!([]));
    assert_eq!(shown[1]["data"], "");
    assert_eq!(shown[1]["reason"], "");
    assert_eq!(shown[1]["lingering"], Value::Null);
    assert_eq!(shown[2]["projects"], json!([]));
    assert_eq!(shown.as_array().unwrap().len(), 3);
    // Refused for another computer answering: the page offers to take it as that one.
    let refused = MachineView { refused: true, other_id_answered: true, reason: Some("PC answered as a different computer.".into()), ..machine("PC", Some(pc)) };
    ui.service_event(Event::Machines { machines: vec![refused] });
    assert_eq!(ui.session.borrow().machines[0]["otherIdAnswered"], true);
}

#[test]
fn the_quit_question_follows_the_threads_and_the_machines() {
    let ui = bare_ui();
    let pc = Id::new();
    let render = Project { machine: pc, ..project("render", None) };
    let jobs = ThreadView { state: ThreadState::Working, jobs_running: 2, ..profile_thread(&render, "train", false) };
    let turn = ThreadView { state: ThreadState::Working, turn_running: true, ..profile_thread(&render, "fix", false) };
    ui.service_event(sidebar_with(&[&render], &[&jobs]));
    assert_eq!(ui.session.borrow().quit_question, "");
    ui.service_event(Event::Machines { machines: vec![MachineView { jobs_running: 2, ..machine("PC", Some(pc)) }] });
    assert_eq!(ui.session.borrow().quit_question, "2 commands keep running on PC. Their threads are told when they end, once Kapelle runs again.");
    ui.service_event(sidebar_with(&[&render], &[&jobs, &turn]));
    assert!(ui.session.borrow().quit_question.starts_with("A thread is still working. Quitting stops it; you can continue it later. 2 commands"));
}

/// A sidebar with this computer's Scratch, a project on it and one on a PC, a thread in each.
fn here_and_on_a_pc(ui: &Ui) -> (ThreadView, ThreadView) {
    let (pc, here) = (Id::new(), Id::new());
    let render = Project { machine: pc, ..project("render", None) };
    let local = Project { machine: here, ..project("Billing", None) };
    let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
    let (away, home) = (profile_thread(&render, "train", false), profile_thread(&local, "fix", false));
    let threads = vec![away.clone(), home.clone()];
    ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render, local], threads, scratch: Some(scratch.id), here: None });
    (away, home)
}

#[test]
fn an_image_on_another_machine_that_failed_is_asked_again() {
    let ui = bare_ui();
    let (away, home) = here_and_on_a_pc(&ui);
    let failed = |view: &ThreadView| {
        let key = ((view.thread.project, None), "a.png".to_owned());
        ui.images.borrow_mut().asked.insert(key.clone());
        let body = ImageBody::Unreadable { message: "is disconnected".into() };
        ui.service_event(Event::ImageRead { project: view.thread.project, thread: None, target: "a.png".into(), body });
        let images = ui.images.borrow();
        (images.read.contains_key(&key), images.asked.contains(&key))
    };
    // A PC's failure may pass: nothing is kept, and it is asked again the next time it is shown.
    assert_eq!(failed(&away), (false, false));
    // One here is kept, as it was.
    assert_eq!(failed(&home), (true, false));
}

#[test]
fn an_image_reaches_the_reader() {
    let ui = bare_ui();
    let project = project("render", None);
    ui.service_event(Event::Sidebar { projects: vec![project.clone()], threads: Vec::new(), scratch: None, here: None });
    let read = |body: FileBody| {
        let request = Id::new();
        *ui.reading.borrow_mut() = Some((request, project.id, "a.png".into()));
        ui.handle(UiEvent::File { request, path: "/w/a.png".into(), display: "a.png".into(), line: None, markdown: false, body, rows: Vec::new() });
        let session = ui.session.borrow();
        (session.reader_state.clone(), session.reader_image.clone())
    };
    assert_eq!(read(FileBody::Image { url: "data:image/png;base64,AA==".into() }), ("image".into(), "data:image/png;base64,AA==".into()));
    assert_eq!(read(FileBody::NotImage), ("notImage".into(), String::new()));
    assert_eq!(read(FileBody::Text { text: "hi".into() }), ("text".into(), String::new()));
}

#[test]
fn a_file_on_another_machine_isnt_opened_in_another_app() {
    let ui = bare_ui();
    let (pc, here) = (Id::new(), Id::new());
    let render = Project { machine: pc, ..project("render", None) };
    let local = Project { machine: here, ..project("Billing", None) };
    let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
    // The reader's answer for `project`: whether it is on another machine.
    let read = |project: &Project| {
        let request = Id::new();
        *ui.reading.borrow_mut() = Some((request, project.id, "notes.md".into()));
        let (path, display) = (PathBuf::from("/w/notes.md"), "notes.md".to_owned());
        ui.handle(UiEvent::File { request, path, display, line: None, markdown: false, body: FileBody::Missing, rows: Vec::new() });
        ui.session.borrow().reader_remote
    };
    ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render.clone(), local.clone()], threads: Vec::new(), scratch: Some(scratch.id), here: None });
    assert!(read(&render));
    assert!(!read(&local));
    // Before Scratch is made, this computer isn't known: a machine in the settings is another.
    ui.service_event(Event::Sidebar { projects: vec![render.clone(), local.clone()], threads: Vec::new(), scratch: Some(scratch.id), here: None });
    assert!(!read(&render));
    ui.service_event(Event::Machines { machines: vec![machine("PC", Some(pc))] });
    assert!(read(&render));
    assert!(!read(&local));
}

#[test]
fn a_jobs_output_waiting_for_the_window_is_taken_in_at_once() {
    let (thread, train, eval) = (Id::new(), Id::new(), Id::new());
    let output = |job: Id, text: &str| UiEvent::Service(Event::JobOutput { thread, job, text: text.into() });
    let mut queue = Vec::new();
    let problem = UiEvent::Service(Event::Problem { message: "p".into() });
    for event in [output(train, "a"), output(eval, "x"), output(train, "b"), problem, output(train, "c"), output(train, "d")] {
        enqueue(&mut queue, event);
    }
    let waiting: Vec<String> = queue
        .iter()
        .map(|event| match event {
            UiEvent::Service(Event::JobOutput { job, text, .. }) => format!("{}:{text}", if *job == train { "train" } else { "eval" }),
            _ => "other".into(),
        })
        .collect();
    // Not past anything else.
    assert_eq!(waiting, ["train:ab", "eval:x", "other", "train:cd"]);
}

#[test]
fn a_project_on_a_machine_not_in_the_settings_isnt_taken_for_one_here() {
    let ui = bare_ui();
    let (gone, here) = (Id::new(), Id::new());
    let render = Project { machine: gone, ..project("render", None) };
    let local = Project { machine: here, ..project("Billing", None) };
    let train = ThreadView { state: ThreadState::Working, ..profile_thread(&render, "Train", false) };
    // Scratch isn't made yet: the service says which computer this is.
    let projects = vec![render.clone(), local.clone()];
    ui.service_event(Event::Sidebar { projects, threads: vec![train.clone()], scratch: Some(Id::new()), here: Some(here) });
    // Its machine is in the settings without an id, or not at all.
    for machines in [vec![machine("PC", None)], Vec::new()] {
        ui.service_event(Event::Machines { machines });
        // The reader doesn't take its files for files here.
        let read = |project: &Project| {
            let request = Id::new();
            *ui.reading.borrow_mut() = Some((request, project.id, "notes.md".into()));
            let (path, display) = (PathBuf::from("/w/notes.md"), "notes.md".to_owned());
            ui.handle(UiEvent::File { request, path, display, line: None, markdown: false, body: FileBody::Missing, rows: Vec::new() });
            ui.session.borrow().reader_remote
        };
        assert!(read(&render));
        assert!(!read(&local));
        // The sidebar marks it as on an unknown machine.
        let mark = |title: &str| {
            let items = ui.sidebar.borrow().items().to_vec();
            items.iter().find(|item| item.title == title).map(|item| (item.machine.clone(), item.away.clone())).unwrap()
        };
        let (unknown, problem) = (places::UNKNOWN_MACHINE.to_owned(), places::UNKNOWN_MACHINE_PROBLEM.to_owned());
        assert_eq!(mark("Train"), (unknown.clone(), problem.clone()));
        assert_eq!(mark("render"), (unknown.clone(), problem));
        assert_eq!(mark("Billing"), (String::new(), String::new()));
        // And so does the open thread's header, with nothing to reconnect.
        ui.open_thread(train.thread.id);
        let session = ui.session.borrow();
        let shown = (session.thread_machine.clone(), session.thread_machine_away, session.thread_machine_problem.clone(), session.thread_machine_unknown);
        assert_eq!(shown, (unknown, true, places::UNKNOWN_MACHINE_PROBLEM.to_owned(), true));
    }
}

#[test]
fn the_open_threads_machine_reaches_the_session_and_the_sidebar() {
    let ui = bare_ui();
    let (pc, here) = (Id::new(), Id::new());
    // Used last, it is listed first.
    let render = Project { machine: pc, last_used_at: 2, ..project("render", None) };
    let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
    let local = Project { machine: here, ..project("Billing", None) };
    let train = ThreadView { state: ThreadState::Working, jobs_running: 2, ..profile_thread(&render, "Train", false) };
    let invoice = profile_thread(&local, "Invoice", false);
    ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render.clone(), local], threads: vec![train.clone(), invoice.clone()], scratch: Some(scratch.id), here: None });
    let shown = |ui: &Ui| {
        let session = ui.session.borrow();
        (session.thread_machine.clone(), session.thread_machine_away, session.thread_machine_since, session.thread_machine_problem.clone(), session.thread_jobs)
    };
    let marks = |ui: &Ui| {
        ui.sidebar.borrow().items().iter().map(|item| (item.title.clone(), item.machine.clone(), !item.away.is_empty(), item.detail.clone())).collect::<Vec<_>>()
    };
    // A machine set up as this very computer is no other machine.
    let connected = MachineView { connected: true, linked: true, ..machine("PC", Some(pc)) };
    ui.service_event(Event::Machines { machines: vec![connected.clone(), machine("Self", Some(here))] });
    ui.open_thread(train.thread.id);
    assert_eq!(shown(&ui), ("PC".into(), false, 5.0, String::new(), 2));
    let s = String::new;
    assert_eq!(
        marks(&ui),
        [
            ("Working".into(), s(), false, s()),
            ("Train".into(), "PC".into(), false, "running on PC".into()),
            ("render".into(), "PC".into(), false, s()),
            ("Billing".into(), s(), false, s()),
            ("Invoice".into(), s(), false, s()),
        ]
    );

    // It goes away: the sidebar and the header say so.
    let lost = MachineView { connected: false, since: 1_000, reason: Some("PC closed the connection before saying hello.".into()), ..connected.clone() };
    ui.service_event(Event::Machines { machines: vec![lost] });
    assert_eq!(shown(&ui), ("PC".into(), true, 1_000.0, String::new(), 2));
    assert!(marks(&ui)[1].2 && marks(&ui)[2].2);
    // Refused: its message.
    let refused = MachineView { connected: false, refused: true, reason: Some("PC answers as another computer.".into()), ..connected.clone() };
    ui.service_event(Event::Machines { machines: vec![refused] });
    assert_eq!(shown(&ui), ("PC".into(), true, 5.0, "PC answers as another computer.".into(), 2));
    // What Show me lacks there.
    assert_eq!(ui.session.borrow().thread_show_me, "");
    let without = MachineView { show_me: "waypipe isn't installed on PC".into(), ..connected.clone() };
    ui.service_event(Event::Machines { machines: vec![without] });
    assert_eq!(ui.session.borrow().thread_show_me, "waypipe isn't installed on PC");
    // A thread here has no machine.
    ui.open_thread(invoice.thread.id);
    assert_eq!(shown(&ui), (String::new(), false, 0.0, String::new(), 0));
    assert_eq!(ui.session.borrow().thread_show_me, "");
}

#[test]
fn a_machines_test_is_shown_until_the_next() {
    let ui = bare_ui();
    let pc = Id::new();
    ui.service_event(Event::Machines { machines: vec![machine("PC", Some(pc)), machine("Lab", None)] });
    let shown = |ui: &Ui, at: usize| {
        let machines = ui.session.borrow().machines.clone();
        (machines[at]["testing"].clone(), machines[at]["test"].clone())
    };
    ui.test_machine("PC".into());
    assert_eq!(shown(&ui, 0), (json!(true), Value::Null));
    assert_eq!(shown(&ui, 1), (json!(false), Value::Null));
    ui.service_event(Event::MachineTested { name: "PC".into(), check: Some(check(&[], true, Some(true), true)), problem: None });
    let lines = test_lines("PC", &check(&[], true, Some(true), true));
    assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": lines, "problem": "" })));

    // Renamed, it keeps what its Test found; another Test starts afresh.
    ui.service_event(Event::Machines { machines: vec![machine("Box", Some(pc)), machine("Lab", None)] });
    assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": lines, "problem": "" })));
    ui.test_machine("Box".into());
    assert_eq!(shown(&ui, 0), (json!(true), Value::Null));
    ui.service_event(Event::MachineTested { name: "Box".into(), check: None, problem: Some("Box didn't answer in time.".into()) });
    assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": [], "problem": "Box didn't answer in time." })));

    // Removed, and added again under its name: nothing tested yet.
    ui.service_event(Event::Machines { machines: vec![machine("Lab", None)] });
    ui.service_event(Event::Machines { machines: vec![machine("Lab", None), machine("Box", None)] });
    assert_eq!(shown(&ui, 1), (json!(false), Value::Null));
}

#[test]
fn parent_folder_goes_up_one() {
    assert_eq!(parent_folder("/a/b"), "/a");
    assert_eq!(parent_folder("/a"), "/");
    assert_eq!(parent_folder("/"), "/");
    assert_eq!(parent_folder("/a/b/"), "/a");
    assert_eq!(parent_folder("/a//b"), "/a");
    assert_eq!(parent_folder("/home/me/my project"), "/home/me");
    assert_eq!(parent_folder("~/x"), "~");
    assert_eq!(parent_folder("~"), "~");
    assert_eq!(parent_folder(""), "");
}

#[test]
fn a_machines_folders_follow_the_last_ask() {
    let ui = bare_ui();
    let folders = |ui: &Ui| ui.session.borrow().folders.clone();
    let request = |ui: &Ui| id(folders(ui)["request"].as_str().unwrap()).unwrap();
    assert_eq!(folders(&ui)["waiting"], false);

    ui.list_folders("PC".into(), String::new());
    let home = request(&ui);
    assert_eq!(folders(&ui), json!({ "request": home.to_string(), "machine": "PC", "path": "", "folders": [], "problem": "", "waiting": true }));
    // Asked again before it said: only the last answer counts.
    ui.list_folders("PC".into(), "/srv".into());
    let srv = request(&ui);
    assert_ne!(srv, home);
    let answer = |request: Id, path: &str, names: &[&str], problem: Option<&str>| Event::Folders {
        request,
        machine: "PC".into(),
        path: path.into(),
        folders: names.iter().map(|name| name.to_string()).collect(),
        problem: problem.map(Into::into),
    };
    ui.service_event(answer(home, "/home/me", &["code"], None));
    assert_eq!(folders(&ui)["waiting"], true);
    assert_eq!(folders(&ui)["request"], srv.to_string());
    ui.service_event(answer(srv, "/srv", &["a b", "new\nline", ".dot"], None));
    assert_eq!(
        folders(&ui),
        json!({ "request": srv.to_string(), "machine": "PC", "path": "/srv", "folders": ["a b", "new\nline", ".dot"], "problem": "", "waiting": false })
    );

    // One that can't be listed says why, and shows nothing.
    ui.list_folders("PC".into(), "/srv/notes.txt".into());
    let file = request(&ui);
    ui.service_event(answer(file, "", &[], Some("/srv/notes.txt isn't a folder on pc.")));
    assert_eq!(
        folders(&ui),
        json!({ "request": file.to_string(), "machine": "PC", "path": "", "folders": [], "problem": "/srv/notes.txt isn't a folder on pc.", "waiting": false })
    );
    // A late answer to an earlier asking changes nothing.
    ui.service_event(answer(srv, "/srv", &["a b"], None));
    assert_eq!(folders(&ui)["problem"], "/srv/notes.txt isn't a folder on pc.");
}

#[test]
fn what_a_test_found_in_words() {
    assert_eq!(
        test_lines("PC", &check(&["NVIDIA GeForce RTX 4090", "Intel Arc A380"], true, Some(true), true)),
        [
            "Kapelle 0.5.1",
            "Fedora Linux 43, 16 CPUs, NVIDIA GeForce RTX 4090, Intel Arc A380",
            "Machine id 6f1c0f3e-0000-4000-8000-000000000001",
            "Lingering: on",
            "waypipe: on both",
            "Invisible screen on PC: yes",
        ]
    );
    let lines = test_lines("PC", &check(&[], false, Some(false), true));
    assert_eq!(lines[1], "Fedora Linux 43, 16 CPUs, no GPU found");
    assert_eq!(lines[3], "Lingering: off — work there stops when you log out of it");
    assert_eq!(lines[4], "waypipe: only on this computer");
    assert_eq!(test_lines("PC", &check(&[], true, Some(true), false))[4], "waypipe: only on PC");
    assert_eq!(test_lines("PC", &check(&[], true, Some(false), false))[4], "waypipe: on neither");
    assert_eq!(test_lines("PC", &check(&[], true, None, true))[4], "waypipe on PC: unknown (its Kapelle is older)");
    let without = MachineCheck { screen_there: Some(false), screen_missing: vec!["kwin_wayland".into()], ..check(&[], true, None, true) };
    assert_eq!(test_lines("PC", &without)[5], "Invisible screen on PC: no — kwin_wayland not installed there; windows open on its own desktop");
    assert_eq!(test_lines("PC", &MachineCheck { screen_there: None, ..without })[5], "Invisible screen on PC: unknown (its Kapelle is older)");
}

fn pc_job(label: &str, started_at: i64, ended: bool) -> PcJob {
    PcJob { id: Id::new(), label: label.into(), command: format!("python {label}.py"), started_at, ended }
}

#[test]
fn the_usage_reaches_the_session() {
    let ui = bare_ui();
    assert_eq!(ui.session.borrow().usage, Value::Null, "no meter before a reading");
    let usage = kapelle_core::protocol::UsageView {
        limits: vec![kapelle_core::usage::Limit { kind: "session".into(), label: "Session".into(), percent: 31.0, resets_at: Some(1_796_277_540) }],
        codex: Vec::new(),
        antigravity: Vec::new(),
        fetched_at: Some(1_796_270_000),
        error: None,
    };
    ui.service_event(Event::Usage { usage: usage.clone() });
    assert_eq!(ui.session.borrow().usage, serde_json::to_value(&usage).unwrap());
    assert_eq!(ui.session.borrow().usage["limits"][0]["resetsAt"], 1_796_277_540);
}

#[test]
fn the_open_threads_pc_jobs_reach_the_session() {
    let ui = bare_ui();
    let pc = Id::new();
    let render = Project { machine: pc, ..project("render", None) };
    let (train, eval, export) = (pc_job("train", 1_000, false), pc_job("eval", 2_000, false), pc_job("export", 500, true));
    let mut denoiser = profile_thread(&render, "Train the denoiser", false);
    denoiser.thread.pc_jobs = vec![export.clone(), train.clone(), eval.clone()];
    let other = profile_thread(&render, "Other", false);
    ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
    assert_eq!(ui.session.borrow().pc_jobs, json!([]));

    // Those that haven't ended, as they are listed.
    ui.open_thread(denoiser.thread.id);
    assert_eq!(
        ui.session.borrow().pc_jobs,
        json!([
            { "id": train.id.to_string(), "label": "train", "command": "python train.py", "startedAt": 1_000 },
            { "id": eval.id.to_string(), "label": "eval", "command": "python eval.py", "startedAt": 2_000 },
        ])
    );
    // One ends.
    denoiser.thread.pc_jobs = vec![train.clone(), PcJob { ended: true, ..eval.clone() }];
    ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
    assert_eq!(ui.session.borrow().pc_jobs.as_array().unwrap().len(), 1);
    assert_eq!(ui.session.borrow().pc_jobs[0]["label"], "train");
    // Another thread has none; nor does no thread.
    ui.open_thread(other.thread.id);
    assert_eq!(ui.session.borrow().pc_jobs, json!([]));
    ui.open_thread(denoiser.thread.id);
    ui.close_thread();
    assert_eq!(ui.session.borrow().pc_jobs, json!([]));
}

#[test]
fn a_jobs_output_is_shown_from_its_tail_and_kept_to_64_kib() {
    let ui = bare_ui();
    let pc = Id::new();
    let render = Project { machine: pc, ..project("render", None) };
    let (train, eval) = (pc_job("train", 1_000, false), pc_job("eval", 2_000, false));
    let mut denoiser = profile_thread(&render, "Train the denoiser", false);
    denoiser.thread.pc_jobs = vec![train.clone(), eval.clone()];
    let other = profile_thread(&render, "Other", false);
    ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
    ui.open_thread(denoiser.thread.id);
    let outputs = |ui: &Ui| ui.session.borrow().job_outputs.clone();
    let output = |thread: Id, job: Id, text: &str| Event::JobOutput { thread, job, text: text.into() };
    let (thread, train_id) = (denoiser.thread.id, train.id.to_string());
    assert_eq!(outputs(&ui), json!({}));

    // Output not asked for is dropped.
    ui.service_event(output(thread, train.id, "epoch 1\n"));
    assert_eq!(outputs(&ui), json!({}));
    // Asked for: it shows as it comes; another thread's doesn't.
    ui.watch_job(train.id, true);
    assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
    ui.service_event(output(thread, train.id, "epoch 2\n"));
    ui.service_event(output(other.thread.id, train.id, "not this\n"));
    ui.service_event(output(thread, train.id, "epoch 3\n"));
    assert_eq!(outputs(&ui), json!({ train_id.clone(): "epoch 2\nepoch 3\n" }));

    // A job that wrote a lot: only its last 64 KiB are kept, cut
    // between characters.
    let mut all = String::from("epoch 2\nepoch 3\n");
    for n in 0..40 {
        let piece = format!("{n}{}\n", "é".repeat(1_000));
        all.push_str(&piece);
        ui.service_event(output(thread, train.id, &piece));
    }
    let kept = outputs(&ui)[&train_id].as_str().unwrap().to_owned();
    assert!(all.len() > SHOWN_OUTPUT + 10_000);
    assert!(kept.len() <= SHOWN_OUTPUT && kept.len() > SHOWN_OUTPUT - 4, "{}", kept.len());
    assert!(all.ends_with(&kept));
    assert!(kept.ends_with(&format!("39{}\n", "é".repeat(1_000))));

    // Asked for again, it starts over: the service sends the tail again.
    ui.watch_job(train.id, true);
    assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
    ui.service_event(output(thread, train.id, "epoch 4\n"));
    assert_eq!(outputs(&ui), json!({ train_id.clone(): "epoch 4\n" }));
    // Hidden: let go of, and what still comes is dropped.
    ui.watch_job(train.id, false);
    ui.service_event(output(thread, train.id, "epoch 5\n"));
    assert_eq!(outputs(&ui), json!({}));

    // A job that ends takes its output along.
    ui.watch_job(train.id, true);
    ui.watch_job(eval.id, true);
    ui.service_event(output(thread, eval.id, "loss 0.1\n"));
    denoiser.thread.pc_jobs = vec![train.clone(), PcJob { ended: true, ..eval.clone() }];
    ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
    assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
    // So does another thread opened: the service stops the watch then.
    ui.open_thread(other.thread.id);
    assert_eq!(outputs(&ui), json!({}));
    ui.open_thread(denoiser.thread.id);
    ui.service_event(output(thread, train.id, "epoch 6\n"));
    assert_eq!(outputs(&ui), json!({}));
    // And no thread open.
    ui.watch_job(train.id, true);
    ui.close_thread();
    assert_eq!(outputs(&ui), json!({}));
    ui.watch_job(train.id, true);
    assert_eq!(outputs(&ui), json!({}));
}

/// Every `Backend.<slot>(…)` and `session.<property>` the QML (and its tests) uses is one the
/// Rust side has: a typo, or a slot renamed on one side only, fails here rather than as a
/// warning at run time.
#[test]
fn what_qml_uses_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let camel = |name: &str| {
        let mut parts = name.split('_');
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let mut chars = part.chars();
            out.extend(chars.next().map(|c| c.to_ascii_uppercase()));
            out.push_str(chars.as_str());
        }
        out
    };
    let words = |text: &str, before: &str, after: &str| -> std::collections::BTreeSet<String> {
        text.match_indices(before)
            .filter_map(|(at, _)| {
                let rest = &text[at + before.len()..];
                let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                rest[name.len()..].starts_with(after).then_some(name)
            })
            .filter(|name| !name.is_empty())
            .collect()
    };
    let (session, backend) = (read("src/ui/session.rs"), read("src/ui/backend.rs"));
    let mut properties = words(&session, " \"", "\":");
    // What QML (its tests) calls on the session: its signals.
    properties.extend(words(&session, "        fn ", "("));
    assert!(properties.len() > 70, "{properties:?}");
    let mut slots = words(&backend, "        fn ", "(ui");
    slots.extend(words(&backend, "#[qslot]\n    fn ", "(&self"));
    let slots: std::collections::BTreeSet<String> = slots.iter().map(|slot| camel(slot)).collect();
    assert!(slots.len() > 80, "{slots:?}");
    let mut qml = String::new();
    for dir in ["src/qml", "src/qml/rows", "tests/qml"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "qml") {
                qml.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }
    let missing_slots: Vec<String> = words(&qml, "Backend.", "(").into_iter().filter(|slot| !slots.contains(slot)).collect();
    assert!(missing_slots.is_empty(), "slots QML calls that Backend hasn't: {missing_slots:?}");
    let used: std::collections::BTreeSet<String> = words(&qml, "session.", "").into_iter().filter(|name| name.chars().next().is_some_and(|c| c.is_ascii_lowercase())).collect();
    let missing: Vec<&String> = used.iter().filter(|name| !properties.contains(*name)).collect();
    assert!(missing.is_empty(), "session properties QML reads that Session hasn't: {missing:?}");
}

/// What Settings → Computers shows says "computer" and "device", never how one is reached
/// underneath ("machine", "remote"): the words of every `text`, `title`, `description` and the
/// like in its QML.
#[test]
fn the_computers_page_says_computer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut shown = Vec::new();
    for file in ["src/qml/ComputersPage.qml", "src/qml/MachineList.qml"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        for line in text.lines().map(str::trim) {
            let Some((name, value)) = line.split_once(':') else { continue };
            if ["text", "title", "subtitle", "description", "label", "placeholderText", "actionText"].contains(&name) {
                // The quoted parts only: what is computed around them is code.
                shown.extend(value.split('"').skip(1).step_by(2).map(str::to_string));
            }
        }
    }
    assert!(shown.len() > 30, "{shown:?}");
    let wrong: Vec<&String> = shown.iter().filter(|words| ["machine", "remote"].iter().any(|word| words.to_lowercase().contains(word))).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_window_onto_an_older_service_asks_to_restart_it() {
    let ui = bare_ui();
    ui.service_event(Event::Service { connected: true, reason: None });
    ui.service_event(Event::ServiceOutdated { kapelle: "0.8.15".into(), working: 2 });
    assert_eq!(ui.session.borrow().service_outdated, "0.8.15");
    assert_eq!(ui.session.borrow().service_working, 2);
    ui.service_event(Event::Service { connected: false, reason: Some("Connection refused".into()) });
    assert_eq!(ui.session.borrow().service_state, "Kapelle stopped running on this computer: Connection refused. Trying again…");
    // The new one, of this version: nothing more to ask.
    ui.service_event(Event::Service { connected: true, reason: None });
    assert_eq!(ui.session.borrow().service_state, "");
    assert_eq!(ui.session.borrow().service_outdated, "");
}

#[test]
fn a_restarting_service_says_so_until_it_is_back() {
    let ui = bare_ui();
    ui.service_event(Event::Stopping { restart: true });
    assert_eq!(ui.session.borrow().service_state, "Kapelle is restarting…");
    ui.service_event(Event::Service { connected: false, reason: Some("Connection refused".into()) });
    assert_eq!(ui.session.borrow().service_state, "Kapelle is restarting…");
    ui.service_event(Event::Service { connected: true, reason: None });
    assert_eq!(ui.session.borrow().service_state, "");
}

#[test]
fn the_service_note_shows_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ui.json");
    let ui = Ui::new(Rc::default(), Rc::default(), Rc::default(), Rc::default(), file.clone());
    assert!(!ui.session.borrow().service_note, "a window with a service of its own has no such note");
    ui.onto_service();
    assert!(ui.session.borrow().onto_service);
    assert!(ui.session.borrow().service_note);
    ui.service_note_seen();
    assert!(!ui.session.borrow().service_note);
    let again = Ui::new(Rc::default(), Rc::default(), Rc::default(), Rc::default(), file);
    again.onto_service();
    assert!(!again.session.borrow().service_note);
}

#[test]
fn the_stop_question_follows_the_threads_and_who_is_connected() {
    let ui = bare_ui();
    let here = project("here", None);
    let turn = ThreadView { state: ThreadState::Working, turn_running: true, ..profile_thread(&here, "fix", false) };
    ui.service_event(sidebar_with(&[&here], &[&turn]));
    assert_eq!(ui.session.borrow().stop_question, "1 thread is working.");
    let pc = kapelle_core::protocol::PairedView {
        name: "PC".into(),
        key: "k".into(),
        computer: true,
        connected: 1,
        paired: 0,
        may: kapelle_core::config::Allows::default(),
        allows: None,
        direct: Vec::new(),
        relay: None,
        host: false,
        machine: None,
        said: None,
    };
    ui.service_event(Event::RemoteAccess { view: kapelle_core::protocol::RemoteAccessView { paired: vec![pc], ..Default::default() } });
    assert_eq!(ui.session.borrow().stop_question, "1 thread is working and PC uses this computer.");
}

#[test]
fn an_older_window_opens_again_as_the_new_version() {
    let ui = bare_ui();
    // This window's program was replaced on disk: the update is the service's, not to be undone.
    ui.exe_replaced.set(|| true);
    ui.service_event(Event::Service { connected: true, reason: None });
    ui.service_event(Event::ServiceOutdated { kapelle: "0.8.17".into(), working: 1 });
    assert!(ui.session.borrow().window_outdated);
    assert_eq!(ui.session.borrow().service_outdated, "", "it doesn't offer to restart a newer service");
}

#[test]
fn a_replaced_program_is_known_by_its_link() {
    assert!(exe_replaced_at(Path::new("/usr/bin/kapelle (deleted)")));
    assert!(!exe_replaced_at(Path::new("/usr/bin/kapelle")));
}

#[test]
fn kapelle_starts_again_as_it_was_started() {
    assert_eq!(program_to_start(Some("kapelle".into()), PathBuf::from("/usr/bin/kapelle (deleted)")), PathBuf::from("kapelle"));
    assert_eq!(program_to_start(Some("/opt/k/kapelle".into()), PathBuf::from("/x")), PathBuf::from("/opt/k/kapelle"));
    assert_eq!(program_to_start(None, PathBuf::from("/usr/bin/kapelle (deleted)")), PathBuf::from("/usr/bin/kapelle"));
}
