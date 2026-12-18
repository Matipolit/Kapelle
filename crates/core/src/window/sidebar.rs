//! The sidebar's rows: the projects and threads of the profile shown, in their order.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::model::{Id, Project, ThreadState};
use crate::protocol::{MachineView, Place, ThreadView, UNKNOWN_MACHINE, machine_away, place};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideKind {
    WorkingHeader,
    /// A working thread, in the section on top.
    Working,
    Project,
    /// An active thread under its project.
    Thread,
    SettledHeader,
    Settled,
}

impl SideKind {
    /// Its name in the window's QML.
    pub fn as_str(self) -> &'static str {
        match self {
            SideKind::WorkingHeader => "workingHeader",
            SideKind::Working => "working",
            SideKind::Project => "project",
            SideKind::Thread => "thread",
            SideKind::SettledHeader => "settledHeader",
            SideKind::Settled => "settled",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SideRow {
    pub id: String,
    pub kind: SideKind,
    /// The project's id; empty for the Working header.
    pub project: String,
    /// The thread's id, for a thread's row.
    pub thread: String,
    pub title: String,
    pub needs_user: bool,
    pub failed: bool,
    /// SettledHeader: how many settled threads the project has.
    pub count: u32,
    /// Project and SettledHeader: unfolded.
    pub open: bool,
    /// Project and Working: the project's tile colour; -1 for none.
    pub color: i32,
    /// Working: the project's title, shown under the thread's.
    pub project_title: String,
    /// Project: the one kept for scratch chats; a thread: a chat in it.
    pub scratch: bool,
    /// Project and Working: the name of the machine the project is on;
    /// empty for this computer.
    pub machine: String,
    /// Project and Working: that machine is disconnected (`machine_away`),
    /// or unknown.
    pub away: bool,
    /// Project and Working: the project's machine isn't in the settings
    /// (`Place::Unknown`); `machine` is `UNKNOWN_MACHINE`.
    pub unknown_machine: bool,
    /// Working: what it does, when it isn't the agent: `running on {name}`
    /// for a thread whose only work is its jobs on that machine.
    pub detail: String,
}

/// What is folded in the sidebar. Projects are open and "Settled" groups
/// closed unless listed here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folds {
    pub closed_projects: BTreeSet<Id>,
    pub open_settled: BTreeSet<Id>,
}

/// How many of `threads` stopping Kapelle stops: those that work, but not
/// one whose only work is its jobs on another machine, which run on. Only
/// the threads the sidebar shows are counted: a working task's parent works
/// while it does, and stands for it. What the window asks before quitting
/// or stopping counts, and what the service waits for to stop once idle.
pub fn threads_stopped(threads: &[ThreadView]) -> usize {
    let only_jobs = |view: &ThreadView| view.jobs_running > 0 && !view.turn_running && !view.needs_user;
    threads.iter().filter(|view| view.state == ThreadState::Working && !only_jobs(view) && !view.is_task()).count()
}

/// What to ask before quitting; "" when nothing would be lost. Quitting
/// stops the threads that work (`threads_stopped`); the commands running on
/// other machines, jobs or calls waited for, run on, and are named by
/// machine.
pub fn quit_question(threads: &[ThreadView], machines: &[MachineView]) -> String {
    let stopped = threads_stopped(threads);
    let mut sentences = Vec::new();
    match stopped {
        0 => {}
        1 => sentences.push("A thread is still working. Quitting stops it; you can continue it later.".to_owned()),
        n => sentences.push(format!("{n} threads are still working. Quitting stops them; you can continue them later.")),
    }
    let running: Vec<(u32, &str)> =
        machines.iter().map(|machine| (machine.jobs_running + machine.calls_running, machine.name.as_str())).filter(|(count, _)| *count > 0).collect();
    if let [(count, name), rest @ ..] = running.as_slice() {
        let keep = if *count == 1 { "command keeps" } else { "commands keep" };
        let others: String = rest.iter().map(|(count, name)| format!(", {count} on {name}")).collect();
        sentences.push(format!("{count} {keep} running on {name}{others}."));
        sentences.push("Their threads are told when they end, once Kapelle runs again.".to_owned());
    }
    sentences.join(" ")
}

/// What stopping Kapelle on this computer would stop, for a window onto its service: the threads
/// working (`threads_stopped`) and the paired devices and computers connected to it.
pub fn stop_question(threads: &[ThreadView], paired: &[crate::protocol::PairedView]) -> String {
    let working = threads_stopped(threads);
    let users: Vec<&str> = paired.iter().filter(|view| view.connected > 0).map(|view| view.name.as_str()).collect();
    let mut parts = Vec::new();
    match working {
        0 => {}
        1 => parts.push("1 thread is working".to_string()),
        n => parts.push(format!("{n} threads are working")),
    }
    match users.as_slice() {
        [] => {}
        [one] => parts.push(format!("{one} uses this computer")),
        [rest @ .., last] => parts.push(format!("{} and {last} use this computer", rest.join(", "))),
    }
    if parts.is_empty() { "Nothing is working here.".into() } else { format!("{}.", parts.join(" and ")) }
}

/// The sidebar's rows, top to bottom: what is working, whatever project it
/// is in; then the projects, last used first, each with its active threads
/// and its settled ones folded away. Scratch is left out while it has no
/// chats.
///
/// A project on one of `machines` (the others: this computer, `here`, is
/// none of them) and its working threads say which, and whether it is
/// away; one on another machine that isn't in the settings says so
/// (`place`).
///
/// With words in `filter`, only the threads whose title or project's title
/// holds every one of them (in any case) are listed, every group with one
/// open whatever is folded, and projects without one left out.
///
/// Tasks have no rows: each is shown in its parent, which works and waits
/// for the user while it does.
pub fn sidebar(projects: &[Project], threads: &[ThreadView], here: Option<Id>, machines: &[MachineView], folds: &Folds, filter: &str) -> Vec<SideRow> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let filtering = !words.is_empty();
    // Tasks are shown in their parents, not here.
    let threads: Vec<&ThreadView> = threads
        .iter()
        .filter(|view| !view.is_task())
        .filter(|view| {
            if !filtering {
                return true;
            }
            let project = projects.iter().find(|project| project.id == view.thread.project);
            let title = view.thread.title.to_lowercase();
            let project_title = project.map(|project| project.title.to_lowercase()).unwrap_or_default();
            words.iter().all(|word| title.contains(word.as_str()) || project_title.contains(word.as_str()))
        })
        .collect();
    // The machine a project is on, if it is another: its name, whether it
    // is away, and whether it is unknown.
    let machine_of = |project: &Project| match place(project.machine, here, machines) {
        Place::Here => (String::new(), false, false),
        Place::On(machine) => (machine.name.clone(), machine_away(machine), false),
        Place::Unknown => (UNKNOWN_MACHINE.to_owned(), true, true),
    };
    let thread_row = |view: &ThreadView, kind: SideKind, prefix: &str| {
        let project = projects.iter().find(|project| project.id == view.thread.project).filter(|_| kind == SideKind::Working);
        let (machine, away, unknown_machine) = project.map(machine_of).unwrap_or_default();
        // Its jobs there are all that is going on.
        let only_jobs = view.jobs_running > 0 && !view.turn_running && !view.needs_user;
        SideRow {
            id: format!("{prefix}:{}", view.thread.id),
            kind,
            project: view.thread.project.to_string(),
            thread: view.thread.id.to_string(),
            title: view.thread.title.clone(),
            needs_user: view.needs_user,
            failed: view.failed,
            count: 0,
            open: false,
            color: project.and_then(|project| project.color).map_or(-1, i32::from),
            project_title: project.map(|project| project.title.clone()).unwrap_or_default(),
            scratch: projects.iter().any(|project| project.id == view.thread.project && project.scratch),
            detail: if only_jobs && !machine.is_empty() { format!("running on {machine}") } else { String::new() },
            machine,
            away,
            unknown_machine,
        }
    };
    let header = |id: String, kind: SideKind, project: &str, title: &str, count: usize, open: bool| SideRow {
        id,
        kind,
        project: project.into(),
        thread: String::new(),
        title: title.into(),
        needs_user: false,
        failed: false,
        count: count as u32,
        open,
        color: -1,
        project_title: String::new(),
        scratch: false,
        machine: String::new(),
        away: false,
        unknown_machine: false,
        detail: String::new(),
    };
    let newest_first = |list: &mut Vec<&ThreadView>| {
        list.sort_by_key(|view| (std::cmp::Reverse(view.thread.last_activity_at), view.thread.id));
    };
    let mut rows = Vec::new();

