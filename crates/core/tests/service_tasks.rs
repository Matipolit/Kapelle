//! Tasks: one thread's agent hands work to another through the `kapelle` MCP server's task tools.

mod common;

use common::Harness;
use common::mcp::{Client, thread_in};
use kapelle_core::protocol::Event;
use serde_json::{Value, json};

#[test]
fn a_local_thread_is_offered_the_task_tools_only() {
    let h = Harness::new("turn");
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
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
#[allow(dead_code)]
fn error_of(result: &Value) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

#[test]
fn agents_lists_who_can_be_given_a_task() {
    let h = Harness::with_codex("turn", "service");
    // The agents' models, as they describe them.
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().filter(|p| !p.models.is_empty()).count() == 2));
    let thread = thread_in(&h, h.project());
    let mut client = Client::connect(&h, &h.mcp_token(thread));
    client.initialize();
    let text = text_of(&client.call(2, "agents", json!({})));
    // The caller's own agent, model and effort first; then each agent's id, name, models and efforts.
    assert!(text.starts_with("You are claude (Claude), model default, effort high."), "{text}");
    assert!(text.contains("- claude (Claude):") && text.contains("- codex (Codex):"), "{text}");
}
