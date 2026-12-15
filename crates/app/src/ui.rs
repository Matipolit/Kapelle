//! The bridge between the service and QML.
//!
//! QML talks to the `Backend` singleton. Its slots only send commands to
//! the service's thread; what comes back are events, which `Pump` applies
//! on the Qt thread to the session object and the list models.
//!
//! Borrow discipline (qtcord's): qtbridge objects live in `Rc<RefCell<_>>`,
//! and a model change synchronously re-enters QML, which may read any other
//! object. So nothing here holds a borrow of one object while it changes
//! another.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use std::collections::{HashMap, VecDeque};

use kapelle_core::model::{AttachedFile, BackgroundTask, Id, ItemBody, ModelChoice, TaskEnd, PastedImage, PermissionMode, Project, ProviderInfo, SlashCommand, ThreadState};
use kapelle_core::attachments::attached;
use kapelle_core::files;
use kapelle_core::profiles::{self, Profile};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, ImportFailure, MachineCheck, MachineView, NotifyKind, SecretAsk, SettingsView, ThreadView};
use kapelle_core::secrets::Secret;
use kapelle_core::service::{self, EventSink, Handle, ServiceConfig};
use kapelle_core::t3::ChatInfo;
use kapelle_core::protocol as places;
use kapelle_core::window::chat::{ChatRow, ChatView, Panel, RowKind, RowOp, Speakers, Stripe, SubagentState};
use kapelle_core::window::reader::{self, ReaderRow};
use kapelle_core::window::sidebar::{self, SideKind, SideRow};
use kapelle_core::window::UiState;
use qtbridge::{QListModel, QListModelBase, QModelItem, QmlObject, qobject};
use serde_json::{Value, json};

use crate::instance;

/// Set by `main` before QML makes the `Backend` singleton.
pub static START: Mutex<Option<Start>> = Mutex::new(None);

/// The data this Kapelle runs on (`--data`), for the windows it opens on other Kapelles.
pub static DATA_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What the window shows: this computer's service, or another Kapelle's.
pub enum Backing {
    Local(ServiceConfig),
    /// Another Kapelle, reached as `name` with `identity`.
    Remote { host: kapelle_core::config::RemoteHost, identity: kapelle_core::access::Identity, name: String },
}

pub struct Start {
    pub service: Backing,
    /// Where what is folded in the sidebar is kept.
    pub ui_file: PathBuf,
    /// Hears from later Kapelles asking for the window; none for another Kapelle's.
    pub instance: Option<instance::Listener>,
    /// Open the thread last active once the threads are known (`--shot`).
    pub open_newest: bool,
    /// Then open this file in the reader (`--open-file`).
    pub open_file: Option<String>,
    /// Then send this message to it (`--send`, for measuring).
    pub send: Option<String>,
    /// Files the first composer shown holds, as if picked (`--attach`).
    pub attach: Vec<String>,
}

// ---- The models' rows

/// A row of the sidebar: see `sidebar::SideRow`. QML reads the fields by
/// these names.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct SideItem {
    row_id: String,
    /// `workingHeader`, `working`, `project`, `thread`, `settledHeader`, `settled`.
    kind: String,
    project: String,
    thread: String,
    title: String,
    needs_user: bool,
    failed: bool,
    count: i32,
    open: bool,
    /// Project and working rows: the project's tile colour; -1 for none.
    color: i32,
    /// Working rows: the project's title.
    project_title: String,
    /// Project rows: the one kept for scratch chats.
    scratch: bool,
    /// Project and working rows: the other machine the project is on; empty
    /// for this computer.
    machine: String,
    /// Why that machine is marked: it is disconnected
    /// (`places::machine_away`), or it isn't in the settings; empty when it
    /// isn't.
    away: String,
    /// Working rows: `running on {name}` when its jobs there are all it does.
    detail: String,
}

impl From<SideRow> for SideItem {
    fn from(row: SideRow) -> SideItem {
        let away = match (row.away, row.unknown_machine) {
            (_, true) => places::UNKNOWN_MACHINE_PROBLEM.to_owned(),
            (true, false) => format!("{} is disconnected", row.machine),
            (false, false) => String::new(),
        };
        SideItem {
            row_id: row.id,
            kind: match row.kind {
                SideKind::WorkingHeader => "workingHeader",
                SideKind::Working => "working",
                SideKind::Project => "project",
                SideKind::Thread => "thread",
                SideKind::SettledHeader => "settledHeader",
                SideKind::Settled => "settled",
            }
            .into(),
            project: row.project,
            thread: row.thread,
            title: row.title,
            needs_user: row.needs_user,
            failed: row.failed,
            count: row.count as i32,
            open: row.open,
            color: row.color,
            project_title: row.project_title,
            scratch: row.scratch,
            machine: row.machine,
            away,
            detail: row.detail,
        }
    }
}

/// A row of the chat: see `chat::ChatRow`.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct ChatItem {
    row_id: String,
    item: String,
    /// `speaker`, `text`, `code`, `rule`, `thinking`, `tool`, `detail`,
    /// `question`, `approval`, `error`, `notice`, `jobNote`, `queued`,
    /// `turn`, `image`.
    kind: String,
    depth: i32,
    text: String,
    lang: String,
    title: String,
    status: String,
    tool: String,
    openable: bool,
    open: bool,
    streaming: bool,
    /// What only some rows have (a model's row holds at most 15 fields),
    /// always an object. Every row: `stripe` (`user`, `agent` or empty) and
    /// `panel` (`top`, `middle`, `bottom`, `only` or empty). Tool: `added`
    /// and `removed`, -1 when not known. Detail: `hiddenLines`. Diff:
    /// `hiddenLines` and `runs`. Question: `questions` and `answers`.
    extra: Value,
}

impl From<ChatRow> for ChatItem {
    fn from(row: ChatRow) -> ChatItem {
        ChatItem {
            row_id: row.id,
            item: row.item,
            kind: match row.kind {
                RowKind::Speaker => "speaker",
                RowKind::Text => "text",
                RowKind::Code => "code",
                RowKind::Rule => "rule",
                RowKind::Thinking => "thinking",
                RowKind::Tool => "tool",
                RowKind::Detail => "detail",
                RowKind::Diff => "diff",
                RowKind::Question => "question",
                RowKind::Approval => "approval",
                RowKind::Error => "error",
                RowKind::Notice => "notice",
                RowKind::JobNote => "jobNote",
                RowKind::Queued => "queued",
                RowKind::Turn => "turn",
                RowKind::Image => "image",
                RowKind::Attached => "attached",
            }
            .into(),
            depth: row.depth as i32,
            text: row.text,
            lang: row.lang,
            title: row.title,
            status: row.status,
            tool: row.tool,
            openable: row.openable,
            open: row.open,
            streaming: row.streaming,
            extra: {
                let mut extra = match row.kind {
                    // A subagent's row says so (`subagent`).
                    RowKind::Tool => {
                        let mut extra = row.data.as_object().cloned().unwrap_or_default();
                        extra.insert("added".into(), json!(row.added));
                        extra.insert("removed".into(), json!(row.removed));
                        Value::Object(extra)
                    }
                    RowKind::Detail => json!({"hiddenLines": row.hidden_lines}),
                    RowKind::Diff => json!({"hiddenLines": row.hidden_lines, "runs": row.data}),
                    _ if row.data.is_object() => row.data,
                    _ => json!({}),
                };
                extra["stripe"] = json!(match row.stripe {
                    Stripe::None => "",
                    Stripe::User => "user",
                    Stripe::Agent => "agent",
                });
                extra["panel"] = json!(match row.panel {
                    Panel::None => "",
                    Panel::Top => "top",
                    Panel::Middle => "middle",
                    Panel::Bottom => "bottom",
                    Panel::Only => "only",
                });
                extra
            },
        }
    }
}

/// A block of a Markdown file in the reader: see `reader::ReaderRow`. It
/// has the chat rows' fields too, as the same QML draws both.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct ReaderItem {
    row_id: String,
    item: String,
    kind: String,
    depth: i32,
    text: String,
    lang: String,
    title: String,
    status: String,
    tool: String,
    openable: bool,
    open: bool,
    streaming: bool,
    extra: Value,
    /// The lines of the file the block is from.
    first_line: i32,
    last_line: i32,
}

impl ReaderItem {
    fn new(index: usize, row: ReaderRow) -> ReaderItem {
        ReaderItem {
            row_id: index.to_string(),
            kind: match row.kind {
                RowKind::Code => "code",
                RowKind::Rule => "rule",
                _ => "text",
            }
            .into(),
            text: row.text,
            lang: row.lang,
            first_line: row.first_line as i32,
            last_line: row.last_line as i32,
            ..ReaderItem::default()
        }
    }
}

trait Keyed {
    fn key(&self) -> &str;
}

impl Keyed for SideItem {
    fn key(&self) -> &str {
        &self.row_id
    }
}

/// `op`, a change to the view's rows, as a change to the chat's, which
/// holds the same `len` rows the other way round.
///
/// The chat is a list laid out from the bottom up with the newest row
/// first. So it opens at its newest row without laying out the rest: a
/// list in reading order has to make a delegate for every row of the
/// thread on its way to the end (they then stay in its pool of delegates
/// to reuse), which made Kapelle's memory grow with every thread opened.
/// And a row arriving or growing at the bottom stays in view by itself.
fn newest_first(op: RowOp, len: usize) -> RowOp {
    match op {
        RowOp::Set(at, row) => RowOp::Set(len - 1 - at, row),
        RowOp::Insert(at, row) => RowOp::Insert(len - at, row),
        RowOp::Remove(at) => RowOp::Remove(len - 1 - at),
    }
}

/// A list model backed by a `Vec`, replaced wholesale via `reset`.
trait VecModel: QListModelBase {
    fn items(&self) -> &[Self::Item];
    fn stage(&mut self, items: Vec<Self::Item>);
}

/// Brings the model to `new` row by row while the same items are there,
/// perhaps reordered: QML keeps its delegates and scroll position. A
/// different set of items resets the model. (qtcord's.)
fn sync_model<M>(model: &mut M, new: Vec<M::Item>)
where
    M: VecModel,
    M::Item: Keyed + PartialEq + Clone,
{
    let old = model.items();
    let mut old_keys: Vec<&str> = old.iter().map(Keyed::key).collect();
    let mut new_keys: Vec<&str> = new.iter().map(Keyed::key).collect();
    old_keys.sort_unstable();
    new_keys.sort_unstable();
    if old_keys != new_keys {
        model.stage(new);
        model.reset();
        return;
    }
    for (index, item) in new.into_iter().enumerate() {
        if model.items()[index].key() != item.key() {
            // Further down, as the keys are the same.
            let from = model.items()[index..].iter().position(|i| i.key() == item.key()).map(|p| p + index);
            if let Some(from) = from {
                model.remove(from);
                model.insert(index, item);
                continue;
            }
        }
        if model.items()[index] != item {
            model.set(index, item);
        }
    }
}

macro_rules! vec_model {
    ($model:ident, $item:ty) => {
        #[derive(Default)]
        pub struct $model {
            items: Vec<$item>,
            staged: Vec<$item>,
        }

        #[qobject(Base = QListModel, NoQmlElement)]
        impl $model {}

        impl QListModel for $model {
            type Item = $item;

            fn len(&self) -> usize {
                self.items.len()
            }
            fn get(&self, index: usize) -> Option<&$item> {
                self.items.get(index)
            }
            fn set_unnotified(&mut self, index: usize, value: $item) -> bool {
                match self.items.get_mut(index) {
                    Some(slot) => {
                        *slot = value;
                        true
                    }
                    None => false,
                }
            }
            fn insert_unnotified(&mut self, index: usize, value: $item) {
                self.items.insert(index, value);
            }
            fn remove_unnotified(&mut self, index: usize) -> $item {
                self.items.remove(index)
            }
            fn reset_unnotified(&mut self) {
                self.items = std::mem::take(&mut self.staged);
            }
        }

        impl VecModel for $model {
            fn items(&self) -> &[$item] {
                &self.items
            }
            fn stage(&mut self, items: Vec<$item>) {
                self.staged = items;
            }
        }
    };
}

vec_model!(SidebarModel, SideItem);
vec_model!(ChatModel, ChatItem);
vec_model!(ReaderModel, ReaderItem);

// ---- The session: everything QML reads that isn't a list

#[derive(Default)]
pub struct Session {
    /// The thread the chat shows; empty when none.
    thread_id: String,
    thread_title: String,
    /// `working`, `active`, `settled`; empty for a thread not sent to yet.
    thread_state: String,
    thread_project: String,
    thread_needs_user: bool,
    /// Opened with "+": it exists once its first message is sent.
    thread_is_new: bool,
    /// It has a conversation with its provider, and stays with it.
    thread_has_session: bool,
    /// `ProviderInfo[]` as the service sends it.
    providers: Value,
    /// The open thread's `ModelChoice`, or what a new one starts with.
    model: Value,
    /// `fullAccess`, `acceptEdits`, `ask`.
    permission_mode: String,
    /// The `ModelChoice` that writes titles, or null.
    title_model: Value,
    /// How many threads are working now.
    working_count: i32,
    /// What to ask before quitting (`sidebar::quit_question`); empty when
    /// nothing would be lost.
    quit_question: String,
    /// How many threads wait for the user: a question or a permission prompt.
    waiting_count: i32,
    /// The sidebar put away by the user.
    sidebar_hidden: bool,
    /// Its width as last dragged; 0 for the default.
    sidebar_width: i32,
    /// `["codex", …]`: the providers folded to one line in the usage meter.
    folded_usage: Value,
    /// `[{id, name, activity, waiting}]`: the profiles, and how many chats
    /// wait for the user in each; empty with none.
    profiles: Value,
    /// The profile shown; empty with none.
    profile: String,
    /// How many chats wait for the user in the profiles not shown.
    elsewhere_waiting: i32,
    /// Plasma's activities, `[{id, name}]`, as last asked for (`loadActivities`).
    activities: Value,
    /// `[{id, name, activity}]`: the profiles as the settings have them,
    /// for the settings page; unlike `profiles`, unchanged by a count.
    profile_settings: Value,
    /// Why Kapelle can't do its job; empty when it can.
    problem: String,
    /// The file in the reader: as it is shown and quoted, and in full.
    reader_display: String,
    reader_path: String,
    /// The line to open at; 0 for none.
    reader_line: i32,
    reader_markdown: bool,
    /// `text`, `image`, `notText`, `notImage`, `tooLarge`, `missing`,
    /// `unreadable`; empty before any file was opened.
    reader_state: String,
    /// Why it couldn't be read.
    reader_message: String,
    reader_text: String,
    /// The image, as a `data:` URL, when the state is `image`.
    reader_image: String,
    /// The file is on another machine: no app here can open it.
    reader_remote: bool,
    /// The chat's text size in points; 0 for the system's.
    text_size: i32,
    /// Whether the usage meter shows Claude's, Codex's, and Antigravity's limits.
    show_claude_usage: bool,
    show_codex_usage: bool,
    show_antigravity_usage: bool,
    /// How much of its model's context the open thread fills, in tokens;
    /// 0 and 0 while that isn't known.
    context_used: i32,
    context_window: i32,
    /// `SlashCommand[]` the agent takes in the open thread's project.
    commands: Value,
    /// `BackgroundTask[]` the open thread's agent runs now.
    background: Value,
    /// `SecretAsk[]` the open thread's agent waits on: the cards above the composer.
    secrets: Value,
    /// The sidebar is narrowed to the threads matching a filter.
    filtering: bool,
    /// The open thread's provider isn't one Kapelle has (an imported Codex
    /// chat): it can be read, not sent to.
    thread_read_only: bool,
    /// In a subagent's view: the title of the thread it is a subagent of;
    /// empty elsewhere.
    subagent_of: String,
    /// The subagent's agent, as the user knows it (`Codex`).
    subagent_agent: String,
    /// The subagent is the agent's own (not a Kapelle task): it belongs to
    /// the parent's conversation, and nothing can be sent to it.
    subagent_read_only: bool,
    /// Why nothing can be sent, said in the composer's place; empty when
    /// something can.
    read_only_reason: String,
    /// T3 Code's chats to import from (`ChatInfo[]`), newest first.
    t3_chats: Value,
    /// Why T3 Code's chats can't be read; empty when they can.
    t3_problem: String,
    t3_importing: bool,
    /// How far the import is, while it runs.
    t3_progress: String,
    /// How the last import went: how many came in, then a line for each
    /// chat that didn't.
    t3_done: String,
    /// The other machines, for the settings' Machines page: see
    /// `machines_shown`.
    machines: Value,
    /// A folder on another machine, for adding a project there: `{request,
    /// machine, path, folders, problem, waiting}` for the last folder asked
    /// for (`listFolders`). `path` is the folder shown, as the machine
    /// answered it; `""` while waiting and when it couldn't be listed.
    folders: Value,
    /// The other machine the open thread's project is on; empty for this
    /// computer.
    thread_machine: String,
    /// That machine is disconnected (`places::machine_away`): since
    /// `thread_machine_since` (ms since the epoch), or refused with
    /// `thread_machine_problem`.
    thread_machine_away: bool,
    thread_machine_since: f64,
    thread_machine_problem: String,
    /// That machine isn't in the settings (`places::Place::Unknown`): there
    /// is nothing to reconnect.
    thread_machine_unknown: bool,
    /// How many of the open thread's jobs run on that machine.
    thread_jobs: i32,
    /// Why "Show me" can't start that machine's jobs' apps here
    /// (`MachineView::show_me`); empty when it can.
    thread_show_me: String,
    /// The open thread's jobs on that machine that haven't ended:
    /// `[{id, label, command, startedAt}]`, `startedAt` in ms since the
    /// epoch by that machine's clock.
    pc_jobs: Value,
    /// The output of those of them shown (`watchJob`), by job id: the last
    /// `SHOWN_OUTPUT` bytes of each, `""` until some comes.
    job_outputs: Value,
    /// The plan's usage for the meter (`UsageView`), `null` until the first reading.
    usage: Value,
    /// Remote access as the service last said it (`RemoteAccessView`), for the settings.
    remote_access: Value,
    /// The other Kapelle this window shows; empty: this computer's.
    remote_host: String,
    /// Why this window isn't connected to it; empty while it is.
    remote_state: String,
}

#[qobject(NoQmlElement, ConvertToCamelCase)]
impl Session {
    qproperty!("threadId", Member = thread_id, Notify = thread_changed);
    qproperty!("threadTitle", Member = thread_title, Notify = thread_changed);
    qproperty!("threadState", Member = thread_state, Notify = thread_changed);
    qproperty!("threadProject", Member = thread_project, Notify = thread_changed);
    qproperty!("threadNeedsUser", Member = thread_needs_user, Notify = thread_changed);
    qproperty!("threadIsNew", Member = thread_is_new, Notify = thread_changed);
    qproperty!("threadHasSession", Member = thread_has_session, Notify = thread_changed);
    qproperty!("providers", Member = providers, Notify = providers_changed);
    qproperty!("model", Member = model, Notify = options_changed);
    qproperty!("permissionMode", Member = permission_mode, Notify = options_changed);
    qproperty!("titleModel", Member = title_model, Notify = settings_changed);
    qproperty!("workingCount", Member = working_count, Notify = counts_changed);
    qproperty!("quitQuestion", Member = quit_question, Notify = counts_changed);
    qproperty!("waitingCount", Member = waiting_count, Notify = counts_changed);
    qproperty!("sidebarHidden", Member = sidebar_hidden, Notify = layout_changed);
    qproperty!("sidebarWidth", Member = sidebar_width, Notify = layout_changed);
    qproperty!("foldedUsage", Member = folded_usage, Notify = layout_changed);
    qproperty!("profiles", Member = profiles, Notify = profiles_changed);
    qproperty!("profile", Member = profile, Notify = profiles_changed);
    qproperty!("elsewhereWaiting", Member = elsewhere_waiting, Notify = profiles_changed);
    qproperty!("activities", Member = activities, Notify = activities_changed);
    qproperty!("profileSettings", Member = profile_settings, Notify = profile_settings_changed);
    qproperty!("problem", Member = problem, Notify = problem_changed);
    qproperty!("readerDisplay", Member = reader_display, Notify = reader_changed);
    qproperty!("readerPath", Member = reader_path, Notify = reader_changed);
    qproperty!("readerLine", Member = reader_line, Notify = reader_changed);
    qproperty!("readerMarkdown", Member = reader_markdown, Notify = reader_changed);
    qproperty!("readerState", Member = reader_state, Notify = reader_changed);
    qproperty!("readerMessage", Member = reader_message, Notify = reader_changed);
    qproperty!("readerText", Member = reader_text, Notify = reader_changed);
    qproperty!("readerImage", Member = reader_image, Notify = reader_changed);
    qproperty!("readerRemote", Member = reader_remote, Notify = reader_changed);
    qproperty!("textSize", Member = text_size, Notify = settings_changed);
    qproperty!("showClaudeUsage", Member = show_claude_usage, Notify = settings_changed);
    qproperty!("showCodexUsage", Member = show_codex_usage, Notify = settings_changed);
    qproperty!("showAntigravityUsage", Member = show_antigravity_usage, Notify = settings_changed);
    qproperty!("contextUsed", Member = context_used, Notify = context_changed);
    qproperty!("contextWindow", Member = context_window, Notify = context_changed);
    qproperty!("commands", Member = commands, Notify = commands_changed);
    qproperty!("background", Member = background, Notify = background_changed);
    qproperty!("secrets", Member = secrets, Notify = secrets_changed);
    qproperty!("filtering", Member = filtering, Notify = filter_changed);
    qproperty!("threadReadOnly", Member = thread_read_only, Notify = thread_changed);
    qproperty!("subagentOf", Member = subagent_of, Notify = thread_changed);
    qproperty!("subagentAgent", Member = subagent_agent, Notify = thread_changed);
    qproperty!("subagentReadOnly", Member = subagent_read_only, Notify = thread_changed);
    qproperty!("readOnlyReason", Member = read_only_reason, Notify = thread_changed);
    qproperty!("t3Chats", Member = t3_chats, Notify = t3_changed);
    qproperty!("t3Problem", Member = t3_problem, Notify = t3_changed);
    qproperty!("t3Importing", Member = t3_importing, Notify = t3_changed);
    qproperty!("t3Progress", Member = t3_progress, Notify = t3_changed);
    qproperty!("t3Done", Member = t3_done, Notify = t3_changed);
    qproperty!("machines", Member = machines, Notify = machines_changed);
    qproperty!("folders", Member = folders, Notify = folders_changed);
    qproperty!("threadMachine", Member = thread_machine, Notify = thread_machine_changed);
    qproperty!("threadMachineAway", Member = thread_machine_away, Notify = thread_machine_changed);
    qproperty!("threadMachineSince", Member = thread_machine_since, Notify = thread_machine_changed);
    qproperty!("threadMachineProblem", Member = thread_machine_problem, Notify = thread_machine_changed);
    qproperty!("threadMachineUnknown", Member = thread_machine_unknown, Notify = thread_machine_changed);
    qproperty!("threadJobs", Member = thread_jobs, Notify = thread_machine_changed);
    qproperty!("threadShowMe", Member = thread_show_me, Notify = thread_machine_changed);
    qproperty!("pcJobs", Member = pc_jobs, Notify = pc_jobs_changed);
    qproperty!("jobOutputs", Member = job_outputs, Notify = job_outputs_changed);
    qproperty!("usage", Member = usage, Notify = usage_changed);
    qproperty!("remoteAccess", Member = remote_access, Notify = remote_access_changed);
    qproperty!("remoteHost", Member = remote_host, Notify = remote_host_changed);
    qproperty!("remoteState", Member = remote_state, Notify = remote_host_changed);

    #[qsignal]
    fn remote_access_changed(&mut self);

    #[qsignal]
    fn remote_host_changed(&mut self);

    #[qsignal]
    fn thread_changed(&mut self);

    #[qsignal]
    fn providers_changed(&mut self);

    #[qsignal]
    fn options_changed(&mut self);

    #[qsignal]
    fn settings_changed(&mut self);

    #[qsignal]
    fn counts_changed(&mut self);

    #[qsignal]
    fn filter_changed(&mut self);

    #[qsignal]
    fn layout_changed(&mut self);

    #[qsignal]
    fn profiles_changed(&mut self);

    #[qsignal]
    fn activities_changed(&mut self);

    #[qsignal]
    fn profile_settings_changed(&mut self);

    #[qsignal]
    fn problem_changed(&mut self);

    #[qsignal]
    fn t3_changed(&mut self);

    #[qsignal]
    fn machines_changed(&mut self);

    #[qsignal]
    fn folders_changed(&mut self);

