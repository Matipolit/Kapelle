//! `kapelle --add-project <machine>:<path>`: a project on another machine, added from the command
//! line, as on a computer reached over ssh with no window to add it in. A Kapelle running on the
//! data is handed the request (`instance`); otherwise the service is started here, without a
//! window, for as long as it takes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use kapelle_core::config::Config;
use kapelle_core::model::{Id, Project, Ts};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::clock::{Clock, SystemClock};
use kapelle_core::service::ServiceConfig;

use crate::instance;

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
    if !instance::Request::add_project(machine, path, Some(Id::new())).fits() {
        return Err("--add-project's path is too long to hand to a running Kapelle".to_owned());
    }
    Ok(Target { machine: machine.to_owned(), path: path.to_owned() })
}

/// Before anything is started: a machine `config.json` doesn't name can't be asked.
pub fn check_machine(config_file: &Path, target: &Target) -> Result<(), String> {
    if Config::load(config_file).machines.iter().any(|machine| machine.name == target.machine) {
        Ok(())
    } else {
        Err(format!("No machine named \"{}\" in {}", target.machine, config_file.display()))
    }
}

/// The id of the profile named `name` (exactly) in `config.json`, for `--in`.
pub fn profile_named(config_file: &Path, name: &str) -> Result<Id, String> {
    let profiles = Config::load(config_file).profiles;
    if let Some(profile) = profiles.iter().find(|profile| profile.name == name) {
        return Ok(profile.id);
    }
    let file = config_file.display();
    if profiles.is_empty() {
        return Err(format!("There are no profiles in {file}; leave out --in."));
    }
    let names: Vec<&str> = profiles.iter().map(|profile| profile.name.as_str()).collect();
    Err(format!("No profile named \"{name}\" in {file}; the profiles are: {}", names.join(", ")))
}

/// How long an add may take: as long as the service waits for the machine's answer (`ask_wait`),
/// a first ssh connection and the PC's service starting among it; or `KAPELLE_ADD_PROJECT_SECS`
/// (for tests).
pub fn wait(ask_wait: Duration) -> Duration {
    std::env::var("KAPELLE_ADD_PROJECT_SECS").ok().and_then(|secs| secs.parse().ok()).map_or(ask_wait, Duration::from_secs)
}

/// Tells from the service's events how the adds asked for went.
pub struct Watch {
    /// How long an add may take.
    wait: Duration,
    /// The machines' ids, by name, as last said.
    ids: HashMap<String, Id>,
    /// Why each machine isn't connected, as last said.
    reasons: HashMap<String, String>,
    /// The adds still waiting, and when each was asked for.
    pending: Vec<(Target, Ts)>,
    /// The projects that have settled an add, which settle no other but by their path.
    taken: HashSet<Id>,
}

/// How an add went: the folder's path on the machine, or what went wrong.
pub type Outcome = (Target, Result<PathBuf, String>);

impl Watch {
    pub fn new(wait: Duration) -> Watch {
        Watch { wait, ids: HashMap::new(), reasons: HashMap::new(), pending: Vec::new(), taken: HashSet::new() }
    }

    pub fn asked(&mut self, target: Target, at: Ts) {
        self.pending.push((target, at));
    }

