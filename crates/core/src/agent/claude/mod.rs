//! Claude Code, run as a child process in its streaming JSON mode: one
//! process per session, kept for as long as the session lives.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use crate::agent::{
    Adapter, AgentError, AgentEvent, Graces, Reply, SessionCommand, SessionHandle, SessionSpec, TextRequest,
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

    /// The program with its three pipes, not started yet.
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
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
when you put them in your reply as Markdown images with their file path, e.g. `![what it shows](/path/to/file.png)`.";

fn session_args(spec: &SessionSpec) -> Vec<String> {
    let mut args: Vec<String> = STREAMING.iter().map(|arg| arg.to_string()).collect();
    args.extend(["--append-system-prompt".into(), KAPELLE_PROMPT.into()]);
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
        command.args(session_args(&spec)).current_dir(&spec.cwd);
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

    use super::*;
    use crate::model::Id;

    fn spec(resume: Option<&str>, fork: bool) -> SessionSpec {
        SessionSpec {
            cwd: "/w".into(),
            model: "m".into(),
            options: BTreeMap::new(),
            permission_mode: PermissionMode::FullAccess,
            resume: resume.map(String::from),
            fork,
            new_session: Id::new(),
        }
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