    let mut working: Vec<&ThreadView> = threads
        .iter()
        .copied()
        .filter(|view| view.state == ThreadState::Working && projects.iter().any(|project| project.id == view.thread.project))
        .collect();
    if !working.is_empty() {
        newest_first(&mut working);
        // Those that wait for the user first; the sort is stable.
        working.sort_by_key(|view| !view.needs_user);
        rows.push(header("working".into(), SideKind::WorkingHeader, "", "Working", working.len(), true));
        rows.extend(working.into_iter().map(|view| thread_row(view, SideKind::Working, "working")));
    }

    let mut projects: Vec<&Project> = projects.iter().collect();
    projects.sort_by_key(|project| (std::cmp::Reverse(project.last_used_at), project.id));
    for project in projects {
        // Scratch is listed only while it has chats; while filtering, any
        // project only while it has a match.
        if (project.scratch || filtering) && !threads.iter().any(|view| view.thread.project == project.id) {
            continue;
        }
        let id = project.id.to_string();
        let open = filtering || !folds.closed_projects.contains(&project.id);
        let (machine, away, unknown_machine) = machine_of(project);
        rows.push(SideRow {
            color: project.color.map_or(-1, i32::from),
            scratch: project.scratch,
            machine,
            away,
            unknown_machine,
            ..header(format!("project:{id}"), SideKind::Project, &id, &project.title, 0, open)
        });
        if !open {
            continue;
        }
        let of = |state: ThreadState| -> Vec<&ThreadView> {
            let mut list: Vec<&ThreadView> =
                threads.iter().copied().filter(|view| view.thread.project == project.id && view.state == state).collect();
            newest_first(&mut list);
            list
        };
        rows.extend(of(ThreadState::Active).into_iter().map(|view| thread_row(view, SideKind::Thread, "thread")));
        let settled = of(ThreadState::Settled);
        if !settled.is_empty() {
            let unfolded = filtering || folds.open_settled.contains(&project.id);
            rows.push(header(format!("settled:{id}"), SideKind::SettledHeader, &id, "Settled", settled.len(), unfolded));
            if unfolded {
                rows.extend(settled.into_iter().map(|view| thread_row(view, SideKind::Settled, "thread")));
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use crate::model::Ts;
    use crate::model::tests::thread_at;
    use crate::profiles::{Profile, in_profile, waiting_by_profile};

    fn project(title: &str, used: Ts) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/p".into(), created_at: 0, last_used_at: used, color: Some(2), scratch: false, profile: None }
    }

    fn thread(project: &Project, title: &str, active: Ts, state: ThreadState, needs_user: bool) -> ThreadView {
        let mut thread = thread_at(active);
        thread.project = project.id;
        thread.title = title.into();
        ThreadView { thread, state, needs_user, failed: false, turn_running: false, jobs_running: 0 }
    }

    fn shape(rows: &[SideRow]) -> Vec<(SideKind, &str)> {
        rows.iter().map(|row| (row.kind, row.title.as_str())).collect()
    }

    #[test]
    fn a_profile_lists_its_projects_and_scratch_chats() {
        let work = Profile { id: Id::new(), name: "Work".into(), activity: None };
        let home = Profile { id: Id::new(), name: "Personal".into(), activity: None };
        let profiles = [work.clone(), home.clone()];
        let a = project("Billing", 10);
        let b = crate::model::Project { profile: Some(home.id), ..project("Garden", 20) };
        let scratch = crate::model::Project { scratch: true, ..project("Scratch", 30) };
        let mut tv = thread(&scratch, "Check the TV", 3, ThreadState::Active, true);
        tv.thread.profile = Some(home.id);
        let threads = vec![
            thread(&a, "Fix the invoice", 5, ThreadState::Working, false),
            thread(&b, "Plan the beds", 4, ThreadState::Active, true),
            tv,
            thread(&scratch, "Ask about VAT", 2, ThreadState::Active, false),
        ];
        let projects = vec![a.clone(), b.clone(), scratch.clone()];
        use SideKind::*;
        let shown = |profile| {
            let (projects, threads) = in_profile(&projects, &threads, &profiles, Some(profile));
            sidebar(&projects, &threads, None, &[], &Folds::default(), "").into_iter().map(|row| (row.kind, row.title)).collect::<Vec<_>>()
        };
        let owned = |rows: &[(SideKind, &str)]| rows.iter().map(|(kind, title)| (*kind, title.to_string())).collect::<Vec<_>>();
        assert_eq!(
            shown(work.id),
            owned(&[(WorkingHeader, "Working"), (Working, "Fix the invoice"), (Project, "Scratch"), (Thread, "Ask about VAT"), (Project, "Billing")])
        );
        assert_eq!(shown(home.id), owned(&[(Project, "Scratch"), (Thread, "Check the TV"), (Project, "Garden"), (Thread, "Plan the beds")]));
        // No profiles: everything, as before.
        assert_eq!(in_profile(&projects, &threads, &[], None).1.len(), 4);
        assert_eq!(waiting_by_profile(&projects, &threads, &profiles), [(home.id, 2)].into());
        assert!(waiting_by_profile(&projects, &threads, &[]).is_empty());
    }

    #[test]
    fn a_filter_keeps_the_threads_that_match_and_opens_their_groups() {
        let (a, b) = (project("Kapelle", 10), project("Canopy", 20));
        let threads = vec![
            thread(&a, "Chat memory layout", 5, ThreadState::Active, false),
            thread(&a, "Port the composer", 4, ThreadState::Settled, false),
            thread(&b, "Memory of the mixer", 3, ThreadState::Working, false),
            thread(&b, "Żółw w ogrodzie", 2, ThreadState::Settled, false),
        ];
        let projects = vec![a.clone(), b.clone()];
        // Folds that would hide everything: a filter ignores them.
        let folds = Folds { closed_projects: [a.id, b.id].into(), open_settled: Default::default() };
        use SideKind::*;
        assert_eq!(
            shape(&sidebar(&projects, &threads, None, &[], &folds, "MEMORY")),
            [(WorkingHeader, "Working"), (Working, "Memory of the mixer"), (Project, "Canopy"), (Project, "Kapelle"), (Thread, "Chat memory layout")]
        );
        // Every word must be found, in the thread's or its project's title.
        let rows = sidebar(&projects, &threads, None, &[], &folds, "kapelle composer");
        assert_eq!(shape(&rows), [(Project, "Kapelle"), (SettledHeader, "Settled"), (Settled, "Port the composer")]);
        assert_eq!((rows[1].count, rows[1].open), (1, true));
        assert_eq!(shape(&sidebar(&projects, &threads, None, &[], &folds, "ŻÓŁW")).last(), Some(&(Settled, "Żółw w ogrodzie")));
        assert!(sidebar(&projects, &threads, None, &[], &folds, "nothing like it").is_empty());
        // Spaces alone are no filter.
        assert_eq!(sidebar(&projects, &threads, None, &[], &folds, "  "), sidebar(&projects, &threads, None, &[], &folds, ""));
    }

    #[test]
    fn the_sidebar_order() {
        let (a, b) = (project("A", 10), project("B", 20));
        let threads = vec![
            thread(&a, "a old", 1, ThreadState::Active, false),
            thread(&a, "a asks", 2, ThreadState::Working, true),
            thread(&b, "b busy", 9, ThreadState::Working, false),
            thread(&a, "a new", 5, ThreadState::Active, false),
            thread(&a, "s1", 3, ThreadState::Settled, false),
            thread(&a, "s3", 7, ThreadState::Settled, false),
            thread(&a, "s2", 4, ThreadState::Settled, false),
        ];
        let projects = vec![a.clone(), b.clone()];
        use SideKind::*;
        let rows = sidebar(&projects, &threads, None, &[], &Folds::default(), "");
        assert_eq!(
            shape(&rows),
            [
                (WorkingHeader, "Working"),
                (Working, "a asks"),
                (Working, "b busy"),
                (Project, "B"),
                (Project, "A"),
                (Thread, "a new"),
                (Thread, "a old"),
                (SettledHeader, "Settled"),
            ]
        );
        assert!(rows[1].needs_user && !rows[2].needs_user);
        assert_eq!((rows[7].count, rows[7].open, rows[7].project.as_str()), (3, false, a.id.to_string().as_str()));
        assert!(rows[3].open && rows[4].open);
        assert_eq!(rows[5].thread, threads[3].thread.id.to_string());
        let names: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(names.len(), rows.len());

        let folds = Folds { open_settled: [a.id].into(), ..Folds::default() };
        let rows = sidebar(&projects, &threads, None, &[], &folds, "");
        assert_eq!(shape(&rows)[7..], [(SettledHeader, "Settled"), (Settled, "s3"), (Settled, "s2"), (Settled, "s1")]);
        assert!(rows[7].open);

        let folds = Folds { closed_projects: [a.id].into(), open_settled: [a.id].into() };
        let rows = sidebar(&projects, &threads, None, &[], &folds, "");
        assert_eq!(shape(&rows)[3..], [(Project, "B"), (Project, "A")]);
        assert!(!rows[4].open);
    }

    #[test]
    fn no_working_section_when_nothing_works() {
        let a = project("A", 1);
        let rows = sidebar(&[a.clone()], &[thread(&a, "t", 1, ThreadState::Active, false)], None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(SideKind::Project, "A"), (SideKind::Thread, "t")]);
        assert!(sidebar(&[], &[], None, &[], &Folds::default(), "").is_empty());
        // A thread whose project is gone isn't shown.
        let stray = thread(&project("gone", 1), "x", 1, ThreadState::Active, false);
        assert_eq!(shape(&sidebar(&[a], &[stray], None, &[], &Folds::default(), "")), [(SideKind::Project, "A")]);
    }

    #[test]
    fn a_task_is_no_row_and_counts_through_its_parent() {
        let work = Profile { id: Id::new(), name: "Work".into(), activity: None };
        let a = project("A", 1);
        // The parent works and waits for the user while its task does (task 1).
        let parent = thread(&a, "parent", 2, ThreadState::Working, true);
        let as_task = |title: &str, state: ThreadState| {
            let mut view = thread(&a, title, 3, state, state == ThreadState::Working);
            view.thread.task = Some(crate::model::TaskLink { parent: parent.thread.id, title: title.into(), item: None, ended: None, told: false });
            view
        };
        let threads = [parent.clone(), as_task("asks", ThreadState::Working), as_task("rests", ThreadState::Active), as_task("done", ThreadState::Settled)];
        assert!(threads[1].is_task() && !parent.is_task());
        use SideKind::*;
        let rows = sidebar(&[a.clone()], &threads, None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(WorkingHeader, "Working"), (Working, "parent"), (Project, "A")]);
        assert_eq!(rows[0].count, 1);
        // Nor does a filter find it.
        assert_eq!(shape(&sidebar(&[a.clone()], &threads, None, &[], &Folds::default(), "asks")), []);
        // Only the parent waits.
        assert_eq!(waiting_by_profile(&[a.clone()], &threads, &[work.clone()]), [(work.id, 1)].into());
        // Quitting stops the one thread the user sees.
        assert_eq!(quit_question(&threads, &[]), "A thread is still working. Quitting stops it; you can continue it later.");
        // A Scratch holding only a task stays hidden.
        let scratch = crate::model::Project { scratch: true, ..project("Scratch", 5) };
        let mut chat = as_task("in scratch", ThreadState::Active);
        chat.thread.project = scratch.id;
        assert_eq!(shape(&sidebar(&[a, scratch], &[chat], None, &[], &Folds::default(), "")), [(Project, "A")]);
    }

