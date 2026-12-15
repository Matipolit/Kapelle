//! Claude Code, run as a child process in its streaming JSON mode: one
//! process per session, kept for as long as the session lives.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use serde_json::{Value, json};

use crate::agent::{
    Adapter, AgentError, AgentEvent, Bridge, Graces, Reply, SessionCommand, SessionHandle, SessionSpec, TASKS_PROMPT, TextRequest, usage_line,
};
use crate::model::{ModelInfo, PermissionMode, SlashCommand};

mod oneoff;
pub mod wire;

use wire::Translator;

/// How many of stderr's last lines are kept to say why a process ended.
const STDERR_LINES: usize = 5;

#[derive(Clone)]
pub struct ClaudeAdapter {
    program: PathBuf,
    env: Vec<(String, String)>,
    graces: Graces,
    /// Where the runs that aren't conversations are started.
    scratch: PathBuf,
}

impl ClaudeAdapter {
    /// `program`: `claude`, to be found on `PATH`, or a path to it.
    pub fn new(program: PathBuf) -> ClaudeAdapter {
        // A folder of our own: Claude Code reads settings and instructions
        // from where it is started, and the shared temporary folder is
        // anyone's to put some in.
        let scratch = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kapelle").join("empty");
        ClaudeAdapter { program, env: Vec::new(), graces: Graces::default(), scratch }
    }

    /// The folder the runs that aren't conversations are started in.
    pub fn scratch(mut self, folder: PathBuf) -> ClaudeAdapter {
        self.scratch = folder;
        self
    }

    /// That folder, made if it wasn't there.
    fn scratch_folder(&self) -> std::io::Result<&std::path::Path> {
        std::fs::create_dir_all(&self.scratch)?;
        Ok(&self.scratch)
    }

    /// More environment for the processes started.
    pub fn env(mut self, key: &str, value: &str) -> ClaudeAdapter {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    pub fn graces(mut self, graces: Graces) -> ClaudeAdapter {
        self.graces = graces;
        self
    }

    /// The program with its three pipes, not started yet. It's told it runs
    /// in Kapelle: Claude Code otherwise names a `-p` run `sdk-cli`, and
    /// those count twice as much against the 5-hour limit as the same work
    /// in its own terminal (measured 2026-11-30, Claude Code 2.1.332).
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .env("CLAUDE_CODE_ENTRYPOINT", "kapelle")
            .envs(self.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    fn start_error(&self, err: std::io::Error) -> AgentError {
        let program = self.program.display();
        AgentError(match err.kind() {
            std::io::ErrorKind::NotFound if self.program.components().count() == 1 => {
                format!("Kapelle looked for `{program}` on PATH and didn't find it.")
            }
            std::io::ErrorKind::NotFound => format!("Kapelle looked for `{program}` and didn't find it."),
            _ => format!("`{program}` couldn't be started: {err}"),
        })
    }
}

/// What every streaming run is started with.
const STREAMING: [&str; 9] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    "--permission-prompt-tool",
    "stdio",
];

fn permission_flag(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::FullAccess => "bypassPermissions",
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Ask => "manual",
    }
}

/// Added to every session's system prompt: what Kapelle can do that the
/// agent wouldn't know of.
pub const KAPELLE_PROMPT: &str = "You are running inside Kapelle, a desktop app. Kapelle shows images from this computer's disk \
when you put them in your reply as Markdown images with their file path, e.g. `![what it shows](/path/to/file.png)`.\n\n\
To read, search, write or edit files, use your dedicated tools for that, not shell commands such as cat, grep, sed, awk, \
heredocs or Python one-liners, even where your other instructions allow them: Kapelle shows the user what a dedicated tool \
did (an edit as its diff), while a shell command shows only as its text. Keep the shell for what has no dedicated tool: \
building, running tests, git and the like.";

