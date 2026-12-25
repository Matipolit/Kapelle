//! What Kapelle asks of an agent tool, whichever it is, and what it hears
//! back. The rest of Kapelle sees only this; a provider's own protocol
//! stays inside its module.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::shell::quoted;
use crate::model::{Id, ItemBody, ModelInfo, PastedImage, PermissionMode, SlashCommand};

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod prompt;
pub mod machine;
pub mod rpc;

/// What a session is started with.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionSpec {
    /// The project's folder.
    pub cwd: PathBuf,
    pub model: String,
    /// The model's options as picked: `effort` → `high`.
    pub options: BTreeMap<String, String>,
    pub permission_mode: PermissionMode,
    /// The provider's name for a conversation to carry on.
    pub resume: Option<String>,
    /// Resume `resume` under a new name, leaving the original as it is.
    pub fork: bool,
    /// The name a new conversation, or a fork, gets, where the provider lets
    /// us pick.
    pub new_session: Id,
    /// The project is on another machine: `cwd` is a stand-in, and the
    /// tools are Kapelle's, run there.
    pub remote: Option<MachineSession>,
    /// The plan's usage, when Kapelle keeps it: how the agent is told of it.
    pub usage: Option<UsageForAgents>,
    /// The `kapelle` MCP server, for a session offered any of its tools.
    pub bridge: Option<Bridge>,
    /// It is offered the task tools: its prompt says so.
    pub tasks: bool,
    /// Folders besides `cwd` whose files it may read without asking: where the files attached
    /// to messages are kept. Only for a project here; an agent that asks to read outside its
    /// folder takes them.
    pub read_dirs: Vec<PathBuf>,
    /// It asks before each edit of a file, whatever its permission mode (`Adapter::reviews_edits`).
    pub review: bool,
    /// With `review`: a folder of Kapelle's own for this session, for an agent that needs one to
    /// have its edits reviewed (Antigravity, for its hook).
    pub review_dir: Option<PathBuf>,
}

impl SessionSpec {
    /// A new conversation of `model` in `cwd`, in Full access, with nothing else.
    pub fn new(cwd: &Path, model: &str) -> SessionSpec {
        SessionSpec {
            cwd: cwd.to_path_buf(),
            model: model.into(),
            options: BTreeMap::new(),
            permission_mode: PermissionMode::FullAccess,
            resume: None,
            fork: false,
            new_session: Id::new(),
            remote: None,
            usage: None,
            bridge: None,
            tasks: false,
            read_dirs: Vec::new(),
            review: false,
            review_dir: None,
        }
    }
}

/// The `kapelle` MCP server, for the agent to start as a stdio server named `kapelle`.
#[derive(Clone, Debug, PartialEq)]
pub struct Bridge {
    pub program: PathBuf,
    /// `--mcp-bridge <socket> <token>`.
    pub args: Vec<String>,
}

impl Bridge {
    /// `program --mcp-bridge <socket> <token>`: it reaches Kapelle's MCP server on `socket` as the
    /// session with `token`.
    pub fn new(program: &Path, socket: &Path, token: &str) -> Bridge {
        Bridge { program: program.to_path_buf(), args: vec!["--mcp-bridge".into(), socket.to_string_lossy().into_owned(), token.into()] }
    }

    /// The shell command of the session's hook that takes the notes waiting for its agent:
    /// `program --note-hook <socket> <token>`, each quoted for the shell.
    pub fn note_hook(&self) -> String {
        self.hook("--note-hook")
    }

    /// The shell command of the session's hook that has the user review an edit:
    /// `program --review-hook <socket> <token>`.
    pub fn review_hook(&self) -> String {
        self.hook("--review-hook")
    }

    fn hook(&self, mode: &str) -> String {
        let (socket, token) = (self.args.get(1).map_or("", String::as_str), self.args.get(2).map_or("", String::as_str));
        format!("{} {mode} {} {}", quoted(&self.program.to_string_lossy()), quoted(socket), quoted(token))
    }
}

/// Whether `name`, as an agent reports a tool (`mcp__kapelle__agents`, or the bare name), is one of
/// the `kapelle` server's task tools, or its `request_secret`.
pub fn is_task_tool(name: &str) -> bool {
    crate::mcp::is_task_tool(name.strip_prefix(machine::TOOL_PREFIX).unwrap_or(name))
}

/// Whether `name` is one of the `kapelle` server's task tools, or its `request_secret`, as Claude
/// reports them, by their full name (`mcp__kapelle__agents`): a bare `agents` may be another
/// server's.
pub fn is_kapelle_task_tool(name: &str) -> bool {
    name.strip_prefix(machine::TOOL_PREFIX).is_some_and(crate::mcp::is_task_tool)
}

