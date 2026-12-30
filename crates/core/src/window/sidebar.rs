//! The sidebar's rows: the projects and threads of the profile shown, in their order.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::computers::{ComputerState, Reach, ShownProject};
use crate::model::{Id, Project, ThreadState, Ts};
use crate::profiles::{Profile, resolve};
use crate::protocol::{MachineView, Place, ThreadView, UNKNOWN_MACHINE, UNKNOWN_MACHINE_PROBLEM, machine_away, place};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideKind {
    WorkingHeader,
    /// A working thread, in the section on top.
    Working,
    /// A computer's section begins: this one's, or a paired one's.
    Computer,
    Project,
    /// An active thread under its project.
    Thread,
    SettledHeader,
    Settled,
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
    /// or unknown. Any row but a header: the computer whose section it is in
    /// can't be reached.
    pub away: bool,
    /// Why it is `away`; empty when it isn't.
    pub reason: String,
    /// Project and Working: the project's machine isn't in the settings
    /// (`Place::Unknown`); `machine` is `UNKNOWN_MACHINE`.
    pub unknown_machine: bool,
    /// Working: what it does, when it isn't the agent: `running on {name}`
    /// for a thread whose only work is its jobs on that machine.
    pub detail: String,
    /// A thread the filter found by what was said in it: a line of that.
    pub found: String,
    /// The paired computer whose section it is in, by key; `None`: this one.
    pub computer: Option<String>,
    /// That computer's name; empty for this one.
    pub computer_name: String,
    /// Computer: whether that computer can be reached; `None` for this one.
    pub reach: Option<Reach>,
    /// Project and Computer: a line parts it from what is above.
    pub divided: bool,
}

impl SideRow {
    /// Project: "files on PC" when its folder is on another computer than its agent.
    pub fn mark(&self) -> String {
        if self.machine.is_empty() { String::new() } else { format!("files on {}", self.machine) }
    }

    /// Working: what is under the thread's title: its computer when it is another, its project,
    /// and what it does.
    pub fn second_line(&self) -> String {
        [&self.computer_name, &self.project_title, &self.detail].into_iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join(" · ")
    }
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
/// holds every one of them (in any case) are listed, and those found by
/// what was said in them (`Section::said`), every group with one
/// open whatever is folded, and projects without one left out.
///
/// Tasks have no rows: each is shown in its parent, which works and waits
/// for the user while it does.
pub fn sidebar(projects: &[Project], threads: &[ThreadView], here: Option<Id>, machines: &[MachineView], folds: &Folds, filter: &str) -> Vec<SideRow> {
    let (working, projects) = section_rows(Section { projects, threads, here, machines, said: &HashMap::new() }, folds, filter);
    let mut rows = working_rows(working);
    rows.extend(projects);
    divide(rows)
}

/// The projects and threads of one computer, for its part of the sidebar: `sidebar`'s arguments.
#[derive(Clone, Copy)]
pub struct Section<'a> {
    pub projects: &'a [Project],
    pub threads: &'a [ThreadView],
    pub here: Option<Id>,
    pub machines: &'a [MachineView],
    /// The threads a filter finds by what was said in them, on whichever computer, and a line of
    /// that.
    pub said: &'a HashMap<Id, String>,
}

