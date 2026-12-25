//! Projects and profiles: adding, renaming, colouring, moving and removing them.

use super::*;

impl Service {
    pub(super) fn add_project(&mut self, path: PathBuf, profile: Option<Id>, screen: bool) {
        if !path.is_dir() {
            return self.emit(Event::Problem { message: format!("{} isn't a folder.", path.display()) });
        }
        self.keep_project(self.store.machine(), path, profile, screen);
    }

    /// The project in the folder `path` on `machine`, made if it is new, then with its programs on
    /// an invisible screen if `screen`.
    pub(super) fn keep_project(&mut self, machine: Id, path: PathBuf, profile: Option<Id>, screen: bool) {
        let now = self.clock.now();
        let project = match self.projects.iter_mut().find(|project| project.machine == machine && project.path == path) {
            // Added again where it isn't listed: it is wanted there.
            Some(known) => {
                known.last_used_at = now;
                if profile.is_some() {
                    known.profile = profile;
                }
                known.clone()
            }
            None => {
                let title = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
                let color = Some(next_project_color(&self.projects));
                let project = Project {
                    id: Id::new(),
                    machine,
                    title,
                    path,
                    created_at: now,
                    last_used_at: now,
                    color,
                    scratch: false,
                    profile,
                    screen,
                };
                self.projects.push(project.clone());
                project
            }
        };
        self.sink.check(self.store.put_project(&project));
        self.sidebar_dirty = true;
    }

    pub(super) fn rename_project(&mut self, id: Id, title: String) {
        let title = title.trim();
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else { return };
        if title.is_empty() {
            return;
        }
        project.title = title.to_string();
        self.sink.check(self.store.put_project(project));
        self.sidebar_dirty = true;
    }

    pub(super) fn set_project_color(&mut self, id: Id, color: u8) {
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else { return };
        if color >= PROJECT_COLORS || project.color == Some(color) {
            return;
        }
        project.color = Some(color);
        self.sink.check(self.store.put_project(project));
        self.sidebar_dirty = true;
    }

    /// Whether a project here opens its programs on an invisible screen: its threads go on the
    /// other way from their next message (`deliver`). What runs meanwhile goes on as it began.
    pub(super) fn set_project_screen(&mut self, id: Id, on: bool) {
        let here = self.store.machine();
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id && !project.scratch) else { return };
        if project.screen == on || project.is_remote(here) {
            return;
        }
        project.screen = on;
        self.sink.check(self.store.put_project(project));
        self.sidebar_dirty = true;
        self.emit_machines();
    }

    pub(super) fn move_project(&mut self, id: Id, profile: Id) {
        if !self.config.profiles.iter().any(|known| known.id == profile) {
            return;
        }
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id && !project.scratch) else { return };
        if project.profile == Some(profile) {
            return;
        }
        project.profile = Some(profile);
        self.sink.check(self.store.put_project(project));
        self.sidebar_dirty = true;
    }

    /// Only a scratch chat has a profile of its own.
    pub(super) fn move_thread(&mut self, id: Id, profile: Id) {
        if !self.config.profiles.iter().any(|known| known.id == profile) {
            return;
        }
        let Some(thread) = self.threads.get_mut(&id) else { return };
        if thread.profile == Some(profile) || !self.projects.iter().any(|project| project.id == thread.project && project.scratch) {
            return;
        }
        thread.profile = Some(profile);
        self.sink.check(self.store.put_thread(thread));
        self.sidebar_dirty = true;
    }

    pub(super) fn remove_project(&mut self, id: Id) {
        let gone: Vec<Id> = self.threads.values().filter(|thread| thread.project == id).map(|thread| thread.id).collect();
        for thread in &gone {
            self.forget_thread(*thread);
            self.remove_attached(*thread);
        }
        // One whose screen was turned off since may still have a stand-in.
        self.remove_stand_in(id);
        self.projects.retain(|project| project.id != id);
        self.commands.remove(&id);
        self.sink.check(self.store.delete_project(id));
        self.drop_copies();
        self.sidebar_dirty = true;
    }

    /// Drops what is held in memory for a thread; its agent is closed.
    pub(super) fn forget_thread(&mut self, thread: Id) {
        self.cancel_held(thread, "The thread was deleted.");
        self.withdraw_secrets(thread, "The thread was deleted.");
        self.forget_secret_files(thread);
        if let Some(starting) = self.live.remove(&thread).and_then(|live| live.starting) {
            starting.give_up();
        }
        self.forget_jobs_of(thread);
        self.drop_mcp_token(thread);
        self.threads.remove(&thread);
        self.sink.forget(thread);
    }

    pub(super) fn add_profile(&mut self, name: String) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.config.profiles.push(Profile { id: Id::new(), name: name.to_string(), activity: None });
        self.save_config();
        self.sidebar_dirty = true;
    }

    pub(super) fn rename_profile(&mut self, id: Id, name: String) {
        let name = name.trim();
        let Some(profile) = self.config.profiles.iter_mut().find(|profile| profile.id == id) else { return };
        if name.is_empty() || profile.name == name {
            return;
        }
        profile.name = name.to_string();
        self.save_config();
    }

    /// What was in it is in the first profile after, by itself: a project
    /// naming no profile there is.
    pub(super) fn remove_profile(&mut self, id: Id) {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|profile| profile.id != id);
        if self.config.profiles.len() == before {
            return;
        }
        self.save_config();
        self.sidebar_dirty = true;
    }

    pub(super) fn set_profile_activity(&mut self, id: Id, activity: Option<String>) {
        if !self.config.profiles.iter().any(|profile| profile.id == id) {
            return;
        }
        let activity = activity.filter(|activity| !activity.is_empty());
        for profile in &mut self.config.profiles {
            if profile.id == id {
                profile.activity = activity.clone();
            } else if activity.is_some() && profile.activity == activity {
                profile.activity = None;
            }
        }
        self.save_config();
    }
}