    #[qsignal]
    fn thread_machine_changed(&mut self);

    #[qsignal]
    fn pc_jobs_changed(&mut self);

    #[qsignal]
    fn job_outputs_changed(&mut self);

    #[qsignal]
    fn usage_changed(&mut self);

    /// A message wasn't taken: `text` goes back into the composer, and the
    /// `images` pasted into it (`[{mediaType, data, url}]`) and the `files`
    /// attached to it (`[{name, size, data}]`).
    #[qsignal]
    fn send_failed(&mut self, text: String, message: String, images: Value, files: Value);

    #[qsignal]
    fn reader_changed(&mut self);

    #[qsignal]
    fn context_changed(&mut self);

    #[qsignal]
    fn commands_changed(&mut self);

    #[qsignal]
    fn background_changed(&mut self);

    #[qsignal]
    fn secrets_changed(&mut self);

    /// An image of the open thread's project was read: `url` to show it,
    /// or `problem` saying why it can't be.
    #[qsignal]
    fn image_ready(&mut self, target: String, url: String, problem: String);

    /// Something typed as a command wants a picker opened: `model`.
    #[qsignal]
    fn picker_requested(&mut self, which: String);

    /// A file was read for the reader: show it.
    #[qsignal]
    fn file_opened(&mut self);

    /// Kapelle was started again: show the window and bring it forward.
    #[qsignal]
    fn show_requested(&mut self);

    /// Show `thread`'s notification, or replace the one it has: `event` is
    /// "waiting" or "finished".
    #[qsignal]
    fn notify(&mut self, thread: String, event: String, title: String, text: String);

    /// Close `thread`'s notification.
    #[qsignal]
    fn unnotify(&mut self, thread: String);
}

fn permission_name(mode: PermissionMode) -> String {
    serde_json::to_value(mode).ok().and_then(|value| value.as_str().map(String::from)).unwrap_or_default()
}

// ---- What the backend and the pump share

/// The state both sides of the bridge work on: `Backend` when QML calls,
/// `Pump` when the service says something.
struct Ui {
    session: Rc<RefCell<Session>>,
    sidebar: Rc<RefCell<SidebarModel>>,
    chat: Rc<RefCell<ChatModel>>,
    reader: Rc<RefCell<ReaderModel>>,
    /// The file the reader asked for last, and in which project; an answer
    /// to an earlier asking is dropped.
    reading: RefCell<Option<(Id, Id, String)>>,
    /// Open this file once a thread is open (`--open-file`).
    open_file: RefCell<Option<String>>,
    /// Send this once a thread is open (`--send`).
    send_first: RefCell<Option<String>>,
    /// Files the first composer shown holds (`--attach`).
    attach_first: RefCell<Vec<String>>,
    /// When the thread being opened was asked for, to say how long it took.
    opening: Cell<Option<std::time::Instant>>,
    /// The open thread as rows.
    view: RefCell<ChatView>,
    open: Cell<Option<Id>>,
    /// Where going back from a subagent's view leads; one step only.
    back: Cell<Option<Back>>,
    /// The subagent to show once the thread being opened has its rows.
    focus_when_open: Cell<Option<Id>>,
    /// The project of the open thread while it is new.
    new_in: Cell<Option<Id>>,
    /// The project kept for scratch chats, made or not.
    scratch: Cell<Option<Id>>,
    /// This computer's id, as the service last said.
    here: Cell<Option<Id>>,
    new_threads: RefCell<NewThreads>,
    projects: RefCell<Vec<Project>>,
    threads: RefCell<Vec<ThreadView>>,
    /// What is kept in `ui.json`: the folds, the sidebar's, the profile shown.
    state: RefCell<UiState>,
    /// Plasma's current activity, as last heard.
    activity: RefCell<Option<String>>,
    /// The profile was picked by the activity at start, once profiles were known.
    activity_applied: Cell<bool>,
    /// The service has said which threads there are.
    sidebar_known: Cell<bool>,
    /// A new thread, not sent to yet, open in a profile when another was
    /// shown: by profile, the thread and its project. Kept while Kapelle runs.
    unsent_open: RefCell<HashMap<Id, (Id, Id)>>,
    /// What the sidebar is narrowed to; empty for nothing.
    filter: RefCell<String>,
    ui_file: PathBuf,
    settings: RefCell<Option<SettingsView>>,
    /// The model and mode the next message of the open thread goes with.
    picked: RefCell<Option<(ModelChoice, PermissionMode)>>,
    /// Open the thread last active when the threads first arrive.
    open_newest: Cell<bool>,
    commands: RefCell<Option<Handle>>,
    providers: RefCell<Vec<ProviderInfo>>,
    /// The commands the agent takes, by project, as last listed; and the
    /// projects they were asked for.
    slash: RefCell<HashMap<Id, Vec<SlashCommand>>>,
    slash_asked: RefCell<std::collections::HashSet<Id>>,
    /// What each thread's agent runs in the background.
    background: RefCell<HashMap<Id, Vec<BackgroundTask>>>,
    /// The secrets each thread's agent waits on, as the service last said.
    secrets: RefCell<HashMap<Id, Vec<SecretAsk>>>,
    /// The tool each task used last, as its parent's strip said while it
    /// ran: its row in its parent says so after.
    task_tools: RefCell<HashMap<Id, String>>,
    images: RefCell<Images>,
    /// T3 Code's chats as last listed, for naming those an import failed.
    t3_chats: RefCell<Vec<ChatInfo>>,
    /// The other machines, as the service last said.
    machines: RefCell<Vec<MachineView>>,
    /// Each machine's last Test, by its name: `None` while it runs.
    tests: RefCell<HashMap<String, Option<Tested>>>,
    /// The folders last asked for, by request: an answer to an earlier
    /// asking is dropped.
    folders_asked: Cell<Option<Id>>,
    /// The output of the open thread's jobs shown, by job: see the
    /// session's `job_outputs`.
    job_outputs: RefCell<HashMap<Id, String>>,
    /// Whether the chat is seen, as QML last said: the window has the focus
    /// and no layer (the reader, the settings) is over the chat.
    window_active: Cell<bool>,
    /// The threads whose notification is up, and what it says.
    notified: RefCell<HashMap<Id, NotifyKind>>,
    /// In the tests: the token the window was last asked to come forward with.
    #[cfg(test)]
    shown_with_token: RefCell<Option<String>>,
    /// In the tests: the commands sent, in order.
    #[cfg(test)]
    sent: RefCell<Vec<Command>>,
}

/// A place in the window going back from a subagent's view returns to: a
/// thread, and the subagent shown in it, if one was.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Back {
    thread: Id,
    focus: Option<Id>,
}

/// Where an image is looked for: a project, and a thread of it that has a
/// folder of its own.
type Place = (Id, Option<Id>);

/// Images agents showed, as read: kept while Kapelle runs, up to a size,
/// so that scrolling past one doesn't read its file again.
#[derive(Default)]
struct Images {
    /// By place and address: the URL to show, or why there is none.
    read: HashMap<(Place, String), Result<String, String>>,
    /// Oldest first, for letting go of the oldest.
    order: VecDeque<(Place, String)>,
    bytes: usize,
    asked: std::collections::HashSet<(Place, String)>,
}

/// How much image data is kept, as `data:` URLs.
const IMAGE_CACHE_BYTES: usize = 96 * 1024 * 1024;

/// How much of a job's output the window keeps, in bytes: what the service
/// sends first when it is asked for.
const SHOWN_OUTPUT: usize = 64 * 1024;

/// Cuts `text` to its last `max` bytes or a few fewer, between characters.
fn keep_tail(text: &mut String, max: usize) {
    if text.len() > max {
        let cut = text.ceil_char_boundary(text.len() - max);
        text.drain(..cut);
    }
}

impl Images {
    fn keep(&mut self, key: (Place, String), result: Result<String, String>) {
        self.asked.remove(&key);
        self.bytes += result.as_ref().map_or(0, String::len);
        if let Some(old) = self.read.insert(key.clone(), result) {
            self.bytes -= old.as_ref().map_or(0, String::len);
            self.order.retain(|known| *known != key);
        }
        self.order.push_back(key);
        while self.bytes > IMAGE_CACHE_BYTES && self.order.len() > 1 {
            if let Some(oldest) = self.order.pop_front()
                && let Some(gone) = self.read.remove(&oldest)
            {
                self.bytes -= gone.as_ref().map_or(0, String::len);
            }
        }
    }
}

/// The images the composer holds, as it hands them over; what isn't one
/// is passed over.
fn pasted_images(held: Value) -> Vec<PastedImage> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|image| serde_json::from_value(image).ok()).collect()
}

/// An image as the composer holds it: what is sent, and a `data:` URL to
/// show it with.
fn held_image(media_type: &str, data: &str) -> Value {
    json!({"url": format!("data:{media_type};base64,{data}"), "mediaType": media_type, "data": data})
}

/// Images handed back to the composer.
fn held_images(images: &[PastedImage]) -> Value {
    images.iter().map(|image| held_image(&image.media_type, &image.data)).collect()
}

/// The files the composer holds, as it hands them over; what isn't one is
/// passed over.
fn attached_files(held: Value) -> Vec<AttachedFile> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|file| serde_json::from_value(file).ok()).collect()
}

/// A file as the composer holds it: what is sent, and its size to show.
fn held_file(name: &str, size: u64, data: String) -> Value {
    json!({"name": name, "size": attached::size_text(size), "data": data})
}

/// Files handed back to the composer.
fn held_files(files: &[AttachedFile]) -> Value {
    files
        .iter()
        .map(|file| {
            let padding = file.data.bytes().rev().take_while(|byte| *byte == b'=').count();
            held_file(&file.name, (file.data.len() / 4 * 3).saturating_sub(padding) as u64, file.data.clone())
        })
        .collect()
}

/// Files picked or dropped for a message, as the composer holds them:
/// `{images, files, problem}`. Those `image` encodes are images, as if
/// pasted; any other file is read whole, unless it is a folder, too large
/// or can't be read, which `problem` says, a line each.
fn attach_paths(paths: impl IntoIterator<Item = PathBuf>, image: impl Fn(&Path) -> Option<crate::clipboard::Encoded>) -> Value {
    let (mut images, mut files, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        // Nothing but a file is read: a pipe or a device could never end.
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => problems.push(format!("{name} is a folder; attach the files in it instead.")),
            Ok(metadata) if !metadata.is_file() => problems.push(format!("{name} isn't a file Kapelle can attach.")),
            Ok(_) if let Some(encoded) = image(&path) => images.push(pasted_image(encoded)),
            Ok(metadata) if metadata.len() > attached::MAX_BYTES as u64 => problems.push(format!(
                "{name} is too large to attach ({}; {} at most).",
                attached::size_text(metadata.len()),
                attached::size_text(attached::MAX_BYTES as u64)
            )),
            Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            Ok(_) => match std::fs::read(&path) {
                Ok(bytes) => files.push(held_file(&name, bytes.len() as u64, files::base64(&bytes))),
                Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            },
        }
    }
    json!({"images": images, "files": files, "problem": problems.join("\n")})
}

/// An image off the clipboard, as the composer holds it.
fn pasted_image(encoded: crate::clipboard::Encoded) -> Value {
    held_image(&encoded.media_type, &files::base64(&encoded.bytes))
}

/// What an image that can't be shown says instead.
fn image_problem(body: &ImageBody) -> String {
    match body {
        ImageBody::Image { .. } => String::new(),
        ImageBody::NotImage => "isn't an image Kapelle can show".into(),
        ImageBody::TooLarge { bytes } => format!("is too large to show ({} MB)", bytes / 1_000_000),
        ImageBody::Missing => "isn't there".into(),
        ImageBody::Unreadable { message } => format!("can't be read: {message}"),
    }
}

/// How far an import is.
fn import_progress(done: usize, total: usize) -> String {
    format!("Importing {done} of {total}…")
}

/// How an import went: how many chats came in, then each that didn't and
/// why. A chat that couldn't be read at all is named by its T3 id; it is
/// called by its title when the list has it.
fn import_done(imported: usize, failed: &[ImportFailure], listed: &[ChatInfo]) -> String {
    let mut text = format!("Imported {imported} {}", if imported == 1 { "chat" } else { "chats" });
    for failure in failed {
        let title = listed.iter().find(|chat| chat.id == failure.title).map_or(&failure.title, |chat| &chat.title);
        text.push_str(&format!("\n{title}: {}", failure.message));
    }
    text
}

/// What a machine's Test found, as the Machines page shows it.
#[derive(Clone, Debug, PartialEq)]
struct Tested {
    lines: Vec<String>,
    /// Why it couldn't be asked; empty when it was.
    problem: String,
}

/// What a Test of the machine named `name` found, a line each.
fn test_lines(name: &str, check: &MachineCheck) -> Vec<String> {
    let gpus = if check.gpus.is_empty() { "no GPU found".to_owned() } else { check.gpus.join(", ") };
    let lingering = if check.lingering { "Lingering: on" } else { "Lingering: off — work there stops when you log out of it" };
    let waypipe = match (check.waypipe_here, check.waypipe_there) {
        (_, None) => format!("waypipe on {name}: unknown (its Kapelle is older)"),
        (true, Some(true)) => "waypipe: on both".to_owned(),
        (true, Some(false)) => "waypipe: only on this computer".to_owned(),
        (false, Some(true)) => format!("waypipe: only on {name}"),
        (false, Some(false)) => "waypipe: on neither".to_owned(),
    };
    vec![
        format!("Kapelle {}", check.kapelle),
        format!("{}, {} CPUs, {gpus}", check.os, check.cpus),
        format!("Machine id {}", check.id),
        lingering.to_owned(),
        waypipe,
        kapelle_core::machine::screen_report(name, check.screen_there, &check.screen_missing),
    ]
}

/// The session's `machines`: `[{name, ssh, data, connected, linked, refused,
/// since, reason, lingering, jobsRunning, projects, testing, test,
/// otherIdAnswered}]`, each
/// with the titles of its projects and its last Test (`{lines, problem}`,
/// or null). `here`: this computer's id, if known; a machine that is this
/// computer has none of its projects (as the service says when removing).
fn machines_shown(machines: &[MachineView], projects: &[Project], here: Option<Id>, tests: &HashMap<String, Option<Tested>>) -> Value {
    let shown = machines.iter().map(|machine| {
        let titles: Vec<&str> = match machine.id {
            Some(id) if Some(id) != here => projects.iter().filter(|project| project.machine == id).map(|project| project.title.as_str()).collect(),
            _ => Vec::new(),
        };
        let test = tests.get(&machine.name);
        json!({
            "name": machine.name,
            "ssh": machine.ssh,
            "data": machine.data.as_deref().unwrap_or_default(),
            "connected": machine.connected,
            "linked": machine.linked,
            "refused": machine.refused,
            "since": machine.since,
            "reason": machine.reason.as_deref().unwrap_or_default(),
            "lingering": machine.lingering,
            "jobsRunning": machine.jobs_running,
            "projects": titles,
            "testing": matches!(test, Some(None)),
            "test": test.and_then(Option::as_ref).map(|tested| json!({ "lines": tested.lines, "problem": tested.problem })),
            "otherIdAnswered": machine.other_id_answered,
        })
    });
    Value::Array(shown.collect())
}

/// The session's `folders`.
fn folders_shown(request: Option<Id>, machine: &str, path: &str, folders: &[String], problem: &str, waiting: bool) -> Value {
    json!({
        "request": request.map(|request| request.to_string()).unwrap_or_default(),
        "machine": machine,
        "path": path,
        "folders": folders,
        "problem": problem,
        "waiting": waiting,
    })
}

/// The folder `path` is in, on any machine: `/a/b` is in `/a`, `/a` and
/// `/` in `/`. A path with nowhere to go up to (`~`) is its own.
fn parent_folder(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(at) => match trimmed[..at].trim_end_matches('/') {
            "" => "/".to_owned(),
            parent => parent.to_owned(),
        },
        // `/` itself.
        None if path.starts_with('/') => "/".to_owned(),
        None => trimmed.to_owned(),
    }
}

/// A command Kapelle carries out itself, so that what it shows stays true.
#[derive(Debug, PartialEq)]
enum Local {
    Model(String),
    Effort(String),
    Clear,
    Rename(String),
}

/// `text` as one of the commands Kapelle carries out itself, if it is one.
fn local_command(text: &str) -> Option<Local> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    let (name, argument) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(name, argument)| (name, argument.trim()));
    let argument = argument.to_string();
    match name {
        "model" => Some(Local::Model(argument)),
        "effort" => Some(Local::Effort(argument)),
        "clear" if argument.is_empty() => Some(Local::Clear),
        "rename" => Some(Local::Rename(argument)),
        _ => None,
    }
}

impl Ui {
    /// Nothing known yet, and no service to send to.
    fn new(
        session: Rc<RefCell<Session>>,
        sidebar: Rc<RefCell<SidebarModel>>,
        chat: Rc<RefCell<ChatModel>>,
        reader: Rc<RefCell<ReaderModel>>,
        ui_file: PathBuf,
    ) -> Ui {
        let state = load_state(&ui_file);
        {
            let mut session = session.borrow_mut();
            session.sidebar_hidden = state.sidebar_hidden;
            session.sidebar_width = state.sidebar_width.map_or(0, |width| width as i32);
            session.folded_usage = json!(state.folded_usage);
            session.show_claude_usage = true;
            session.show_codex_usage = true;
            session.show_antigravity_usage = true;
            session.profiles = json!([]);
            session.activities = json!([]);
            session.profile_settings = json!([]);
            session.machines = json!([]);
            session.folders = folders_shown(None, "", "", &[], "", false);
            session.pc_jobs = json!([]);
            session.job_outputs = json!({});
            session.remote_access = json!({});
        }
        Ui {
            session,
            sidebar,
            chat,
            reader,
            reading: RefCell::default(),
            open_file: RefCell::default(),
            send_first: RefCell::default(),
            attach_first: RefCell::default(),
            opening: Cell::new(None),
            view: RefCell::new(ChatView::new("")),
            open: Cell::new(None),
            back: Cell::new(None),
            focus_when_open: Cell::new(None),
            new_in: Cell::new(None),
            scratch: Cell::new(None),
            here: Cell::new(None),
            new_threads: RefCell::default(),
            projects: RefCell::default(),
            threads: RefCell::default(),
            state: RefCell::new(state),
            activity: RefCell::default(),
            activity_applied: Cell::new(false),
            sidebar_known: Cell::new(false),
            unsent_open: RefCell::default(),
            filter: RefCell::default(),
            ui_file,
            settings: RefCell::default(),
            picked: RefCell::default(),
            open_newest: Cell::new(false),
            commands: RefCell::default(),
            providers: RefCell::default(),
            slash: RefCell::default(),
            slash_asked: RefCell::default(),
            background: RefCell::default(),
            secrets: RefCell::default(),
            task_tools: RefCell::default(),
            images: RefCell::default(),
            t3_chats: RefCell::default(),
            machines: RefCell::default(),
            tests: RefCell::default(),
            folders_asked: Cell::new(None),
            job_outputs: RefCell::default(),
            window_active: Cell::new(false),
            notified: RefCell::default(),
            #[cfg(test)]
            shown_with_token: RefCell::default(),
            #[cfg(test)]
            sent: RefCell::default(),
        }
    }

    fn send(&self, command: Command) {
        #[cfg(test)]
        self.sent.borrow_mut().push(command.clone());
        if let Some(service) = &*self.commands.borrow() {
            service.send(command);
        }
    }

    /// Something the service said.
    fn handle(&self, event: UiEvent) {
        match event {
            UiEvent::Opened { thread, view } => {
                if self.open.get() == Some(thread) {
                    let mut view = *view;
                    let running = self.threads.borrow().iter().any(|known| known.thread.id == thread && known.turn_running);
                    view.set_running(running);
                    // Its rows were built without the agents' names, or how its tasks are.
                    view.set_speakers(self.speakers());
                    view.set_tasks(self.task_states());
                    // Back to a subagent's view in it.
                    let focus = self.focus_when_open.take();
                    if focus.is_some() {
                        view.set_focus(focus);
                    }
                    *self.view.borrow_mut() = view;
                    self.reset_chat();
                    if focus.is_some() {
                        self.refresh_thread();
                    }
                    self.refresh_background();
                    if let Some(asked) = self.opening.take() {
                        log::debug!("thread opened: {} rows in {:?}", self.view.borrow().rows().len(), asked.elapsed());
                    }
                }
            }
            UiEvent::File { request, path, display, line, markdown, body, rows } => {
                let Some(project) = self.reading.borrow().as_ref().filter(|(asked, ..)| *asked == request).map(|(_, project, _)| *project) else {
                    return;
                };
                let remote = self.on_another_machine(project);
                {
                    let mut reader = self.reader.borrow_mut();
                    reader.stage(rows.into_iter().enumerate().map(|(index, row)| ReaderItem::new(index, row)).collect());
                    reader.reset();
                }
                let mut session = self.session.borrow_mut();
                session.reader_display = display;
                session.reader_path = path.display().to_string();
                session.reader_line = line.map_or(0, |line| line as i32);
                session.reader_markdown = markdown;
                session.reader_remote = remote;
                session.reader_message.clear();
                session.reader_text.clear();
                session.reader_image.clear();
                session.reader_state = match body {
                    FileBody::Text { text } => {
                        session.reader_text = text;
                        "text"
                    }
                    FileBody::Image { url } => {
                        session.reader_image = url;
                        "image"
                    }
                    FileBody::NotText => "notText",
                    FileBody::NotImage => "notImage",
                    FileBody::TooLarge { .. } => "tooLarge",
                    FileBody::Missing => "missing",
                    FileBody::Unreadable { message } => {
                        session.reader_message = message;
                        "unreadable"
                    }
                }
                .into();
                session.reader_changed();
                session.file_opened();
            }
            UiEvent::Instance(request) => {
                let activation_token = match request {
                    instance::Request::Show { activation_token } => activation_token,
                    // `--add-project`: added to the profile asked for (`--in`), else
                    // the one shown, as from the window. The window comes up to
                    // show the project, or what went wrong.
                    instance::Request::AddProject { machine, path, profile, activation_token } => {
                        self.send(Command::AddProject { path: path.into(), profile: profile.or_else(|| self.shown_profile()), machine: Some(machine) });
                        activation_token
                    }
                };
                self.show_window(activation_token);
            }
            UiEvent::Service(event) => self.service_event(event),
        }
    }

    /// Asks QML to show the window and bring it forward, with the token the
    /// desktop gave for it, if any.
    fn show_window(&self, activation_token: Option<String>) {
        // The tests look at the token here: the environment is the whole
        // process's, and other tests read it at the same time.
        #[cfg(test)]
        self.shown_with_token.replace(activation_token);
        #[cfg(not(test))]
        if let Some(token) = activation_token {
            // QML shows and activates the window right after this.
            // SAFETY: on the Qt thread, read and unset by Qt there.
            unsafe { std::env::set_var("XDG_ACTIVATION_TOKEN", token) };
        }
        self.session.borrow_mut().show_requested();
    }

    /// The thread's notification is shown, unless the chat is seen and shows
    /// that thread: then the user is looking at it.
    fn notify(&self, thread: Id, kind: NotifyKind, title: String, body: String) {
        if self.window_active.get() && self.open.get() == Some(thread) {
            return;
        }
        self.notified.borrow_mut().insert(thread, kind);
        self.session.borrow_mut().notify(thread.to_string(), kind.event_id().into(), title, body);
    }

    /// Closes the thread's notification, if one is up.
    fn unnotify(&self, thread: Id) {
        if self.notified.borrow_mut().remove(&thread).is_some() {
            self.session.borrow_mut().unnotify(thread.to_string());
        }
    }

    /// The notifications that no longer say anything true: a thread that
    /// stopped waiting, or is gone.
    fn close_stale_notifications(&self) {
        let stale: Vec<Id> = {
            let threads = self.threads.borrow();
            self.notified
                .borrow()
                .iter()
                .filter(|(thread, kind)| match threads.iter().find(|view| view.thread.id == **thread) {
                    Some(view) => **kind == NotifyKind::Waiting && !view.needs_user,
                    None => true,
                })
                .map(|(thread, _)| *thread)
                .collect()
        };
        for thread in stale {
            self.unnotify(thread);
        }
    }

    /// The chat came into view or went out of it (the window gained or lost
    /// the focus, a layer went from over it or came): what it shows is seen
    /// now, or not.
    fn set_window_active(&self, active: bool) {
        self.window_active.set(active);
        if let (true, Some(open)) = (active, self.open.get()) {
            self.unnotify(open);
        }
    }

