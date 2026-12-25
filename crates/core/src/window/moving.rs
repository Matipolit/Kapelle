//! Moving a project, as the window does it: its folder alone, or its agent with every thread, from
//! one computer to another. The window holds a connection to each; here is what it sends them, one
//! step at a time, from what they answer. Nothing here waits or sends: `take` is given each
//! computer's events and gives back commands, each with whose it is.
//!
//! A thread is on one computer or the other: it is given in parts, and removed where it was only
//! once the other has it whole (`service::moving`). A move cut anywhere is finished by asking for
//! it again: the project is found where it was made, a thread that arrived is known there.

use std::collections::{HashMap, HashSet};

use super::computers::Origin;
use crate::model::{Id, Project, ThreadState};
use crate::protocol::{Command, Event, ThreadView};

/// Where a project is to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub project: Project,
    /// The computer its agent runs on now, and the one it is to.
    pub from: Origin,
    pub to: Origin,
    /// What the user calls the computer it is to run on: "PC", "this computer".
    pub to_name: String,
    /// What the other of the two that isn't this computer is called.
    pub other_name: String,
    /// The machine its folder is on, by the name `to` has for it, and its id; `None`: `to` itself.
    pub machine: Option<(String, Id)>,
    /// The folder, as its computer has it.
    pub path: String,
    /// The profile it is listed in here, if it comes here.
    pub profile: Option<Id>,
}

impl Wanted {
    /// Whether its threads move with it: its agent goes to another computer.
    pub fn moves_threads(&self) -> bool {
        self.from != self.to
    }
}

/// What a computer has, as it last said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub projects: Vec<Project>,
    pub threads: Vec<ThreadView>,
    /// Its own id, as its projects have it.
    pub here: Option<Id>,
}

/// How a move is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum MoveState {
    Going { total: usize, done: usize },
    Done,
    /// Why it ended before it was done, for the user.
    Failed(String),
}

/// What is waited for.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// The folder's change.
    Placing,
    /// The project, on the computer its agent goes to.
    Adding,
    /// A part of a thread, from the computer it leaves.
    Giving { thread: Id, part: u32, digest: String },
    /// That the part was taken.
    Taking { thread: Id, part: u32, digest: String },
    /// That a thread the other computer has is gone from the one it left.
    Removing { thread: Id },
    /// That the project is.
    Closing,
    Over,
}

/// How long a computer that is connected has to answer a step: a part of 4 MiB over a slow relay
/// takes a while; a thread whose title is being written waits for that.
pub const STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(180);

pub struct Moving {
    pub wanted: Wanted,
    from: Seen,
    to: Seen,
    step: Step,
    state: MoveState,
    /// The threads that are there now.
    moved: HashSet<Id>,
    /// The project on the computer it goes to, once it has it.
    target: Option<Id>,
    /// Which step it is at, among those of every move: what times one can't take another for it.
    steps: u64,
}

static STEPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

type Commands = Vec<(Origin, Command)>;

impl Moving {
    /// Begins: `from` and `to` as the two computers last said they are.
    pub fn begin(wanted: Wanted, from: Seen, to: Seen) -> (Moving, Commands) {
        let mut moving = Moving { wanted, from, to, step: Step::Over, state: MoveState::Going { total: 0, done: 0 }, moved: HashSet::new(), target: None, steps: 0 };
        moving.count();
        let Wanted { to, machine, path, profile, project, .. } = moving.wanted.clone();
        if !moving.wanted.moves_threads() {
            moving.go(Step::Placing);
            return (moving, vec![(to, Command::SetProjectPlace { project: project.id, machine: machine.map(|(name, _)| name), path: path.into() })]);
        }
        // Made already by a move that was cut, or by the user.
        if moving.find_target() {
            let commands = moving.next_thread();
            return (moving, commands);
        }
        moving.go(Step::Adding);
        let machine = machine.map(|(name, _)| name);
        // One whose agent is on a paired computer opens its programs on an invisible screen there.
        let screen = to != Origin::Here;
        (moving, vec![(to, Command::AddProject { path: path.into(), profile, machine, screen })])
    }

