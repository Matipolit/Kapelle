//! Tasks: one thread's agent hands work to another through the `kapelle` MCP server's task tools.

mod common;
mod remote_common;

use std::time::Duration;

use common::mcp::{connect, idle_thread_in, thread_in};
use common::{Harness, argvs, codex_requests, eventually, has_pair};
use kapelle_core::model::{Id, Project, TitleSource};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::store::Store;
use remote_common::{MACHINE, Pc};
use serde_json::{Value, json};

#[test]
fn a_local_thread_is_offered_the_task_tools_only() {
    let h = Harness::new("turn");
    let thread = idle_thread_in(&h, h.project());
    let mut client = connect(&h, thread);
    let listed = client.request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["agents", "delegate_task", "task_status", "task_wait", "task_cancel"]);
    // A tool it isn't offered is unknown to it.
    assert_eq!(client.request(3, "tools/call", json!({ "name": "Read", "arguments": { "file_path": "a" } }))["error"]["code"], -32602);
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
fn a_task_is_offered_no_task_tools() {
    let h = Harness::new("turn");
    models_known(&h, 1);
    let parent = idle_thread_in(&h, h.project());
    let mut client = connect(&h, parent);
    let task = task_id(&text_of(&client.call(2, "delegate_task", json!({ "title": "Count files", "task": "count the files" }))));
    let mut client = connect(&h, task);
    assert_eq!(client.request(2, "tools/list", json!({}))["result"]["tools"], json!([]));
    assert_eq!(client.request(3, "tools/call", json!({ "name": "delegate_task", "arguments": { "title": "t", "task": "x" } }))["error"]["code"], -32602);
}

#[test]
fn delegate_task_in_a_project_on_another_machine_refuses_an_agent_that_cant_work_there() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config_and_codex("hang", json!({ "machines": [{ "name": "PC", "ssh": "pc" }] }), pc.dialer(), "service");
    h.send(Command::AddProject { path: pc.folder("work"), profile: None, machine: Some("PC".into()) });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project: &Project = projects.iter().find(|p| p.id != h.project()).unwrap();
    let parent = thread_in(&h, project.id);
    let mut client = connect(&h, parent);
    let error = error_of(&client.call(2, "delegate_task", json!({ "title": "t", "task": "x", "agent": "codex" })));
    assert!(error.contains("doesn't work in projects on another machine yet"), "{error}");
    assert_eq!(h.sidebar().1.len(), 1);
}