    /// A notification was clicked: Kapelle comes forward on its thread, in
    /// its profile. A thread deleted since only brings the window forward.
    fn open_notified(&self, thread: Id, token: Option<String>) {
        // Its notification is done with: picking the thread closes it. The
        // thread the profile had open, opened on the way, keeps its own.
        if self.exists(thread) {
            if let Some(profile) = self.profile_of_thread(thread) {
                self.show_profile(profile);
            }
            self.pick_thread(thread);
        }
        self.show_window(token);
    }

    fn service_event(&self, event: Event) {
        let open = self.open.get();
        match event {
            Event::Sidebar { projects, threads, scratch, here } => {
                // The open thread's parent, if it is a task.
                let parent = open.and_then(|open| self.threads.borrow().iter().find(|view| view.thread.id == open)?.thread.task.as_ref().map(|task| task.parent));
                self.scratch.set(scratch);
                self.here.set(here);
                *self.projects.borrow_mut() = projects;
                *self.threads.borrow_mut() = threads;
                self.sidebar_known.set(true);
                // A machine's projects are named on the Machines page.
                self.refresh_machines();
                self.apply_start_activity();
                self.refresh_sidebar();
                self.refresh_tasks();
                self.close_stale_notifications();
                // The task shown was deleted: its parent is shown, or with that
                // gone too nothing, never a view of nothing.
                if let (Some(open), Some(parent)) = (open, parent)
                    && !self.exists(open)
                {
                    if self.exists(parent) {
                        self.open_thread(parent);
                    } else {
                        self.close_thread();
                        self.forget_open();
                    }
                    return;
                }
                if self.open_newest.take() {
                    let newest = self.threads.borrow().iter().max_by_key(|view| view.thread.last_activity_at).map(|view| view.thread.id);
                    if let Some(newest) = newest {
                        self.open_thread(newest);
                        if let Some(target) = self.open_file.take() {
                            self.read_file(target);
                        }
                        let first = self.send_first.take();
                        let known = self.threads.borrow().iter().find(|view| view.thread.id == newest).map(|view| view.thread.clone());
                        if let (Some(text), Some(known)) = (first, known) {
                            self.send(Command::Send {
                                thread: known.id,
                                project: known.project,
                                text,
                                images: Vec::new(),
                                files: Vec::new(),
                                model: known.model,
                                permission_mode: known.permission_mode,
                                profile: None,
                            });
                        }
                        return;
                    }
                }
                self.refresh_thread();
            }
            // Its rows were built on the service's thread: see `Opened`.
            Event::ThreadOpened { .. } => {}
            Event::ItemAdded { item } if Some(item.thread) == open => {
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_added(item);
                self.apply(ops);
                // A subagent of the agent's own may wait for the user now.
                if asks {
                    self.refresh_background();
                }
            }
            Event::ItemChanged { item } if Some(item.thread) == open => {
                // The subagent shown is titled by its call.
                let focused = self.view.borrow().focus() == Some(item.id);
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_changed(item);
                self.apply(ops);
                if focused {
                    self.refresh_thread();
                }
                if asks {
                    self.refresh_background();
                }
            }
            Event::TextAppended { thread, item, delta } if Some(thread) == open => {
                let ops = self.view.borrow_mut().text_appended(item, &delta);
                self.apply(ops);
            }
            Event::QueueChanged { thread, queue } if Some(thread) == open => {
                let ops = self.view.borrow_mut().queue_changed(queue);
                self.apply(ops);
            }
            Event::ItemAdded { .. } | Event::ItemChanged { .. } | Event::TextAppended { .. } | Event::QueueChanged { .. } => {}
            Event::Providers { providers } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.providers = serde_json::to_value(&providers).unwrap_or_default();
                    session.providers_changed();
                }
                *self.providers.borrow_mut() = providers;
                self.refresh_read_only();
                self.refresh_subagent();
                self.refresh_speakers();
                self.refresh_tasks();
            }
            Event::Settings { settings } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.title_model = serde_json::to_value(&settings.title_model).unwrap_or_default();
                    session.text_size = settings.text_size.map_or(0, |size| size as i32);
                    session.show_claude_usage = settings.show_claude_usage;
                    session.show_codex_usage = settings.show_codex_usage;
                    session.show_antigravity_usage = settings.show_antigravity_usage;
                    session.settings_changed();
                    let listed = serde_json::to_value(&settings.profiles).unwrap_or_default();
                    if session.profile_settings != listed {
                        session.profile_settings = listed;
                        session.profile_settings_changed();
                    }
                }
                *self.settings.borrow_mut() = Some(settings);
                self.refresh_thread();
                self.apply_start_activity();
                self.refresh_sidebar();
            }
            Event::SendFailed { thread, text, message, images, files } => {
                if Some(thread) == open {
                    self.session.borrow_mut().send_failed(text, message, held_images(&images), held_files(&files));
                } else {
                    self.set_problem(message);
                }
            }
            Event::Problem { message } => self.set_problem(message),
            // Its rows were built on the service's thread: see `File`.
            Event::FileOpened { .. } => {}
            Event::ImageRead { project, thread, target, body } => {
                let result = match &body {
                    ImageBody::Image { url } => Ok(url.clone()),
                    other => Err(image_problem(other)),
                };
                let (url, problem) = match &result {
                    Ok(url) => (url.clone(), String::new()),
                    Err(problem) => (String::new(), problem.clone()),
                };
                let key = ((project, thread), target.clone());
                // Another machine's image may be read once it is back: a
                // failure isn't kept, and it is asked again when next shown.
                if result.is_err() && self.on_another_machine(project) {
                    self.images.borrow_mut().asked.remove(&key);
                } else {
                    self.images.borrow_mut().keep(key, result);
                }
                if self.open_place() == Some((project, thread)) {
                    self.session.borrow_mut().image_ready(target, url, problem);
                }
            }
            Event::Commands { project, commands } => {
                self.slash.borrow_mut().insert(project, commands);
                self.refresh_commands();
            }
            Event::Background { thread, tasks } => {
                {
                    let mut tools = self.task_tools.borrow_mut();
                    for task in tasks.iter().filter(|task| task.kind == "task" && !task.last_tool.is_empty()) {
                        if let Some(task_thread) = id(&task.id) {
                            tools.insert(task_thread, task.last_tool.clone());
                        }
                    }
                }
                if tasks.is_empty() {
                    self.background.borrow_mut().remove(&thread);
                } else {
                    self.background.borrow_mut().insert(thread, tasks);
                }
                if open == Some(thread) {
                    self.refresh_tasks();
                    self.refresh_background();
                }
            }
            Event::T3Chats { chats } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.t3_chats = serde_json::to_value(&chats).unwrap_or_default();
                    session.t3_problem.clear();
                    session.t3_changed();
                }
                *self.t3_chats.borrow_mut() = chats;
            }
            Event::T3Unavailable { message } => {
                self.t3_chats.borrow_mut().clear();
                let mut session = self.session.borrow_mut();
                session.t3_chats = json!([]);
                session.t3_problem = message;
                session.t3_changed();
            }
            Event::T3ImportProgress { done, total } => {
                let mut session = self.session.borrow_mut();
                session.t3_importing = true;
                session.t3_progress = import_progress(done, total);
                session.t3_changed();
            }
            Event::T3ImportDone { imported, failed } => {
                let done = import_done(imported, &failed, &self.t3_chats.borrow());
                {
                    let mut session = self.session.borrow_mut();
                    session.t3_importing = false;
                    session.t3_progress.clear();
                    session.t3_done = done;
                    session.t3_changed();
                }
                // The list again, with the chats just imported marked.
                self.send(Command::ListT3Chats);
            }
            Event::Machines { machines } => {
                self.follow_tests(&machines);
                *self.machines.borrow_mut() = machines;
                self.refresh_machines();
                // Their projects and the open thread say which are away.
                self.refresh_sidebar();
                self.refresh_thread_machine();
            }
            Event::MachineTested { name, check, problem } => {
                let tested = match check {
                    Some(check) => Tested { lines: test_lines(&name, &check), problem: String::new() },
                    None => Tested { lines: Vec::new(), problem: problem.unwrap_or_default() },
                };
                self.tests.borrow_mut().insert(name, Some(tested));
                self.refresh_machines();
            }
            Event::Folders { request, machine, path, folders, problem } => {
                if self.folders_asked.get() == Some(request) {
                    self.show_folders(folders_shown(Some(request), &machine, &path, &folders, problem.as_deref().unwrap_or_default(), false));
                }
            }
            Event::JobOutput { thread, job, text } if Some(thread) == open => {
                // Only while it is shown: what was sent before it was
                // hidden may still come.
                let kept = match self.job_outputs.borrow_mut().get_mut(&job) {
                    Some(shown) => {
                        shown.push_str(&text);
                        keep_tail(shown, SHOWN_OUTPUT);
                        true
                    }
                    None => false,
                };
                if kept {
                    self.refresh_job_outputs();
                }
            }
            Event::JobOutput { .. } => {}
            Event::Notify { thread, kind, title, body } => self.notify(thread, kind, title, body),
            Event::RemoteAccess { view } => {
                let mut session = self.session.borrow_mut();
                session.remote_access = serde_json::to_value(view).unwrap_or_default();
                session.remote_access_changed();
            }
            Event::RemoteHost { name, connected, reason } => {
                let mut session = self.session.borrow_mut();
                session.remote_state = if connected {
                    String::new()
                } else {
                    format!("Not connected to {name}: {}. Trying again…", reason.unwrap_or_default().trim_end_matches('.'))
                };
                session.remote_host = name;
                session.remote_host_changed();
            }
            Event::Secrets { thread, asks } => {
                if asks.is_empty() {
                    self.secrets.borrow_mut().remove(&thread);
                } else {
                    self.secrets.borrow_mut().insert(thread, asks);
                }
                if open == Some(thread) {
                    self.refresh_secrets();
                }
            }
            Event::Usage { usage } => {
                let mut session = self.session.borrow_mut();
                session.usage = serde_json::to_value(&usage).unwrap_or_default();
                session.usage_changed();
            }
        }
    }

    /// What the open thread's agents are called, each over its own time; a
    /// new thread's is the one picked for it.
    fn speakers(&self) -> Speakers {
        let providers = self.providers.borrow();
        // One Kapelle doesn't have (an imported chat's) goes by its id.
        let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
        let open = self.open.get();
        let threads = self.threads.borrow();
        match threads.iter().find(|view| Some(view.thread.id) == open) {
            Some(view) => {
                // A task's text was written by its parent's agent, the one it had then.
                let parent = view.thread.task.as_ref().and_then(|task| threads.iter().find(|known| known.thread.id == task.parent));
                let first_message = parent.map(|parent| Speakers::of(&parent.thread, &name).at(view.thread.created_at).to_string());
                Speakers { first_message, ..Speakers::of(&view.thread, &name) }
            }
            None => Speakers { until: Vec::new(), first_message: None, now: self.picked.borrow().as_ref().map(|(model, _)| name(&model.provider)).unwrap_or_default() },
        }
    }

    /// Heads what the agents said with their names, as they are known now.
    fn refresh_speakers(&self) {
        let ops = self.view.borrow_mut().set_speakers(self.speakers());
        self.apply(ops);
    }

    /// Whether the open thread can only be read: its provider isn't among
    /// those Kapelle has.
    fn refresh_read_only(&self) {
        let open = self.open.get();
        let provider = self.threads.borrow().iter().find(|view| Some(view.thread.id) == open).map(|view| view.thread.provider.clone());
        let read_only = provider.is_some_and(|provider| !self.providers.borrow().iter().any(|known| known.id == provider));
        let mut session = self.session.borrow_mut();
        if session.thread_read_only != read_only {
            session.thread_read_only = read_only;
            session.thread_changed();
        }
    }

    /// What the session says of the subagent shown, if one is: a task's
    /// thread, or the agent's own subagent in the open thread (`focus`).
    fn refresh_subagent(&self) {
        let open = self.open.get();
        let (of, agent, read_only) = {
            let threads = self.threads.borrow();
            let view = self.view.borrow();
            let known = |thread: Id| threads.iter().find(|known| known.thread.id == thread);
            let providers = self.providers.borrow();
            let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
            match (view.focused(), open.and_then(known)) {
                (Some(call), Some(thread)) => (thread.thread.title.clone(), self.speakers().at(call.created_at).to_string(), true),
                (None, Some(thread)) => match thread.thread.task.as_ref() {
                    Some(task) => (known(task.parent).map(|parent| parent.thread.title.clone()).unwrap_or_default(), name(&thread.thread.provider), false),
                    None => (String::new(), String::new(), false),
                },
                _ => (String::new(), String::new(), false),
            }
        };
        let mut session = self.session.borrow_mut();
        let reason = if read_only {
            format!("This subagent belongs to {agent}'s conversation; write to {of} instead.")
        } else if session.thread_read_only {
            "Imported from T3 Code; Kapelle can't carry on Codex chats yet".to_string()
        } else {
            String::new()
        };
        if (&session.subagent_of, &session.subagent_agent, session.subagent_read_only, &session.read_only_reason) != (&of, &agent, read_only, &reason) {
            session.subagent_of = of;
            session.subagent_agent = agent;
            session.subagent_read_only = read_only;
            session.read_only_reason = reason;
            session.thread_changed();
        }
    }

    /// How the open thread's tasks are, by the call that started each, for
    /// their rows in it.
    fn task_states(&self) -> HashMap<Id, SubagentState> {
        let Some(open) = self.open.get() else { return HashMap::new() };
        let providers = self.providers.borrow();
        let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
        let tools = self.task_tools.borrow();
        self.threads
            .borrow()
            .iter()
            .filter_map(|view| {
                let link = view.thread.task.as_ref().filter(|link| link.parent == open)?;
                let state = if view.needs_user {
                    "needs the user"
                } else if view.state == ThreadState::Working {
                    "running"
                } else {
                    match link.ended {
                        Some(TaskEnd::Done) => "done",
                        Some(TaskEnd::Failed) => "failed",
                        Some(TaskEnd::Stopped) | None => "stopped",
                    }
                };
                let model = &view.thread.model.model;
                let agent = if model.is_empty() { name(&view.thread.provider) } else { format!("{} · {model}", name(&view.thread.provider)) };
                let last_tool = tools.get(&view.thread.id).cloned().unwrap_or_default();
                Some((link.item?, SubagentState { state: state.into(), agent, last_tool }))
            })
            .collect()
    }

    /// The rows of the open thread's tasks follow how they are.
    fn refresh_tasks(&self) {
        let tasks = self.task_states();
        let ops = self.view.borrow_mut().set_tasks(tasks);
        self.apply(ops);
    }

    /// How many threads of `project` the sidebar shows: its tasks go with
    /// their parents.
    fn threads_shown_in(&self, project: Id) -> usize {
        self.threads.borrow().iter().filter(|view| view.thread.project == project && !view.is_task()).count()
    }

    /// Whether the service knows `thread`.
    fn exists(&self, thread: Id) -> bool {
        self.threads.borrow().iter().any(|view| view.thread.id == thread)
    }

    /// The open thread's project, made or not.
    fn open_project(&self) -> Option<Id> {
        let open = self.open.get()?;
        self.threads.borrow().iter().find(|view| view.thread.id == open).map(|view| view.thread.project).or(self.new_in.get())
    }

    /// Where the open thread works: its project, and the thread itself when
    /// it has a folder of its own (a scratch chat).
    fn open_place(&self) -> Option<Place> {
        let project = self.open_project()?;
        let open = self.open.get();
        let own = self.threads.borrow().iter().any(|view| Some(view.thread.id) == open && view.thread.folder.is_some());
        Some((project, open.filter(|_| own)))
    }

    /// The commands of the open thread's project, asked for the first time
    /// it is seen.
    fn refresh_commands(&self) {
        let project = self.open_project();
        if let Some(project) = project
            && self.slash_asked.borrow_mut().insert(project)
        {
            self.send(Command::ListCommands { project });
        }
        let commands = project.and_then(|project| self.slash.borrow().get(&project).cloned()).unwrap_or_default();
        let value = serde_json::to_value(commands).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.commands != value {
            session.commands = value;
            session.commands_changed();
        }
    }

    /// The open thread's strip of running work. In a view of the agent's own
    /// subagent, that subagent isn't listed; a subagent that waits for the
    /// user says so.
    fn refresh_background(&self) {
        let mut tasks = self.open.get().and_then(|thread| self.background.borrow().get(&thread).cloned()).unwrap_or_default();
        {
            let view = self.view.borrow();
            tasks.retain(|task| task.kind != "subagent" || task.item.is_none() || task.item != view.focus());
            for task in tasks.iter_mut().filter(|task| task.kind == "subagent") {
                if let Some(state) = task.item.and_then(|call| view.subagent(call)).filter(|state| state.state == "needs the user") {
                    task.state = state.state;
                }
            }
        }
        let value = serde_json::to_value(tasks).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.background != value {
            session.background = value;
            session.background_changed();
        }
    }

    /// The open thread's cards of secrets asked for.
    fn refresh_secrets(&self) {
        let asks = self.open.get().and_then(|thread| self.secrets.borrow().get(&thread).cloned()).unwrap_or_default();
        let value = serde_json::to_value(asks).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.secrets != value {
            session.secrets = value;
            session.secrets_changed();
        }
    }

    /// The user gives the secret `ask` of the open thread. The value is only passed on: no copy is
    /// kept here, and the card goes when the service says the ask is answered.
    fn give_secret(&self, ask: &str, value: String) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::GiveSecret { thread, ask, value: Secret(value) });
        }
    }

    fn set_problem(&self, message: String) {
        let mut session = self.session.borrow_mut();
        session.problem = message;
        session.problem_changed();
    }

    /// The session's `machines` from what the service last said.
    fn refresh_machines(&self) {
        let here = self.here();
        let projects = self.projects.borrow();
        let shown = machines_shown(&self.machines.borrow(), &projects, here, &self.tests.borrow());
        drop(projects);
        let mut session = self.session.borrow_mut();
        if session.machines != shown {
            session.machines = shown;
            session.machines_changed();
        }
    }

    /// This computer's id, as its projects have it: as the service said,
    /// or from a Kapelle that didn't say, the scratch chats' project's.
    fn here(&self) -> Option<Id> {
        if let Some(here) = self.here.get() {
            return Some(here);
        }
        let scratch = self.scratch.get()?;
        self.projects.borrow().iter().find(|project| project.id == scratch).map(|project| project.machine)
    }

    /// Whether `project` is on another machine than this computer, in the
    /// settings or not (`places::place`).
    fn on_another_machine(&self, project: Id) -> bool {
        let Some(machine) = self.projects.borrow().iter().find(|known| known.id == project).map(|known| known.machine) else { return false };
        places::place(machine, self.here(), &self.other_machines()) != places::Place::Here
    }

    /// The machines other than this computer that Kapelle knows the id of:
    /// those a project can be on.
    fn other_machines(&self) -> Vec<MachineView> {
        let here = self.here();
        self.machines.borrow().iter().filter(|machine| machine.id.is_some() && machine.id != here).cloned().collect()
    }

    /// What the session says of the machine the open thread's project is
    /// on, if it is another.
    fn refresh_thread_machine(&self) {
        let open = self.open.get();
        let known = open.and_then(|id| self.threads.borrow().iter().find(|view| view.thread.id == id).map(|view| (view.thread.project, view.jobs_running)));
        // A thread not sent to yet is in the project it was started in.
        let place = known.or_else(|| open.and(self.new_in.get()).map(|project| (project, 0)));
        let (machines, here) = (self.other_machines(), self.here());
        let machine = place.and_then(|(project, _)| self.projects.borrow().iter().find(|known| known.id == project).map(|project| project.machine));
        let jobs = place.map_or(0, |(_, jobs)| jobs.min(i32::MAX as u32) as i32);
        let shown = match machine.map(|machine| places::place(machine, here, &machines)) {
            Some(places::Place::On(machine)) => (
                machine.name.clone(),
                places::machine_away(machine),
                machine.since as f64,
                if machine.refused { machine.reason.clone().unwrap_or_default() } else { String::new() },
                false,
                jobs,
                machine.show_me.clone(),
            ),
            Some(places::Place::Unknown) => (places::UNKNOWN_MACHINE.to_owned(), true, 0.0, places::UNKNOWN_MACHINE_PROBLEM.to_owned(), true, jobs, String::new()),
            Some(places::Place::Here) | None => (String::new(), false, 0.0, String::new(), false, jobs, String::new()),
        };
        let mut session = self.session.borrow_mut();
        let now = (
            session.thread_machine.clone(),
            session.thread_machine_away,
            session.thread_machine_since,
            session.thread_machine_problem.clone(),
            session.thread_machine_unknown,
            session.thread_jobs,
            session.thread_show_me.clone(),
        );
        if now != shown {
            (
                session.thread_machine,
                session.thread_machine_away,
                session.thread_machine_since,
                session.thread_machine_problem,
                session.thread_machine_unknown,
                session.thread_jobs,
                session.thread_show_me,
            ) = shown;
            session.thread_machine_changed();
        }
    }

    /// The Tests kept by machine name, after the machines are `now`: a
    /// machine renamed (the same id) takes its Test along, one removed lets
    /// go of it.
    fn follow_tests(&self, now: &[MachineView]) {
        let before = self.machines.borrow();
        let mut tests = self.tests.borrow_mut();
        for (name, test) in std::mem::take(&mut *tests) {
            let id = before.iter().find(|machine| machine.name == name).and_then(|machine| machine.id);
            let found = now.iter().find(|machine| machine.name == name).or_else(|| now.iter().find(|machine| id.is_some() && machine.id == id));
            if let Some(machine) = found {
                tests.insert(machine.name.clone(), test);
            }
        }
    }

    /// Tests the machine named `name`: `testing` until it says.
    fn test_machine(&self, name: String) {
        self.tests.borrow_mut().insert(name.clone(), None);
        self.refresh_machines();
        self.send(Command::TestMachine { name });
    }

    /// Asks the machine named `machine` for the folders in `path` (`""`:
    /// its home): `waiting` until it says.
    fn list_folders(&self, machine: String, path: String) {
        let request = Id::new();
        self.folders_asked.set(Some(request));
        self.show_folders(folders_shown(Some(request), &machine, "", &[], "", true));
        self.send(Command::ListFolders { request, machine, path });
    }

    fn show_folders(&self, shown: Value) {
        let mut session = self.session.borrow_mut();
        if session.folders != shown {
            session.folders = shown;
            session.folders_changed();
        }
    }

    /// The sidebar's rows from what the service last said and what is folded.
    fn refresh_sidebar(&self) {
        let profiles = self.profiles();
        let shown = self.shown_profile();
        let rows = {
            let (projects, threads) = profiles::in_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles, shown);
            sidebar::sidebar(&projects, &threads, self.here(), &self.other_machines(), &self.state.borrow().folds, &self.filter.borrow())
        };
        let waiting = profiles::waiting_by_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles);
        let listed: Vec<Value> = profiles
            .iter()
            .map(|profile| {
                let waiting = waiting.get(&profile.id).copied().unwrap_or(0);
                json!({ "id": profile.id.to_string(), "name": profile.name, "activity": profile.activity.clone().unwrap_or_default(), "waiting": waiting })
            })
            .collect();
        let elsewhere = waiting.iter().filter(|(profile, _)| Some(**profile) != shown).map(|(_, count)| *count as i32).sum();
        {
            let mut session = self.session.borrow_mut();
            let (listed, shown) = (Value::Array(listed), shown.map(|id| id.to_string()).unwrap_or_default());
            if session.profiles != listed || session.profile != shown || session.elsewhere_waiting != elsewhere {
                session.profiles = listed;
                session.profile = shown;
                session.elsewhere_waiting = elsewhere;
                session.profiles_changed();
            }
        }
        // A task is counted through its parent, which works and waits while it does (here and in the quit question).
        let working = self.threads.borrow().iter().filter(|view| view.state == ThreadState::Working && !view.is_task()).count() as i32;
        let waiting = self.threads.borrow().iter().filter(|view| view.needs_user && !view.is_task()).count() as i32;
        let question = sidebar::quit_question(&self.threads.borrow(), &self.machines.borrow());
        sync_model(&mut *self.sidebar.borrow_mut(), rows.into_iter().map(SideItem::from).collect());
        let mut session = self.session.borrow_mut();
        if session.working_count != working || session.waiting_count != waiting || session.quit_question != question {
            session.working_count = working;
            session.waiting_count = waiting;
            session.quit_question = question;
            session.counts_changed();
        }
    }

    /// What the session says of the open thread, from what is known of it.
    fn refresh_thread(&self) {
        let known = self.open.get().and_then(|id| self.threads.borrow().iter().find(|view| view.thread.id == id).cloned());
        let defaults = self.settings.borrow().as_ref().map(|s| (s.default_model.clone(), s.default_permission_mode));
        let (thread, options) = match (&known, self.open.get()) {
            (Some(view), _) => {
                // It exists now, whoever made it.
                self.new_in.set(None);
                let state = match view.state {
                    ThreadState::Working => "working",
                    ThreadState::Active => "active",
                    ThreadState::Settled => "settled",
                };
                // A subagent of its own shown is titled by its call.
                let title = match self.view.borrow().focused().map(|call| &call.body) {
                    Some(ItemBody::ToolCall { title, .. }) => title.clone(),
                    _ => view.thread.title.clone(),
                };
                (
                    (
                        view.thread.id.to_string(),
                        title,
                        state,
                        view.thread.project.to_string(),
                        view.needs_user,
                        false,
                        view.thread.session.is_some(),
                    ),
                    Some((view.thread.model.clone(), view.thread.permission_mode)),
                )
            }
            (None, Some(id)) => {
                let project = self.new_in.get().map(|project| project.to_string()).unwrap_or_default();
                // What was picked for it so far stays; else it starts with the defaults.
                let picked = self.picked.borrow().clone();
                ((id.to_string(), "New thread".into(), "", project, false, true, false), picked.or(defaults))
            }
            (None, None) => ((String::new(), String::new(), "", String::new(), false, false, false), defaults),
        };
        *self.picked.borrow_mut() = options.clone();
        // Its last turn's answer is known once the turn has ended.
        let running = known.as_ref().is_some_and(|view| view.turn_running);
        let ops = self.view.borrow_mut().set_running(running);
        self.apply(ops);
        self.refresh_speakers();
        let context = known.as_ref().and_then(|view| view.thread.context).map_or((0, 0), |context| {
            (context.used.min(i32::MAX as u64) as i32, context.window.min(i32::MAX as u64) as i32)
        });
        {
            let mut session = self.session.borrow_mut();
            if (session.context_used, session.context_window) != context {
                (session.context_used, session.context_window) = context;
                session.context_changed();
            }
        }
        self.refresh_commands();
        self.refresh_read_only();
        self.refresh_subagent();
        self.refresh_thread_machine();
        self.refresh_pc_jobs();
        let mut session = self.session.borrow_mut();
        let now = (
            session.thread_id.clone(),
            session.thread_title.clone(),
            session.thread_state.as_str(),
            session.thread_project.clone(),
            session.thread_needs_user,
            session.thread_is_new,
            session.thread_has_session,
        );
        if now != (thread.0.clone(), thread.1.clone(), thread.2, thread.3.clone(), thread.4, thread.5, thread.6) {
            session.thread_id = thread.0;
            session.thread_title = thread.1;
            session.thread_state = thread.2.into();
            session.thread_project = thread.3;
            session.thread_needs_user = thread.4;
            session.thread_is_new = thread.5;
            session.thread_has_session = thread.6;
            session.thread_changed();
        }
        let (model, mode) = match options {
            Some((model, mode)) => (serde_json::to_value(model).unwrap_or_default(), permission_name(mode)),
            None => (Value::Null, String::new()),
        };
        if session.model != model || session.permission_mode != mode {
            session.model = model;
            session.permission_mode = mode;
            session.options_changed();
        }
    }

    /// Asks for a file for the reader: the one `target` means in the open
    /// thread's project.
    fn read_file(&self, target: String) {
        let Some((project, thread)) = self.open_place() else { return };
        let request = Id::new();
        *self.reading.borrow_mut() = Some((request, project, target.clone()));
        self.send(Command::ReadFile { request, project, thread, target });
    }

    /// Shows a thread: its rows come when the service has read it.
    fn open_thread(&self, thread: Id) {
        // The service stops showing the other thread's jobs' output.
        if self.open.replace(Some(thread)) != Some(thread) {
            self.job_outputs.borrow_mut().clear();
            self.refresh_job_outputs();
        }
        self.opening.set(Some(std::time::Instant::now()));
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.picked.borrow_mut() = None;
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
        self.refresh_secrets();
        self.send(Command::OpenThread { thread });
    }

    /// The user picked `thread` (in the sidebar): it is shown itself, not
    /// one of its subagents, and no way back is kept.
    fn pick_thread(&self, thread: Id) {
        // The user goes to it: its notification has done its work. A thread
        // opened otherwise (a profile's, when the activity changes) may be
        // opened with nobody looking, and keeps its notification until the
        // window is looked at (`set_window_active`).
        self.unnotify(thread);
        if self.open.get() != Some(thread) {
            return self.open_thread(thread);
        }
        self.back.set(None);
        if self.view.borrow_mut().set_focus(None) {
            self.focus_changed();
        }
    }

    /// The view shows another subagent, or the thread: its rows are taken
    /// whole, in one reset of the chat's model.
    fn focus_changed(&self) {
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
    }

    /// What is shown now, to come back to.
    fn shown_place(&self) -> Option<Back> {
        Some(Back { thread: self.open.get()?, focus: self.view.borrow().focus() })
    }

    /// Shows the subagent the open thread's call `item` started: the task's
    /// thread if it was a Kapelle task, else its view in the thread. Back
    /// leads to what is shown now.
    fn open_subagent(&self, item: Id) {
        let Some(here) = self.shown_place() else { return };
        let task = self
            .threads
            .borrow()
            .iter()
            .find(|view| view.thread.task.as_ref().is_some_and(|task| task.parent == here.thread && task.item == Some(item)))
            .map(|view| view.thread.id);
        if let Some(task) = task {
            return self.open_task(task);
        }
        if here.focus == Some(item) {
            return;
        }
        // Nothing of the thread's started a subagent so.
        if !self.view.borrow_mut().set_focus(Some(item)) {
            return;
        }
        self.back.set(Some(here));
        self.focus_changed();
    }

    /// Shows the open thread's task `task`; back leads to what is shown now.
    fn open_task(&self, task: Id) {
        let Some(here) = self.shown_place() else { return };
        let ours = self.threads.borrow().iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| link.parent == here.thread));
        if ours {
            self.open_thread(task);
            self.back.set(Some(here));
        }
    }

    /// Leaves a subagent's view: for the place kept, if it is still there,
    /// else for the thread the subagent is of. Gives the subagent left when
    /// its thread stays shown, for showing its row there.
    fn go_back(&self) -> Option<Id> {
        let here = self.shown_place()?;
        let kept = self.back.take().filter(|back| back.thread == here.thread || self.exists(back.thread));
        let parent = || {
            let threads = self.threads.borrow();
            let task = threads.iter().find(|view| view.thread.id == here.thread)?.thread.task.as_ref()?;
            self.exists(task.parent).then_some(Back { thread: task.parent, focus: None })
        };
        let back = kept.or_else(|| here.focus.map(|_| Back { thread: here.thread, focus: None })).or_else(parent)?;
        if back.thread != here.thread {
            self.open_thread(back.thread);
            self.focus_when_open.set(back.focus);
            return None;
        }
        if self.view.borrow_mut().set_focus(back.focus) {
            self.focus_changed();
        }
        here.focus
    }

    /// Shows `item`'s row, opened: in the thread's view or a subagent's of
    /// it, wherever it is. A command in the strip of running work may be
    /// a subagent's or the thread's whatever is shown; to show it, the view
    /// it is in is shown, and back leads to what is shown now.
    fn reveal(&self, item: Id) {
        let place = if self.view.borrow().row_of(item).is_some() { None } else { self.view.borrow().focus_of(item) };
        if let Some(place) = place {
            let here = self.shown_place();
            if self.view.borrow_mut().set_focus(place) {
                self.back.set(if place.is_some() { here } else { None });
                self.focus_changed();
            }
        }
        let ops = self.view.borrow_mut().expand(item);
        self.apply(ops);
    }

    /// Shows no thread.
    fn close_thread(&self) {
        self.open.set(None);
        self.back.set(None);
        self.focus_when_open.set(None);
        self.job_outputs.borrow_mut().clear();
        self.refresh_job_outputs();
        self.new_in.set(None);
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.send(Command::CloseThread);
    }

    /// Shows the output of the open thread's job `job`, or stops showing
    /// it. Shown again, it starts over from the tail the service sends.
    fn watch_job(&self, job: Id, watch: bool) {
        let Some(thread) = self.open.get() else { return };
        if watch {
            self.job_outputs.borrow_mut().insert(job, String::new());
        } else {
            self.job_outputs.borrow_mut().remove(&job);
        }
        self.refresh_job_outputs();
        self.send(Command::WatchJob { thread, job, watch });
    }

    /// The open thread's jobs on another machine that haven't ended; the
    /// output shown of those that have is let go of.
    fn refresh_pc_jobs(&self) {
        let open = self.open.get();
        let jobs: Vec<_> = self
            .threads
            .borrow()
            .iter()
            .find(|view| Some(view.thread.id) == open)
            .map(|view| view.thread.pc_jobs.iter().filter(|job| !job.ended).cloned().collect())
            .unwrap_or_default();
        let before = self.job_outputs.borrow().len();
        self.job_outputs.borrow_mut().retain(|id, _| jobs.iter().any(|job| job.id == *id));
        if self.job_outputs.borrow().len() != before {
            self.refresh_job_outputs();
        }
        let listed = Value::Array(
            jobs.iter()
                .map(|job| json!({ "id": job.id.to_string(), "label": job.label, "command": job.command, "startedAt": job.started_at }))
                .collect(),
        );
        let mut session = self.session.borrow_mut();
        if session.pc_jobs != listed {
            session.pc_jobs = listed;
            session.pc_jobs_changed();
        }
    }

    fn refresh_job_outputs(&self) {
        let shown: serde_json::Map<String, Value> =
            self.job_outputs.borrow().iter().map(|(job, text)| (job.to_string(), Value::String(text.clone()))).collect();
        let shown = Value::Object(shown);
        let mut session = self.session.borrow_mut();
        if session.job_outputs != shown {
            session.job_outputs = shown;
            session.job_outputs_changed();
        }
    }

    /// The profiles as the settings last said.
    fn profiles(&self) -> Vec<Profile> {
        self.settings.borrow().as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()
    }

    /// The profile shown: the one last picked, or the first.
    fn shown_profile(&self) -> Option<Id> {
        profiles::resolve(&self.profiles(), self.state.borrow().profile)
    }

    /// The profile a thread is listed in.
    fn profile_of_thread(&self, thread: Id) -> Option<Id> {
        let threads = self.threads.borrow();
        let view = threads.iter().find(|view| view.thread.id == thread)?;
        let projects = self.projects.borrow();
        profiles::of_thread(&self.profiles(), &view.thread, projects.iter().find(|project| project.id == view.thread.project))
    }

    /// `thread`, or if it is a task its parent: a task isn't opened from the
    /// sidebar's memory, which has no row for it. `None` when the parent is
    /// gone.
    fn outside_tasks(&self, thread: Id) -> Option<Id> {
        let threads = self.threads.borrow();
        match threads.iter().find(|view| view.thread.id == thread).and_then(|view| view.thread.task.as_ref()) {
            Some(task) => threads.iter().any(|view| view.thread.id == task.parent).then_some(task.parent),
            None => Some(thread),
        }
    }

    /// The profile a new thread, not sent to yet, will be in: its project's,
    /// or for a scratch chat the one shown.
    fn profile_of_unsent(&self, project: Id) -> Option<Id> {
        let projects = self.projects.borrow();
        match projects.iter().find(|known| known.id == project) {
            Some(known) if !known.scratch => profiles::of_project(&self.profiles(), known),
            _ => self.shown_profile(),
        }
    }

    /// Shows `profile`'s projects, and the thread it had open when another
    /// was shown. What is open now is remembered by the profile it is in
    /// (its project may have moved since it was opened); if that is
    /// `profile`, it stays open.
    fn show_profile(&self, profile: Id) {
        let shown = self.shown_profile();
        if shown == Some(profile) || !self.profiles().iter().any(|known| known.id == profile) {
            return;
        }
        let open = self.open.get();
        let open_in = match (open, self.new_in.get()) {
            (Some(thread), _) if self.threads.borrow().iter().any(|view| view.thread.id == thread) => {
                let of = self.profile_of_thread(thread);
                if let Some(of) = of {
                    self.state.borrow_mut().open_threads.insert(of, thread);
                    self.unsent_open.borrow_mut().remove(&of);
                }
                of
            }
            (Some(thread), Some(project)) => {
                let of = self.profile_of_unsent(project);
                if let Some(of) = of {
                    self.unsent_open.borrow_mut().insert(of, (thread, project));
                    self.state.borrow_mut().open_threads.remove(&of);
                }
                of
            }
            _ => None,
        };
        self.state.borrow_mut().profile = Some(profile);
        self.save_state();
        if open.is_none() || open_in != Some(profile) {
            let unsent = self.unsent_open.borrow_mut().remove(&profile);
            let remembered = self.state.borrow().open_threads.get(&profile).copied();
            let known = remembered.and_then(|thread| self.outside_tasks(thread)).filter(|thread| self.profile_of_thread(*thread) == Some(profile));
            match (unsent, known) {
                (Some((thread, project)), _) => {
                    self.open_thread(thread);
                    self.new_in.set(Some(project));
                    self.refresh_thread();
                }
                (None, Some(thread)) => self.open_thread(thread),
                (None, None) if open.is_some() => self.close_thread(),
                (None, None) => {}
            }
        }
        self.refresh_sidebar();
    }

    /// The profile Plasma's activity picks is shown as Kapelle starts, once
    /// the profiles and the threads are both known.
    fn apply_start_activity(&self) {
        if self.activity_applied.get() || !self.sidebar_known.get() || self.profiles().is_empty() {
            return;
        }
        self.activity_applied.set(true);
        let activity = self.activity.borrow().clone();
        if let Some(activity) = activity {
            self.activity_changed(activity);
        }
    }

    /// The user closed the open thread: the profile shown has none open.
    fn forget_open(&self) {
        if let Some(shown) = self.shown_profile() {
            self.state.borrow_mut().open_threads.remove(&shown);
            self.unsent_open.borrow_mut().remove(&shown);
            self.save_state();
        }
    }

    /// Plasma's current activity is `activity` now: its profile, if one is
    /// tied to it, is shown.
    fn activity_changed(&self, activity: String) {
        let profile = profiles::for_activity(&self.profiles(), &activity);
        *self.activity.borrow_mut() = Some(activity);
        if let Some(profile) = profile {
            self.show_profile(profile);
        }
    }

    /// Replaces the chat's rows with the view's (newest first: see
    /// `newest_first`).
    fn reset_chat(&self) {
        let rows: Vec<ChatItem> = self.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect();
        let mut chat = self.chat.borrow_mut();
        chat.stage(rows);
        chat.reset();
    }

    /// Makes the changes to the chat's rows that the view worked out.
    fn apply(&self, ops: Vec<RowOp>) {
        let mut chat = self.chat.borrow_mut();
        for op in ops {
            let len = chat.len();
            match newest_first(op, len) {
                RowOp::Set(at, row) => {
                    chat.set(at, row.into());
                }
                RowOp::Insert(at, row) => chat.insert(at, row.into()),
                RowOp::Remove(at) => {
                    chat.remove(at);
                }
            }
        }
    }

    fn save_state(&self) {
        let text = serde_json::to_string_pretty(&*self.state.borrow()).unwrap_or_default();
        let saved = self.ui_file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.ui_file, text));
        if let Err(err) = saved {
            log::warn!("couldn't save {}: {err}", self.ui_file.display());
        }
    }
}

