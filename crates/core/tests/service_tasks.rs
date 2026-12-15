//! Tasks: one thread's agent hands work to another through the `kapelle` MCP server's task tools.

use crate::common;
use crate::machine_common;

use std::time::Duration;

use common::mcp::{Client, connect, idle_thread_in, thread_in};
use common::{Harness, argvs, closed_sessions, codex_requests, eventually, has_pair, send, session_argvs, stdin_lines, user_texts};
use kapelle_core::agent::prompt::TASKS_PROMPT;
use kapelle_core::model::{Id, Item, ItemBody, ModelChoice, PermissionMode, QueuedMessage, TaskEnd, Thread, ThreadState, TitleSource, ToolKind};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::store::Store;
use machine_common::{MACHINE, Pc};
use serde_json::{Value, json};

#[test]
fn a_local_thread_is_offered_the_task_tools_and_request_secret() {
    let h = Harness::new("turn");
    let thread = idle_thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["agents", "delegate_task", "task_status", "task_wait", "task_cancel", "request_secret"]);
    // A tool it isn't offered is unknown to it.
    assert_eq!(client.request(3, "tools/call", json!({ "name": "Read", "arguments": { "file_path": "a" } }))["error"]["code"], -32602);
}

/// What follows `flag` in `argv`.
fn value_after(argv: &[String], flag: &str) -> String {
    let at = argv.iter().position(|arg| arg == flag).unwrap_or_else(|| panic!("no {flag} in {argv:?}"));
    argv[at + 1].clone()
}

#[test]
fn a_local_session_is_started_with_the_bridge() {
    // Its session lives on: the token it was started with is still the thread's.
    let h = Harness::new("hang");
    let thread = thread_in(&h, h.project());
    eventually("the session is started", || !session_argvs(&h.log()).is_empty());
    let argv = session_argvs(&h.log()).pop().unwrap();
    let config: Value = serde_json::from_str(&value_after(&argv, "--mcp-config")).unwrap();
    let server = &config["mcpServers"]["kapelle"];
    assert_eq!(server["args"][0], "--mcp-bridge");
    assert_eq!(server["args"][2], h.mcp_token(thread).as_str());
    assert!(value_after(&argv, "--append-system-prompt").ends_with(&format!("\n\n{TASKS_PROMPT}")));
}

#[test]
fn a_codex_thread_is_started_with_the_bridge() {
    // Its turn hangs, so its session lives on with the token it was started with.
    let h = Harness::with_codex("turn", "service_hang");
    let thread = Id::new();
    let model = ModelChoice { provider: "codex".into(), model: "gpt-6.2-sol".into(), options: Default::default() };
    h.send(Command::Send { thread, project: h.project(), text: "count the files".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::FullAccess, profile: None });
    let start = || codex_requests(&h.codex_log()).into_iter().find(|request| request["method"] == "thread/start");
    eventually("the thread is started", || start().is_some());
    let params = start().unwrap()["params"].clone();
    let server = &params["config"]["mcp_servers"]["kapelle"];
    assert_eq!(server["args"][0], "--mcp-bridge");
    assert_eq!(server["args"][2], h.mcp_token(thread).as_str());
    assert!(params["developerInstructions"].as_str().unwrap().ends_with(&format!("\n\n{TASKS_PROMPT}")));
}

#[test]
fn a_task_in_a_local_project_is_given_the_server_without_the_task_tools() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let before = session_argvs(&h.log()).len();
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    eventually("the task's session is started", || session_argvs(&h.log()).len() > before);
    let argv = &session_argvs(&h.log())[before];
    let config: Value = serde_json::from_str(&value_after(argv, "--mcp-config")).unwrap();
    assert_eq!(config["mcpServers"]["kapelle"]["args"][0], "--mcp-bridge");
    assert!(!value_after(argv, "--append-system-prompt").contains(TASKS_PROMPT));
    ended(&h, task);
}

#[test]
fn without_the_socket_no_session_is_given_the_server() {
    let mut h = Harness::new("hang");
    // Something in the socket's place that can't be removed: the service can't listen there.
    h.stop();
    std::fs::create_dir_all(h.mcp_socket().join("in-the-way")).unwrap();
    h.restart();
    h.seen_or_wait(|e| matches!(e, Event::Problem { message } if message.contains("couldn't listen")));
    thread_in(&h, h.project());
    eventually("the session is started", || !session_argvs(&h.log()).is_empty());
    let argv = session_argvs(&h.log()).pop().unwrap();
    assert!(!argv.iter().any(|arg| arg == "--mcp-config"), "{argv:?}");
    assert!(!value_after(&argv, "--append-system-prompt").contains(TASKS_PROMPT));
}

/// Sends `text` to a new thread in `project` in Ask mode.
fn send_asking(h: &Harness, project: Id, text: &str) -> Id {
    let thread = Id::new();
    let model = common::default_model();
    h.send(Command::Send { thread, project, text: text.into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::Ask, profile: None });
    thread
}

/// The answers written to the fake's stdin, as request id and answer.
fn answers(h: &Harness) -> Vec<(String, Value)> {
    let responses = stdin_lines(&h.log()).into_iter().filter(|line| line["type"] == "control_response");
    responses.map(|line| (line["response"]["request_id"].as_str().unwrap_or_default().to_string(), line["response"]["response"].clone())).collect()
}

fn approvals_shown(h: &Harness) -> usize {
    h.history().iter().filter(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Approval { .. }))).count()
}

