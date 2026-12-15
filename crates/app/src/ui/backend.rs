//! What QML calls: the `Backend` singleton's slots.

use super::*;

// ---- What QML calls

pub struct Backend {
    pub(super) session: Rc<RefCell<Session>>,
    pub(super) sidebar: Rc<RefCell<SidebarModel>>,
    pub(super) chat: Rc<RefCell<ChatModel>>,
    pub(super) reader: Rc<RefCell<ReaderModel>>,
    pub(super) ui: Rc<Ui>,
    pub(super) _pump: Rc<RefCell<Pump>>,
}


#[qobject(Singleton, ConvertToCamelCase)]
impl Backend {
    qproperty!("session", Member = session, Constant);
    qproperty!("sidebar", Member = sidebar, Constant);
    qproperty!("chat", Member = chat, Constant);
    qproperty!("readerRows", Member = reader, Constant);

    // -- Projects

    #[qslot]
    fn add_project(&self, url: String) {
        self.ui.send(Command::AddProject { path: path_from_url(&url), profile: self.ui.shown_profile(), machine: None });
    }

    #[qslot]
    fn rename_project(&self, project: String, title: String) {
        if let Some(project) = id(&project) {
            self.ui.send(Command::RenameProject { project, title });
        }
    }

    /// `color`: 0 to 7.
    #[qslot]
    fn set_project_color(&self, project: String, color: i32) {
        if let (Some(project), Ok(color)) = (id(&project), u8::try_from(color)) {
            self.ui.send(Command::SetProjectColor { project, color });
        }
    }

    #[qslot]
    fn remove_project(&self, project: String) {
        if let Some(project) = id(&project) {
            self.ui.send(Command::RemoveProject { project });
        }
    }

    /// How many threads a project has, for the question before removing it:
    /// those the sidebar shows, its tasks going with their parents.
    #[qslot]
    fn thread_count(&self, project: String) -> i32 {
        id(&project).map_or(0, |project| self.ui.threads_shown_in(project) as i32)
    }

    /// Narrows the sidebar to the threads whose title or project's title
    /// holds every word of `text`; empty for all of them.
    #[qslot]
    fn set_filter(&self, text: String) {
        let filtering = !text.trim().is_empty();
        *self.ui.filter.borrow_mut() = text;
        {
            let mut session = self.ui.session.borrow_mut();
            if session.filtering != filtering {
                session.filtering = filtering;
                session.filter_changed();
            }
        }
        self.ui.refresh_sidebar();
    }

    /// Folds or unfolds a project, or a project's "Settled" group. Not while
    /// filtering: everything with a match is open then, and folding comes
    /// back as it was.
    #[qslot]
    fn toggle_fold(&self, row: String) {
        if self.ui.session.borrow().filtering {
            return;
        }
        let Some((what, project)) = row.split_once(':').and_then(|(what, project)| Some((what, id(project)?))) else { return };
        {
            let mut state = self.ui.state.borrow_mut();
            let folds = &mut state.folds;
            let set = match what {
                "project" => &mut folds.closed_projects,
                "settled" => &mut folds.open_settled,
                _ => return,
            };
            if !set.remove(&project) {
                set.insert(project);
            }
        }
        self.ui.save_state();
        self.ui.refresh_sidebar();
    }

    // -- Notifications

    /// The chat came into view or went out of it: the window is in front
    /// with no layer over the chat, or not.
    #[qslot]
    fn set_window_active(&self, active: bool) {
        self.ui.set_window_active(active);
    }

    /// A notification was clicked, with the activation token it came with
    /// (empty if none).
    #[qslot]
    fn open_notified(&self, thread: String, token: String) {
        if let Some(thread) = id(&thread) {
            self.ui.open_notified(thread, Some(token).filter(|token| !token.is_empty()));
        }
    }

    // -- Profiles

    /// Shows another profile's projects; until the activity changes again.
    #[qslot]
    fn show_profile(&self, profile: String) {
        if let Some(profile) = id(&profile) {
            self.ui.show_profile(profile);
        }
    }

    #[qslot]
    fn move_project(&self, project: String, profile: String) {
        if let (Some(project), Some(profile)) = (id(&project), id(&profile)) {
            self.ui.send(Command::MoveProject { project, profile });
        }
    }

