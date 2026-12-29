//! What the window and the service say to each other. Plain data that can be
//! written as JSON: the window never reads the service's state any other
//! way, so another Kapelle's window and the Android app (`crate::access`)
//! send these commands and read these events too.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    AttachedFile, BackgroundTask, Id, Item, ModelChoice, PastedImage, PermissionMode, Project, ProviderInfo, QueuedMessage, SlashCommand, Thread,
    ThreadState, Ts,
};
use crate::profiles::Profile;
use crate::secrets::Secret;
use crate::t3::ChatInfo;
use crate::usage::Limit;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    /// Into `profile` (the one shown); a folder already in Kapelle moves there.
    /// `machine`: the name of the machine the folder is on; `None`: this one.
    /// On another machine, the folder is looked for there and kept by the
    /// path it answers with.
    AddProject {
        path: PathBuf,
        #[serde(default)]
        profile: Option<Id>,
        #[serde(default)]
        machine: Option<String>,
        /// A project here opens its programs on an invisible screen (`Project::screen`): asked
        /// for by the window of another computer. One that is a project already stays as it is.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        screen: bool,
    },
    /// Whether a project whose folder is here opens its programs on an invisible screen.
    SetProjectScreen { project: Id, on: bool },
    /// The project's folder is `path` from now on, on the machine named `machine` (`None`: this
    /// computer): one that is there already, nothing is copied. Its threads stay, and each goes on
    /// there with its history handed to its agent. Refused while any of them works. Answered with
    /// `Event::ProjectPlaced`.
    SetProjectPlace {
        project: Id,
        #[serde(default)]
        machine: Option<String>,
        path: PathBuf,
    },
    /// Every thread of the project went to another computer: it is removed here, if none is left.
    ProjectMoved { project: Id },
    /// The part `part` (from 0, one after another) of `thread` and its tasks, for another
    /// computer: `Event::ThreadExported`. From the first on, nothing changes in the thread until
    /// `ThreadMoved` or `KeepThread`, or whoever asked is gone. Refused while it works.
    ExportThread { thread: Id, part: u32 },
    /// A part of `thread`, exported by another computer, for `project` here: kept aside until its
    /// last, then the thread is there whole, under the same ids, or not at all. Each is answered
    /// with `Event::ThreadImported`.
    ImportThread { project: Id, thread: Id, part: Box<ThreadPart> },
    /// `thread` is on another computer now, as it was when its first part said this `digest`: it goes
    /// from here, unless anything of it or its tasks changed since.
    ThreadMoved { thread: Id, digest: String },
    /// `thread`, exported, stays here after all.
    KeepThread { thread: Id },
    RenameProject { project: Id, title: String },
    /// `color`: one of `model::PROJECT_COLORS`.
    SetProjectColor { project: Id, color: u8 },
    RemoveProject { project: Id },
    /// Lists the project in another profile; nothing else of it changes.
    MoveProject { project: Id, profile: Id },
    /// A scratch chat to another profile (other threads go with their project).
    MoveThread { thread: Id, profile: Id },
    AddProfile { name: String },
    RenameProfile { profile: Id, name: String },
    /// Its projects and scratch chats are in the first profile after.
    RemoveProfile { profile: Id },
    /// `activity`: a Plasma activity's id, taken from any other profile
    /// that had it; `None`: none.
    SetProfileActivity { profile: Id, activity: Option<String> },
    /// Item events are sent for this thread until another is opened.
    OpenThread { thread: Id },
    /// `OpenThread`, but `ThreadOpened` brings only the thread's last `rows` rows, and says
    /// whether there are earlier ones: a row is an item with no parent in the thread, and comes
    /// with the items under it (a subagent's, under its tool call). A remote client's, so that a
    /// long thread doesn't travel whole.
    OpenThreadEnd { thread: Id, rows: u32 },
    /// Up to `rows` of `thread`'s rows before the row of the item `before` (`None`: its last),
    /// as `ItemsRead`; the thread needn't be open, and what is open stays so.
    ReadItems {
        thread: Id,
        #[serde(default)]
        before: Option<Id>,
        rows: u32,
    },
    /// The item `item` of `thread` and those right under it, as `ItemRead`: for a client that
    /// asked for lean threads (`access::lean`), to which it comes whole from then on.
    ReadItem { thread: Id, item: Id },
    CloseThread,
    /// A `thread` nobody has seen yet is made in `project`: whoever sends
    /// the first message picks the thread's id. `images` and `files` go
    /// with the text.
    Send {
        thread: Id,
        project: Id,
        text: String,
        #[serde(default)]
        images: Vec<PastedImage>,
        #[serde(default)]
        files: Vec<AttachedFile>,
        model: ModelChoice,
        permission_mode: PermissionMode,
        /// A new scratch chat's profile (the one shown); ignored otherwise.
        #[serde(default)]
        profile: Option<Id>,
    },
    Stop { thread: Id },
    /// `answers`: by question text, the chosen labels or one free text.
    AnswerQuestion { thread: Id, item: Id, answers: BTreeMap<String, Vec<String>> },
    AnswerApproval { thread: Id, item: Id, allow: bool },
    /// "Review edits" on or off, from the agent's next edit on; before a thread's first message, for
    /// when that makes it. Nothing for an agent whose edits can't be reviewed.
    SetReviewEdits { thread: Id, on: bool },
    /// What the edit `item`, under review, would make of its file as it is now.
    ReadProposal { thread: Id, item: Id },
    /// The user's answer to an edit under review.
    AnswerEdit { thread: Id, item: Id, answer: EditAnswer },
    /// The user gives `thread`'s agent the secret `ask` asked for. Its `Debug` never shows `value`.
    GiveSecret { thread: Id, ask: Id, value: Secret },
    /// The user won't give the secret `ask` asked for.
    RefuseSecret { thread: Id, ask: Id },
    /// From the next message on.
    SetThreadOptions { thread: Id, model: ModelChoice, permission_mode: PermissionMode },
    RenameThread { thread: Id, title: String },
    RegenerateTitle { thread: Id },
    Settle { thread: Id },
    Unsettle { thread: Id },
    DeleteThread { thread: Id },
    SendQueuedNow { thread: Id, queued: Id },
    RemoveQueued { thread: Id, queued: Id },
    /// `None`: titles are the first line of the first message.
    SetTitleModel { model: Option<ModelChoice> },
    /// What a new thread starts with.
    SetDefaultModel { model: ModelChoice },
    /// `target` as written in the chat: `src/ui.rs:42`. In `thread`'s own
    /// folder if it has one, else in the project's.
    ReadFile {
        request: Id,
        project: Id,
        #[serde(default)]
        thread: Option<Id>,
        target: String,
    },
    /// An image an agent showed, `target` as written in its Markdown; found
    /// as `ReadFile` finds a file.
    ReadImage {
        project: Id,
        #[serde(default)]
        thread: Option<Id>,
        target: String,
    },
    /// The files and folders in the folder `ReadFile` reads from, to name one in a message:
    /// `Event::FilesListed`.
    ListFiles {
        request: Id,
        project: Id,
        #[serde(default)]
        thread: Option<Id>,
    },
    /// The threads in which one message, the user's or the agent's, holds every word of `text`, in
    /// any letter case: `Event::MessagesFound`. A newer search of the same client's takes its
    /// place, and it isn't answered.
    SearchMessages { request: Id, text: String },
    /// The commands `provider`'s agent takes in a project's folder; `None`: the default agent's (an
    /// older client's asking).
    ListCommands {
        project: Id,
        #[serde(default)]
        provider: Option<String>,
    },
    /// The chat's text size in points; `None`: the system's.
    SetTextSize { size: Option<u32> },
    /// Shows or hides a provider's limits in the usage meter (`claude`, `codex`, or `antigravity`).
    SetUsageShown { provider: String, shown: bool },
    /// Connects to the machine named `name` at once, without waiting for
    /// the next try; also after it was refused.
    ReconnectMachine { name: String },
    /// A machine reached by `ssh ssh`, using the data `data` there (`None`
    /// or empty: `default`). Nothing is dialed until it is used.
    AddMachine {
        name: String,
        ssh: String,
        #[serde(default)]
        data: Option<String>,
    },
    /// The machine named `name` is named `new_name` from now on, and
    /// reached that way. What it is doing goes on; a new destination is
    /// dialed at once, and refused if it answers as another computer.
    EditMachine {
        name: String,
        new_name: String,
        ssh: String,
        #[serde(default)]
        data: Option<String>,
    },
    /// Refused while it has projects.
    RemoveMachine { name: String },
    /// The machine named `name`, refused because another computer than
    /// before answered there (`MachineView::other_id_answered`), is that
    /// computer from now on: its projects move to it, and it is dialed
    /// again. Refused otherwise.
    AcceptMachine { name: String },
    /// Asks the machine named `name` what it is, through its link:
    /// `Event::MachineTested`.
    TestMachine { name: String },
    /// The folders in `path` on the machine named `machine` (`""`: its
    /// home folder; machine `""`: this computer): `Event::Folders`.
    ListFolders { request: Id, machine: String, path: String },
    /// Stops `thread`'s job `job` on its machine; its end comes as any
    /// job's, in a note. A job that isn't the thread's is left alone.
    StopJob { thread: Id, job: Id },
    /// Starts `thread`'s job `job` again on its machine through waypipe,
    /// its window on this computer ("Show me").
    ShowJob { thread: Id, job: Id },
    /// Streams the output of `thread`'s job `job` as `Event::JobOutput`
    /// while `watch`, from its last 64 KiB on. A watch ends with `watch:
    /// false`, when another thread is opened or this one closed, and when
    /// the job ends.
    WatchJob { thread: Id, job: Id, watch: bool },
    /// T3 Code's chats, to choose some to import.
    ListT3Chats,
    /// Imports T3 Code's chats `chats` (their ids), one after another;
    /// those already imported are left out.
    /// Projects and scratch chats made for them go into `profile`.
    ImportT3Chats {
        chats: Vec<String>,
        #[serde(default)]
        profile: Option<Id>,
    },
    /// Whether this Kapelle takes clients (other Kapelles' windows, the Android app), and where:
    /// `listen` for direct connections, `relay` to be reachable through. `Event::RemoteAccess`.
    SetRemoteAccess {
        enabled: bool,
        #[serde(default)]
        listen: Option<String>,
        #[serde(default)]
        relay: Option<String>,
    },
    /// The password this Kapelle shows its relay to be registered there; `None` or empty: none.
    /// Its `Debug` never shows it.
    SetRelayPassword {
        #[serde(default)]
        password: Option<Secret>,
    },
    /// A pairing link good for one device, for 10 minutes, shown in `Event::RemoteAccess`; the
    /// device it pairs may do `may` (`None`: what a phone needs, `Allows::PHONE`).
    PairDevice {
        #[serde(default)]
        may: Option<crate::config::Allows>,
    },
    /// What the paired key `key` may do here from now on. A key known only as a computer this
    /// one uses is kept as a device too.
    SetAllows { key: String, may: crate::config::Allows },
    /// The pairing link shown is good no more.
    CancelPairing,
    /// The device with `key` is let in no more; one connected is cut off.
    RemoveDevice { key: String },
    /// Pairs with the Kapelle whose pairing link is `link`, to open it from here.
    PairWithHost { link: String },
    /// Stops the jobs that the paired computer with `key` started on this one.
    StopJobsOf { key: String },
    /// Forgets the other Kapelle named `name`.
    RemoveRemoteHost { name: String },
    /// Asks each Kapelle this one opens what it lets this computer do now (and who it is),
    /// for Settings → Computers.
    CheckComputers,
    /// From a window onto a service without one (`crate::local`): stop it, at once or once no
    /// thread works, and with `restart` start it again as the program now on disk. Sent on the
    /// window socket as `local::Message::Stop`, which a service of any version takes.
    StopService { restart: bool, when_idle: bool },
    /// "Keep running without a window": its user unit written and enabled, or disabled and gone.
    SetKeepRunning { on: bool },
    /// Lingering turned on, so that the unit runs from the computer's start.
    EnableLinger,
    Shutdown,
}