#[test]
fn a_task_tool_is_never_asked_about() {
    let h = Harness::new("task_approval");
    let thread = send_asking(&h, h.project(), "Who is there?");
    h.wait_thread(thread, |view| view.thread.session.is_some() && !view.turn_running);
    assert_eq!(answers(&h), [("r-agents".to_string(), json!({ "behavior": "allow", "updatedInput": {} }))]);
    assert_eq!(approvals_shown(&h), 0);
}

#[test]
fn a_task_tool_is_never_asked_about_on_another_machine() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("task_approval", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer());
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    let thread = send_asking(&h, project, "Who is there?");
    h.wait_thread(thread, |view| view.thread.session.is_some() && !view.turn_running);
    assert_eq!(answers(&h), [("r-agents".to_string(), json!({ "behavior": "allow", "updatedInput": {} }))]);
    assert_eq!(approvals_shown(&h), 0);
}

#[test]
fn a_bare_named_tool_is_asked_about() {
    // Another server's tool called `agents` isn't Kapelle's.
    let h = Harness::new("bare_approval");
    let thread = send_asking(&h, h.project(), "Who is there?");
    h.wait_thread(thread, |view| view.needs_user);
    assert_eq!(answers(&h), []);
    let asked = items_of(&h, thread).into_iter().filter(|item| matches!(&item.body, ItemBody::Approval { tool, .. } if tool == "agents")).count();
    assert_eq!(asked, 1);
}

#[test]
fn a_session_that_fails_to_start_takes_its_token_with_it() {
    let h = Harness::with_program("turn", "/nonexistent/claude".into());
    let thread = Id::new();
    let token = h.mcp_token(thread);
    assert!(Client::connect(&h, &token).try_initialize().is_some());
    h.send(send(thread, h.project(), "Work."));
    h.wait(|e| matches!(e, Event::SendFailed { .. }));
    assert!(Client::connect(&h, &token).try_initialize().is_none(), "the token outlived the session that never started");
}

/// The text of a tool call's answer that isn't an error.
fn text_of(result: &Value) -> String {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// The text of a tool call's answer that is an error.
fn error_of(result: &Value) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// Waits for `count` agents' models, as they describe them.
fn models_known(h: &Harness, count: usize) {
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().filter(|p| !p.models.is_empty()).count() == count));
}

/// The id a `delegate_task` answer gives.
fn task_id(text: &str) -> Id {
    text.split(' ').nth(1).unwrap().parse().unwrap()
}

/// The runs of the fake `claude` that wrote a title.
fn title_runs(h: &Harness) -> usize {
    argvs(&h.log()).iter().filter(|argv| has_pair(argv, "--output-format", "json")).count()
}

#[test]
fn agents_lists_who_can_be_given_a_task() {
    let h = Harness::with_codex("turn", "service");
    models_known(&h, 2);
    let thread = idle_thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    let text = text_of(&client.call(2, "agents", json!({})));
    // The caller's own agent, model and effort first; then each agent's id, name, models and efforts.
    assert!(text.starts_with("You are claude (Claude), model default, effort high."), "{text}");
    assert!(text.contains("- claude (Claude):") && text.contains("- codex (Codex):"), "{text}");
}

#[test]
fn delegate_task_starts_a_thread_of_another_agent() {
    let h = Harness::with_codex("turn", "service");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let text = text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files", "agent": "codex" })));
    let id = task_id(&text);
    assert_eq!(
        text,
        format!("Task {id} started: \"Count files\" (Codex · gpt-6.2-sol). It runs on its own. Call task_wait when you need its result; otherwise carry on, and you will be told when it ends.")
    );
    let task = h.wait_thread(id, |view| view.thread.task.is_some()).thread;
    assert_eq!((task.provider.as_str(), task.project, task.title.as_str()), ("codex", h.project(), "Count files"));
    // Codex's first model, at the parent's effort, which it offers.
    assert_eq!((task.model.model.as_str(), task.model.options.get("effort").map(String::as_str)), ("gpt-6.2-sol", Some("high")));
    let link = task.task.as_ref().unwrap();
    assert_eq!((link.parent, link.title.as_str(), link.item, &link.ended, link.told), (parent, "Count files", None, &None, false));
    assert_eq!(task.permission_mode, h.thread(parent).permission_mode);
    // Codex was sent the task's text as its first message.
    eventually("codex is given the task", || codex_requests(&h.codex_log()).iter().any(|request| request["method"] == "turn/start" && request.to_string().contains("count the files")));
    // A task gets no task tools: its thread has the server for `request_secret` alone, and isn't
    // told of the task tools.
    let start = codex_requests(&h.codex_log()).into_iter().find(|request| request["method"] == "thread/start").unwrap();
    assert_eq!(start["params"]["config"]["mcp_servers"]["kapelle"]["args"][0], "--mcp-bridge", "{start}");
    assert!(!start["params"]["developerInstructions"].as_str().unwrap().contains(TASKS_PROMPT));
}

