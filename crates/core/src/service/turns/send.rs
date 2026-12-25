//! The user's message: the thread it makes, the files it brings, and the options it goes with.

use super::*;

impl Service {
    /// The user's message for `thread`, with the images pasted into it;
    /// the first one makes the thread.
    pub(in crate::service) fn send(
        &mut self,
        thread: Id,
        project: Id,
        text: String,
        images: Vec<PastedImage>,
        files: Vec<AttachedFile>,
        model: ModelChoice,
        permission_mode: PermissionMode,
        profile: Option<Id>,
    ) {
        // Pasted images and attached files are kept as files the message
        // links to: from here on its text carries them, wherever it goes.
        let written = text.clone();
        let folder = self.paths.attached_dir().join(thread.to_string());
        let staged = match Staged::save(&self.paths.pasted_dir(), &folder, &images, &files) {
            Ok(staged) => staged,
            Err(message) => return self.emit(Event::SendFailed { thread, text, message, images, files }),
        };
        let text = staged.attach(&text, &self.paths.pasted_dir(), &self.paths.attached_dir());
        // A message not taken leaves nothing: what was saved for it goes, and
        // it goes back as it came, its images and files for the composer to
        // hold again.
        let refuse = |service: &Service, staged: Staged, message: String| {
            drop(staged);
            service.emit(Event::SendFailed { thread, text: written.clone(), message, images: images.clone(), files: files.clone() });
        };
        let now = self.clock.now();
        // Scratch is made by its first chat; undone if that chat's message isn't taken.
        let made_scratch = project == self.store.scratch() && !self.projects.iter().any(|known| known.id == project);
        if made_scratch {
            self.make_scratch_project(now);
        }
        let Some(project) = self.projects.iter().find(|known| known.id == project).cloned() else {
            return refuse(self, staged, "This project isn't in Kapelle any more.".into());
        };
        let unmake_scratch = |service: &mut Service| {
            if made_scratch {
                service.projects.retain(|known| known.id != project.id);
                service.sink.check(service.store.delete_project(project.id));
            }
        };
        if project.scratch {
            if let Err(err) = std::fs::create_dir_all(&project.path) {
                unmake_scratch(self);
                return refuse(self, staged, format!("Kapelle couldn't make {}: {err}", project.path.display()));
            }
        } else if !project.is_remote(self.store.machine()) && !project.path.is_dir() {
            return refuse(self, staged, format!("The project's folder is missing: {}", project.path.display()));
        }
        self.end_rest(thread);
        let is_new = !self.threads.contains_key(&thread);
        if is_new {
            // Named by what was written, before the images and files it
            // shows; without words, by its first image or file.
            let title = match staged.first_file() {
                _ if !written.trim().is_empty() => first_line_title(&written),
                Some(name) if !staged.has_images() => first_line_title(&name),
                _ => first_line_title(&text),
            };
            let made = Thread { profile: if project.scratch { profile } else { None }, ..self.new_thread(thread, &project, title, model.clone(), permission_mode, now) };
            self.threads.insert(thread, made);
            // Asked for before there was a thread.
            if self.review_wanted.contains(&thread) && self.can_review(thread) {
                self.threads.get_mut(&thread).expect("just made").review_edits = true;
            }
        }
        // A scratch chat works in a folder of its own, made with its first
        // message; one deleted since is made again where it was, where Claude
        // Code filed the conversation.
        let mut made_folder = None;
        let folder = self.threads[&thread].folder.clone();
        let folder = match folder {
            Some(folder) if folder.is_dir() => Ok(()),
            Some(folder) if project.scratch => std::fs::create_dir_all(&folder).map_err(|err| (folder, err)),
            Some(folder) => {
                return refuse(self, staged, format!("The chat's folder is missing: {}", folder.display()));
            }
            None if project.scratch => match scratch::make_folder(&project.path, now, &written, thread) {
                Ok(folder) => {
                    made_folder = Some(folder.clone());
                    self.threads.get_mut(&thread).expect("made above").folder = Some(folder);
                    Ok(())
                }
                Err(err) => Err((project.path.clone(), err)),
            },
            None => Ok(()),
        };
        if let Err((folder, err)) = folder {
            if is_new {
                self.threads.remove(&thread);
            }
            unmake_scratch(self);
            return refuse(self, staged, format!("Kapelle couldn't make {}: {err}", folder.display()));
        }
        self.set_thread_options(thread, model, permission_mode);
        if self.live.get(&thread).is_some_and(|live| live.turn_running) {
            // The agent is busy: the message waits its turn.
            staged.keep();
            return self.enqueue(thread, text);
        }
        if let Err(message) = self.deliver(thread, &text, None) {
            if is_new {
                // As if it had never been sent.
                self.threads.remove(&thread);
                self.live.remove(&thread);
                self.sink.check(self.store.delete_thread(thread));
                // Only if empty: a folder that holds anything is never deleted.
                if let Some(folder) = made_folder {
                    let _ = std::fs::remove_dir(folder);
                }
                unmake_scratch(self);
            }
            return refuse(self, staged, message);
        }
        staged.keep();
        if is_new {
            self.review_wanted.remove(&thread);
            self.request_title(thread, crate::service::titles::first_message_input(&text), false);
        }
    }