    pub fn state(&self) -> &MoveState {
        &self.state
    }

    /// The project on the computer it goes to, once that has it; the same as before when only its
    /// folder moves.
    pub fn target(&self) -> Option<&Project> {
        self.to.projects.iter().find(|project| Some(project.id) == self.target)
    }

    /// Whether `thread` has gone to the other computer.
    pub fn has_moved(&self, thread: Id) -> bool {
        self.moved.contains(&thread)
    }

    /// Which step it is at: a number no other step has, of this move or another.
    pub fn step(&self) -> u64 {
        self.steps
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.steps = STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    }

    /// Ends it for a reason of the window's: a step took too long, a computer is no longer paired.
    pub fn give_up(&mut self, why: &str) -> Commands {
        if self.going() { self.fail(why) } else { Vec::new() }
    }

    fn going(&self) -> bool {
        matches!(self.state, MoveState::Going { .. })
    }

    /// Something the computer `origin` said: what to send for it.
    pub fn take(&mut self, origin: &Origin, event: &Event) -> Commands {
        let (from, to) = (*origin == self.wanted.from, *origin == self.wanted.to);
        if !self.going() || !from && !to {
            return Vec::new();
        }
        match event {
            Event::Sidebar { projects, threads, here, .. } => {
                let seen = Seen { projects: projects.clone(), threads: threads.clone(), here: *here };
                if from {
                    self.from = seen.clone();
                }
                if to {
                    self.to = seen;
                }
                self.count();
                match self.step.clone() {
                    Step::Adding if to && self.find_target() => {
                        let mut commands = self.dressed();
                        commands.extend(self.next_thread());
                        commands
                    }
                    Step::Removing { thread } if from && !self.from.threads.iter().any(|view| view.thread.id == thread) => {
                        self.moved.insert(thread);
                        self.count();
                        self.next_thread()
                    }
                    Step::Closing if from => {
                        if !self.from.projects.iter().any(|project| project.id == self.wanted.project.id) {
                            self.go(Step::Over);
                            self.state = MoveState::Done;
                            Vec::new()
                        } else if self.left().is_empty() {
                            Vec::new()
                        } else {
                            // One began there meanwhile.
                            self.next_thread()
                        }
                    }
                    _ => Vec::new(),
                }
            }
            Event::Problem { message } if to && self.step == Step::Adding => self.fail(message),
            Event::Problem { message } if from && matches!(self.step, Step::Removing { .. }) => self.fail(message),
            Event::ProjectPlaced { project, problem } if to && self.step == Step::Placing && *project == self.wanted.project.id => match problem {
                Some(problem) => self.fail(problem),
                None => {
                    self.go(Step::Over);
                    self.state = MoveState::Done;
                    Vec::new()
                }
            },
            Event::ThreadExported { thread: given, part, problem } if from => match self.step.clone() {
                Step::Giving { thread, part: wanted, digest } if thread == *given => match (part, problem) {
                    (Some(part), _) if part.part == wanted => {
                        let digest = if wanted == 0 { part.digest.clone() } else { digest };
                        self.go(Step::Taking { thread, part: wanted, digest });
                        let project = self.target.unwrap_or(self.wanted.project.id);
                        vec![(self.wanted.to.clone(), Command::ImportThread { project, thread, part: part.clone() })]
                    }
                    (Some(_), _) => Vec::new(),
                    (None, problem) => self.fail(problem.as_deref().unwrap_or("The thread wasn't given.")),
                },
                _ => Vec::new(),
            },
            Event::ThreadImported { thread: taken, part, done, problem } if to => match self.step.clone() {
                Step::Taking { thread, part: wanted, digest } if thread == *taken && *part == wanted => match (problem, done) {
                    (Some(problem), _) => self.fail(problem),
                    (None, false) => {
                        self.go(Step::Giving { thread, part: wanted + 1, digest });
                        vec![(self.wanted.from.clone(), Command::ExportThread { thread, part: wanted + 1 })]
                    }
                    (None, true) => {
                        self.go(Step::Removing { thread });
                        let mut commands = vec![(self.wanted.from.clone(), Command::ThreadMoved { thread, digest })];
                        // Gone already (its project was removed there): nothing more is said of it.
                        if !self.from.threads.iter().any(|view| view.thread.id == thread) {
                            self.moved.insert(thread);
                            self.count();
                            commands.extend(self.next_thread());
                        }
                        commands
                    }
                },
                _ => Vec::new(),
            },
            // Also one connected anew: what the connection before it carried is lost.
            Event::RemoteHost { .. } => self.fail(&format!("{} went away.", self.wanted.other_name)),
            Event::Service { connected: false, .. } | Event::Stopping { .. } if *origin == Origin::Here => self.fail("Kapelle stopped running on this computer."),
            _ => Vec::new(),
        }
    }