fn load_state(path: &Path) -> UiState {
    std::fs::read(path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

/// Whether an item asks the user something: a question or an approval.
fn asks(body: &ItemBody) -> bool {
    matches!(body, ItemBody::Question { .. } | ItemBody::Approval { .. })
}

fn id(text: &str) -> Option<Id> {
    text.parse().ok()
}

/// A folder as a dialog hands it over (`file:///a%20b`), as a path.
fn path_from_url(url: &str) -> PathBuf {
    let Some(rest) = url.strip_prefix("file://") else { return url.into() };
    let mut bytes = Vec::with_capacity(rest.len());
    let mut rest = rest.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |pair: &[u8]| std::str::from_utf8(pair).ok().and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (first, tail.get(..2).and_then(hex)) {
            (b'%', Some(byte)) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned().into()
}

/// Threads opened with "+" and not sent to yet, by project (Scratch's by
/// profile). "+" on the same project gives the same thread again, so that
/// what was typed for it before looking elsewhere is still its draft.
#[derive(Default)]
struct NewThreads {
    by_project: std::collections::HashMap<Id, Id>,
}

impl NewThreads {
    /// The thread "+" opens in `project`. `exists`: whether a thread has
    /// been sent to, and so is no longer new.
    fn for_project(&mut self, project: Id, exists: impl Fn(Id) -> bool) -> Id {
        match self.by_project.get(&project) {
            Some(thread) if !exists(*thread) => *thread,
            _ => {
                let thread = Id::new();
                self.by_project.insert(project, thread);
                thread
            }
        }
    }
}

// ---- From the service's thread to Qt's

enum UiEvent {
    Service(Event),
    /// A thread was read: its rows, built where they were read.
    Opened { thread: Id, view: Box<ChatView> },
    /// A file was read: what the service said, and for a Markdown file
    /// its rows, built where it was read.
    File {
        request: Id,
        path: PathBuf,
        display: String,
        line: Option<u32>,
        markdown: bool,
        body: FileBody,
        rows: Vec<ReaderRow>,
    },
    /// Another Kapelle on this data started, with a request.
    Instance(instance::Request),
}

/// Adds `event` to what waits for the Qt thread. A job's output joins the
/// piece of the same job still waiting, when only other jobs' output came
/// after it: the window takes it in at once rather than a piece at a time.
fn enqueue(queue: &mut Vec<UiEvent>, event: UiEvent) {
    if let UiEvent::Service(Event::JobOutput { thread, job, text }) = &event {
        for waiting in queue.iter_mut().rev() {
            match waiting {
                UiEvent::Service(Event::JobOutput { thread: held_thread, job: held_job, text: held }) if held_thread == thread && held_job == job => {
                    held.push_str(text);
                    return;
                }
                UiEvent::Service(Event::JobOutput { .. }) => {}
                _ => break,
            }
        }
    }
    queue.push(event);
}

/// Applies what the service says, on the Qt thread.
pub struct Pump {
    queue: Arc<Mutex<Vec<UiEvent>>>,
    scheduled: Arc<AtomicBool>,
    ui: Rc<Ui>,
}

#[qobject(NoQmlElement)]
impl Pump {
    #[qslot]
    fn pump(&self) {
        self.scheduled.store(false, Ordering::Release);
        let events = std::mem::take(&mut *self.queue.lock().unwrap());
        for event in events {
            self.ui.handle(event);
        }
    }
}

// ---- What QML calls

pub struct Backend {
    session: Rc<RefCell<Session>>,
    sidebar: Rc<RefCell<SidebarModel>>,
    chat: Rc<RefCell<ChatModel>>,
    reader: Rc<RefCell<ReaderModel>>,
    ui: Rc<Ui>,
    _pump: Rc<RefCell<Pump>>,
}

impl Default for Backend {
    fn default() -> Backend {
        let start = START.lock().unwrap().take().expect("ui::START must be set before QML loads");
        let session = Session::default_with_attached_qobject();
        let sidebar = SidebarModel::default_with_attached_qobject();
        let chat = ChatModel::default_with_attached_qobject();
        let reader = ReaderModel::default_with_attached_qobject();
        let ui = Rc::new(Ui {
            open_file: RefCell::new(start.open_file),
            send_first: RefCell::new(start.send),
            attach_first: RefCell::new(start.attach),
            open_newest: Cell::new(start.open_newest),
            ..Ui::new(session.clone(), sidebar.clone(), chat.clone(), reader.clone(), start.ui_file)
        });

        let queue: Arc<Mutex<Vec<UiEvent>>> = Arc::default();
        let scheduled = Arc::new(AtomicBool::new(false));
        let pump = Rc::new(RefCell::new(Pump { queue: queue.clone(), scheduled: scheduled.clone(), ui: ui.clone() }));
        Pump::attach_qobject(&pump);
        // Posts `pump` to the Qt thread. A panic in it must not unwind into
        // Qt's event loop: it is caught here and said.
        let handle = pump.borrow().get_thread_handle();
        let deliver: Arc<dyn Fn(UiEvent) + Send + Sync> = Arc::new(move |event: UiEvent| {
            enqueue(&mut queue.lock().unwrap(), event);
            if !scheduled.swap(true, Ordering::AcqRel) {
                handle.invoke(|pump| {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pump.pump())).is_err() {
                        eprintln!("kapelle: applying the service's events panicked; the ones it held are lost");
                    }
                });
            }
        });
        let sink: EventSink = {
            let deliver = deliver.clone();
            Arc::new(move |event| {
                deliver(match event {
                    // Parsed here, on the service's thread, so that opening a
                    // long thread doesn't hold up the window.
                    Event::ThreadOpened { thread, items, queue } => {
                        UiEvent::Opened { thread, view: Box::new(ChatView::open("", items, queue)) }
                    }
                    Event::FileOpened { request, path, display, line, markdown, body } => {
                        let rows = match &body {
                            FileBody::Text { text } if markdown => reader::reader_rows(text),
                            _ => Vec::new(),
                        };
                        UiEvent::File { request, path, display, line, markdown, body, rows }
                    }
                    event => UiEvent::Service(event),
                });
            })
        };
        let started = match start.service {
            Backing::Local(config) => service::spawn(config, sink),
            Backing::Remote { host, identity, name } => {
                {
                    let mut session = ui.session.borrow_mut();
                    session.remote_host = host.name.clone();
                    session.remote_state = format!("Connecting to {}…", host.name);
                }
                kapelle_core::access::client::spawn(host, identity, name, sink)
            }
        };
        match started {
            Ok(service) => *ui.commands.borrow_mut() = Some(service),
            Err(err) => ui.set_problem(format!("Kapelle couldn't start: {err}")),
        }
        if let Some(instance) = start.instance {
            instance.serve(move |request| deliver(UiEvent::Instance(request)));
        }
        // Profiles follow Plasma's activity.
        *ui.activity.borrow_mut() = crate::activities::current();
        let weak = Rc::downgrade(&ui);
        crate::activities::watch(move |activity| {
            if let Some(ui) = weak.upgrade() {
                ui.activity_changed(activity);
            }
        });
        Backend { session, sidebar, chat, reader, ui, _pump: pump }
    }
}

#[qobject(Singleton, ConvertToCamelCase)]
impl Backend {
    qproperty!("session", Member = session, Constant);
    qproperty!("sidebar", Member = sidebar, Constant);
    qproperty!("chat", Member = chat, Constant);
    qproperty!("readerRows", Member = reader, Constant);

    // -- Projects

    #[qslot]
    fn add_project(&self, url: String) {
        self.ui.send(Command::AddProject { path: path_from_url(&url), profile: self.ui.shown_profile(), machine: None });
    }

    #[qslot]
    fn rename_project(&self, project: String, title: String) {
        if let Some(project) = id(&project) {
            self.ui.send(Command::RenameProject { project, title });
        }
    }

    /// `color`: 0 to 7.
    #[qslot]
    fn set_project_color(&self, project: String, color: i32) {
        if let (Some(project), Ok(color)) = (id(&project), u8::try_from(color)) {
            self.ui.send(Command::SetProjectColor { project, color });
        }
    }

    #[qslot]
    fn remove_project(&self, project: String) {
        if let Some(project) = id(&project) {
            self.ui.send(Command::RemoveProject { project });
        }
    }

    /// How many threads a project has, for the question before removing it:
    /// those the sidebar shows, its tasks going with their parents.
    #[qslot]
    fn thread_count(&self, project: String) -> i32 {
        id(&project).map_or(0, |project| self.ui.threads_shown_in(project) as i32)
    }

    /// Narrows the sidebar to the threads whose title or project's title
    /// holds every word of `text`; empty for all of them.
    #[qslot]
    fn set_filter(&self, text: String) {
        let filtering = !text.trim().is_empty();
        *self.ui.filter.borrow_mut() = text;
        {
            let mut session = self.ui.session.borrow_mut();
            if session.filtering != filtering {
                session.filtering = filtering;
                session.filter_changed();
            }
        }
        self.ui.refresh_sidebar();
    }

    /// Folds or unfolds a project, or a project's "Settled" group. Not while
    /// filtering: everything with a match is open then, and folding comes
    /// back as it was.
    #[qslot]
    fn toggle_fold(&self, row: String) {
        if self.ui.session.borrow().filtering {
            return;
        }
        let Some((what, project)) = row.split_once(':').and_then(|(what, project)| Some((what, id(project)?))) else { return };
        {
            let mut state = self.ui.state.borrow_mut();
            let folds = &mut state.folds;
            let set = match what {
                "project" => &mut folds.closed_projects,
                "settled" => &mut folds.open_settled,
                _ => return,
            };
            if !set.remove(&project) {
                set.insert(project);
            }
        }
        self.ui.save_state();
        self.ui.refresh_sidebar();
    }

    // -- Notifications

    /// The chat came into view or went out of it: the window is in front
    /// with no layer over the chat, or not.
    #[qslot]
    fn set_window_active(&self, active: bool) {
        self.ui.set_window_active(active);
    }

    /// A notification was clicked, with the activation token it came with
    /// (empty if none).
    #[qslot]
    fn open_notified(&self, thread: String, token: String) {
        if let Some(thread) = id(&thread) {
            self.ui.open_notified(thread, Some(token).filter(|token| !token.is_empty()));
        }
    }

    // -- Profiles

    /// Shows another profile's projects; until the activity changes again.
    #[qslot]
    fn show_profile(&self, profile: String) {
        if let Some(profile) = id(&profile) {
            self.ui.show_profile(profile);
        }
    }

    #[qslot]
    fn move_project(&self, project: String, profile: String) {
        if let (Some(project), Some(profile)) = (id(&project), id(&profile)) {
            self.ui.send(Command::MoveProject { project, profile });
        }
    }

    /// A scratch chat to another profile.
    #[qslot]
    fn move_thread(&self, thread: String, profile: String) {
        if let (Some(thread), Some(profile)) = (id(&thread), id(&profile)) {
            self.ui.send(Command::MoveThread { thread, profile });
        }
    }

    #[qslot]
    fn add_profile(&self, name: String) {
        self.ui.send(Command::AddProfile { name });
    }

    #[qslot]
    fn rename_profile(&self, profile: String, name: String) {
        if let Some(profile) = id(&profile) {
            self.ui.send(Command::RenameProfile { profile, name });
        }
    }

    #[qslot]
    fn remove_profile(&self, profile: String) {
        if let Some(profile) = id(&profile) {
            self.ui.send(Command::RemoveProfile { profile });
        }
    }

    /// `activity`: an activity's id; empty for none.
    #[qslot]
    fn set_profile_activity(&self, profile: String, activity: String) {
        if let Some(profile) = id(&profile) {
            let activity = Some(activity).filter(|activity| !activity.is_empty());
            self.ui.send(Command::SetProfileActivity { profile, activity });
        }
    }

    // -- Other machines: each change is the service's, which says what is
    // wrong with it (`problem`) or tells the machines again.

    /// `data`: the data used there; empty for `default`.
    #[qslot]
    fn add_machine(&self, name: String, ssh: String, data: String) {
        self.ui.send(Command::AddMachine { name, ssh, data: Some(data).filter(|data| !data.trim().is_empty()) });
    }

    /// The machine named `name` named `new_name`, reached by `ssh`, using
    /// `data` there (empty: `default`).
    #[qslot]
    fn edit_machine(&self, name: String, new_name: String, ssh: String, data: String) {
        self.ui.send(Command::EditMachine { name, new_name, ssh, data: Some(data).filter(|data| !data.trim().is_empty()) });
    }

    #[qslot]
    fn remove_machine(&self, name: String) {
        self.ui.send(Command::RemoveMachine { name });
    }

    /// What it is, asked through its link: its `test` in `machines`.
    #[qslot]
    fn test_machine(&self, name: String) {
        self.ui.test_machine(name);
    }

    #[qslot]
    fn reconnect_machine(&self, name: String) {
        self.ui.send(Command::ReconnectMachine { name });
    }

    // -- Remote access

    #[qslot]
    fn set_remote_access(&self, enabled: bool, listen: String, relay: String) {
        let given = |address: String| Some(address.trim().to_string()).filter(|address| !address.is_empty());
        self.ui.send(Command::SetRemoteAccess { enabled, listen: given(listen), relay: given(relay) });
    }

    /// The password shown the relay; empty: none.
    #[qslot]
    fn set_relay_password(&self, password: String) {
        self.ui.send(Command::SetRelayPassword { password: Some(Secret(password)).filter(|password| !password.expose().is_empty()) });
    }

    #[qslot]
    fn pair_device(&self) {
        self.ui.send(Command::PairDevice);
    }

    #[qslot]
    fn cancel_pairing(&self) {
        self.ui.send(Command::CancelPairing);
    }

    #[qslot]
    fn remove_device(&self, key: String) {
        self.ui.send(Command::RemoveDevice { key });
    }

    #[qslot]
    fn pair_with_host(&self, link: String) {
        self.ui.send(Command::PairWithHost { link });
    }

    #[qslot]
    fn remove_remote_host(&self, name: String) {
        self.ui.send(Command::RemoveRemoteHost { name });
    }

    /// Opens a window on the other Kapelle named `name`: this program again, as its client.
    #[qslot]
    fn open_remote_host(&self, name: String) {
        let program = std::env::current_exe().unwrap_or_else(|_| "kapelle".into());
        let data = DATA_NAME.get().cloned().unwrap_or_else(|| "default".into());
        let started = std::process::Command::new(program)
            .args(["--data", &data, "--remote", &name])
            .stdin(std::process::Stdio::null())
            .spawn();
        match started {
            // Waited for, so it leaves nothing behind when it closes.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(err) => self.ui.set_problem(format!("Couldn't open a window on {name}: {err}")),
        }
    }

    /// The machine named `name`, refused because another computer answered
    /// there, is that computer from now on, with its projects.
    #[qslot]
    fn accept_machine(&self, name: String) {
        self.ui.send(Command::AcceptMachine { name });
    }

    /// The folders in `path` on the machine named `machine` (`""`: its
    /// home): the session's `folders`.
    #[qslot]
    fn list_folders(&self, machine: String, path: String) {
        self.ui.list_folders(machine, path);
    }

    /// The folder `path` on the machine named `machine` as a project, in
    /// the profile shown.
    #[qslot]
    fn add_project_on(&self, machine: String, path: String) {
        self.ui.send(Command::AddProject { path: path.into(), profile: self.ui.shown_profile(), machine: Some(machine) });
    }

    /// The folder `path` is in: `/a/b` → `/a`.
    #[qslot]
    fn parent_folder(&self, path: String) -> String {
        parent_folder(&path)
    }

    /// Asks Plasma for its activities, for tying profiles to: the session's
    /// `activities`, empty without its activity manager.
    #[qslot]
    fn load_activities(&self) {
        let listed = Value::Array(crate::activities::list().into_iter().map(|activity| json!({ "id": activity.id, "name": activity.name })).collect());
        let mut session = self.session.borrow_mut();
        session.activities = listed;
        session.activities_changed();
    }

    /// The sidebar put away, or brought back, by the user.
    #[qslot]
    fn set_sidebar_hidden(&self, hidden: bool) {
        if self.ui.state.borrow().sidebar_hidden == hidden {
            return;
        }
        self.ui.state.borrow_mut().sidebar_hidden = hidden;
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.sidebar_hidden = hidden;
        session.layout_changed();
    }

    /// The sidebar's width as dragged, in pixels.
    #[qslot]
    fn set_sidebar_width(&self, width: i32) {
        let Ok(width) = u32::try_from(width) else { return };
        if width == 0 || self.ui.state.borrow().sidebar_width == Some(width) {
            return;
        }
        self.ui.state.borrow_mut().sidebar_width = Some(width);
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.sidebar_width = width as i32;
        session.layout_changed();
    }

    /// A provider's limits in the usage meter folded to one line, or opened.
    #[qslot]
    fn set_usage_folded(&self, provider: String, folded: bool) {
        let changed = {
            let mut state = self.ui.state.borrow_mut();
            if folded { state.folded_usage.insert(provider) } else { state.folded_usage.remove(&provider) }
        };
        if !changed {
            return;
        }
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.folded_usage = json!(self.ui.state.borrow().folded_usage);
        session.layout_changed();
    }

    // -- Threads

    /// The user picked a thread: it is shown itself, not one of its subagents.
    #[qslot]
    fn open_thread(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.pick_thread(thread);
        }
    }

    /// Shows the subagent the open thread's call `item` started, in a view
    /// of its own: see `Ui::open_subagent`.
    #[qslot]
    fn open_subagent(&self, item: String) {
        if let Some(item) = id(&item) {
            self.ui.open_subagent(item);
        }
    }

    /// Shows the open thread's task `thread` (a line of the running-work strip).
    #[qslot]
    fn open_task(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.open_task(thread);
        }
    }

    /// Stops the open thread's task `thread`.
    #[qslot]
    fn stop_task(&self, thread: String) {
        let Some(task) = id(&thread) else { return };
        let open = self.ui.open.get();
        let ours = self.ui.threads.borrow().iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| Some(link.parent) == open));
        if ours {
            self.ui.send(Command::Stop { thread: task });
        }
    }

    /// Leaves a subagent's view. Gives the item of the subagent left when
    /// its thread stays shown, for showing its row; empty otherwise.
    #[qslot]
    fn go_back(&self) -> String {
        self.ui.go_back().map(|item| item.to_string()).unwrap_or_default()
    }

    /// An empty chat in a project; the thread is made by its first message.
    #[qslot]
    fn new_thread(&self, project: String) {
        let Some(project) = id(&project) else { return };
        // Scratch is one project for every profile: each has its own new chat.
        let key = match self.ui.shown_profile() {
            Some(profile) if self.ui.scratch.get() == Some(project) => profile,
            _ => project,
        };
        let thread = {
            let threads = self.ui.threads.borrow();
            self.ui.new_threads.borrow_mut().for_project(key, |thread| threads.iter().any(|view| view.thread.id == thread))
        };
        self.ui.open_thread(thread);
        self.ui.new_in.set(Some(project));
        self.ui.refresh_thread();
    }

    /// An empty scratch chat: a folder of its own is made by its first message.
    #[qslot]
    fn new_scratch_chat(&self) {
        if let Some(scratch) = self.ui.scratch.get() {
            self.new_thread(scratch.to_string());
        }
    }

    #[qslot]
    fn close_thread(&self) {
        self.ui.close_thread();
        self.ui.forget_open();
    }

    /// The user's message for the open thread, with the images pasted into
    /// it (`[{mediaType, data}]`), the files attached to it (`[{name, data}]`)
    /// and what is picked for it. A command Kapelle carries out itself
    /// (`/model`, `/effort`, `/clear`, `/rename`) is carried out instead.
    #[qslot]
    fn send(&self, text: String, images: Value, files: Value) {
        let Some(thread) = self.ui.open.get() else { return };
        let images = pasted_images(images);
        let files = attached_files(files);
        let failed = |text: String, message: String, images: &[PastedImage], files: &[AttachedFile]| {
            self.session.borrow_mut().send_failed(text, message, held_images(images), held_files(files));
        };
        // An agent's own subagent shown: it is the thread's, and takes nothing.
        if self.ui.view.borrow().focus().is_some() {
            let reason = self.session.borrow().read_only_reason.clone();
            return failed(text, reason, &images, &files);
        }
        if let Some(local) = local_command(&text) {
            if !images.is_empty() || !files.is_empty() {
                let command = text.split_whitespace().next().unwrap_or_default().to_string();
                let what = if files.is_empty() { "Images" } else { "Attached files" };
                return failed(text, format!("{what} can't go with {command}."), &images, &files);
            }
            return self.run_local(thread, text, local);
        }
        let project = self
            .ui
            .threads
            .borrow()
            .iter()
            .find(|view| view.thread.id == thread)
            .map(|view| view.thread.project)
            .or(self.ui.new_in.get());
        let picked = self.ui.picked.borrow().clone();
        match (project, picked) {
            (Some(project), Some((model, permission_mode))) => {
                let profile = self.ui.shown_profile();
                self.ui.send(Command::Send { thread, project, text, images, files, model, permission_mode, profile });
            }
            _ => failed(text, "Kapelle isn't ready yet.".into(), &images, &files),
        }
    }

    #[qslot]
    fn stop(&self) {
        if let Some(thread) = self.ui.open.get() {
            self.ui.send(Command::Stop { thread });
        }
    }

    /// Stops the open thread's job `job` on its machine; the agent is told
    /// in the job's note.
    #[qslot]
    fn stop_job(&self, job: String) {
        if let (Some(thread), Some(job)) = (self.ui.open.get(), id(&job)) {
            self.ui.send(Command::StopJob { thread, job });
        }
    }

    /// Starts the open thread's job `job` again on its machine, its window
    /// here ("Show me").
    #[qslot]
    fn show_job(&self, job: String) {
        if let (Some(thread), Some(job)) = (self.ui.open.get(), id(&job)) {
            self.ui.send(Command::ShowJob { thread, job });
        }
    }

    /// Shows the output of the open thread's job `job` in the session's
    /// `jobOutputs`, or stops showing it.
    #[qslot]
    fn watch_job(&self, job: String, watch: bool) {
        if let Some(job) = id(&job) {
            self.ui.watch_job(job, watch);
        }
    }

    #[qslot]
    fn settle(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::Settle { thread });
        }
    }

    #[qslot]
    fn unsettle(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::Unsettle { thread });
        }
    }

    #[qslot]
    fn rename_thread(&self, thread: String, title: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::RenameThread { thread, title });
        }
    }

    #[qslot]
    fn regenerate_title(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::RegenerateTitle { thread });
        }
    }

    #[qslot]
    fn delete_thread(&self, thread: String) {
        let Some(thread) = id(&thread) else { return };
        if self.ui.open.get() == Some(thread) {
            self.close_thread();
        }
        self.ui.send(Command::DeleteThread { thread });
    }

    // -- The chat's rows

    /// Opens or closes a tool call or reasoning.
    #[qslot]
    fn toggle_row(&self, item: String) {
        if let Some(item) = id(&item) {
            let ops = self.ui.view.borrow_mut().toggle(item);
            self.ui.apply(ops);
        }
    }

    /// Shows a tool call's row, opened, wherever it is (`Ui::reveal`).
    #[qslot]
    fn expand_row(&self, item: String) {
        if let Some(item) = id(&item) {
            self.ui.reveal(item);
        }
    }

    /// Where an item's row is in the chat; -1 if it has none.
    #[qslot]
    fn row_index(&self, item: String) -> i32 {
        let view = self.ui.view.borrow();
        let rows = self.ui.chat.borrow().len();
        id(&item).and_then(|item| view.row_of(item)).and_then(|at| rows.checked_sub(at + 1)).map_or(-1, |at| at as i32)
    }

    /// Shows all of a tool's output.
    #[qslot]
    fn show_all(&self, item: String) {
        if let Some(item) = id(&item) {
            let ops = self.ui.view.borrow_mut().show_all(item);
            self.ui.apply(ops);
        }
    }

    /// A message's Markdown, for copying; empty for anything else.
    #[qslot]
    fn message_markdown(&self, item: String) -> String {
        id(&item).and_then(|item| self.ui.view.borrow().markdown_of(item)).unwrap_or_default()
    }

    /// Text selected in the chat, for the middle button to paste.
    #[qslot]
    fn set_selection_clipboard(&self, text: String) {
        crate::clipboard::set_selection(&text);
    }

    /// A row of the chat by its place in the list, as `{kind, text}`: for
    /// copying a selection over rows that are out of view. Null past the end.
    #[qslot]
    fn chat_row(&self, index: i32) -> Value {
        let chat = self.ui.chat.borrow();
        usize::try_from(index).ok().and_then(|at| chat.items().get(at)).map_or(Value::Null, |row| json!({"kind": row.kind, "text": row.text}))
    }

    /// `answers`: an object, by question text, of the labels chosen or one
    /// free text.
    #[qslot]
    fn answer_question(&self, item: String, answers: Value) {
        let (Some(thread), Some(item)) = (self.ui.open.get(), id(&item)) else { return };
        if let Ok(answers) = serde_json::from_value(answers) {
            self.ui.send(Command::AnswerQuestion { thread, item, answers });
        }
    }

    /// The user types the value of the secret `ask` asks for and gives it.
    #[qslot]
    fn give_secret(&self, ask: String, value: String) {
        self.ui.give_secret(&ask, value);
    }

    #[qslot]
    fn refuse_secret(&self, ask: String) {
        if let (Some(thread), Some(ask)) = (self.ui.open.get(), id(&ask)) {
            self.ui.send(Command::RefuseSecret { thread, ask });
        }
    }

    #[qslot]
    fn answer_approval(&self, item: String, allow: bool) {
        if let (Some(thread), Some(item)) = (self.ui.open.get(), id(&item)) {
            self.ui.send(Command::AnswerApproval { thread, item, allow });
        }
    }

    // -- The reader

    /// Opens the file a link means (`src/ui.rs:42`) in the reader; a path
    /// that isn't absolute is in the open thread's project.
    #[qslot]
    fn open_file(&self, target: String) {
        self.ui.read_file(target);
    }

    /// Reads the reader's file again.
    #[qslot]
    fn reload_file(&self) {
        let target = self.ui.reading.borrow().as_ref().map(|(_, _, target)| target.clone());
        if let Some(target) = target {
            self.ui.read_file(target);
        }
    }

    /// A passage of the reader's file as a quote for a message.
    #[qslot]
    fn mention_text(&self, first_line: i32, last_line: i32, selected: String) -> String {
        let display = self.session.borrow().reader_display.clone();
        files::mention(&display, first_line.max(1) as u32, last_line.max(1) as u32, &selected)
    }

    // -- What the next message goes with

    /// `choice`: `{provider, model, options}`.
    #[qslot]
    fn set_model(&self, choice: Value) {
        let Ok(model) = serde_json::from_value::<ModelChoice>(choice) else { return };
        let mode = self.ui.picked.borrow().as_ref().map_or(PermissionMode::FullAccess, |(_, mode)| *mode);
        self.pick(model, mode);
    }

    /// `mode`: `fullAccess`, `acceptEdits` or `ask`.
    #[qslot]
    fn set_permission_mode(&self, mode: String) {
        let Ok(mode) = serde_json::from_value::<PermissionMode>(json!(mode)) else { return };
        let Some(model) = self.ui.picked.borrow().as_ref().map(|(model, _)| model.clone()) else { return };
        self.pick(model, mode);
    }

    // -- Messages waiting their turn

    #[qslot]
    fn send_queued_now(&self, queued: String) {
        if let (Some(thread), Some(queued)) = (self.ui.open.get(), id(&queued)) {
            self.ui.send(Command::SendQueuedNow { thread, queued });
        }
    }

    #[qslot]
    fn remove_queued(&self, queued: String) {
        if let (Some(thread), Some(queued)) = (self.ui.open.get(), id(&queued)) {
            self.ui.send(Command::RemoveQueued { thread, queued });
        }
    }

    /// Takes a waiting message out of the queue and hands back its text,
    /// for editing in the composer.
    #[qslot]
    fn take_queued(&self, queued: String) -> String {
        let text = self
            .ui
            .view
            .borrow()
            .rows()
            .into_iter()
            .find(|row| row.kind == RowKind::Queued && row.item == queued)
            .map(|row| row.text)
            .unwrap_or_default();
        self.remove_queued(queued);
        text
    }

    // -- Importing from T3 Code

    /// Asks for T3 Code's chats; `t3Chats` or `t3Problem` follow. What the
    /// last import said is forgotten.
    #[qslot]
    fn list_t3_chats(&self) {
        {
            let mut session = self.session.borrow_mut();
            if !session.t3_done.is_empty() || !session.t3_problem.is_empty() {
                session.t3_done.clear();
                session.t3_problem.clear();
                session.t3_changed();
            }
        }
        self.ui.send(Command::ListT3Chats);
    }

    /// Imports T3 Code's chats `chats` (their ids, a string array).
    #[qslot]
    fn import_t3_chats(&self, chats: Value) {
        let Ok(chats) = serde_json::from_value::<Vec<String>>(chats) else { return };
        if chats.is_empty() || self.session.borrow().t3_importing {
            return;
        }
        {
            let mut session = self.session.borrow_mut();
            session.t3_importing = true;
            session.t3_progress = import_progress(0, chats.len());
            session.t3_done.clear();
            session.t3_changed();
        }
        self.ui.send(Command::ImportT3Chats { chats, profile: self.ui.shown_profile() });
    }

    // -- Settings

    /// Shows or hides a provider's limits in the usage meter.
    #[qslot]
    fn set_usage_shown(&self, provider: String, shown: bool) {
        self.ui.send(Command::SetUsageShown { provider, shown });
    }

    /// The chat's text size in points; 0 for the system's.
    #[qslot]
    fn set_text_size(&self, size: i32) {
        self.ui.send(Command::SetTextSize { size: u32::try_from(size).ok().filter(|size| *size > 0) });
    }

    /// Files picked or dropped (`file://` URLs), ready for the composer to
    /// hold: `{images: [{mediaType, data, url}], files: [{name, size, data}],
    /// problem}`.
    #[qslot]
    fn attach_files(&self, urls: Value) -> Value {
        let urls = urls.as_array().cloned().unwrap_or_default();
        attach_paths(urls.iter().filter_map(Value::as_str).map(path_from_url), crate::clipboard::image_file)
    }

    /// The files Kapelle was started to attach (`--attach`), once: paths,
    /// for `attachFiles`.
    #[qslot]
    fn take_start_files(&self) -> Value {
        json!(self.ui.attach_first.take())
    }

    /// The clipboard's image, ready for the composer to hold
    /// (`{mediaType, data, url}`); `null` when it holds none.
    #[qslot]
    fn paste_image(&self) -> Value {
        crate::clipboard::image().map_or(Value::Null, pasted_image)
    }

    /// An image of the open thread's project, `target` as its Markdown
    /// wrote it: `{url}` or `{problem}` when it has been read, else `{}`
    /// and `imageReady` follows.
    #[qslot]
    fn image(&self, target: String) -> Value {
        let Some(place) = self.ui.open_place() else { return json!({"problem": "has no project"}) };
        let key = (place, target);
        let known = self.ui.images.borrow().read.get(&key).cloned();
        match known {
            Some(Ok(url)) => json!({"url": url}),
            Some(Err(problem)) => json!({"problem": problem}),
            None => {
                if self.ui.images.borrow_mut().asked.insert(key.clone()) {
                    self.ui.send(Command::ReadImage { project: place.0, thread: place.1, target: key.1 });
                }
                json!({})
            }
        }
    }

    /// `choice`: the `ModelChoice` that writes titles, or null for none.
    #[qslot]
    fn set_title_model(&self, choice: Value) {
        let model = serde_json::from_value::<Option<ModelChoice>>(choice).ok().flatten();
        self.ui.send(Command::SetTitleModel { model });
    }

    /// Stops the service and its agents; returns when they are gone.
    #[qslot]
    fn quit(&self) {
        drop(self.ui.commands.borrow_mut().take());
    }
}