    /// A thread of `project` as its first message makes it, before anything is stored.
    pub(in crate::service) fn new_thread(&self, id: Id, project: &Project, title: String, model: ModelChoice, permission_mode: PermissionMode, now: Ts) -> Thread {
        Thread {
            id,
            project: project.id,
            title,
            title_source: TitleSource::FirstLine,
            provider: model.provider.clone(),
            session: None,
            model,
            permission_mode,
            created_at: now,
            last_activity_at: now,
            settled_at: None,
            unsettled_at: None,
            context: None,
            folder: None,
            imported: None,
            fork_session: false,
            profile: None,
            pc_jobs: Vec::new(),
            pc_calls: Vec::new(),
            held: false,
            review_edits: false,
            switched: Vec::new(),
            moved_at: None,
            task: None,
        }
    }

    /// The pasted images a message links to, read to go to the agent; those
    /// gone from the disk are left out.
    pub(in crate::service) fn attachments(&self, text: &str) -> Vec<PastedImage> {
        pasted::found_in(text, &self.paths.pasted_dir()).iter().filter_map(|path| pasted::load(path)).collect()
    }

    /// The project kept for scratch chats, as it is made.
    pub(in crate::service) fn scratch_project(&self, now: Ts) -> Project {
        Project {
            id: self.store.scratch(),
            machine: self.store.machine(),
            title: "Scratch".into(),
            path: self.paths.scratch_dir(),
            created_at: now,
            last_used_at: now,
            color: Some(next_project_color(&self.projects)),
            scratch: true,
            profile: None,
            screen: false,
        }
    }

    /// Makes the project kept for scratch chats, in memory and stored.
    pub(super) fn make_scratch_project(&mut self, now: Ts) {
        let project = self.scratch_project(now);
        self.sink.check(self.store.put_project(&project));
        self.projects.push(project);
    }

    /// The model, its options and the permission mode for a thread's next
    /// message. Another provider's model changes the thread's agent: the next
    /// message starts a session of it, given the thread's history.
    pub(in crate::service) fn set_thread_options(&mut self, thread: Id, model: ModelChoice, permission_mode: PermissionMode) {
        let permission_mode = self.mode_of(&model.provider, permission_mode);
        let Some(known) = self.threads.get(&thread) else { return };
        if known.model == model && known.permission_mode == permission_mode {
            return;
        }
        let now = self.clock.now();
        self.change_thread(thread, |known| {
            let undone = known.switched.last().is_some_and(|switch| !switch.handed && switch.from == model.provider);
            if model.provider != known.provider && undone {
                // Back before the other agent said anything: as if it never was.
                let switch = known.switched.pop().expect("there is one");
                known.session = switch.session;
                known.fork_session = switch.fork_session;
            } else if model.provider != known.provider {
                // The old agent's conversation is left as it is; the new one starts afresh.
                known.switched.push(AgentSwitch {
                    at: now,
                    from: std::mem::take(&mut known.provider),
                    handed: false,
                    session: known.session.take(),
                    fork_session: std::mem::take(&mut known.fork_session),
                });
            }
            known.provider = model.provider.clone();
            known.model = model;
            known.permission_mode = permission_mode;
        });
    }
}