    /// The threads left where they were, oldest first; tasks go with theirs.
    fn left(&self) -> Vec<Id> {
        let mut left: Vec<&ThreadView> = self.from.threads.iter().filter(|view| view.thread.project == self.wanted.project.id && !view.is_task() && !self.moved.contains(&view.thread.id)).collect();
        left.sort_by_key(|view| (view.thread.created_at, view.thread.id));
        left.into_iter().map(|view| view.thread.id).collect()
    }

    fn count(&mut self) {
        if self.going() {
            let left = if self.wanted.moves_threads() { self.left().len() } else { 0 };
            self.state = MoveState::Going { total: self.moved.len() + left, done: self.moved.len() };
        }
    }

    /// Whether the computer it goes to has the project now.
    fn find_target(&mut self) -> bool {
        let (there, to) = (std::path::Path::new(&self.wanted.path), &self.to);
        // On that computer itself, or on the one its folder is on: the same path on another is
        // another folder.
        let Some(machine) = self.wanted.machine.as_ref().map(|(_, id)| *id).or(to.here) else { return false };
        let found = to.projects.iter().find(|project| !project.scratch && project.path == there && project.machine == machine);
        self.target = found.map(|project| project.id);
        self.target.is_some()
    }

    /// The project just made there gets the title and colour it had.
    fn dressed(&self) -> Commands {
        let Some(made) = self.target() else { return Vec::new() };
        let (project, was, to) = (made.id, &self.wanted.project, &self.wanted.to);
        let mut commands = Vec::new();
        if made.title != was.title {
            commands.push((to.clone(), Command::RenameProject { project, title: was.title.clone() }));
        }
        if let Some(color) = was.color.filter(|color| made.color != Some(*color)) {
            commands.push((to.clone(), Command::SetProjectColor { project, color }));
        }
        commands
    }

    /// Asks for the next thread; with none left, the project goes from where it was.
    fn next_thread(&mut self) -> Commands {
        let from = self.wanted.from.clone();
        match self.left().first() {
            Some(&thread) => {
                self.go(Step::Giving { thread, part: 0, digest: String::new() });
                vec![(from, Command::ExportThread { thread, part: 0 })]
            }
            None if !self.from.projects.iter().any(|project| project.id == self.wanted.project.id) => {
                self.go(Step::Over);
                self.state = MoveState::Done;
                Vec::new()
            }
            None => {
                self.go(Step::Closing);
                vec![(from, Command::ProjectMoved { project: self.wanted.project.id })]
            }
        }
    }

    /// The move ends here: what moved stays moved, and the thread on its way stays where it was.
    fn fail(&mut self, why: &str) -> Commands {
        let (total, done) = match self.state {
            MoveState::Going { total, done } => (total, done),
            _ => (0, 0),
        };
        let mut said = why.trim_end().to_string();
        if !said.ends_with(['.', '!', '?']) {
            said.push('.');
        }
        if self.wanted.moves_threads() && done > 0 {
            said.push_str(&format!(" {done} of {total} threads moved; use “Where it runs…” again to move the rest."));
        }
        self.state = MoveState::Failed(said);
        let step = self.step.clone();
        self.go(Step::Over);
        match step {
            Step::Giving { thread, .. } | Step::Taking { thread, .. } => vec![(self.wanted.from.clone(), Command::KeepThread { thread })],
            _ => Vec::new(),
        }
    }
}

