//! Tasks: one thread's agent hands work to another through the `kapelle` MCP server's task tools.

mod common;

use common::Harness;
use common::mcp::{Client, thread_in};
use serde_json::json;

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
