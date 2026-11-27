//! `kapelle --add-project <machine>:<path>`: a project on another machine, added from the command
//! line until the window can (plan 3). A Kapelle running on the data is handed the request
//! (`instance`); otherwise the service is started here, without a window, for as long as it takes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use kapelle_core::config::Config;
use kapelle_core::model::{Id, Ts};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::service::{Clock, ServiceConfig, SystemClock};

use crate::instance;

/// How long the add may take: a first ssh connection and the PC's service starting among it.
/// The service itself waits as long as a machine neither answers nor refuses.
const WAIT: Duration = Duration::from_secs(30);

/// What `--add-project` was given: a machine's name in `config.json` and a folder's path there.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub machine: String,
    pub path: String,
}

/// `<machine>:<path>`, split at the first colon. The path is the PC's, so it is absolute, or
/// starts with `~/`, which the PC finds in its home folder.
pub fn parse(arg: &str) -> Result<Target, String> {
    let malformed = || "--add-project takes <machine>:<path>, such as PC:/home/me/project".to_owned();
    let (machine, path) = arg.split_once(':').ok_or_else(malformed)?;
    if machine.is_empty() || path.is_empty() {
        return Err(malformed());
    }
    if !(path.starts_with('/') || path == "~" || path.starts_with("~/")) {
        return Err(format!("--add-project's path is the folder's on {machine}: absolute, or starting with ~/"));
    }
    if !instance::Request::add_project(machine, path).fits() {
        return Err("--add-project's path is too long to hand to a running Kapelle".to_owned());
    }
    Ok(Target { machine: machine.to_owned(), path: path.to_owned() })
}

/// Before anything is started: a machine `config.json` doesn't name can't be asked.
pub fn check_machine(config_file: &std::path::Path, target: &Target) -> Result<(), String> {
    match Config::load(config_file).machines.iter().any(|machine| machine.name == target.machine) {
        true => Ok(()),
        false => Err(format!("No machine named \"{}\" in {}", target.machine, config_file.display())),
    }
}

/// Tells from the service's events how the adds asked for went.
#[derive(Default)]
pub struct Watch {
    /// The machines' ids, by name, as last said.
    ids: HashMap<String, Id>,
    /// Why each machine isn't connected, as last said.
    reasons: HashMap<String, String>,
    /// The adds still waiting, and when each was asked for.
    pending: Vec<(Target, Ts)>,
}

impl Watch {
    pub fn asked(&mut self, target: Target, at: Ts) {
        self.pending.push((target, at));
    }

    /// The adds `event` settles: by the folder's path on the machine, or by what went wrong.
    pub fn event(&mut self, event: &Event) -> Vec<(Target, Result<PathBuf, String>)> {
        match event {
            Event::Machines { machines } => {
                for machine in machines {
                    if let Some(id) = machine.id {
                        self.ids.insert(machine.name.clone(), id);
                    }
                    match &machine.reason {
                        Some(reason) => self.reasons.insert(machine.name.clone(), reason.clone()),
                        None => self.reasons.remove(&machine.name),
                    };
                }
                Vec::new()
            }
            // Added, or added again: the project is on that machine and was used since it was
            // asked for. Its path is the one the machine answered with.
            Event::Sidebar { projects, .. } => {
                let mut done = Vec::new();
                self.pending.retain(|(target, at)| {
                    let id = self.ids.get(&target.machine);
                    let added = projects.iter().find(|project| Some(&project.machine) == id && project.last_used_at >= *at);
                    added.map(|project| done.push((target.clone(), Ok(project.path.clone())))).is_none()
                });
                done
            }
            // The service says what went wrong, but not for which add: the oldest is the one
            // likeliest to be done.
            Event::Problem { message } if !self.pending.is_empty() => vec![(self.pending.remove(0).0, Err(message.clone()))],
            _ => Vec::new(),
        }
    }

    /// Why the machine named `machine` isn't connected, if it said.
    pub fn reason(&self, machine: &str) -> Option<&str> {
        self.reasons.get(machine).map(String::as_str)
    }

    #[cfg(test)]
    fn pending(&self) -> usize {
        self.pending.len()
    }
}