impl Backend {
    /// Carries out a command Kapelle takes itself. What can't be done is
    /// said, and the text goes back into the composer.
    fn run_local(&self, thread: Id, text: String, local: Local) {
        let refuse = |message: String| self.session.borrow_mut().send_failed(text.clone(), message, json!([]), json!([]));
        let picked = self.ui.picked.borrow().clone();
        let exists = self.ui.threads.borrow().iter().any(|view| view.thread.id == thread);
        match local {
            Local::Model(name) | Local::Effort(name) if name.is_empty() => {
                self.session.borrow_mut().picker_requested("model".into());
            }
            Local::Model(name) => {
                let Some((current, mode)) = picked else { return refuse("Kapelle isn't ready yet.".into()) };
                let providers = self.ui.providers.borrow().clone();
                let wanted = name.to_lowercase();
                let found = providers.iter().filter(|provider| provider.id == current.provider).flat_map(|provider| &provider.models).find(
                    |model| model.id.to_lowercase() == wanted || model.name.to_lowercase() == wanted,
                );
                let Some(model) = found else { return refuse(format!("There is no model called “{name}”.")) };
                // What is picked now stays where the model has it.
                let options = model
                    .options
                    .iter()
                    .filter_map(|option| {
                        let now = current.options.get(&option.id).filter(|value| option.values.contains(value));
                        now.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
                    })
                    .collect();
                self.pick(ModelChoice { provider: current.provider.clone(), model: model.id.clone(), options }, mode);
            }
            Local::Effort(level) => {
                let Some((mut current, mode)) = picked else { return refuse("Kapelle isn't ready yet.".into()) };
                let providers = self.ui.providers.borrow().clone();
                let option = providers
                    .iter()
                    .filter(|provider| provider.id == current.provider)
                    .flat_map(|provider| &provider.models)
                    .find(|model| model.id == current.model)
                    .and_then(|model| model.options.iter().find(|option| option.id == "effort"));
                let Some(option) = option else { return refuse("This model has no effort to set.".into()) };
                let Some(value) = option.values.iter().find(|value| value.eq_ignore_ascii_case(&level)) else {
                    return refuse(format!("The effort can be {}.", option.values.join(", ")));
                };
                current.options.insert("effort".into(), value.clone());
                self.pick(current, mode);
            }
            Local::Clear => match self.ui.open_project() {
                Some(project) => self.new_thread(project.to_string()),
                None => refuse("This thread has no project.".into()),
            },
            Local::Rename(title) if title.is_empty() => refuse("Say the new name after /rename.".into()),
            Local::Rename(_) if !exists => refuse("A thread can be renamed once it has a message.".into()),
            Local::Rename(title) => self.ui.send(Command::RenameThread { thread, title }),
        }
    }

