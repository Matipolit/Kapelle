//! Adding a project: where its folder can be and where its agent can run, each computer that
//! can't be picked with why.

use std::path::Path;

use super::computers::{ComputerState, Reach};
use crate::model::Id;
use crate::protocol::{MachineView, PairedView, machine_away};

/// Where a project's folder is.
#[derive(Clone, Debug, PartialEq)]
pub enum FolderPlace {
    Here,
    /// On another computer: a paired one (`key`), a machine of the settings (`machine`, by its
    /// name; what an agent here works on it through), or one that is both.
    There { name: String, key: Option<String>, machine: Option<String> },
}

/// Who lists the folders there.
#[derive(Clone, Debug, PartialEq)]
pub enum Lister {
    /// This Kapelle's service: those of the machine with this name; `""`: this computer's.
    Service(String),
    /// The paired computer with this key: its own.
    Computer(String),
}

impl FolderPlace {
    pub fn lister(&self) -> Lister {
        match self {
            FolderPlace::Here => Lister::Service(String::new()),
            FolderPlace::There { machine: Some(machine), .. } => Lister::Service(machine.clone()),
            FolderPlace::There { key, .. } => Lister::Computer(key.clone().unwrap_or_default()),
        }
    }
}

/// A row of one of the two questions: a computer the folder is on, or the agent runs on.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub place: FolderPlace,
    pub label: String,
    pub detail: String,
    /// Why it can't be picked; `None`: it can.
    pub why: Option<String>,
}

fn no_files(name: &str) -> String {
    format!("{name} doesn't let this computer use its files and commands. Turn that on in Settings → Computers on {name}.")
}

/// Why the agent can't run on the computer named `name`.
pub fn no_projects(name: &str) -> String {
    format!("{name} doesn't let this computer add projects there. Turn that on in Settings → Computers on {name}.")
}

/// Why nothing of the paired computer can be had now, if so. `reach`: how the window's connection
/// to it is, by key. One that lets its threads be seen is told by that; any other, which refuses
/// such a connection, by its machine's link.
fn out_of_reach(paired: &PairedView, machines: &[MachineView], reach: &dyn Fn(&str) -> Reach) -> Option<String> {
    let away = || Some(format!("{} isn't reachable", paired.name));
    let Some(allows) = paired.allows else { return away() };
    if !allows.steer {
        let machine = machines.iter().find(|machine| Some(&machine.name) == paired.machine.as_ref());
        return machine.is_some_and(machine_away).then(away).flatten();
    }
    match reach(&paired.key) {
        Reach::Connected => None,
        Reach::Connecting => Some("Connecting…".into()),
        Reach::Unreachable(_) => away(),
    }
}

/// "Where is the folder?": this computer, the paired ones this one can open, and the machines
/// reached over ssh alone.
pub fn folder_choices(paired: &[PairedView], machines: &[MachineView], reach: &dyn Fn(&str) -> Reach) -> Vec<Choice> {
    let mut choices = vec![Choice { place: FolderPlace::Here, label: "This computer".into(), detail: String::new(), why: None }];
    let hosts = || paired.iter().filter(|paired| paired.host);
    choices.extend(hosts().map(|paired| {
        let allows = paired.allows.unwrap_or_default();
        // Its folders can be worked on from here through its files, or by an agent there.
        let some_way = allows.files || allows.steer && allows.projects;
        let why = out_of_reach(paired, machines, reach).or_else(|| (!some_way).then(|| no_files(&paired.name)));
        Choice {
            place: FolderPlace::There { name: paired.name.clone(), key: Some(paired.key.clone()), machine: paired.machine.clone().filter(|_| allows.files) },
            label: paired.name.clone(),
            detail: if why.is_none() { "connected".into() } else { String::new() },
            why,
        }
    }));
    choices.extend(machines.iter().filter(|machine| !hosts().any(|paired| paired.machine.as_ref() == Some(&machine.name))).map(|machine| Choice {
        place: FolderPlace::There { name: machine.name.clone(), key: None, machine: Some(machine.name.clone()) },
        label: machine.name.clone(),
        detail: "over ssh".into(),
        why: machine_away(machine).then(|| format!("{} isn't reachable", machine.name)),
    }));
    choices
}