    /// The adds `event` settles.
    pub fn event(&mut self, event: &Event) -> Vec<Outcome> {
        match event {
            Event::Machines { machines, .. } => {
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
            Event::Sidebar { projects, .. } => {
                let mut done = Vec::new();
                // By path first; then the rest, from the projects no add has taken.
                for by_path in [true, false] {
                    let mut waiting = Vec::new();
                    for (target, at) in std::mem::take(&mut self.pending) {
                        let id = self.ids.get(&target.machine);
                        let found = projects.iter().find(|project| {
                            Some(&project.machine) == id && if by_path { same_path(&target, at, project) } else { !self.taken.contains(&project.id) && added_since(&target, at, project) }
                        });
                        match found {
                            Some(project) => {
                                self.taken.insert(project.id);
                                done.push((target, Ok(project.path.clone())));
                            }
                            None => waiting.push((target, at)),
                        }
                    }
                    self.pending = waiting;
                }
                done
            }
            // The service says what went wrong, but not for which add: the oldest is the one
            // likeliest to be done.
            Event::Problem { message } if !self.pending.is_empty() => vec![(self.pending.remove(0).0, Err(message.clone()))],
            _ => Vec::new(),
        }
    }

    /// When the oldest add waiting is given up, in the clock's time.
    pub fn deadline(&self) -> Option<Ts> {
        self.pending.iter().map(|(_, at)| at + self.wait.as_millis() as Ts).min()
    }

    /// The adds that have waited their time by `now`, given up.
    pub fn expire(&mut self, now: Ts) -> Vec<Outcome> {
        let wait = self.wait.as_millis() as Ts;
        let (late, waiting) = std::mem::take(&mut self.pending).into_iter().partition(|(_, at)| at + wait <= now);
        self.pending = waiting;
        late.into_iter()
            .map(|(target, _): (Target, Ts)| {
                let why = self.reason(&target.machine).map_or_else(String::new, |reason| format!(" The last try: {reason}"));
                let message = format!("{} didn't answer within {} seconds, so nothing was added.{why}", target.machine, self.wait.as_secs());
                (target, Err(message))
            })
            .collect()
    }

    /// Why the machine named `machine` isn't connected, if it said.
    fn reason(&self, machine: &str) -> Option<&str> {
        self.reasons.get(machine).map(String::as_str)
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

/// Says how an add went, in the log: for a Kapelle with no window to show it in.
pub fn log((target, result): Outcome) {
    match result {
        Ok(path) => log::info!("Added {}:{}", target.machine, path.display()),
        Err(message) => log::warn!("Couldn't add {}:{}: {message}", target.machine, target.path),
    }
}

/// Whether `project`, on the machine asked, is at the path `target` gave, and was added, or
/// added again, since `at`.
fn same_path(target: &Target, at: Ts, project: &Project) -> bool {
    target.path.starts_with('/') && project.path == Path::new(&target.path) && project.last_used_at >= at
}

/// Whether `project`, on the machine asked, can be what `target` asked for at `at`, the
/// machine having answered with another path than it gave.
fn added_since(target: &Target, at: Ts, project: &Project) -> bool {
    if target.path.starts_with('/') {
        // Through a symlink: new since. A turn starting moves `last_used_at` too.
        project.created_at >= at
    } else {
        // `~` is known on the machine alone: added, or added again, since.
        project.last_used_at >= at
    }
}

/// What reaches `alone`'s loop.
enum Input {
    Event(Event),
    /// Another Kapelle started on the data meanwhile asks for this add.
    Asked(Target, Option<Id>),
}

/// With no Kapelle running on the data: the service, started here while this holds the
/// data's claim, asked to add the project (in `profile`, if given). Says what it added, or why
/// not. Adds another Kapelle hands over meanwhile are done too, and logged; this ends when all
/// are.
pub fn alone(config: ServiceConfig, instance: instance::Listener, target: Target, profile: Option<Id>) -> Result<String, String> {
    let (sent, inputs) = channel();
    let handed = sent.clone();
    instance.serve(move |request| match request {
        instance::Request::AddProject { machine, path, profile, .. } => {
            let _ = handed.send(Input::Asked(Target { machine, path }, profile));
        }
        instance::Request::Show { .. } => {
            log::warn!("another Kapelle was started on this data, but this one only adds a project and has no window; start it again once this one has ended");
        }
    });
    let mut watch = Watch::new(wait(config.timings.ask_wait));
    let service = kapelle_core::service::spawn(config, Arc::new(move |event| {
        let _ = sent.send(Input::Event(event));
    }))?;
    // Noted before it is sent: what the service does after counts.
    let ask = |watch: &mut Watch, target: Target, profile: Option<Id>| {
        watch.asked(target.clone(), SystemClock.now());
        service.send(Command::AddProject { path: target.path.into(), profile, machine: Some(target.machine), screen: false });
    };
    ask(&mut watch, target.clone(), profile);
    let mut outcome = None;
    while outcome.is_none() || watch.pending() > 0 {
        let left = watch.deadline().map_or(0, |deadline| deadline - SystemClock.now()).max(0);
        let settled = match inputs.recv_timeout(Duration::from_millis(left as u64)) {
            Ok(Input::Event(event)) => watch.event(&event),
            Ok(Input::Asked(other, profile)) => {
                log::info!("another Kapelle asks to add {}:{}", other.machine, other.path);
                ask(&mut watch, other, profile);
                Vec::new()
            }
            Err(RecvTimeoutError::Timeout) => watch.expire(SystemClock.now()),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        for (done, result) in settled {
            // The first of the adds for what this one was given is its own.
            if outcome.is_none() && done == target {
                outcome = Some(result);
            } else {
                log((done, result));
            }
        }
    }
    // Stops the service, and its connection to the machine, before saying anything.
    drop(service);
    let outcome = outcome.unwrap_or_else(|| Err("Kapelle's service ended before the project was added.".to_owned()));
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

    #[test]
    fn an_add_waits_as_long_as_the_service_waits_for_the_machine() {
        assert_eq!(wait(Duration::from_secs(35)), Duration::from_secs(35));
    }

    fn config_with_profiles(names: &[&str]) -> (tempfile::TempDir, PathBuf, Vec<Id>) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.json");
        let profiles: Vec<_> = names.iter().map(|name| serde_json::json!({ "id": Id::new(), "name": name })).collect();
        std::fs::write(&file, serde_json::json!({ "profiles": profiles }).to_string()).unwrap();
        let ids = profiles.iter().map(|profile| profile["id"].as_str().unwrap().parse().unwrap()).collect();
        (dir, file, ids)
    }

    #[test]
    fn a_profile_is_found_by_its_name() {
        let (_dir, file, ids) = config_with_profiles(&["Work", "Personal"]);
        assert_eq!(profile_named(&file, "Work"), Ok(ids[0]));
        assert_eq!(profile_named(&file, "Personal"), Ok(ids[1]));
        // Exactly.
        assert!(profile_named(&file, "work").is_err());
    }

    #[test]
    fn an_unknown_profile_lists_the_known_ones() {
        let (_dir, file, _) = config_with_profiles(&["Work", "Personal"]);
        let err = profile_named(&file, "Lab").unwrap_err();
        assert_eq!(err, format!("No profile named \"Lab\" in {}; the profiles are: Work, Personal", file.display()));
        let (_dir, file, _) = config_with_profiles(&[]);
        let err = profile_named(&file, "Lab").unwrap_err();
        assert_eq!(err, format!("There are no profiles in {}; leave out --in.", file.display()));
        // No file at all is no profiles.
        assert!(profile_named(&file.with_file_name("none.json"), "Lab").unwrap_err().contains("There are no profiles"));
    }

    fn project(machine: Id, path: &str, last_used_at: i64) -> Project {
        Project { id: Id::new(), machine, title: "p".into(), path: path.into(), created_at: 0, last_used_at, color: None, scratch: false, profile: None, screen: false }
    }

    fn new_project(machine: Id, path: &str, at: i64) -> Project {
        Project { created_at: at, ..project(machine, path, at) }
    }

    fn sidebar(projects: Vec<Project>) -> Event {
        Event::Sidebar { projects, threads: Vec::new(), scratch: None, here: None }
    }

    fn machines(name: &str, id: Option<Id>, reason: Option<&str>) -> Event {
        let view = MachineView { name: name.into(), id, connected: reason.is_none(), since: 0, reason: reason.map(str::to_owned), jobs_running: 0, ssh: String::new(), data: None, linked: true, refused: false, lingering: None, calls_running: 0, other_id_answered: false, show_me: String::new() };
        Event::Machines { machines: vec![view], own: None }
    }

    #[test]
    fn an_add_is_done_when_the_sidebar_shows_it_used_since() {
        let (pc, here) = (Id::new(), Id::new());
        let mut watch = Watch::new(Duration::from_secs(30));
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
    fn an_absolute_path_is_done_by_that_project() {
        let pc = Id::new();
        let mut watch = Watch::new(Duration::from_secs(30));
        watch.event(&machines("PC", Some(pc), None));
        watch.asked(target("PC", "/home/me/proj/"), 100);
        // Another project on the PC, used since (a turn started in it): not this add.
        assert!(watch.event(&sidebar(vec![project(pc, "/home/me/other", 120)])).is_empty());
        // The same folder, listed before it was asked for: not yet.
        assert!(watch.event(&sidebar(vec![project(pc, "/home/me/proj", 50)])).is_empty());
        let done = watch.event(&sidebar(vec![project(pc, "/home/me/other", 130), project(pc, "/home/me/proj", 130)]));
        assert_eq!(done, [(target("PC", "/home/me/proj/"), Ok("/home/me/proj".into()))]);
        // Given through a symlink, the PC answers with another path: a project new since is it.
        watch.asked(target("PC", "/home/me/link"), 200);
        assert!(watch.event(&sidebar(vec![project(pc, "/home/me/other", 210)])).is_empty());
        let done = watch.event(&sidebar(vec![project(pc, "/home/me/other", 220), new_project(pc, "/data/real", 220)]));
        assert_eq!(done, [(target("PC", "/home/me/link"), Ok("/data/real".into()))]);
    }

    #[test]
    fn a_project_settles_one_add() {
        let pc = Id::new();
        let mut watch = Watch::new(Duration::from_secs(30));
        watch.event(&machines("PC", Some(pc), None));
        watch.asked(target("PC", "/one"), 100);
        watch.asked(target("PC", "/two"), 110);
        watch.asked(target("PC", "~/three"), 120);
        let (one, two, three) = (new_project(pc, "/one", 130), new_project(pc, "/two", 140), new_project(pc, "/home/me/three", 150));
        // New since all were asked for, but it is the first's by its path.
        let done = watch.event(&sidebar(vec![one.clone()]));
        assert_eq!(done, [(target("PC", "/one"), Ok("/one".into()))]);
        let done = watch.event(&sidebar(vec![one.clone(), two.clone()]));
        assert_eq!(done, [(target("PC", "/two"), Ok("/two".into()))]);
        let done = watch.event(&sidebar(vec![one, two, three]));
        assert_eq!(done, [(target("PC", "~/three"), Ok("/home/me/three".into()))]);
    }

    #[test]
    fn an_add_not_done_in_time_is_given_up() {
        let mut watch = Watch::new(Duration::from_secs(30));
        assert_eq!(watch.deadline(), None);
        watch.event(&machines("PC", None, Some("ssh: Could not resolve hostname rtx")));
        watch.asked(target("PC", "/a"), 1_000);
        watch.asked(target("PC", "/b"), 5_000);
        assert_eq!(watch.deadline(), Some(31_000));
        assert!(watch.expire(30_999).is_empty());
        let given_up = watch.expire(31_000);
        let message = "PC didn't answer within 30 seconds, so nothing was added. The last try: ssh: Could not resolve hostname rtx";
        assert_eq!(given_up, [(target("PC", "/a"), Err(message.to_owned()))]);
        assert_eq!((watch.pending(), watch.deadline()), (1, Some(35_000)));
    }

    #[test]
    fn a_problem_settles_the_oldest_add() {
        let mut watch = Watch::new(Duration::from_secs(30));
        assert!(watch.event(&Event::Problem { message: "unrelated".into() }).is_empty());
        watch.asked(target("PC", "/a"), 100);
        watch.asked(target("PC", "/b"), 110);
        let done = watch.event(&Event::Problem { message: "/a isn't a folder on pc.".into() });
        assert_eq!(done, [(target("PC", "/a"), Err("/a isn't a folder on pc.".into()))]);
        assert_eq!(watch.pending(), 1);
    }

    #[test]
    fn a_given_up_add_says_the_machines_last_reason_only() {
        let given_up = |watch: &mut Watch| {
            watch.asked(target("PC", "/a"), 0);
            let mut late = watch.expire(30_000);
            late.pop().unwrap().1.unwrap_err()
        };
        let mut watch = Watch::new(Duration::from_secs(30));
        assert_eq!(given_up(&mut watch), "PC didn't answer within 30 seconds, so nothing was added.");
        watch.event(&machines("PC", None, Some("ssh: Could not resolve hostname rtx")));
        assert!(given_up(&mut watch).ends_with(" The last try: ssh: Could not resolve hostname rtx"));
        // Connected since: the old reason is no longer said.
        watch.event(&machines("PC", Some(Id::new()), None));
        assert_eq!(given_up(&mut watch), "PC didn't answer within 30 seconds, so nothing was added.");
    }
}
