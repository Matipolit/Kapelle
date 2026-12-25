//! "Where it runs…": a project's folder, or its agent with every thread, moved to another
//! computer. The page is Add project's (`add_project::page`), with its answers as they are now;
//! the move itself is `kapelle_core::window::moving`'s, fed here with what each computer says.

use kapelle_core::machine::OWN_MACHINE;
use kapelle_core::model::Id;
use kapelle_core::protocol::{Event, PairedView, Place, place};
use kapelle_core::window::add_project::{FolderPlace, no_projects};
use kapelle_core::window::computers::Origin;
use kapelle_core::window::moving::{Busy, MoveState, Moving, STEP_WAIT, Seen, Wanted, busy, said_during, too_old};

use super::state::{Page, Win};

/// What the user calls the computer they sit at, inside a sentence.
const HERE: &str = "this computer";

/// A move under way, or why the last one ended before it was done.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveShown {
    pub project: Id,
    pub said: String,
    pub going: bool,
}

/// What the page says of the project it is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WhereShown {
    pub title: String,
    pub threads: usize,
    pub busy: Busy,
    /// Where its jobs run.
    pub jobs_on: String,
}

/// Where a project runs: the page's answers as they are.
#[derive(Clone, Debug, PartialEq)]
pub struct RunsNow {
    /// The computer its folder is on, as the page tells them apart (`add_project::id_of`).
    pub folder_on: String,
    /// Its agent runs there too, not here.
    pub agent_there: bool,
    pub path: String,
}

impl Win {
    /// Whether there is another computer a project could run on.
    pub fn other_computers(&self) -> bool {
        let paired = self.shown.remote_access.with_untracked(|access| access.as_ref().is_some_and(|access| access.paired.iter().any(|paired| paired.host)));
        paired || !self.shown.machines.with_untracked(Vec::is_empty)
    }

    fn paired(&self) -> Vec<PairedView> {
        self.shown.remote_access.with_untracked(|access| access.as_ref().map(|access| access.paired.clone()).unwrap_or_default())
    }

    fn origin_of_project(&self, project: Id) -> Origin {
        self.router.borrow().project(project)
    }

    /// The name of the machine `origin`'s project's folder is on, if that isn't `origin` itself.
    fn folder_machine(&self, project: Id) -> Option<String> {
        let machine = self.project(project)?.machine;
        let (here, machines) = self.machines_of(&self.origin_of_project(project));
        match place(machine, here, &machines) {
            Place::On(view) => Some(view.name.clone()),
            _ => None,
        }
    }

    pub fn runs_now(&self, project: Id) -> Option<RunsNow> {
        let path = self.project(project)?.path.to_string_lossy().into_owned();
        Some(match self.origin_of_project(project) {
            // On a computer of the paired one's own, its folder isn't among the page's answers.
            Origin::Computer(key) => {
                let path = if self.folder_machine(project).is_some() { String::new() } else { path };
                RunsNow { folder_on: key, agent_there: true, path }
            }
            Origin::Here => {
                let on = self.folder_machine(project).map(|machine| {
                    let twin = self.paired().into_iter().find(|paired| paired.host && paired.machine.as_ref() == Some(&machine));
                    twin.map_or(machine, |paired| paired.key)
                });
                RunsNow { folder_on: on.unwrap_or_default(), agent_there: false, path }
            }
        })
    }

    /// Why `project` can't be moved to run with its agent on `to` (a paired computer's key; `None`:
    /// this one), whatever its folder; empty when it can.
    pub fn cant_move(&self, paired: &[PairedView], project: Id, to: Option<&str>) -> String {
        let from = match self.origin_of_project(project) {
            Origin::Computer(key) => Some(key),
            Origin::Here => None,
        };
        // Each paired computer that has its part to do.
        let parts = from.iter().map(String::as_str).chain(to).filter_map(|key| paired.iter().find(|paired| paired.key == key));
        for paired in parts {
            if !paired.allows.is_some_and(|allows| allows.projects && allows.steer) {
                return no_projects(&paired.name);
            }
            if let Some(old) = too_old(&paired.name, paired.kapelle.as_deref()) {
                return old;
            }
        }
        String::new()
    }