/// The sidebar's rows over several computers: what works on any of them first, then this
/// computer's projects (`here`, already of the profile shown), then a section for each of
/// `others` that has a project in `shown` listed in the profile shown (`profile`, one of
/// `profiles`). With no such section, `sidebar`'s rows; with one, each begins with its header.
///
/// A computer that can't be reached keeps its section, its rows `away`; nothing there is said to
/// work, as nobody knows. One not reached since the window opened has its projects as they were
/// last seen. A filter leaves out the sections with no match.
pub fn sections(here: Section, others: &[&ComputerState], shown: &[ShownProject], profiles: &[Profile], profile: Option<Id>, folds: &Folds, filter: &str) -> Vec<SideRow> {
    let filtering = !filter.trim().is_empty();
    let (mut working, projects) = section_rows(here, folds, filter);
    let mut rest = Vec::new();
    let mut any = false;
    for computer in others {
        let listed: Vec<&ShownProject> = shown.iter().filter(|shown| shown.computer == computer.key && resolve(profiles, shown.profile) == profile).collect();
        let projects: Vec<Project> = if computer.seen {
            computer.projects.iter().filter(|project| listed.iter().any(|shown| shown.project == project.id)).cloned().collect()
        } else {
            listed.iter().map(|shown| as_last_seen(shown)).collect()
        };
        if projects.is_empty() {
            continue;
        }
        any = true;
        let away = matches!(computer.reach, Reach::Unreachable(_));
        let mut threads: Vec<ThreadView> = computer.threads.iter().filter(|view| projects.iter().any(|project| project.id == view.thread.project)).cloned().collect();
        if away {
            for view in &mut threads {
                view.needs_user = false;
                if view.state == ThreadState::Working {
                    view.state = ThreadState::Active;
                }
            }
        }
        // Not known yet, its machines aren't said to be gone.
        let section = Section { projects: &projects, threads: &threads, here: computer.here, machines: &computer.machines, said: here.said };
        let (theirs, mut rows) = section_rows(section, folds, filter);
        let mark = |row: &mut SideRow| {
            row.computer = Some(computer.key.clone());
            row.computer_name = computer.name.clone();
            if away {
                row.away = true;
                row.reason = computer.unreachable();
            }
        };
        working.extend(theirs.into_iter().map(|mut working| {
            mark(&mut working.row);
            working
        }));
        if filtering && rows.is_empty() {
            continue;
        }
        rows.iter_mut().for_each(mark);
        let mut header = header(format!("computer:{}", computer.key), SideKind::Computer, "", &computer.name, 0, true);
        mark(&mut header);
        header.reach = Some(computer.reach.clone());
        rest.push(header);
        rest.append(&mut rows);
    }
    let mut rows = working_rows(working);
    if any && !(filtering && projects.is_empty()) {
        rows.push(header("computer:".into(), SideKind::Computer, "", "THIS COMPUTER", 0, true));
    }
    rows.extend(projects);
    rows.append(&mut rest);
    divide(rows)
}

/// A computer's shown project before the computer said anything.
fn as_last_seen(shown: &ShownProject) -> Project {
    Project { id: shown.project, machine: shown.project, title: shown.title.clone(), path: "".into(), created_at: 0, last_used_at: 0, color: shown.color, scratch: false, profile: None, screen: false }
}

/// A working thread's row, with what orders it among those of other sections.
struct WorkingRow {
    last_activity_at: Ts,
    row: SideRow,
}

/// "Working" and its rows: those that wait for the user first, then the newest.
fn working_rows(mut working: Vec<WorkingRow>) -> Vec<SideRow> {
    if working.is_empty() {
        return Vec::new();
    }
    working.sort_by(|a, b| (!a.row.needs_user, b.last_activity_at, &a.row.thread).cmp(&(!b.row.needs_user, a.last_activity_at, &b.row.thread)));
    let mut rows = vec![header("working".into(), SideKind::WorkingHeader, "", "Working", working.len(), true)];
    rows.extend(working.into_iter().map(|working| working.row));
    rows
}

fn header(id: String, kind: SideKind, project: &str, title: &str, count: usize, open: bool) -> SideRow {
    SideRow {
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
        reason: String::new(),
        unknown_machine: false,
        detail: String::new(),
        found: String::new(),
        computer: None,
        computer_name: String::new(),
        reach: None,
        divided: false,
    }
}

/// Which rows a line is above: each project and section but the list's first row, and a section's
/// first project, which is under its header.
fn divide(mut rows: Vec<SideRow>) -> Vec<SideRow> {
    let mut above = None;
    for row in &mut rows {
        row.divided = match row.kind {
            SideKind::Project => above.is_some_and(|above| above != SideKind::Computer),
            SideKind::Computer => above.is_some(),
            _ => false,
        };
        above = Some(row.kind);
    }
    rows
}

