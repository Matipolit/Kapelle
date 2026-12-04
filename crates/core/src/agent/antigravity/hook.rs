//! `kapelle --agy-hook`: the `PreToolUse` hook Antigravity runs in the stand-in folder of a
//! project on another machine. agy's own tools would work on this computer, in the stand-in, so
//! every one of them is denied, with the reason naming the `kapelle` tools that reach the project;
//! MCP tools go on to agy's usual permission request. Pure, but for reading stdin.

use serde_json::{Value, json};

/// What the hook answers a call it denies: the same for every call, as the hook doesn't know the
/// machine's name.
pub const DENY_REASON: &str = "This folder is only a stand-in: the project is on another machine, and its folder is reached only through the kapelle tools (mcp_kapelle_Read, mcp_kapelle_Edit, mcp_kapelle_Write, mcp_kapelle_Glob, mcp_kapelle_Grep, mcp_kapelle_Bash). Use them for every file and command; the paths they take are on the other machine.";

/// agy's `PreToolUse` input (`{"toolCall": {"id", "name", "args"}, "cwd", …}`) to the answer: `ask`
/// for an MCP tool (`mcp_…`), `deny` with `DENY_REASON` for any other, and for input with no tool
/// name. Never `{}`: agy takes it for a denial.
pub fn agy_hook_answer(input: &Value) -> Value {
    match input["toolCall"]["name"].as_str() {
        Some(name) if name.starts_with("mcp_") => json!({"decision": "ask"}),
        _ => json!({"decision": "deny", "reason": DENY_REASON}),
    }
}

/// The hook's stdin, whole, to the line it prints: input that isn't JSON is denied.
pub fn respond(input: &str) -> String {
    agy_hook_answer(&serde_json::from_str(input).unwrap_or(Value::Null)).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str) -> Value {
        json!({"toolCall": {"id": "c1", "name": name, "args": {"path": "/tmp/x"}}, "cwd": "/tmp/stand-in", "conversationId": "v1", "hookEventName": "PreToolUse"})
    }

    fn denied(answer: &Value) {
        assert_eq!(answer["decision"], "deny", "{answer}");
        assert_eq!(answer["reason"], DENY_REASON, "{answer}");
    }

    #[test]
    fn mcp_tools_go_on_to_the_permission_request() {
        for name in ["mcp_kapelle_Read", "mcp_kapelle_Bash", "mcp_kapelle_delegate_task", "mcp_other_tool"] {
            assert_eq!(agy_hook_answer(&call(name)), json!({"decision": "ask"}), "{name}");
        }
    }

    #[test]
    fn its_own_tools_are_denied() {
        for name in ["read_file", "run_command", "write_file", "search_web", "mcp", "MCP_kapelle_Read"] {
            denied(&agy_hook_answer(&call(name)));
        }
    }

    #[test]
    fn input_with_no_tool_name_is_denied() {
        for input in [json!({}), json!({"toolCall": {"id": "c1"}}), json!({"toolCall": {"name": 3}}), json!({"toolCall": {"name": ""}}), json!("read_file"), json!(null)] {
            denied(&agy_hook_answer(&input));
        }
    }

    #[test]
    fn the_reason_names_the_kapelle_tools_and_the_other_machine() {
        for tool in ["mcp_kapelle_Read", "mcp_kapelle_Edit", "mcp_kapelle_Write", "mcp_kapelle_Glob", "mcp_kapelle_Grep", "mcp_kapelle_Bash"] {
            assert!(DENY_REASON.contains(tool), "{tool}: {DENY_REASON}");
        }
        assert!(DENY_REASON.contains("stand-in"), "{DENY_REASON}");
        assert!(DENY_REASON.contains("another machine"), "{DENY_REASON}");
        assert!(DENY_REASON.contains("every file and command"), "{DENY_REASON}");
    }

    #[test]
    fn respond_prints_one_line_of_json() {
        let said = respond(&call("mcp_kapelle_Grep").to_string());
        assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), json!({"decision": "ask"}));
        assert!(!said.contains('\n'), "{said}");
        for input in ["", "not json", "{\"toolCall\": "] {
            denied(&serde_json::from_str(&respond(input)).unwrap());
        }
    }
}