    /// What the page shown says of its project follows what is known of it.
    pub(super) fn refresh_where(&self) {
        let Page::WhereItRuns { project } = self.shown.page.get_untracked() else { return };
        let origin = self.origin_of_project(project);
        // Gone, with the move that took it or without: what was last known stays said.
        let Some(known) = self.project(project) else { return };
        let busy = self.with(&origin, |_, threads| busy(threads, project));
        let agents = self.of_computer(&origin, |state| state.name.clone()).unwrap_or_else(|| OWN_MACHINE.to_string());
        let now = WhereShown { title: known.title, threads: self.threads_in(project), busy, jobs_on: self.folder_machine(project).unwrap_or(agents) };
        if self.shown.where_runs.with_untracked(|shown| *shown != now) {
            self.shown.where_runs.set(now);
        }
    }

    /// Stops the page's project's threads that work, or its jobs.
    pub fn stop_busy(&self, jobs: bool) {
        let busy = self.shown.where_runs.with_untracked(|shown| shown.busy.clone());
        for command in if jobs { busy.stop_jobs } else { busy.stop_threads } {
            self.send(command);
        }
    }

    /// `project` is to run in the folder `path` of `folder`, which is there, with its agent there
    /// or here.
    pub(super) fn begin_move(&self, project: Id, folder: FolderPlace, agent_there: bool, path: &str) {
        if self.moving.borrow().as_ref().is_some_and(|moving| matches!(moving.state(), MoveState::Going { .. })) {
            return self.set_problem("Another project is moving; wait until it is done.".into());
        }
        let Some(known) = self.project(project) else { return };
        let from = self.origin_of_project(project);
        let (to, machine) = match &folder {
            FolderPlace::There { key: Some(key), .. } if agent_there => (Origin::Computer(key.clone()), None),
            FolderPlace::There { machine, .. } => (Origin::Here, machine.clone()),
            FolderPlace::Here => (Origin::Here, None),
        };
        for origin in [&from, &to] {
            let away = self.not_connected(origin);
            if !away.is_empty() {
                return self.set_problem(away);
            }
        }
        // By its id: the same path on another computer is another folder.
        let machine = match machine {
            Some(name) => {
                let Some(id) = self.other_machines().into_iter().find(|known| known.name == name).and_then(|known| known.id) else {
                    return self.set_problem(format!("{name} hasn't said which computer it is yet. Try again."));
                };
                Some((name, id))
            }
            None => None,
        };
        let name = |origin: &Origin| self.of_computer(origin, |state| state.name.clone());
        let folder_on = match &folder {
            FolderPlace::There { name, .. } => Some(name.clone()),
            FolderPlace::Here => None,
        };
        let wanted = Wanted {
            project: known,
            to_name: name(&to).unwrap_or_else(|| HERE.into()),
            other_name: name(&to).or_else(|| name(&from)).or(folder_on).unwrap_or_else(|| HERE.into()),
            profile: self.shown_profile().filter(|_| to == Origin::Here),
            path: path.to_owned(),
            machine,
            from,
            to,
        };
        let (moving, commands) = Moving::begin(wanted.clone(), self.seen(&wanted.from), self.seen(&wanted.to));
        *self.moving.borrow_mut() = Some(moving);
        self.show_target();
        for (origin, command) in commands {
            self.send_to(&origin, command);
        }
        self.show_move();
    }

    fn seen(&self, origin: &Origin) -> Seen {
        let (here, _) = self.machines_of(origin);
        self.with(origin, |projects, threads| Seen { projects: projects.to_vec(), threads: threads.to_vec(), here })
    }

    /// Whether what a computer says is of a move: one is under way.
    pub(super) fn is_moving(&self) -> bool {
        self.moving.borrow().as_ref().is_some_and(|moving| matches!(moving.state(), MoveState::Going { .. }))
    }

    /// Whether the move under way is to or from the computer with `key`: it stays connected.
    pub(super) fn moves_with(&self, key: &str) -> bool {
        let is = |origin: &Origin| matches!(origin, Origin::Computer(known) if known == key);
        self.is_moving() && self.moving.borrow().as_ref().is_some_and(|moving| is(&moving.wanted.from) || is(&moving.wanted.to))
    }

    /// Something `origin` said, once the window has taken it in: the move's next step.
    pub(super) fn follow_move(&self, origin: &Origin, event: &Event) {
        let commands = match &mut *self.moving.borrow_mut() {
            Some(moving) => moving.take(origin, event),
            None => return,
        };
        self.show_target();
        for (origin, command) in commands {
            self.send_to(&origin, command);
        }
        self.show_move();
    }

    /// The project on the paired computer it moves to is shown here as soon as it is there.
    fn show_target(&self) {
        let found = {
            let moving = self.moving.borrow();
            let Some(moving) = moving.as_ref().filter(|moving| moving.wanted.moves_threads()) else { return };
            let Origin::Computer(key) = &moving.wanted.to else { return };
            moving.target().map(|target| (key.clone(), target.clone(), moving.wanted.project.profile))
        };
        if let Some((key, target, profile)) = found {
            self.show_project_in(&key, &target, profile, true);
        }
    }

