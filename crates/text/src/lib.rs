//! What Kapelle's window and its Android app both make of text, written once: Markdown (`markdown`
//! for the window, `rich` for the app), code's colours (`highlight`), an edit as a diff (`change`),
//! what a tool call did (`title`, `call`), what a message brought with it (`brought`), and how much
//! is shown (`cut`) and in what few letters (`short`). The app calls it through `crates/android`.

use serde::{Deserialize, Serialize};

pub mod brought;
pub mod call;
pub mod change;
pub mod cut;
pub mod highlight;
pub mod markdown;
pub mod rich;
pub mod short;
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