/// A part of a thread on its way to another computer: about 4 MiB, so that a long one doesn't
/// travel in one message.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadPart {
    /// Its place among them, from 0.
    pub part: u32,
    /// In the first: the thread, then its tasks.
    pub threads: Vec<Thread>,
    /// In the first: what `ThreadMoved` names it by, of all that is in them.
    pub digest: String,
    /// In the first: where the files its messages link to are on the computer it leaves.
    pub folders: Option<MovedFolders>,
    /// Their items, each thread's in order.
    pub items: Vec<Item>,
    /// In the first: the messages waiting their turn.
    pub queue: Vec<QueuedMessage>,
    pub files: Vec<MovedFile>,
    /// In the first: the secrets the user gave them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<MovedSecret>,
    /// No part comes after it.
    pub last: bool,
}

/// A secret the user gave `thread`'s agent as `label`. Without its value, it couldn't be read back
/// from where it was.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MovedSecret {
    pub thread: Id,
    pub label: String,
    #[serde(default)]
    pub value: Option<Secret>,
}

/// Where a computer keeps what its threads' messages link to.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct MovedFolders {
    pub pasted: String,
    pub attached: String,
    pub imported: String,
}

/// Which of those folders a file is in.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum MovedKind {
    /// An image pasted into a message, right in its folder.
    Pasted,
    /// A file attached to one, in its thread's folder there.
    Attached,
    /// One that came with a chat imported from T3 Code, in a folder of its own there.
    Imported,
}