/// "Where does the agent run?" for a folder in `folder`: here, or on the folder's own computer.
/// For a folder here, the paired computers are listed as what can't be, with why.
pub fn agent_choices(folder: &FolderPlace, paired: &[PairedView], machines: &[MachineView], reach: &dyn Fn(&str) -> Reach) -> Vec<Choice> {
    let here_why = match folder {
        FolderPlace::There { name, machine: None, .. } => Some(no_files(name)),
        _ => None,
    };
    let mut choices = vec![Choice { place: FolderPlace::Here, label: "This computer".into(), detail: "Your accounts and usage. Stops when this computer sleeps.".into(), why: here_why }];
    let there = paired.iter().filter(|paired| paired.host).filter(|paired| match folder {
        FolderPlace::Here => true,
        FolderPlace::There { key, .. } => key.as_ref() == Some(&paired.key),
    });
    choices.extend(there.map(|paired| {
        let name = &paired.name;
        let allows = paired.allows.unwrap_or_default();
        let why = if *folder == FolderPlace::Here {
            Some("A folder here is worked on from here.".into())
        } else if !allows.projects || !allows.steer {
            Some(no_projects(name))
        } else {
            out_of_reach(paired, machines, reach)
        };
        Choice {
            place: FolderPlace::There { name: name.clone(), key: Some(paired.key.clone()), machine: None },
            label: name.clone(),
            detail: "Its accounts and usage. Keeps working while this computer is off; its threads live there.".into(),
            why,
        }
    }));
    choices
}

