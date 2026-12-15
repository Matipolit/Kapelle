//! Codex threads through the whole service, on the fake `codex` beside the fake `claude`.

use crate::common;
use crate::machine_common;

use std::path::Path;

use common::*;
use kapelle_core::model::{Id, Item, ItemBody, ModelChoice, PermissionMode, ThreadState};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::t3::fixture::T3Home;
use serde_json::{Value, json};

fn codex_model() -> ModelChoice {
    ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: [("effort".into(), "low".into())].into() }
}

/// A message to `thread` on Codex.
fn send_codex(thread: Id, project: Id, text: &str) -> Command {
    Command::Send { thread, project, text: text.into(), images: Vec::new(), files: Vec::new(), model: codex_model(), permission_mode: PermissionMode::FullAccess, profile: None }
}

fn items(h: &Harness, thread: Id) -> Vec<Item> {
    h.send(Command::OpenThread { thread });
    match h.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)) {
        Event::ThreadOpened { items, .. } => items,
        _ => unreachable!(),
    }
}

/// The requests of `method` Kapelle sent the fake Codex.
fn sent(log: &Path, method: &str) -> Vec<Value> {
    codex_requests(log).into_iter().filter(|request| request["method"] == method).collect()
}

/// Sends, and waits for the turn to come and go.
fn turn(h: &Harness, thread: Id, text: &str) {
    h.send(send_codex(thread, h.project(), text));
    h.wait_thread(thread, |v| v.state == ThreadState::Working);
    h.wait_thread(thread, |v| v.state == ThreadState::Active);
}

#[test]
fn a_codex_thread_end_to_end() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    turn(&h, t, "change the notes");
    let bodies: Vec<ItemBody> = items(&h, t).into_iter().map(|item| item.body).collect();
    assert_eq!(bodies[0], ItemBody::UserMessage { text: "change the notes".into() });
    assert!(bodies.contains(&ItemBody::AssistantMessage { text: "Changed the first line to done.".into(), streaming: false }), "{bodies:?}");
    let stored = h.thread(t);
    assert_eq!((stored.provider.as_str(), stored.session.as_deref()), ("codex", Some("thr-1")));
    let start = &sent(&h.codex_log(), "thread/start")[0]["params"];
    assert_eq!((start["model"].as_str(), start["config"]["model_reasoning_effort"].as_str()), (Some("gpt-6-luna"), Some("low")));
    assert_eq!(start["cwd"].as_str(), h.project_dir().to_str());
    // Claude wasn't asked to run it.
    assert!(session_argvs(&h.log()).is_empty());
}

#[test]
fn codex_is_listed_with_its_models() {
    let h = Harness::with_codex("turn", "service");
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "codex" && !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    let codex = providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(codex.available, "{}", codex.problem);
    assert_eq!((codex.name.as_str(), codex.account.as_str()), ("Codex", "user@example.com"));
    assert_eq!(codex.models[0].id, "gpt-6.2-sol");
    assert_eq!(codex.permission_modes, [PermissionMode::FullAccess, PermissionMode::Ask]);
}

#[test]
fn codex_thread_resumes_after_the_server_died() {
    let h = Harness::with_codex("turn", "service_dies");
    let t = Id::new();
    turn(&h, t, "change the notes");
    // The process dies 100 ms after the turn; the thread's session with it.
    std::thread::sleep(std::time::Duration::from_millis(400));
    turn(&h, t, "and again");
    assert_eq!(codex_processes(&h.codex_log()), 2);
    let resumed = sent(&h.codex_log(), "thread/resume");
    assert_eq!(resumed.len(), 1, "{resumed:?}");
    assert_eq!(resumed[0]["params"]["threadId"], "thr-1");
}

#[test]
fn codex_missing_keeps_the_message() {
    let h = Harness::with_codex_program("turn", "/nonexistent/codex".into());
    let t = Id::new();
    h.send(send_codex(t, h.project(), "hello"));
    let Event::SendFailed { text, message, .. } = h.wait(|e| matches!(e, Event::SendFailed { .. })) else { unreachable!() };
    assert_eq!(text, "hello");
    assert!(message.starts_with("Couldn't start Codex:") && message.ends_with("Run `codex` in a terminal to fix this."), "{message}");
    assert!(h.sidebar().1.is_empty());
}