#[test]
fn delegate_task_defaults_to_the_parents_agent_and_model() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    // The parent's title is written; the task keeps the one it was given.
    eventually("the parent's title is asked for", || title_runs(&h) == 1);
    let mut client = connect(&h, parent);
    let text = text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files", "effort": "low" })));
    assert!(text.contains("started: \"Count files\" (Claude · default)."), "{text}");
    let task = h.wait_thread(task_id(&text), |view| view.thread.task.is_some()).thread;
    let parent = h.thread(parent);
    assert_eq!((&task.provider, &task.model.model, task.permission_mode), (&parent.provider, &parent.model.model, parent.permission_mode));
    assert_eq!(task.model.options.get("effort").map(String::as_str), Some("low"));
    assert_eq!((task.title.as_str(), task.title_source), ("Count files", TitleSource::Manual));
    // With nothing named, the parent's model and effort as they are.
    let text = text_of(&client.call(3, "delegate_task", json!({ "title": "Again", "task": "count them again" })));
    let again = h.wait_thread(task_id(&text), |view| view.thread.task.is_some()).thread;
    assert_eq!(again.model, parent.model);
    eventually("the tasks are given their text", || common::user_texts(&h.log()).iter().filter(|text| text.starts_with("count")).count() == 2);
    h.settle(Duration::from_millis(500));
    assert_eq!(title_runs(&h), 1);
}

#[test]
fn delegate_task_refuses_what_cant_run() {
    let mut h = Harness::with_codex("turn", "service");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let refusals = [
        (json!({ "title": "t", "task": "x", "agent": "gemini" }), "no agent called `gemini`"),
        (json!({ "title": "t", "task": "x", "agent": "codex", "model": "nope" }), "Codex has no model `nope`"),
        (json!({ "title": "t", "task": "x", "effort": "ultra" }), "no effort `ultra`"),
        (json!({ "title": "", "task": "x" }), "title"),
        (json!({ "title": "t" }), "task"),
    ];
    for (at, (input, said)) in refusals.into_iter().enumerate() {
        let error = error_of(&client.call(2 + at as u64, "delegate_task", input));
        assert!(error.contains(said), "{error}");
    }
    // Codex's model has an effort Claude's hasn't.
    text_of(&client.call(9, "delegate_task", json!({ "title": "t", "task": "x", "agent": "codex", "effort": "ultra" })));
    // No thread is left of the refused ones.
    h.settle(Duration::from_millis(200));
    assert_eq!(h.sidebar().1.len(), 2);
    h.stop();
    assert_eq!(Store::open(&h.database()).unwrap().threads().unwrap().len(), 2);
}

#[test]
fn a_task_is_offered_request_secret_and_no_task_tools() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = task_id(&text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files" }))));
    let mut client = connect(&h, task);
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["request_secret"]);
    assert_eq!(client.request(3, "tools/call", json!({ "name": "delegate_task", "arguments": { "title": "t", "task": "x" } }))["error"]["code"], -32602);
}

#[test]
fn the_parents_row_of_delegate_task_is_its_tasks() {
    let h = Harness::new("delegates");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let answer = text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files" })));
    let task = task_id(&answer);
    // The parent is told of the task's end first; the fake answers that note with the rows below
    // too, whose output is the note, which names no task started.
    told_by_notes(&h, parent, &[task]);
    h.send(Command::OpenThread { thread: parent });
    h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == parent));
    // Then it is sent the answer: the fake's parent reports the call with it for its output, and
    // then a subagent of its own whose output says the same, which is no row of the task's.
    h.send(send(parent, h.project(), &answer));
    let row = |title: &'static str| {
        move |e: &Event| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::ToolCall { tool: ToolKind::Subagent, title: shown, output, .. } if shown == title && !output.is_empty()))
    };
    let Event::ItemChanged { item: delegated } = h.wait(row("Count files")) else { unreachable!() };
    h.wait(row("Look around"));
    h.settle(Duration::from_millis(500));
    assert_eq!(h.thread(task).task.unwrap().item, Some(delegated.id));
}