    /// A scratch chat to another profile.
    #[qslot]
    fn move_thread(&self, thread: String, profile: String) {
        if let (Some(thread), Some(profile)) = (id(&thread), id(&profile)) {
            self.ui.send(Command::MoveThread { thread, profile });
        }
    }

    #[qslot]
    fn add_profile(&self, name: String) {
        self.ui.send(Command::AddProfile { name });
    }

    #[qslot]
    fn rename_profile(&self, profile: String, name: String) {
        if let Some(profile) = id(&profile) {
            self.ui.send(Command::RenameProfile { profile, name });
        }
    }

    #[qslot]
    fn remove_profile(&self, profile: String) {
        if let Some(profile) = id(&profile) {
            self.ui.send(Command::RemoveProfile { profile });
        }
    }

    /// `activity`: an activity's id; empty for none.
    #[qslot]
    fn set_profile_activity(&self, profile: String, activity: String) {
        if let Some(profile) = id(&profile) {
            let activity = Some(activity).filter(|activity| !activity.is_empty());
            self.ui.send(Command::SetProfileActivity { profile, activity });
        }
    }

    // -- Other machines: each change is the service's, which says what is
    // wrong with it (`problem`) or tells the machines again.

    /// `data`: the data used there; empty for `default`.
    #[qslot]
    fn add_machine(&self, name: String, ssh: String, data: String) {
        self.ui.send(Command::AddMachine { name, ssh, data: Some(data).filter(|data| !data.trim().is_empty()) });
    }

    /// The machine named `name` named `new_name`, reached by `ssh`, using
    /// `data` there (empty: `default`).
    #[qslot]
    fn edit_machine(&self, name: String, new_name: String, ssh: String, data: String) {
        self.ui.send(Command::EditMachine { name, new_name, ssh, data: Some(data).filter(|data| !data.trim().is_empty()) });
    }

    #[qslot]
    fn remove_machine(&self, name: String) {
        self.ui.send(Command::RemoveMachine { name });
    }

    /// What it is, asked through its link: its `test` in `machines`.
    #[qslot]
    fn test_machine(&self, name: String) {
        self.ui.test_machine(name);
    }

    #[qslot]
    fn reconnect_machine(&self, name: String) {
        self.ui.send(Command::ReconnectMachine { name });
    }

    // -- Remote access

    #[qslot]
    fn set_remote_access(&self, enabled: bool, listen: String, relay: String) {
        let given = |address: String| Some(address.trim().to_string()).filter(|address| !address.is_empty());
        self.ui.send(Command::SetRemoteAccess { enabled, listen: given(listen), relay: given(relay) });
    }

    /// The password shown the relay; empty: none.
    #[qslot]
    fn set_relay_password(&self, password: String) {
        self.ui.send(Command::SetRelayPassword { password: Some(Secret(password)).filter(|password| !password.expose().is_empty()) });
    }

    #[qslot]
    fn pair_device(&self) {
        self.ui.send(Command::PairDevice);
    }

    #[qslot]
    fn cancel_pairing(&self) {
        self.ui.send(Command::CancelPairing);
    }

    #[qslot]
    fn remove_device(&self, key: String) {
        self.ui.send(Command::RemoveDevice { key });
    }

    #[qslot]
    fn pair_with_host(&self, link: String) {
        self.ui.send(Command::PairWithHost { link });
    }

    #[qslot]
    fn remove_remote_host(&self, name: String) {
        self.ui.send(Command::RemoveRemoteHost { name });
    }

    /// Opens a window on the other Kapelle named `name`: this program again, as its client.
    #[qslot]
    fn open_remote_host(&self, name: String) {
        let program = std::env::current_exe().unwrap_or_else(|_| "kapelle".into());
        let data = DATA_NAME.get().cloned().unwrap_or_else(|| "default".into());
        let started = std::process::Command::new(program)
            .args(["--data", &data, "--remote", &name])
            .stdin(std::process::Stdio::null())
            .spawn();
        match started {
            // Waited for, so it leaves nothing behind when it closes.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(err) => self.ui.set_problem(format!("Couldn't open a window on {name}: {err}")),
        }
    }

    /// The machine named `name`, refused because another computer answered
    /// there, is that computer from now on, with its projects.
    #[qslot]
    fn accept_machine(&self, name: String) {
        self.ui.send(Command::AcceptMachine { name });
    }