/// `--settings` for Kapelle's hooks and rules, if it has any for the session: the usage hook after
/// every tool call and when a prompt is sent; the note hook after every tool call, failed ones too,
/// for a session with the `kapelle` server, whose agent can have jobs or tasks end while it works;
/// and, for a session here, reading its `read_dirs` unasked (Claude Code asks before reading
/// outside its folder), and only reading. Claude Code adds these to the user's own.
fn session_settings(spec: &SessionSpec) -> Option<String> {
    let command = |command: String| json!({"type": "command", "command": command, "timeout": 10});
    let usage = spec.usage.as_ref().map(|usage| command(usage.hook.clone()));
    let notes = spec.bridge.as_ref().map(|bridge| command(bridge.note_hook()));
    let mut hooks = serde_json::Map::new();
    let after_call: Vec<Value> = usage.iter().chain(&notes).cloned().collect();
    if !after_call.is_empty() {
        hooks.insert("PostToolUse".into(), json!([{"matcher": "*", "hooks": after_call}]));
    }
    if let Some(notes) = notes {
        hooks.insert("PostToolUseFailure".into(), json!([{"matcher": "*", "hooks": [notes]}]));
    }
    if let Some(usage) = usage {
        hooks.insert("UserPromptSubmit".into(), json!([{"hooks": [usage]}]));
    }
    let mut settings = serde_json::Map::new();
    if !hooks.is_empty() {
        settings.insert("hooks".into(), Value::Object(hooks));
    }
    // An absolute path is written with two slashes in a rule.
    let reads: Vec<String> = match spec.remote {
        None => spec.read_dirs.iter().map(|dir| format!("Read(/{}/**)", dir.display())).collect(),
        Some(_) => Vec::new(),
    };
    if !reads.is_empty() {
        settings.insert("permissions".into(), json!({ "allow": reads }));
    }
    (!settings.is_empty()).then(|| Value::Object(settings).to_string())
}

/// `--mcp-config` for the `kapelle` server. Claude Code adds it to the user's own servers.
fn mcp_config(bridge: &Bridge) -> String {
    let server = json!({"type": "stdio", "command": bridge.program.to_string_lossy(), "args": bridge.args});
    json!({"mcpServers": {"kapelle": server}}).to_string()
}

fn session_args(spec: &SessionSpec) -> Vec<String> {
    let mut args: Vec<String> = STREAMING.iter().map(|arg| arg.to_string()).collect();
    if let Some(settings) = session_settings(spec) {
        args.extend(["--settings".into(), settings]);
    }
    // Elsewhere, its file and shell tools are the `kapelle` ones: its own are left out.
    if let Some(remote) = &spec.remote {
        args.extend(["--tools".into(), remote.tools.clone()]);
    }
    if let Some(bridge) = &spec.bridge {
        args.extend(["--mcp-config".into(), mcp_config(bridge)]);
    }
    // Kapelle's prompt; then where a session elsewhere works, or where the usage is for one here
    // (elsewhere its file tools work on the other machine, where the path means nothing); then the
    // task tools. `remote::prompt` keeps the whole within one argument.
    let mut prompt = vec![KAPELLE_PROMPT.to_string()];
    match (&spec.remote, &spec.usage) {
        (Some(remote), _) => prompt.push(remote.prompt.clone()),
        (None, Some(usage)) => prompt.push(usage_line(&usage.file, true)),
        (None, None) => {}
    }
    if spec.tasks {
        prompt.push(TASKS_PROMPT.into());
    }
    args.extend(["--append-system-prompt".into(), prompt.join("\n\n")]);
    args.extend(["--permission-mode".into(), permission_flag(spec.permission_mode).into()]);
    args.extend(["--model".into(), spec.model.clone()]);
    if let Some(effort) = spec.options.get("effort") {
        args.extend(["--effort".into(), effort.clone()]);
    }
    match &spec.resume {
        Some(session) => {
            args.extend(["--resume".into(), session.clone()]);
            // The fork under the id Kapelle picks, as a new session is.
            if spec.fork {
                args.extend(["--fork-session".into(), "--session-id".into(), spec.new_session.to_string()]);
            }
        }
        None => args.extend(["--session-id".into(), spec.new_session.to_string()]),
    }
    args
}

/// More environment for a session's process, `users_timeout` the user's own
/// `MCP_TOOL_TIMEOUT` if they set one. A call of a `kapelle` tool may wait on
/// the other machine for as long as a foreground command runs, or for a task
/// for up to 30 minutes (`task_wait`), and Read's cut there is an estimate of
/// tokens that can pass Claude Code's own limit for MCP output.
fn session_env(spec: &SessionSpec, users_timeout: Option<&str>) -> Vec<(&'static str, String)> {
    let mut env = Vec::new();
    if spec.bridge.is_some() {
        env.push(("MCP_TOOL_TIMEOUT", tool_timeout(users_timeout)));
    }
    if spec.remote.is_some() {
        env.push(("MAX_MCP_OUTPUT_TOKENS", "100000".to_string()));
    }
    env
}

