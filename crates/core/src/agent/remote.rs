//! A session of a project on another machine. Claude Code runs on this
//! computer, in a stand-in folder, with its own file and shell tools left
//! out and the `kapelle` ones (`crate::mcp`) in their place, which run on the
//! machine; its prompt says so.

use std::path::Path;

use serde_json::json;

use super::RemoteSession;
use crate::model::PermissionMode;
use crate::remote::wire::{InstructionFile, MachineStatus};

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

/// Whether a call of `tool` is allowed without asking the user, in `mode`;
/// as the modes treat Claude Code's own tools: reads and searches in Ask,
/// edits too in Accept edits.
pub fn allowed_unasked(mode: PermissionMode, tool: &str) -> bool {
    let Some(tool) = tool.strip_prefix(TOOL_PREFIX) else { return false };
    let reads = matches!(tool, "Read" | "Glob" | "Grep" | "JobOutput" | "Jobs");
    match mode {
        PermissionMode::Ask => reads,
        PermissionMode::AcceptEdits => reads || matches!(tool, "Edit" | "Write"),
        // Claude Code doesn't ask.
        PermissionMode::FullAccess => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_mode_allows_unasked() {
        let allowed = |mode| {
            ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Edit", "Write", "Bash", "JobStop"]
                .into_iter()
                .filter(|tool| allowed_unasked(mode, &format!("{TOOL_PREFIX}{tool}")))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(PermissionMode::Ask), ["Read", "Glob", "Grep", "JobOutput", "Jobs"]);
        assert_eq!(allowed(PermissionMode::AcceptEdits), ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Edit", "Write"]);
        // Claude Code's own, and other servers', are the user's to answer.
        assert!(!allowed_unasked(PermissionMode::Ask, "Read"));
        assert!(!allowed_unasked(PermissionMode::AcceptEdits, "mcp__other__Read"));
    }
}