#[test]
fn delegate_task_in_a_project_on_another_machine_hands_codex_the_task() {
    let pc = Pc::start(MACHINE);
    // The task's turn hangs, so its session lives on with the token it was started with.
    let h = Harness::with_config_and_codex("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), "service_hang");
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    models_known(&h, 2);
    // A parent in Ask mode, whose mode the task takes.
    let parent = send_asking(&h, project, "Work.");
    h.wait_thread(parent, |view| view.turn_running);
    let mut client = connect(&h, parent);
    // Codex is offered there, as it works there now.
    let text = text_of(&client.call(2, "agents", json!({})));
    assert!(text.contains("- codex (Codex):"), "{text}");
    let task = delegate(&mut client, 3, json!({ "title": "t", "task": "x", "agent": "codex" }));
    let started = h.thread(task);
    assert_eq!((started.provider.as_str(), started.project, started.permission_mode), ("codex", project, PermissionMode::Ask));

    // Its thread is started in the stand-in, its own shell left out, the `kapelle` server in its
    // place with the task's token, and Codex asking as Ask does.
    let start = || codex_requests(&h.codex_log()).into_iter().find(|request| request["method"] == "thread/start");
    eventually("the task's thread is started", || start().is_some());
    let params = start().unwrap()["params"].clone();
    assert_eq!(params["cwd"].as_str(), h.stand_in(project).to_str());
    assert_eq!(params["config"]["features"]["shell_tool"], false, "{params}");
    assert_eq!(params["config"]["mcp_servers"]["kapelle"]["args"][2], h.mcp_token(task).as_str());
    assert_eq!(params["approvalPolicy"], "untrusted");
    // It is told where it works, and not of the task tools.
    let said = params["developerInstructions"].as_str().unwrap();
    assert!(said.contains("You are working on the machine `PC`") && !said.contains(TASKS_PROMPT), "{said}");

    // Its session is offered the PC tools and `request_secret`, and no task tools.
    let mut client = connect(&h, task);
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Glob", "Grep", "Bash", "JobOutput", "JobStop", "Jobs", "Screenshot", "request_secret"]);
    assert_eq!(client.request(3, "tools/call", json!({ "name": "delegate_task", "arguments": { "title": "t", "task": "x" } }))["error"]["code"], -32602);
}

/// A stand-in for `agy acp` that knows one model, logs what it is asked to `log` as one JSON line
/// each, and never ends a prompt's turn.
const FAKE_AGY: &str = r#"import json, sys
log = open(sys.argv[1], "a")
sessions = 0
for line in sys.stdin:
    message = json.loads(line)
    log.write(json.dumps(message) + "\n")
    log.flush()
    if "id" not in message or "method" not in message or message["method"] == "session/prompt":
        continue
    result = {}
    if message["method"] == "session/new":
        sessions += 1
        result = { "sessionId": "s-%d" % sessions, "models": { "availableModels": [{ "modelId": "gemini-4-neon", "name": "Gemini 4 Neon" }] } }
    print(json.dumps({ "jsonrpc": "2.0", "id": message["id"], "result": result }), flush=True)
"#;

#[test]
fn delegate_task_in_a_project_on_another_machine_hands_antigravity_the_task() {
    let fake = tempfile::tempdir().unwrap();
    let (program, log) = (fake.path().join("agy"), fake.path().join("log"));
    std::fs::write(fake.path().join("agy.py"), FAKE_AGY).unwrap();
    // Started as `agy acp`, it runs the fake with its log.
    std::fs::write(&program, format!("#!/bin/sh\nexec python3 '{}' '{}'\n", fake.path().join("agy.py").display(), log.display())).unwrap();
    std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config_and_antigravity("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), program);
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.iter().find(|p| p.id != h.project()).unwrap().id;
    models_known(&h, 2);
    let parent = send_asking(&h, project, "Work.");
    h.wait_thread(parent, |view| view.turn_running);
    let mut client = connect(&h, parent);
    let text = text_of(&client.call(2, "agents", json!({})));
    assert!(text.contains("- antigravity (Antigravity):"), "{text}");
    let task = delegate(&mut client, 3, json!({ "title": "t", "task": "x", "agent": "antigravity" }));
    let started = h.thread(task);
    assert_eq!((started.provider.as_str(), started.project, started.permission_mode), ("antigravity", project, PermissionMode::Ask));

    // Its session is opened in the stand-in, with the `kapelle` server and the task's token, its
    // own tools kept off by the stand-in's hook.
    let opened = || {
        let lines = std::fs::read_to_string(&log).unwrap_or_default();
        // A line read while it is written is left for the next look.
        lines.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find(|line| line["method"] == "session/new" && line["params"]["mcpServers"] != json!([]))
    };
    eventually("the task's session is opened", || opened().is_some());
    let params = opened().unwrap()["params"].clone();
    assert_eq!(params["cwd"].as_str(), h.stand_in(project).to_str());
    assert_eq!(params["mcpServers"][0]["args"][2], h.mcp_token(task).as_str());
    assert!(h.stand_in(project).join(".agents/hooks.json").is_file());
    let said = params["_meta"]["antigravity"]["systemPrompt"]["append"].as_str().unwrap();
    assert!(said.contains("You are working on the machine `PC`") && !said.contains(TASKS_PROMPT), "{said}");

    // Its session is offered the PC tools and `request_secret`, and no task tools.
    let mut client = connect(&h, task);
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Glob", "Grep", "Bash", "JobOutput", "JobStop", "Jobs", "Screenshot", "request_secret"]);
}

/// Delegates a task for the client's thread and returns its id.
fn delegate(client: &mut Client, id: u64, input: Value) -> Id {
    task_id(&text_of(&client.call(id, "delegate_task", input)))
}

/// `task` once its turn has ended, as the sidebar shows it.
fn ended(h: &Harness, task: Id) -> Thread {
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.ended.is_some())).thread
}

/// A connection for `parent` once it has been told of each of `tasks` in a note and the session
/// the notes started has closed since: the token it is given then stays good.
fn told_by_notes(h: &Harness, parent: Id, tasks: &[Id]) -> Client {
    for task in tasks {
        h.wait_thread(*task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    }
    h.wait_thread(parent, |view| !view.turn_running);
    // Its session's end is told as its background work, after its token is dropped.
    h.wait(|e| matches!(e, Event::Background { thread, .. } if *thread == parent));
    connect(h, parent)
}

/// The items of `thread`, as opening it shows them.
fn items_of(h: &Harness, thread: Id) -> Vec<Item> {
    h.send(Command::OpenThread { thread });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)) else { unreachable!() };
    items
}