    fn machine(name: &str, id: Id) -> MachineView {
        MachineView {
            name: name.into(),
            id: Some(id),
            connected: true,
            since: 0,
            reason: None,
            jobs_running: 0,
            ssh: "pc".into(),
            data: None,
            linked: true,
            refused: false,
            lingering: None,
            calls_running: 0,
            other_id_answered: false,
            show_me: String::new(),
        }
    }

    #[test]
    fn the_sidebar_names_a_projects_machine() {
        let pc = Id::new();
        let here = project("Here", 1);
        let render = Project { machine: pc, ..project("render", 2) };
        let threads = [thread(&render, "train", 3, ThreadState::Working, false), thread(&here, "t", 1, ThreadState::Working, false)];
        let rows = sidebar(&[here, render], &threads, None, &[machine("PC", pc), machine("Lab", Id::new())], &Folds::default(), "");
        let named: Vec<(SideKind, &str, &str)> = rows.iter().map(|row| (row.kind, row.title.as_str(), row.machine.as_str())).collect();
        let (header, working, project) = (SideKind::WorkingHeader, SideKind::Working, SideKind::Project);
        assert_eq!(
            named,
            [(header, "Working", ""), (working, "train", "PC"), (working, "t", ""), (project, "render", "PC"), (project, "Here", "")]
        );
        assert!(rows.iter().all(|row| !row.away));
    }