    /// The model and mode for the open thread's next message.
    fn pick(&self, model: ModelChoice, permission_mode: PermissionMode) {
        *self.ui.picked.borrow_mut() = Some((model.clone(), permission_mode));
        let exists = self.ui.open.get().filter(|thread| self.ui.threads.borrow().iter().any(|view| view.thread.id == *thread));
        match exists {
            // The service keeps it with the thread, and says so in the sidebar.
            Some(thread) => self.ui.send(Command::SetThreadOptions { thread, model, permission_mode }),
            None => {
                let mut session = self.session.borrow_mut();
                session.model = serde_json::to_value(model).unwrap_or_default();
                session.permission_mode = permission_name(permission_mode);
                session.options_changed();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kapelle_core::model::{Item, ItemBody, PcJob, TaskLink, Thread, TitleSource, ToolKind, ToolStatus};

    use super::*;

    #[test]
    fn a_new_thread_keeps_its_id_until_it_is_sent_to() {
        let (a, b) = (Id::new(), Id::new());
        let mut pending = NewThreads::default();
        let first = pending.for_project(a, |_| false);
        // "+" again on the same project, after looking elsewhere: the same thread, so its draft is still there.
        assert_eq!(pending.for_project(a, |_| false), first);
        // Another project has its own.
        assert_ne!(pending.for_project(b, |_| false), first);
        // Once it was sent to, it is a thread like any other, and "+" starts a fresh one.
        let next = pending.for_project(a, |thread| thread == first);
        assert_ne!(next, first);
        assert_eq!(pending.for_project(a, |thread| thread == first), next);
    }

    #[test]
    fn pasted_images_come_from_the_composer_as_it_holds_them() {
        let held = json!([{"mediaType": "image/png", "data": "AAAA", "url": "data:image/png;base64,AAAA"}]);
        assert_eq!(pasted_images(held), [PastedImage { media_type: "image/png".into(), data: "AAAA".into() }]);
        assert!(pasted_images(Value::Null).is_empty());
        assert!(pasted_images(json!([{"nothing": 1}])).is_empty());
    }

    #[test]
    fn refused_images_go_back_to_the_composer_ready_to_show() {
        let images = [PastedImage { media_type: "image/png".into(), data: "Zm9v".into() }];
        assert_eq!(held_images(&images), json!([{"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}]));
        assert_eq!(held_images(&[]), json!([]));
    }

    #[test]
    fn a_pasted_image_is_offered_to_the_composer_ready_to_show() {
        let encoded = crate::clipboard::Encoded { media_type: "image/png".into(), bytes: b"foo".to_vec() };
        assert_eq!(pasted_image(encoded), json!({"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}));
    }

    #[test]
    fn attached_files_go_and_come_back_as_the_composer_holds_them() {
        let held = json!([{"name": "a.txt", "size": "3 B", "data": "Zm9v"}, {"nothing": 1}]);
        let files = attached_files(held);
        assert_eq!(files, [AttachedFile { name: "a.txt".into(), data: "Zm9v".into() }]);
        assert_eq!(held_files(&files), json!([{"name": "a.txt", "size": "3 B", "data": "Zm9v"}]));
        assert_eq!(held_files(&[AttachedFile { name: "b".into(), data: "Zm8=".into() }])[0]["size"], "2 B");
        assert!(attached_files(Value::Null).is_empty());
    }

    #[test]
    fn picked_files_are_images_or_files_or_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let (shot, notes, big, folder) = (dir.path().join("shot.png"), dir.path().join("notes.txt"), dir.path().join("big.bin"), dir.path().join("logs"));
        std::fs::write(&shot, b"png").unwrap();
        std::fs::write(&notes, b"foo").unwrap();
        std::fs::File::create(&big).unwrap().set_len(attached::MAX_BYTES as u64 + 1).unwrap();
        std::fs::create_dir(&folder).unwrap();
        let image = |path: &Path| (path.extension()? == "png").then(|| crate::clipboard::Encoded { media_type: "image/png".into(), bytes: b"foo".to_vec() });
        let held = attach_paths([shot, notes, big, folder, dir.path().join("gone.txt"), PathBuf::from("/dev/null")], image);
        assert_eq!(held["images"], json!([{"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}]));
        assert_eq!(held["files"], json!([{"name": "notes.txt", "size": "3 B", "data": "Zm9v"}]));
        let problems: Vec<&str> = held["problem"].as_str().unwrap().lines().collect();
        assert_eq!(problems[..2], ["big.bin is too large to attach (10.5 MB; 10.5 MB at most).", "logs is a folder; attach the files in it instead."]);
        assert!(problems[2].starts_with("Kapelle couldn't read gone.txt: "), "{problems:?}");
        assert_eq!(problems[3], "null isn't a file Kapelle can attach.");
        assert_eq!(attach_paths([], image), json!({"images": [], "files": [], "problem": ""}));
    }

    #[test]
    fn the_chat_holds_the_rows_newest_first() {
        // A change to the view's rows, made to the chat's (the same rows,
        // the other way round), keeps the two each other's reverse.
        let row = |text: &str| ChatRow { text: text.into(), ..ChatRow::default() };
        let mut view: Vec<ChatRow> = ["a", "b", "c"].map(row).to_vec();
        let mut chat: Vec<ChatRow> = view.iter().rev().cloned().collect();
        let ops = [
            RowOp::Insert(3, row("d")),
            RowOp::Insert(0, row("first")),
            RowOp::Insert(2, row("middle")),
            RowOp::Set(0, row("first, changed")),
            RowOp::Set(5, row("d, changed")),
            RowOp::Remove(2),
            RowOp::Remove(4),
            RowOp::Remove(0),
        ];
        for op in ops {
            match op.clone() {
                RowOp::Set(at, row) => view[at] = row,
                RowOp::Insert(at, row) => view.insert(at, row),
                RowOp::Remove(at) => drop(view.remove(at)),
            }
            match newest_first(op, chat.len()) {
                RowOp::Set(at, row) => chat[at] = row,
                RowOp::Insert(at, row) => chat.insert(at, row),
                RowOp::Remove(at) => drop(chat.remove(at)),
            }
            assert_eq!(chat.iter().rev().cloned().collect::<Vec<_>>(), view);
        }
    }

    #[test]
    fn commands_kapelle_carries_out_itself() {
        assert_eq!(local_command("/model opus"), Some(Local::Model("opus".into())));
        assert_eq!(local_command("  /model  "), Some(Local::Model(String::new())));
        assert_eq!(local_command("/effort High"), Some(Local::Effort("High".into())));
        assert_eq!(local_command("/clear"), Some(Local::Clear));
        assert_eq!(local_command("/rename Fix the  list"), Some(Local::Rename("Fix the  list".into())));
        // Everything else goes to the agent.
        for text in ["/compact", "/context", "/clear the cache please", "model opus", "say /model", "/modelx"] {
            assert_eq!(local_command(text), None, "{text}");
        }
    }

    #[test]
    fn images_kept_are_bounded() {
        let project = (Id::new(), None);
        let mut images = Images::default();
        let big = "x".repeat(IMAGE_CACHE_BYTES / 2 + 1);
        images.keep((project, "a".into()), Ok(big.clone()));
        images.keep((project, "b".into()), Err("isn't there".into()));
        images.keep((project, "c".into()), Ok(big.clone()));
        // The oldest let go; the newest always kept.
        assert!(!images.read.contains_key(&(project, "a".into())));
        assert!(images.read.contains_key(&(project, "c".into())));
        assert_eq!(images.bytes, big.len());
        // Read again: counted once.
        images.keep((project, "c".into()), Ok(big.clone()));
        assert_eq!(images.bytes, big.len());
    }

    #[test]
    fn dialog_urls_become_paths() {
        assert_eq!(path_from_url("file:///home/me/my%20code"), PathBuf::from("/home/me/my code"));
        assert_eq!(path_from_url("file:///a/%C3%A9"), PathBuf::from("/a/é"));
        assert_eq!(path_from_url("/plain/path"), PathBuf::from("/plain/path"));
        assert_eq!(path_from_url("file:///odd%2"), PathBuf::from("/odd%2"));
    }

    /// The bridge's state with no window and no service: what QML would
    /// read is in `ui.session`.
    fn bare_ui() -> Ui {
        Ui::new(Rc::default(), Rc::default(), Rc::default(), Rc::default(), PathBuf::from("/nowhere/ui.json"))
    }

    fn ask(label: &str) -> SecretAsk {
        SecretAsk { id: Id::new(), label: label.into(), reason: "to log in".into(), placeholder: None }
    }

    #[test]
    fn secrets_shown_are_the_open_threads() {
        let ui = bare_ui();
        let (mine, other) = (Id::new(), Id::new());
        let labels = |ui: &Ui| ui.session.borrow().secrets.as_array().map(|asks| asks.iter().map(|ask| ask["label"].as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap_or_default();
        ui.open_thread(mine);
        ui.service_event(Event::Secrets { thread: mine, asks: vec![ask("sudo password")] });
        assert_eq!(labels(&ui), ["sudo password"]);
        // Another thread's ask isn't the open thread's.
        ui.service_event(Event::Secrets { thread: other, asks: vec![ask("router login")] });
        assert_eq!(labels(&ui), ["sudo password"]);
        // Opened, it shows its own, and not the other's.
        ui.open_thread(other);
        ui.service_event(Event::Secrets { thread: other, asks: vec![ask("router login")] });
        assert_eq!(labels(&ui), ["router login"]);
        ui.open_thread(mine);
        assert_eq!(labels(&ui), ["sudo password"]);
        // Answered: the card goes.
        ui.service_event(Event::Secrets { thread: mine, asks: vec![] });
        assert!(labels(&ui).is_empty());
    }

    #[test]
    fn giving_sends_the_value_once() {
        let ui = bare_ui();
        let (thread, asked) = (Id::new(), Id::new());
        ui.open_thread(thread);
        ui.service_event(Event::Secrets { thread, asks: vec![SecretAsk { id: asked, label: "token".into(), reason: "r".into(), placeholder: None }] });
        ui.sent.borrow_mut().clear();
        ui.give_secret(&asked.to_string(), "kapelle-test-value".into());
        assert_eq!(*ui.sent.borrow(), [Command::GiveSecret { thread, ask: asked, value: Secret("kapelle-test-value".into()) }]);
        // The session holds the ask, not what was typed, and nothing shows the value.
        assert!(!ui.session.borrow().secrets.to_string().contains("kapelle-test-value"));
        assert!(!format!("{:?}", ui.sent.borrow()).contains("kapelle-test-value"));
        // Nothing is sent for an ask that is no id, or with no thread open.
        ui.sent.borrow_mut().clear();
        ui.give_secret("nonsense", "x".into());
        assert!(ui.sent.borrow().is_empty());
    }

    fn t3_chat(id: &str, title: &str) -> ChatInfo {
        ChatInfo {
            id: id.into(),
            title: title.into(),
            project_title: "Beans".into(),
            folder: "/w/beans".into(),
            project_root: "/w/beans".into(),
            scratch: false,
            provider: "claude".into(),
            last_activity_at: 1_700_000_000_000,
            items: 12,
            imported: false,
        }
    }

    #[test]
    fn t3_chats_and_the_import_reach_the_session() {
        let ui = bare_ui();
        let chats = vec![t3_chat("t-a", "Water the beans"), t3_chat("t-b", "Prune the hedge")];
        ui.service_event(Event::T3Chats { chats: chats.clone() });
        assert_eq!(ui.session.borrow().t3_chats, serde_json::to_value(&chats).unwrap());
        assert_eq!(ui.session.borrow().t3_chats[0]["projectTitle"], "Beans");
        assert_eq!(ui.session.borrow().t3_problem, "");

        ui.service_event(Event::T3ImportProgress { done: 2, total: 5 });
        {
            let session = ui.session.borrow();
            assert!(session.t3_importing);
            assert_eq!(session.t3_progress, "Importing 2 of 5…");
        }

        ui.service_event(Event::T3ImportDone { imported: 1, failed: Vec::new() });
        {
            let session = ui.session.borrow();
            assert!(!session.t3_importing);
            assert_eq!(session.t3_done, "Imported 1 chat");
        }

        // A chat that couldn't be read is named by its id: the window says its title.
        let failed = vec![
            ImportFailure { title: "Lost".into(), message: "Its folder /w no longer exists.".into() },
            ImportFailure { title: "t-b".into(), message: "T3 Code has no chat t-b.".into() },
        ];
        ui.service_event(Event::T3ImportDone { imported: 3, failed });
        assert_eq!(
            ui.session.borrow().t3_done,
            "Imported 3 chats\nLost: Its folder /w no longer exists.\nPrune the hedge: T3 Code has no chat t-b."
        );

        ui.service_event(Event::T3Unavailable { message: "No T3 Code database at /h/.t3/userdata/statev2.sqlite.".into() });
        {
            let session = ui.session.borrow();
            assert_eq!(session.t3_problem, "No T3 Code database at /h/.t3/userdata/statev2.sqlite.");
            assert_eq!(session.t3_chats, json!([]));
        }
    }

    fn profile(name: &str, activity: &str) -> Profile {
        Profile { id: Id::new(), name: name.into(), activity: Some(activity.into()) }
    }

    fn project(title: &str, profile: Option<Id>) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/w".into(), created_at: 0, last_used_at: 0, color: None, scratch: false, profile }
    }

    fn profile_thread(project: &Project, title: &str, needs_user: bool) -> ThreadView {
        ThreadView {
            thread: Thread {
                id: Id::new(),
                project: project.id,
                title: title.into(),
                title_source: TitleSource::Manual,
                provider: "claude".into(),
                session: None,
                model: ModelChoice { provider: "claude".into(), model: "default".into(), options: Default::default() },
                permission_mode: PermissionMode::FullAccess,
                created_at: 0,
                last_activity_at: 0,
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
                switched: Vec::new(),
                task: None,
            },
            state: ThreadState::Active,
            needs_user,
            failed: false,
            turn_running: false,
            jobs_running: 0,
        }
    }

    fn settings_with(profiles: Vec<Profile>) -> Event {
        Event::Settings {
            settings: SettingsView {
                title_model: None,
                default_model: ModelChoice { provider: "claude".into(), model: "default".into(), options: Default::default() },
                default_permission_mode: PermissionMode::FullAccess,
                text_size: None,
                show_claude_usage: true,
                show_codex_usage: true,
                show_antigravity_usage: true,
                profiles,
            },
        }
    }

    fn sidebar_with(projects: &[&Project], threads: &[&ThreadView]) -> Event {
        Event::Sidebar { projects: projects.iter().map(|p| (*p).clone()).collect(), threads: threads.iter().map(|t| (*t).clone()).collect(), scratch: None, here: None }
    }

    fn notify_event(thread: &ThreadView, kind: NotifyKind) -> Event {
        Event::Notify { thread: thread.thread.id, kind, title: thread.thread.title.clone(), body: "Which one?".into() }
    }

    #[test]
    fn a_notification_for_the_thread_shown_in_an_active_window_is_dropped() {
        let ui = bare_ui();
        let garden = project("Garden", None);
        let (a, b) = (profile_thread(&garden, "Plan the beds", false), profile_thread(&garden, "Water", false));
        ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
        ui.open_thread(a.thread.id);
        ui.window_active.set(true);
        ui.service_event(notify_event(&a, NotifyKind::Finished));
        assert!(ui.notified.borrow().is_empty());
        // Another thread than the one shown is not looked at.
        ui.service_event(notify_event(&b, NotifyKind::Finished));
        assert_eq!(ui.notified.borrow().get(&b.thread.id), Some(&NotifyKind::Finished));
        // The window isn't active: the shown thread is not looked at either.
        ui.window_active.set(false);
        ui.service_event(notify_event(&a, NotifyKind::Waiting));
        assert_eq!(ui.notified.borrow().get(&a.thread.id), Some(&NotifyKind::Waiting));
    }

    #[test]
    fn a_waiting_notification_closes_when_the_thread_stops_waiting() {
        let ui = bare_ui();
        let garden = project("Garden", None);
        let (a, b) = (profile_thread(&garden, "Plan the beds", true), profile_thread(&garden, "Water", false));
        ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
        ui.service_event(notify_event(&a, NotifyKind::Waiting));
        ui.service_event(notify_event(&b, NotifyKind::Finished));
        // Still waiting: it stays.
        ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
        assert_eq!(ui.notified.borrow().len(), 2);
        let answered = ThreadView { needs_user: false, ..a.clone() };
        ui.service_event(sidebar_with(&[&garden], &[&answered, &b]));
        // The finished one says what happened, which stays true.
        assert_eq!(*ui.notified.borrow(), HashMap::from([(b.thread.id, NotifyKind::Finished)]));
        // A thread deleted takes its notification with it.
        ui.service_event(sidebar_with(&[&garden], &[&answered]));
        assert!(ui.notified.borrow().is_empty());
    }

    #[test]
    fn opening_the_thread_closes_its_notification() {
        let ui = bare_ui();
        let garden = project("Garden", None);
        let (a, b) = (profile_thread(&garden, "Plan the beds", false), profile_thread(&garden, "Water", false));
        ui.service_event(sidebar_with(&[&garden], &[&a, &b]));
        ui.service_event(notify_event(&a, NotifyKind::Finished));
        ui.pick_thread(a.thread.id);
        assert!(ui.notified.borrow().is_empty());
        // Picked again while it is shown: the same.
        ui.service_event(notify_event(&a, NotifyKind::Finished));
        ui.pick_thread(a.thread.id);
        assert!(ui.notified.borrow().is_empty());
        // Shown already, the window not active: the notification stays until the window is looked at.
        ui.service_event(notify_event(&a, NotifyKind::Finished));
        ui.service_event(notify_event(&b, NotifyKind::Finished));
        assert_eq!(ui.notified.borrow().len(), 2);
        ui.set_window_active(true);
        assert_eq!(*ui.notified.borrow(), HashMap::from([(b.thread.id, NotifyKind::Finished)]));
    }

    #[test]
    fn a_thread_opened_without_anyone_looking_keeps_its_notification() {
        let ui = bare_ui();
        let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
        let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
        let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", false));
        ui.service_event(settings_with(vec![work.clone(), home.clone()]));
        ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
        ui.show_profile(home.id);
        ui.open_thread(beds.thread.id);
        ui.show_profile(work.id);
        ui.service_event(notify_event(&beds, NotifyKind::Finished));
        // The activity changes while Kapelle is in the background: the thread the profile had open
        // is open again, and nobody has seen it.
        ui.show_profile(home.id);
        assert_eq!(ui.open.get(), Some(beds.thread.id));
        assert_eq!(*ui.notified.borrow(), HashMap::from([(beds.thread.id, NotifyKind::Finished)]));
    }

    #[test]
    fn a_click_opens_the_thread_in_its_profile() {
        let ui = bare_ui();
        let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
        let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
        let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", true));
        let water = profile_thread(&garden, "Water", false);
        ui.service_event(settings_with(vec![work.clone(), home.clone()]));
        ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds, &water]));
        // The other profile had another of its threads open.
        ui.show_profile(home.id);
        ui.open_thread(water.thread.id);
        ui.show_profile(work.id);
        ui.open_thread(invoice.thread.id);
        ui.service_event(notify_event(&beds, NotifyKind::Waiting));
        ui.service_event(notify_event(&water, NotifyKind::Finished));
        ui.open_notified(beds.thread.id, Some("tok".into()));
        assert_eq!(ui.shown_profile(), Some(home.id));
        assert_eq!(ui.open.get(), Some(beds.thread.id));
        // Only the clicked one is closed: the profile's thread opened on the way wasn't seen.
        assert_eq!(*ui.notified.borrow(), HashMap::from([(water.thread.id, NotifyKind::Finished)]));
        assert_eq!(ui.shown_with_token.borrow().as_deref(), Some("tok"));
    }

    #[test]
    fn a_click_for_a_deleted_thread_only_shows_the_window() {
        let ui = bare_ui();
        let garden = project("Garden", None);
        let a = profile_thread(&garden, "Plan the beds", false);
        ui.service_event(sidebar_with(&[&garden], &[&a]));
        ui.open_thread(a.thread.id);
        ui.open_notified(Id::new(), None);
        assert_eq!(ui.open.get(), Some(a.thread.id));
    }

    #[test]
    fn a_profile_shows_its_projects_and_follows_the_activity() {
        let ui = bare_ui();
        let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
        let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
        let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", true));
        // Kapelle started on the Personal activity.
        *ui.activity.borrow_mut() = Some("act-p".into());
        ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
        ui.service_event(settings_with(vec![work.clone(), home.clone()]));
        let titles = |ui: &Ui| ui.sidebar.borrow().items().iter().map(|item| item.title.clone()).collect::<Vec<_>>();
        assert_eq!(ui.session.borrow().profile, home.id.to_string());
        assert_eq!(titles(&ui), ["Garden", "Plan the beds"]);
        assert_eq!(ui.session.borrow().elsewhere_waiting, 0);
        assert_eq!(ui.session.borrow().profiles[1]["waiting"], 1);
        ui.open_thread(beds.thread.id);

        // To work: its projects, nothing open there yet; a chat waits at home.
        ui.activity_changed("act-w".into());
        assert_eq!(titles(&ui), ["Billing", "Fix the invoice"]);
        assert_eq!(ui.open.get(), None);
        assert_eq!(ui.session.borrow().elsewhere_waiting, 1);
        ui.open_thread(invoice.thread.id);
        // An activity tied to no profile changes nothing.
        ui.activity_changed("act-other".into());
        assert_eq!(ui.session.borrow().profile, work.id.to_string());
        // Home again, by hand: the thread open there is back.
        ui.show_profile(home.id);
        assert_eq!(ui.open.get(), Some(beds.thread.id));
        ui.show_profile(work.id);
        assert_eq!(ui.open.get(), Some(invoice.thread.id));
    }

    #[test]
    fn what_is_open_is_remembered_by_its_own_profile() {
        let ui = bare_ui();
        let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
        let (billing, garden) = (project("Billing", None), project("Garden", Some(home.id)));
        let (invoice, beds) = (profile_thread(&billing, "Fix the invoice", false), profile_thread(&garden, "Plan the beds", false));
        // Last time, Work had the invoice open and Personal the beds; Kapelle
        // starts on Personal's activity. The settings come before the threads.
        {
            let mut state = ui.state.borrow_mut();
            state.profile = Some(work.id);
            state.open_threads = [(work.id, invoice.thread.id), (home.id, beds.thread.id)].into();
        }
        *ui.activity.borrow_mut() = Some("act-p".into());
        ui.service_event(settings_with(vec![work.clone(), home.clone()]));
        assert_eq!(ui.session.borrow().profile, work.id.to_string());
        ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
        assert_eq!(ui.session.borrow().profile, home.id.to_string());
        assert_eq!(ui.open.get(), Some(beds.thread.id));
        ui.show_profile(work.id);
        assert_eq!(ui.open.get(), Some(invoice.thread.id));

        // The invoice's project moves to Personal while it is open: it stays
        // open, and going to Personal keeps it open there.
        let billing = Project { profile: Some(home.id), ..billing };
        ui.service_event(sidebar_with(&[&billing, &garden], &[&invoice, &beds]));
        assert_eq!(ui.open.get(), Some(invoice.thread.id));
        ui.show_profile(home.id);
        assert_eq!(ui.open.get(), Some(invoice.thread.id));
        ui.show_profile(work.id);
        assert_eq!(ui.open.get(), None);
        ui.show_profile(home.id);
        assert_eq!(ui.open.get(), Some(invoice.thread.id));

        // A new chat not sent yet is kept for its profile too.
        let fresh = Id::new();
        ui.open_thread(fresh);
        ui.new_in.set(Some(garden.id));
        ui.show_profile(work.id);
        assert_eq!(ui.open.get(), None);
        ui.show_profile(home.id);
        assert_eq!((ui.open.get(), ui.new_in.get()), (Some(fresh), Some(garden.id)));
    }

    #[test]
    fn a_remembered_task_opens_its_parent_and_tasks_are_not_counted() {
        let (work, home) = (profile("Work", "act-w"), profile("Personal", "act-p"));
        let garden = project("Garden", Some(home.id));
        // The parent works and waits while its task does.
        let parent = ThreadView { state: ThreadState::Working, ..profile_thread(&garden, "Plan the beds", true) };
        let mut task = ThreadView { state: ThreadState::Working, ..profile_thread(&garden, "Count the seeds", true) };
        task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: None, ended: None, told: false });
        let start = |threads: &[&ThreadView]| {
            let ui = bare_ui();
            {
                let mut state = ui.state.borrow_mut();
                state.profile = Some(work.id);
                state.open_threads = [(home.id, task.thread.id)].into();
            }
            *ui.activity.borrow_mut() = Some("act-p".into());
            ui.service_event(settings_with(vec![work.clone(), home.clone()]));
            ui.service_event(sidebar_with(&[&garden], threads));
            ui
        };
        let ui = start(&[&parent, &task]);
        assert_eq!(ui.session.borrow().profile, home.id.to_string());
        assert_eq!(ui.open.get(), Some(parent.thread.id));
        let session = ui.session.borrow();
        assert_eq!((session.working_count, session.waiting_count), (1, 1));
        assert_eq!(session.profiles[1]["waiting"], 1);
        drop(session);
        // Its parent is gone: nothing is opened.
        let ui = start(&[&task]);
        assert_eq!(ui.session.borrow().profile, home.id.to_string());
        assert_eq!(ui.open.get(), None);
    }

    fn provider(id: &str, name: &str) -> ProviderInfo {
        ProviderInfo {
            id: id.into(),
            name: name.into(),
            account: String::new(),
            available: true,
            problem: String::new(),
            models: Vec::new(),
            permission_modes: Vec::new(),
        }
    }

    fn subagent_call(thread: Id, parent: Option<Id>, title: &str, at: i64) -> Item {
        Item {
            id: Id::new(),
            thread,
            parent,
            created_at: at,
            updated_at: at,
            body: ItemBody::ToolCall {
                tool: ToolKind::Subagent,
                title: title.into(),
                input: "{\"prompt\": \"Look.\"}".into(),
                output: String::new(),
                status: ToolStatus::Running,
                added: None,
                removed: None,
            },
        }
    }

    /// A Claude thread with two subagents: one a Codex task, one Claude's
    /// own; the thread open, its rows in.
    struct Subagents {
        ui: Ui,
        garden: Project,
        parent: ThreadView,
        task: ThreadView,
        task_call: Id,
        native_call: Id,
        /// The native subagent's own subagent, linked to no task.
        inner_call: Id,
        /// The parent's items.
        items: Vec<Item>,
    }

    /// The parent's rows come in, as the service sends them on opening it.
    fn rows_in(ui: &Ui, thread: Id, items: &[Item]) {
        ui.handle(UiEvent::Opened { thread, view: Box::new(ChatView::open("", items.to_vec(), Vec::new())) });
    }

    fn subagents() -> Subagents {
        let ui = bare_ui();
        ui.service_event(Event::Providers { providers: vec![provider("claude", "Claude"), provider("codex", "Codex")] });
        let garden = project("Garden", None);
        let parent = profile_thread(&garden, "Plan the beds", false);
        let task_item = subagent_call(parent.thread.id, None, "Count the seeds", 1);
        let native = subagent_call(parent.thread.id, None, "Explore the shed", 2);
        let inner = subagent_call(parent.thread.id, Some(native.id), "Look under the bench", 3);
        let mut task = profile_thread(&garden, "Count the seeds", false);
        task.thread.provider = "codex".into();
        task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: Some(task_item.id), ended: None, told: false });
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        ui.open_thread(parent.thread.id);
        let (task_call, native_call, inner_call) = (task_item.id, native.id, inner.id);
        let items = vec![task_item, native, inner];
        rows_in(&ui, parent.thread.id, &items);
        Subagents { ui, garden, parent, task, task_call, native_call, inner_call, items }
    }

    #[test]
    fn a_tasks_text_is_headed_by_its_parents_agent() {
        let ui = bare_ui();
        ui.service_event(Event::Providers { providers: vec![provider("claude", "Claude"), provider("codex", "Codex")] });
        let garden = project("Garden", None);
        // The parent was Codex's when it gave the task, Claude's since.
        let mut parent = profile_thread(&garden, "Plan the beds", false);
        parent.thread.switched = vec![kapelle_core::model::AgentSwitch { at: 5_000, from: "codex".into(), handed: true, session: None, fork_session: false }];
        let mut task = profile_thread(&garden, "Count the seeds", false);
        task.thread.created_at = 1_000;
        task.thread.task = Some(TaskLink { parent: parent.thread.id, title: "Count the seeds".into(), item: None, ended: None, told: false });
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        ui.open_thread(task.thread.id);
        let message = |text: &str, at: i64| Item { id: Id::new(), thread: task.thread.id, parent: None, created_at: at, updated_at: at, body: ItemBody::UserMessage { text: text.into() } };
        let answer = |text: &str, at: i64| Item { body: ItemBody::AssistantMessage { text: text.into(), streaming: false }, ..message("", at) };
        let items = vec![message("Count the seeds.", 1_000), answer("Twelve.", 1_100), message("And the beans?", 6_000), answer("Eight.", 6_100)];
        rows_in(&ui, task.thread.id, &items);
        let speakers: Vec<String> = ui.view.borrow().rows().into_iter().filter(|row| row.kind == RowKind::Speaker).map(|row| row.text).collect();
        assert_eq!(speakers, ["Codex", "Claude", "You", "Claude"]);
    }

    #[test]
    fn a_subagents_view_opens_and_goes_back() {
        let Subagents { ui, parent, task, task_call, native_call, inner_call, items, .. } = subagents();
        let at = |ui: &Ui| (ui.open.get(), ui.view.borrow().focus(), ui.back.get());
        let shown = |ui: &Ui| {
            let session = ui.session.borrow();
            (session.thread_title.clone(), session.subagent_of.clone(), session.subagent_agent.clone(), session.subagent_read_only, session.read_only_reason.clone())
        };
        let (p, t) = (parent.thread.id, task.thread.id);
        assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));

        // The task's row opens the task's thread; back is the parent.
        ui.open_subagent(task_call);
        assert_eq!(at(&ui), (Some(t), None, Some(Back { thread: p, focus: None })));
        assert_eq!(shown(&ui), ("Count the seeds".into(), "Plan the beds".into(), "Codex".into(), false, String::new()));
        assert_eq!(ui.session.borrow().thread_id, t.to_string());
        ui.go_back();
        assert_eq!(at(&ui), (Some(p), None, None));
        assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));
        rows_in(&ui, p, &items);

        // Claude's own subagent is shown in the thread, read only; the thread
        // is still the parent's, for Settle and Stop.
        ui.open_subagent(native_call);
        assert_eq!(at(&ui), (Some(p), Some(native_call), Some(Back { thread: p, focus: None })));
        assert_eq!(
            shown(&ui),
            (
                "Explore the shed".into(),
                "Plan the beds".into(),
                "Claude".into(),
                true,
                "This subagent belongs to Claude's conversation; write to Plan the beds instead.".into()
            )
        );
        assert_eq!(ui.session.borrow().thread_id, p.to_string());
        assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());
        // One step back only: its own subagent's view goes back to it.
        ui.open_subagent(inner_call);
        assert_eq!(at(&ui), (Some(p), Some(inner_call), Some(Back { thread: p, focus: Some(native_call) })));
        assert_eq!(ui.go_back(), Some(inner_call));
        assert_eq!(at(&ui), (Some(p), Some(native_call), None));
        // With no step kept, back still leads out of the subagent.
        assert_eq!(ui.go_back(), Some(native_call));
        assert_eq!(at(&ui), (Some(p), None, None));
        assert_eq!(shown(&ui), ("Plan the beds".into(), String::new(), String::new(), false, String::new()));
        assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());

        // A task opened from a subagent's view goes back to that view, once
        // the parent's rows are in again.
        ui.open_subagent(native_call);
        ui.open_task(t);
        assert_eq!(at(&ui), (Some(t), None, Some(Back { thread: p, focus: Some(native_call) })));
        assert_eq!(ui.go_back(), None);
        rows_in(&ui, p, &items);
        assert_eq!(at(&ui), (Some(p), Some(native_call), None));
        assert!(ui.session.borrow().subagent_read_only);

        // Something not a call of the thread's opens nothing.
        ui.go_back();
        ui.open_subagent(Id::new());
        assert_eq!(at(&ui), (Some(p), None, None));
    }

    /// The row of the call `call` in the open view, as the chat has it.
    fn chat_row(ui: &Ui, call: Id) -> ChatItem {
        assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());
        ui.view.borrow().rows().into_iter().find(|row| row.item == call.to_string() && row.kind == RowKind::Tool).map(ChatItem::from).unwrap()
    }