#[test]
fn task_status_reports_the_result() {
    let h = Harness::with_codex("turn", "service");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let claude = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    let codex = delegate(&mut client, 3, json!({ "title": "Read files", "task": "read the files", "agent": "codex" }));
    assert_eq!(ended(&h, claude).task.unwrap().ended, Some(TaskEnd::Done));
    assert_eq!(ended(&h, codex).task.unwrap().ended, Some(TaskEnd::Done));
    // The parent is told of both in notes (task_status_tells_the_parent: when it isn't); it can still ask.
    let mut client = told_by_notes(&h, parent, &[claude, codex]);
    // Claude's said what turn.json has it say, and used no tool.
    let text = text_of(&client.call(4, "task_status", json!({ "tasks": [claude.to_string()] })));
    let said = format!("Task {claude} \"Count files\" (Claude · default): done\nResult:\none");
    assert_eq!(text, said);
    // Codex's used tools: the line names the last; its result is its last message.
    let items = items_of(&h, codex);
    let tool = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::ToolCall { title, .. } => Some(title.clone()),
        _ => None,
    });
    let result = items.iter().rev().find_map(|item| match &item.body {
        ItemBody::AssistantMessage { text, .. } if item.parent.is_none() => Some(text.clone()),
        _ => None,
    });
    let (tool, result) = (tool.expect("codex used a tool"), result.expect("codex said something"));
    let codex_said = format!("Task {codex} \"Read files\" (Codex · gpt-6.2-sol): done; last tool: {tool}\nResult:\n{result}");
    // Every task of the thread's when none is named, in the order they were given.
    let text = text_of(&client.call(5, "task_status", json!({})));
    assert_eq!(text, format!("{said}\n\n{codex_said}"));
}

#[test]
fn task_status_of_a_running_task() {
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    let text = text_of(&client.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): running"));
}

#[test]
fn a_failed_task_is_failed() {
    // Codex, whose models are known, dies mid-turn.
    let h = Harness::with_codex("turn", "service_fails_mid_turn");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Failed));
    let mut client = told_by_notes(&h, parent, &[task]);
    let text = text_of(&client.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    // Why it failed, as its thread says, and the start of a message it was cut off in.
    assert_eq!(text, format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): failed\nError: Codex stopped unexpectedly: boom\nResult:\nStarti"));
}

#[test]
fn task_cancel_stops_a_running_task() {
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    let text = text_of(&client.call(3, "task_cancel", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Count files\": stopped."));
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Stopped));
    let mut client = told_by_notes(&h, parent, &[task]);
    let text = text_of(&client.call(4, "task_status", json!({ "tasks": [task.to_string()] })));
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): stopped\n")), "{text}");
    assert_eq!(items_of(&h, task).last().map(|item| &item.body), Some(&ItemBody::notice("Stopped.")));
    // Once more: it has ended already, and stays as it is.
    let text = text_of(&client.call(5, "task_cancel", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Count files\": had already ended (stopped)."));
}

#[test]
fn a_task_that_isnt_the_callers_is_refused() {
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let (one, other) = (idle_thread_in(&h, h.project()), idle_thread_in(&h, h.project()));
    let mut theirs = connect(&h, other);
    let task = delegate(&mut theirs, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    let mut client = connect(&h, one);
    let mut id = 2;
    for named in [task.to_string(), "nope".to_string(), Id::new().to_string()] {
        for tool in ["task_status", "task_wait", "task_cancel"] {
            let error = error_of(&client.call(id, tool, json!({ "tasks": [named] })));
            assert_eq!(error, format!("No task `{named}` of this thread."), "{tool}");
            id += 1;
        }
    }
    assert_eq!(text_of(&client.call(id, "task_status", json!({}))), "This thread has no tasks.");
    // The other's task runs on, untold.
    let text = text_of(&theirs.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): running"));
    let link = h.thread(task).task.unwrap();
    assert_eq!((link.ended, link.told), (None, false));
}

#[test]
fn a_task_messaged_after_it_ended_runs_again() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    ended(&h, task);
    h.send(common::send(task, h.project(), "count them again"));
    h.wait_thread(task, |view| view.turn_running && view.thread.task.as_ref().is_some_and(|link| link.ended.is_none()));
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Done));
}

#[test]
fn task_wait_returns_when_the_task_ends() {
    let h = Harness::new("slow_turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    // Called while its turn runs, it is answered once the turn has ended.
    assert!(h.thread(task).task.unwrap().ended.is_none());
    let text = text_of(&client.call(3, "task_wait", json!({ "tasks": [task.to_string()] })));
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Claude · default): done\nResult:\n")), "{text}");
    assert_eq!(h.thread(task).task.unwrap().ended, Some(TaskEnd::Done));
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
}

#[test]
fn task_wait_returns_at_its_timeout() {
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    for (id, seconds) in [(3, json!(0)), (4, json!(1801)), (5, json!(60.5)), (6, json!("60")), (7, json!(-1.0))] {
        let error = error_of(&client.call(id, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": seconds })));
        assert_eq!(error, "timeout_seconds is from 1 to 1800.", "{seconds}");
    }
    // A whole number of seconds, however it is written.
    let started = std::time::Instant::now();
    let text = text_of(&client.call(8, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 1.0 })));
    assert!(started.elapsed() >= Duration::from_secs(1), "{:?}", started.elapsed());
    assert_eq!(text, format!("Waited 1 s; still running: 1.\nTask {task} \"Count files\" (Codex · gpt-6.2-sol): running"));
    let link = h.thread(task).task.unwrap();
    assert_eq!((link.ended, link.told), (None, false));
}

#[test]
fn task_wait_returns_when_a_task_needs_the_user() {
    // The parent and its task both ask for an approval, and wait.
    let h = Harness::new("approval");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Probe", "task": "write the probe" }));
    let text = text_of(&client.call(3, "task_wait", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Probe\" (Claude · default): needs the user. The user has been asked in its thread; wait again, or carry on."));
    assert!(h.wait_thread(task, |view| view.needs_user).needs_user);
    let link = h.thread(task).task.unwrap();
    assert_eq!((link.ended, link.told), (None, false));
}

