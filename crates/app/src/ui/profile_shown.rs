//! Profiles in the window: which one is shown, what each keeps open, and Plasma's activity.

use super::*;

impl Ui {
    /// The profiles as the settings last said.
    pub(super) fn profiles(&self) -> Vec<Profile> {
        self.settings.borrow().as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()
    }

    /// The profile shown: the one last picked, or the first.
    pub(super) fn shown_profile(&self) -> Option<Id> {
        profiles::resolve(&self.profiles(), self.state.borrow().profile)
    }

    /// The profile a thread is listed in.
    pub(super) fn profile_of_thread(&self, thread: Id) -> Option<Id> {
        let threads = self.threads.borrow();
        let view = threads.iter().find(|view| view.thread.id == thread)?;
        let projects = self.projects.borrow();
        profiles::of_thread(&self.profiles(), &view.thread, projects.iter().find(|project| project.id == view.thread.project))
    }

    /// `thread`, or if it is a task its parent: a task isn't opened from the
    /// sidebar's memory, which has no row for it. `None` when the parent is
    /// gone.
    pub(super) fn outside_tasks(&self, thread: Id) -> Option<Id> {
        let threads = self.threads.borrow();
        match threads.iter().find(|view| view.thread.id == thread).and_then(|view| view.thread.task.as_ref()) {
            Some(task) => threads.iter().any(|view| view.thread.id == task.parent).then_some(task.parent),
            None => Some(thread),
        }
    }

    /// The profile a new thread, not sent to yet, will be in: its project's,
    /// or for a scratch chat the one shown.
    pub(super) fn profile_of_unsent(&self, project: Id) -> Option<Id> {
        let projects = self.projects.borrow();
        match projects.iter().find(|known| known.id == project) {
            Some(known) if !known.scratch => profiles::of_project(&self.profiles(), known),
            _ => self.shown_profile(),
        }
    }

    /// Shows `profile`'s projects, and the thread it had open when another
    /// was shown. What is open now is remembered by the profile it is in
    /// (its project may have moved since it was opened); if that is
    /// `profile`, it stays open.
    pub(super) fn show_profile(&self, profile: Id) {
        let shown = self.shown_profile();
        if shown == Some(profile) || !self.profiles().iter().any(|known| known.id == profile) {
            return;
        }
        let open = self.open.get();
        let open_in = match (open, self.new_in.get()) {
            (Some(thread), _) if self.threads.borrow().iter().any(|view| view.thread.id == thread) => {
                let of = self.profile_of_thread(thread);
                if let Some(of) = of {
                    self.state.borrow_mut().open_threads.insert(of, thread);
                    self.unsent_open.borrow_mut().remove(&of);
                }
                of
            }
            (Some(thread), Some(project)) => {
                let of = self.profile_of_unsent(project);
                if let Some(of) = of {
                    self.unsent_open.borrow_mut().insert(of, (thread, project));
                    self.state.borrow_mut().open_threads.remove(&of);
                }
                of
            }
            _ => None,
        };
        self.state.borrow_mut().profile = Some(profile);
        self.save_state();
        if open.is_none() || open_in != Some(profile) {
            let unsent = self.unsent_open.borrow_mut().remove(&profile);
            let remembered = self.state.borrow().open_threads.get(&profile).copied();
            let known = remembered.and_then(|thread| self.outside_tasks(thread)).filter(|thread| self.profile_of_thread(*thread) == Some(profile));
            match (unsent, known) {
                (Some((thread, project)), _) => {
                    self.open_thread(thread);
                    self.new_in.set(Some(project));
                    self.refresh_thread();
                }
                (None, Some(thread)) => self.open_thread(thread),
                (None, None) if open.is_some() => self.close_thread(),
                (None, None) => {}
            }
        }
        self.refresh_sidebar();
    }

    /// The profile Plasma's activity picks is shown as Kapelle starts, once
    /// the profiles and the threads are both known.
    pub(super) fn apply_start_activity(&self) {
        if self.activity_applied.get() || !self.sidebar_known.get() || self.profiles().is_empty() {
            return;
        }
        self.activity_applied.set(true);
        let activity = self.activity.borrow().clone();
        if let Some(activity) = activity {
            self.activity_changed(activity);
        }
    }

    /// The user closed the open thread: the profile shown has none open.
    pub(super) fn forget_open(&self) {
        if let Some(shown) = self.shown_profile() {
            self.state.borrow_mut().open_threads.remove(&shown);
            self.unsent_open.borrow_mut().remove(&shown);
            self.save_state();
        }
    }

    /// Plasma's current activity is `activity` now: its profile, if one is
    /// tied to it, is shown.
    pub(super) fn activity_changed(&self, activity: String) {
        let profile = profiles::for_activity(&self.profiles(), &activity);
        *self.activity.borrow_mut() = Some(activity);
        if let Some(profile) = profile {
            self.show_profile(profile);
        }
    }
}