    #[test]
    fn a_tasks_row_follows_its_task() {
        let Subagents { ui, garden, parent, mut task, task_call, items, .. } = subagents();
        let said = |ui: &Ui| {
            let row = chat_row(ui, task_call);
            assert_eq!(row.extra["subagent"], true);
            (row.extra["state"].as_str().unwrap().to_string(), row.extra["agent"].as_str().unwrap().to_string(), row.extra["lastTool"].as_str().unwrap().to_string())
        };
        let run = |state: &str, tool: &str| (state.to_string(), "Codex · default".to_string(), tool.to_string());
        let link = |task: &mut ThreadView, ended: Option<TaskEnd>| task.thread.task.as_mut().unwrap().ended = ended;
        task.state = ThreadState::Working;
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        assert_eq!(said(&ui), run("running", ""));
        // The strip says what it used last.
        let strip = |tool: &str, state: &str| Event::Background {
            thread: parent.thread.id,
            tasks: vec![BackgroundTask {
                id: task.thread.id.to_string(),
                kind: "task".into(),
                agent: "Codex · default".into(),
                description: "Count the seeds".into(),
                item: Some(task_call),
                last_tool: tool.into(),
                started_at: 0,
                state: state.into(),
            }],
        };
        ui.service_event(strip("ls", "running"));
        assert_eq!(said(&ui), run("running", "ls"));
        task.needs_user = true;
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        ui.service_event(strip("ls", "needs the user"));
        assert_eq!(said(&ui), run("needs the user", "ls"));
        assert_eq!(ui.session.borrow().background[0]["state"], "needs the user");
        // It ends; the strip drops it, its row keeps what it used last.
        task.needs_user = false;
        task.state = ThreadState::Active;
        link(&mut task, Some(TaskEnd::Done));
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        ui.service_event(Event::Background { thread: parent.thread.id, tasks: vec![] });
        assert_eq!(said(&ui), run("done", "ls"));
        for (end, word) in [(TaskEnd::Failed, "failed"), (TaskEnd::Stopped, "stopped")] {
            link(&mut task, Some(end));
            ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
            assert_eq!(said(&ui).0, word);
        }
        // Opened anew, the thread's rows say so from the start.
        rows_in(&ui, parent.thread.id, &items);
        assert_eq!(said(&ui).0, "stopped");
    }

    #[test]
    fn the_strip_and_the_window_around_an_agents_own_subagent() {
        let Subagents { ui, garden, parent, task, native_call, inner_call, items, .. } = subagents();
        let p = parent.thread.id;
        // Its own subagent's command, in the strip with the subagent.
        let command = Item {
            parent: Some(native_call),
            body: ItemBody::ToolCall {
                tool: ToolKind::Command,
                title: "sleep 60".into(),
                input: "sleep 60".into(),
                output: String::new(),
                status: ToolStatus::Running,
                added: None,
                removed: None,
            },
            ..subagent_call(p, None, "", 4)
        };
        let items = [items, vec![command.clone()]].concat();
        rows_in(&ui, p, &items);
        let line = |kind: &str, item: Id| BackgroundTask {
            id: item.to_string(),
            kind: kind.into(),
            agent: String::new(),
            description: String::new(),
            item: Some(item),
            last_tool: String::new(),
            started_at: 0,
            state: "running".into(),
        };
        ui.service_event(Event::Background { thread: p, tasks: vec![line("subagent", native_call), line("command", command.id)] });
        let listed = |ui: &Ui| ui.session.borrow().background.as_array().unwrap().iter().map(|task| (task["kind"].as_str().unwrap().to_string(), task["state"].as_str().unwrap().to_string())).collect::<Vec<_>>();
        let line_of = |kind: &str, state: &str| (kind.to_string(), state.to_string());
        assert_eq!(listed(&ui), [line_of("subagent", "running"), line_of("command", "running")]);
        // The subagent asks: its line says it waits.
        let ask = Item {
            parent: Some(inner_call),
            body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: kapelle_core::model::ApprovalState::Pending },
            ..subagent_call(p, None, "", 5)
        };
        ui.service_event(Event::ItemAdded { item: ask.clone() });
        assert_eq!(listed(&ui), [line_of("subagent", "needs the user"), line_of("command", "running")]);
        // Asked in the thread too, under the subagent's row.
        let rows = ui.view.borrow().rows();
        let at = rows.iter().position(|row| row.item == native_call.to_string() && row.kind == RowKind::Tool).unwrap();
        assert_eq!((rows[at + 1].kind, rows[at + 1].item.clone()), (RowKind::Approval, ask.id.to_string()));
        assert_eq!(chat_row(&ui, native_call).extra["state"], "needs the user");

        // In the subagent's view, the strip doesn't list it.
        ui.open_subagent(native_call);
        assert_eq!(listed(&ui), [line_of("command", "running")]);
        // Its command is shown there; the thread's own view shows a command
        // that isn't, and back leads to the subagent.
        ui.reveal(command.id);
        assert_eq!((ui.view.borrow().focus(), ui.view.borrow().rows().iter().any(|row| row.item == command.id.to_string() && row.open)), (Some(native_call), true));
        let other = Item { parent: None, ..command.clone() };
        let other = Item { id: Id::new(), ..other };
        ui.service_event(Event::ItemAdded { item: other.clone() });
        ui.reveal(other.id);
        assert_eq!((ui.view.borrow().focus(), ui.back.get()), (None, None));
        assert!(ui.view.borrow().row_of(other.id).is_some());
        assert_eq!(listed(&ui).len(), 2);
        ui.open_subagent(native_call);
        ui.go_back();
        assert!(ui.chat.borrow().items() == ui.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect::<Vec<_>>());