/// A file a message links to, or a piece of a large one: its pieces come one after another.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MovedFile {
    pub kind: MovedKind,
    /// The folder in the kind's folder it is in; empty for a pasted image.
    #[serde(default)]
    pub folder: String,
    pub name: String,
    /// In standard base64.
    pub data: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FileBody {
    Text { text: String },
    /// An image, as `ImageBody::Image`: `data:<type>;base64,…`.
    Image { url: String },
    NotText,
    /// Named as an image, but not one that can be shown.
    NotImage,
    TooLarge { bytes: u64 },
    Missing,
    Unreadable { message: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ImageBody {
    /// `data:<type>;base64,…`, ready to be shown.
    Image { url: String },
    NotImage,
    TooLarge { bytes: u64 },
    Missing,
    Unreadable { message: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    #[serde(flatten)]
    pub thread: Thread,
    pub state: ThreadState,
    /// The agent waits for an answer.
    pub needs_user: bool,
    /// Its last turn failed.
    pub failed: bool,
    /// A turn is running (background work alone doesn't count).
    #[serde(default)]
    pub turn_running: bool,
    /// Its jobs running on another machine.
    #[serde(default)]
    pub jobs_running: u32,
}

impl ThreadView {
    /// Whether it is another thread's task: it has no row of its own in the sidebar, and is
    /// counted through its parent.
    pub fn is_task(&self) -> bool {
        self.thread.task.is_some()
    }
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub title_model: Option<ModelChoice>,
    pub default_model: ModelChoice,
    pub default_permission_mode: PermissionMode,
    /// The chat's text size in points; `None`: the system's.
    #[serde(default)]
    pub text_size: Option<u32>,
    /// Whether the usage meter shows Claude's, Codex's, and Antigravity's limits.
    #[serde(default = "yes")]
    pub show_claude_usage: bool,
    #[serde(default = "yes")]
    pub show_codex_usage: bool,
    #[serde(default = "yes")]
    pub show_antigravity_usage: bool,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

/// A thread found by what was said in it: by the newest message that matches.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub thread: Id,
    pub item: Id,
    /// What it says there, on one line.
    pub line: String,
}

/// What the user makes of an edit under review.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EditAnswer {
    /// It lands as the agent wrote it.
    Accept,
    /// So do those after it, until the agent is done or the next message.
    AcceptRest,
    /// The whole file as it is to be, and as it was when the user began to change it: it doesn't
    /// land over another.
    Text { text: String, before: String },
    /// Nothing lands; `why` is told to the agent, unless it is empty.
    Reject { why: String },
}

/// An edit under review, as a file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ProposalBody {
    /// The file as it is and as the edit would make it; the first line that differs, from 0.
    Text { before: String, after: String, first_line: usize },
    /// It can't be shown to be changed: why.
    None { why: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// `scratch`: the id of the project kept for scratch chats, made or
    /// not; `None` only from a Kapelle that had none. `here`: this
    /// computer's id, as its projects have it; `None` only from a Kapelle
    /// that didn't say.
    Sidebar {
        projects: Vec<Project>,
        threads: Vec<ThreadView>,
        #[serde(default)]
        scratch: Option<Id>,
        #[serde(default)]
        here: Option<Id>,
    },
    /// `earlier`: rows before these were left out (`OpenThreadEnd`).
    ThreadOpened {
        thread: Id,
        items: Vec<Item>,
        queue: Vec<QueuedMessage>,
        #[serde(default)]
        earlier: bool,
    },
    /// What `ReadItems` asked for, in order; `earlier`: there are rows before these.
    ItemsRead { thread: Id, items: Vec<Item>, earlier: bool },
    /// What `ReadItem` asked for: the item, then those right under it, in order; none when it is
    /// gone.
    ItemRead { thread: Id, items: Vec<Item> },
    ItemAdded { item: Item },
    ItemChanged { item: Item },
    /// Text that arrived for a streaming item since the last of these.
    TextAppended { thread: Id, item: Id, delta: String },
    QueueChanged { thread: Id, queue: Vec<QueuedMessage> },
    Providers { providers: Vec<ProviderInfo> },
    Settings { settings: SettingsView },
    /// The message wasn't taken; `text` is handed back, and the `images`
    /// pasted into it and the `files` attached to it that it doesn't link
    /// to yet.
    SendFailed {
        thread: Id,
        text: String,
        message: String,
        #[serde(default)]
        images: Vec<PastedImage>,
        #[serde(default)]
        files: Vec<AttachedFile>,
    },
    Problem { message: String },
    /// What an edit under review would make of its file. `stale`: the user's text wasn't taken, as
    /// the file isn't what it was made from any more; `body` is made from it as it is.
    Proposal { thread: Id, item: Id, stale: bool, body: ProposalBody },
    FileOpened { request: Id, path: PathBuf, display: String, line: Option<u32>, markdown: bool, body: FileBody },
    ImageRead {
        project: Id,
        #[serde(default)]
        thread: Option<Id>,
        target: String,
        body: ImageBody,
    },
    /// What `ListFiles` asked for: paths from the folder, a folder's ending in `/`; `more`: not
    /// all there are. `problem`: why there are none.
    FilesListed {
        request: Id,
        paths: Vec<String>,
        #[serde(default)]
        more: bool,
        #[serde(default)]
        problem: Option<String>,
    },
    /// What `SearchMessages` found.
    MessagesFound { request: Id, found: Vec<Found> },
    /// The commands `provider`'s agent takes in a project's folder; `None`: an older Kapelle, which
    /// doesn't say whose.
    Commands {
        project: Id,
        #[serde(default)]
        provider: Option<String>,
        commands: Vec<SlashCommand>,
    },
    /// What a thread's agent runs in the background now.
    Background { thread: Id, tasks: Vec<BackgroundTask> },
    /// T3 Code's chats, newest first, those already imported marked.
    T3Chats { chats: Vec<ChatInfo> },
    /// T3 Code's chats can't be read: no database, or one laid out otherwise.
    T3Unavailable { message: String },
    /// `done` of the `total` chats being imported are imported or failed.
    T3ImportProgress { done: usize, total: usize },
    /// The import is over: `imported` chats came in, `failed` didn't.
    T3ImportDone { imported: usize, failed: Vec<ImportFailure> },
    /// Every machine in the settings, sent at the start and when one
    /// connects, disconnects or is refused. `own`: this computer's own machine service, once a
    /// project here runs through it (`Project::screen`).
    Machines {
        machines: Vec<MachineView>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own: Option<Box<MachineView>>,
    },
    /// What `TestMachine` found: what the machine says of itself, or why
    /// it couldn't be asked.
    MachineTested {
        name: String,
        #[serde(default)]
        check: Option<MachineCheck>,
        #[serde(default)]
        problem: Option<String>,
    },
    /// The folders `ListFolders` asked for: `path` is the folder's path as
    /// the machine answered it (`""` if it couldn't be listed), `folders`
    /// its subfolders' names, hidden ones last; `problem` why it couldn't.
    Folders {
        request: Id,
        machine: String,
        path: String,
        folders: Vec<String>,
        #[serde(default)]
        problem: Option<String>,
    },
    /// `SetProjectPlace` was done, or why it wasn't.
    ProjectPlaced {
        project: Id,
        #[serde(default)]
        problem: Option<String>,
    },
    /// What `ExportThread` asked for, or why the thread can't be given.
    ThreadExported {
        thread: Id,
        #[serde(default)]
        part: Option<Box<ThreadPart>>,
        #[serde(default)]
        problem: Option<String>,
    },
    /// The part `part` of `thread` was taken, or why the thread can't be. `done`: the thread is
    /// here, whole; said to the first part of one that came before.
    ThreadImported {
        thread: Id,
        part: u32,
        done: bool,
        #[serde(default)]
        problem: Option<String>,
    },
    /// New output of a job `WatchJob` watches, decoded lossily.
    JobOutput { thread: Id, job: Id, text: String },
    /// The plans' usage, sent when it changes; never while there is no reading of any agent's.
    Usage { usage: UsageView },
    /// A top-level thread just started waiting for the user or ended its turn, sent right after
    /// the sidebar that shows it. The window decides whether the user needs telling.
    Notify { thread: Id, kind: NotifyKind, title: String, body: String },
    /// The secrets `thread`'s agent asks the user for and waits on, oldest first; empty when none.
    /// Sent when they change, and after `ThreadOpened`.
    Secrets { thread: Id, asks: Vec<SecretAsk> },
    /// Remote access as it is now: sent at the start and when anything of it changes.
    RemoteAccess { view: RemoteAccessView },
    /// Only to a window showing another Kapelle: whether it is connected to it, and why not.
    RemoteHost {
        name: String,
        connected: bool,
        #[serde(default)]
        reason: Option<String>,
    },
    /// The service is stopping, as a window onto it asked; `restart`: it starts again at once.
    Stopping { restart: bool },
    /// Kapelle was started again on this computer while this window was open: show it.
    Raise {
        #[serde(default)]
        activation_token: Option<String>,
    },
    /// Only to a window onto the service on this computer (`local::client`), from its own side:
    /// whether it is connected to it, and why not.
    Service {
        connected: bool,
        #[serde(default)]
        reason: Option<String>,
    },
    /// From `local::client`: the service on this computer is Kapelle `kapelle`, not this window's
    /// version, with `working` threads that restarting it would stop. Nothing else of it comes.
    ServiceOutdated { kapelle: String, working: u32 },
}

/// Remote access, as the settings show it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessView {
    pub enabled: bool,
    pub listen: Option<String>,
    pub relay: Option<String>,
    /// This Kapelle's key, once it has one.
    #[serde(default)]
    pub key: Option<String>,
    /// Why clients can't be taken as asked: the port can't be listened on, no key.
    #[serde(default)]
    pub problem: Option<String>,
    /// Whether the relay has this Kapelle registered; `None`: no relay, or not tried yet.
    #[serde(default)]
    pub relay_up: Option<bool>,
    /// Why it isn't.
    #[serde(default)]
    pub relay_reason: Option<String>,
    /// A password is kept for the relay (the password itself is never sent to a window).
    #[serde(default)]
    pub relay_password_set: bool,
    /// The pairing link in force, with its QR code.
    #[serde(default)]
    pub pairing: Option<PairingView>,
    /// A pairing with another Kapelle under way.
    #[serde(default)]
    pub pairing_with_host: bool,
    /// How the last pairing with another Kapelle went: `None` while none was tried.
    #[serde(default)]
    pub paired_with_host: Option<String>,
    /// Every paired key, once: the devices let in and the Kapelles this one opens, one row
    /// for a key that is both.
    #[serde(default)]
    pub paired: Vec<PairedView>,
    /// "Keep running without a window".
    #[serde(default)]
    pub keep_running: KeepRunningView,
}

/// Whether this computer's Kapelle keeps running without a window, as Settings → Computers shows.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct KeepRunningView {
    /// Its unit is enabled: from the next start, Kapelle runs without its window.
    pub on: bool,
    /// There is a systemd here to run it.
    pub offered: bool,
    /// Lingering is on: it runs from the computer's start, and on after logging out.
    pub lingering: bool,
    /// Why the switch or lingering couldn't be changed.
    pub problem: Option<String>,
    /// This service runs without a window, and windows open onto it: with the switch off, it
    /// still runs until it is stopped.
    pub windowless: bool,
}