/// How an agent learns of the plan's usage: a hook that tells it when a limit is near (Claude's),
/// and the file it can read when asked.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageForAgents {
    /// The hook's shell command: `kapelle --usage-hook`.
    pub hook: String,
    /// The shared reading: `usage.json`.
    pub file: PathBuf,
}

/// How a session of a project on another machine is started: see `remote`.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineSession {
    /// The agent's own tools it keeps, comma-separated: those that don't
    /// touch files or run commands.
    pub tools: String,
    /// Said after Kapelle's own prompt: where it works, and the project's
    /// instructions.
    pub prompt: String,
    /// The shell command of the hook that keeps the agent's own tools off the stand-in, for an
    /// agent whose own tools only a hook keeps off (Antigravity's `PreToolUse`): `'kapelle' --agy-hook`.
    pub hook: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TurnOutcome {
    Completed,
    /// Ended because we asked.
    Stopped,
    Failed(String),
}

/// Items are named by `key`, the provider's own name for them; a session's
/// keys never repeat.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    SessionStarted { session: String },
    /// The agent began a turn: ours, or one of its own after background work.
    TurnStarted,
    ItemStarted { key: String, parent: Option<String>, body: ItemBody },
    /// The agent asks whether a tool may run: an `Approval` item, started as `ItemStarted` is
    /// (under `parent`, the subagent's call, when a subagent asks), and the tool's input as the
    /// agent gave it. `call`: that call's name, if the agent said it. `guarded`: it asks whatever
    /// its permission mode, or because only the user can answer.
    ApprovalAsked { key: String, parent: Option<String>, body: ItemBody, input: Value, call: Option<String>, guarded: bool },
    /// More text for a streaming message or reasoning.
    TextDelta { key: String, delta: String },
    ItemUpdated { key: String, body: ItemBody },
    /// What the agent runs in the background now; empty when nothing.
    Tasks { tasks: Vec<AgentTask> },
    /// How much of the model's context the conversation fills.
    Context { used: u64, window: u64 },
    /// The commands the agent takes in this session's folder.
    Commands { commands: Vec<SlashCommand> },
    TurnFinished { outcome: TurnOutcome },
    /// It won't ask before each edit, for `message`: `SessionSpec::review` or
    /// `SessionCommand::Review` came to nothing.
    ReviewRefused { message: String },
    /// The conversation asked for with `resume` isn't there any more.
    SessionMissing,
    /// The session couldn't begin, for `reason`, which says all of it; an `Exited` follows.
    NotStarted { reason: String },
    /// The process is gone; always the last event.
    Exited { detail: String },
}

/// Background work as the agent describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentTask {
    pub id: String,
    /// A subagent rather than a command.
    pub subagent: bool,
    /// A subagent's type; may be empty.
    pub agent: String,
    pub description: String,
    /// The key of the tool call that started it, when known.
    pub key: Option<String>,
    /// The tool it used last; empty until it used one.
    pub last_tool: String,
}

/// The user's answer to a question or an approval.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// By question text: the labels chosen, or one free text.
    Questions(BTreeMap<String, Vec<String>>),
    Allow,
    /// Allowed, with this input instead of the agent's own.
    Change(Value),
    Deny { message: String },
}

/// How long a call of a `kapelle` tool may take where the user may be asked about it first, in
/// seconds: they may be away for days. No longer: Claude Code counts it in milliseconds on a timer
/// that holds 31 bits.
pub const USER_WAIT_SECONDS: u64 = 24 * 24 * 60 * 60;

/// A tool's output is kept up to here; the rest is cut.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// What a running session can be told.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionCommand {
    /// The user's next message, with the images that go with it: a turn.
    User { text: String, images: Vec<PastedImage> },
    /// End the turn that is running.
    Stop,
    Answer { request: String, answer: Answer },
    /// Ask before each edit of a file from now on, or as its permission mode has it again.
    Review(bool),
    /// End the session; its conversation can be resumed later.
    Close,
}

/// A running session. Dropping it closes the session.
pub struct SessionHandle {
    commands: UnboundedSender<SessionCommand>,
}

impl SessionHandle {
    pub fn new(commands: UnboundedSender<SessionCommand>) -> SessionHandle {
        SessionHandle { commands }
    }

    /// After the process is gone this does nothing.
    pub fn send(&self, command: SessionCommand) {
        let _ = self.commands.send(command);
    }
}

/// A one-off piece of text from a model, outside any conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRequest {
    pub model: String,
    pub instructions: String,
    pub input: String,
}

/// Why an agent couldn't do what was asked, in words for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentError(pub String);

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AgentError {}

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, AgentError>> + Send>>;

/// How long a session gets to do as told before it is made to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Graces {
    /// After a stop is asked for, until the turn must have ended.
    pub stop: Duration,
    /// After stdin is closed, until SIGTERM; and from there until SIGKILL.
    pub close: Duration,
}