/// The `MCP_TOOL_TIMEOUT` of a session with the `kapelle` server: an hour, or
/// the user's own if it is a longer number of milliseconds.
fn tool_timeout(users: Option<&str>) -> String {
    const HOUR: u64 = 3_600_000;
    let users = users.and_then(|users| users.trim().parse::<u64>().ok());
    users.map_or(HOUR, |users| users.max(HOUR)).to_string()
}

impl Adapter for ClaudeAdapter {
    fn provider(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        "Claude"
    }

    fn permission_modes(&self) -> Vec<PermissionMode> {
        vec![PermissionMode::FullAccess, PermissionMode::AcceptEdits, PermissionMode::Ask]
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        let mut command = self.command();
        let users_timeout = std::env::var("MCP_TOOL_TIMEOUT").ok();
        command.args(session_args(&spec)).envs(session_env(&spec, users_timeout.as_deref())).current_dir(&spec.cwd);
        let child = command.spawn().map_err(|err| self.start_error(err))?;
        let (commands, receiver) = unbounded_channel();
        tokio::spawn(run(child, receiver, events, Translator::new(spec.resume.is_some()), self.graces));
        Ok(SessionHandle::new(commands))
    }

    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)> {
        let adapter = self.clone();
        Box::pin(async move { oneoff::describe(&adapter).await })
    }

    fn commands(&self, cwd: PathBuf) -> Reply<Vec<SlashCommand>> {
        let adapter = self.clone();
        Box::pin(async move { oneoff::commands(&adapter, &cwd).await })
    }

    fn generate_text(&self, request: TextRequest) -> Reply<String> {
        let adapter = self.clone();
        Box::pin(async move { oneoff::generate_text(&adapter, request).await })
    }
}

/// The steps of ending a process that was asked to: stdin is closed
/// first, then SIGTERM, then SIGKILL.
enum Closing {
    No,
    Closed { term_at: Instant },
    Terminated { kill_at: Instant },
    Killed,
}

/// A session's life: lines out of the process become events, commands
/// become lines into it, until its stdout ends.
async fn run(
    mut child: Child,
    mut commands: UnboundedReceiver<SessionCommand>,
    events: UnboundedSender<AgentEvent>,
    mut translator: Translator,
    graces: Graces,
) {
    let mut stdin = child.stdin.take();
    let mut lines = BufReader::new(child.stdout.take().expect("stdout is piped")).lines();
    let stderr = tokio::spawn(last_lines(child.stderr.take().expect("stderr is piped")));
    write(&mut stdin, &wire::initialize_line()).await;

    // When a stop that was asked for must have ended the turn.
    let mut stop_by: Option<Instant> = None;
    let mut closing = Closing::No;
    let mut listening = true;
    loop {
        let deadline = match (&closing, stop_by) {
            (Closing::Closed { term_at }, _) => Some(*term_at),
            (Closing::Terminated { kill_at }, _) => Some(*kill_at),
            (Closing::No, Some(stop_by)) => Some(stop_by),
            _ => None,
        };
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    for event in translator.feed(&line) {
                        if matches!(event, AgentEvent::TurnFinished { .. }) {
                            stop_by = None;
                        }
                        let _ = events.send(event);
                    }
                }
                // The process closed its stdout: it is ending, or gone.
                _ => break,
            },
            command = commands.recv(), if listening => match command {
                Some(SessionCommand::User { text, images }) => write(&mut stdin, &wire::user_line(&text, &images)).await,
                Some(SessionCommand::Stop) => {
                    write(&mut stdin, &wire::interrupt_line()).await;
                    translator.interrupt_sent();
                    stop_by = Some(Instant::now() + graces.stop);
                }
                Some(SessionCommand::Answer { request, answer }) => {
                    if let Some(line) = translator.reply(&request, &answer) {
                        write(&mut stdin, &line).await;
                    }
                }
                Some(SessionCommand::Close) | None => {
                    listening = false;
                    stdin = None;
                    closing = Closing::Closed { term_at: Instant::now() + graces.close };
                }
            },
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => match closing {
                // The stop was ignored.
                Closing::No => {
                    stop_by = None;
                    stdin = None;
                    closing = Closing::Closed { term_at: Instant::now() + graces.close };
                }
                Closing::Closed { .. } => {
                    terminate(&child);
                    closing = Closing::Terminated { kill_at: Instant::now() + graces.close };
                }
                Closing::Terminated { .. } | Closing::Killed => {
                    let _ = child.start_kill();
                    closing = Closing::Killed;
                }
            },
        }
    }
    drop(stdin);
    let status = match tokio::time::timeout(graces.close, child.wait()).await {
        Ok(status) => status.ok(),
        Err(_) => {
            let _ = child.start_kill();
            child.wait().await.ok()
        }
    };
    let mut detail = stderr.await.unwrap_or_default();
    if detail.is_empty()
        && let Some(status) = status
        && !status.success()
        && matches!(closing, Closing::No)
    {
        detail = status.to_string();
    }
    let _ = events.send(AgentEvent::Exited { detail });
}