    #[test]
    fn a_disconnected_machines_projects_are_marked() {
        let (pc, lab, idle, box_) = (Id::new(), Id::new(), Id::new(), Id::new());
        let on = |title: &str, machine: Id| Project { machine, ..project(title, 1) };
        let projects = [on("render", pc), on("weights", lab), on("notes", idle), on("boxed", box_), on("dialing", Id::new())];
        let away = |machine: MachineView| {
            let rows = sidebar(&projects, &[], None, &[machine], &Folds::default(), "");
            rows.iter().filter(|row| row.away).map(|row| row.title.clone()).collect::<Vec<_>>()
        };
        // Linked and not connected: a try failed.
        let lost = MachineView { connected: false, reason: Some("PC closed the connection before saying hello.".into()), ..machine("PC", pc) };
        assert_eq!(away(lost), ["render"]);
        // Refused: nothing is tried until asked.
        let refused = MachineView { connected: false, refused: true, reason: Some("Lab answers as another computer.".into()), ..machine("Lab", lab) };
        assert_eq!(away(refused), ["weights"]);
        // Not linked: Kapelle doesn't know, and says nothing.
        let unlinked = MachineView { connected: false, linked: false, reason: Some("gone".into()), ..machine("Idle", idle) };
        assert!(away(unlinked).is_empty());
        // Connected.
        assert!(away(machine("Box", box_)).is_empty());
        // Linked, on its first try: connecting, not disconnected.
        assert!(away(MachineView { connected: false, ..machine("PC", pc) }).is_empty());
    }