/// A paired phone or computer, as Settings → Computers shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PairedView {
    pub name: String,
    pub key: String,
    /// Another computer's Kapelle, not a phone.
    pub computer: bool,
    /// How many connections it has open here now.
    pub connected: u32,
    /// When it paired, unix seconds; 0: not known.
    pub paired: i64,
    /// What it may do here.
    pub may: crate::config::Allows,
    /// What it lets this computer do there, as it last said; `None`: not known.
    pub allows: Option<crate::config::Allows>,
    /// Where this computer reaches it, if it does.
    pub direct: Vec<String>,
    pub relay: Option<String>,
    /// This computer can open it.
    pub host: bool,
    /// The ssh machine that is the same computer (the same service id), by name.
    pub machine: Option<String>,
    /// What it said when last asked, when that wasn't a welcome: why it refused, or why it
    /// couldn't be reached.
    #[serde(default)]
    pub said: Option<String>,
    /// The version of its Kapelle, as it last said.
    #[serde(default)]
    pub kapelle: Option<String>,
    /// How many jobs it started run on this computer now.
    #[serde(default)]
    pub jobs_here: u32,
    /// It isn't paired any more: listed until those jobs end.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    pub link: String,
    /// The link as a QR code: `data:image/png;base64,…`.
    pub qr: String,
    /// When it stops being good, unix seconds.
    pub until: i64,
}

/// A secret an agent asks the user for: what it is, why it is needed, and a hint for the field.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SecretAsk {
    pub id: Id,
    pub label: String,
    pub reason: String,
    #[serde(default)]
    pub placeholder: Option<String>,
}

/// Why a thread wants the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NotifyKind {
    /// It asks something: a question, an approval.
    Waiting,
    /// Its turn ended.
    Finished,
    /// Its turn ended with an error.
    Failed,
}

/// The plan's usage, as the meter shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageView {
    /// Claude's, from the shared reading.
    pub limits: Vec<Limit>,
    /// Codex's, as its app-server last said them.
    #[serde(default)]
    pub codex: Vec<Limit>,
    /// Antigravity's, from `agy usage --json`.
    #[serde(default)]
    pub antigravity: Vec<Limit>,
    /// When the newest of the three was read, in unix seconds.
    pub fetched_at: Option<i64>,
    /// Why the last try to read them failed, if it did: `UsageFile::error`.
    pub error: Option<String>,
}

/// Another machine, as the window shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    pub name: String,
    /// Its id, once it was seen.
    pub id: Option<Id>,
    pub connected: bool,
    /// Since when it is connected, or not: when its link opened, if it
    /// hasn't connected since.
    pub since: Ts,
    /// Why it isn't connected, if a try failed or it was refused.
    pub reason: Option<String>,
    /// Its jobs still running.
    pub jobs_running: u32,
    /// What ssh is given to reach it.
    #[serde(default)]
    pub ssh: String,
    /// The data used there; `None`: `default`.
    #[serde(default)]
    pub data: Option<String>,
    /// Kapelle keeps a link to it now; without one, `connected` says
    /// nothing of it.
    #[serde(default)]
    pub linked: bool,
    /// Nothing is tried again until asked (`ReconnectMachine`).
    #[serde(default)]
    pub refused: bool,
    /// Whether its service outlives the ssh session, as its status last
    /// said; `None` until it said.
    #[serde(default)]
    pub lingering: Option<bool>,
    /// Commands of its threads that Kapelle waits for the answer of (not
    /// jobs): they run on there if Kapelle quits.
    #[serde(default)]
    pub calls_running: u32,
    /// It is refused because another computer than before answered there,
    /// which `AcceptMachine` takes it to be.
    #[serde(default)]
    pub other_id_answered: bool,
    /// Why "Show me" can't start its jobs' apps here (waypipe missing on
    /// either end); empty when it can.
    #[serde(default)]
    pub show_me: String,
}

/// What a machine said of itself when it was tested.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineCheck {
    /// Its Kapelle's version.
    pub kapelle: String,
    pub id: Id,
    pub os: String,
    pub cpus: u32,
    /// The GPUs' names; empty if none was found.
    pub gpus: Vec<String>,
    pub lingering: bool,
    /// Whether waypipe is installed there; `None`: its Kapelle is older
    /// than the question.
    pub waypipe_there: Option<bool>,
    /// Whether waypipe is installed on this computer.
    pub waypipe_here: bool,
    /// Whether an invisible screen can be had there; `None`: its Kapelle
    /// is older than the question.
    #[serde(default)]
    pub screen_there: Option<bool>,
    /// What it lacks for the invisible screen and its screenshots
    /// (`MachineStatus::screen_missing`).
    #[serde(default)]
    pub screen_missing: Vec<String>,
}

/// A chat the import couldn't bring in, and why.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportFailure {
    pub title: String,
    pub message: String,
}

/// What the window calls the machine of a project whose machine isn't in
/// the settings any more, or is there without an id.
pub const UNKNOWN_MACHINE: &str = "unknown computer";

/// Why such a project's machine can't be reached.
pub const UNKNOWN_MACHINE_PROBLEM: &str = "This project's computer isn't in Kapelle's settings any more.";

/// Where a project is, as the window shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place<'a> {
    /// This computer.
    Here,
    /// One of the other machines in the settings.
    On(&'a MachineView),
    /// Another machine than this computer, but none in the settings (or
    /// one there without an id): nothing can reach it.
    Unknown,
}

/// Where a project on the machine with the id `machine` is. `here` is this
/// computer's id; until it is known, a project on none of `machines` is
/// taken to be here.
pub fn place(machine: Id, here: Option<Id>, machines: &[MachineView]) -> Place<'_> {
    if here == Some(machine) {
        return Place::Here;
    }
    match machines.iter().find(|known| known.id == Some(machine)) {
        Some(known) => Place::On(known),
        None if here.is_some() => Place::Unknown,
        None => Place::Here,
    }
}

/// Whether `machine` is shown as disconnected: Kapelle keeps a link to it
/// that isn't connected and has failed (a link on its first try is
/// connecting, as the Machines page says), or it was refused.
pub fn machine_away(machine: &MachineView) -> bool {
    machine.refused || (machine.linked && !machine.connected && machine.reason.as_deref().is_some_and(|reason| !reason.is_empty()))
}