/// One line into the process. A pipe that is gone is not an error here:
/// the end of stdout says so soon enough.
async fn write(stdin: &mut Option<ChildStdin>, line: &str) {
    if let Some(pipe) = stdin {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        if pipe.write_all(&bytes).await.is_err() || pipe.flush().await.is_err() {
            *stdin = None;
        }
    }
}

fn terminate(child: &Child) {
    if let Some(pid) = child.id() {
        // SAFETY: a signal to a process we started and haven't waited for
        // yet, so the id is still ours.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
}

/// The last few lines of a stream, read to its end.
async fn last_lines(stream: impl tokio::io::AsyncRead + Unpin) -> String {
    let mut lines = BufReader::new(stream).lines();
    let mut last = VecDeque::with_capacity(STDERR_LINES);
    while let Ok(Some(line)) = lines.next_line().await {
        if last.len() == STDERR_LINES {
            last.pop_front();
        }
        last.push_back(line);
    }
    Vec::from(last).join("\n")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;
    use crate::agent::{Bridge, TASKS_PROMPT, UsageForAgents, remote};
    use crate::model::Id;
    use crate::machine::wire::InstructionFile;
    use crate::machine::status::MachineStatus;

    fn spec(resume: Option<&str>, fork: bool) -> SessionSpec {
        SessionSpec {
            cwd: "/w".into(),
            model: "m".into(),
            options: BTreeMap::new(),
            permission_mode: PermissionMode::FullAccess,
            resume: resume.map(String::from),
            fork,
            new_session: Id::new(),
            remote: None,
            usage: None,
            bridge: None,
            tasks: false,
            read_dirs: Vec::new(),
        }
    }

    /// What follows `flag`.
    fn value_of<'a>(args: &'a [String], flag: &str) -> &'a str {
        let at = args.iter().position(|arg| arg == flag).unwrap_or_else(|| panic!("no {flag} in {args:?}"));
        &args[at + 1]
    }

    #[test]
    fn pc_session_args() {
        let status = |gpus: &[&str]| MachineStatus {
            kapelle: "0.4.2".into(),
            os: "Fedora Linux 43".into(),
            cpus: 16,
            lingering: true,
            gpus: gpus.iter().map(|gpu| gpu.to_string()).collect(),
            waypipe: None,
            screen: None,
            screen_missing: Vec::new(),
        };
        let first = "You are working on the machine `rtx` (Fedora Linux 43, RTX 4090, RTX 3060, 16 CPUs), in the folder `/home/u/work`. \
Your file and shell tools are the `kapelle` tools (Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs and Screenshot); every path they take is on that machine. This computer's folder is a stand-in; don't use it. Apps with a window that your commands start there open on the project's invisible screen on that machine; Screenshot shows it to you.";
        let files = [
            InstructionFile { path: "/home/u/CLAUDE.md".into(), text: "Be brief.".into() },
            InstructionFile { path: "/home/u/work/CLAUDE.md".into(), text: "Use tabs.\n".into() },
        ];
        let prompt = remote::prompt("rtx", "/home/u/work", Some(&status(&["RTX 4090", "RTX 3060"])), &files);
        assert_eq!(
            prompt,
            format!(
                "{first}\n\nThe project's instructions, from that machine:\n\nContents of /home/u/CLAUDE.md:\n\nBe brief.\n\n\
Contents of /home/u/work/CLAUDE.md:\n\nUse tabs.\n"
            )
        );
        // No GPU, no instructions.
        assert_eq!(
            remote::prompt("rtx", "/w", Some(&status(&[])), &[]),
            "You are working on the machine `rtx` (Fedora Linux 43, no GPU found, 16 CPUs), in the folder `/w`. \
Your file and shell tools are the `kapelle` tools (Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs and Screenshot); every path they take is on that machine. This computer's folder is a stand-in; don't use it. Apps with a window that your commands start there open on the project's invisible screen on that machine; Screenshot shows it to you."
        );
        // What the machine is, not known: the parenthesis is left out.
        let plain = "You are working on the machine `rtx`, in the folder `/w`. \
Your file and shell tools are the `kapelle` tools (Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs and Screenshot); every path they take is on that machine. This computer's folder is a stand-in; don't use it. Apps with a window that your commands start there open on the project's invisible screen on that machine; Screenshot shows it to you.";
        assert_eq!(remote::prompt("rtx", "/w", None, &[]), plain);
        // A machine without an invisible screen: windows open on its desktop.
        let no_screen = MachineStatus { screen: Some(false), screen_missing: vec!["kwin_wayland".into()], ..status(&[]) };
        assert!(remote::prompt("rtx", "/w", Some(&no_screen), &[]).ends_with(
            "don't use it. There is no invisible screen on that machine: an app with a window opens on its own desktop, if someone is logged in there, and Screenshot shows that desktop."
        ));
        assert_eq!(
            remote::fallback_prompt("rtx", "/w", "it didn't answer in time"),
            format!(
                "{plain}\n\nThe project's instructions (its CLAUDE.md files) couldn't be read from `rtx`: it didn't answer in time. \
Read them with the `kapelle` Read tool before starting."
            )
        );

        let pc = SessionSpec { remote: Some(remote::session(prompt.clone(), String::new())), bridge: Some(bridge()), ..spec(None, false) };
        let args = session_args(&pc);
        assert_eq!(
            value_of(&args, "--tools"),
            "Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,\
ToolSearch,WebFetch,WebSearch,RemoteTrigger"
        );
        let config: serde_json::Value = serde_json::from_str(value_of(&args, "--mcp-config")).unwrap();
        assert_eq!(
            config,
            serde_json::json!({"mcpServers": {"kapelle": {
                "type": "stdio",
                "command": "/usr/bin/kapelle",
                "args": ["--mcp-bridge", "/run/user/1000/kapelle/default/mcp.sock", "t0k3n"],
            }}})
        );
        // One prompt: Kapelle's, then the machine's.
        assert_eq!(args.iter().filter(|arg| *arg == "--append-system-prompt").count(), 1);
        assert_eq!(value_of(&args, "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\n{prompt}"));
        // The user's own MCP servers stay.
        assert!(!args.iter().any(|arg| arg == "--strict-mcp-config"), "{args:?}");
        assert_eq!(session_env(&pc, None), [("MCP_TOOL_TIMEOUT", "3600000".to_string()), ("MAX_MCP_OUTPUT_TOKENS", "100000".to_string())]);

        // A session on this computer is started as before.
        let local = spec(None, false);
        let expected: Vec<String> = STREAMING
            .iter()
            .copied()
            .chain(["--append-system-prompt", KAPELLE_PROMPT, "--permission-mode", "bypassPermissions", "--model", "m", "--effort", "high"])
            .chain(["--session-id", &local.new_session.to_string()])
            .map(String::from)
            .collect();
        let local = SessionSpec { options: [("effort".to_string(), "high".to_string())].into(), ..local };
        assert_eq!(session_args(&local), expected);
        assert!(session_env(&local, None).is_empty());
    }

    #[test]
    fn folders_to_read_are_allowed_to_read_but_not_elsewhere() {
        let dirs = vec![PathBuf::from("/data/attached"), PathBuf::from("/other")];
        let args = session_args(&SessionSpec { read_dirs: dirs.clone(), ..spec(None, false) });
        let settings: serde_json::Value = serde_json::from_str(value_of(&args, "--settings")).unwrap();
        assert_eq!(settings, serde_json::json!({"permissions": {"allow": ["Read(//data/attached/**)", "Read(//other/**)"]}}));
        // With the hooks.
        let args = session_args(&SessionSpec { read_dirs: dirs.clone(), usage: Some(usage()), ..spec(None, false) });
        let settings: serde_json::Value = serde_json::from_str(value_of(&args, "--settings")).unwrap();
        assert!(settings["hooks"]["PostToolUse"].is_array() && settings["permissions"]["allow"][0] == "Read(//data/attached/**)", "{settings}");
        let pc = SessionSpec { read_dirs: dirs, remote: Some(remote::session("Elsewhere.".into(), String::new())), ..spec(None, false) };
        assert!(!session_args(&pc).iter().any(|arg| arg == "--settings"));
    }

    fn usage() -> UsageForAgents {
        UsageForAgents { hook: "'/usr/bin/kapelle' --usage-hook".into(), file: "/run/user/1000/claude-usage/usage.json".into() }
    }

    #[test]
    fn a_local_session_gets_the_hook_and_the_line() {
        let args = session_args(&SessionSpec { usage: Some(usage()), ..spec(None, false) });
        let settings: serde_json::Value = serde_json::from_str(value_of(&args, "--settings")).unwrap();
        let hook = serde_json::json!({"type": "command", "command": "'/usr/bin/kapelle' --usage-hook", "timeout": 10});
        assert_eq!(settings, serde_json::json!({"hooks": {
            "PostToolUse": [{"matcher": "*", "hooks": [hook.clone()]}],
            "UserPromptSubmit": [{"hooks": [hook]}],
        }}));
        let line = usage_line(Path::new("/run/user/1000/claude-usage/usage.json"), true);
        assert_eq!(value_of(&args, "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\n{line}"));
        assert_eq!(
            line,
            "Your Claude plan's usage (the 5-hour and weekly limits) is kept in `/run/user/1000/claude-usage/usage.json`, as Anthropic's usage \
endpoint answered it; read it if the user asks about usage or limits. There is no need to check it otherwise: Kapelle tells you when a limit is near."
        );
    }

    #[test]
    fn a_session_elsewhere_gets_the_hook_not_the_line() {
        let args = session_args(&SessionSpec { usage: Some(usage()), remote: Some(remote::session("Elsewhere.".into(), String::new())), ..spec(None, false) });
        assert!(value_of(&args, "--settings").contains("--usage-hook"));
        assert_eq!(value_of(&args, "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\nElsewhere."));
    }

    fn bridge() -> Bridge {
        Bridge::new(Path::new("/usr/bin/kapelle"), Path::new("/run/user/1000/kapelle/default/mcp.sock"), "t0k3n")
    }

    #[test]
    fn a_session_with_the_bridge_gets_the_note_hook_after_every_call() {
        let notes = serde_json::json!({"type": "command", "command": "'/usr/bin/kapelle' --note-hook '/run/user/1000/kapelle/default/mcp.sock' 't0k3n'", "timeout": 10});
        let args = session_args(&SessionSpec { bridge: Some(bridge()), ..spec(None, false) });
        let settings: serde_json::Value = serde_json::from_str(value_of(&args, "--settings")).unwrap();
        assert_eq!(settings, serde_json::json!({"hooks": {
            "PostToolUse": [{"matcher": "*", "hooks": [notes.clone()]}],
            "PostToolUseFailure": [{"matcher": "*", "hooks": [notes.clone()]}],
        }}));
        // With the usage hook, in the same settings.
        let args = session_args(&SessionSpec { bridge: Some(bridge()), usage: Some(usage()), ..spec(None, false) });
        let settings: serde_json::Value = serde_json::from_str(value_of(&args, "--settings")).unwrap();
        let usage = serde_json::json!({"type": "command", "command": "'/usr/bin/kapelle' --usage-hook", "timeout": 10});
        assert_eq!(settings, serde_json::json!({"hooks": {
            "PostToolUse": [{"matcher": "*", "hooks": [usage.clone(), notes.clone()]}],
            "PostToolUseFailure": [{"matcher": "*", "hooks": [notes]}],
            "UserPromptSubmit": [{"hooks": [usage]}],
        }}));
        assert_eq!(args.iter().filter(|arg| *arg == "--settings").count(), 1);
        // Without either, none.
        assert!(!session_args(&spec(None, false)).iter().any(|arg| arg == "--settings"));
    }

    #[test]
    fn the_note_hook_is_quoted_for_the_shell() {
        let bridge = Bridge::new(Path::new("/opt/it's/kapelle"), Path::new("/run/a b/mcp.sock"), "t0k3n");
        assert_eq!(bridge.note_hook(), r"'/opt/it'\''s/kapelle' --note-hook '/run/a b/mcp.sock' 't0k3n'");
    }

    #[test]
    fn a_session_with_the_bridge_is_given_the_kapelle_server() {
        let args = session_args(&SessionSpec { bridge: Some(bridge()), tasks: true, ..spec(None, false) });
        let config: serde_json::Value = serde_json::from_str(value_of(&args, "--mcp-config")).unwrap();
        assert_eq!(
            config,
            serde_json::json!({"mcpServers": {"kapelle": {
                "type": "stdio",
                "command": "/usr/bin/kapelle",
                "args": ["--mcp-bridge", "/run/user/1000/kapelle/default/mcp.sock", "t0k3n"],
            }}})
        );
        assert_eq!(value_of(&args, "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\n{TASKS_PROMPT}"));
        // Its own tools are all there, and the user's MCP servers stay.
        assert!(!args.iter().any(|arg| arg == "--tools" || arg == "--strict-mcp-config"), "{args:?}");
        // A task_wait may wait 30 minutes.
        assert_eq!(session_env(&SessionSpec { bridge: Some(bridge()), ..spec(None, false) }, None), [("MCP_TOOL_TIMEOUT", "3600000".to_string())]);
    }

    #[test]
    fn the_users_tool_timeout_stays_if_it_is_longer() {
        assert_eq!(tool_timeout(None), "3600000");
        assert_eq!(tool_timeout(Some("7200000")), "7200000");
        // Shorter, or not a number of milliseconds: an hour.
        for users in ["60000", "", "an hour", "-1", "1.5"] {
            assert_eq!(tool_timeout(Some(users)), "3600000", "{users}");
        }
        let with_bridge = SessionSpec { bridge: Some(bridge()), ..spec(None, false) };
        assert_eq!(session_env(&with_bridge, Some(" 7200000 ")), [("MCP_TOOL_TIMEOUT", "7200000".to_string())]);
    }

    #[test]
    fn the_task_tools_are_said_last() {
        let args = session_args(&SessionSpec { bridge: Some(bridge()), tasks: true, usage: Some(usage()), ..spec(None, false) });
        let line = usage_line(Path::new("/run/user/1000/claude-usage/usage.json"), true);
        assert_eq!(value_of(&args, "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\n{line}\n\n{TASKS_PROMPT}"));
        let remote = SessionSpec { bridge: Some(bridge()), tasks: true, remote: Some(remote::session("Elsewhere.".into(), String::new())), ..spec(None, false) };
        assert_eq!(value_of(&session_args(&remote), "--append-system-prompt"), format!("{KAPELLE_PROMPT}\n\nElsewhere.\n\n{TASKS_PROMPT}"));
        // Not offered them, it isn't told of them.
        let task = session_args(&SessionSpec { bridge: Some(bridge()), ..spec(None, false) });
        assert_eq!(value_of(&task, "--append-system-prompt"), KAPELLE_PROMPT);
    }

    #[test]
    fn without_the_bridge_there_is_no_server() {
        assert!(!session_args(&spec(None, false)).iter().any(|arg| arg == "--mcp-config"));
    }

    #[test]
    fn without_usage_there_is_no_hook() {
        assert!(!session_args(&spec(None, false)).iter().any(|arg| arg == "--settings"));
    }

    #[test]
    fn a_fork_resumes_under_a_new_id() {
        let spec_forked = spec(Some("abc"), true);
        let forked = session_args(&spec_forked);
        let at = forked.iter().position(|arg| arg == "--resume").unwrap();
        assert_eq!(forked[at + 1], "abc");
        assert!(forked.contains(&"--fork-session".to_string()));
        // The fork's id is Kapelle's to choose.
        let at = forked.iter().position(|arg| arg == "--session-id").expect("an id for the fork");
        assert_eq!(forked[at + 1], spec_forked.new_session.to_string());
        let resumed = session_args(&spec(Some("abc"), false));
        assert!(!resumed.contains(&"--fork-session".to_string()) && !resumed.contains(&"--session-id".to_string()));
        let fresh = session_args(&spec(None, true));
        assert!(!fresh.contains(&"--fork-session".to_string()) && fresh.contains(&"--session-id".to_string()));
    }
}
