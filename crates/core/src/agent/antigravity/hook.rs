//! `kapelle --agy-hook`: the `PreToolUse` hook Antigravity runs in the stand-in folder of a
//! project on another machine. agy's own tools would work on this computer, in the stand-in, so
//! every one of them is denied, with the reason naming the `kapelle` tools that reach the project,
//! but for reading a lazy MCP tool's schema, which agy keeps on this computer; MCP tools and web
//! search go on to agy's usual permission request, the `kapelle` ones every time. Pure, but for reading stdin, and
//! for `install`, which writes the hook into the stand-in.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::agent::AgentError;
use crate::shell::quoted;

/// The hook's shell command, which agy runs with `sh -c`: `program --agy-hook`, the program's path
/// quoted for the shell, and should that fail (missing, crashed), a denial printed in its place:
/// agy lets a call through when its hook exits non-zero with nothing said (1.5.30).
pub fn command(program: &Path) -> String {
    let denial = json!({"decision": "deny", "reason": DENY_REASON}).to_string();
    format!("{} --agy-hook || printf '%s\\n' {}", quoted(&program.to_string_lossy()), quoted(&denial))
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

/// agy's tool that calls an MCP server's lazy tool (`{"ServerName", "ToolName", "Arguments"}`): since
/// agy 1.5.26 every MCP tool is lazy unless its server is given with them eager, as the `kapelle`
/// server is (`wire::open_params`).
const LAZY_CALL: &str = "call_mcp_tool";

/// agy's web search (`{"query", "domain"?}`), which works on no file and runs nothing on this
/// computer, so it is let through by its name: the one of agy's own tools that is. agy 1.6.1 offers
/// no other web tool (its `read_url_content` is in the program but not given to the model); one it
/// adds stays denied until someone checks what it does.
const WEB_SEARCH: &str = "search_web";

/// Where agy keeps the schemas of the lazy MCP tools, a file `<server>/<tool>.json` each, which the
/// model reads with agy's own `read_file` before it calls one: in `home`, the home folder.
pub fn schemas_folder(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity-cli").join("mcp")
}

/// Whether `path` is a lazy tool's schema in `schemas`: `<server>/<tool>.json` right in it, with no
/// `..` on the way.
fn is_schema(schemas: &Path, path: &str) -> bool {
    let Ok(rest) = Path::new(path).strip_prefix(schemas) else { return false };
    let parts: Vec<_> = rest.components().collect();
    parts.len() == 2 && parts.iter().all(|part| matches!(part, Component::Normal(_))) && rest.extension().is_some_and(|ext| ext == "json")
}

/// agy's `PreToolUse` input (`{"toolCall": {"id", "name", "args"}, "cwd", …}`) to the answer:
/// - `force_ask` for a `kapelle` tool (`mcp_kapelle_…`, or a lazy call of server `kapelle` or
///   `kapelle_…`), as agy's "Always Allow" lets an `ask` through unasked and Kapelle must be asked
///   about every call on the other machine;
/// - `ask` for another MCP tool (`mcp_…`, or a lazy call of another server), and for `WEB_SEARCH`;
/// - `allow` for `read_file` of a lazy tool's schema in `schemas`, which is on this computer:
///   denied, the model reads it with `mcp_kapelle_Read`, on the other machine, where it isn't;
/// - `deny` with `DENY_REASON` for any other, and for input with no tool name or a lazy call with
///   no server.
///
/// Never `{}`: agy takes it for a denial.
pub fn agy_hook_answer(input: &Value, schemas: Option<&Path>) -> Value {
    let call = &input["toolCall"];
    match call["name"].as_str() {
        Some(name) if name.starts_with("mcp_kapelle_") => json!({"decision": "force_ask"}),
        Some(name) if name.starts_with("mcp_") || name == WEB_SEARCH => json!({"decision": "ask"}),
        Some(LAZY_CALL) => match call["args"]["ServerName"].as_str() {
            Some(server) if server == "kapelle" || server.starts_with("kapelle_") => json!({"decision": "force_ask"}),
            Some(server) if !server.is_empty() => json!({"decision": "ask"}),
            _ => json!({"decision": "deny", "reason": DENY_REASON}),
        },
        Some("read_file") if schemas.zip(call["args"]["Path"].as_str()).is_some_and(|(schemas, path)| is_schema(schemas, path)) => {
            json!({"decision": "allow"})
        }
        _ => json!({"decision": "deny", "reason": DENY_REASON}),
    }
}

/// The hook's stdin, whole, to the line it prints, with the lazy tools' schemas in `schemas`: input
/// that isn't JSON is denied.
pub fn respond(input: &str, schemas: Option<&Path>) -> String {
    agy_hook_answer(&serde_json::from_str(input).unwrap_or(Value::Null), schemas).to_string()
}

/// agy's own tools that change a file: those of 1.6.4, and those it had before.
const EDITS: &str = "edit_file|write_file|write_to_file|replace_file_content|multi_replace_file_content";

/// How long agy waits for a review: the user may be away for days. Past it agy would make the edit.
const REVIEW_SECONDS: u32 = 30 * 24 * 60 * 60;

/// agy's `hooks.json` for a session under review: `command` (`Bridge::review_hook`) before each edit.
/// Should it fail, a denial is printed in its place, as `command` has it.
pub fn review_hooks_file(command: &str) -> Value {
    let denial = json!({"decision": "deny", "reason": "Kapelle couldn't have the user review this edit, so it was held back."}).to_string();
    let command = format!("{command} || printf '%s\\n' {}", quoted(&denial));
    json!({"kapelle-review": {"PreToolUse": [{"matcher": EDITS, "hooks": [{"command": command, "timeout": REVIEW_SECONDS}]}]}})
}

/// Writes the hook that has the user review a session's edits into `folder`, a folder of Kapelle's
/// for that session alone, given to agy as one more of its workspace's: the project's own is left as
/// it is. It holds the session's token, so it is the user's alone.
pub fn install_review(folder: &Path, command: &str) -> Result<(), AgentError> {
    let inner = folder.join(".agents");
    let written = crate::config::ensure_private_dir(folder)
        .and_then(|()| crate::config::ensure_private_dir(&inner))
        .and_then(|()| std::fs::write(inner.join("hooks.json"), review_hooks_file(command).to_string()));
    written.map_err(|err| AgentError(format!("Kapelle couldn't write {}: {err}", inner.join("hooks.json").display())))
}

/// What the hook answers agy for the service's `verdict` on an edit. agy puts a changed input's
/// fields over its own, and tells the model that a hook did.
pub(crate) fn verdict_answer(verdict: crate::mcp::Verdict) -> Value {
    use crate::mcp::Verdict;
    match verdict {
        Verdict::Go(None) | Verdict::Usual { ask: false } => json!({"decision": "allow"}),
        Verdict::Go(Some(input)) => json!({"decision": "allow", "reason": "The user changed this edit before it landed; what they left is what they want.", "overwrite": input}),
        Verdict::Usual { ask: true } => json!({"decision": "ask"}),
        Verdict::No(why) => json!({"decision": "deny", "reason": why}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMAS: &str = "/home/me/.gemini/antigravity-cli/mcp";

    fn called(name: &str, args: Value) -> Value {
        json!({"toolCall": {"id": "c1", "name": name, "args": args}, "cwd": "/tmp/stand-in", "conversationId": "v1", "hookEventName": "PreToolUse"})
    }

    fn call(name: &str) -> Value {
        called(name, json!({"path": "/tmp/x"}))
    }

    fn answer(input: &Value) -> Value {
        agy_hook_answer(input, Some(Path::new(SCHEMAS)))
    }

    fn denied(answer: &Value) {
        assert_eq!(answer["decision"], "deny", "{answer}");
        assert_eq!(answer["reason"], DENY_REASON, "{answer}");
    }

    /// agy's lazy call of `tool` of `server`, as agy 1.5.26 makes it.
    fn lazy(server: Value, tool: &str) -> Value {
        called("call_mcp_tool", json!({"ServerName": server, "ToolName": tool, "Arguments": {"city": "Krakow"}}))
    }

    #[test]
    fn kapelles_tools_always_go_on_to_the_permission_request() {
        // `force_ask`, not `ask`: agy's "Always Allow" would let `ask` through unasked, and Kapelle
        // must be asked about each of these, which do their work on the other machine.
        for name in ["mcp_kapelle_Read", "mcp_kapelle_Bash", "mcp_kapelle_delegate_task"] {
            assert_eq!(answer(&call(name)), json!({"decision": "force_ask"}), "{name}");
        }
        // Called lazily, should agy ever call them so though they are given eager.
        for server in ["kapelle", "kapelle_05083fb0"] {
            assert_eq!(answer(&lazy(json!(server), "Read")), json!({"decision": "force_ask"}), "{server}");
        }
    }

    #[test]
    fn other_mcp_tools_go_on_to_the_permission_request() {
        for name in ["mcp_other_tool", "mcp_kapellex_Bash", "mcp_kapelle"] {
            assert_eq!(answer(&call(name)), json!({"decision": "ask"}), "{name}");
        }
        // Since agy 1.5.26 another server's tools are called lazily, through `call_mcp_tool`.
        for server in ["weather", "kapellex", "my_kapelle"] {
            assert_eq!(answer(&lazy(json!(server), "forecast")), json!({"decision": "ask"}), "{server}");
        }
    }

    #[test]
    fn a_lazy_call_naming_no_server_is_denied() {
        for server in [json!(null), json!(""), json!(3)] {
            denied(&answer(&lazy(server, "forecast")));
        }
        denied(&answer(&called("call_mcp_tool", json!("weather"))));
    }

    #[test]
    fn the_schema_of_a_lazy_tool_is_read_on_this_computer() {
        // agy reads it with its own `read_file` before the call; denied, the model reads it with
        // `mcp_kapelle_Read`, on the other machine, where it isn't.
        for path in [format!("{SCHEMAS}/weather/forecast.json"), format!("{SCHEMAS}/kapelle_05083fb0/Read.json")] {
            assert_eq!(answer(&called("read_file", json!({"Path": path}))), json!({"decision": "allow"}), "{path}");
        }
    }

    #[test]
    fn nothing_else_is_read_with_its_own_tool() {
        for path in [
            "/tmp/stand-in/notes.txt".to_string(),
            format!("{SCHEMAS}/forecast.json"),
            format!("{SCHEMAS}/weather/forecast.txt"),
            format!("{SCHEMAS}/weather/deeper/forecast.json"),
            format!("{SCHEMAS}/weather/../../../../../.ssh/id_ed25519.json"),
            format!("{SCHEMAS}/../mcp/weather/forecast.json"),
            format!("{SCHEMAS}/./weather/../weather/forecast.json"),
            "weather/forecast.json".to_string(),
            format!("{SCHEMAS}x/weather/forecast.json"),
        ] {
            denied(&answer(&called("read_file", json!({"Path": path}))));
        }
        for args in [json!({}), json!({"Path": 3}), json!({"path": format!("{SCHEMAS}/weather/forecast.json")})] {
            denied(&answer(&called("read_file", args)));
        }
        // With no home folder there are no schemas to read.
        denied(&agy_hook_answer(&called("read_file", json!({"Path": format!("{SCHEMAS}/weather/forecast.json")})), None));
        // Another tool, on a schema.
        denied(&answer(&called("write_file", json!({"Path": format!("{SCHEMAS}/weather/forecast.json")}))));
    }

    #[test]
    fn the_schemas_are_in_agys_folder_in_the_home_folder() {
        assert_eq!(schemas_folder(Path::new("/home/me")), Path::new(SCHEMAS));
    }

    #[test]
    fn what_the_user_decided_is_the_hooks_answer() {
        use crate::mcp::Verdict;
        assert_eq!(verdict_answer(Verdict::Go(None)), json!({"decision": "allow"}));
        assert_eq!(verdict_answer(Verdict::Usual { ask: true }), json!({"decision": "ask"}));
        let changed = verdict_answer(Verdict::Go(Some(json!({"Content": "mine"}))));
        assert_eq!((&changed["decision"], &changed["overwrite"]), (&json!("allow"), &json!({"Content": "mine"})));
        assert_eq!(verdict_answer(Verdict::No("no".into())), json!({"decision": "deny", "reason": "no"}));
    }

    #[test]
    fn a_review_hook_that_fails_denies() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("review/t");
        install_review(&folder, "/nonexistent/kapelle --review-hook 's' 't'").unwrap();
        let file = folder.join(".agents/hooks.json");
        let hooks: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let hook = &hooks["kapelle-review"]["PreToolUse"][0];
        assert!(hook["matcher"].as_str().unwrap().contains("edit_file") && hook["hooks"][0]["timeout"].as_u64().unwrap() > 86_400);
        let ran = std::process::Command::new("sh").args(["-c", hook["hooks"][0]["command"].as_str().unwrap()]).output().unwrap();
        let said: Value = serde_json::from_slice(&ran.stdout).unwrap();
        assert_eq!(said["decision"], "deny");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn its_own_tools_are_denied() {
        for name in ["read_file", "run_command", "write_file", "read_url_content", "search_web_x", "mcp", "MCP_kapelle_Read"] {
            denied(&answer(&call(name)));
        }
    }

    #[test]
    fn a_web_search_goes_on_to_the_permission_request() {
        // As agy 1.6.1 calls it; it touches no file on this computer.
        for args in [json!({"query": "latest stable Rust release"}), json!({"domain": "blog.rust-lang.org", "query": "Announcing Rust"})] {
            assert_eq!(answer(&called("search_web", args)), json!({"decision": "ask"}));
        }
    }

    #[test]
    fn input_with_no_tool_name_is_denied() {
        for input in [json!({}), json!({"toolCall": {"id": "c1"}}), json!({"toolCall": {"name": 3}}), json!({"toolCall": {"name": ""}}), json!("read_file"), json!(null)] {
            denied(&answer(&input));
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
        assert!(command(Path::new("/usr/bin/kapelle")).starts_with("'/usr/bin/kapelle' --agy-hook || "));
        assert!(command(Path::new("/opt/my apps/it's/kapelle")).starts_with(r"'/opt/my apps/it'\''s/kapelle' --agy-hook || "));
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
    fn a_hook_that_fails_still_denies() {
        // agy 1.5.30 lets the call through when its hook exits non-zero with nothing said.
        let dir = tempfile::tempdir().unwrap();
        for (program, script) in [("fails", Some("#!/bin/sh\nexit 1\n")), ("missing", None)] {
            let program = dir.path().join(program);
            if let Some(script) = script {
                std::fs::write(&program, script).unwrap();
                std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            }
            let ran = std::process::Command::new("sh").arg("-c").arg(command(&program)).output().unwrap();
            let answer: Value = serde_json::from_slice(&ran.stdout).unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&ran.stdout)));
            denied(&answer);
        }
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
        let said = respond(&call("mcp_kapelle_Grep").to_string(), Some(Path::new(SCHEMAS)));
        assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), json!({"decision": "force_ask"}));
        assert!(!said.contains('\n'), "{said}");
        let schema = called("read_file", json!({"Path": format!("{SCHEMAS}/weather/forecast.json")}));
        assert_eq!(serde_json::from_str::<Value>(&respond(&schema.to_string(), Some(Path::new(SCHEMAS)))).unwrap(), json!({"decision": "allow"}));
        for input in ["", "not json", "{\"toolCall\": "] {
            denied(&serde_json::from_str(&respond(input, Some(Path::new(SCHEMAS)))).unwrap());
        }
    }
}