/// What of a project works now, and has to end before it can move.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Busy {
    /// Its threads whose agents work or wait for the user (a task's with its parent).
    pub threads: usize,
    /// Its jobs running.
    pub jobs: u32,
    /// What stops the threads, and the jobs.
    pub stop_threads: Vec<Command>,
    pub stop_jobs: Vec<Command>,
}

pub fn busy(threads: &[ThreadView], project: Id) -> Busy {
    let ours: Vec<&ThreadView> = threads.iter().filter(|view| view.thread.project == project).collect();
    let only_jobs = |view: &ThreadView| view.jobs_running > 0 && !view.turn_running && !view.needs_user;
    let works = |view: &ThreadView| view.state == ThreadState::Working && !only_jobs(view);
    let mut busy = Busy::default();
    let mut jobs: HashMap<Id, Vec<Command>> = HashMap::new();
    for view in ours {
        let thread = view.thread.id;
        if works(view) {
            busy.threads += usize::from(!view.is_task());
            busy.stop_threads.push(Command::Stop { thread });
        }
        busy.jobs += view.jobs_running;
        for job in view.thread.pc_jobs.iter().filter(|job| !job.ended) {
            jobs.entry(thread).or_default().push(Command::StopJob { thread, job: job.id });
        }
    }
    for (thread, stops) in jobs {
        // Stopped first: the end of its jobs then waits for the user, and doesn't wake its agent.
        busy.stop_jobs.push(Command::Stop { thread });
        busy.stop_jobs.extend(stops);
    }
    busy
}

impl Busy {
    /// "2 threads are working: Stop them, or wait until they finish."; empty when none is.
    pub fn threads_said(&self) -> String {
        match self.threads {
            0 => String::new(),
            1 => "1 thread is working: Stop it, or wait until it finishes.".into(),
            n => format!("{n} threads are working: Stop them, or wait until they finish."),
        }
    }

    /// "3 jobs of this project are running on PC: Stop them, or wait."; empty when none is.
    pub fn jobs_said(&self, computer: &str) -> String {
        match self.jobs {
            0 => String::new(),
            1 => format!("1 job of this project is running on {computer}: Stop it, or wait."),
            n => format!("{n} jobs of this project are running on {computer}: Stop them, or wait."),
        }
    }
}

/// What a move will do, under the page's questions.
pub fn said_before(threads: usize, moves_threads: bool, to: &str) -> String {
    match (moves_threads, threads) {
        (_, 0) => String::new(),
        (true, 1) => format!("1 thread moves to {to}. It goes on with its history handed to {to}'s agent."),
        (true, n) => format!("{n} threads move to {to}. They go on with their history handed to {to}'s agent."),
        (false, 1) => "Its thread stays, and goes on in that folder with its history handed to its agent.".into(),
        (false, _) => "Its threads stay, and go on in that folder with their history handed to their agents.".into(),
    }
}

/// "Moving 14 threads to PC… 6 done".
pub fn said_during(state: &MoveState, wanted: &Wanted) -> String {
    let to = &wanted.to_name;
    match state {
        MoveState::Going { .. } if !wanted.moves_threads() => format!("Moving {}…", wanted.project.title),
        MoveState::Going { total: 0, .. } => format!("Moving {} to {to}…", wanted.project.title),
        MoveState::Going { total: 1, .. } => format!("Moving 1 thread to {to}…"),
        MoveState::Going { total, done } => format!("Moving {total} threads to {to}… {done} done"),
        MoveState::Done => String::new(),
        MoveState::Failed(why) => why.clone(),
    }
}