    /// How the move is doing, for the page; over, the page goes, or says why it ended.
    fn show_move(&self) {
        let (project, state, said, from) = {
            let moving = self.moving.borrow();
            let Some(moving) = moving.as_ref() else { return };
            (moving.wanted.project.id, moving.state().clone(), said_during(moving.state(), &moving.wanted), moving.wanted.from.clone())
        };
        let shown = match &state {
            MoveState::Done => None,
            state => Some(MoveShown { project, said, going: matches!(state, MoveState::Going { .. }) }),
        };
        let was_going = self.shown.moving.with_untracked(|shown| shown.as_ref().is_some_and(|shown| shown.going));
        if self.shown.moving.with_untracked(|before| *before != shown) {
            self.shown.moving.set(shown.clone());
        }
        self.watch_step();
        let on_its_page = self.shown.page.with_untracked(|page| *page == Page::WhereItRuns { project });
        match state {
            MoveState::Going { .. } => {}
            // Whoever left the page is told all the same, once.
            MoveState::Failed(why) => {
                if was_going && !on_its_page {
                    self.set_problem(why);
                }
            }
            MoveState::Done => {
                *self.moving.borrow_mut() = None;
                if let Origin::Computer(key) = from {
                    self.left_behind.borrow_mut().push((key.clone(), project));
                    // Said already, by what ended the move.
                    self.forget_left_behind(&key);
                }
                if on_its_page {
                    self.show_page(Page::Chat);
                }
            }
        }
        if !self.is_moving() {
            // The computer it went to, or left, may have nothing more to do with this window.
            self.sync_computers();
        }
    }

    /// The move under way ends if the step it is at isn't answered in time.
    fn watch_step(&self) {
        let step = self.moving.borrow().as_ref().filter(|moving| matches!(moving.state(), MoveState::Going { .. })).map(Moving::step);
        let Some(step) = step.filter(|step| self.watched_step.replace(Some(*step)) != Some(*step)) else { return };
        let Some(win) = self.this.borrow().upgrade() else { return };
        let _ = zax::reactive::timeout(STEP_WAIT, move || {
            let late = win.moving.borrow().as_ref().filter(|moving| moving.step() == step && matches!(moving.state(), MoveState::Going { .. })).map(|moving| format!("{} didn't answer in time.", moving.wanted.other_name));
            if let Some(why) = late {
                win.end_move(&why);
            }
        });
    }

    /// The connection to `origin` is let go: a move with it can't go on.
    pub(super) fn lose_move(&self, origin: &Origin) {
        let Origin::Computer(key) = origin else { return };
        if self.moves_with(key) {
            let name = self.moving.borrow().as_ref().map(|moving| moving.wanted.other_name.clone()).unwrap_or_default();
            self.end_move(&format!("{name} isn't connected any more."));
        }
    }

    fn end_move(&self, why: &str) {
        let commands = self.moving.borrow_mut().as_mut().map(|moving| moving.give_up(why)).unwrap_or_default();
        for (origin, command) in commands {
            self.send_to(&origin, command);
        }
        self.show_move();
    }

    /// The open thread went to another computer: it is shown from there.
    pub(super) fn follow_open(&self) {
        let Some(open) = self.open() else { return };
        if self.router.borrow().thread(open) != self.open_origin() && self.thread(open).is_some() {
            self.open_thread(open);
        }
    }

    /// The projects that moved here from the computer with `key` are no longer listed as its, once
    /// it says that it doesn't have them: one that stayed (a thread began in it meanwhile) is.
    pub(super) fn forget_left_behind(&self, key: &str) {
        let gone: Vec<Id> = {
            let router = self.router.borrow();
            let mut left = self.left_behind.borrow_mut();
            let gone = left.iter().filter(|(of, project)| of == key && !router.computer_has(key, *project)).map(|(_, project)| *project).collect();
            left.retain(|(of, project)| of != key || router.computer_has(key, *project));
            gone
        };
        if !gone.is_empty() {
            self.state.borrow_mut().shown.retain(|shown| shown.computer != key || !gone.contains(&shown.project));
            self.shown_changed();
        }
    }

    /// "Where it runs…" of `project`.
    pub fn where_it_runs(&self, project: Id) {
        if !self.is_moving() {
            self.shown.moving.set(None);
        }
        self.show_page(Page::WhereItRuns { project });
        self.refresh_where();
    }
}