impl Command {
    /// Follows which thread a window has open, as both the window socket's client and a remote
    /// one keep it to open again on a new connection: `open` is the command that opened it, sent
    /// again as it was.
    pub fn follow_open(&self, open: &mut Option<Command>) {
        match self {
            Command::OpenThread { .. } | Command::OpenThreadEnd { .. } => *open = Some(self.clone()),
            Command::CloseThread => *open = None,
            _ => {}
        }
    }

    /// The thread it is about, if it is about one: a window showing several computers sends it
    /// where that thread is. Every command is named, so that a new one is decided on.
    pub fn thread(&self) -> Option<Id> {
        match self {
            Command::MoveThread { thread, .. }
            | Command::OpenThread { thread }
            | Command::OpenThreadEnd { thread, .. }
            | Command::ReadItems { thread, .. }
            | Command::ReadItem { thread, .. }
            | Command::Send { thread, .. }
            | Command::Stop { thread }
            | Command::AnswerQuestion { thread, .. }
            | Command::AnswerApproval { thread, .. }
            | Command::SetReviewEdits { thread, .. }
            | Command::ReadProposal { thread, .. }
            | Command::AnswerEdit { thread, .. }
            | Command::GiveSecret { thread, .. }
            | Command::RefuseSecret { thread, .. }
            | Command::SetThreadOptions { thread, .. }
            | Command::RenameThread { thread, .. }
            | Command::RegenerateTitle { thread }
            | Command::Settle { thread }
            | Command::Unsettle { thread }
            | Command::DeleteThread { thread }
            | Command::SendQueuedNow { thread, .. }
            | Command::RemoveQueued { thread, .. }
            | Command::StopJob { thread, .. }
            | Command::ShowJob { thread, .. }
            | Command::ExportThread { thread, .. }
            | Command::ThreadMoved { thread, .. }
            | Command::KeepThread { thread }
            | Command::WatchJob { thread, .. } => Some(*thread),
            Command::ReadFile { thread, .. } | Command::ReadImage { thread, .. } | Command::ListFiles { thread, .. } => *thread,
            Command::AddProject { .. }
            | Command::RenameProject { .. }
            | Command::SetProjectColor { .. }
            | Command::RemoveProject { .. }
            | Command::SetProjectScreen { .. }
            | Command::SetProjectPlace { .. }
            | Command::ProjectMoved { .. }
            // On the computer it leaves, a thread of this id is another's.
            | Command::ImportThread { .. }
            | Command::MoveProject { .. }
            | Command::AddProfile { .. }
            | Command::RenameProfile { .. }
            | Command::RemoveProfile { .. }
            | Command::SetProfileActivity { .. }
            | Command::CloseThread
            | Command::SetTitleModel { .. }
            | Command::SetDefaultModel { .. }
            | Command::SearchMessages { .. }
            | Command::ListCommands { .. }
            | Command::SetTextSize { .. }
            | Command::SetUsageShown { .. }
            | Command::ReconnectMachine { .. }
            | Command::AddMachine { .. }
            | Command::EditMachine { .. }
            | Command::RemoveMachine { .. }
            | Command::AcceptMachine { .. }
            | Command::TestMachine { .. }
            | Command::ListFolders { .. }
            | Command::ListT3Chats
            | Command::ImportT3Chats { .. }
            | Command::SetRemoteAccess { .. }
            | Command::SetRelayPassword { .. }
            | Command::PairDevice { .. }
            | Command::SetAllows { .. }
            | Command::CancelPairing
            | Command::RemoveDevice { .. }
            | Command::PairWithHost { .. }
            | Command::RemoveRemoteHost { .. }
            | Command::StopJobsOf { .. }
            | Command::CheckComputers
            | Command::StopService { .. }
            | Command::SetKeepRunning { .. }
            | Command::EnableLinger
            | Command::Shutdown => None,
        }
    }

