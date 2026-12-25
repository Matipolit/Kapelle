//! What Kapelle keeps: projects, threads and the items of a conversation,
//! in a form no provider owns. Everything here can be written as JSON,
//! because the window, and later a remote Kapelle, gets it that way.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Milliseconds since the Unix epoch.
pub type Ts = i64;

const DAY_MS: i64 = 86_400_000;
/// A thread's first title is cut to this many characters.
pub const TITLE_CHARS: usize = 60;

/// Unique everywhere, so that threads from several machines can share a
/// sidebar one day.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(transparent)]
pub struct Id(pub Uuid);

impl Id {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Id {
        Id(Uuid::new_v4())
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for Id {
    type Err = uuid::Error;

    fn from_str(s: &str) -> Result<Id, uuid::Error> {
        Uuid::parse_str(s).map(Id)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    /// The agent asks for nothing.
    FullAccess,
    /// File edits go through; the rest asks.
    AcceptEdits,
    /// Everything that can ask, asks.
    Ask,
}

/// A provider's model with the options picked for it (`effort` → `high`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
    pub options: BTreeMap<String, String>,
}

/// A folder the agents work in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: Id,
    /// The installation it lives on.
    pub machine: Id,
    pub title: String,
    pub path: PathBuf,
    pub created_at: Ts,
    pub last_used_at: Ts,
    /// Its tile's colour, one of `PROJECT_COLORS`; given when it is added.
    #[serde(default)]
    pub color: Option<u8>,
    /// Kept by Kapelle for chats with no project; can't be renamed or removed.
    #[serde(default)]
    pub scratch: bool,
    /// The profile it is in (`profiles::of_project`); `None`: the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Id>,
    /// "Open its programs on an invisible screen": its folder is here, and it
    /// runs through this computer's own machine service, with jobs, that
    /// screen and Screenshot, as a project whose folder is elsewhere does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen: bool,
}

impl Project {
    /// Whether it lives on another machine than `local`, this one: its
    /// folder is there, not here.
    pub fn is_remote(&self, local: Id) -> bool {
        self.machine != local
    }

    /// Whether its commands and files go through a machine service: that of
    /// the machine it lives on, or this one's own (`screen`).
    pub fn through_machine(&self, local: Id) -> bool {
        self.is_remote(local) || self.screen
    }
}

/// How many colours a project's tile can have.
pub const PROJECT_COLORS: u8 = 8;

/// The colour a new project gets: the one fewest projects have, the first
/// such in order.
pub fn next_project_color<'a>(projects: impl IntoIterator<Item = &'a Project>) -> u8 {
    let mut used = [0usize; PROJECT_COLORS as usize];
    for project in projects {
        if let Some(color) = project.color.filter(|color| *color < PROJECT_COLORS) {
            used[color as usize] += 1;
        }
    }
    let fewest = *used.iter().min().unwrap_or(&0);
    used.iter().position(|count| *count == fewest).unwrap_or(0) as u8
}

/// How much of the model's context a conversation fills, in tokens.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextUse {
    pub used: u64,
    pub window: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TitleSource {
    /// The first line of the first message.
    FirstLine,
    /// Written by the title model.
    Generated,
    /// Typed by the user; never replaced automatically.
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: Id,
    pub project: Id,
    pub title: String,
    pub title_source: TitleSource,
    pub provider: String,
    /// The provider's own name for the conversation, once it has one.
    pub session: Option<String>,
    pub model: ModelChoice,
    pub permission_mode: PermissionMode,
    pub created_at: Ts,
    pub last_activity_at: Ts,
    /// Settled by the user.
    pub settled_at: Option<Ts>,
    /// Un-settled by the user: inactivity counts from here if it is later
    /// than the last activity.
    pub unsettled_at: Option<Ts>,
    /// The context its conversation fills, as last reported.
    #[serde(default)]
    pub context: Option<ContextUse>,
    /// Where its agent works, instead of its project's folder.
    #[serde(default)]
    pub folder: Option<PathBuf>,
    /// Where the thread was imported from, if it was.
    #[serde(default)]
    pub imported: Option<Imported>,
    /// The next session resumes `session` under a new id (`--fork-session`),
    /// so the original conversation stays as it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork_session: bool,
    /// A scratch chat's profile (`profiles::of_thread`); other threads go
    /// with their project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Id>,
    /// Its jobs on another machine that it is still to be told of, kept so that they outlive a
    /// restart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pc_jobs: Vec<PcJob>,
    /// Its commands on another machine whose answer Kapelle was waiting for when it quit: told of
    /// when they end, as jobs are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pc_calls: Vec<PcCall>,
    /// It was stopped, or failed: what comes for its agent by itself waits for the user, until
    /// the next message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// "Review edits": its agent's edits of the project's files wait for the user.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_edits: bool,
    /// Each time its agent was changed, oldest first: who spoke before is told by these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub switched: Vec<AgentSwitch>,
    /// It came from another computer: by this, given it again, this computer tells whether it has it
    /// already, or a copy nobody touched since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrived: Option<Arrived>,
    /// It is another thread's task: given to it by that thread's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskLink>,
}