    /// The folders in `path` on the machine named `machine` (`""`: its
    /// home): the session's `folders`.
    #[qslot]
    fn list_folders(&self, machine: String, path: String) {
        self.ui.list_folders(machine, path);
    }

    /// The folder `path` on the machine named `machine` as a project, in
    /// the profile shown.
    #[qslot]
    fn add_project_on(&self, machine: String, path: String) {
        self.ui.send(Command::AddProject { path: path.into(), profile: self.ui.shown_profile(), machine: Some(machine) });
    }

    /// The folder `path` is in: `/a/b` → `/a`.
    #[qslot]
    fn parent_folder(&self, path: String) -> String {
        parent_folder(&path)
    }

    /// Asks Plasma for its activities, for tying profiles to: the session's
    /// `activities`, empty without its activity manager.
    #[qslot]
    fn load_activities(&self) {
        let listed = Value::Array(crate::activities::list().into_iter().map(|activity| json!({ "id": activity.id, "name": activity.name })).collect());
        let mut session = self.session.borrow_mut();
        session.activities = listed;
        session.activities_changed();
    }

    /// The sidebar put away, or brought back, by the user.
    #[qslot]
    fn set_sidebar_hidden(&self, hidden: bool) {
        if self.ui.state.borrow().sidebar_hidden == hidden {
            return;
        }
        self.ui.state.borrow_mut().sidebar_hidden = hidden;
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.sidebar_hidden = hidden;
        session.layout_changed();
    }

    /// The sidebar's width as dragged, in pixels.
    #[qslot]
    fn set_sidebar_width(&self, width: i32) {
        let Ok(width) = u32::try_from(width) else { return };
        if width == 0 || self.ui.state.borrow().sidebar_width == Some(width) {
            return;
        }
        self.ui.state.borrow_mut().sidebar_width = Some(width);
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.sidebar_width = width as i32;
        session.layout_changed();
    }

    /// A provider's limits in the usage meter folded to one line, or opened.
    #[qslot]
    fn set_usage_folded(&self, provider: String, folded: bool) {
        let changed = {
            let mut state = self.ui.state.borrow_mut();
            if folded { state.folded_usage.insert(provider) } else { state.folded_usage.remove(&provider) }
        };
        if !changed {
            return;
        }
        self.ui.save_state();
        let mut session = self.ui.session.borrow_mut();
        session.folded_usage = json!(self.ui.state.borrow().folded_usage);
        session.layout_changed();
    }

    // -- Threads

