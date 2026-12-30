//! What Kapelle's window and its Android app both make of text, written once: an edit as a diff
//! (`change`) and code's colours (`highlight`). The app calls it through `crates/android`.

use serde::{Deserialize, Serialize};

pub mod call;
pub mod change;
pub mod highlight;
pub mod markdown;
pub mod rich;
pub mod title;

/// What an agent's tool does, whatever it is called.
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
