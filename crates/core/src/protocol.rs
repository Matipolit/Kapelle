//! What the window and the service say to each other. Plain data that can be
//! written as JSON: the window never reads the service's state any other
//! way, so a remote Kapelle can later be one more sender of these commands
//! and reader of these events.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    Id, Item, ModelChoice, PermissionMode, Project, ProviderInfo, QueuedMessage, Thread, ThreadState,
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    AddProject { path: PathBuf },
    RenameProject { project: Id, title: String },
    RemoveProject { project: Id },
    /// Item events are sent for this thread until another is opened.
    OpenThread { thread: Id },
    CloseThread,
    /// A `thread` nobody has seen yet is made in `project`: whoever sends
    /// the first message picks the thread's id.
    Send { thread: Id, project: Id, text: String, model: ModelChoice, permission_mode: PermissionMode },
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
    /// `target` as written in the chat: `src/ui.rs:42`.
    ReadFile { request: Id, project: Id, target: String },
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
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    #[serde(flatten)]
    pub thread: Thread,
    pub state: ThreadState,
    /// The agent waits for an answer.
    pub needs_user: bool,
    /// Its last turn failed.
    pub failed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub title_model: Option<ModelChoice>,
    pub default_model: ModelChoice,
    pub default_permission_mode: PermissionMode,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    Sidebar { projects: Vec<Project>, threads: Vec<ThreadView> },
    ThreadOpened { thread: Id, items: Vec<Item>, queue: Vec<QueuedMessage> },
    ItemAdded { item: Item },
    ItemChanged { item: Item },
    /// Text that arrived for a streaming item since the last of these.
    TextAppended { thread: Id, item: Id, delta: String },
    QueueChanged { thread: Id, queue: Vec<QueuedMessage> },
    Providers { providers: Vec<ProviderInfo> },
    Settings { settings: SettingsView },
    /// The message wasn't taken; `text` is handed back.
    SendFailed { thread: Id, text: String, message: String },
    Problem { message: String },
    FileOpened { request: Id, path: PathBuf, display: String, line: Option<u32>, markdown: bool, body: FileBody },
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
            Command::AddProject { path: "/w/proj".into() },
            Command::RenameProject { project: id(), title: "p".into() },
            Command::RemoveProject { project: id() },
            Command::OpenThread { thread: id() },
            Command::CloseThread,
            Command::Send {
                thread: id(),
                project: id(),
                text: "hi".into(),
                model: model.clone(),
                permission_mode: PermissionMode::AcceptEdits,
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
            Command::ReadFile { request: id(), project: id(), target: "src/ui.rs:42".into() },
            Command::Shutdown,
        ];
        // One of each variant (SetTitleModel twice).
        let names: std::collections::BTreeSet<String> =
            commands.iter().map(|c| serde_json::to_value(c).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 21);
        commands.iter().for_each(round_trip);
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
        let queued = QueuedMessage { id: id(), thread: thread.id, text: "next".into(), held: true, created_at: 3 };
        let project =
            Project { id: id(), machine: id(), title: "p".into(), path: "/w/p".into(), created_at: 1, last_used_at: 2 };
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
                }],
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
                },
            },
            Event::SendFailed { thread: thread.id, text: "hi".into(), message: "no".into() },
            Event::Problem { message: "p".into() },
            Event::FileOpened {
                request: id(),
                path: "/w/p/a.md".into(),
                display: "a.md".into(),
                line: Some(3),
                markdown: true,
                body: FileBody::Text { text: "# A\n".into() },
            },
        ];
        let names: std::collections::BTreeSet<String> =
            events.iter().map(|e| serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.len(), 11);
        events.iter().for_each(round_trip);
        for body in [
            FileBody::NotText,
            FileBody::TooLarge { bytes: 3 },
            FileBody::Missing,
            FileBody::Unreadable { message: "m".into() },
        ] {
            round_trip(&body);
        }
    }

    #[test]
    fn wire_names() {
        let v = serde_json::to_value(Command::Stop { thread: id() }).unwrap();
        assert_eq!(v["type"], "stop");
        assert_eq!(serde_json::to_value(PermissionMode::FullAccess).unwrap(), "fullAccess");
        assert_eq!(serde_json::to_value(ItemBody::Notice { text: "x".into() }).unwrap()["kind"], "notice");
        let v = serde_json::to_value(Command::Send {
            thread: id(),
            project: id(),
            text: "hi".into(),
            model: choice("claude", "haiku", &[]),
            permission_mode: PermissionMode::Ask,
        })
        .unwrap();
        assert_eq!(v["permissionMode"], "ask");
        let v = serde_json::to_value(ThreadView {
            thread: thread_at(1),
            state: ThreadState::Active,
            needs_user: true,
            failed: false,
        })
        .unwrap();
        // The thread's own fields sit beside the view's.
        assert_eq!((v["titleSource"].as_str(), v["needsUser"].as_bool()), (Some("firstLine"), Some(true)));
        assert_eq!(serde_json::to_value(FileBody::TooLarge { bytes: 1 }).unwrap()["kind"], "tooLarge");
    }
}