#[test]
fn task_wait_tells_once_that_a_task_needs_the_user() {
    let h = Harness::new("approval");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Probe", "task": "write the probe" }));
    let needs = format!("Task {task} \"Probe\" (Claude · default): needs the user. The user has been asked in its thread; wait again, or carry on.");
    assert_eq!(text_of(&client.call(3, "task_wait", json!({ "tasks": [task.to_string()] }))), needs);
    // Told once: the next wait waits for an end, or its timeout.
    let started = std::time::Instant::now();
    let text = text_of(&client.call(4, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 1 })));
    assert!(started.elapsed() >= Duration::from_secs(1), "{:?}", started.elapsed());
    assert_eq!(text, format!("Waited 1 s; still running: 1.\n{needs}"));
    // The user answers; the task ends, and a wait gives its result.
    let item = items_of(&h, task).into_iter().find(|item| matches!(item.body, ItemBody::Approval { .. })).expect("the task's approval");
    h.send(Command::AnswerApproval { thread: task, item: item.id, allow: true });
    let text = text_of(&client.call(5, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 60 })));
    assert!(text.starts_with(&format!("Task {task} \"Probe\" (Claude · default): done")), "{text}");
}

#[test]
fn task_wait_on_an_ended_task_returns_at_once() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    ended(&h, task);
    let mut client = told_by_notes(&h, parent, &[task]);
    let started = std::time::Instant::now();
    let text = text_of(&client.call(3, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 60 })));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert_eq!(text, format!("Task {task} \"Count files\" (Claude · default): done\nResult:\none"));
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
}

/// A thread whose own work is over and whose session has closed since, for a scenario with
/// background work, whose end `idle_thread_in` can't tell from the work's.
fn quiet_thread_in(h: &Harness) -> Id {
    let thread = thread_in(h, h.project());
    h.wait_thread(thread, |view| view.state == ThreadState::Active);
    // Its session closes 300 ms later; its end is told as its background work, after its token is
    // dropped.
    h.wait(|e| matches!(e, Event::Background { thread: ended, .. } if *ended == thread));
    thread
}

#[test]
fn a_task_with_background_work_left_hasnt_ended() {
    // Its turn ends 600 ms before its subagent does, which it then reports on in a turn of its own.
    let h = Harness::new("background");
    models_known(&h, 1);
    let parent = quiet_thread_in(&h);
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "use a subagent" }));
    // How its turn ended is recorded, but it still works: it is running.
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Done));
    let text = text_of(&client.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Claude · default): running")), "{text}");
    // A wait is answered when the work is over, not at its timeout.
    let started = std::time::Instant::now();
    let text = text_of(&client.call(4, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 60 })));
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Claude · default): done")) && text.contains("from-subagent"), "{text}");
}

#[test]
fn a_task_has_ended_when_its_process_dies_after_its_turn() {
    // Its turn completes with a subagent still running; 800 ms later the process dies. Nothing
    // records an end then: the turn's stays, and the task has ended because it no longer works.
    let h = Harness::new("background_dies");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    h.wait_thread(parent, |view| view.failed);
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    // Its turn's end is recorded; it still works.
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Done));
    let text = text_of(&client.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    assert_eq!(text, format!("Task {task} \"Count files\" (Claude · default): running"));
    // A wait is answered when the process dies, not at its timeout.
    let started = std::time::Instant::now();
    let text = text_of(&client.call(4, "task_wait", json!({ "tasks": [task.to_string()], "timeout_seconds": 60 })));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert_eq!(text, format!("Task {task} \"Count files\" (Claude · default): done\nResult:\none"));
    // The thread says its process died; the task's end stays as its turn ended.
    let view = h.wait_thread(task, |view| view.failed);
    assert_eq!(view.thread.task.unwrap().ended, Some(TaskEnd::Done));
}

#[test]
fn task_status_tells_the_parent() {
    // A wait on both tasks keeps the one that ends from being told of in a note.
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let claude = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    let codex = delegate(&mut client, 3, json!({ "title": "Read files", "task": "read the files", "agent": "codex" }));
    client.write(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "task_wait", "arguments": { "tasks": [claude.to_string(), codex.to_string()] } } }));
    assert_eq!(ended(&h, claude).task.unwrap().ended, Some(TaskEnd::Done));
    h.settle(Duration::from_millis(300));
    assert!(!h.thread(claude).task.unwrap().told);
    let mut asking = connect(&h, parent);
    let text = text_of(&asking.call(2, "task_status", json!({ "tasks": [claude.to_string()] })));
    assert_eq!(text, format!("Task {claude} \"Count files\" (Claude · default): done\nResult:\none"));
    h.wait_thread(claude, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    // The other is cancelled: the wait is answered, and no note was sent.
    text_of(&asking.call(3, "task_cancel", json!({ "tasks": [codex.to_string()] })));
    let answer = client.read();
    assert!(text_of(&answer["result"]).contains(&format!("Task {codex} \"Read files\" (Codex · gpt-6.2-sol): stopped")), "{answer}");
    h.wait_thread(codex, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    let (items, queue) = opened(&h, parent);
    assert_eq!((notes(&items), queue), (Vec::new(), Vec::new()));
}

/// The items and the queue of `thread`, as opening it shows them.
fn opened(h: &Harness, thread: Id) -> (Vec<Item>, Vec<QueuedMessage>) {
    h.send(Command::OpenThread { thread });
    let Event::ThreadOpened { items, queue, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)) else { unreachable!() };
    (items, queue)
}