    #[test]
    fn a_project_whose_machine_isnt_in_the_settings_is_on_an_unknown_one() {
        // Gone from the settings, or there without an id: no machine has the project's.
        let (here, gone) = (Id::new(), Id::new());
        let local = Project { machine: here, ..project("Here", 1) };
        let lost = Project { machine: gone, ..project("render", 2) };
        let threads = [thread(&lost, "train", 3, ThreadState::Working, false)];
        let no_id = MachineView { id: None, ..machine("PC", gone) };
        let rows = sidebar(&[local.clone(), lost.clone()], &threads, Some(here), &[no_id], &Folds::default(), "");
        let shown: Vec<(&str, &str, bool, bool)> = rows.iter().map(|row| (row.title.as_str(), row.machine.as_str(), row.away, row.unknown_machine)).collect();
        assert_eq!(
            shown,
            [("Working", "", false, false), ("train", UNKNOWN_MACHINE, true, true), ("render", UNKNOWN_MACHINE, true, true), ("Here", "", false, false)]
        );
        // Until this computer is known, a project on none of the machines is taken to be here.
        let rows = sidebar(&[local, lost], &threads, None, &[], &Folds::default(), "");
        assert!(rows.iter().all(|row| row.machine.is_empty() && !row.away && !row.unknown_machine));
    }

