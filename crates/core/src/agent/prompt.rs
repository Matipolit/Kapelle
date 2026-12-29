//! What Kapelle adds to every session's system prompt, whichever its agent.

use std::path::Path;

use crate::agent::SessionSpec;

/// Added to every session's system prompt: what Kapelle can do that the
/// agent wouldn't know of.
pub const KAPELLE_PROMPT: &str = "You are running inside Kapelle, a desktop app. Kapelle shows images from this computer's disk \
when you put them in your reply as Markdown images with their file path, e.g. `![what it shows](/path/to/file.png)`. \
`@path` in the user's message names a file or folder of the project, from its folder (`@\"path\"` when it has a space).\n\n\
To read, search, write or edit files, use your dedicated tools for that, not shell commands such as cat, grep, sed, awk, \
heredocs or Python one-liners, even where your other instructions allow them: Kapelle shows the user what a dedicated tool \
did (an edit as its diff), while a shell command shows only as its text. Keep the shell for what has no dedicated tool: \
building, running tests, git and the like.\n\n\
The user may change an edit of yours before it lands. When a tool's result says that they did, what they left is what they want: \
read the file again and build on that, and don't put yours back.";

/// Said to a session offered the task tools, after Kapelle's prompt.
pub const TASKS_PROMPT: &str = "Kapelle gives you the `kapelle` tools `agents`, `delegate_task`, `task_status`, `task_wait` and `task_cancel`: \
with them you can hand a task to another agent (Claude, Codex or Antigravity, any of their models), which works on its own in this folder \
in a thread the user can see. Use them when the user asks for another agent or model, or for work that can run beside yours. \
When you need a password or a token, call the `kapelle` tool `request_secret` instead of asking the user to paste it into the chat: \
the user gives it to Kapelle, which tells you the path of a private file that holds it.";

/// Said to an agent on this computer after Kapelle's prompt: where the usage is. `told`: the agent
/// has the hook, so it hears when a limit is near.
pub fn usage_line(file: &Path, told: bool) -> String {
    let line = format!(
        "Your Claude plan's usage (the 5-hour and weekly limits) is kept in `{}`, as Anthropic's usage endpoint answered it; \
read it if the user asks about usage or limits.",
        file.display()
    );
    if told { format!("{line} There is no need to check it otherwise: Kapelle tells you when a limit is near.") } else { line }
}

/// The whole of what is added, in order: Kapelle's prompt; then where a session on another machine
/// works, or where the usage is for one here (there, a path on this computer means nothing); then
/// the task tools. `told`: the agent has the usage hook (`usage_line`).
pub fn appended(spec: &SessionSpec, told: bool) -> String {
    let mut prompt = vec![KAPELLE_PROMPT.to_string()];
    match (&spec.remote, &spec.usage) {
        (Some(remote), _) => prompt.push(remote.prompt.clone()),
        (None, Some(usage)) => prompt.push(usage_line(&usage.file, told)),
        (None, None) => {}
    }
    if spec.tasks {
        prompt.push(TASKS_PROMPT.into());
    }
    prompt.join("\n\n")
}
