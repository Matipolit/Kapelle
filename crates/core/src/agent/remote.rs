//! A session of a project on another machine. Claude Code runs on this
//! computer, in a stand-in folder, with its own file and shell tools left
//! out and the `kapelle` ones (`crate::mcp`) in their place, which run on the
//! machine; its prompt says so.

use std::path::Path;

use serde_json::{Value, json};

use super::RemoteSession;
use crate::model::PermissionMode;
use crate::remote::wire::{InstructionFile, MachineStatus};
use crate::tools::resolve;

/// Claude Code's own tools such a session keeps: none that reads or writes
/// files or runs commands, as theirs would on this computer; nor plan mode,
/// which writes its plan here.
pub const TOOLS: &str = "Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,\
Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger";

/// What Claude Code calls the `kapelle` server's tools: `mcp__kapelle__Read`.
pub const TOOL_PREFIX: &str = "mcp__kapelle__";

/// The session whose bridge, `bridge --mcp-bridge <socket> <token>`, reaches
/// Kapelle's MCP server; `prompt` is `prompt` or `fallback_prompt`.
pub fn session(bridge: &Path, socket: &Path, token: &str, prompt: String) -> RemoteSession {
    let args = json!(["--mcp-bridge", socket.to_string_lossy(), token]);
    let server = json!({"type": "stdio", "command": bridge.to_string_lossy(), "args": args});
    RemoteSession { tools: TOOLS.into(), mcp_config: json!({"mcpServers": {"kapelle": server}}).to_string(), prompt }
}

/// Where the session works: the folder `dir` on `machine`. `status` is what
/// the machine said of itself, if known.
fn whereabouts(machine: &str, dir: &str, status: Option<&MachineStatus>) -> String {
    let what = match status {
        Some(status) => {
            let gpus = if status.gpus.is_empty() { "no GPU found".to_owned() } else { status.gpus.join(", ") };
            format!(" ({}, {gpus}, {} CPUs)", status.os, status.cpus)
        }
        None => String::new(),
    };
    format!(
        "You are working on the machine `{machine}`{what}, in the folder `{dir}`. Your file and shell tools are the `kapelle` tools; \
every path they take is on that machine. This computer's folder is a stand-in; don't use it."
    )
}

/// The prompt, with the project's instructions as the machine read them,
/// outermost first.
pub fn prompt(machine: &str, dir: &str, status: Option<&MachineStatus>, files: &[InstructionFile]) -> String {
    let mut parts = vec![whereabouts(machine, dir, status)];
    if !files.is_empty() {
        parts.push("The project's instructions, from that machine:".into());
        parts.extend(files.iter().map(|file| format!("Contents of {}:\n\n{}", file.path, file.text)));
    }
    parts.join("\n\n")
}

/// The prompt when the machine couldn't be asked for the instructions, for
/// `reason`.
pub fn fallback_prompt(machine: &str, dir: &str, reason: &str) -> String {
    format!(
        "{}\n\nThe project's instructions (its CLAUDE.md files) couldn't be read from `{machine}`: {reason}. \
Read them with the Read tool before starting.",
        whereabouts(machine, dir, None)
    )
}

/// Whether a call of `tool` with `input` is allowed without asking the user, in `mode`, for a
/// project in the folder `dir` on its machine; as the modes treat Claude Code's own tools: reads
/// and searches in the project's folder in Ask, edits there too in Accept edits. Anywhere else
/// they are asked, as Claude Code asks before its own tools reach out of its folder.
pub fn allowed_unasked(mode: PermissionMode, tool: &str, input: &Value, dir: &str) -> bool {
    let Some(tool) = tool.strip_prefix(TOOL_PREFIX) else { return false };
    let reads = matches!(tool, "Read" | "Glob" | "Grep" | "JobOutput" | "Jobs");
    let allowed = match mode {
        PermissionMode::Ask => reads,
        PermissionMode::AcceptEdits => reads || matches!(tool, "Edit" | "Write"),
        // Claude Code doesn't ask.
        PermissionMode::FullAccess => false,
    };
    let in_folder = |path: &Value| path.as_str().is_some_and(|path| inside(dir, path));
    allowed
        && match tool {
            "Read" | "Edit" | "Write" => in_folder(&input["file_path"]),
            // Without a path, a search is in the project's folder. Glob's relative patterns match
            // only under the folder searched; an absolute one names a folder of its own.
            "Glob" | "Grep" => {
                let path = input.get("path").filter(|path| path.as_str() != Some(""));
                let pattern = input["pattern"].as_str().filter(|pattern| tool == "Glob" && pattern.starts_with('/'));
                path.is_none_or(in_folder) && pattern.is_none_or(|pattern| inside(dir, pattern))
            }
            _ => true,
        }
}