/// The notes in `items`: their titles and texts.
fn notes(items: &[Item]) -> Vec<(String, String)> {
    items
        .iter()
        .filter_map(|item| match &item.body {
            ItemBody::JobNote { title, text, .. } => Some((title.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

/// Waits for the open `thread` to be given a note, and returns its title and text.
fn note_added(h: &Harness, thread: Id) -> (String, String) {
    let Event::ItemAdded { item } = h.wait(|e| matches!(e, Event::ItemAdded { item } if item.thread == thread && matches!(item.body, ItemBody::JobNote { .. }))) else { unreachable!() };
    notes(&[item]).remove(0)
}

#[test]
fn a_parent_not_waiting_is_told_when_its_task_ends() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    opened(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    let report = format!("Task {task} \"Count files\" (Claude · default): done\nResult:\none");
    assert_eq!(note_added(&h, parent), ("task `Count files` ended: done".to_string(), report.clone()));
    // Its agent is given the note as Kapelle's.
    eventually("the parent's agent is given the note", || user_texts(&h.log()).iter().any(|text| text.contains(&report) && text.contains("<kapelle-job-notification>")));
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
}

#[test]
fn a_parent_that_waited_isnt_told_again() {
    let h = Harness::new("slow_turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    let text = text_of(&client.call(3, "task_wait", json!({ "tasks": [task.to_string()] })));
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Claude · default): done\n")), "{text}");
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    h.settle(Duration::from_millis(500));
    let (items, queue) = opened(&h, parent);
    assert_eq!((notes(&items), queue), (Vec::new(), Vec::new()));
}

#[test]
fn a_busy_parent_is_told_after_its_turn() {
    // The parent's turn takes two seconds; Codex's task ends well before.
    let h = Harness::with_codex("long_turn", "service");
    models_known(&h, 2);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    opened(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    let Event::QueueChanged { queue, .. } = h.wait(|e| matches!(e, Event::QueueChanged { thread, queue } if *thread == parent && !queue.is_empty())) else { unreachable!() };
    assert_eq!((queue.len(), queue[0].note.as_deref(), queue[0].held), (1, Some("task `Count files` ended: done"), false));
    assert!(h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told)).thread.task.unwrap().told);
    assert!(h.sidebar().1.iter().any(|view| view.thread.id == parent && view.turn_running));
    // Delivered once the parent's turn has ended.
    let (title, text) = note_added(&h, parent);
    assert_eq!(title, "task `Count files` ended: done");
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): done")), "{text}");
    h.wait(|e| matches!(e, Event::QueueChanged { thread, queue } if *thread == parent && queue.is_empty()));
}

#[test]
fn a_busy_parent_that_asks_for_its_tasks_status_isnt_told_after_its_turn() {
    let h = Harness::with_codex("long_turn", "service");
    models_known(&h, 2);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    opened(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    h.wait(|e| matches!(e, Event::QueueChanged { thread, queue } if *thread == parent && queue.len() == 1));
    // It learns of the end by itself: the note waiting for it has nothing more to say.
    let text = text_of(&client.call(3, "task_status", json!({ "tasks": [task.to_string()] })));
    assert!(text.starts_with(&format!("Task {task} \"Count files\" (Codex · gpt-6.2-sol): done")), "{text}");
    h.wait(|e| matches!(e, Event::QueueChanged { thread, queue } if *thread == parent && queue.is_empty()));
    h.wait_thread(parent, |view| !view.turn_running);
    h.settle(Duration::from_millis(500));
    let (items, queue) = opened(&h, parent);
    assert_eq!((notes(&items), queue), (Vec::new(), Vec::new()));
}

#[test]
fn a_parent_whose_session_ended_is_still_told() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let session = h.thread(parent).session.expect("the parent's session");
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.told));
    // The note starts the parent's agent again, on its conversation.
    eventually("the parent's agent is started again", || session_argvs(&h.log()).iter().filter(|argv| has_pair(argv, "--resume", &session)).count() == 1);
    eventually("the parent's agent is given the note", || user_texts(&h.log()).iter().any(|text| text.contains("<kapelle-job-notification>")));
}

#[test]
fn a_task_messaged_again_tells_its_parent_again() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    opened(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    note_added(&h, parent);
    h.send(common::send(task, h.project(), "count them again"));
    h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.ended.is_none() && !link.told));
    assert_eq!(note_added(&h, parent).0, "task `Count files` ended: done");
}

#[test]
fn deleting_a_parent_deletes_its_tasks() {
    let h = Harness::new("hang");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    h.wait_thread(task, |view| view.turn_running);
    h.send(Command::DeleteThread { thread: parent });
    h.wait(|e| matches!(e, Event::Sidebar { threads, .. } if threads.is_empty()));
    eventually("both agents' stdin is closed", || closed_sessions(&h.log()) == 2);
}

#[test]
fn deleting_a_task_answers_what_waits_on_it() {
    let h = Harness::new("hang");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    client.write(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "task_wait", "arguments": { "tasks": [task.to_string()] } } }));
    h.settle(Duration::from_millis(300));
    h.send(Command::DeleteThread { thread: task });
    let answer = client.read();
    assert_eq!(error_of(&answer["result"]), format!("No task `{task}` of this thread."));
    // The parent isn't told of it afterwards.
    h.settle(Duration::from_millis(300));
    let (items, queue) = opened(&h, parent);
    assert_eq!((notes(&items), queue), (Vec::new(), Vec::new()));
    assert_eq!(h.sidebar().1.len(), 1);
}