/// The project the paired computer has already in its folder `path`: it is shown here, not added
/// again.
pub fn existing(computer: &ComputerState, path: &str) -> Option<Id> {
    let here = |machine: Id| computer.here.is_none_or(|here| here == machine);
    // Compared part by part: an ending `/` says nothing.
    computer.projects.iter().find(|project| project.path == Path::new(path) && here(project.machine) && !project.scratch).map(|project| project.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Allows;
    use crate::model::tests::project;
    use crate::protocol::Event;

    const EVERYTHING: Allows = Allows { steer: true, files: true, projects: true };

    fn paired(name: &str, allows: Option<Allows>, machine: Option<&str>) -> PairedView {
        PairedView {
            name: name.into(),
            key: name.to_lowercase(),
            computer: true,
            connected: 0,
            paired: 0,
            may: Allows::default(),
            allows,
            direct: Vec::new(),
            relay: None,
            host: true,
            machine: machine.map(String::from),
            said: None,
            kapelle: None,
            jobs_here: 0,
            gone: false,
        }
    }

    fn machine(name: &str) -> MachineView {
        serde_json::from_value(serde_json::json!({"name": name, "id": null, "connected": false, "since": 0, "reason": null, "jobsRunning": 0, "ssh": "pc"})).unwrap()
    }

    fn connected(_: &str) -> Reach {
        Reach::Connected
    }

    /// Each choice's label, and why it can't be picked.
    fn said(choices: &[Choice]) -> Vec<(&str, Option<&str>)> {
        choices.iter().map(|choice| (choice.label.as_str(), choice.why.as_deref())).collect()
    }

    #[test]
    fn a_folder_here_is_worked_on_from_here() {
        let pc = [paired("PC", Some(EVERYTHING), Some("PC"))];
        let agents = agent_choices(&FolderPlace::Here, &pc, &[], &connected);
        assert_eq!(said(&agents), [("This computer", None), ("PC", Some("A folder here is worked on from here."))]);
        assert_eq!(agents[0].detail, "Your accounts and usage. Stops when this computer sleeps.");
    }

    #[test]
    fn a_computer_that_doesnt_let_files_is_greyed_with_why() {
        let missing = "PC doesn't let this computer use its files and commands. Turn that on in Settings → Computers on PC.";
        let steer = Allows { steer: true, files: false, projects: false };
        let folders = folder_choices(&[paired("PC", Some(steer), None)], &[], &connected);
        assert_eq!(said(&folders), [("This computer", None), ("PC", Some(missing))]);
        // It lets projects be added there: a folder there will do, with its agent there too.
        let phone = [paired("PC", Some(Allows::PHONE), None)];
        let folders = folder_choices(&phone, &[], &connected);
        assert_eq!(said(&folders), [("This computer", None), ("PC", None)]);
        assert_eq!(said(&agent_choices(&folders[1].place, &phone, &[], &connected)), [("This computer", Some(missing)), ("PC", None)]);
    }

    #[test]
    fn an_unreachable_computer_is_greyed() {
        let pc = [paired("PC", Some(EVERYTHING), Some("PC"))];
        let folders = folder_choices(&pc, &[machine("PC")], &|_| Reach::Unreachable("no route".into()));
        assert_eq!(said(&folders), [("This computer", None), ("PC", Some("PC isn't reachable"))]);
        assert_eq!(said(&folder_choices(&pc, &[], &|_| Reach::Connecting))[1], ("PC", Some("Connecting…")));
        // It never said what it lets this computer do.
        assert_eq!(said(&folder_choices(&[paired("PC", None, None)], &[], &connected))[1], ("PC", Some("PC isn't reachable")));
        // One that lets only its files be used has no connection to go by, but its machine's link.
        let files = [paired("PC", Some(Allows { steer: false, files: true, projects: false }), Some("PC"))];
        let refused = |_: &str| Reach::Unreachable("it refused".into());
        assert_eq!(said(&folder_choices(&files, &[machine("PC")], &refused))[1], ("PC", None));
        let away = MachineView { linked: true, reason: Some("no route".into()), ..machine("PC") };
        assert_eq!(said(&folder_choices(&files, &[away], &refused))[1], ("PC", Some("PC isn't reachable")));
    }

    #[test]
    fn the_agent_can_run_on_pc_only_where_it_may_add_projects() {
        let pc = [paired("PC", Some(Allows { steer: true, files: true, projects: false }), Some("PC"))];
        let folder = folder_choices(&pc, &[machine("PC")], &connected)[1].place.clone();
        let agents = agent_choices(&folder, &pc, &[machine("PC")], &connected);
        assert_eq!(said(&agents), [("This computer", None), ("PC", Some("PC doesn't let this computer add projects there. Turn that on in Settings → Computers on PC."))]);
        assert_eq!(agents[1].detail, "Its accounts and usage. Keeps working while this computer is off; its threads live there.");
        let all = [paired("PC", Some(EVERYTHING), Some("PC"))];
        assert_eq!(said(&agent_choices(&folder, &all, &[machine("PC")], &connected)), [("This computer", None), ("PC", None)]);
    }

    #[test]
    fn a_computer_reached_over_ssh_alone_has_its_agent_here() {
        // The paired PC is its machine too: one row for it.
        let pc = [paired("PC", Some(EVERYTHING), Some("Desk")), PairedView { host: false, computer: false, ..paired("Pixel", None, None) }];
        let folders = folder_choices(&pc, &[machine("Desk"), machine("Server")], &connected);
        assert_eq!(said(&folders), [("This computer", None), ("PC", None), ("Server", None)]);
        assert_eq!(folders[2].detail, "over ssh");
        // No other computer to run the agent on: nothing is asked.
        assert_eq!(said(&agent_choices(&folders[2].place, &pc, &[], &connected)), [("This computer", None)]);
    }

    #[test]
    fn a_folder_is_browsed_the_way_it_can_be() {
        let folder = |allows: Allows, machine: Option<&str>| folder_choices(&[paired("PC", Some(allows), machine)], &[], &connected)[1].place.clone();
        assert_eq!(FolderPlace::Here.lister(), Lister::Service(String::new()));
        assert_eq!(folder(EVERYTHING, Some("Desk")).lister(), Lister::Service("Desk".into()));
        assert_eq!(folder(Allows::PHONE, None).lister(), Lister::Computer("pc".into()));
    }

    #[test]
    fn a_folder_already_a_project_on_pc_is_found() {
        let mut pc = ComputerState::new("PC", "pc");
        let known = project(None);
        pc.take(&Event::Sidebar { projects: vec![known.clone()], threads: Vec::new(), scratch: None, here: Some(known.machine) });
        assert_eq!(existing(&pc, "/w/p"), Some(known.id));
        assert_eq!(existing(&pc, "/w/p/"), Some(known.id));
        assert_eq!(existing(&pc, "/w/other"), None);
        // The same path on another computer than the PC is another folder.
        let elsewhere = crate::model::Project { machine: Id::new(), ..known };
        pc.take(&Event::Sidebar { projects: vec![elsewhere], threads: Vec::new(), scratch: None, here: pc.here });
        assert_eq!(existing(&pc, "/w/p"), None);
    }
}
