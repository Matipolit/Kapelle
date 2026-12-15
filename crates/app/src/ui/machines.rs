//! Other machines in the window: the Machines page, their tests and folders, the open thread's
//! machine, and its jobs there.

use super::*;

impl Ui {
    /// The session's `machines` from what the service last said.
    pub(super) fn refresh_machines(&self) {
        let here = self.here();
        let projects = self.projects.borrow();
        let shown = machines_shown(&self.machines.borrow(), &projects, here, &self.tests.borrow());
        drop(projects);
        let mut session = self.session.borrow_mut();
        if session.machines != shown {
            session.machines = shown;
            session.machines_changed();
        }
    }

    /// This computer's id, as its projects have it: as the service said,
    /// or from a Kapelle that didn't say, the scratch chats' project's.
    pub(super) fn here(&self) -> Option<Id> {
        if let Some(here) = self.here.get() {
            return Some(here);
        }
        let scratch = self.scratch.get()?;
        self.projects.borrow().iter().find(|project| project.id == scratch).map(|project| project.machine)
    }

    /// Whether `project` is on another machine than this computer, in the
    /// settings or not (`places::place`).
    pub(super) fn on_another_machine(&self, project: Id) -> bool {
        let Some(machine) = self.projects.borrow().iter().find(|known| known.id == project).map(|known| known.machine) else { return false };
        places::place(machine, self.here(), &self.other_machines()) != places::Place::Here
    }

    /// The machines other than this computer that Kapelle knows the id of:
    /// those a project can be on.
    pub(super) fn other_machines(&self) -> Vec<MachineView> {
        let here = self.here();
        self.machines.borrow().iter().filter(|machine| machine.id.is_some() && machine.id != here).cloned().collect()
    }

    /// What the session says of the machine the open thread's project is
    /// on, if it is another.
    pub(super) fn refresh_thread_machine(&self) {
        let open = self.open.get();
        let known = open.and_then(|id| self.threads.borrow().iter().find(|view| view.thread.id == id).map(|view| (view.thread.project, view.jobs_running)));
        // A thread not sent to yet is in the project it was started in.
        let place = known.or_else(|| open.and(self.new_in.get()).map(|project| (project, 0)));
        let (machines, here) = (self.other_machines(), self.here());
        let machine = place.and_then(|(project, _)| self.projects.borrow().iter().find(|known| known.id == project).map(|project| project.machine));
        let jobs = place.map_or(0, |(_, jobs)| jobs.min(i32::MAX as u32) as i32);
        let shown = match machine.map(|machine| places::place(machine, here, &machines)) {
            Some(places::Place::On(machine)) => (
                machine.name.clone(),
                places::machine_away(machine),
                machine.since as f64,
                if machine.refused { machine.reason.clone().unwrap_or_default() } else { String::new() },
                false,
                jobs,
                machine.show_me.clone(),
            ),
            Some(places::Place::Unknown) => (places::UNKNOWN_MACHINE.to_owned(), true, 0.0, places::UNKNOWN_MACHINE_PROBLEM.to_owned(), true, jobs, String::new()),
            Some(places::Place::Here) | None => (String::new(), false, 0.0, String::new(), false, jobs, String::new()),
        };
        let mut session = self.session.borrow_mut();
        let now = (
            session.thread_machine.clone(),
            session.thread_machine_away,
            session.thread_machine_since,
            session.thread_machine_problem.clone(),
            session.thread_machine_unknown,
            session.thread_jobs,
            session.thread_show_me.clone(),
        );
        if now != shown {
            (
                session.thread_machine,
                session.thread_machine_away,
                session.thread_machine_since,
                session.thread_machine_problem,
                session.thread_machine_unknown,
                session.thread_jobs,
                session.thread_show_me,
            ) = shown;
            session.thread_machine_changed();
        }
    }

    /// The Tests kept by machine name, after the machines are `now`: a
    /// machine renamed (the same id) takes its Test along, one removed lets
    /// go of it.
    pub(super) fn follow_tests(&self, now: &[MachineView]) {
        let before = self.machines.borrow();
        let mut tests = self.tests.borrow_mut();
        for (name, test) in std::mem::take(&mut *tests) {
            let id = before.iter().find(|machine| machine.name == name).and_then(|machine| machine.id);
            let found = now.iter().find(|machine| machine.name == name).or_else(|| now.iter().find(|machine| id.is_some() && machine.id == id));
            if let Some(machine) = found {
                tests.insert(machine.name.clone(), test);
            }
        }
    }

    /// Tests the machine named `name`: `testing` until it says.
    pub(super) fn test_machine(&self, name: String) {
        self.tests.borrow_mut().insert(name.clone(), None);
        self.refresh_machines();
        self.send(Command::TestMachine { name });
    }

    /// Asks the machine named `machine` for the folders in `path` (`""`:
    /// its home): `waiting` until it says.
    pub(super) fn list_folders(&self, machine: String, path: String) {
        let request = Id::new();
        self.folders_asked.set(Some(request));
        self.show_folders(folders_shown(Some(request), &machine, "", &[], "", true));
        self.send(Command::ListFolders { request, machine, path });
    }

    pub(super) fn show_folders(&self, shown: Value) {
        let mut session = self.session.borrow_mut();
        if session.folders != shown {
            session.folders = shown;
            session.folders_changed();
        }
    }

    /// Shows the output of the open thread's job `job`, or stops showing
    /// it. Shown again, it starts over from the tail the service sends.
    pub(super) fn watch_job(&self, job: Id, watch: bool) {
        let Some(thread) = self.open.get() else { return };
        if watch {
            self.job_outputs.borrow_mut().insert(job, String::new());
        } else {
            self.job_outputs.borrow_mut().remove(&job);
        }
        self.refresh_job_outputs();
        self.send(Command::WatchJob { thread, job, watch });
    }

    /// The open thread's jobs on another machine that haven't ended; the
    /// output shown of those that have is let go of.
    pub(super) fn refresh_pc_jobs(&self) {
        let open = self.open.get();
        let jobs: Vec<_> = self
            .threads
            .borrow()
            .iter()
            .find(|view| Some(view.thread.id) == open)
            .map(|view| view.thread.pc_jobs.iter().filter(|job| !job.ended).cloned().collect())
            .unwrap_or_default();
        let before = self.job_outputs.borrow().len();
        self.job_outputs.borrow_mut().retain(|id, _| jobs.iter().any(|job| job.id == *id));
        if self.job_outputs.borrow().len() != before {
            self.refresh_job_outputs();
        }
        let listed = Value::Array(
            jobs.iter()
                .map(|job| json!({ "id": job.id.to_string(), "label": job.label, "command": job.command, "startedAt": job.started_at }))
                .collect(),
        );
        let mut session = self.session.borrow_mut();
        if session.pc_jobs != listed {
            session.pc_jobs = listed;
            session.pc_jobs_changed();
        }
    }

    pub(super) fn refresh_job_outputs(&self) {
        let shown: serde_json::Map<String, Value> =
            self.job_outputs.borrow().iter().map(|(job, text)| (job.to_string(), Value::String(text.clone()))).collect();
        let shown = Value::Object(shown);
        let mut session = self.session.borrow_mut();
        if session.job_outputs != shown {
            session.job_outputs = shown;
            session.job_outputs_changed();
        }
    }
}
