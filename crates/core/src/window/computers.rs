//! The other computers whose projects the window shows: what each last said, and whose each
//! thread and project is.

use serde::{Deserialize, Serialize};

use crate::model::{Id, Project, ProviderInfo};
use crate::protocol::{Event, MachineView, ThreadView, UsageView};

/// Whose something is: this window's own Kapelle's, or a paired computer's, by its key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Here,
    Computer(String),
}

/// A project of a paired computer that this window shows, kept in `UiState::shown`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownProject {
    /// The computer's key.
    pub computer: String,
    pub project: Id,
    /// This window's profile it is listed in, whatever its own computer says.
    #[serde(default)]
    pub profile: Option<Id>,
    /// Its title and colour as last seen, for listing it before its computer was reached.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub color: Option<u8>,
}

/// Whether a computer can be reached now.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// On the first try: not known yet.
    Connecting,
    Connected,
    /// Why not, as its connection said. It is tried again by itself.
    Unreachable(String),
}

/// A paired computer as it last said it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ComputerState {
    pub name: String,
    pub key: String,
    pub reach: Reach,
    /// It has said what it has: `projects` and `threads` are its own, not merely empty.
    pub seen: bool,
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadView>,
    /// Its own id, as its projects have it.
    pub here: Option<Id>,
    pub machines: Vec<MachineView>,
    pub providers: Vec<ProviderInfo>,
    pub usage: Option<UsageView>,
}

impl ComputerState {
    pub fn new(name: &str, key: &str) -> ComputerState {
        ComputerState {
            name: name.into(),
            key: key.into(),
            reach: Reach::Connecting,
            seen: false,
            projects: Vec::new(),
            threads: Vec::new(),
            here: None,
            machines: Vec::new(),
            providers: Vec::new(),
            usage: None,
        }
    }

    /// Takes what the computer said; true when what the sidebar shows of it changed.
    pub fn take(&mut self, event: &Event) -> bool {
        match event {
            Event::Sidebar { projects, threads, here, .. } => {
                let same = self.seen && self.projects == *projects && self.threads == *threads && self.here == *here;
                if !same {
                    self.seen = true;
                    self.projects = projects.clone();
                    self.threads = threads.clone();
                    self.here = *here;
                }
                !same
            }
            Event::Machines { machines } => {
                let same = self.machines == *machines;
                self.machines = machines.clone();
                !same
            }
            Event::RemoteHost { connected, reason, .. } => {
                let reach = if *connected { Reach::Connected } else { Reach::Unreachable(reason.clone().unwrap_or_default()) };
                let same = self.reach == reach;
                self.reach = reach;
                !same
            }
            Event::Providers { providers } => {
                self.providers = providers.clone();
                false
            }
            Event::Usage { usage } => {
                self.usage = Some(usage.clone());
                false
            }
            _ => false,
        }
    }

    /// What the window says of anything of it while it can't be reached.
    pub fn unreachable(&self) -> String {
        format!("{} isn't reachable", self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::project;

    #[test]
    fn a_computer_follows_its_events() {
        let mut pc = ComputerState::new("PC", "k");
        assert_eq!(pc.reach, Reach::Connecting);
        let (shown, here) = (project(None), Id::new());
        let sidebar = Event::Sidebar { projects: vec![shown.clone()], threads: Vec::new(), scratch: None, here: Some(here) };
        assert!(pc.take(&sidebar));
        assert!(!pc.take(&sidebar), "nothing changed");
        assert_eq!((pc.projects.as_slice(), pc.here), ([shown].as_slice(), Some(here)));
        assert!(pc.take(&Event::RemoteHost { name: "PC".into(), connected: false, reason: Some("no route".into()) }));
        assert_eq!(pc.reach, Reach::Unreachable("no route".into()));
        assert_eq!(pc.projects.len(), 1, "what it last said is kept");
        assert!(pc.take(&Event::RemoteHost { name: "PC".into(), connected: true, reason: None }));
        assert_eq!(pc.reach, Reach::Connected);
        // Not the sidebar's: what its usage is.
        assert!(!pc.take(&Event::Usage { usage: UsageView::default() }));
        assert_eq!(pc.usage, Some(UsageView::default()));
    }
}