/// A thread that came from another computer, by digests of all that is in it and its tasks
/// (`service::moving`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Arrived {
    /// As it left there.
    pub given: String,
    /// As it was kept here.
    pub kept: String,
    /// The note saying that it moved here, which only the copy here has.
    pub note: Id,
}

/// What makes a thread another thread's task.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskLink {
    /// The thread whose agent gave it.
    pub parent: Id,
    pub title: String,
    /// The parent's tool-call item that started it, once known.
    #[serde(default)]
    pub item: Option<Id>,
    /// How its last turn ended; `None` while it runs.
    #[serde(default)]
    pub ended: Option<TaskEnd>,
    /// The parent has been told of that end, by a note or by a tool's answer.
    #[serde(default)]
    pub told: bool,
}

/// How a task's last turn ended.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TaskEnd {
    Done,
    Failed,
    Stopped,
}

/// A thread's agent was changed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentSwitch {
    pub at: Ts,
    /// The provider it was changed from.
    pub from: String,
    /// The new agent has been given the thread's history.
    #[serde(default)]
    pub handed: bool,
    /// The conversation the old agent had, and whether it was to be carried on in a copy: back
    /// with it if the switch is undone before the new agent says anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork_session: bool,
}

/// A thread's job on another machine.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PcJob {
    pub id: Id,
    pub label: String,
    pub command: String,
    /// By the other machine's clock.
    pub started_at: Ts,
    /// It ended, and the thread hasn't been given its note yet.
    #[serde(default)]
    pub ended: bool,
}

/// A thread's command on another machine, sent and not answered when Kapelle quit. Its machine is
/// the thread's project's; which job it started isn't known here.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PcCall {
    pub call: Id,
    /// When it was sent, by this computer's clock.
    pub sent_at: Ts,
}

/// The conversation an imported thread came from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    /// The app it came from: `t3`.
    pub from: String,
    /// Its id there.
    pub id: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThreadState {
    Working,
    Active,
    Settled,
}

/// `working`: a turn or a background task is running, or the agent waits
/// for an answer. `auto_settle_days` of 0 turns settling by inactivity off.
pub fn thread_state(thread: &Thread, working: bool, now: Ts, auto_settle_days: u32) -> ThreadState {
    if working {
        return ThreadState::Working;
    }
    if thread.settled_at.is_some() {
        return ThreadState::Settled;
    }
    match settles_at(thread, auto_settle_days) {
        Some(at) if now >= at => ThreadState::Settled,
        _ => ThreadState::Active,
    }
}

/// When a thread left alone settles by itself; `None` if it never does.
pub fn settles_at(thread: &Thread, auto_settle_days: u32) -> Option<Ts> {
    if auto_settle_days == 0 {
        return None;
    }
    let since = thread.last_activity_at.max(thread.unsettled_at.unwrap_or(Ts::MIN));
    Some(since.saturating_add(i64::from(auto_settle_days) * DAY_MS))
}

/// A thread's title until a better one comes: the first line with anything
/// on it, cut to `TITLE_CHARS`.
pub fn first_line_title(text: &str) -> String {
    match text.lines().map(str::trim).find(|line| !line.is_empty()) {
        // A line that is only an image (a pasted one) is named by its words.
        Some(line) if let Some(alt) = image_alt(line) => alt.chars().take(TITLE_CHARS).collect(),
        Some(line) => line.chars().take(TITLE_CHARS).collect(),
        None => "New thread".into(),
    }
}