#[test]
fn imported_codex_chat_carries_on() {
    let h = Harness::with_codex("turn", "service");
    let t3 = T3Home::new(&h.t3_home());
    t3.project("p-kap", "Kapelle in T3", &h.project_dir());
    t3.thread(
        "t-c",
        "p-kap",
        json!({
            "title": "Prune the hedge",
            "createdAt": "2026-10-03T09:00:00.000Z",
            "updatedAt": "2026-10-03T09:00:00.000Z",
            "modelSelection": { "instanceId": "codex_0a1b2c3d", "model": "gpt-6.2-sol" },
            "activeProviderThreadId": "pt-c",
            "titleRenamed": null, "settledOverride": null, "settledAt": null, "unsettledAt": null, "worktreePath": null, "lineage": null,
        }),
    );
    t3.item("t-c", 1, Some("t-c-r1"), json!({ "type": "user_message", "status": "completed", "text": "How tall?" }));
    t3.item("t-c", 2, Some("t-c-r1"), json!({ "type": "assistant_message", "status": "completed", "text": "Two metres." }));
    t3.count("t-c", 2);
    t3.provider_thread("pt-c", "t-c", "thr-7");
    h.send(Command::ImportT3Chats { chats: vec!["t-c".into()], profile: None });
    h.wait(|e| matches!(e, Event::T3ImportDone { imported: 1, .. }));
    let found = |threads: &[kapelle_core::protocol::ThreadView]| threads.iter().find(|view| view.thread.imported.as_ref().is_some_and(|imported| imported.id == "t-c")).cloned();
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { threads, .. } if found(threads).is_some()));
    let Event::Sidebar { threads, .. } = event else { unreachable!() };
    let thread = found(&threads).unwrap().thread;
    assert_eq!(thread.provider, "codex");
    let model = ModelChoice { provider: "codex".into(), model: "gpt-6.2-sol".into(), options: Default::default() };
    h.send(Command::Send { thread: thread.id, project: thread.project, text: "shorter".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::FullAccess, profile: None });
    h.wait_thread(thread.id, |v| v.state == ThreadState::Working);
    h.wait_thread(thread.id, |v| v.state == ThreadState::Active);
    let forked = sent(&h.codex_log(), "thread/fork");
    assert_eq!(forked.len(), 1, "{forked:?}");
    assert_eq!(forked[0]["params"]["threadId"], "thr-7");
    let stored = h.thread(thread.id);
    assert_eq!((stored.session.as_deref(), stored.fork_session), (Some("thr-1"), false));
}

/// Waits for a turn on Claude.
fn claude_turn(h: &Harness, thread: Id, text: &str) {
    h.send(send(thread, h.project(), text));
    h.wait_thread(thread, |v| v.state == ThreadState::Working);
    h.wait_thread(thread, |v| v.state == ThreadState::Active);
}

fn notices(h: &Harness, thread: Id) -> Vec<String> {
    items(h, thread)
        .into_iter()
        .filter_map(|item| match item.body {
            ItemBody::Notice { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn switching_to_codex_hands_the_history() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    claude_turn(&h, t, "hello");
    h.send(Command::SetThreadOptions { thread: t, model: codex_model(), permission_mode: PermissionMode::FullAccess });
    turn(&h, t, "more");
    let text = sent(&h.codex_log(), "turn/start")[0]["params"]["input"][0]["text"].as_str().unwrap().to_string();
    assert!(text.starts_with("<thread-history>") && text.contains("User: hello\n\nClaude: one") && text.ends_with("more"), "{text}");
    // A new Codex thread, not a resumed one.
    assert!(sent(&h.codex_log(), "thread/resume").is_empty());
    assert!(notices(&h, t).contains(&"Codex took over from Claude and was given the thread's history.".to_string()), "{:?}", notices(&h, t));
    let stored = h.thread(t);
    assert_eq!((stored.provider.as_str(), stored.session.as_deref()), ("codex", Some("thr-1")));
    assert_eq!(stored.switched.len(), 1);
    assert!(stored.switched[0].handed && stored.switched[0].from == "claude");
}

#[test]
fn switching_twice_labels_each_speaker() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    claude_turn(&h, t, "hello");
    h.send(Command::SetThreadOptions { thread: t, model: codex_model(), permission_mode: PermissionMode::FullAccess });
    turn(&h, t, "more");
    h.send(Command::SetThreadOptions { thread: t, model: default_model(), permission_mode: PermissionMode::FullAccess });
    claude_turn(&h, t, "back");
    let texts = user_texts(&h.log());
    let last = texts.last().unwrap();
    let (claude, codex) = (last.find("Claude: one").unwrap_or_else(|| panic!("Claude: {texts:?}")), last.find("Codex: Changed the first line to done.").unwrap_or_else(|| panic!("Codex: {texts:?}")));
    assert!(claude < codex && last.ends_with("back"), "{last}");
    // A new Claude session: the first one missed what Codex did.
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 2);
    assert!(!argvs[1].contains(&"--resume".to_string()), "{argvs:?}");
    assert!(notices(&h, t).contains(&"Claude took over from Codex and was given the thread's history.".to_string()));
}

#[test]
fn accept_edits_becomes_ask_on_codex() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    h.send(Command::Send { thread: t, project: h.project(), text: "hello".into(), images: Vec::new(), files: Vec::new(), model: default_model(), permission_mode: PermissionMode::AcceptEdits, profile: None });
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    h.send(Command::SetThreadOptions { thread: t, model: codex_model(), permission_mode: PermissionMode::AcceptEdits });
    h.send(Command::Send { thread: t, project: h.project(), text: "more".into(), images: Vec::new(), files: Vec::new(), model: codex_model(), permission_mode: PermissionMode::AcceptEdits, profile: None });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(h.thread(t).permission_mode, PermissionMode::Ask);
    assert_eq!(sent(&h.codex_log(), "thread/start")[0]["params"]["approvalPolicy"], "untrusted");
    // A new thread on Codex in it, too.
    let fresh = Id::new();
    h.send(Command::Send { thread: fresh, project: h.project(), text: "hi".into(), images: Vec::new(), files: Vec::new(), model: codex_model(), permission_mode: PermissionMode::AcceptEdits, profile: None });
    h.wait_thread(fresh, |v| v.state == ThreadState::Active);
    assert_eq!(h.thread(fresh).permission_mode, PermissionMode::Ask);
}