/// Whether `path`, as the `kapelle` tools take it, is in the folder `dir` on the machine: a
/// relative path is in `dir`; `.` and `..` are folded without looking at the disk. One starting
/// with `~` is in a home folder, never taken to be inside.
fn inside(dir: &str, path: &str) -> bool {
    if path.starts_with('~') {
        return false;
    }
    let dir = resolve(Path::new("/"), dir);
    resolve(&dir, path).starts_with(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "/home/me/work/proj";

    #[test]
    fn what_each_mode_allows_unasked() {
        let allowed = |mode| {
            ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Edit", "Write", "Bash", "JobStop"]
                .into_iter()
                .filter(|tool| allowed_unasked(mode, &format!("{TOOL_PREFIX}{tool}"), &json!({ "file_path": "src/main.rs" }), DIR))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(PermissionMode::Ask), ["Read", "Glob", "Grep", "JobOutput", "Jobs"]);
        assert_eq!(allowed(PermissionMode::AcceptEdits), ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Edit", "Write"]);
        // Claude Code's own, and other servers', are the user's to answer.
        assert!(!allowed_unasked(PermissionMode::Ask, "Read", &json!({ "file_path": "a" }), DIR));
        assert!(!allowed_unasked(PermissionMode::AcceptEdits, "mcp__other__Read", &json!({ "file_path": "a" }), DIR));
    }

    #[test]
    fn only_the_project_folder_is_allowed_unasked() {
        let read = |path: &str| allowed_unasked(PermissionMode::Ask, "mcp__kapelle__Read", &json!({ "file_path": path }), DIR);
        let edit = |path: &str| allowed_unasked(PermissionMode::AcceptEdits, "mcp__kapelle__Edit", &json!({ "file_path": path }), DIR);
        for inside in ["notes.txt", "./src/../notes.txt", "/home/me/work/proj/src/main.rs", "/home/me/work/proj", "src/../../proj/a.rs"] {
            assert!(read(inside) && edit(inside), "{inside}");
        }
        for outside in ["../other/a.rs", "src/../../other/a.rs", "/home/me/.ssh/id_ed25519", "/home/me/work/proj-old/a.rs", "/home/me/work/proj/../x", "~/.bashrc", "~", "~me/.bashrc"] {
            assert!(!read(outside) && !edit(outside), "{outside}");
        }
        // A file path that isn't one is asked.
        assert!(!allowed_unasked(PermissionMode::Ask, "mcp__kapelle__Read", &json!({}), DIR));
        assert!(!allowed_unasked(PermissionMode::Ask, "mcp__kapelle__Read", &json!({ "file_path": 7 }), DIR));
    }

    #[test]
    fn searches_without_a_path_are_in_the_project_folder() {
        let ask = |tool: &str, input: Value| allowed_unasked(PermissionMode::Ask, &format!("{TOOL_PREFIX}{tool}"), &input, DIR);
        for tool in ["Glob", "Grep"] {
            assert!(ask(tool, json!({ "pattern": "**/*.rs" })), "{tool}");
            assert!(ask(tool, json!({ "pattern": "x", "path": "" })), "{tool}");
            assert!(ask(tool, json!({ "pattern": "x", "path": "src" })), "{tool}");
            assert!(!ask(tool, json!({ "pattern": "x", "path": "/etc" })), "{tool}");
            assert!(!ask(tool, json!({ "pattern": "x", "path": "~" })), "{tool}");
            assert!(!ask(tool, json!({ "pattern": "x", "path": ".." })), "{tool}");
        }
        // An absolute pattern names its own folder.
        assert!(ask("Glob", json!({ "pattern": "/home/me/work/proj/**/*.rs" })));
        assert!(!ask("Glob", json!({ "pattern": "/home/me/.ssh/*" })));
        assert!(!ask("Glob", json!({ "pattern": "/home/me/work/proj/../../.ssh/*" })));
        // A relative one only matches under its folder; Grep's pattern is a regex.
        assert!(ask("Glob", json!({ "pattern": "../*" })));
        assert!(ask("Grep", json!({ "pattern": "/etc/passwd" })));
        // The job tools take no path.
        assert!(ask("JobOutput", json!({ "job_id": "x" })) && ask("Jobs", json!({})));
    }
}