    /// The project it is about, if it names one; as `thread`, for a thread not known yet and for
    /// what is done to a project.
    pub fn project(&self) -> Option<Id> {
        match self {
            Command::RenameProject { project, .. }
            | Command::SetProjectColor { project, .. }
            | Command::RemoveProject { project }
            | Command::SetProjectScreen { project, .. }
            | Command::SetProjectPlace { project, .. }
            | Command::ProjectMoved { project }
            | Command::ImportThread { project, .. }
            | Command::MoveProject { project, .. }
            | Command::Send { project, .. }
            | Command::ReadFile { project, .. }
            | Command::ReadImage { project, .. }
            | Command::ListFiles { project, .. }
            | Command::ListCommands { project, .. } => Some(*project),
            Command::AddProject { .. }
            | Command::ExportThread { .. }
            | Command::ThreadMoved { .. }
            | Command::KeepThread { .. }
            | Command::MoveThread { .. }
            | Command::AddProfile { .. }
            | Command::RenameProfile { .. }
            | Command::RemoveProfile { .. }
            | Command::SetProfileActivity { .. }
            | Command::OpenThread { .. }
            | Command::OpenThreadEnd { .. }
            | Command::ReadItems { .. }
            | Command::ReadItem { .. }
            | Command::CloseThread
            | Command::Stop { .. }
            | Command::AnswerQuestion { .. }
            | Command::AnswerApproval { .. }
            | Command::SetReviewEdits { .. }
            | Command::ReadProposal { .. }
            | Command::AnswerEdit { .. }
            | Command::GiveSecret { .. }
            | Command::RefuseSecret { .. }
            | Command::SetThreadOptions { .. }
            | Command::RenameThread { .. }
            | Command::RegenerateTitle { .. }
            | Command::Settle { .. }
            | Command::Unsettle { .. }
            | Command::DeleteThread { .. }
            | Command::SendQueuedNow { .. }
            | Command::RemoveQueued { .. }
            | Command::SetTitleModel { .. }
            | Command::SetDefaultModel { .. }
            | Command::SearchMessages { .. }
            | Command::SetTextSize { .. }
            | Command::SetUsageShown { .. }
            | Command::ReconnectMachine { .. }
            | Command::AddMachine { .. }
            | Command::EditMachine { .. }
            | Command::RemoveMachine { .. }
            | Command::AcceptMachine { .. }
            | Command::TestMachine { .. }
            | Command::ListFolders { .. }
            | Command::StopJob { .. }
            | Command::ShowJob { .. }
            | Command::WatchJob { .. }
            | Command::ListT3Chats
            | Command::ImportT3Chats { .. }
            | Command::SetRemoteAccess { .. }
            | Command::SetRelayPassword { .. }
            | Command::PairDevice { .. }
            | Command::SetAllows { .. }
            | Command::CancelPairing
            | Command::RemoveDevice { .. }
            | Command::PairWithHost { .. }
            | Command::RemoveRemoteHost { .. }
            | Command::StopJobsOf { .. }
            | Command::CheckComputers
            | Command::StopService { .. }
            | Command::SetKeepRunning { .. }
            | Command::EnableLinger
            | Command::Shutdown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::model::tests::{choice, thread_at};
    use crate::model::{ItemBody, ModelInfo, ModelOption, TitleSource};

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
        let json = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
    }

    fn id() -> Id {
        Id::new()
    }

    fn thread_part() -> ThreadPart {
        let thread = thread_at(5);
        ThreadPart {
            part: 0,
            folders: Some(MovedFolders { pasted: "/d/pasted".into(), attached: "/d/attached".into(), imported: "/d/imported".into() }),
            items: vec![Item { id: id(), thread: thread.id, parent: None, created_at: 1, updated_at: 2, body: ItemBody::UserMessage { text: "hi".into() } }],
            queue: vec![QueuedMessage { id: id(), thread: thread.id, text: "next".into(), held: true, created_at: 3, note: None }],
            files: vec![MovedFile { kind: MovedKind::Attached, folder: thread.id.to_string(), name: "a.log".into(), data: "AAAA".into() }],
            secrets: vec![MovedSecret { thread: id(), label: "token".into(), value: Some(Secret("x".into())) }],
            last: true,
            digest: "d".into(),
            threads: vec![thread],
        }
    }

    #[test]
    fn the_open_thread_is_followed_whichever_command_opened_it() {
        let mut open = None;
        let (first, second) = (Command::OpenThread { thread: id() }, Command::OpenThreadEnd { thread: id(), rows: 150 });
        first.follow_open(&mut open);
        assert_eq!(open, Some(first));
        Command::ReadItems { thread: id(), before: None, rows: 40 }.follow_open(&mut open);
        second.follow_open(&mut open);
        assert_eq!(open, Some(second), "a remote client opens with only the end");
        Command::CloseThread.follow_open(&mut open);
        assert_eq!(open, None);
    }

    #[test]
    fn every_thread_command_names_its_thread() {
        let (thread, project) = (id(), id());
        let send = Command::Send {
            thread,
            project,
            text: "hi".into(),
            images: Vec::new(),
            files: Vec::new(),
            model: choice("claude", "haiku", &[]),
            permission_mode: PermissionMode::Ask,
            profile: None,
        };
        let commands = [
            send.clone(),
            Command::Stop { thread },
            Command::OpenThread { thread },
            Command::ShowJob { thread, job: id() },
            Command::GiveSecret { thread, ask: id(), value: Secret("s".into()) },
            Command::ReadFile { request: id(), project, thread: Some(thread), target: "a".into() },
        ];
        assert!(commands.iter().all(|command| command.thread() == Some(thread)), "{commands:?}");
        assert_eq!(Command::SetTextSize { size: None }.thread(), None);
        assert_eq!((send.project(), Command::Stop { thread }.project()), (Some(project), None));
        assert_eq!(Command::ReadImage { project, thread: None, target: "a".into() }.project(), Some(project));
        assert_eq!(Command::RemoveProject { project }.project(), Some(project));
    }

    #[test]
    fn every_command_round_trips() {
        let model = choice("claude", "haiku", &[("effort", "low")]);
        let commands = [
            Command::AddProject { path: "/w/proj".into(), profile: Some(id()), machine: Some("PC".into()), screen: false },
            Command::RenameProject { project: id(), title: "p".into() },
            Command::SetProjectColor { project: id(), color: 3 },
            Command::RemoveProject { project: id() },
            Command::SetProjectScreen { project: id(), on: true },
            Command::SetProjectPlace { project: id(), machine: Some("PC".into()), path: "/w/proj".into() },
            Command::ProjectMoved { project: id() },
            Command::ExportThread { thread: id(), part: 3 },
            Command::ImportThread { project: id(), thread: id(), part: Box::new(thread_part()) },
            Command::ThreadMoved { thread: id(), digest: "d".into() },
            Command::KeepThread { thread: id() },
            Command::MoveProject { project: id(), profile: id() },
            Command::MoveThread { thread: id(), profile: id() },
            Command::AddProfile { name: "Work".into() },
            Command::RenameProfile { profile: id(), name: "Home".into() },
            Command::RemoveProfile { profile: id() },
            Command::SetProfileActivity { profile: id(), activity: Some("a-1".into()) },
            Command::OpenThread { thread: id() },
            Command::OpenThreadEnd { thread: id(), rows: 150 },
            Command::ReadItems { thread: id(), before: Some(id()), rows: 150 },
            Command::ReadItems { thread: id(), before: None, rows: 40 },
            Command::ReadItem { thread: id(), item: id() },
            Command::CloseThread,
            Command::Send {
                thread: id(),
                project: id(),
                text: "hi".into(),
                images: vec![PastedImage { media_type: "image/png".into(), data: "iVBO".into() }],
                files: vec![AttachedFile { name: "notes.txt".into(), data: "aGk=".into() }],
                model: model.clone(),
                permission_mode: PermissionMode::AcceptEdits,
                profile: Some(id()),
            },
            Command::Stop { thread: id() },
            Command::AnswerQuestion {
                thread: id(),
                item: id(),
                answers: [("Tea or coffee?".to_string(), vec!["Tea".to_string(), "Water".to_string()])].into(),
            },
            Command::AnswerApproval { thread: id(), item: id(), allow: true },
            Command::SetReviewEdits { thread: id(), on: true },
            Command::ReadProposal { thread: id(), item: id() },
            Command::AnswerEdit { thread: id(), item: id(), answer: EditAnswer::Text { text: "a\n".into(), before: "b\n".into() } },
            Command::AnswerEdit { thread: id(), item: id(), answer: EditAnswer::Reject { why: "no".into() } },
            Command::GiveSecret { thread: id(), ask: id(), value: Secret("hunter2".into()) },
            Command::RefuseSecret { thread: id(), ask: id() },
            Command::SetThreadOptions { thread: id(), model: model.clone(), permission_mode: PermissionMode::Ask },
            Command::RenameThread { thread: id(), title: "t".into() },
            Command::RegenerateTitle { thread: id() },
            Command::Settle { thread: id() },
            Command::Unsettle { thread: id() },
            Command::DeleteThread { thread: id() },
            Command::SendQueuedNow { thread: id(), queued: id() },
            Command::RemoveQueued { thread: id(), queued: id() },
            Command::SetTitleModel { model: Some(model.clone()) },
            Command::SetTitleModel { model: None },
            Command::SetDefaultModel { model: model.clone() },
            Command::ReadFile { request: id(), project: id(), thread: Some(id()), target: "src/ui.rs:42".into() },
            Command::ReadImage { project: id(), thread: Some(id()), target: "shot.png".into() },
            Command::ListFiles { request: id(), project: id(), thread: Some(id()) },
            Command::SearchMessages { request: id(), text: "łódź 100%".into() },
            Command::ListCommands { project: id(), provider: Some("codex".into()) },
            Command::SetTextSize { size: Some(12) },
            Command::SetTextSize { size: None },
            Command::SetUsageShown { provider: "codex".into(), shown: false },
            Command::ReconnectMachine { name: "PC".into() },
            Command::AddMachine { name: "PC".into(), ssh: "me@pc.lan".into(), data: Some("dev".into()) },
            Command::EditMachine { name: "PC".into(), new_name: "Box".into(), ssh: "box".into(), data: None },
            Command::RemoveMachine { name: "PC".into() },
            Command::AcceptMachine { name: "PC".into() },
            Command::TestMachine { name: "PC".into() },
            Command::ListFolders { request: id(), machine: "PC".into(), path: String::new() },
            Command::StopJob { thread: id(), job: id() },
            Command::ShowJob { thread: id(), job: id() },
            Command::WatchJob { thread: id(), job: id(), watch: true },
            Command::ListT3Chats,
            Command::ImportT3Chats { chats: vec!["t-1".into(), "t-2".into()], profile: None },
            Command::SetRemoteAccess { enabled: true, listen: Some("0.0.0.0:7373".into()), relay: Some("relay.example:7374".into()) },
            Command::SetRemoteAccess { enabled: false, listen: None, relay: None },
            Command::SetRelayPassword { password: Some(Secret("hunter2".into())) },
            Command::SetRelayPassword { password: None },
            Command::PairDevice { may: Some(crate::config::Allows { steer: true, files: true, projects: false }) },
            Command::PairDevice { may: None },
            Command::SetAllows { key: "k1".into(), may: crate::config::Allows::PHONE },
            Command::CancelPairing,
            Command::RemoveDevice { key: "k1".into() },
            Command::PairWithHost { link: "kapelle://pair?name=Desk".into() },
            Command::RemoveRemoteHost { name: "Desk".into() },
            Command::StopJobsOf { key: "k1".into() },
            Command::CheckComputers,
            Command::StopService { restart: true, when_idle: false },
            Command::SetKeepRunning { on: true },
            Command::EnableLinger,
            Command::Shutdown,
        ];
        // One of each of the 73 variants (seven of them twice).
        let names: std::collections::BTreeSet<String> =
            commands.iter().map(|c| serde_json::to_value(c).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 74);
        commands.iter().for_each(round_trip);
    }

    #[test]
    fn an_older_pair_device_still_reads() {
        let command: Command = serde_json::from_str(r#"{"type":"pairDevice"}"#).unwrap();
        assert_eq!(command, Command::PairDevice { may: None });
    }

    #[test]
    fn send_without_images_or_files_still_reads() {
        let send = Command::Send {
            thread: id(),
            project: id(),
            text: "hi".into(),
            images: Vec::new(),
            files: Vec::new(),
            model: choice("claude", "haiku", &[]),
            permission_mode: PermissionMode::Ask,
            profile: None,
        };
        let mut json = serde_json::to_value(&send).unwrap();
        assert!(json.as_object_mut().unwrap().remove("images").is_some());
        assert!(json.as_object_mut().unwrap().remove("files").is_some());
        assert_eq!(serde_json::from_value::<Command>(json).unwrap(), send);
    }

    #[test]
    fn every_event_round_trips() {
        let thread = thread_at(5);
        let item = Item {
            id: id(),
            thread: thread.id,
            parent: Some(id()),
            created_at: 1,
            updated_at: 2,
            body: ItemBody::AssistantMessage { text: "**hi**".into(), streaming: true },
        };
        let queued = QueuedMessage { id: id(), thread: thread.id, text: "next".into(), held: true, created_at: 3, note: None };
        let project =
            Project { id: id(), machine: id(), title: "p".into(), path: "/w/p".into(), created_at: 1, last_used_at: 2, color: Some(1), scratch: false, profile: None, screen: false };
        let provider = ProviderInfo {
            id: "claude".into(),
            name: "Claude".into(),
            account: "user@example.com".into(),
            available: true,
            problem: String::new(),
            models: vec![ModelInfo {
                id: "haiku".into(),
                name: "Haiku".into(),
                description: "Fastest".into(),
                options: vec![ModelOption {
                    id: "effort".into(),
                    name: "Effort".into(),
                    values: vec!["low".into(), "high".into()],
                    default: Some("high".into()),
                }],
            }],
            permission_modes: vec![PermissionMode::FullAccess, PermissionMode::Ask],
            reviews_edits: true,
            reviews_everywhere: true,
        };
        let events = [
            Event::Sidebar {
                projects: vec![project],
                threads: vec![ThreadView {
                    thread: Thread { title_source: TitleSource::Manual, settled_at: Some(9), ..thread.clone() },
                    state: ThreadState::Settled,
                    needs_user: false,
                    failed: true,
                    turn_running: true,
                    jobs_running: 2,
                }],
                scratch: Some(id()),
                here: Some(id()),
            },
            Event::ThreadOpened { thread: thread.id, items: vec![item.clone()], queue: vec![queued.clone()], earlier: true },
            Event::ItemsRead { thread: thread.id, items: vec![item.clone()], earlier: false },
            Event::ItemRead { thread: thread.id, items: vec![item.clone()] },
            Event::ItemAdded { item: item.clone() },
            Event::ItemChanged { item },
            Event::TextAppended { thread: thread.id, item: id(), delta: "more".into() },
            Event::QueueChanged { thread: thread.id, queue: vec![queued] },
            Event::Providers { providers: vec![provider] },
            Event::Settings {
                settings: SettingsView {
                    title_model: None,
                    default_model: choice("claude", "default", &[("effort", "high")]),
                    default_permission_mode: PermissionMode::FullAccess,
                    text_size: Some(13),
                    show_claude_usage: true,
                    show_codex_usage: false,
                    show_antigravity_usage: true,
                    profiles: vec![crate::profiles::Profile { id: id(), name: "Work".into(), activity: Some("a-1".into()) }],
                },
            },
            Event::SendFailed { thread: thread.id, text: "hi".into(), message: "no".into(), images: Vec::new(), files: Vec::new() },
            Event::SendFailed {
                thread: thread.id,
                text: "hi".into(),
                message: "no".into(),
                images: vec![PastedImage { media_type: "image/png".into(), data: "AAAA".into() }],
                files: vec![AttachedFile { name: "a.log".into(), data: "AAAA".into() }],
            },
            Event::Proposal { thread: thread.id, item: id(), stale: true, body: ProposalBody::Text { before: "a\n".into(), after: "b\n".into(), first_line: 0 } },
            Event::Problem { message: "p".into() },
            Event::FileOpened {
                request: id(),
                path: "/w/p/a.md".into(),
                display: "a.md".into(),
                line: Some(3),
                markdown: true,
                body: FileBody::Text { text: "# A\n".into() },
            },
            Event::ImageRead { project: id(), thread: Some(id()), target: "a.png".into(), body: ImageBody::Image { url: "data:image/png;base64,AA==".into() } },
            Event::MessagesFound { request: id(), found: vec![Found { thread: id(), item: id(), line: "…by the fence".into() }] },
            Event::FilesListed { request: id(), paths: vec!["src/".into(), "src/a.rs".into()], more: true, problem: Some("p".into()) },
            Event::Commands {
                project: id(),
                provider: Some("claude".into()),
                commands: vec![SlashCommand { name: "compact".into(), description: "d".into(), argument_hint: "<x>".into() }],
            },
            Event::Background {
                thread: thread.id,
                tasks: vec![BackgroundTask {
                    id: "t1".into(),
                    kind: "subagent".into(),
                    agent: "Explore".into(),
                    description: "Find it".into(),
                    item: Some(id()),
                    last_tool: "Grep".into(),
                    started_at: 4,
                    state: "running".into(),
                }],
            },
            Event::T3Chats {
                chats: vec![ChatInfo {
                    id: "t-1".into(),
                    title: "Plan the beds".into(),
                    project_title: "Garden".into(),
                    folder: "/work/garden/wt".into(),
                    project_root: "/work/garden".into(),
                    scratch: false,
                    provider: "codex".into(),
                    last_activity_at: 7,
                    items: 12,
                    imported: true,
                }],
            },
            Event::T3Unavailable { message: "No T3 Code database at /h/.t3/userdata/statev2.sqlite.".into() },
            Event::T3ImportProgress { done: 3, total: 7 },
            Event::T3ImportDone { imported: 6, failed: vec![ImportFailure { title: "Lost".into(), message: "Its folder /w no longer exists.".into() }] },
            Event::Machines {
                machines: vec![
                    MachineView {
                        name: "PC".into(),
                        id: Some(id()),
                        connected: true,
                        since: 5,
                        reason: None,
                        jobs_running: 2,
                        ssh: "pc".into(),
                        data: Some("dev".into()),
                        linked: true,
                        refused: false,
                        lingering: Some(false),
                        calls_running: 1,
                        other_id_answered: false,
                        show_me: String::new(),
                    },
                    MachineView {
                        name: "Lab".into(),
                        id: None,
                        connected: false,
                        since: 6,
                        reason: Some("ssh: no route".into()),
                        jobs_running: 0,
                        ssh: "lab".into(),
                        data: None,
                        linked: false,
                        refused: true,
                        lingering: None,
                        calls_running: 0,
                        other_id_answered: true,
                        show_me: String::new(),
                    },
                ],
                own: None,
            },
            Event::MachineTested {
                name: "PC".into(),
                check: Some(MachineCheck {
                    kapelle: "0.5.1".into(),
                    id: id(),
                    os: "Fedora Linux 43".into(),
                    cpus: 16,
                    gpus: vec!["NVIDIA GeForce RTX 4090".into()],
                    lingering: true,
                    waypipe_there: Some(true),
                    waypipe_here: false,
                    screen_there: Some(true),
                    screen_missing: vec!["spectacle".into()],
                }),
                problem: None,
            },
            Event::MachineTested { name: "Lab".into(), check: None, problem: Some("Lab didn't answer in time.".into()) },
            Event::Folders { request: id(), machine: "PC".into(), path: "/home/u".into(), folders: vec!["a b".into(), ".dot".into()], problem: None },
            Event::Folders { request: id(), machine: "PC".into(), path: String::new(), folders: Vec::new(), problem: Some("PC didn't answer in time.".into()) },
            Event::ProjectPlaced { project: id(), problem: Some("/w isn't a folder.".into()) },
            Event::ThreadExported { thread: thread.id, part: Some(Box::new(thread_part())), problem: None },
            Event::ThreadImported { thread: thread.id, part: 2, done: true, problem: None },
            Event::JobOutput { thread: thread.id, job: id(), text: "epoch 3\n".into() },
            Event::Secrets {
                thread: thread.id,
                asks: vec![
                    SecretAsk { id: id(), label: "sudo password".into(), reason: "To install a package.".into(), placeholder: Some("password".into()) },
                    SecretAsk { id: id(), label: "Router login".into(), reason: "To read its logs.".into(), placeholder: None },
                ],
            },
            Event::Usage {
                usage: UsageView {
                    limits: vec![Limit { kind: "session".into(), label: "Session".into(), percent: 31.0, resets_at: Some(1_800) }],
                    codex: vec![Limit { kind: "codex".into(), label: "Codex · 5-hour".into(), percent: 4.5, resets_at: None }],
                    antigravity: Vec::new(),
                    fetched_at: Some(1_000),
                    error: Some("rate_limited".into()),
                },
            },
            Event::Notify { thread: thread.id, kind: NotifyKind::Waiting, title: "t".into(), body: "Asks to run Bash".into() },
            Event::Notify { thread: thread.id, kind: NotifyKind::Failed, title: "t".into(), body: "Stopped with an error".into() },
            Event::RemoteAccess {
                view: RemoteAccessView {
                    enabled: true,
                    listen: Some("0.0.0.0:7373".into()),
                    relay: Some("relay.example:7374".into()),
                    key: Some("k0".into()),
                    problem: Some("The port is taken.".into()),
                    relay_up: Some(false),
                    relay_reason: Some("wrong password".into()),
                    relay_password_set: true,
                    pairing: Some(PairingView { link: "kapelle://pair?name=Desk".into(), qr: "data:image/png;base64,AA==".into(), until: 1_700_000_600 }),
                    pairing_with_host: true,
                    paired_with_host: Some("Paired with Desk.".into()),
                    paired: vec![PairedView {
                        name: "Desk".into(),
                        key: "k2".into(),
                        computer: true,
                        connected: 1,
                        paired: 1_700_000_000,
                        may: crate::config::Allows::default(),
                        allows: Some(crate::config::Allows { steer: true, files: true, projects: false }),
                        direct: vec!["desk.lan:7373".into()],
                        relay: None,
                        host: true,
                        machine: Some("Box".into()),
                        said: Some("It doesn't let this computer see its threads.".into()),
                        kapelle: Some("0.10.6".into()),
                        jobs_here: 3,
                        gone: true,
                    }],
                    keep_running: KeepRunningView { on: true, offered: true, lingering: false, problem: Some("no systemd".into()), windowless: true },
                },
            },
            Event::RemoteAccess { view: RemoteAccessView::default() },
            Event::RemoteHost { name: "Desk".into(), connected: false, reason: Some("no route".into()) },
            Event::Stopping { restart: true },
            Event::Raise { activation_token: Some("tok".into()) },
            Event::Service { connected: false, reason: Some("gone".into()) },
            Event::ServiceOutdated { kapelle: "0.8.15".into(), working: 2 },
        ];
        // One of each of the 38 variants.
        let names: std::collections::BTreeSet<String> =
            events.iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 39);
        events.iter().for_each(round_trip);
        for body in [
            FileBody::Image { url: "data:image/png;base64,AA==".into() },
            FileBody::NotImage,
            FileBody::NotText,
            FileBody::TooLarge { bytes: 3 },
            FileBody::Missing,
            FileBody::Unreadable { message: "m".into() },
        ] {
            round_trip(&body);
        }
        for body in [
            ImageBody::NotImage,
            ImageBody::TooLarge { bytes: 3 },
            ImageBody::Missing,
            ImageBody::Unreadable { message: "m".into() },
        ] {
            round_trip(&body);
        }
    }

    #[test]
    fn messages_from_before_scratch_chats_still_read() {
        let (request, project) = (id(), id());
        let read: Command =
            serde_json::from_value(serde_json::json!({"type": "readFile", "request": request, "project": project, "target": "a"})).unwrap();
        assert_eq!(read, Command::ReadFile { request, project, thread: None, target: "a".into() });
        let image: Command = serde_json::from_value(serde_json::json!({"type": "readImage", "project": project, "target": "a"})).unwrap();
        assert_eq!(image, Command::ReadImage { project, thread: None, target: "a".into() });
        let sidebar: Event = serde_json::from_value(serde_json::json!({"type": "sidebar", "projects": [], "threads": []})).unwrap();
        assert_eq!(sidebar, Event::Sidebar { projects: vec![], threads: vec![], scratch: None, here: None });
        let add: Command = serde_json::from_value(serde_json::json!({"type": "addProject", "path": "/w/p"})).unwrap();
        assert_eq!(add, Command::AddProject { path: "/w/p".into(), profile: None, machine: None, screen: false });
    }

    #[test]
    fn machines_from_before_the_settings_page_still_read() {
        let machines: Event = serde_json::from_value(serde_json::json!({"type": "machines", "machines": [
            {"name": "PC", "id": null, "connected": false, "since": 5, "reason": null, "jobsRunning": 0}
        ]}))
        .unwrap();
        let shown = MachineView { name: "PC".into(), id: None, connected: false, since: 5, reason: None, jobs_running: 0, ssh: String::new(), data: None, linked: false, refused: false, lingering: None, calls_running: 0, other_id_answered: false, show_me: String::new() };
        assert_eq!(machines, Event::Machines { machines: vec![shown], own: None });
        let add: Command = serde_json::from_value(serde_json::json!({"type": "addMachine", "name": "PC", "ssh": "pc"})).unwrap();
        assert_eq!(add, Command::AddMachine { name: "PC".into(), ssh: "pc".into(), data: None });
        let tested: Event = serde_json::from_value(serde_json::json!({"type": "machineTested", "name": "PC"})).unwrap();
        assert_eq!(tested, Event::MachineTested { name: "PC".into(), check: None, problem: None });
    }

    #[test]
    fn wire_names() {
        let v = serde_json::to_value(Command::Stop { thread: id() }).unwrap();
        assert_eq!(v["type"], "stop");
        assert_eq!(serde_json::to_value(PermissionMode::FullAccess).unwrap(), "fullAccess");
        assert_eq!(serde_json::to_value(ItemBody::notice("x")).unwrap()["kind"], "notice");
        let v = serde_json::to_value(Command::Send {
            thread: id(),
            project: id(),
            text: "hi".into(),
            images: Vec::new(),
            files: Vec::new(),
            model: choice("claude", "haiku", &[]),
            permission_mode: PermissionMode::Ask,
            profile: None,
        })
        .unwrap();
        assert_eq!(v["permissionMode"], "ask");
        let v = serde_json::to_value(ThreadView {
            thread: thread_at(1),
            state: ThreadState::Active,
            needs_user: true,
            failed: false,
            turn_running: false,
            jobs_running: 0,
        })
        .unwrap();
        // The thread's own fields sit beside the view's.
        assert_eq!((v["titleSource"].as_str(), v["needsUser"].as_bool()), (Some("firstLine"), Some(true)));
        assert_eq!(serde_json::to_value(FileBody::TooLarge { bytes: 1 }).unwrap()["kind"], "tooLarge");
    }
}