/// One computer's rows: its working threads, and its projects with their threads under them.
fn section_rows(section: Section, folds: &Folds, filter: &str) -> (Vec<WorkingRow>, Vec<SideRow>) {
    let Section { projects, threads, here, machines, said } = section;
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let filtering = !words.is_empty();
    // Tasks are shown in their parents, not here.
    let threads: Vec<&ThreadView> = threads
        .iter()
        .filter(|view| !view.is_task())
        .filter(|view| {
            if !filtering || said.contains_key(&view.thread.id) {
                return true;
            }
            let project = projects.iter().find(|project| project.id == view.thread.project);
            let title = view.thread.title.to_lowercase();
            let project_title = project.map(|project| project.title.to_lowercase()).unwrap_or_default();
            words.iter().all(|word| title.contains(word.as_str()) || project_title.contains(word.as_str()))
        })
        .collect();
    // The machine a project is on, if it is another: its name, why it is
    // away (empty when it isn't), and whether it is unknown.
    let machine_of = |project: &Project| match place(project.machine, here, machines) {
        Place::Here => (String::new(), String::new(), false),
        Place::On(machine) => (machine.name.clone(), if machine_away(machine) { format!("{} isn't reachable", machine.name) } else { String::new() }, false),
        Place::Unknown => (UNKNOWN_MACHINE.to_owned(), UNKNOWN_MACHINE_PROBLEM.to_owned(), true),
    };
    let thread_row = |view: &ThreadView, kind: SideKind, prefix: &str| {
        let project = projects.iter().find(|project| project.id == view.thread.project).filter(|_| kind == SideKind::Working);
        let (machine, reason, unknown_machine) = project.map(machine_of).unwrap_or_default();
        // Its jobs there are all that is going on.
        let only_jobs = view.jobs_running > 0 && !view.turn_running && !view.needs_user;
        SideRow {
            thread: view.thread.id.to_string(),
            needs_user: view.needs_user,
            failed: view.failed,
            color: project.and_then(|project| project.color).map_or(-1, i32::from),
            project_title: project.map(|project| project.title.clone()).unwrap_or_default(),
            scratch: projects.iter().any(|project| project.id == view.thread.project && project.scratch),
            detail: if only_jobs && !machine.is_empty() { format!("running on {machine}") } else { String::new() },
            machine,
            away: !reason.is_empty(),
            reason,
            unknown_machine,
            found: said.get(&view.thread.id).filter(|_| filtering).cloned().unwrap_or_default(),
            ..header(format!("{prefix}:{}", view.thread.id), kind, &view.thread.project.to_string(), &view.thread.title, 0, false)
        }
    };
    let newest_first = |list: &mut Vec<&ThreadView>| {
        list.sort_by_key(|view| (std::cmp::Reverse(view.thread.last_activity_at), view.thread.id));
    };
    let working: Vec<WorkingRow> = threads
        .iter()
        .filter(|view| view.state == ThreadState::Working && projects.iter().any(|project| project.id == view.thread.project))
        .map(|view| WorkingRow { last_activity_at: view.thread.last_activity_at, row: thread_row(view, SideKind::Working, "working") })
        .collect();

    let mut rows = Vec::new();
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
        let (machine, reason, unknown_machine) = machine_of(project);
        rows.push(SideRow {
            color: project.color.map_or(-1, i32::from),
            scratch: project.scratch,
            machine,
            away: !reason.is_empty(),
            reason,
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
    (working, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use crate::model::Ts;
    use crate::model::tests::thread_at;
    use crate::profiles::{in_profile, waiting_by_profile};
    use crate::protocol::Event;

    fn project(title: &str, used: Ts) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/p".into(), created_at: 0, last_used_at: used, color: Some(2), scratch: false, profile: None, screen: false }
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
        assert_eq!(rows.iter().map(|row| row.divided).collect::<Vec<_>>(), [false, false, false, true, true, false, false, false]);
        assert!(!sidebar(&[a.clone()], &[], None, &[], &Folds::default(), "")[0].divided, "nothing is above it");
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
            kapelle: None,
            jobs_here: 0,
            gone: false,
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

    fn here<'a>(projects: &'a [Project], threads: &'a [ThreadView], machines: &'a [MachineView]) -> Section<'a> {
        static NOTHING_SAID: std::sync::LazyLock<HashMap<Id, String>> = std::sync::LazyLock::new(HashMap::new);
        Section { projects, threads, here: None, machines, said: &NOTHING_SAID }
    }

    fn computer(name: &str, projects: &[Project], threads: &[ThreadView]) -> ComputerState {
        let mut state = ComputerState::new(name, &name.to_lowercase());
        state.take(&Event::RemoteHost { name: name.into(), connected: true, reason: None });
        state.take(&Event::Sidebar { projects: projects.to_vec(), threads: threads.to_vec(), scratch: None, here: Some(Id::new()) });
        state
    }

    fn shown_of(state: &ComputerState, project: &Project, profile: Option<Id>) -> ShownProject {
        ShownProject { computer: state.key.clone(), project: project.id, profile, title: project.title.clone(), color: project.color }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        about: String,
        computers: Vec<CaseComputer>,
        #[serde(default)]
        closed: Vec<String>,
        #[serde(default)]
        open_settled: Vec<String>,
        #[serde(default)]
        filter: String,
        rows: Vec<String>,
    }

    #[derive(Deserialize)]
    struct CaseComputer {
        name: String,
        #[serde(default)]
        away: bool,
        projects: Vec<CaseProject>,
        threads: Vec<CaseThread>,
    }

    #[derive(Deserialize)]
    struct CaseProject {
        id: String,
        title: Option<String>,
        used: Ts,
        #[serde(default)]
        scratch: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CaseThread {
        id: String,
        title: Option<String>,
        project: String,
        state: ThreadState,
        at: Ts,
        #[serde(default)]
        needs_user: bool,
        #[serde(default)]
        task: bool,
    }

    /// The Android app lays its list out by itself, over objects it holds: its tests read the same
    /// cases (`SidebarTest.kt`), so that neither goes its own way.
    #[test]
    fn the_cases_shared_with_the_android_app() {
        // As an id that sorts as the name does, and back.
        let id = |name: &str| {
            let mut bytes = [0; 16];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            Id(uuid::Uuid::from_bytes(bytes))
        };
        let name = |id: &str| String::from_utf8(id.parse::<Id>().unwrap().0.as_bytes().iter().copied().take_while(|byte| *byte != 0).collect()).unwrap();
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/fixtures/sidebar.json")).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let states: Vec<ComputerState> = case
                .computers
                .iter()
                .map(|with| {
                    let projects: Vec<Project> =
                        with.projects.iter().map(|p| Project { id: id(&p.id), scratch: p.scratch, ..project(p.title.as_deref().unwrap_or(&p.id), p.used) }).collect();
                    let threads: Vec<ThreadView> = with
                        .threads
                        .iter()
                        .map(|t| {
                            let mut view = thread(&projects[0], t.title.as_deref().unwrap_or(&t.id), t.at, t.state, t.needs_user);
                            (view.thread.id, view.thread.project) = (id(&t.id), id(&t.project));
                            view.thread.task = t.task.then(|| serde_json::from_value(serde_json::json!({ "parent": Id::new(), "title": "x" })).unwrap());
                            view
                        })
                        .collect();
                    // Which of its machines a project is on is the desktop's alone to say.
                    let mut state = ComputerState { here: None, ..computer(&with.name, &projects, &threads) };
                    if with.away {
                        state.take(&Event::RemoteHost { name: with.name.clone(), connected: false, reason: None });
                    }
                    state
                })
                .collect();
            let folds = Folds { closed_projects: case.closed.iter().map(|p| id(p)).collect(), open_settled: case.open_settled.iter().map(|p| id(p)).collect() };
            let shown: Vec<ShownProject> = states[1..].iter().flat_map(|state| state.projects.iter().map(|project| shown_of(state, project, None))).collect();
            let others: Vec<&ComputerState> = states[1..].iter().collect();
            let rows = sections(here(&states[0].projects, &states[0].threads, &[]), &others, &shown, &[], None, &folds, &case.filter);
            let said: Vec<String> = rows
                .iter()
                .map(|row| {
                    let what = match row.kind {
                        SideKind::WorkingHeader => return format!("working {}", row.count),
                        SideKind::Computer => "computer".into(),
                        SideKind::Working => format!("working:{}", name(&row.thread)),
                        SideKind::Project => format!("project:{}", name(&row.project)),
                        SideKind::SettledHeader => format!("settled:{} {}", name(&row.project), row.count),
                        SideKind::Thread | SideKind::Settled => format!("thread:{}", name(&row.thread)),
                    };
                    let on = if row.computer.is_some() { &row.computer_name } else { &states[0].name };
                    format!("{on}/{what}{}", if row.away { " away" } else { "" })
                })
                .collect();
            assert_eq!(said, case.rows, "{}", case.about);
        }
    }

    #[test]
    fn this_computers_header_shows_only_beside_another() {
        let (a, gta) = (project("A", 1), project("gta 6", 2));
        let threads = [thread(&a, "t", 1, ThreadState::Active, false)];
        let (projects, pc_threads) = ([a.clone()], [thread(&gta, "Vulkan", 1, ThreadState::Active, false)]);
        let alone = sections(here(&projects, &threads, &[]), &[], &[], &[], None, &Folds::default(), "");
        assert_eq!(alone, sidebar(&projects, &threads, None, &[], &Folds::default(), ""));
        let pc = computer("PC", std::slice::from_ref(&gta), &pc_threads);
        // Paired, with nothing shown: no section.
        assert_eq!(sections(here(&projects, &threads, &[]), &[&pc], &[], &[], None, &Folds::default(), ""), alone);
        let shown = [shown_of(&pc, &gta, None)];
        let rows = sections(here(&projects, &threads, &[]), &[&pc], &shown, &[], None, &Folds::default(), "");
        use SideKind::*;
        assert_eq!(shape(&rows), [(Computer, "THIS COMPUTER"), (Project, "A"), (Thread, "t"), (Computer, "PC"), (Project, "gta 6"), (Thread, "Vulkan")]);
        let keys: Vec<Option<&str>> = rows.iter().map(|row| row.computer.as_deref()).collect();
        assert_eq!(keys, [None, None, None, Some("pc"), Some("pc"), Some("pc")]);
        assert_eq!((rows[0].reach.clone(), rows[3].reach.clone()), (None, Some(Reach::Connected)));
        // A line parts the sections, and a section's projects from the second on.
        assert_eq!(rows.iter().map(|row| row.divided).collect::<Vec<_>>(), [false, false, false, true, false, false]);
        let ids: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids.len(), rows.len());
    }

    #[test]
    fn a_section_holds_only_its_shown_projects_in_the_profile() {
        let (p, q) = (Profile { id: Id::new(), name: "P".into(), activity: None }, Profile { id: Id::new(), name: "Q".into(), activity: None });
        // Its own profile there says nothing here.
        let (a, b) = (crate::model::Project { profile: Some(q.id), ..project("A", 1) }, project("B", 2));
        let (other, gone) = (project("never shown", 3), project("in no profile left", 4));
        let pc = computer("PC", &[a.clone(), b.clone(), other, gone.clone()], &[thread(&b, "b's", 1, ThreadState::Working, false)]);
        let shown = [shown_of(&pc, &a, Some(p.id)), shown_of(&pc, &b, Some(q.id)), shown_of(&pc, &gone, Some(Id::new()))];
        let profiles = [p.clone(), q.clone()];
        let rows = |profile: Id| sections(here(&[], &[], &[]), &[&pc], &shown, &profiles, Some(profile), &Folds::default(), "");
        use SideKind::*;
        // One whose profile was removed is in the first, as any project.
        assert_eq!(shape(&rows(p.id)), [(Computer, "THIS COMPUTER"), (Computer, "PC"), (Project, "in no profile left"), (Project, "A")]);
        assert_eq!(shape(&rows(q.id)), [(WorkingHeader, "Working"), (Working, "b's"), (Computer, "THIS COMPUTER"), (Computer, "PC"), (Project, "B")]);
    }

    #[test]
    fn working_lists_every_section_naming_the_computer() {
        let (a, gta) = (project("A", 1), project("gta 6", 2));
        let threads = [thread(&a, "older here", 1, ThreadState::Working, false), thread(&a, "newer here", 5, ThreadState::Working, false)];
        let pc = computer("PC", std::slice::from_ref(&gta), &[thread(&gta, "Vulkan", 3, ThreadState::Working, false), thread(&gta, "asks", 0, ThreadState::Working, true)]);
        let shown = [shown_of(&pc, &gta, None)];
        let rows = sections(here(std::slice::from_ref(&a), &threads, &[]), &[&pc], &shown, &[], None, &Folds::default(), "");
        assert_eq!((rows[0].kind, rows[0].count), (SideKind::WorkingHeader, 4));
        let under: Vec<(&str, String)> = rows.iter().filter(|row| row.kind == SideKind::Working).map(|row| (row.title.as_str(), row.second_line())).collect();
        assert_eq!(under, [("asks", "PC · gta 6".to_owned()), ("newer here", "A".into()), ("Vulkan", "PC · gta 6".into()), ("older here", "A".into())]);
    }

    #[test]
    fn an_unreachable_section_greys_its_projects() {
        let gta = project("gta 6", 2);
        let mut pc = computer("PC", std::slice::from_ref(&gta), &[thread(&gta, "Vulkan", 3, ThreadState::Working, false)]);
        pc.take(&Event::RemoteHost { name: "PC".into(), connected: false, reason: Some("no route".into()) });
        let shown = [shown_of(&pc, &gta, None)];
        let rows = sections(here(&[], &[], &[]), &[&pc], &shown, &[], None, &Folds::default(), "");
        use SideKind::*;
        // What works there isn't known: its thread is under its project.
        assert_eq!(shape(&rows), [(Computer, "THIS COMPUTER"), (Computer, "PC"), (Project, "gta 6"), (Thread, "Vulkan")]);
        assert_eq!(rows[1].reach, Some(Reach::Unreachable("no route".into())));
        assert!(rows[2].away && rows[3].away && !rows[0].away);
        assert_eq!(rows[2].reason, "PC isn't reachable");
        // Never reached since the window opened: the projects as they were last seen.
        let mut unseen = ComputerState::new("PC", "pc");
        unseen.take(&Event::RemoteHost { name: "PC".into(), connected: false, reason: None });
        let rows = sections(here(&[], &[], &[]), &[&unseen], &shown, &[], None, &Folds::default(), "");
        assert_eq!(shape(&rows), [(Computer, "THIS COMPUTER"), (Computer, "PC"), (Project, "gta 6")]);
        assert_eq!((rows[2].away, rows[2].color, rows[2].reason.as_str()), (true, 2, "PC isn't reachable"));
    }

    #[test]
    fn a_project_gone_from_its_computer_isnt_listed() {
        let (gta, gone) = (project("gta 6", 2), project("gone", 1));
        let pc = computer("PC", std::slice::from_ref(&gta), &[]);
        let list = |shown: &[ShownProject]| sections(here(&[], &[], &[]), &[&pc], shown, &[], None, &Folds::default(), "");
        assert_eq!(list(&[shown_of(&pc, &gta, None), shown_of(&pc, &gone, None)]).len(), 3);
        assert!(list(&[shown_of(&pc, &gone, None)]).is_empty());
    }

    #[test]
    fn a_filter_leaves_out_the_sections_without_a_match() {
        let (a, gta) = (project("A", 1), project("gta 6", 2));
        let threads = [thread(&a, "t", 1, ThreadState::Active, false)];
        let pc = computer("PC", std::slice::from_ref(&gta), &[thread(&gta, "Vulkan", 3, ThreadState::Active, false)]);
        let shown = [shown_of(&pc, &gta, None)];
        let list = |filter: &str| sections(here(std::slice::from_ref(&a), &threads, &[]), &[&pc], &shown, &[], None, &Folds::default(), filter);
        use SideKind::*;
        assert_eq!(shape(&list("vulkan")), [(Computer, "PC"), (Project, "gta 6"), (Thread, "Vulkan")]);
        assert_eq!(shape(&list("t")), [(Computer, "THIS COMPUTER"), (Project, "A"), (Thread, "t"), (Computer, "PC"), (Project, "gta 6"), (Thread, "Vulkan")]);
        assert!(list("nothing like it").is_empty());
    }

    #[test]
    fn what_was_said_in_a_thread_finds_it_too() {
        let (a, b) = (project("A", 2), project("B", 1));
        let (settled, titled, neither) = (thread(&a, "Beds", 1, ThreadState::Settled, false), thread(&b, "Plum jam", 2, ThreadState::Working, false), thread(&b, "Hedge", 3, ThreadState::Active, false));
        let gta = project("gta 6", 3);
        let there = thread(&gta, "Vulkan", 4, ThreadState::Active, false);
        let pc = computer("PC", std::slice::from_ref(&gta), std::slice::from_ref(&there));
        let shown = [shown_of(&pc, &gta, None)];
        let said: HashMap<Id, String> = [(&settled, "…the plum tree"), (&titled, "plum, sugar"), (&there, "a plum in 3D")].map(|(view, line)| (view.thread.id, line.to_string())).into();
        let (projects, threads) = ([a.clone(), b.clone()], [settled, titled, neither]);
        // Folds that would hide them are ignored, as for a title.
        let folds = Folds { closed_projects: [a.id].into(), open_settled: Default::default() };
        let list = |filter: &str| sections(Section { said: &said, ..here(&projects, &threads, &[]) }, &[&pc], &shown, &[], None, &folds, filter);
        use SideKind::*;
        let rows = list("plum");
        let listed: Vec<(SideKind, &str, &str)> = rows.iter().map(|row| (row.kind, row.title.as_str(), row.found.as_str())).collect();
        assert_eq!(
            listed,
            [
                (WorkingHeader, "Working", ""),
                (Working, "Plum jam", "plum, sugar"),
                (Computer, "THIS COMPUTER", ""),
                (Project, "A", ""),
                (SettledHeader, "Settled", ""),
                (Settled, "Beds", "…the plum tree"),
                (Project, "B", ""),
                (Computer, "PC", ""),
                (Project, "gta 6", ""),
                (Thread, "Vulkan", "a plum in 3D"),
            ]
        );
        // With no filter it counts for nothing.
        assert!(list("").iter().all(|row| row.found.is_empty()));
        assert_eq!(list(" "), sections(here(&projects, &threads, &[]), &[&pc], &shown, &[], None, &folds, ""));
    }

    #[test]
    fn a_project_with_its_files_elsewhere_is_marked() {
        let pc = Id::new();
        let (render, local) = (Project { machine: pc, ..project("render", 2) }, project("Here", 1));
        let machines = [machine("PC", pc)];
        let rows = sections(here(&[render, local], &[], &machines), &[], &[], &[], None, &Folds::default(), "");
        assert_eq!(rows.iter().map(SideRow::mark).collect::<Vec<_>>(), ["files on PC", ""]);
    }
}
