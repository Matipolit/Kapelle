//! A session of a project on another machine. The agent runs on this
//! computer, in a stand-in folder, with its own file and shell tools left
//! out and the `kapelle` ones (`crate::mcp`) in their place, which run on the
//! machine; its prompt says so, in words that fit every agent.

use std::path::Path;

use serde_json::Value;

use super::prompt::{KAPELLE_PROMPT, TASKS_PROMPT};
use super::MachineSession;
use crate::model::{PermissionMode, ToolKind};
use crate::machine::wire::InstructionFile;
use crate::machine::OWN_MACHINE;
use crate::machine::status::MachineStatus;
use crate::machine::tools::{resolve, screen_input};

/// Claude Code's own tools such a session keeps: none that reads or writes
/// files or runs commands, as theirs would on this computer; nor plan mode,
/// which writes its plan here.
pub const TOOLS: &str = "Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,\
Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger";

/// What Claude Code calls the `kapelle` server's tools: `mcp__kapelle__Read`.
pub const TOOL_PREFIX: &str = "mcp__kapelle__";

/// The most the appended prompt holds, Kapelle's own, this one's and the task tools' together: it
/// is one argument of Claude Code's, which Linux takes up to 128 KiB (`MAX_ARG_STRLEN`), or Claude
/// Code doesn't start.
const MAX_APPENDED: usize = 120_000;

/// What the appended prompt holds besides this one, with the blank lines between: Kapelle's own,
/// and the task tools', whether they are offered or not.
const OTHER_PROMPTS: usize = KAPELLE_PROMPT.len() + 2 + TASKS_PROMPT.len() + 2;

/// The session, its tools reached through the bridge (`SessionSpec::bridge`); `prompt` is
/// `prompt` or `fallback_prompt`, `hook` Antigravity's hook command (`antigravity::hook::command`).
pub fn session(prompt: String, hook: String) -> MachineSession {
    MachineSession { tools: TOOLS.into(), prompt, hook }
}

/// Where the session works: the folder `dir` on `machine`, or here, through
/// this computer's own machine service (`OWN_MACHINE`). `status` is what the
/// machine said of itself, if known.
fn whereabouts(machine: &str, dir: &str, status: Option<&MachineStatus>) -> String {
    let what = match status {
        Some(status) => {
            let gpus = if status.gpus.is_empty() { "no GPU found".to_owned() } else { status.gpus.join(", ") };
            format!(" ({}, {gpus}, {} CPUs)", status.os, status.cpus)
        }
        None => String::new(),
    };
    if machine == OWN_MACHINE {
        let screen = match status.and_then(|status| status.screen) {
            Some(false) => " There is no invisible screen on it: an app with a window opens on its desktop, if someone is logged in, and Screenshot shows that desktop; ScreenInput has nothing to work on.",
            _ => " Apps with a window that your commands start open on the project's invisible screen, not on the user's desktop; Screenshot shows it to you, and ScreenInput clicks and types on it.",
        };
        return format!(
            "You are working on this computer{what}, in the folder `{dir}`. Your file and shell tools are the `kapelle` tools \
(Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs, Screenshot and ScreenInput), which work there. \
The folder you were started in is a stand-in; don't use it.{screen}"
        );
    }
    // Apps with a window open on the project's invisible screen, unless the machine said it has none.
    let screen = match status.and_then(|status| status.screen) {
        Some(false) => " There is no invisible screen on that machine: an app with a window opens on its own desktop, if someone is logged in there, and Screenshot shows that desktop; ScreenInput has nothing to work on.",
        _ => " Apps with a window that your commands start there open on the project's invisible screen on that machine; Screenshot shows it to you, and ScreenInput clicks and types on it.",
    };
    format!(
        "You are working on the machine `{machine}`{what}, in the folder `{dir}`. Your file and shell tools are the `kapelle` tools \
(Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs, Screenshot and ScreenInput); \
every path they take is on that machine. This computer's folder is a stand-in; don't use it.{screen}"
    )
}

/// The prompt, with the project's instructions as the machine read them,
/// outermost first. Instructions too long to pass whole lose their outermost
/// files first, then the end of the outermost one kept, and the prompt says
/// which.
pub fn prompt(machine: &str, dir: &str, status: Option<&MachineStatus>, files: &[InstructionFile]) -> String {
    let mut prompt = whereabouts(machine, dir, status);
    if files.is_empty() {
        return prompt;
    }
    prompt.push_str("\n\nThe project's instructions, from that machine:");
    let parts: Vec<String> = files.iter().map(|file| format!("\n\nContents of {}:\n\n{}", file.path, file.text)).collect();
    let room = MAX_APPENDED.saturating_sub(OTHER_PROMPTS + prompt.len());
    if parts.iter().map(String::len).sum::<usize>() <= room {
        prompt.extend(parts);
        return prompt;
    }
    // Room for the note however much it names.
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    let longest = paths.iter().copied().max_by_key(|path| path.len());
    let mut room = room.saturating_sub(left_out(&paths, longest).len());
    // From the innermost out, whole while they fit.
    let mut first = parts.len();
    while first > 0 && parts[first - 1].len() <= room {
        first -= 1;
        room -= parts[first].len();
    }
    let mut cut = None;
    if first > 0 {
        let part = &parts[first - 1];
        let mut end = room;
        while !part.is_char_boundary(end) {
            end -= 1;
        }
        // Past its heading, or not at all.
        if end > part.len() - files[first - 1].text.len() {
            cut = Some(&part[..end]);
        }
    }
    let dropped = &paths[..first - usize::from(cut.is_some())];
    prompt.extend(cut);
    prompt.extend(parts[first..].iter().map(String::as_str));
    prompt.push_str(&left_out(dropped, cut.map(|_| paths[first - 1])));
    prompt
}