    #[test]
    fn a_thread_with_only_pc_jobs_says_running_on_pc() {
        let pc = Id::new();
        let render = Project { machine: pc, ..project("render", 2) };
        let here = project("Here", 1);
        let working = |project: &Project, title: &str, jobs: u32, turn: bool, needs_user: bool| ThreadView {
            jobs_running: jobs,
            turn_running: turn,
            ..thread(project, title, 1, ThreadState::Working, needs_user)
        };
        let threads = [
            working(&render, "jobs only", 2, false, false),
            working(&render, "jobs and a turn", 1, true, false),
            working(&render, "jobs and a question", 1, false, true),
            working(&render, "a turn", 0, true, false),
            working(&here, "here", 0, true, false),
        ];
        let rows = sidebar(&[render, here], &threads, None, &[machine("PC", pc)], &Folds::default(), "");
        let mut details: Vec<(&str, &str)> =
            rows.iter().filter(|row| row.kind == SideKind::Working).map(|row| (row.title.as_str(), row.detail.as_str())).collect();
        details.sort();
        assert_eq!(
            details,
            [("a turn", ""), ("here", ""), ("jobs and a question", ""), ("jobs and a turn", ""), ("jobs only", "running on PC")]
        );
    }

    #[test]
    fn quit_question_names_pc_commands() {
        let (pc, lab) = (Id::new(), Id::new());
        let render = Project { machine: pc, ..project("render", 2) };
        let working = |title: &str, jobs: u32, turn: bool, needs_user: bool| ThreadView {
            jobs_running: jobs,
            turn_running: turn,
            ..thread(&render, title, 1, ThreadState::Working, needs_user)
        };
        let (jobs_only, turn, asking) = (working("jobs only", 3, false, false), working("a turn", 0, true, false), working("a question", 1, false, true));
        let resting = thread(&render, "done", 1, ThreadState::Active, false);
        // PC's three: two jobs, and a command a turn waits for.
        let (on_pc, on_lab) = (MachineView { jobs_running: 2, calls_running: 1, ..machine("PC", pc) }, MachineView { jobs_running: 1, ..machine("Lab", lab) });
        let machines = [on_pc.clone(), machine("Idle", Id::new()), on_lab.clone()];
        let after = " Their threads are told when they end, once Kapelle runs again.";
        assert_eq!(
            quit_question(&[jobs_only.clone(), turn.clone(), resting.clone()], &machines),
            format!("A thread is still working. Quitting stops it; you can continue it later. 3 commands keep running on PC, 1 on Lab.{after}")
        );
        // Only jobs on a PC: nothing is stopped.
        assert_eq!(quit_question(&[jobs_only.clone(), resting.clone()], &machines[..2]), format!("3 commands keep running on PC.{after}"));
        assert_eq!(quit_question(std::slice::from_ref(&jobs_only), &[on_lab.clone(), on_pc]), format!("1 command keeps running on Lab, 3 on PC.{after}"));
        // A thread asking the user, jobs or not, is stopped; as are several.
        assert_eq!(
            quit_question(&[asking, turn, jobs_only.clone()], &[machine("PC", pc)]),
            "2 threads are still working. Quitting stops them; you can continue them later."
        );
        // Nothing to lose: no question.
        assert_eq!(quit_question(&[resting], &[machine("PC", pc)]), "");
        assert_eq!(quit_question(&[], &[]), "");
    }