/// The first Kapelle that gives and takes threads whole: 0.11.0 left the secrets they were given
/// behind, and said nothing of it.
const MOVES_SINCE: (u32, u32, u32) = (0, 11, 1);

/// Why the paired computer `name`, which runs Kapelle `kapelle` (`None`: it hasn't said yet), can't
/// take part in a move; `None`: it can.
pub fn too_old(name: &str, kapelle: Option<&str>) -> Option<String> {
    let Some(kapelle) = kapelle else { return Some(format!("{name} hasn't said yet which Kapelle it runs.")) };
    let mut parts = kapelle.split(['.', '+', '-']).map(|part| part.parse::<u32>().ok());
    let mut part = || parts.next().flatten();
    let version = part().zip(part()).zip(part()).map(|((major, minor), patch)| (major, minor, patch));
    let able = kapelle == env!("CARGO_PKG_VERSION") || version.is_some_and(|version| version >= MOVES_SINCE);
    (!able).then(|| format!("{name} runs Kapelle {kapelle}; update it to move projects there."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{project, thread_at};
    use crate::model::{PcJob, TaskLink, Thread};
    use crate::protocol::ThreadPart;

    fn view(project: &Project, state: ThreadState) -> ThreadView {
        ThreadView { thread: Thread { project: project.id, ..thread_at(1) }, state, needs_user: false, failed: false, turn_running: state == ThreadState::Working, jobs_running: 0 }
    }

    fn pc() -> Origin {
        Origin::Computer("k".into())
    }

    fn sidebar(projects: &[Project], threads: &[ThreadView], here: Id) -> Event {
        Event::Sidebar { projects: projects.to_vec(), threads: threads.to_vec(), scratch: None, here: Some(here) }
    }

    /// A project here with `threads`, going to the PC, whose id is the second.
    fn going(threads: usize) -> (Moving, Commands, Id, Vec<ThreadView>) {
        let ours = Project { title: "Beds".into(), color: Some(3), ..project(None) };
        let threads: Vec<ThreadView> = (0..threads).map(|_| view(&ours, ThreadState::Active)).collect();
        let there = Id::new();
        let wanted = Wanted { project: ours.clone(), from: Origin::Here, to: pc(), to_name: "PC".into(), other_name: "PC".into(), machine: None, path: "/w/beds".into(), profile: None };
        let from = Seen { here: Some(ours.machine), projects: vec![ours], threads: threads.clone() };
        let (moving, commands) = Moving::begin(wanted, from, Seen { here: Some(there), ..Seen::default() });
        (moving, commands, there, threads)
    }

    #[test]
    fn a_move_goes_step_by_step() {
        let (mut moving, commands, there, threads) = going(1);
        assert_eq!(commands, [(pc(), Command::AddProject { path: "/w/beds".into(), profile: None, machine: None, screen: true })]);
        // Another project, or the same path on another computer of the PC's, isn't it.
        let made = Project { path: "/w/beds".into(), machine: there, title: "beds".into(), ..project(Some(0)) };
        assert_eq!(moving.take(&pc(), &sidebar(&[Project { machine: Id::new(), ..made.clone() }], &[], there)), []);
        let t = threads[0].thread.id;
        let commands = moving.take(&pc(), &sidebar(&[made.clone()], &[], there));
        assert_eq!(
            commands,
            [
                (pc(), Command::RenameProject { project: made.id, title: "Beds".into() }),
                (pc(), Command::SetProjectColor { project: made.id, color: 3 }),
                (Origin::Here, Command::ExportThread { thread: t, part: 0 }),
            ]
        );
        assert_eq!(moving.target().map(|project| project.id), Some(made.id));
        let part = |number: u32| Box::new(ThreadPart { part: number, digest: if number == 0 { "d".into() } else { String::new() }, last: number == 1, ..ThreadPart::default() });
        let given = |number: u32| Event::ThreadExported { thread: t, part: Some(part(number)), problem: None };
        let taken = |number: u32, done: bool| Event::ThreadImported { thread: t, part: number, done, problem: None };
        // Each is taken only from the computer it is asked of.
        assert_eq!(moving.take(&pc(), &given(0)), []);
        assert_eq!(moving.take(&Origin::Here, &given(0)), [(pc(), Command::ImportThread { project: made.id, thread: t, part: part(0) })]);
        assert_eq!(moving.take(&pc(), &taken(0, false)), [(Origin::Here, Command::ExportThread { thread: t, part: 1 })]);
        assert_eq!(*moving.state(), MoveState::Going { total: 1, done: 0 });
        moving.take(&Origin::Here, &given(1));
        assert_eq!(moving.take(&pc(), &taken(1, true)), [(Origin::Here, Command::ThreadMoved { thread: t, digest: "d".into() })]);
        // It has moved once it is gone from here, and the project after it: nothing is done before.
        let (ours, here) = (moving.wanted.project.clone(), moving.wanted.project.machine);
        assert_eq!(moving.take(&Origin::Here, &sidebar(&[ours.clone()], &threads, here)), []);
        assert!(!moving.has_moved(t));
        assert_eq!(moving.take(&Origin::Here, &sidebar(&[ours.clone()], &[], here)), [(Origin::Here, Command::ProjectMoved { project: ours.id })]);
        assert!(moving.has_moved(t));
        assert_eq!(*moving.state(), MoveState::Going { total: 1, done: 1 });
        // One begun there meanwhile goes too.
        let late = view(&ours, ThreadState::Active);
        assert_eq!(moving.take(&Origin::Here, &sidebar(&[ours.clone()], &[late.clone()], here)), [(Origin::Here, Command::ExportThread { thread: late.thread.id, part: 0 })]);
        let given = Event::ThreadExported { thread: late.thread.id, part: Some(part(0)), problem: None };
        moving.take(&Origin::Here, &given);
        moving.take(&pc(), &Event::ThreadImported { thread: late.thread.id, part: 0, done: true, problem: None });
        moving.take(&Origin::Here, &sidebar(&[ours], &[], here));
        assert_eq!(moving.take(&Origin::Here, &sidebar(&[], &[], here)), []);
        assert_eq!(*moving.state(), MoveState::Done);
    }

    #[test]
    fn a_removal_refused_or_lost_ends_the_move_unfinished() {
        for lost in [Event::Problem { message: "“t” went on here since it was moved".into() }, Event::RemoteHost { name: "PC".into(), connected: true, reason: None }] {
            let ours = project(None);
            let theirs = view(&ours, ThreadState::Active);
            let made = Project { path: "/w/p".into(), ..project(None) };
            let wanted = Wanted { project: ours.clone(), from: pc(), to: Origin::Here, to_name: "this computer".into(), other_name: "PC".into(), machine: None, path: "/w/p".into(), profile: None };
            let from = Seen { here: Some(ours.machine), projects: vec![ours], threads: vec![theirs.clone()] };
            let (mut moving, commands) = Moving::begin(wanted, from, Seen { here: Some(made.machine), projects: vec![made], threads: Vec::new() });
            assert_eq!(commands.len(), 1, "it is there already: {commands:?}");
            let t = theirs.thread.id;
            moving.take(&pc(), &Event::ThreadExported { thread: t, part: Some(Box::default()), problem: None });
            moving.take(&Origin::Here, &Event::ThreadImported { thread: t, part: 0, done: true, problem: None });
            moving.take(&pc(), &lost);
            assert!(matches!(moving.state(), MoveState::Failed(_)), "{lost:?}");
        }
    }

    #[test]
    fn a_thread_removed_there_meanwhile_isnt_waited_for() {
        let (mut moving, _, there, threads) = going(1);
        let made = Project { path: "/w/beds".into(), machine: there, title: "Beds".into(), ..project(Some(3)) };
        moving.take(&pc(), &sidebar(&[made], &[], there));
        let t = threads[0].thread.id;
        moving.take(&Origin::Here, &Event::ThreadExported { thread: t, part: Some(Box::default()), problem: None });
        // The user removes the project here while the PC takes the thread.
        moving.take(&Origin::Here, &sidebar(&[], &[], moving.wanted.project.machine));
        moving.take(&pc(), &Event::ThreadImported { thread: t, part: 0, done: true, problem: None });
        assert_eq!(*moving.state(), MoveState::Done);
    }

    #[test]
    fn a_folder_on_another_computer_is_that_computers() {
        // This computer has the same path on another of its computers.
        let (lab, pc_id) = (Id::new(), Id::new());
        let theirs = Project { machine: pc_id, path: "/home/me/sim".into(), ..project(None) };
        let on_lab = Project { machine: lab, path: "/home/me/sim".into(), ..project(None) };
        let wanted = Wanted { project: theirs.clone(), from: pc(), to: Origin::Here, to_name: "this computer".into(), other_name: "PC".into(), machine: Some(("PC".into(), pc_id)), path: "/home/me/sim".into(), profile: None };
        let here = Id::new();
        let (mut moving, commands) = Moving::begin(wanted, Seen { projects: vec![theirs.clone()], ..Seen::default() }, Seen { here: Some(here), projects: vec![on_lab.clone()], threads: Vec::new() });
        assert_eq!(commands, [(Origin::Here, Command::AddProject { path: "/home/me/sim".into(), profile: None, machine: Some("PC".into()), screen: false })]);
        assert_eq!(moving.target(), None);
        let made = Project { id: Id::new(), ..theirs };
        moving.take(&Origin::Here, &sidebar(&[on_lab, made.clone()], &[], here));
        assert_eq!(moving.target().map(|project| project.id), Some(made.id));
    }

    #[test]
    fn a_step_nobody_answers_can_be_given_up() {
        let (mut moving, _, there, threads) = going(1);
        let before = moving.step();
        let made = Project { path: "/w/beds".into(), machine: there, title: "Beds".into(), ..project(Some(3)) };
        moving.take(&pc(), &sidebar(&[made], &[], there));
        assert!(moving.step() > before);
        assert_eq!(moving.give_up("PC didn't answer in time"), [(Origin::Here, Command::KeepThread { thread: threads[0].thread.id })]);
        assert_eq!(*moving.state(), MoveState::Failed("PC didn't answer in time.".into()));
        assert_eq!(moving.give_up("again"), []);
    }

    #[test]
    fn a_move_that_is_cut_keeps_the_thread_on_its_way_and_says_how_far_it_came() {
        let (mut moving, _, there, threads) = going(3);
        let made = Project { path: "/w/beds".into(), machine: there, title: "Beds".into(), ..project(Some(3)) };
        moving.take(&pc(), &sidebar(&[made], &[], there));
        let give = |moving: &mut Moving, thread: Id| moving.take(&Origin::Here, &Event::ThreadExported { thread, part: Some(Box::new(ThreadPart { last: true, ..ThreadPart::default() })), problem: None });
        let mut order: Vec<Id> = threads.iter().map(|view| view.thread.id).collect();
        order.sort();
        give(&mut moving, order[0]);
        moving.take(&pc(), &Event::ThreadImported { thread: order[0], part: 0, done: true, problem: None });
        let left: Vec<ThreadView> = threads.iter().filter(|view| view.thread.id != order[0]).cloned().collect();
        moving.take(&Origin::Here, &sidebar(&[moving.wanted.project.clone()], &left, moving.wanted.project.machine));
        assert_eq!(*moving.state(), MoveState::Going { total: 3, done: 1 });
        assert_eq!(said_during(moving.state(), &moving.wanted), "Moving 3 threads to PC… 1 done");
        give(&mut moving, order[1]);
        let gone = Event::RemoteHost { name: "PC".into(), connected: false, reason: None };
        assert_eq!(moving.take(&pc(), &gone), [(Origin::Here, Command::KeepThread { thread: order[1] })]);
        assert_eq!(*moving.state(), MoveState::Failed("PC went away. 1 of 3 threads moved; use “Where it runs…” again to move the rest.".into()));
        // Over: what comes late changes nothing.
        assert_eq!(moving.take(&pc(), &Event::ThreadImported { thread: order[1], part: 0, done: true, problem: None }), []);
    }

    #[test]
    fn a_folder_alone_is_moved_by_the_agents_computer() {
        let ours = project(None);
        let wanted = Wanted { project: ours.clone(), from: Origin::Here, to: Origin::Here, to_name: "this computer".into(), other_name: "PC".into(), machine: Some(("PC".into(), Id::new())), path: "/w/clone".into(), profile: None };
        let begin = || Moving::begin(wanted.clone(), Seen::default(), Seen::default());
        let (mut moving, commands) = begin();
        assert_eq!(commands, [(Origin::Here, Command::SetProjectPlace { project: ours.id, machine: Some("PC".into()), path: "/w/clone".into() })]);
        moving.take(&Origin::Here, &Event::ProjectPlaced { project: ours.id, problem: None });
        assert_eq!(*moving.state(), MoveState::Done);
        let (mut moving, _) = begin();
        moving.take(&Origin::Here, &Event::ProjectPlaced { project: ours.id, problem: Some("/w/clone isn't there".into()) });
        assert_eq!(*moving.state(), MoveState::Failed("/w/clone isn't there.".into()));
    }

    #[test]
    fn what_is_busy_is_counted_and_stopped() {
        let (ours, theirs) = (project(None), project(None));
        let job = PcJob { id: Id::new(), label: "train".into(), command: "make".into(), started_at: 1, ended: false };
        let (working, idle) = (view(&ours, ThreadState::Working), view(&ours, ThreadState::Active));
        let mut with_job = view(&ours, ThreadState::Working);
        (with_job.turn_running, with_job.jobs_running, with_job.thread.pc_jobs) = (false, 1, vec![job.clone(), PcJob { id: Id::new(), ended: true, ..job.clone() }]);
        let mut task = view(&ours, ThreadState::Working);
        task.thread.task = Some(TaskLink { parent: working.thread.id, title: "t".into(), item: None, ended: None, told: false });
        let busy = busy(&[working.clone(), idle, with_job.clone(), task.clone(), view(&theirs, ThreadState::Working)], ours.id);
        assert_eq!((busy.threads, busy.jobs), (1, 1));
        assert_eq!(busy.stop_threads, [Command::Stop { thread: working.thread.id }, Command::Stop { thread: task.thread.id }]);
        assert_eq!(busy.stop_jobs, [Command::Stop { thread: with_job.thread.id }, Command::StopJob { thread: with_job.thread.id, job: job.id }]);
        assert_eq!(busy.threads_said(), "1 thread is working: Stop it, or wait until it finishes.");
        assert_eq!(Busy { jobs: 3, ..Busy::default() }.jobs_said("PC"), "3 jobs of this project are running on PC: Stop them, or wait.");
        assert_eq!(Busy::default().threads_said() + &Busy::default().jobs_said("PC"), "");
        assert_eq!(said_before(14, true, "PC"), "14 threads move to PC. They go on with their history handed to PC's agent.");
    }

    #[test]
    fn an_older_kapelle_cant_take_part() {
        assert_eq!(too_old("PC", Some("0.10.5")), Some("PC runs Kapelle 0.10.5; update it to move projects there.".into()));
        assert!(too_old("PC", Some("0.11.0+20261225.gabc")).is_some());
        for able in [Some("0.11.1"), Some("0.11.2+20261226.gabc"), Some("1.0.0"), Some(env!("CARGO_PKG_VERSION"))] {
            assert_eq!(too_old("PC", able), None, "{able:?}");
        }
        assert_eq!(too_old("PC", None), Some("PC hasn't said yet which Kapelle it runs.".into()));
        assert!(too_old("PC", Some("nightly")).is_some());
    }
}