/// What the prompt says of the instructions left out: the files `dropped`,
/// and the end of `cut`.
fn left_out(dropped: &[&str], cut: Option<&str>) -> String {
    let mut what: Vec<String> = dropped.iter().map(|path| format!("`{path}`")).collect();
    what.extend(cut.map(|path| format!("the end of `{path}`")));
    let what = match what.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
        None => String::new(),
    };
    format!(
        "\n\nThe project's instructions were too long to pass whole, so Kapelle left out {what}. \
Read what was left out with the `kapelle` Read tool before starting."
    )
}

/// The prompt when the machine couldn't be asked for the instructions, for
/// `reason`.
pub fn fallback_prompt(machine: &str, dir: &str, reason: &str) -> String {
    format!(
        "{}\n\nThe project's instructions (its CLAUDE.md files) couldn't be read from `{machine}`: {reason}. \
Read them with the `kapelle` Read tool before starting.",
        whereabouts(machine, dir, None)
    )
}

/// Whether a call of `tool` with `input` is allowed without asking the user, in `mode`, for a
/// project in the folder `dir` on its machine; as the modes treat Claude Code's own tools: reads
/// and searches in the project's folder in Ask, edits there too in Accept edits. Anywhere else
/// they are asked, as Claude Code asks before its own tools reach out of its folder.
pub fn allowed_unasked(mode: PermissionMode, tool: &str, input: &Value, dir: &str) -> bool {
    let Some(tool) = tool.strip_prefix(TOOL_PREFIX) else { return false };
    let reads = matches!(tool, "Read" | "Glob" | "Grep" | "JobOutput" | "Jobs" | "Screenshot");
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

/// What a call of one of the eleven tools of another machine (`Read`, as the `kapelle` server names
/// it, bare) shows as, whichever agent made it: as Claude Code's own tool of that name, by the file,
/// pattern or command's first line it is about, or by the tool's name when that's empty.
pub fn row(tool: &str, input: &Value) -> (ToolKind, String) {
    let field = |key: &str| input[key].as_str().unwrap_or("");
    if tool == "ScreenInput" {
        let steps = screen_input::steps(input, true).join(", ");
        return (ToolKind::Other, if steps.is_empty() { tool.to_string() } else { steps });
    }
    let (kind, title) = match tool {
        "Bash" => (ToolKind::Command, field("command").lines().next().unwrap_or("")),
        "JobOutput" | "JobStop" => (ToolKind::Command, field("job_id")),
        "Jobs" => (ToolKind::Command, "jobs"),
        "Screenshot" => (ToolKind::Other, if field("window") == "active" { "active window" } else { "screen" }),
        "Read" => (ToolKind::FileRead, field("file_path")),
        "Edit" | "Write" => (ToolKind::FileChange, field("file_path")),
        "Grep" | "Glob" => (ToolKind::Search, field("pattern")),
        _ => (ToolKind::Other, ""),
    };
    let title = title.trim();
    (kind, if title.is_empty() { tool.to_string() } else { title.to_string() })
}

/// What a finished call of one of the tools of another machine shows as: as [`row`] says, but a
/// Screenshot that kept its picture there shows as a read of that file, which opens it.
pub fn finished_row(tool: &str, input: &Value, output: &str) -> (ToolKind, String) {
    match (tool, crate::machine::tools::screenshot::kept_shot(output)) {
        ("Screenshot", Some(path)) => (ToolKind::FileRead, path),
        _ => row(tool, input),
    }
}

/// What a file change of the `kapelle` tools changes, as far as its input says: no agent reports a
/// patch for an MCP tool's call.
pub enum Change {
    /// Lines added and removed.
    Edit(u32, u32),
    /// The lines written.
    Write(u32),
}

impl Change {
    /// For a call of `tool` (bare, as [`row`] takes it) that changes a file, what it changes. All
    /// occurrences replaced: not known how many.
    pub fn of(tool: &str, input: &Value) -> Option<Change> {
        match tool {
            "Edit" if input["replace_all"].as_bool() != Some(true) => {
                let (old, new) = (input["old_string"].as_str()?, input["new_string"].as_str()?);
                let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
                // The lines at either end that it kept as they were aren't changes.
                let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
                let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
                Some(Change::Edit((new.len() - start - end) as u32, (old.len() - start - end) as u32))
            }
            "Write" => Some(Change::Write(input["content"].as_str()?.lines().count() as u32)),
            _ => None,
        }
    }

    /// Lines added and removed, once the call succeeded with `output`. A file written over had
    /// lines that aren't known here.
    pub fn counts(&self, output: &str) -> (Option<u32>, Option<u32>) {
        match *self {
            Change::Edit(added, removed) => (Some(added), Some(removed)),
            Change::Write(lines) if output.starts_with("File created successfully") => (Some(lines), Some(0)),
            Change::Write(_) => (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const DIR: &str = "/home/me/work/proj";

    #[test]
    fn a_screenshot_kept_on_the_pc_shows_as_a_read_of_it() {
        let said = "This project's invisible screen (1920x1080; WAYLAND_DISPLAY=kapelle-screen-1 and DISPLAY=:10). Kept on the PC as `/home/u/.local/share/kapelle/screenshots/1.png`.";
        assert_eq!(finished_row("Screenshot", &json!({}), said), (ToolKind::FileRead, "/home/u/.local/share/kapelle/screenshots/1.png".into()));
        assert_eq!(finished_row("Screenshot", &json!({}), "Nothing has opened a window"), (ToolKind::Other, "screen".into()));
        assert_eq!(finished_row("Bash", &json!({ "command": "ls" }), said), (ToolKind::Command, "ls".into()));
    }

    #[test]
    fn what_is_done_on_the_screen_is_its_row() {
        let input = json!({ "actions": [{ "action": "click", "x": 10, "y": 20 }, { "action": "type", "text": "hi" }] });
        assert_eq!(row("ScreenInput", &input), (ToolKind::Other, "click 10,20, type “hi”".into()));
        assert_eq!(row("ScreenInput", &json!({})), (ToolKind::Other, "ScreenInput".into()));
    }

    #[test]
    fn what_each_mode_allows_unasked() {
        let allowed = |mode| {
            ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Screenshot", "Edit", "Write", "Bash", "JobStop", "ScreenInput"]
                .into_iter()
                .filter(|tool| allowed_unasked(mode, &format!("{TOOL_PREFIX}{tool}"), &json!({ "file_path": "src/main.rs" }), DIR))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(PermissionMode::Ask), ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Screenshot"]);
        assert_eq!(allowed(PermissionMode::AcceptEdits), ["Read", "Glob", "Grep", "JobOutput", "Jobs", "Screenshot", "Edit", "Write"]);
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

    fn file(path: &str, text: String) -> InstructionFile {
        InstructionFile { path: path.into(), text }
    }

    /// The size of the whole appended prompt, Kapelle's own, this one and the task tools'.
    fn appended(prompt: &str) -> usize {
        KAPELLE_PROMPT.len() + 2 + prompt.len() + 2 + TASKS_PROMPT.len()
    }

    #[test]
    fn instructions_too_long_for_one_argument_leave_out_the_outermost() {
        // Five files of 40 000 characters, two bytes each: 400 000 bytes, over the 128 KiB Linux
        // takes in one argument.
        let paths = ["/CLAUDE.md", "/home/CLAUDE.md", "/home/me/CLAUDE.md", "/home/me/w/CLAUDE.md", "/home/me/w/CLAUDE.local.md"];
        let files: Vec<InstructionFile> = paths.iter().enumerate().map(|(at, path)| file(path, format!("{at}{}", "é".repeat(39_999)))).collect();
        let said = prompt("PC", "/home/me/w", None, &files);
        assert!(appended(&said) <= MAX_APPENDED, "{}", appended(&said));
        assert!(appended(&said) > MAX_APPENDED - 1_000, "{}", appended(&said));
        // The innermost whole, the one before it cut, the rest left out.
        assert!(said.contains(&format!("Contents of {}:\n\n{}", paths[4], files[4].text)));
        let cut_at = said.find(&format!("Contents of {}:\n\n", paths[3])).expect("the next one, cut");
        let cut = &said[cut_at..said.find(&format!("\n\nContents of {}", paths[4])).unwrap()];
        assert!(cut.len() > 1_000 && files[3].text.starts_with(cut.split_once(":\n\n").unwrap().1), "{}", cut.len());
        for path in &paths[..3] {
            assert!(!said.contains(&format!("Contents of {path}:")), "{path}");
        }
        let note = "\n\nThe project's instructions were too long to pass whole, so Kapelle left out `/CLAUDE.md`, `/home/CLAUDE.md`, \
`/home/me/CLAUDE.md` and the end of `/home/me/w/CLAUDE.md`. Read what was left out with the `kapelle` Read tool before starting.";
        assert!(said.ends_with(note), "{}", &said[said.len() - 400..]);
    }

    #[test]
    fn one_file_too_long_is_cut() {
        let files = [file("/w/CLAUDE.md", "x".repeat(130_000))];
        let said = prompt("PC", "/w", None, &files);
        assert!(appended(&said) <= MAX_APPENDED, "{}", appended(&said));
        assert!(said.contains(&format!("Contents of /w/CLAUDE.md:\n\n{}", "x".repeat(100_000))));
        assert!(said.ends_with("so Kapelle left out the end of `/w/CLAUDE.md`. Read what was left out with the `kapelle` Read tool before starting."), "{}", &said[said.len() - 300..]);
    }
}
