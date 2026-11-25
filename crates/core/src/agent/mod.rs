//! What Kapelle asks of an agent tool, whichever it is, and what it hears
//! back. The rest of Kapelle sees only this; a provider's own protocol
//! stays inside its module.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::model::{Id, ItemBody, PermissionMode};

pub mod claude;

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
    /// The name a new conversation gets, where the provider lets us pick.
    pub new_session: Id,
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
    /// More text for a streaming message or reasoning.
    TextDelta { key: String, delta: String },
    ItemUpdated { key: String, body: ItemBody },
    /// How many background tasks (subagents) the agent has running.
    Background { running: u32 },
    TurnFinished { outcome: TurnOutcome },
    /// The conversation asked for with `resume` isn't there any more.
    SessionMissing,
    /// The process is gone; always the last event.
    Exited { detail: String },
}

/// The user's answer to a question or an approval.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// By question text: the labels chosen, or one free text.
    Questions(BTreeMap<String, Vec<String>>),
    Allow,
    Deny { message: String },
}

/// A tool's output is kept up to here; the rest is cut.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
