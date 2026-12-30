//! What the window shows, worked out without a window so that it can be tested: the chat's rows
//! (`chat`), the sidebar's (`sidebar`), a Markdown file's in the reader (`reader`), the other
//! computers it shows (`computers`), a project moved between them (`moving`), and what the window keeps across restarts.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::model::Id;

pub mod add_project;
pub use kapelle_text::change;
pub mod chat;
pub mod computers;
pub mod mention;
pub mod moving;
pub mod reader;
pub mod sidebar;

use computers::ShownProject;
use sidebar::Folds;

/// What the window keeps across restarts (`ui.json`): the folds, under
/// their own keys as the file had them before anything else was kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    #[serde(flatten)]
    pub folds: Folds,
    /// Put away by the user (it also hides by itself in a narrow window).
    pub sidebar_hidden: bool,
    /// The sidebar's width in pixels as last dragged; `None`: the default.
    pub sidebar_width: Option<u32>,
    /// The profile shown last (`crate::profiles`).
    pub profile: Option<Id>,
    /// The thread each profile had open when another was shown.
    pub open_threads: BTreeMap<Id, Id>,
    /// The providers whose limits are folded to one line in the usage
    /// meter: `claude`, `codex`, `antigravity`.
    pub folded_usage: BTreeSet<String>,
    /// The line saying that Kapelle keeps running here without its window was put away.
    pub service_note_seen: bool,
    /// Use KDE Plasma's colour palette instead of Kapelle's Swiss Signal theme.
    pub use_plasma_colors: bool,
    /// "Include message text": the sidebar's filter looks in what was said, too.
    pub search_messages: bool,
    /// The projects of paired computers shown here, each in a section of its computer's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<ShownProject>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_state_reads_the_folds_kept_before_it() {
        let a = Id::new();
        let old = format!(r#"{{ "closedProjects": ["{a}"], "openSettled": [] }}"#);
        let state: UiState = serde_json::from_str(&old).unwrap();
        assert_eq!(state.folds.closed_projects, [a].into());
        assert!(!state.sidebar_hidden);
        assert_eq!(state.sidebar_width, None);
        assert!(state.folded_usage.is_empty());
        let state = UiState {
            sidebar_hidden: true,
            sidebar_width: Some(300),
            profile: Some(a),
            open_threads: [(a, Id::new())].into(),
            folded_usage: ["codex".to_owned()].into(),
            ..state
        };
        let text = serde_json::to_string(&state).unwrap();
        assert!(text.contains("\"closedProjects\""), "{text}");
        assert_eq!(serde_json::from_str::<UiState>(&text).unwrap(), state);
    }
}