    /// The user picked a thread: it is shown itself, not one of its subagents.
    #[qslot]
    fn open_thread(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.pick_thread(thread);
        }
    }

    /// Shows the subagent the open thread's call `item` started, in a view
    /// of its own: see `Ui::open_subagent`.
    #[qslot]
    fn open_subagent(&self, item: String) {
        if let Some(item) = id(&item) {
            self.ui.open_subagent(item);
        }
    }

    /// Shows the open thread's task `thread` (a line of the running-work strip).
    #[qslot]
    fn open_task(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.open_task(thread);
        }
    }

    /// Stops the open thread's task `thread`.
    #[qslot]
    fn stop_task(&self, thread: String) {
        let Some(task) = id(&thread) else { return };
        let open = self.ui.open.get();
        let ours = self.ui.threads.borrow().iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| Some(link.parent) == open));
        if ours {
            self.ui.send(Command::Stop { thread: task });
        }
    }

    /// Leaves a subagent's view. Gives the item of the subagent left when
    /// its thread stays shown, for showing its row; empty otherwise.
    #[qslot]
    fn go_back(&self) -> String {
        self.ui.go_back().map(|item| item.to_string()).unwrap_or_default()
    }

    /// An empty chat in a project; the thread is made by its first message.
    #[qslot]
    fn new_thread(&self, project: String) {
        let Some(project) = id(&project) else { return };
        // Scratch is one project for every profile: each has its own new chat.
        let key = match self.ui.shown_profile() {
            Some(profile) if self.ui.scratch.get() == Some(project) => profile,
            _ => project,
        };
        let thread = {
            let threads = self.ui.threads.borrow();
            self.ui.new_threads.borrow_mut().for_project(key, |thread| threads.iter().any(|view| view.thread.id == thread))
        };
        self.ui.open_thread(thread);
        self.ui.new_in.set(Some(project));
        self.ui.refresh_thread();
    }

    /// An empty scratch chat: a folder of its own is made by its first message.
    #[qslot]
    fn new_scratch_chat(&self) {
        if let Some(scratch) = self.ui.scratch.get() {
            self.new_thread(scratch.to_string());
        }
    }

    #[qslot]
    fn close_thread(&self) {
        self.ui.close_thread();
        self.ui.forget_open();
    }

    /// The user's message for the open thread, with the images pasted into
    /// it (`[{mediaType, data}]`), the files attached to it (`[{name, data}]`)
    /// and what is picked for it. A command Kapelle carries out itself
    /// (`/model`, `/effort`, `/clear`, `/rename`) is carried out instead.
    #[qslot]
    fn send(&self, text: String, images: Value, files: Value) {
        let Some(thread) = self.ui.open.get() else { return };
        let images = pasted_images(images);
        let files = attached_files(files);
        let failed = |text: String, message: String, images: &[PastedImage], files: &[AttachedFile]| {
            self.session.borrow_mut().send_failed(text, message, held_images(images), held_files(files));
        };
        // An agent's own subagent shown: it is the thread's, and takes nothing.
        if self.ui.view.borrow().focus().is_some() {
            let reason = self.session.borrow().read_only_reason.clone();
            return failed(text, reason, &images, &files);
        }
        if let Some(local) = local_command(&text) {
            if !images.is_empty() || !files.is_empty() {
                let command = text.split_whitespace().next().unwrap_or_default().to_string();
                let what = if files.is_empty() { "Images" } else { "Attached files" };
                return failed(text, format!("{what} can't go with {command}."), &images, &files);
            }
            return self.run_local(thread, text, local);
        }
        let project = self
            .ui
            .threads
            .borrow()
            .iter()
            .find(|view| view.thread.id == thread)
            .map(|view| view.thread.project)
            .or(self.ui.new_in.get());
        let picked = self.ui.picked.borrow().clone();
        match (project, picked) {
            (Some(project), Some((model, permission_mode))) => {
                let profile = self.ui.shown_profile();
                self.ui.send(Command::Send { thread, project, text, images, files, model, permission_mode, profile });
            }
            _ => failed(text, "Kapelle isn't ready yet.".into(), &images, &files),
        }
    }

    #[qslot]
    fn stop(&self) {
        if let Some(thread) = self.ui.open.get() {
            self.ui.send(Command::Stop { thread });
        }
    }

    /// Stops the open thread's job `job` on its machine; the agent is told
    /// in the job's note.
    #[qslot]
    fn stop_job(&self, job: String) {
        if let (Some(thread), Some(job)) = (self.ui.open.get(), id(&job)) {
            self.ui.send(Command::StopJob { thread, job });
        }
    }

    /// Starts the open thread's job `job` again on its machine, its window
    /// here ("Show me").
    #[qslot]
    fn show_job(&self, job: String) {
        if let (Some(thread), Some(job)) = (self.ui.open.get(), id(&job)) {
            self.ui.send(Command::ShowJob { thread, job });
        }
    }

    /// Shows the output of the open thread's job `job` in the session's
    /// `jobOutputs`, or stops showing it.
    #[qslot]
    fn watch_job(&self, job: String, watch: bool) {
        if let Some(job) = id(&job) {
            self.ui.watch_job(job, watch);
        }
    }

    #[qslot]
    fn settle(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::Settle { thread });
        }
    }

    #[qslot]
    fn unsettle(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::Unsettle { thread });
        }
    }

    #[qslot]
    fn rename_thread(&self, thread: String, title: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::RenameThread { thread, title });
        }
    }

    #[qslot]
    fn regenerate_title(&self, thread: String) {
        if let Some(thread) = id(&thread) {
            self.ui.send(Command::RegenerateTitle { thread });
        }
    }

    #[qslot]
    fn delete_thread(&self, thread: String) {
        let Some(thread) = id(&thread) else { return };
        if self.ui.open.get() == Some(thread) {
            self.close_thread();
        }
        self.ui.send(Command::DeleteThread { thread });
    }

    // -- The chat's rows

    /// Opens or closes a tool call or reasoning.
    #[qslot]
    fn toggle_row(&self, item: String) {
        if let Some(item) = id(&item) {
            let ops = self.ui.view.borrow_mut().toggle(item);
            self.ui.apply(ops);
        }
    }

    /// Shows a tool call's row, opened, wherever it is (`Ui::reveal`).
    #[qslot]
    fn expand_row(&self, item: String) {
        if let Some(item) = id(&item) {
            self.ui.reveal(item);
        }
    }

    /// Where an item's row is in the chat; -1 if it has none.
    #[qslot]
    fn row_index(&self, item: String) -> i32 {
        let view = self.ui.view.borrow();
        let rows = self.ui.chat.borrow().len();
        id(&item).and_then(|item| view.row_of(item)).and_then(|at| rows.checked_sub(at + 1)).map_or(-1, |at| at as i32)
    }

    /// Shows all of a tool's output.
    #[qslot]
    fn show_all(&self, item: String) {
        if let Some(item) = id(&item) {
            let ops = self.ui.view.borrow_mut().show_all(item);
            self.ui.apply(ops);
        }
    }

    /// A message's Markdown, for copying; empty for anything else.
    #[qslot]
    fn message_markdown(&self, item: String) -> String {
        id(&item).and_then(|item| self.ui.view.borrow().markdown_of(item)).unwrap_or_default()
    }

    /// Text selected in the chat, for the middle button to paste.
    #[qslot]
    fn set_selection_clipboard(&self, text: String) {
        crate::clipboard::set_selection(&text);
    }

    /// A row of the chat by its place in the list, as `{kind, text}`: for
    /// copying a selection over rows that are out of view. Null past the end.
    #[qslot]
    fn chat_row(&self, index: i32) -> Value {
        let chat = self.ui.chat.borrow();
        usize::try_from(index).ok().and_then(|at| chat.items().get(at)).map_or(Value::Null, |row| json!({"kind": row.kind, "text": row.text}))
    }

    /// `answers`: an object, by question text, of the labels chosen or one
    /// free text.
    #[qslot]
    fn answer_question(&self, item: String, answers: Value) {
        let (Some(thread), Some(item)) = (self.ui.open.get(), id(&item)) else { return };
        if let Ok(answers) = serde_json::from_value(answers) {
            self.ui.send(Command::AnswerQuestion { thread, item, answers });
        }
    }

    /// The user types the value of the secret `ask` asks for and gives it.
    #[qslot]
    fn give_secret(&self, ask: String, value: String) {
        self.ui.give_secret(&ask, value);
    }

    #[qslot]
    fn refuse_secret(&self, ask: String) {
        if let (Some(thread), Some(ask)) = (self.ui.open.get(), id(&ask)) {
            self.ui.send(Command::RefuseSecret { thread, ask });
        }
    }

    #[qslot]
    fn answer_approval(&self, item: String, allow: bool) {
        if let (Some(thread), Some(item)) = (self.ui.open.get(), id(&item)) {
            self.ui.send(Command::AnswerApproval { thread, item, allow });
        }
    }

    // -- The reader

    /// Opens the file a link means (`src/ui.rs:42`) in the reader; a path
    /// that isn't absolute is in the open thread's project.
    #[qslot]
    fn open_file(&self, target: String) {
        self.ui.read_file(target);
    }

    /// Reads the reader's file again.
    #[qslot]
    fn reload_file(&self) {
        let target = self.ui.reading.borrow().as_ref().map(|(_, _, target)| target.clone());
        if let Some(target) = target {
            self.ui.read_file(target);
        }
    }

    /// A passage of the reader's file as a quote for a message.
    #[qslot]
    fn mention_text(&self, first_line: i32, last_line: i32, selected: String) -> String {
        let display = self.session.borrow().reader_display.clone();
        files::mention(&display, first_line.max(1) as u32, last_line.max(1) as u32, &selected)
    }

    // -- What the next message goes with

    /// `choice`: `{provider, model, options}`.
    #[qslot]
    fn set_model(&self, choice: Value) {
        let Ok(model) = serde_json::from_value::<ModelChoice>(choice) else { return };
        let mode = self.ui.picked.borrow().as_ref().map_or(PermissionMode::FullAccess, |(_, mode)| *mode);
        self.pick(model, mode);
    }

    /// `mode`: `fullAccess`, `acceptEdits` or `ask`.
    #[qslot]
    fn set_permission_mode(&self, mode: String) {
        let Ok(mode) = serde_json::from_value::<PermissionMode>(json!(mode)) else { return };
        let Some(model) = self.ui.picked.borrow().as_ref().map(|(model, _)| model.clone()) else { return };
        self.pick(model, mode);
    }

    // -- Messages waiting their turn

    #[qslot]
    fn send_queued_now(&self, queued: String) {
        if let (Some(thread), Some(queued)) = (self.ui.open.get(), id(&queued)) {
            self.ui.send(Command::SendQueuedNow { thread, queued });
        }
    }

    #[qslot]
    fn remove_queued(&self, queued: String) {
        if let (Some(thread), Some(queued)) = (self.ui.open.get(), id(&queued)) {
            self.ui.send(Command::RemoveQueued { thread, queued });
        }
    }

    /// Takes a waiting message out of the queue and hands back its text,
    /// for editing in the composer.
    #[qslot]
    fn take_queued(&self, queued: String) -> String {
        let text = self
            .ui
            .view
            .borrow()
            .rows()
            .into_iter()
            .find(|row| row.kind == RowKind::Queued && row.item == queued)
            .map(|row| row.text)
            .unwrap_or_default();
        self.remove_queued(queued);
        text
    }

    // -- Importing from T3 Code

    /// Asks for T3 Code's chats; `t3Chats` or `t3Problem` follow. What the
    /// last import said is forgotten.
    #[qslot]
    fn list_t3_chats(&self) {
        {
            let mut session = self.session.borrow_mut();
            if !session.t3_done.is_empty() || !session.t3_problem.is_empty() {
                session.t3_done.clear();
                session.t3_problem.clear();
                session.t3_changed();
            }
        }
        self.ui.send(Command::ListT3Chats);
    }

    /// Imports T3 Code's chats `chats` (their ids, a string array).
    #[qslot]
    fn import_t3_chats(&self, chats: Value) {
        let Ok(chats) = serde_json::from_value::<Vec<String>>(chats) else { return };
        if chats.is_empty() || self.session.borrow().t3_importing {
            return;
        }
        {
            let mut session = self.session.borrow_mut();
            session.t3_importing = true;
            session.t3_progress = import_progress(0, chats.len());
            session.t3_done.clear();
            session.t3_changed();
        }
        self.ui.send(Command::ImportT3Chats { chats, profile: self.ui.shown_profile() });
    }

    // -- Settings

    /// Shows or hides a provider's limits in the usage meter.
    #[qslot]
    fn set_usage_shown(&self, provider: String, shown: bool) {
        self.ui.send(Command::SetUsageShown { provider, shown });
    }

    /// The chat's text size in points; 0 for the system's.
    #[qslot]
    fn set_text_size(&self, size: i32) {
        self.ui.send(Command::SetTextSize { size: u32::try_from(size).ok().filter(|size| *size > 0) });
    }

    /// Files picked or dropped (`file://` URLs), ready for the composer to
    /// hold: `{images: [{mediaType, data, url}], files: [{name, size, data}],
    /// problem}`.
    #[qslot]
    fn attach_files(&self, urls: Value) -> Value {
        let urls = urls.as_array().cloned().unwrap_or_default();
        attach_paths(urls.iter().filter_map(Value::as_str).map(path_from_url), crate::clipboard::image_file)
    }

    /// The files Kapelle was started to attach (`--attach`), once: paths,
    /// for `attachFiles`.
    #[qslot]
    fn take_start_files(&self) -> Value {
        json!(self.ui.attach_first.take())
    }

    /// The clipboard's image, ready for the composer to hold
    /// (`{mediaType, data, url}`); `null` when it holds none.
    #[qslot]
    fn paste_image(&self) -> Value {
        crate::clipboard::image().map_or(Value::Null, pasted_image)
    }

    /// An image of the open thread's project, `target` as its Markdown
    /// wrote it: `{url}` or `{problem}` when it has been read, else `{}`
    /// and `imageReady` follows.
    #[qslot]
    fn image(&self, target: String) -> Value {
        let Some(place) = self.ui.open_place() else { return json!({"problem": "has no project"}) };
        let key = (place, target);
        let known = self.ui.images.borrow().read.get(&key).cloned();
        match known {
            Some(Ok(url)) => json!({"url": url}),
            Some(Err(problem)) => json!({"problem": problem}),
            None => {
                if self.ui.images.borrow_mut().asked.insert(key.clone()) {
                    self.ui.send(Command::ReadImage { project: place.0, thread: place.1, target: key.1 });
                }
                json!({})
            }
        }
    }

    /// `choice`: the `ModelChoice` that writes titles, or null for none.
    #[qslot]
    fn set_title_model(&self, choice: Value) {
        let model = serde_json::from_value::<Option<ModelChoice>>(choice).ok().flatten();
        self.ui.send(Command::SetTitleModel { model });
    }

    /// Stops the service and its agents; returns when they are gone.
    #[qslot]
    fn quit(&self) {
        drop(self.ui.commands.borrow_mut().take());
    }
}