        // Removing the project counts the threads the sidebar shows.
        assert_eq!(ui.threads_shown_in(garden.id), 1);
        let _ = task;
    }

    #[test]
    fn the_sidebar_leaves_a_subagents_view() {
        let Subagents { ui, parent, task_call, native_call, items, .. } = subagents();
        let p = parent.thread.id;
        ui.open_subagent(task_call);
        // The parent picked in the sidebar: no way back is kept.
        ui.pick_thread(p);
        assert_eq!((ui.open.get(), ui.back.get()), (Some(p), None));
        // Picked while its own subagent is shown: the thread itself again.
        rows_in(&ui, p, &items);
        ui.open_subagent(native_call);
        ui.pick_thread(p);
        assert_eq!((ui.open.get(), ui.view.borrow().focus(), ui.back.get()), (Some(p), None, None));
        assert!(!ui.session.borrow().subagent_read_only);
    }

    #[test]
    fn a_task_deleted_while_shown_gives_way_to_its_parent() {
        let Subagents { ui, garden, parent, task, task_call, .. } = subagents();
        let (p, t) = (parent.thread.id, task.thread.id);
        ui.open_subagent(task_call);
        assert_eq!(ui.open.get(), Some(t));
        ui.service_event(sidebar_with(&[&garden], &[&parent]));
        assert_eq!((ui.open.get(), ui.back.get()), (Some(p), None));
        assert_eq!(ui.session.borrow().subagent_of, "");
        // With its parent gone too, nothing is shown.
        ui.service_event(sidebar_with(&[&garden], &[&parent, &task]));
        ui.open_task(t);
        assert_eq!(ui.open.get(), Some(t));
        ui.service_event(sidebar_with(&[&garden], &[]));
        assert_eq!(ui.open.get(), None);
        assert_eq!(ui.session.borrow().thread_id, "");
    }

    #[test]
    fn a_codex_chat_from_t3_is_read_only() {
        let ui = bare_ui();
        let thread = |provider: &str| ThreadView {
            thread: Thread {
                id: Id::new(),
                project: Id::new(),
                title: "From T3".into(),
                title_source: TitleSource::Generated,
                provider: provider.into(),
                session: None,
                model: ModelChoice { provider: provider.into(), model: "default".into(), options: Default::default() },
                permission_mode: PermissionMode::FullAccess,
                created_at: 0,
                last_activity_at: 0,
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
                switched: Vec::new(),
                task: None,
            },
            state: ThreadState::Active,
            needs_user: false,
            failed: false,
            turn_running: false,
            jobs_running: 0,
        };
        let (codex, claude) = (thread("codex"), thread("claude"));
        let claude_info = ProviderInfo {
            id: "claude".into(),
            name: "Claude".into(),
            account: String::new(),
            available: true,
            problem: String::new(),
            models: Vec::new(),
            permission_modes: Vec::new(),
        };
        ui.service_event(Event::Providers { providers: vec![claude_info.clone()] });
        ui.service_event(Event::Sidebar { projects: Vec::new(), threads: vec![codex.clone(), claude.clone()], scratch: None, here: None });
        ui.open_thread(codex.thread.id);
        assert!(ui.session.borrow().thread_read_only);
        ui.open_thread(claude.thread.id);
        assert!(!ui.session.borrow().thread_read_only);
        // Once Kapelle has Codex, its chats are carried on like any other.
        let codex_info = ProviderInfo { id: "codex".into(), name: "Codex".into(), ..claude_info.clone() };
        ui.service_event(Event::Providers { providers: vec![claude_info.clone(), codex_info] });
        ui.open_thread(codex.thread.id);
        assert!(!ui.session.borrow().thread_read_only);
        // What its agent said is headed with its name, not Claude's.
        let said = Item {
            id: Id::new(),
            thread: codex.thread.id,
            parent: None,
            created_at: 1,
            updated_at: 1,
            body: ItemBody::AssistantMessage { text: "hi".into(), streaming: false },
        };
        ui.handle(UiEvent::Opened { thread: codex.thread.id, view: Box::new(ChatView::open("", vec![said], Vec::new())) });
        let header = |ui: &Ui| ui.view.borrow().rows().iter().find(|row| row.kind == RowKind::Speaker).map(|row| row.text.clone());
        assert_eq!(header(&ui).as_deref(), Some("Codex"));
        ui.service_event(Event::Providers { providers: vec![claude_info] });
        assert!(ui.session.borrow().thread_read_only);
        // An agent Kapelle doesn't have goes by its id.
        assert_eq!(header(&ui).as_deref(), Some("codex"));
        // Nothing is open: nothing to be read only.
        ui.open.set(None);
        ui.refresh_thread();
        assert!(!ui.session.borrow().thread_read_only);
    }

    #[test]
    fn rows_keep_their_names_for_qml() {
        let item = ChatItem::from(ChatRow { kind: RowKind::Tool, added: 12, removed: -1, depth: 2, ..ChatRow::default() });
        assert_eq!(
            (item.kind.as_str(), item.depth, &item.extra),
            ("tool", 2, &json!({"added": 12, "removed": -1, "stripe": "", "panel": ""}))
        );
        // A subagent's row says so, beside what every tool row has.
        let item = ChatItem::from(ChatRow { kind: RowKind::Tool, added: -1, removed: -1, data: json!({"subagent": true}), ..ChatRow::default() });
        assert_eq!(item.extra, json!({"added": -1, "removed": -1, "subagent": true, "stripe": "", "panel": ""}));
        let item = ChatItem::from(ChatRow {
            kind: RowKind::Detail,
            hidden_lines: 60,
            stripe: Stripe::Agent,
            panel: Panel::Bottom,
            ..ChatRow::default()
        });
        assert_eq!(item.extra, json!({"hiddenLines": 60, "stripe": "agent", "panel": "bottom"}));
        let runs = json!([{"first": 1, "count": 2, "added": true}]);
        let item = ChatItem::from(ChatRow { kind: RowKind::Diff, hidden_lines: 3, data: runs.clone(), ..ChatRow::default() });
        assert_eq!((item.kind.as_str(), &item.extra), ("diff", &json!({"hiddenLines": 3, "runs": runs, "stripe": "", "panel": ""})));
        let item = ChatItem::from(ChatRow { kind: RowKind::Question, data: json!({"questions": []}), ..ChatRow::default() });
        assert_eq!(item.extra, json!({"questions": [], "stripe": "", "panel": ""}));
        assert_eq!(ChatItem::from(ChatRow { kind: RowKind::Turn, ..ChatRow::default() }).kind, "turn");
        assert_eq!(ChatItem::from(ChatRow { kind: RowKind::JobNote, ..ChatRow::default() }).kind, "jobNote");
        let side = SideItem::from(SideRow {
            id: "settled:x".into(),
            kind: SideKind::SettledHeader,
            project: "x".into(),
            thread: String::new(),
            title: "Settled".into(),
            needs_user: false,
            failed: false,
            count: 4,
            open: true,
            color: -1,
            project_title: String::new(),
            scratch: false,
            machine: String::new(),
            away: false,
            unknown_machine: false,
            detail: String::new(),
        });
        assert_eq!((side.kind.as_str(), side.count, side.key()), ("settledHeader", 4, "settled:x"));
        let scratch = SideItem::from(SideRow {
            id: "project:s".into(),
            kind: SideKind::Project,
            project: "s".into(),
            thread: String::new(),
            title: "Scratch".into(),
            needs_user: false,
            failed: false,
            count: 0,
            open: true,
            color: 3,
            project_title: String::new(),
            scratch: true,
            machine: "PC".into(),
            away: true,
            unknown_machine: false,
            detail: String::new(),
        });
        assert!(scratch.scratch);
        assert_eq!((scratch.machine.as_str(), scratch.away.as_str()), ("PC", "PC is disconnected"));
        assert_eq!(permission_name(PermissionMode::AcceptEdits), "acceptEdits");
    }

    fn machine(name: &str, id: Option<Id>) -> MachineView {
        MachineView {
            name: name.into(),
            id,
            connected: false,
            since: 5,
            reason: None,
            jobs_running: 0,
            ssh: name.to_lowercase(),
            data: None,
            linked: false,
            refused: false,
            lingering: None,
            calls_running: 0,
            other_id_answered: false,
            show_me: String::new(),
        }
    }

    fn check(gpus: &[&str], lingering: bool, waypipe_there: Option<bool>, waypipe_here: bool) -> MachineCheck {
        MachineCheck {
            kapelle: "0.5.1".into(),
            id: "6f1c0f3e-0000-4000-8000-000000000001".parse().unwrap(),
            os: "Fedora Linux 43".into(),
            cpus: 16,
            gpus: gpus.iter().map(|gpu| gpu.to_string()).collect(),
            lingering,
            waypipe_there,
            waypipe_here,
            screen_there: Some(true),
            screen_missing: Vec::new(),
        }
    }

    #[test]
    fn machines_reach_the_session_with_their_projects() {
        let ui = bare_ui();
        let (pc, here) = (Id::new(), Id::new());
        let render = Project { machine: pc, ..project("render", None) };
        let notes = Project { machine: pc, ..project("notes", None) };
        let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
        let local = Project { machine: here, ..project("Billing", None) };
        let away = MachineView {
            connected: false,
            linked: true,
            reason: Some("ssh: connect to host pc port 22: No route to host".into()),
            jobs_running: 2,
            data: Some("dev".into()),
            lingering: Some(false),
            ..machine("PC", Some(pc))
        };
        // A machine set up as this very computer has none of its projects.
        let machines = vec![away, machine("Lab", None), machine("Self", Some(here))];
        ui.service_event(Event::Machines { machines: machines.clone() });
        ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render, local, notes], threads: Vec::new(), scratch: Some(scratch.id), here: None });
        assert_eq!(*ui.machines.borrow(), machines);
        let shown = ui.session.borrow().machines.clone();
        assert_eq!(
            shown[0],
            json!({
                "name": "PC", "ssh": "pc", "data": "dev", "connected": false, "linked": true, "refused": false, "since": 5,
                "reason": "ssh: connect to host pc port 22: No route to host", "lingering": false, "jobsRunning": 2,
                "projects": ["render", "notes"], "testing": false, "test": null, "otherIdAnswered": false,
            })
        );
        assert_eq!(shown[1]["projects"], json!([]));
        assert_eq!(shown[1]["data"], "");
        assert_eq!(shown[1]["reason"], "");
        assert_eq!(shown[1]["lingering"], Value::Null);
        assert_eq!(shown[2]["projects"], json!([]));
        assert_eq!(shown.as_array().unwrap().len(), 3);
        // Refused for another computer answering: the page offers to take it as that one.
        let refused = MachineView { refused: true, other_id_answered: true, reason: Some("PC answered as a different computer.".into()), ..machine("PC", Some(pc)) };
        ui.service_event(Event::Machines { machines: vec![refused] });
        assert_eq!(ui.session.borrow().machines[0]["otherIdAnswered"], true);
    }

    #[test]
    fn the_quit_question_follows_the_threads_and_the_machines() {
        let ui = bare_ui();
        let pc = Id::new();
        let render = Project { machine: pc, ..project("render", None) };
        let jobs = ThreadView { state: ThreadState::Working, jobs_running: 2, ..profile_thread(&render, "train", false) };
        let turn = ThreadView { state: ThreadState::Working, turn_running: true, ..profile_thread(&render, "fix", false) };
        ui.service_event(sidebar_with(&[&render], &[&jobs]));
        assert_eq!(ui.session.borrow().quit_question, "");
        ui.service_event(Event::Machines { machines: vec![MachineView { jobs_running: 2, ..machine("PC", Some(pc)) }] });
        assert_eq!(ui.session.borrow().quit_question, "2 commands keep running on PC. Their threads are told when they end, once Kapelle runs again.");
        ui.service_event(sidebar_with(&[&render], &[&jobs, &turn]));
        assert!(ui.session.borrow().quit_question.starts_with("A thread is still working. Quitting stops it; you can continue it later. 2 commands"));
    }

    /// A sidebar with this computer's Scratch, a project on it and one on a PC, a thread in each.
    fn here_and_on_a_pc(ui: &Ui) -> (ThreadView, ThreadView) {
        let (pc, here) = (Id::new(), Id::new());
        let render = Project { machine: pc, ..project("render", None) };
        let local = Project { machine: here, ..project("Billing", None) };
        let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
        let (away, home) = (profile_thread(&render, "train", false), profile_thread(&local, "fix", false));
        let threads = vec![away.clone(), home.clone()];
        ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render, local], threads, scratch: Some(scratch.id), here: None });
        (away, home)
    }

    #[test]
    fn an_image_on_another_machine_that_failed_is_asked_again() {
        let ui = bare_ui();
        let (away, home) = here_and_on_a_pc(&ui);
        let failed = |view: &ThreadView| {
            let key = ((view.thread.project, None), "a.png".to_owned());
            ui.images.borrow_mut().asked.insert(key.clone());
            let body = ImageBody::Unreadable { message: "is disconnected".into() };
            ui.service_event(Event::ImageRead { project: view.thread.project, thread: None, target: "a.png".into(), body });
            let images = ui.images.borrow();
            (images.read.contains_key(&key), images.asked.contains(&key))
        };
        // A PC's failure may pass: nothing is kept, and it is asked again the next time it is shown.
        assert_eq!(failed(&away), (false, false));
        // One here is kept, as it was.
        assert_eq!(failed(&home), (true, false));
    }

    #[test]
    fn an_image_reaches_the_reader() {
        let ui = bare_ui();
        let project = project("render", None);
        ui.service_event(Event::Sidebar { projects: vec![project.clone()], threads: Vec::new(), scratch: None, here: None });
        let read = |body: FileBody| {
            let request = Id::new();
            *ui.reading.borrow_mut() = Some((request, project.id, "a.png".into()));
            ui.handle(UiEvent::File { request, path: "/w/a.png".into(), display: "a.png".into(), line: None, markdown: false, body, rows: Vec::new() });
            let session = ui.session.borrow();
            (session.reader_state.clone(), session.reader_image.clone())
        };
        assert_eq!(read(FileBody::Image { url: "data:image/png;base64,AA==".into() }), ("image".into(), "data:image/png;base64,AA==".into()));
        assert_eq!(read(FileBody::NotImage), ("notImage".into(), String::new()));
        assert_eq!(read(FileBody::Text { text: "hi".into() }), ("text".into(), String::new()));
    }

    #[test]
    fn a_file_on_another_machine_isnt_opened_in_another_app() {
        let ui = bare_ui();
        let (pc, here) = (Id::new(), Id::new());
        let render = Project { machine: pc, ..project("render", None) };
        let local = Project { machine: here, ..project("Billing", None) };
        let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
        // The reader's answer for `project`: whether it is on another machine.
        let read = |project: &Project| {
            let request = Id::new();
            *ui.reading.borrow_mut() = Some((request, project.id, "notes.md".into()));
            let (path, display) = (PathBuf::from("/w/notes.md"), "notes.md".to_owned());
            ui.handle(UiEvent::File { request, path, display, line: None, markdown: false, body: FileBody::Missing, rows: Vec::new() });
            ui.session.borrow().reader_remote
        };
        ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render.clone(), local.clone()], threads: Vec::new(), scratch: Some(scratch.id), here: None });
        assert!(read(&render));
        assert!(!read(&local));
        // Before Scratch is made, this computer isn't known: a machine in the settings is another.
        ui.service_event(Event::Sidebar { projects: vec![render.clone(), local.clone()], threads: Vec::new(), scratch: Some(scratch.id), here: None });
        assert!(!read(&render));
        ui.service_event(Event::Machines { machines: vec![machine("PC", Some(pc))] });
        assert!(read(&render));
        assert!(!read(&local));
    }

    #[test]
    fn a_jobs_output_waiting_for_the_window_is_taken_in_at_once() {
        let (thread, train, eval) = (Id::new(), Id::new(), Id::new());
        let output = |job: Id, text: &str| UiEvent::Service(Event::JobOutput { thread, job, text: text.into() });
        let mut queue = Vec::new();
        let problem = UiEvent::Service(Event::Problem { message: "p".into() });
        for event in [output(train, "a"), output(eval, "x"), output(train, "b"), problem, output(train, "c"), output(train, "d")] {
            enqueue(&mut queue, event);
        }
        let waiting: Vec<String> = queue
            .iter()
            .map(|event| match event {
                UiEvent::Service(Event::JobOutput { job, text, .. }) => format!("{}:{text}", if *job == train { "train" } else { "eval" }),
                _ => "other".into(),
            })
            .collect();
        // Not past anything else.
        assert_eq!(waiting, ["train:ab", "eval:x", "other", "train:cd"]);
    }

    #[test]
    fn a_project_on_a_machine_not_in_the_settings_isnt_taken_for_one_here() {
        let ui = bare_ui();
        let (gone, here) = (Id::new(), Id::new());
        let render = Project { machine: gone, ..project("render", None) };
        let local = Project { machine: here, ..project("Billing", None) };
        let train = ThreadView { state: ThreadState::Working, ..profile_thread(&render, "Train", false) };
        // Scratch isn't made yet: the service says which computer this is.
        let projects = vec![render.clone(), local.clone()];
        ui.service_event(Event::Sidebar { projects, threads: vec![train.clone()], scratch: Some(Id::new()), here: Some(here) });
        // Its machine is in the settings without an id, or not at all.
        for machines in [vec![machine("PC", None)], Vec::new()] {
            ui.service_event(Event::Machines { machines });
            // The reader doesn't take its files for files here.
            let read = |project: &Project| {
                let request = Id::new();
                *ui.reading.borrow_mut() = Some((request, project.id, "notes.md".into()));
                let (path, display) = (PathBuf::from("/w/notes.md"), "notes.md".to_owned());
                ui.handle(UiEvent::File { request, path, display, line: None, markdown: false, body: FileBody::Missing, rows: Vec::new() });
                ui.session.borrow().reader_remote
            };
            assert!(read(&render));
            assert!(!read(&local));
            // The sidebar marks it as on an unknown machine.
            let mark = |title: &str| {
                let items = ui.sidebar.borrow().items().to_vec();
                items.iter().find(|item| item.title == title).map(|item| (item.machine.clone(), item.away.clone())).unwrap()
            };
            let (unknown, problem) = (places::UNKNOWN_MACHINE.to_owned(), places::UNKNOWN_MACHINE_PROBLEM.to_owned());
            assert_eq!(mark("Train"), (unknown.clone(), problem.clone()));
            assert_eq!(mark("render"), (unknown.clone(), problem));
            assert_eq!(mark("Billing"), (String::new(), String::new()));
            // And so does the open thread's header, with nothing to reconnect.
            ui.open_thread(train.thread.id);
            let session = ui.session.borrow();
            let shown = (session.thread_machine.clone(), session.thread_machine_away, session.thread_machine_problem.clone(), session.thread_machine_unknown);
            assert_eq!(shown, (unknown, true, places::UNKNOWN_MACHINE_PROBLEM.to_owned(), true));
        }
    }

    #[test]
    fn the_open_threads_machine_reaches_the_session_and_the_sidebar() {
        let ui = bare_ui();
        let (pc, here) = (Id::new(), Id::new());
        // Used last, it is listed first.
        let render = Project { machine: pc, last_used_at: 2, ..project("render", None) };
        let scratch = Project { machine: here, scratch: true, ..project("Scratch", None) };
        let local = Project { machine: here, ..project("Billing", None) };
        let train = ThreadView { state: ThreadState::Working, jobs_running: 2, ..profile_thread(&render, "Train", false) };
        let invoice = profile_thread(&local, "Invoice", false);
        ui.service_event(Event::Sidebar { projects: vec![scratch.clone(), render.clone(), local], threads: vec![train.clone(), invoice.clone()], scratch: Some(scratch.id), here: None });
        let shown = |ui: &Ui| {
            let session = ui.session.borrow();
            (session.thread_machine.clone(), session.thread_machine_away, session.thread_machine_since, session.thread_machine_problem.clone(), session.thread_jobs)
        };
        let marks = |ui: &Ui| {
            ui.sidebar.borrow().items().iter().map(|item| (item.title.clone(), item.machine.clone(), !item.away.is_empty(), item.detail.clone())).collect::<Vec<_>>()
        };
        // A machine set up as this very computer is no other machine.
        let connected = MachineView { connected: true, linked: true, ..machine("PC", Some(pc)) };
        ui.service_event(Event::Machines { machines: vec![connected.clone(), machine("Self", Some(here))] });
        ui.open_thread(train.thread.id);
        assert_eq!(shown(&ui), ("PC".into(), false, 5.0, String::new(), 2));
        let s = String::new;
        assert_eq!(
            marks(&ui),
            [
                ("Working".into(), s(), false, s()),
                ("Train".into(), "PC".into(), false, "running on PC".into()),
                ("render".into(), "PC".into(), false, s()),
                ("Billing".into(), s(), false, s()),
                ("Invoice".into(), s(), false, s()),
            ]
        );

        // It goes away: the sidebar and the header say so.
        let lost = MachineView { connected: false, since: 1_000, reason: Some("PC closed the connection before saying hello.".into()), ..connected.clone() };
        ui.service_event(Event::Machines { machines: vec![lost] });
        assert_eq!(shown(&ui), ("PC".into(), true, 1_000.0, String::new(), 2));
        assert!(marks(&ui)[1].2 && marks(&ui)[2].2);
        // Refused: its message.
        let refused = MachineView { connected: false, refused: true, reason: Some("PC answers as another computer.".into()), ..connected.clone() };
        ui.service_event(Event::Machines { machines: vec![refused] });
        assert_eq!(shown(&ui), ("PC".into(), true, 5.0, "PC answers as another computer.".into(), 2));
        // What Show me lacks there.
        assert_eq!(ui.session.borrow().thread_show_me, "");
        let without = MachineView { show_me: "waypipe isn't installed on PC".into(), ..connected.clone() };
        ui.service_event(Event::Machines { machines: vec![without] });
        assert_eq!(ui.session.borrow().thread_show_me, "waypipe isn't installed on PC");
        // A thread here has no machine.
        ui.open_thread(invoice.thread.id);
        assert_eq!(shown(&ui), (String::new(), false, 0.0, String::new(), 0));
        assert_eq!(ui.session.borrow().thread_show_me, "");
    }

    #[test]
    fn a_machines_test_is_shown_until_the_next() {
        let ui = bare_ui();
        let pc = Id::new();
        ui.service_event(Event::Machines { machines: vec![machine("PC", Some(pc)), machine("Lab", None)] });
        let shown = |ui: &Ui, at: usize| {
            let machines = ui.session.borrow().machines.clone();
            (machines[at]["testing"].clone(), machines[at]["test"].clone())
        };
        ui.test_machine("PC".into());
        assert_eq!(shown(&ui, 0), (json!(true), Value::Null));
        assert_eq!(shown(&ui, 1), (json!(false), Value::Null));
        ui.service_event(Event::MachineTested { name: "PC".into(), check: Some(check(&[], true, Some(true), true)), problem: None });
        let lines = test_lines("PC", &check(&[], true, Some(true), true));
        assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": lines, "problem": "" })));

        // Renamed, it keeps what its Test found; another Test starts afresh.
        ui.service_event(Event::Machines { machines: vec![machine("Box", Some(pc)), machine("Lab", None)] });
        assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": lines, "problem": "" })));
        ui.test_machine("Box".into());
        assert_eq!(shown(&ui, 0), (json!(true), Value::Null));
        ui.service_event(Event::MachineTested { name: "Box".into(), check: None, problem: Some("Box didn't answer in time.".into()) });
        assert_eq!(shown(&ui, 0), (json!(false), json!({ "lines": [], "problem": "Box didn't answer in time." })));

        // Removed, and added again under its name: nothing tested yet.
        ui.service_event(Event::Machines { machines: vec![machine("Lab", None)] });
        ui.service_event(Event::Machines { machines: vec![machine("Lab", None), machine("Box", None)] });
        assert_eq!(shown(&ui, 1), (json!(false), Value::Null));
    }

    #[test]
    fn parent_folder_goes_up_one() {
        assert_eq!(parent_folder("/a/b"), "/a");
        assert_eq!(parent_folder("/a"), "/");
        assert_eq!(parent_folder("/"), "/");
        assert_eq!(parent_folder("/a/b/"), "/a");
        assert_eq!(parent_folder("/a//b"), "/a");
        assert_eq!(parent_folder("/home/me/my project"), "/home/me");
        assert_eq!(parent_folder("~/x"), "~");
        assert_eq!(parent_folder("~"), "~");
        assert_eq!(parent_folder(""), "");
    }

    #[test]
    fn a_machines_folders_follow_the_last_ask() {
        let ui = bare_ui();
        let folders = |ui: &Ui| ui.session.borrow().folders.clone();
        let request = |ui: &Ui| id(folders(ui)["request"].as_str().unwrap()).unwrap();
        assert_eq!(folders(&ui)["waiting"], false);

        ui.list_folders("PC".into(), String::new());
        let home = request(&ui);
        assert_eq!(folders(&ui), json!({ "request": home.to_string(), "machine": "PC", "path": "", "folders": [], "problem": "", "waiting": true }));
        // Asked again before it said: only the last answer counts.
        ui.list_folders("PC".into(), "/srv".into());
        let srv = request(&ui);
        assert_ne!(srv, home);
        let answer = |request: Id, path: &str, names: &[&str], problem: Option<&str>| Event::Folders {
            request,
            machine: "PC".into(),
            path: path.into(),
            folders: names.iter().map(|name| name.to_string()).collect(),
            problem: problem.map(Into::into),
        };
        ui.service_event(answer(home, "/home/me", &["code"], None));
        assert_eq!(folders(&ui)["waiting"], true);
        assert_eq!(folders(&ui)["request"], srv.to_string());
        ui.service_event(answer(srv, "/srv", &["a b", "new\nline", ".dot"], None));
        assert_eq!(
            folders(&ui),
            json!({ "request": srv.to_string(), "machine": "PC", "path": "/srv", "folders": ["a b", "new\nline", ".dot"], "problem": "", "waiting": false })
        );

        // One that can't be listed says why, and shows nothing.
        ui.list_folders("PC".into(), "/srv/notes.txt".into());
        let file = request(&ui);
        ui.service_event(answer(file, "", &[], Some("/srv/notes.txt isn't a folder on pc.")));
        assert_eq!(
            folders(&ui),
            json!({ "request": file.to_string(), "machine": "PC", "path": "", "folders": [], "problem": "/srv/notes.txt isn't a folder on pc.", "waiting": false })
        );
        // A late answer to an earlier asking changes nothing.
        ui.service_event(answer(srv, "/srv", &["a b"], None));
        assert_eq!(folders(&ui)["problem"], "/srv/notes.txt isn't a folder on pc.");
    }

    #[test]
    fn what_a_test_found_in_words() {
        assert_eq!(
            test_lines("PC", &check(&["NVIDIA GeForce RTX 4090", "Intel Arc A380"], true, Some(true), true)),
            [
                "Kapelle 0.5.1",
                "Fedora Linux 43, 16 CPUs, NVIDIA GeForce RTX 4090, Intel Arc A380",
                "Machine id 6f1c0f3e-0000-4000-8000-000000000001",
                "Lingering: on",
                "waypipe: on both",
                "Invisible screen on PC: yes",
            ]
        );
        let lines = test_lines("PC", &check(&[], false, Some(false), true));
        assert_eq!(lines[1], "Fedora Linux 43, 16 CPUs, no GPU found");
        assert_eq!(lines[3], "Lingering: off — work there stops when you log out of it");
        assert_eq!(lines[4], "waypipe: only on this computer");
        assert_eq!(test_lines("PC", &check(&[], true, Some(true), false))[4], "waypipe: only on PC");
        assert_eq!(test_lines("PC", &check(&[], true, Some(false), false))[4], "waypipe: on neither");
        assert_eq!(test_lines("PC", &check(&[], true, None, true))[4], "waypipe on PC: unknown (its Kapelle is older)");
        let without = MachineCheck { screen_there: Some(false), screen_missing: vec!["kwin_wayland".into()], ..check(&[], true, None, true) };
        assert_eq!(test_lines("PC", &without)[5], "Invisible screen on PC: no — kwin_wayland not installed there; windows open on its own desktop");
        assert_eq!(test_lines("PC", &MachineCheck { screen_there: None, ..without })[5], "Invisible screen on PC: unknown (its Kapelle is older)");
    }

    fn pc_job(label: &str, started_at: i64, ended: bool) -> PcJob {
        PcJob { id: Id::new(), label: label.into(), command: format!("python {label}.py"), started_at, ended }
    }

    #[test]
    fn the_usage_reaches_the_session() {
        let ui = bare_ui();
        assert_eq!(ui.session.borrow().usage, Value::Null, "no meter before a reading");
        let usage = kapelle_core::protocol::UsageView {
            limits: vec![kapelle_core::usage::Limit { kind: "session".into(), label: "Session".into(), percent: 31.0, resets_at: Some(1_796_277_540) }],
            codex: Vec::new(),
            antigravity: Vec::new(),
            fetched_at: Some(1_796_270_000),
            error: None,
        };
        ui.service_event(Event::Usage { usage: usage.clone() });
        assert_eq!(ui.session.borrow().usage, serde_json::to_value(&usage).unwrap());
        assert_eq!(ui.session.borrow().usage["limits"][0]["resetsAt"], 1_796_277_540);
    }

    #[test]
    fn the_open_threads_pc_jobs_reach_the_session() {
        let ui = bare_ui();
        let pc = Id::new();
        let render = Project { machine: pc, ..project("render", None) };
        let (train, eval, export) = (pc_job("train", 1_000, false), pc_job("eval", 2_000, false), pc_job("export", 500, true));
        let mut denoiser = profile_thread(&render, "Train the denoiser", false);
        denoiser.thread.pc_jobs = vec![export.clone(), train.clone(), eval.clone()];
        let other = profile_thread(&render, "Other", false);
        ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
        assert_eq!(ui.session.borrow().pc_jobs, json!([]));

        // Those that haven't ended, as they are listed.
        ui.open_thread(denoiser.thread.id);
        assert_eq!(
            ui.session.borrow().pc_jobs,
            json!([
                { "id": train.id.to_string(), "label": "train", "command": "python train.py", "startedAt": 1_000 },
                { "id": eval.id.to_string(), "label": "eval", "command": "python eval.py", "startedAt": 2_000 },
            ])
        );
        // One ends.
        denoiser.thread.pc_jobs = vec![train.clone(), PcJob { ended: true, ..eval.clone() }];
        ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
        assert_eq!(ui.session.borrow().pc_jobs.as_array().unwrap().len(), 1);
        assert_eq!(ui.session.borrow().pc_jobs[0]["label"], "train");
        // Another thread has none; nor does no thread.
        ui.open_thread(other.thread.id);
        assert_eq!(ui.session.borrow().pc_jobs, json!([]));
        ui.open_thread(denoiser.thread.id);
        ui.close_thread();
        assert_eq!(ui.session.borrow().pc_jobs, json!([]));
    }

    #[test]
    fn a_jobs_output_is_shown_from_its_tail_and_kept_to_64_kib() {
        let ui = bare_ui();
        let pc = Id::new();
        let render = Project { machine: pc, ..project("render", None) };
        let (train, eval) = (pc_job("train", 1_000, false), pc_job("eval", 2_000, false));
        let mut denoiser = profile_thread(&render, "Train the denoiser", false);
        denoiser.thread.pc_jobs = vec![train.clone(), eval.clone()];
        let other = profile_thread(&render, "Other", false);
        ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
        ui.open_thread(denoiser.thread.id);
        let outputs = |ui: &Ui| ui.session.borrow().job_outputs.clone();
        let output = |thread: Id, job: Id, text: &str| Event::JobOutput { thread, job, text: text.into() };
        let (thread, train_id) = (denoiser.thread.id, train.id.to_string());
        assert_eq!(outputs(&ui), json!({}));

        // Output not asked for is dropped.
        ui.service_event(output(thread, train.id, "epoch 1\n"));
        assert_eq!(outputs(&ui), json!({}));
        // Asked for: it shows as it comes; another thread's doesn't.
        ui.watch_job(train.id, true);
        assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
        ui.service_event(output(thread, train.id, "epoch 2\n"));
        ui.service_event(output(other.thread.id, train.id, "not this\n"));
        ui.service_event(output(thread, train.id, "epoch 3\n"));
        assert_eq!(outputs(&ui), json!({ train_id.clone(): "epoch 2\nepoch 3\n" }));

        // A job that wrote a lot: only its last 64 KiB are kept, cut
        // between characters.
        let mut all = String::from("epoch 2\nepoch 3\n");
        for n in 0..40 {
            let piece = format!("{n}{}\n", "é".repeat(1_000));
            all.push_str(&piece);
            ui.service_event(output(thread, train.id, &piece));
        }
        let kept = outputs(&ui)[&train_id].as_str().unwrap().to_owned();
        assert!(all.len() > SHOWN_OUTPUT + 10_000);
        assert!(kept.len() <= SHOWN_OUTPUT && kept.len() > SHOWN_OUTPUT - 4, "{}", kept.len());
        assert!(all.ends_with(&kept));
        assert!(kept.ends_with(&format!("39{}\n", "é".repeat(1_000))));

        // Asked for again, it starts over: the service sends the tail again.
        ui.watch_job(train.id, true);
        assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
        ui.service_event(output(thread, train.id, "epoch 4\n"));
        assert_eq!(outputs(&ui), json!({ train_id.clone(): "epoch 4\n" }));
        // Hidden: let go of, and what still comes is dropped.
        ui.watch_job(train.id, false);
        ui.service_event(output(thread, train.id, "epoch 5\n"));
        assert_eq!(outputs(&ui), json!({}));

        // A job that ends takes its output along.
        ui.watch_job(train.id, true);
        ui.watch_job(eval.id, true);
        ui.service_event(output(thread, eval.id, "loss 0.1\n"));
        denoiser.thread.pc_jobs = vec![train.clone(), PcJob { ended: true, ..eval.clone() }];
        ui.service_event(sidebar_with(&[&render], &[&denoiser, &other]));
        assert_eq!(outputs(&ui), json!({ train_id.clone(): "" }));
        // So does another thread opened: the service stops the watch then.
        ui.open_thread(other.thread.id);
        assert_eq!(outputs(&ui), json!({}));
        ui.open_thread(denoiser.thread.id);
        ui.service_event(output(thread, train.id, "epoch 6\n"));
        assert_eq!(outputs(&ui), json!({}));
        // And no thread open.
        ui.watch_job(train.id, true);
        ui.close_thread();
        assert_eq!(outputs(&ui), json!({}));
        ui.watch_job(train.id, true);
        assert_eq!(outputs(&ui), json!({}));
    }
}
