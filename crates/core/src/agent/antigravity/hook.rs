//! `kapelle --agy-hook`: the `PreToolUse` hook Antigravity runs in the stand-in folder of a
//! project on another machine. agy's own tools would work on this computer, in the stand-in, so
//! every one of them is denied, with the reason naming the `kapelle` tools that reach the project;
//! MCP tools go on to agy's usual permission request, the `kapelle` ones every time. Pure, but for
//! reading stdin, and for `install`, which writes the hook into the stand-in.

use std::path::Path;

use serde_json::{Value, json};

use crate::agent::AgentError;

/// The hook's shell command, which agy runs with `sh -c`: `program --agy-hook`, the program's path
/// quoted for the shell.
pub fn command(program: &Path) -> String {
    format!("'{}' --agy-hook", program.to_string_lossy().replace('\'', "'\\''"))
}

/// agy's `.agents/hooks.json` for a stand-in: `command` before every tool call.
pub fn hooks_file(command: &str) -> Value {
    json!({"kapelle": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": command, "timeout": 10}]}]}})
}

/// Writes the hooks of `command` into the stand-in `folder` (`.agents/hooks.json`), over whatever
/// is there: the stand-in is Kapelle's, and a hook edited away there would let agy's own tools work
/// on this computer. Every thread of the project shares the stand-in, so an agy may be reading the
/// file meanwhile: one already as it should be is left alone, and any other is written aside and
/// moved in place, so it is never read half-written, with no hooks.
pub fn install(folder: &Path, command: &str) -> Result<(), AgentError> {
    static ASIDE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let file = folder.join(".agents").join("hooks.json");
    let content = hooks_file(command).to_string();
    if std::fs::read(&file).is_ok_and(|there| there == content.as_bytes()) {
        return Ok(());
    }
    let aside = file.with_extension(format!("json.{}.{}", std::process::id(), ASIDE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let written = std::fs::create_dir_all(folder.join(".agents"))
        .and_then(|()| std::fs::write(&aside, &content))
        .and_then(|()| std::fs::rename(&aside, &file))
        .inspect_err(|_| _ = std::fs::remove_file(&aside));
    written.map_err(|err| AgentError(format!("Kapelle couldn't write {}: {err}", file.display())))
}

/// What the hook answers a call it denies: the same for every call, as the hook doesn't know the
/// machine's name.
pub const DENY_REASON: &str = "This folder is only a stand-in: the project is on another machine, and its folder is reached only through the kapelle tools (mcp_kapelle_Read, mcp_kapelle_Edit, mcp_kapelle_Write, mcp_kapelle_Glob, mcp_kapelle_Grep, mcp_kapelle_Bash). Use them for every file and command; the paths they take are on the other machine.";

/// agy's `PreToolUse` input (`{"toolCall": {"id", "name", "args"}, "cwd", …}`) to the answer:
/// `force_ask` for a `kapelle` tool (`mcp_kapelle_…`), as agy's "Always Allow" lets an `ask` through
/// unasked and Kapelle must be asked about every call on the other machine; `ask` for another MCP
/// tool (`mcp_…`); `deny` with `DENY_REASON` for any other, and for input with no tool name. Never
/// `{}`: agy takes it for a denial.
pub fn agy_hook_answer(input: &Value) -> Value {
    match input["toolCall"]["name"].as_str() {
        Some(name) if name.starts_with("mcp_kapelle_") => json!({"decision": "force_ask"}),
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
    fn kapelles_tools_always_go_on_to_the_permission_request() {
        // `force_ask`, not `ask`: agy's "Always Allow" would let `ask` through unasked, and Kapelle
        // must be asked about each of these, which do their work on the other machine.
        for name in ["mcp_kapelle_Read", "mcp_kapelle_Bash", "mcp_kapelle_delegate_task"] {
            assert_eq!(agy_hook_answer(&call(name)), json!({"decision": "force_ask"}), "{name}");
        }
    }

    #[test]
    fn other_mcp_tools_go_on_to_the_permission_request() {
        for name in ["mcp_other_tool", "mcp_kapellex_Bash", "mcp_kapelle"] {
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
    fn the_command_quotes_the_program_for_the_shell() {
        assert_eq!(command(Path::new("/usr/bin/kapelle")), "'/usr/bin/kapelle' --agy-hook");
        assert_eq!(command(Path::new("/opt/my apps/it's/kapelle")), r"'/opt/my apps/it'\''s/kapelle' --agy-hook");
        // As agy runs it: `sh -c`, the path whole.
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("my apps").join("it's");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "#!/bin/sh\necho \"ran with $1\"\n").unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let ran = std::process::Command::new("sh").arg("-c").arg(command(&program)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "ran with --agy-hook\n", "{}", String::from_utf8_lossy(&ran.stderr));
    }

    #[test]
    fn the_hooks_file_runs_the_hook_before_every_tool() {
        let want = json!({"kapelle": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "'/usr/bin/kapelle' --agy-hook", "timeout": 10}]}]}});
        assert_eq!(hooks_file("'/usr/bin/kapelle' --agy-hook"), want);
    }

    #[test]
    fn install_writes_the_stand_ins_hooks_over_any_there() {
        let stand_in = tempfile::tempdir().unwrap();
        let file = stand_in.path().join(".agents/hooks.json");
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        install(stand_in.path(), "'/usr/bin/kapelle' --agy-hook").unwrap();
        assert_eq!(read(), hooks_file("'/usr/bin/kapelle' --agy-hook"));
        // One edited, or left by another Kapelle, longer than ours: replaced whole.
        let old = json!({"mine": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "true", "timeout": 30}]}]}, "padding": "x".repeat(500)});
        std::fs::write(&file, old.to_string()).unwrap();
        install(stand_in.path(), "'/opt/kapelle' --agy-hook").unwrap();
        assert_eq!(read(), hooks_file("'/opt/kapelle' --agy-hook"));
    }

    #[test]
    fn install_leaves_hooks_already_as_they_should_be_untouched() {
        use std::os::unix::fs::MetadataExt;
        let stand_in = tempfile::tempdir().unwrap();
        let file = stand_in.path().join(".agents/hooks.json");
        install(stand_in.path(), "'/usr/bin/kapelle' --agy-hook").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        let before = std::fs::metadata(&file).unwrap();
        install(stand_in.path(), "'/usr/bin/kapelle' --agy-hook").unwrap();
        let after = std::fs::metadata(&file).unwrap();
        assert_eq!((after.ino(), after.modified().unwrap()), (before.ino(), old), "rewritten");
    }

    #[test]
    fn install_moves_new_hooks_in_whole() {
        use std::os::unix::fs::MetadataExt;
        let stand_in = tempfile::tempdir().unwrap();
        let file = stand_in.path().join(".agents/hooks.json");
        install(stand_in.path(), "'/usr/bin/kapelle' --agy-hook").unwrap();
        let before = std::fs::metadata(&file).unwrap().ino();
        // An agy reading the file meanwhile reads the old one or the new one, never a truncated
        // one: the new one is another file, renamed over it.
        install(stand_in.path(), "'/opt/kapelle' --agy-hook").unwrap();
        assert_ne!(std::fs::metadata(&file).unwrap().ino(), before);
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), hooks_file("'/opt/kapelle' --agy-hook"));
        let left: Vec<_> = std::fs::read_dir(stand_in.path().join(".agents")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["hooks.json"]);
    }

    #[test]
    fn respond_prints_one_line_of_json() {
        let said = respond(&call("mcp_kapelle_Grep").to_string());
        assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), json!({"decision": "force_ask"}));
        assert!(!said.contains('\n'), "{said}");
        for input in ["", "not json", "{\"toolCall\": "] {
            denied(&serde_json::from_str(&respond(input)).unwrap());
        }
    }
}