    #[test]
    fn stop_question_says_what_works_and_who_uses_this_computer() {
        let here = project("here", 2);
        let turn = |title: &str| ThreadView { turn_running: true, ..thread(&here, title, 1, ThreadState::Working, false) };
        let resting = thread(&here, "done", 1, ThreadState::Active, false);
        let paired = |name: &str, connected: u32| crate::protocol::PairedView {
            name: name.into(),
            key: name.into(),
            computer: true,
            connected,
            paired: 0,
            may: crate::config::Allows::default(),
            allows: None,
            direct: Vec::new(),
            relay: None,
            host: false,
            machine: None,
            said: None,
        };
        let (pc, pixel, away) = (paired("PC", 1), paired("Pixel", 2), paired("Laptop", 0));
        assert_eq!(stop_question(&[turn("a"), resting.clone()], &[pc.clone(), away.clone()]), "1 thread is working and PC uses this computer.");
        assert_eq!(stop_question(&[turn("a"), turn("b")], &[pc.clone(), pixel.clone()]), "2 threads are working and PC and Pixel use this computer.");
        assert_eq!(stop_question(std::slice::from_ref(&resting), &[pixel]), "Pixel uses this computer.");
        assert_eq!(stop_question(&[turn("a")], std::slice::from_ref(&away)), "1 thread is working.");
        assert_eq!(stop_question(&[resting], &[away]), "Nothing is working here.");
    }