/// With no Kapelle running on the data: the service, started here while this holds the
/// data's claim, asked to add the project. Says what it added, or why not.
pub fn alone(config: ServiceConfig, instance: instance::Listener, target: Target) -> Result<String, String> {
    instance.serve(|_| log::warn!("another Kapelle was started on this data while this one adds a project; start it again in a moment"));
    let wait = std::env::var("KAPELLE_ADD_PROJECT_SECS").ok().and_then(|secs| secs.parse().ok()).map_or(WAIT, Duration::from_secs);
    let (sent, events) = channel();
    let service = kapelle_core::service::spawn(config, Arc::new(move |event| {
        let _ = sent.send(event);
    }))?;
    let mut watch = Watch::default();
    watch.asked(target.clone(), SystemClock.now());
    service.send(Command::AddProject { path: target.path.clone().into(), profile: None, machine: Some(target.machine.clone()) });
    let given_up = Instant::now() + wait;
    let outcome = loop {
        match events.recv_timeout(given_up.saturating_duration_since(Instant::now())) {
            Ok(event) => {
                if let Some((_, outcome)) = watch.event(&event).pop() {
                    break outcome;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let why = watch.reason(&target.machine).map_or_else(String::new, |reason| format!(" The last try: {reason}"));
                break Err(format!("{} didn't answer within {} seconds, so nothing was added.{why}", target.machine, wait.as_secs()));
            }
            Err(RecvTimeoutError::Disconnected) => break Err("Kapelle's service ended before the project was added.".to_owned()),
        }
    };
    // Stops the service, and its connection to the machine, before saying anything.
    drop(service);
    outcome.map(|path| format!("Added {}:{}", target.machine, path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapelle_core::model::{Id, Project};
    use kapelle_core::protocol::{Event, MachineView};

    fn target(machine: &str, path: &str) -> Target {
        Target { machine: machine.into(), path: path.into() }
    }

    #[test]
    fn the_argument_is_a_machine_and_a_path() {
        assert_eq!(parse("PC:/home/me/proj"), Ok(target("PC", "/home/me/proj")));
        // At the first colon: the path may have more.
        assert_eq!(parse("PC:/home/me/my proj:2"), Ok(target("PC", "/home/me/my proj:2")));
        assert_eq!(parse("My PC:/x"), Ok(target("My PC", "/x")));
        // The PC finds `~` and `~/…` in its home folder.
        assert_eq!(parse("PC:~/proj"), Ok(target("PC", "~/proj")));
        assert_eq!(parse("PC:~"), Ok(target("PC", "~")));
    }

    #[test]
    fn a_malformed_argument_says_what_it_takes() {
        for arg in ["", "PC", "/home/me/proj", ":/home/me/proj", "PC:", ":"] {
            let err = parse(arg).unwrap_err();
            assert!(err.contains("<machine>:<path>"), "{arg:?}: {err}");
        }
        for arg in ["PC:proj", "PC:./proj", "PC:~me/proj"] {
            let err = parse(arg).unwrap_err();
            assert!(err.contains("absolute"), "{arg:?}: {err}");
        }
        // More than a running Kapelle reads in a request.
        let err = parse(&format!("PC:/{}", "x".repeat(instance::LINE_MAX))).unwrap_err();
        assert!(err.contains("too long"), "{err}");
    }

    fn project(machine: Id, path: &str, last_used_at: i64) -> Project {
        Project { id: Id::new(), machine, title: "p".into(), path: path.into(), created_at: 0, last_used_at, color: None, scratch: false, profile: None }
    }

    fn sidebar(projects: Vec<Project>) -> Event {
        Event::Sidebar { projects, threads: Vec::new(), scratch: None }
    }

    fn machines(name: &str, id: Option<Id>, reason: Option<&str>) -> Event {
        let view = MachineView { name: name.into(), id, connected: reason.is_none(), since: 0, reason: reason.map(str::to_owned), jobs_running: 0 };
        Event::Machines { machines: vec![view] }
    }

    #[test]
    fn an_add_is_done_when_the_sidebar_shows_it_used_since() {
        let (pc, here) = (Id::new(), Id::new());
        let mut watch = Watch::default();
        watch.asked(target("PC", "~/proj"), 100);
        // Listed before it was asked for: an earlier add of the same folder.
        assert!(watch.event(&sidebar(vec![project(pc, "/home/me/proj", 50)])).is_empty());
        assert!(watch.event(&machines("PC", Some(pc), None)).is_empty());
        // Another machine's project, used since.
        assert!(watch.event(&sidebar(vec![project(here, "/home/me/proj", 120)])).is_empty());
        let done = watch.event(&sidebar(vec![project(here, "/x", 120), project(pc, "/home/me/proj", 120)]));
        assert_eq!(done, [(target("PC", "~/proj"), Ok("/home/me/proj".into()))]);
        // Settled once.
        assert!(watch.event(&sidebar(vec![project(pc, "/home/me/proj", 130)])).is_empty());
    }

    #[test]
    fn a_problem_settles_the_oldest_add() {
        let mut watch = Watch::default();
        assert!(watch.event(&Event::Problem { message: "unrelated".into() }).is_empty());
        watch.asked(target("PC", "/a"), 100);
        watch.asked(target("PC", "/b"), 110);
        let done = watch.event(&Event::Problem { message: "/a isn't a folder on pc.".into() });
        assert_eq!(done, [(target("PC", "/a"), Err("/a isn't a folder on pc.".into()))]);
        assert_eq!(watch.pending(), 1);
    }

    #[test]
    fn the_machines_last_reason_is_kept() {
        let mut watch = Watch::default();
        assert_eq!(watch.reason("PC"), None);
        watch.event(&machines("PC", None, Some("ssh: Could not resolve hostname rtx")));
        assert_eq!(watch.reason("PC"), Some("ssh: Could not resolve hostname rtx"));
        watch.event(&machines("PC", Some(Id::new()), None));
        assert_eq!(watch.reason("PC"), None);
    }
}
