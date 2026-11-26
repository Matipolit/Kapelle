//! What the window and the service say to each other. Plain data that can be
//! written as JSON: the window never reads the service's state any other
//! way, so a remote Kapelle can later be one more sender of these commands
//! and reader of these events.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    BackgroundTask, Id, Item, ModelChoice, PastedImage, PermissionMode, Project, ProviderInfo, QueuedMessage, SlashCommand, Thread,
    ThreadState, Ts,
};
use crate::profiles::Profile;
use crate::t3::ChatInfo;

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
    },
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
    CloseThread,
    /// A `thread` nobody has seen yet is made in `project`: whoever sends
    /// the first message picks the thread's id. `images` go with the text.
    Send {
        thread: Id,
        project: Id,
        text: String,
        #[serde(default)]
        images: Vec<PastedImage>,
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
    RefreshProviders,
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
    /// The commands the agent takes in a project's folder.
    ListCommands { project: Id },
    /// The chat's text size in points; `None`: the system's.
    SetTextSize { size: Option<u32> },
    /// Connects to the machine named `name` at once, without waiting for
    /// the next try; also after it was refused.
    ReconnectMachine { name: String },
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
    Shutdown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FileBody {
    Text { text: String },
    NotText,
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub title_model: Option<ModelChoice>,
    pub default_model: ModelChoice,
    pub default_permission_mode: PermissionMode,
    /// The chat's text size in points; `None`: the system's.
    #[serde(default)]
    pub text_size: Option<u32>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// `scratch`: the id of the project kept for scratch chats, made or
    /// not; `None` only from a Kapelle that had none.
    Sidebar {
        projects: Vec<Project>,
        threads: Vec<ThreadView>,
        #[serde(default)]
        scratch: Option<Id>,
    },
    ThreadOpened { thread: Id, items: Vec<Item>, queue: Vec<QueuedMessage> },
    ItemAdded { item: Item },
    ItemChanged { item: Item },
    /// Text that arrived for a streaming item since the last of these.
    TextAppended { thread: Id, item: Id, delta: String },
    QueueChanged { thread: Id, queue: Vec<QueuedMessage> },
    Providers { providers: Vec<ProviderInfo> },
    Settings { settings: SettingsView },
    /// The message wasn't taken; `text` is handed back, and the `images`
    /// pasted into it that it doesn't link to yet.
    SendFailed {
        thread: Id,
        text: String,
        message: String,
        #[serde(default)]
        images: Vec<PastedImage>,
    },
    Problem { message: String },
    FileOpened { request: Id, path: PathBuf, display: String, line: Option<u32>, markdown: bool, body: FileBody },
    ImageRead {
        project: Id,
        #[serde(default)]
        thread: Option<Id>,
        target: String,
        body: ImageBody,
    },
    /// The commands the agent takes in a project's folder.
    Commands { project: Id, commands: Vec<SlashCommand> },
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
    /// connects, disconnects or is refused.
    Machines { machines: Vec<MachineView> },
}

/// Another machine, as the window shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    pub name: String,
    /// Its id, once it was seen.
    pub id: Option<Id>,
    pub connected: bool,
    /// Since when it is connected, or not.
    pub since: Ts,
    /// Why it isn't connected, if a try failed or it was refused.
    pub reason: Option<String>,
    /// Its jobs still running.
    pub jobs_running: u32,
}

/// A chat the import couldn't bring in, and why.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportFailure {
    pub title: String,
    pub message: String,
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

    #[test]
    fn every_command_round_trips() {
        let model = choice("claude", "haiku", &[("effort", "low")]);
        let commands = [
            Command::AddProject { path: "/w/proj".into(), profile: Some(id()), machine: Some("PC".into()) },
            Command::RenameProject { project: id(), title: "p".into() },
            Command::SetProjectColor { project: id(), color: 3 },
            Command::RemoveProject { project: id() },
            Command::MoveProject { project: id(), profile: id() },
            Command::MoveThread { thread: id(), profile: id() },
            Command::AddProfile { name: "Work".into() },
            Command::RenameProfile { profile: id(), name: "Home".into() },
            Command::RemoveProfile { profile: id() },
            Command::SetProfileActivity { profile: id(), activity: Some("a-1".into()) },
            Command::OpenThread { thread: id() },
            Command::CloseThread,
            Command::Send {
                thread: id(),
                project: id(),
                text: "hi".into(),
                images: vec![PastedImage { media_type: "image/png".into(), data: "iVBO".into() }],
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
            Command::RefreshProviders,
            Command::ReadFile { request: id(), project: id(), thread: Some(id()), target: "src/ui.rs:42".into() },
            Command::ReadImage { project: id(), thread: Some(id()), target: "shot.png".into() },
            Command::ListCommands { project: id() },
            Command::SetTextSize { size: Some(12) },
            Command::SetTextSize { size: None },
            Command::ReconnectMachine { name: "PC".into() },
            Command::ListT3Chats,
            Command::ImportT3Chats { chats: vec!["t-1".into(), "t-2".into()], profile: None },
            Command::Shutdown,
        ];
        // One of each variant (SetTitleModel and SetTextSize twice).
        let names: std::collections::BTreeSet<String> =
            commands.iter().map(|c| serde_json::to_value(c).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 34);
        commands.iter().for_each(round_trip);
    }

    #[test]
    fn send_without_images_still_reads() {
        let send = Command::Send {
            thread: id(),
            project: id(),
            text: "hi".into(),
            images: Vec::new(),
            model: choice("claude", "haiku", &[]),
            permission_mode: PermissionMode::Ask,
            profile: None,
        };
        let mut json = serde_json::to_value(&send).unwrap();
        assert!(json.as_object_mut().unwrap().remove("images").is_some());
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
            Project { id: id(), machine: id(), title: "p".into(), path: "/w/p".into(), created_at: 1, last_used_at: 2, color: Some(1), scratch: false, profile: None };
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
            },
            Event::ThreadOpened { thread: thread.id, items: vec![item.clone()], queue: vec![queued.clone()] },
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
                    profiles: vec![crate::profiles::Profile { id: id(), name: "Work".into(), activity: Some("a-1".into()) }],
                },
            },
            Event::SendFailed { thread: thread.id, text: "hi".into(), message: "no".into(), images: Vec::new() },
            Event::SendFailed {
                thread: thread.id,
                text: "hi".into(),
                message: "no".into(),
                images: vec![PastedImage { media_type: "image/png".into(), data: "AAAA".into() }],
            },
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
            Event::Commands {
                project: id(),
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
                    MachineView { name: "PC".into(), id: Some(id()), connected: true, since: 5, reason: None, jobs_running: 2 },
                    MachineView { name: "Lab".into(), id: None, connected: false, since: 6, reason: Some("ssh: no route".into()), jobs_running: 0 },
                ],
            },
        ];
        let names: std::collections::BTreeSet<String> =
            events.iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 19);
        events.iter().for_each(round_trip);
        for body in [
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
        assert_eq!(sidebar, Event::Sidebar { projects: vec![], threads: vec![], scratch: None });
        let add: Command = serde_json::from_value(serde_json::json!({"type": "addProject", "path": "/w/p"})).unwrap();
        assert_eq!(add, Command::AddProject { path: "/w/p".into(), profile: None, machine: None });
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