impl Backend {
    /// Carries out a command Kapelle takes itself. What can't be done is
    /// said, and the text goes back into the composer.
    fn run_local(&self, thread: Id, text: String, local: Local) {
        let refuse = |message: String| self.session.borrow_mut().send_failed(text.clone(), message, json!([]), json!([]));
        let picked = self.ui.picked.borrow().clone();
        let exists = self.ui.threads.borrow().iter().any(|view| view.thread.id == thread);
        match local {
            Local::Model(name) | Local::Effort(name) if name.is_empty() => {
                self.session.borrow_mut().picker_requested("model".into());
            }
            Local::Model(name) => {
                let Some((current, mode)) = picked else { return refuse("Kapelle isn't ready yet.".into()) };
                let providers = self.ui.providers.borrow().clone();
                let wanted = name.to_lowercase();
                let found = providers.iter().filter(|provider| provider.id == current.provider).flat_map(|provider| &provider.models).find(
                    |model| model.id.to_lowercase() == wanted || model.name.to_lowercase() == wanted,
                );
                let Some(model) = found else { return refuse(format!("There is no model called “{name}”.")) };
                // What is picked now stays where the model has it.
                let options = model
                    .options
                    .iter()
                    .filter_map(|option| {
                        let now = current.options.get(&option.id).filter(|value| option.values.contains(value));
                        now.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
                    })
                    .collect();
                self.pick(ModelChoice { provider: current.provider.clone(), model: model.id.clone(), options }, mode);
            }
            Local::Effort(level) => {
                let Some((mut current, mode)) = picked else { return refuse("Kapelle isn't ready yet.".into()) };
                let providers = self.ui.providers.borrow().clone();
                let option = providers
                    .iter()
                    .filter(|provider| provider.id == current.provider)
                    .flat_map(|provider| &provider.models)
                    .find(|model| model.id == current.model)
                    .and_then(|model| model.options.iter().find(|option| option.id == "effort"));
                let Some(option) = option else { return refuse("This model has no effort to set.".into()) };
                let Some(value) = option.values.iter().find(|value| value.eq_ignore_ascii_case(&level)) else {
                    return refuse(format!("The effort can be {}.", option.values.join(", ")));
                };
                current.options.insert("effort".into(), value.clone());
                self.pick(current, mode);
            }
            Local::Clear => match self.ui.open_project() {
                Some(project) => self.new_thread(project.to_string()),
                None => refuse("This thread has no project.".into()),
            },
            Local::Rename(title) if title.is_empty() => refuse("Say the new name after /rename.".into()),
            Local::Rename(_) if !exists => refuse("A thread can be renamed once it has a message.".into()),
            Local::Rename(title) => self.ui.send(Command::RenameThread { thread, title }),
        }
    }

    /// The model and mode for the open thread's next message.
    fn pick(&self, model: ModelChoice, permission_mode: PermissionMode) {
        *self.ui.picked.borrow_mut() = Some((model.clone(), permission_mode));
        let exists = self.ui.open.get().filter(|thread| self.ui.threads.borrow().iter().any(|view| view.thread.id == *thread));
        match exists {
            // The service keeps it with the thread, and says so in the sidebar.
            Some(thread) => self.ui.send(Command::SetThreadOptions { thread, model, permission_mode }),
            None => {
                let mut session = self.session.borrow_mut();
                session.model = serde_json::to_value(model).unwrap_or_default();
                session.permission_mode = permission_name(permission_mode);
                session.options_changed();
            }
        }
    }
}