#[test]
fn after_a_restart_a_running_task_is_stopped_and_its_parent_told() {
    let mut h = Harness::new("hang");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files" }));
    h.wait_thread(task, |view| view.turn_running);
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let link = h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.ended.is_some())).thread.task.unwrap();
    assert_eq!((link.ended, link.told), (Some(TaskEnd::Stopped), true));
    // The parent was stopped by the quit too: the note waits for the user.
    let (_, queue) = opened(&h, parent);
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!((queue[0].note.as_deref(), queue[0].held), (Some("task `Count files` ended: stopped"), true));
    assert!(queue[0].text.starts_with(&format!("Task {task} \"Count files\" (Claude · default): stopped\n")), "{}", queue[0].text);
}

#[test]
fn after_a_restart_an_idle_parent_is_told_without_starting_its_agent() {
    let mut h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    h.wait_thread(task, |view| view.turn_running);
    let sessions = session_argvs(&h.log()).len();
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let link = h.wait_thread(task, |view| view.thread.task.as_ref().is_some_and(|link| link.ended.is_some())).thread.task.unwrap();
    assert_eq!((link.ended, link.told), (Some(TaskEnd::Stopped), true));
    // The note waits for the user, as everything waiting at start does.
    let (_, queue) = opened(&h, parent);
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!((queue[0].note.as_deref(), queue[0].held), (Some("task `Count files` ended: stopped"), true));
    h.settle(Duration::from_millis(300));
    assert_eq!(session_argvs(&h.log()).len(), sessions, "the parent's agent was started");
}

/// The rows of `parent`'s Kapelle tasks in a `Background` event, if it is the parent's.
fn task_rows(event: &Event, parent: Id) -> Option<Vec<kapelle_core::model::BackgroundTask>> {
    match event {
        Event::Background { thread, tasks } if *thread == parent => Some(tasks.iter().filter(|row| row.kind == "task").cloned().collect()),
        _ => None,
    }
}

#[test]
fn a_parent_works_while_its_task_does_and_lists_it() {
    // The parent's own turn is over and its session closed; its Codex task hangs.
    let h = Harness::with_codex("turn", "service_hang");
    models_known(&h, 2);
    let parent = idle_thread_in(&h, h.project());
    assert_eq!(h.wait_thread(parent, |_| true).state, ThreadState::Active);
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "count the files", "agent": "codex" }));
    let view = h.wait_thread(parent, |view| view.state == ThreadState::Working);
    assert!(!view.needs_user && !view.turn_running);
    // Its strip lists the task beside its agent's own work, though it has no session.
    let event = h.seen_or_wait(|e| task_rows(e, parent).is_some_and(|rows| !rows.is_empty()));
    let rows = task_rows(&event, parent).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!((row.id.as_str(), row.agent.as_str(), row.description.as_str(), row.item), (task.to_string().as_str(), "Codex · gpt-6.2-sol", "Count files", None));
    assert_eq!(row.state, "running");
    // Once it ends, the strip drops it.
    text_of(&client.call(3, "task_cancel", json!({ "tasks": [task.to_string()] })));
    h.wait(|e| task_rows(e, parent).is_some_and(|rows| rows.is_empty()));
}

#[test]
fn a_parent_needs_the_user_while_its_task_does() {
    // The parent asks for an approval, is answered and is done; its task then asks for one too.
    let h = Harness::new("approval");
    models_known(&h, 1);
    let parent = thread_in(&h, h.project());
    let asked = h.wait_thread(parent, |view| view.needs_user);
    assert!(asked.needs_user);
    let item = items_of(&h, parent).into_iter().find(|item| matches!(item.body, ItemBody::Approval { .. })).expect("the parent's approval");
    h.send(Command::AnswerApproval { thread: parent, item: item.id, allow: true });
    h.wait_thread(parent, |view| !view.needs_user && view.state == ThreadState::Active);
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Probe", "task": "write the probe" }));
    h.wait_thread(task, |view| view.needs_user);
    let view = h.wait_thread(parent, |view| view.needs_user);
    assert_eq!((view.state, view.turn_running), (ThreadState::Working, false));
    // Its strip lists the task that waits, as waiting.
    let event = h.seen_or_wait(|e| task_rows(e, parent).is_some_and(|rows| rows.iter().any(|row| row.state == "needs the user")));
    assert_eq!(task_rows(&event, parent).unwrap()[0].id, task.to_string());
}

#[test]
fn a_tasks_time_in_the_strip_runs_from_its_start() {
    // Its turn ends 600 ms before its subagent does: it runs on, and its row keeps its start.
    let h = Harness::new("background");
    models_known(&h, 1);
    let parent = quiet_thread_in(&h);
    let mut client = connect(&h, parent);
    let task = delegate(&mut client, 2, json!({ "title": "Count files", "task": "use a subagent" }));
    // What the clock says when its turn ends is surely not when it started.
    h.clock.advance(Duration::from_secs(60));
    let event = h.seen_or_wait(|e| task_rows(e, parent).is_some_and(|rows| !rows.is_empty()));
    let started_at = task_rows(&event, parent).unwrap()[0].started_at;
    assert_eq!(ended(&h, task).task.unwrap().ended, Some(TaskEnd::Done));
    h.wait(|e| task_rows(e, parent).is_some_and(|rows| rows.is_empty()));
    let sent: Vec<_> = h.history().iter().filter_map(|e| task_rows(e, parent)).flatten().map(|row| row.started_at).collect();
    assert!(sent.iter().all(|at| *at == started_at), "{sent:?} from {started_at}");
}