    #[test]
    fn an_empty_scratch_project_is_not_shown() {
        let a = project("A", 1);
        let scratch = Project { scratch: true, ..project("Scratch", 5) };
        let rows = sidebar(&[a.clone(), scratch], &[thread(&a, "t", 1, ThreadState::Active, false)], None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(SideKind::Project, "A"), (SideKind::Thread, "t")]);
    }

    #[test]
    fn the_scratch_project_row_says_so() {
        let a = project("A", 1);
        let scratch = Project { scratch: true, ..project("Scratch", 5) };
        let threads = [thread(&scratch, "tv", 5, ThreadState::Active, false), thread(&a, "t", 1, ThreadState::Active, false)];
        let rows = sidebar(&[a, scratch], &threads, None, &[], &Folds::default(), "");
        let flags: Vec<(&str, bool)> = rows.iter().map(|row| (row.title.as_str(), row.scratch)).collect();
        // A scratch chat says so too (its menu moves it between profiles).
        assert_eq!(flags, [("Scratch", true), ("tv", true), ("A", false), ("t", false)]);
    }

    #[test]
    fn folds_are_kept_as_json() {
        let folds = Folds { closed_projects: [Id::new()].into(), open_settled: [Id::new()].into() };
        let text = serde_json::to_string(&folds).unwrap();
        assert!(text.contains("closedProjects"));
        assert_eq!(serde_json::from_str::<Folds>(&text).unwrap(), folds);
        assert_eq!(serde_json::from_str::<Folds>("{}").unwrap(), Folds::default());
    }
}