#[test]
fn a_lost_codex_thread_says_codex() {
    let h = Harness::with_codex("turn", "service_missing");
    let t = Id::new();
    turn(&h, t, "first");
    // Its session is closed for being idle; the next resumes, and Codex no longer has it.
    std::thread::sleep(std::time::Duration::from_millis(700));
    turn(&h, t, "second");
    assert_eq!(sent(&h.codex_log(), "thread/resume").len(), 1);
    assert!(notices(&h, t).contains(&"Codex no longer had this conversation; Kapelle gave the agent the thread's history.".to_string()), "{:?}", notices(&h, t));
}

#[test]
fn codex_dying_mid_turn_says_codex() {
    let h = Harness::with_codex("turn", "service_dies_mid_turn");
    let t = Id::new();
    h.send(send_codex(t, h.project(), "talk"));
    let view = h.wait_thread(t, |v| v.failed);
    assert!(!view.thread.title.is_empty());
    let errors: Vec<String> = items(&h, t)
        .into_iter()
        .filter_map(|item| match item.body {
            ItemBody::Error { message } => Some(message),
            _ => None,
        })
        .collect();
    assert!(errors.iter().any(|error| error.starts_with("Codex stopped unexpectedly") && error.contains("boom")), "{errors:?}");
}

#[test]
fn a_switch_mid_turn_leaves_the_old_agents_lines_its_own() {
    let h = Harness::with_codex("slow_turn", "service");
    let t = Id::new();
    h.send(send(t, h.project(), "hello"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // Claude hasn't answered yet: the message to Codex waits for its turn.
    h.send(send_codex(t, h.project(), "more"));
    let codex_turn = || sent(&h.codex_log(), "turn/start");
    eventually("Codex got the message", || !codex_turn().is_empty());
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let text = codex_turn()[0]["params"]["input"][0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("Claude: one") && !text.contains("Codex: one"), "{text}");
}

#[test]
fn switching_back_before_a_message_keeps_the_conversation() {
    let h = Harness::with_codex("turn", "service");
    let t = Id::new();
    claude_turn(&h, t, "hello");
    let session = h.thread(t).session.expect("Claude's session");
    h.send(Command::SetThreadOptions { thread: t, model: codex_model(), permission_mode: PermissionMode::FullAccess });
    h.send(Command::SetThreadOptions { thread: t, model: default_model(), permission_mode: PermissionMode::FullAccess });
    claude_turn(&h, t, "again");
    let stored = h.thread(t);
    assert_eq!((stored.provider.as_str(), stored.switched.len()), ("claude", 0));
    // The same conversation carried on, with no history handed and no one taking over.
    assert_eq!(user_texts(&h.log()).last().map(String::as_str), Some("again"));
    assert!(session_argvs(&h.log()).iter().all(|argv| !argv.contains(&"--resume".to_string()) || has_pair(argv, "--resume", &session)));
    assert!(!notices(&h, t).iter().any(|notice| notice.contains("took over")), "{:?}", notices(&h, t));
    assert!(codex_requests(&h.codex_log()).iter().all(|request| request["method"] != "thread/start"));
}

#[test]
fn a_codex_thread_in_a_project_on_another_machine_runs_on_a_process_of_its_own() {
    let pc = machine_common::Pc::start(machine_common::MACHINE);
    let h = Harness::with_config_and_codex("turn", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), "service_hang");
    let folder = pc.folder("work");
    std::fs::write(folder.join("CLAUDE.md"), "Use tabs.\n").unwrap();
    h.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    let (here, there) = (Id::new(), Id::new());
    let log = h.codex_log();
    h.send(send_codex(here, h.project(), "hello"));
    h.wait_thread(here, |v| v.turn_running);
    h.send(send_codex(there, project, "hello"));
    h.wait_thread(there, |v| v.turn_running);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while sent(&log, "turn/start").len() < 2 {
        assert!(std::time::Instant::now() < deadline, "{:?}", codex_requests(&log));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // The local thread on the first process; the PC's on a second, with a catalog of its own.
    let argvs = argvs(&log);
    assert_eq!(argvs.len(), 2, "{argvs:?}");
    assert_eq!(argvs[0], ["app-server"]);
    assert_eq!(argvs[1][..2], ["app-server", "-c"]);
    assert!(argvs[1][2].starts_with("model_catalog_json="), "{argvs:?}");
    let starts: Vec<(u64, Value)> = read_log(&log)
        .into_iter()
        .filter(|entry| entry["in"]["method"] == "thread/start")
        .map(|entry| (entry["pid"].as_u64().unwrap(), entry["in"]["params"].clone()))
        .collect();
    let [(local_pid, local), (pc_pid, remote)] = &starts[..] else { panic!("{starts:?}") };
    assert_ne!(local_pid, pc_pid);
    assert_eq!(local["cwd"].as_str(), h.project_dir().to_str());
    assert!(local["config"].get("features").is_none(), "{local}");
    // In the stand-in, its own tools off, the `kapelle` ones in their place, in Full access.
    assert_eq!(remote["cwd"].as_str(), h.stand_in(project).to_str());
    assert_eq!(remote["config"]["features"], json!({ "shell_tool": false, "view_image": false }));
    assert_eq!(remote["config"]["mcp_servers"]["kapelle"]["args"][2], h.mcp_token(there).as_str());
    assert_eq!((remote["approvalPolicy"].as_str(), remote["sandbox"].as_str()), (Some("never"), Some("danger-full-access")));
    let said = remote["developerInstructions"].as_str().unwrap();
    assert!(said.contains("You are working on the machine `PC`") && said.contains("Use tabs."), "{said}");

    // A `kapelle` tool called by the PC thread's session runs on the PC.
    let mut client = common::mcp::connect(&h, there);
    let wrote = client.call(2, "Write", json!({ "file_path": folder.join("hello.txt"), "content": "from Codex\n" }));
    assert_eq!(wrote["isError"], false, "{wrote}");
    assert_eq!(std::fs::read_to_string(folder.join("hello.txt")).unwrap(), "from Codex\n");
}

#[test]
fn codex_limits_join_the_usage() {
    let h = Harness::with_codex_and_usage("turn", "rate_limits", json!({"limits": [{"kind": "session", "percent": 31}]}));
    let first = h.seen_or_wait(|e| matches!(e, Event::Usage { .. }));
    let Event::Usage { usage } = first else { unreachable!() };
    assert_eq!(usage.limits.iter().map(|limit| limit.percent).collect::<Vec<_>>(), [31.0]);
    assert!(usage.codex.is_empty());
    turn(&h, Id::new(), "talk");
    let joined = h.seen_or_wait(|e| matches!(e, Event::Usage { usage } if !usage.codex.is_empty()));
    let Event::Usage { usage } = joined else { unreachable!() };
    assert_eq!(usage.codex.iter().map(|limit| (limit.label.as_str(), limit.percent)).collect::<Vec<_>>(), [("Codex · 5-hour", 42.0), ("Codex · weekly", 7.0)]);
    assert_eq!(usage.limits.len(), 1);
}

#[test]
fn codex_limits_are_sent_without_claude_s_reading_and_cached() {
    let mut h = Harness::with_codex("turn", "rate_limits");
    turn(&h, Id::new(), "talk");
    let Event::Usage { usage } = h.seen_or_wait(|e| matches!(e, Event::Usage { usage } if !usage.codex.is_empty())) else { unreachable!() };
    assert!(usage.limits.is_empty());
    assert_eq!(usage.codex.iter().map(|limit| (limit.label.as_str(), limit.percent)).collect::<Vec<_>>(), [("Codex · 5-hour", 42.0), ("Codex · weekly", 7.0)]);
    // Restarting loads the cached limits immediately, before any Codex turn runs.
    h.restart();
    let Event::Usage { usage: after } = h.seen_or_wait(|e| matches!(e, Event::Usage { usage } if !usage.codex.is_empty())) else { unreachable!() };
    assert_eq!(after.codex, usage.codex);
}

#[test]
fn a_codex_subagents_work_is_under_its_call() {
    let h = Harness::with_codex("turn", "subagent");
    let t = Id::new();
    h.send(send_codex(t, h.project(), "have a subagent read the notes"));
    // The subagent's approval is the thread's to answer, and it runs meanwhile, tied to its call.
    h.wait_thread(t, |v| v.needs_user);
    let item = items(&h, t).into_iter().find(|item| matches!(item.body, ItemBody::Approval { .. })).expect("the subagent's approval");
    let running = h.seen_or_wait(|e| matches!(e, Event::Background { thread, tasks } if *thread == t && !tasks.is_empty()));
    let Event::Background { tasks, .. } = running else { unreachable!() };
    assert_eq!((tasks[0].id.as_str(), tasks[0].kind.as_str(), tasks[0].description.as_str()), ("child-1", "subagent", "Read notes.txt"));
    h.send(Command::AnswerApproval { thread: t, item: item.id, allow: true });
    h.wait_thread(t, |v| !v.needs_user && v.state == ThreadState::Active);
    let items = items(&h, t);
    let call = items.iter().find(|item| matches!(&item.body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::Subagent, .. })).expect("the call");
    assert_eq!(tasks[0].item, Some(call.id));
    // Its approval is under its call too.
    assert_eq!(items.iter().find(|answered| answered.id == item.id).unwrap().parent, Some(call.id));
    let under: Vec<&ItemBody> = items.iter().filter(|item| item.parent == Some(call.id)).map(|item| &item.body).collect();
    assert!(matches!(under[..], [ItemBody::ToolCall { .. }, ItemBody::Approval { .. }, ItemBody::AssistantMessage { .. }]), "{under:#?}");
    assert!(items.iter().any(|item| item.parent.is_none() && item.body == ItemBody::AssistantMessage { text: "The subagent read it.".into(), streaming: false }));
    let answer = codex_lines(&h.codex_log()).into_iter().find(|line| line["id"] == 1001 && line.get("method").is_none()).expect("answered");
    assert_eq!(answer["result"], json!({ "decision": "accept" }));
}

#[test]
fn a_codex_subagent_working_on_after_its_parents_turn_is_heard_to_the_end() {
    let h = Harness::with_codex("turn", "subagent_late");
    let t = Id::new();
    h.send(send_codex(t, h.project(), "have a subagent count the files"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // The parent's turn ends first; its subagent keeps it at work until its own ends.
    let ended = h.wait_thread(t, |v| !v.turn_running);
    assert_eq!(ended.state, ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let items = items(&h, t);
    let call = items.iter().find(|item| matches!(&item.body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::Subagent, .. })).expect("the call");
    let command = items.iter().find(|item| item.parent == Some(call.id)).expect("the subagent's command");
    assert!(matches!(&command.body, ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Done, output, .. } if output == "3"), "{:?}", command.body);
}

#[test]
fn a_codex_0_173_subagent_is_a_row_with_its_work_under_it() {
    // A live run's subagent (Codex 0.173.0): started by a `subAgentActivity`, not a `spawnAgent` call.
    let h = Harness::with_codex("turn", "subagent_0173");
    let t = Id::new();
    turn(&h, t, "have a subagent read the notes");
    let items = items(&h, t);
    let rows: Vec<&Item> = items.iter().filter(|item| matches!(&item.body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::Subagent, .. })).collect();
    let [row] = rows[..] else { panic!("{items:#?}") };
    assert!(matches!(&row.body, ItemBody::ToolCall { status: kapelle_core::model::ToolStatus::Done, output, .. } if output == "the owl flies at noon"), "{:?}", row.body);
    let under: Vec<&ItemBody> = items.iter().filter(|item| item.parent == Some(row.id)).map(|item| &item.body).collect();
    assert!(matches!(under[..], [ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::FileRead, .. }, ItemBody::AssistantMessage { .. }]), "{under:#?}");
}