/// `![words](address)`'s words, when that is all the line is and the words
/// say something.
fn image_alt(line: &str) -> Option<&str> {
    let (alt, rest) = line.strip_prefix("![")?.split_once("](")?;
    (rest.ends_with(')') && !rest[..rest.len() - 1].contains(')') && !alt.trim().is_empty()).then_some(alt.trim())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: Id,
    pub thread: Id,
    /// The tool call of the subagent this belongs to.
    pub parent: Option<Id>,
    pub created_at: Ts,
    pub updated_at: Ts,
    pub body: ItemBody,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ItemBody {
    UserMessage { text: String },
    /// Markdown.
    AssistantMessage { text: String, streaming: bool },
    Reasoning { text: String, streaming: bool },
    ToolCall {
        tool: ToolKind,
        title: String,
        input: String,
        output: String,
        status: ToolStatus,
        /// Lines added and removed by a file change, when known.
        added: Option<u32>,
        removed: Option<u32>,
    },
    Question {
        /// The provider's name for the request, for answering it.
        request: String,
        questions: Vec<Question>,
        state: RequestState,
        /// By question text.
        answers: BTreeMap<String, Vec<String>>,
    },
    Approval {
        request: String,
        tool: String,
        summary: String,
        state: ApprovalState,
        /// It is an edit under review ("Review edits"), and not only a tool to be let run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edit: Option<EditAsked>,
    },
    Error { message: String },
    Notice {
        text: String,
        /// What it says is still under way (the agent compacting the
        /// conversation); written only when so.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        working: bool,
    },
    /// The agent began a turn of its own, with no message from the user
    /// (after its background work ended).
    TurnStart,
    /// Kapelle told the agent that jobs it started on another machine
    /// ended, or a task it handed off: `title` for the row, `text` as the
    /// agent got it.
    JobNote {
        title: String,
        text: String,
        /// It came inside a turn, after one of the agent's tool calls, and
        /// began none; written only when so. Older Kapelles take it for one
        /// that began a turn.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        in_turn: bool,
    },
}

impl ItemBody {
    /// A notice of something done.
    pub fn notice(text: impl Into<String>) -> ItemBody {
        ItemBody::Notice { text: text.into(), working: false }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    Command,
    FileRead,
    FileChange,
    Search,
    Web,
    Subagent,
    Other,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolStatus {
    Running,
    Done,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    pub header: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RequestState {
    Pending,
    Answered,
    Cancelled,
}

/// An edit that waits, or waited, for the user before it lands.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditAsked {
    /// The agent's call it is, an item before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<Id>,
    /// The file, from the project's folder.
    pub path: String,
    /// What it changes, as `window::change` writes a diff, with some lines around; once the user's
    /// own version landed, what that changed.
    pub diff: String,
    pub added: u32,
    pub removed: u32,
    /// The file's text can be shown to be changed.
    pub editable: bool,
    /// What landed is the user's own version.
    pub changed: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalState {
    Pending,
    Allowed,
    Denied,
    Cancelled,
}

/// An image pasted into a message, as it travels to the service and the agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PastedImage {
    /// `image/png`.
    pub media_type: String,
    /// The image's bytes, in standard base64.
    pub data: String,
}

/// A file attached to a message, as it travels to the service: its bytes,
/// never a path, so a window on another computer sends it too.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttachedFile {
    /// Its name, as the user's computer had it: `report.pdf`.
    pub name: String,
    /// Its bytes, in standard base64.
    pub data: String,
}

/// A message sent while the agent was busy, waiting its turn.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessage {
    pub id: Id,
    pub thread: Id,
    pub text: String,
    /// Not sent until the user says so.
    pub held: bool,
    pub created_at: Ts,
    /// Kapelle's, not the user's: a note that jobs ended, with its row's
    /// title (`ItemBody::JobNote`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A command the agent takes when a message starts with `/name`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommand {
    /// Without the slash.
    pub name: String,
    pub description: String,
    /// What it takes after its name, as the agent describes it; may be empty.
    pub argument_hint: String,
}

/// Work the agent runs in the background: a subagent, or a command.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTask {
    /// The provider's name for it.
    pub id: String,
    /// `subagent`, `command`, or `task`: a Kapelle task of the thread's, whose id is its thread's.
    pub kind: String,
    /// A subagent's type (`Explore`); empty when there is none.
    pub agent: String,
    pub description: String,
    /// The tool call that started it, when known.
    pub item: Option<Id>,
    /// The tool it used last; empty until it used one.
    pub last_tool: String,
    pub started_at: Ts,
    /// How it is: `running`, or for a task `needs the user` (as a subagent's
    /// row says it, `window::chat::SubagentState`); empty from a Kapelle before it.
    #[serde(default)]
    pub state: String,
}