impl Default for Graces {
    fn default() -> Graces {
        Graces { stop: Duration::from_secs(5), close: Duration::from_secs(5) }
    }
}

/// From when on an agent asks before its edits, once it is told to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStarts {
    NextEdit,
    /// Its next turn: the one that runs goes on as it began.
    NextTurn,
    /// Its next session, which carries the conversation on.
    NextSession,
}

/// One agent tool.
pub trait Adapter: Send + Sync {
    /// What threads and model choices call it: `claude`.
    fn provider(&self) -> &'static str;
    /// What people call it: `Claude`.
    fn name(&self) -> &'static str;
    fn permission_modes(&self) -> Vec<PermissionMode>;
    /// Whether it asks the user about its `kapelle` tool calls itself, in its permission mode. One
    /// that doesn't is asked about by Kapelle, which holds each call until the user answers.
    fn asks_about_tools(&self) -> bool {
        true
    }
    /// Whether its edits of files can wait for the user, who may change them.
    fn reviews_edits(&self) -> bool {
        false
    }
    fn review_starts(&self) -> ReviewStarts {
        ReviewStarts::NextEdit
    }
    /// The longest message, in bytes, it is given whole, for one that cuts the end off a longer
    /// one; `None`: it takes any Kapelle sends.
    fn message_bytes(&self) -> Option<usize> {
        None
    }
    /// Starts a session's process. Must be called inside a tokio runtime.
    /// Whatever happens after, `events` ends with exactly one `Exited`.
    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError>;
    /// The account in use and the models on offer.
    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)>;
    /// The commands the agent takes in a folder.
    fn commands(&self, cwd: PathBuf) -> Reply<Vec<SlashCommand>>;
    fn generate_text(&self, request: TextRequest) -> Reply<String>;
    /// The agent's own usage limits, as it last said them, for those that say them.
    fn limits(&self) -> Option<tokio::sync::watch::Receiver<Vec<crate::usage::Limit>>> {
        None
    }
    /// Fetches the agent's own usage limits on demand (e.g. `agy usage --json`).
    fn fetch_limits(&self) -> Option<Reply<Vec<crate::usage::Limit>>> {
        None
    }
}

/// What an approval says the tool wants to do: all of it, since it is what
/// the user says yes or no to. A command in full; for anything else what
/// it is called with.
pub(crate) fn approval_summary(name: &str, input: &Value) -> String {
    let all = match (name.strip_prefix(machine::TOOL_PREFIX).unwrap_or(name), input["command"].as_str()) {
        ("Bash", Some(command)) => command.to_string(),
        ("ScreenInput", _) => crate::machine::tools::screen_input::steps(input, false).join("\n"),
        _ => serde_json::to_string_pretty(input).unwrap_or_default(),
    };
    cut(all, MAX_APPROVAL_BYTES)
}

/// An approval shows this much of what it is about.
const MAX_APPROVAL_BYTES: usize = 8 * 1024;

/// Keeps at most `max` bytes of a text, and says so.
pub(crate) fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (truncated)");
    }
    text
}

/// Why `program` couldn't be started, in words for the user.
pub(crate) fn start_error(program: &Path, err: std::io::Error) -> AgentError {
    let shown = program.display();
    AgentError(match err.kind() {
        std::io::ErrorKind::NotFound if program.components().count() == 1 => format!("Kapelle looked for `{shown}` on PATH and didn't find it."),
        std::io::ErrorKind::NotFound => format!("Kapelle looked for `{shown}` and didn't find it."),
        _ => format!("`{shown}` couldn't be started: {err}"),
    })
}

/// `folder`, made first if it isn't there: an adapter's scratch folder.
pub(crate) fn made(folder: &Path) -> std::io::Result<&Path> {
    std::fs::create_dir_all(folder)?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_tools_by_any_name() {
        for tool in ["agents", "delegate_task", "task_status", "task_wait", "task_cancel", "request_secret"] {
            assert!(is_task_tool(tool) && is_task_tool(&format!("mcp__kapelle__{tool}")), "{tool}");
        }
        for tool in ["mcp__kapelle__Read", "Read", "mcp__other__agents", "Task", ""] {
            assert!(!is_task_tool(tool), "{tool}");
        }
    }

    #[test]
    fn kapelles_task_tools_by_their_full_name_only() {
        for tool in ["agents", "delegate_task", "task_status", "task_wait", "task_cancel", "request_secret"] {
            assert!(is_kapelle_task_tool(&format!("mcp__kapelle__{tool}")) && !is_kapelle_task_tool(tool), "{tool}");
        }
        for tool in ["mcp__kapelle__Read", "mcp__other__agents", ""] {
            assert!(!is_kapelle_task_tool(tool), "{tool}");
        }
    }
}