/// Something to pick for a model, such as its effort.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    pub values: Vec<String>,
    pub default: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub options: Vec<ModelOption>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub account: String,
    pub available: bool,
    /// Why it isn't available, for the user.
    pub problem: String,
    pub models: Vec<ModelInfo>,
    pub permission_modes: Vec<PermissionMode>,
    /// Its edits can wait for the user, who may change them; no, from a Kapelle that didn't say.
    #[serde(default)]
    pub reviews_edits: bool,
    /// In a project whose agent works through Kapelle's own tools too (on another computer, or with
    /// an invisible screen): not from a Kapelle before that could be.
    #[serde(default)]
    pub reviews_everywhere: bool,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn choice(provider: &str, model: &str, options: &[(&str, &str)]) -> ModelChoice {
        ModelChoice {
            provider: provider.into(),
            model: model.into(),
            options: options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    pub(crate) fn thread_at(at: Ts) -> Thread {
        Thread {
            id: Id::new(),
            project: Id::new(),
            title: "t".into(),
            title_source: TitleSource::FirstLine,
            provider: "claude".into(),
            session: None,
            model: choice("claude", "default", &[("effort", "high")]),
            permission_mode: PermissionMode::FullAccess,
            created_at: at,
            last_activity_at: at,
            settled_at: None,
            unsettled_at: None,
            context: None,
            folder: None,
            imported: None,
            fork_session: false,
            profile: None,
            pc_jobs: Vec::new(),
            pc_calls: Vec::new(),
            held: false,
            review_edits: false,
            switched: Vec::new(),
            arrived: None,
            task: None,
        }
    }

    #[test]
    fn bodies_from_before_scratch_still_read() {
        // A project and a thread as Kapelle wrote them before scratch chats.
        let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(),
            "title": "p", "path": "/p", "createdAt": 1, "lastUsedAt": 1}))
        .unwrap();
        assert!(!project.scratch);
        let mut old = serde_json::to_value(thread_at(1)).unwrap();
        old.as_object_mut().unwrap().remove("folder");
        let thread: Thread = serde_json::from_value(old).unwrap();
        assert_eq!(thread.folder, None);
    }

    #[test]
    fn a_thread_without_a_task_is_stored_as_before() {
        let plain = thread_at(0);
        let stored = serde_json::to_value(&plain).unwrap();
        assert!(stored.get("task").is_none());
        assert_eq!(serde_json::from_value::<Thread>(stored).unwrap(), plain);
        let task = Thread { task: Some(TaskLink { parent: plain.id, title: "t".into(), item: None, ended: Some(TaskEnd::Done), told: false }), ..thread_at(0) };
        let stored = serde_json::to_value(&task).unwrap();
        assert_eq!(stored["task"]["ended"], "done");
        assert_eq!(serde_json::from_value::<Thread>(stored).unwrap(), task);
    }

    #[test]
    fn a_notice_is_written_as_before_unless_it_is_working() {
        let old = serde_json::json!({"kind": "notice", "text": "Stopped."});
        assert_eq!(serde_json::from_value::<ItemBody>(old.clone()).unwrap(), ItemBody::notice("Stopped."));
        assert_eq!(serde_json::to_value(ItemBody::notice("Stopped.")).unwrap(), old);
        let working = ItemBody::Notice { text: "Compacting…".into(), working: true };
        assert_eq!(serde_json::to_value(&working).unwrap()["working"], true);
    }

    pub(crate) fn project(color: Option<u8>) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: "p".into(), path: "/w/p".into(), created_at: 1, last_used_at: 2, color, scratch: false, profile: None, screen: false }
    }

    #[test]
    fn a_new_project_gets_the_colour_fewest_have() {
        assert_eq!(next_project_color(&[]), 0);
        let some = [project(Some(0)), project(Some(1)), project(None), project(Some(0))];
        assert_eq!(next_project_color(&some), 2);
        let all: Vec<Project> = (0..PROJECT_COLORS).map(|c| project(Some(c))).chain([project(Some(3))]).collect();
        assert_eq!(next_project_color(&all), 0);
        // A colour from a newer Kapelle with more of them doesn't count.
        assert_eq!(next_project_color(&[project(Some(200))]), 0);
    }

    #[test]
    fn a_queued_message_from_before_notes_still_reads() {
        let old = r#"{"id":"6f1c0f3e-0000-4000-8000-000000000000","thread":"6f1c0f3e-0000-4000-8000-000000000001","text":"next","held":true,"createdAt":3}"#;
        let queued: QueuedMessage = serde_json::from_str(old).unwrap();
        assert_eq!(queued.note, None);
        // And one that isn't a note is written as before.
        assert_eq!(serde_json::to_value(&queued).unwrap(), serde_json::from_str::<serde_json::Value>(old).unwrap());
        let note = QueuedMessage { note: Some("2 jobs ended".into()), ..queued };
        assert_eq!(serde_json::to_value(&note).unwrap()["note"], "2 jobs ended");
        let body = ItemBody::JobNote { title: "2 jobs ended".into(), text: "Job …".into(), in_turn: false };
        assert_eq!(serde_json::to_value(&body).unwrap(), serde_json::json!({"kind": "jobNote", "title": "2 jobs ended", "text": "Job …"}));
    }

    #[test]
    fn a_note_inside_a_turn_says_so_and_older_notes_began_one() {
        let body = ItemBody::JobNote { title: "t".into(), text: "x".into(), in_turn: true };
        let json = serde_json::json!({"kind": "jobNote", "title": "t", "text": "x", "inTurn": true});
        assert_eq!(serde_json::to_value(&body).unwrap(), json);
        assert_eq!(serde_json::from_value::<ItemBody>(json).unwrap(), body);
        let old: ItemBody = serde_json::from_str(r#"{"kind": "jobNote", "title": "t", "text": "x"}"#).unwrap();
        assert_eq!(old, ItemBody::JobNote { title: "t".into(), text: "x".into(), in_turn: false });
    }

    #[test]
    fn older_records_still_read() {
        let old = r#"{"id":"6f1c0f3e-0000-4000-8000-000000000000","machine":"6f1c0f3e-0000-4000-8000-000000000001","title":"p","path":"/w","createdAt":1,"lastUsedAt":2}"#;
        assert_eq!(serde_json::from_str::<Project>(old).unwrap().color, None);
        assert_eq!(serde_json::to_value(ItemBody::TurnStart).unwrap(), serde_json::json!({"kind": "turnStart"}));
    }

    #[test]
    fn title_is_the_first_line_cut_at_60() {
        assert_eq!(first_line_title("\n  fix the list  \nmore"), "fix the list");
        assert_eq!(first_line_title(&"é".repeat(80)).chars().count(), 60);
        assert_eq!(first_line_title("  \n "), "New thread");
        // A message of pasted images is named by the first one's words.
        assert_eq!(first_line_title("![Pasted image](</d/pasted/a.png>)\n![Pasted image](</d/pasted/b.png>)"), "Pasted image");
        assert_eq!(first_line_title("look\n\n![Pasted image](</x.png>)"), "look");
    }

    #[test]
    fn states() {
        let day = 86_400_000;
        let t = thread_at(1_000);
        assert_eq!(thread_state(&t, true, 1_000 + 30 * day, 7), ThreadState::Working);
        assert_eq!(thread_state(&t, false, 1_000 + 7 * day - 1, 7), ThreadState::Active);
        assert_eq!(thread_state(&t, false, 1_000 + 7 * day, 7), ThreadState::Settled);
        // 0 turns settling by inactivity off.
        assert_eq!(thread_state(&t, false, 1_000 + 99 * day, 0), ThreadState::Active);
        assert_eq!(thread_state(&Thread { settled_at: Some(2_000), ..t.clone() }, false, 3_000, 7), ThreadState::Settled);
        // Un-settled by hand, long after the last activity.
        let woken = Thread { unsettled_at: Some(1_000 + 30 * day), ..t.clone() };
        assert_eq!(thread_state(&woken, false, 1_000 + 31 * day, 7), ThreadState::Active);
        // A clock that went backwards.
        assert_eq!(thread_state(&t, false, 0, 7), ThreadState::Active);
    }
}
