//! What the backend and the pump share: what the window knows, and how it changes what QML shows.

use super::*;

// ---- What the backend and the pump share

/// The state both sides of the bridge work on: `Backend` when QML calls,
/// `Pump` when the service says something.
pub(super) struct Ui {
    pub(super) session: Rc<RefCell<Session>>,
    pub(super) sidebar: Rc<RefCell<SidebarModel>>,
    pub(super) chat: Rc<RefCell<ChatModel>>,
    pub(super) reader: Rc<RefCell<ReaderModel>>,
    /// The file the reader asked for last, and in which project; an answer
    /// to an earlier asking is dropped.
    pub(super) reading: RefCell<Option<(Id, Id, String)>>,
    /// Open this file once a thread is open (`--open-file`).
    pub(super) open_file: RefCell<Option<String>>,
    /// Send this once a thread is open (`--send`).
    pub(super) send_first: RefCell<Option<String>>,
    /// Files the first composer shown holds (`--attach`).
    pub(super) attach_first: RefCell<Vec<String>>,
    /// When the thread being opened was asked for, to say how long it took.
    pub(super) opening: Cell<Option<std::time::Instant>>,
    /// The open thread as rows.
    pub(super) view: RefCell<ChatView>,
    pub(super) open: Cell<Option<Id>>,
    /// Where going back from a subagent's view leads; one step only.
    pub(super) back: Cell<Option<Back>>,
    /// The subagent to show once the thread being opened has its rows.
    pub(super) focus_when_open: Cell<Option<Id>>,
    /// The project of the open thread while it is new.
    pub(super) new_in: Cell<Option<Id>>,
    /// The project kept for scratch chats, made or not.
    pub(super) scratch: Cell<Option<Id>>,
    /// This computer's id, as the service last said.
    pub(super) here: Cell<Option<Id>>,
    pub(super) new_threads: RefCell<NewThreads>,
    pub(super) projects: RefCell<Vec<Project>>,
    pub(super) threads: RefCell<Vec<ThreadView>>,
    /// What is kept in `ui.json`: the folds, the sidebar's, the profile shown.
    pub(super) state: RefCell<UiState>,
    /// Plasma's current activity, as last heard.
    pub(super) activity: RefCell<Option<String>>,
    /// The profile was picked by the activity at start, once profiles were known.
    pub(super) activity_applied: Cell<bool>,
    /// The service has said which threads there are.
    pub(super) sidebar_known: Cell<bool>,
    /// A new thread, not sent to yet, open in a profile when another was
    /// shown: by profile, the thread and its project. Kept while Kapelle runs.
    pub(super) unsent_open: RefCell<HashMap<Id, (Id, Id)>>,
    /// What the sidebar is narrowed to; empty for nothing.
    pub(super) filter: RefCell<String>,
    pub(super) ui_file: PathBuf,
    pub(super) settings: RefCell<Option<SettingsView>>,
    /// The model and mode the next message of the open thread goes with.
    pub(super) picked: RefCell<Option<(ModelChoice, PermissionMode)>>,
    /// Open the thread last active when the threads first arrive.
    pub(super) open_newest: Cell<bool>,
    pub(super) commands: RefCell<Option<Handle>>,
    pub(super) providers: RefCell<Vec<ProviderInfo>>,
    /// The commands the agent takes, by project, as last listed; and the
    /// projects they were asked for.
    pub(super) slash: RefCell<HashMap<Id, Vec<SlashCommand>>>,
    pub(super) slash_asked: RefCell<std::collections::HashSet<Id>>,
    /// What each thread's agent runs in the background.
    pub(super) background: RefCell<HashMap<Id, Vec<BackgroundTask>>>,
    /// The secrets each thread's agent waits on, as the service last said.
    pub(super) secrets: RefCell<HashMap<Id, Vec<SecretAsk>>>,
    /// The tool each task used last, as its parent's strip said while it
    /// ran: its row in its parent says so after.
    pub(super) task_tools: RefCell<HashMap<Id, String>>,
    pub(super) images: RefCell<Images>,
    /// T3 Code's chats as last listed, for naming those an import failed.
    pub(super) t3_chats: RefCell<Vec<ChatInfo>>,
    /// The other machines, as the service last said.
    pub(super) machines: RefCell<Vec<MachineView>>,
    /// Each machine's last Test, by its name: `None` while it runs.
    pub(super) tests: RefCell<HashMap<String, Option<Tested>>>,
    /// The folders last asked for, by request: an answer to an earlier
    /// asking is dropped.
    pub(super) folders_asked: Cell<Option<Id>>,
    /// The output of the open thread's jobs shown, by job: see the
    /// session's `job_outputs`.
    pub(super) job_outputs: RefCell<HashMap<Id, String>>,
    /// Whether the chat is seen, as QML last said: the window has the focus
    /// and no layer (the reader, the settings) is over the chat.
    pub(super) window_active: Cell<bool>,
    /// The threads whose notification is up, and what it says.
    pub(super) notified: RefCell<HashMap<Id, NotifyKind>>,
    /// In the tests: the token the window was last asked to come forward with.
    #[cfg(test)]
    pub(super) shown_with_token: RefCell<Option<String>>,
    /// In the tests: the commands sent, in order.
    #[cfg(test)]
    pub(super) sent: RefCell<Vec<Command>>,
}

/// A place in the window going back from a subagent's view returns to: a
/// thread, and the subagent shown in it, if one was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Back {
    pub(super) thread: Id,
    pub(super) focus: Option<Id>,
}

/// Where an image is looked for: a project, and a thread of it that has a
/// folder of its own.
pub(super) type Place = (Id, Option<Id>);

/// Images agents showed, as read: kept while Kapelle runs, up to a size,
/// so that scrolling past one doesn't read its file again.
#[derive(Default)]
pub(super) struct Images {
    /// By place and address: the URL to show, or why there is none.
    pub(super) read: HashMap<(Place, String), Result<String, String>>,
    /// Oldest first, for letting go of the oldest.
    pub(super) order: VecDeque<(Place, String)>,
    pub(super) bytes: usize,
    pub(super) asked: std::collections::HashSet<(Place, String)>,
}

/// How much image data is kept, as `data:` URLs.
pub(super) const IMAGE_CACHE_BYTES: usize = 96 * 1024 * 1024;

/// How much of a job's output the window keeps, in bytes: what the service
/// sends first when it is asked for.
pub(super) const SHOWN_OUTPUT: usize = 64 * 1024;

/// Cuts `text` to its last `max` bytes or a few fewer, between characters.
pub(super) fn keep_tail(text: &mut String, max: usize) {
    if text.len() > max {
        let cut = text.ceil_char_boundary(text.len() - max);
        text.drain(..cut);
    }
}

impl Images {
    pub(super) fn keep(&mut self, key: (Place, String), result: Result<String, String>) {
        self.asked.remove(&key);
        self.bytes += result.as_ref().map_or(0, String::len);
        if let Some(old) = self.read.insert(key.clone(), result) {
            self.bytes -= old.as_ref().map_or(0, String::len);
            self.order.retain(|known| *known != key);
        }
        self.order.push_back(key);
        while self.bytes > IMAGE_CACHE_BYTES && self.order.len() > 1 {
            if let Some(oldest) = self.order.pop_front()
                && let Some(gone) = self.read.remove(&oldest)
            {
                self.bytes -= gone.as_ref().map_or(0, String::len);
            }
        }
    }
}

/// The images the composer holds, as it hands them over; what isn't one
/// is passed over.
pub(super) fn pasted_images(held: Value) -> Vec<PastedImage> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|image| serde_json::from_value(image).ok()).collect()
}

/// An image as the composer holds it: what is sent, and a `data:` URL to
/// show it with.
pub(super) fn held_image(media_type: &str, data: &str) -> Value {
    json!({"url": format!("data:{media_type};base64,{data}"), "mediaType": media_type, "data": data})
}

/// Images handed back to the composer.
pub(super) fn held_images(images: &[PastedImage]) -> Value {
    images.iter().map(|image| held_image(&image.media_type, &image.data)).collect()
}

/// The files the composer holds, as it hands them over; what isn't one is
/// passed over.
pub(super) fn attached_files(held: Value) -> Vec<AttachedFile> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|file| serde_json::from_value(file).ok()).collect()
}

/// A file as the composer holds it: what is sent, and its size to show.
pub(super) fn held_file(name: &str, size: u64, data: String) -> Value {
    json!({"name": name, "size": attached::size_text(size), "data": data})
}

/// Files handed back to the composer.
pub(super) fn held_files(files: &[AttachedFile]) -> Value {
    files
        .iter()
        .map(|file| {
            let padding = file.data.bytes().rev().take_while(|byte| *byte == b'=').count();
            held_file(&file.name, (file.data.len() / 4 * 3).saturating_sub(padding) as u64, file.data.clone())
        })
        .collect()
}

/// Files picked or dropped for a message, as the composer holds them:
/// `{images, files, problem}`. Those `image` encodes are images, as if
/// pasted; any other file is read whole, unless it is a folder, too large
/// or can't be read, which `problem` says, a line each.
pub(super) fn attach_paths(paths: impl IntoIterator<Item = PathBuf>, image: impl Fn(&Path) -> Option<crate::clipboard::Encoded>) -> Value {
    let (mut images, mut files, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        // Nothing but a file is read: a pipe or a device could never end.
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => problems.push(format!("{name} is a folder; attach the files in it instead.")),
            Ok(metadata) if !metadata.is_file() => problems.push(format!("{name} isn't a file Kapelle can attach.")),
            Ok(_) if let Some(encoded) = image(&path) => images.push(pasted_image(encoded)),
            Ok(metadata) if metadata.len() > attached::MAX_BYTES as u64 => problems.push(format!(
                "{name} is too large to attach ({}; {} at most).",
                attached::size_text(metadata.len()),
                attached::size_text(attached::MAX_BYTES as u64)
            )),
            Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            Ok(_) => match std::fs::read(&path) {
                Ok(bytes) => files.push(held_file(&name, bytes.len() as u64, files::base64(&bytes))),
                Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            },
        }
    }
    json!({"images": images, "files": files, "problem": problems.join("\n")})
}

/// An image off the clipboard, as the composer holds it.
pub(super) fn pasted_image(encoded: crate::clipboard::Encoded) -> Value {
    held_image(&encoded.media_type, &files::base64(&encoded.bytes))
}

/// What an image that can't be shown says instead.
pub(super) fn image_problem(body: &ImageBody) -> String {
    match body {
        ImageBody::Image { .. } => String::new(),
        ImageBody::NotImage => "isn't an image Kapelle can show".into(),
        ImageBody::TooLarge { bytes } => format!("is too large to show ({} MB)", bytes / 1_000_000),
        ImageBody::Missing => "isn't there".into(),
        ImageBody::Unreadable { message } => format!("can't be read: {message}"),
    }
}

/// How far an import is.
pub(super) fn import_progress(done: usize, total: usize) -> String {
    format!("Importing {done} of {total}…")
}

/// How an import went: how many chats came in, then each that didn't and
/// why. A chat that couldn't be read at all is named by its T3 id; it is
/// called by its title when the list has it.
pub(super) fn import_done(imported: usize, failed: &[ImportFailure], listed: &[ChatInfo]) -> String {
    let mut text = format!("Imported {imported} {}", if imported == 1 { "chat" } else { "chats" });
    for failure in failed {
        let title = listed.iter().find(|chat| chat.id == failure.title).map_or(&failure.title, |chat| &chat.title);
        text.push_str(&format!("\n{title}: {}", failure.message));
    }
    text
}

/// What a machine's Test found, as the Machines page shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tested {
    pub(super) lines: Vec<String>,
    /// Why it couldn't be asked; empty when it was.
    pub(super) problem: String,
}

/// What a Test of the machine named `name` found, a line each.
pub(super) fn test_lines(name: &str, check: &MachineCheck) -> Vec<String> {
    let gpus = if check.gpus.is_empty() { "no GPU found".to_owned() } else { check.gpus.join(", ") };
    let lingering = if check.lingering { "Lingering: on" } else { "Lingering: off — work there stops when you log out of it" };
    let waypipe = match (check.waypipe_here, check.waypipe_there) {
        (_, None) => format!("waypipe on {name}: unknown (its Kapelle is older)"),
        (true, Some(true)) => "waypipe: on both".to_owned(),
        (true, Some(false)) => "waypipe: only on this computer".to_owned(),
        (false, Some(true)) => format!("waypipe: only on {name}"),
        (false, Some(false)) => "waypipe: on neither".to_owned(),
    };
    vec![
        format!("Kapelle {}", check.kapelle),
        format!("{}, {} CPUs, {gpus}", check.os, check.cpus),
        format!("Machine id {}", check.id),
        lingering.to_owned(),
        waypipe,
        kapelle_core::machine::screen_report(name, check.screen_there, &check.screen_missing),
    ]
}

/// The session's `machines`: `[{name, ssh, data, connected, linked, refused,
/// since, reason, lingering, jobsRunning, projects, testing, test,
/// otherIdAnswered}]`, each
/// with the titles of its projects and its last Test (`{lines, problem}`,
/// or null). `here`: this computer's id, if known; a machine that is this
/// computer has none of its projects (as the service says when removing).
pub(super) fn machines_shown(machines: &[MachineView], projects: &[Project], here: Option<Id>, tests: &HashMap<String, Option<Tested>>) -> Value {
    let shown = machines.iter().map(|machine| {
        let titles: Vec<&str> = match machine.id {
            Some(id) if Some(id) != here => projects.iter().filter(|project| project.machine == id).map(|project| project.title.as_str()).collect(),
            _ => Vec::new(),
        };
        let test = tests.get(&machine.name);
        json!({
            "name": machine.name,
            "ssh": machine.ssh,
            "data": machine.data.as_deref().unwrap_or_default(),
            "connected": machine.connected,
            "linked": machine.linked,
            "refused": machine.refused,
            "since": machine.since,
            "reason": machine.reason.as_deref().unwrap_or_default(),
            "lingering": machine.lingering,
            "jobsRunning": machine.jobs_running,
            "projects": titles,
            "testing": matches!(test, Some(None)),
            "test": test.and_then(Option::as_ref).map(|tested| json!({ "lines": tested.lines, "problem": tested.problem })),
            "otherIdAnswered": machine.other_id_answered,
        })
    });
    Value::Array(shown.collect())
}

/// The session's `folders`.
pub(super) fn folders_shown(request: Option<Id>, machine: &str, path: &str, folders: &[String], problem: &str, waiting: bool) -> Value {
    json!({
        "request": request.map(|request| request.to_string()).unwrap_or_default(),
        "machine": machine,
        "path": path,
        "folders": folders,
        "problem": problem,
        "waiting": waiting,
    })
}

/// The folder `path` is in, on any machine: `/a/b` is in `/a`, `/a` and
/// `/` in `/`. A path with nowhere to go up to (`~`) is its own.
pub(super) fn parent_folder(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(at) => match trimmed[..at].trim_end_matches('/') {
            "" => "/".to_owned(),
            parent => parent.to_owned(),
        },
        // `/` itself.
        None if path.starts_with('/') => "/".to_owned(),
        None => trimmed.to_owned(),
    }
}

/// A command Kapelle carries out itself, so that what it shows stays true.
#[derive(Debug, PartialEq)]
pub(super) enum Local {
    Model(String),
    Effort(String),
    Clear,
    Rename(String),
}

/// `text` as one of the commands Kapelle carries out itself, if it is one.
pub(super) fn local_command(text: &str) -> Option<Local> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    let (name, argument) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(name, argument)| (name, argument.trim()));
    let argument = argument.to_string();
    match name {
        "model" => Some(Local::Model(argument)),
        "effort" => Some(Local::Effort(argument)),
        "clear" if argument.is_empty() => Some(Local::Clear),
        "rename" => Some(Local::Rename(argument)),
        _ => None,
    }
}

impl Ui {
    /// Nothing known yet, and no service to send to.
    pub(super) fn new(
        session: Rc<RefCell<Session>>,
        sidebar: Rc<RefCell<SidebarModel>>,
        chat: Rc<RefCell<ChatModel>>,
        reader: Rc<RefCell<ReaderModel>>,
        ui_file: PathBuf,
    ) -> Ui {
        let state = load_state(&ui_file);
        {
            let mut session = session.borrow_mut();
            session.sidebar_hidden = state.sidebar_hidden;
            session.sidebar_width = state.sidebar_width.map_or(0, |width| width as i32);
            session.folded_usage = json!(state.folded_usage);
            session.show_claude_usage = true;
            session.show_codex_usage = true;
            session.show_antigravity_usage = true;
            session.profiles = json!([]);
            session.activities = json!([]);
            session.profile_settings = json!([]);
            session.machines = json!([]);
            session.folders = folders_shown(None, "", "", &[], "", false);
            session.pc_jobs = json!([]);
            session.job_outputs = json!({});
            session.remote_access = json!({});
        }
        Ui {
            session,
            sidebar,
            chat,
            reader,
            reading: RefCell::default(),
            open_file: RefCell::default(),
            send_first: RefCell::default(),
            attach_first: RefCell::default(),
            opening: Cell::new(None),
            view: RefCell::new(ChatView::new("")),
            open: Cell::new(None),
            back: Cell::new(None),
            focus_when_open: Cell::new(None),
            new_in: Cell::new(None),
            scratch: Cell::new(None),
            here: Cell::new(None),
            new_threads: RefCell::default(),
            projects: RefCell::default(),
            threads: RefCell::default(),
            state: RefCell::new(state),
            activity: RefCell::default(),
            activity_applied: Cell::new(false),
            sidebar_known: Cell::new(false),
            unsent_open: RefCell::default(),
            filter: RefCell::default(),
            ui_file,
            settings: RefCell::default(),
            picked: RefCell::default(),
            open_newest: Cell::new(false),
            commands: RefCell::default(),
            providers: RefCell::default(),
            slash: RefCell::default(),
            slash_asked: RefCell::default(),
            background: RefCell::default(),
            secrets: RefCell::default(),
            task_tools: RefCell::default(),
            images: RefCell::default(),
            t3_chats: RefCell::default(),
            machines: RefCell::default(),
            tests: RefCell::default(),
            folders_asked: Cell::new(None),
            job_outputs: RefCell::default(),
            window_active: Cell::new(false),
            notified: RefCell::default(),
            #[cfg(test)]
            shown_with_token: RefCell::default(),
            #[cfg(test)]
            sent: RefCell::default(),
        }
    }

    pub(super) fn send(&self, command: Command) {
        #[cfg(test)]
        self.sent.borrow_mut().push(command.clone());
        if let Some(service) = &*self.commands.borrow() {
            service.send(command);
        }
    }

    /// Something the service said.
    pub(super) fn handle(&self, event: UiEvent) {
        match event {
            UiEvent::Opened { thread, view } => {
                if self.open.get() == Some(thread) {
                    let mut view = *view;
                    let running = self.threads.borrow().iter().any(|known| known.thread.id == thread && known.turn_running);
                    view.set_running(running);
                    // Its rows were built without the agents' names, or how its tasks are.
                    view.set_speakers(self.speakers());
                    view.set_tasks(self.task_states());
                    // Back to a subagent's view in it.
                    let focus = self.focus_when_open.take();
                    if focus.is_some() {
                        view.set_focus(focus);
                    }
                    *self.view.borrow_mut() = view;
                    self.reset_chat();
                    if focus.is_some() {
                        self.refresh_thread();
                    }
                    self.refresh_background();
                    if let Some(asked) = self.opening.take() {
                        log::debug!("thread opened: {} rows in {:?}", self.view.borrow().rows().len(), asked.elapsed());
                    }
                }
            }
            UiEvent::File { request, path, display, line, markdown, body, rows } => {
                let Some(project) = self.reading.borrow().as_ref().filter(|(asked, ..)| *asked == request).map(|(_, project, _)| *project) else {
                    return;
                };
                let remote = self.on_another_machine(project);
                {
                    let mut reader = self.reader.borrow_mut();
                    reader.stage(rows.into_iter().enumerate().map(|(index, row)| ReaderItem::new(index, row)).collect());
                    reader.reset();
                }
                let mut session = self.session.borrow_mut();
                session.reader_display = display;
                session.reader_path = path.display().to_string();
                session.reader_line = line.map_or(0, |line| line as i32);
                session.reader_markdown = markdown;
                session.reader_remote = remote;
                session.reader_message.clear();
                session.reader_text.clear();
                session.reader_image.clear();
                session.reader_state = match body {
                    FileBody::Text { text } => {
                        session.reader_text = text;
                        "text"
                    }
                    FileBody::Image { url } => {
                        session.reader_image = url;
                        "image"
                    }
                    FileBody::NotText => "notText",
                    FileBody::NotImage => "notImage",
                    FileBody::TooLarge { .. } => "tooLarge",
                    FileBody::Missing => "missing",
                    FileBody::Unreadable { message } => {
                        session.reader_message = message;
                        "unreadable"
                    }
                }
                .into();
                session.reader_changed();
                session.file_opened();
            }
            UiEvent::Instance(request) => {
                let activation_token = match request {
                    instance::Request::Show { activation_token } => activation_token,
                    // `--add-project`: added to the profile asked for (`--in`), else
                    // the one shown, as from the window. The window comes up to
                    // show the project, or what went wrong.
                    instance::Request::AddProject { machine, path, profile, activation_token } => {
                        self.send(Command::AddProject { path: path.into(), profile: profile.or_else(|| self.shown_profile()), machine: Some(machine) });
                        activation_token
                    }
                };
                self.show_window(activation_token);
            }
            UiEvent::Service(event) => self.service_event(event),
        }
    }

    /// Asks QML to show the window and bring it forward, with the token the
    /// desktop gave for it, if any.
    pub(super) fn show_window(&self, activation_token: Option<String>) {
        // The tests look at the token here: the environment is the whole
        // process's, and other tests read it at the same time.
        #[cfg(test)]
        self.shown_with_token.replace(activation_token);
        #[cfg(not(test))]
        if let Some(token) = activation_token {
            // QML shows and activates the window right after this.
            // SAFETY: on the Qt thread, read and unset by Qt there.
            unsafe { std::env::set_var("XDG_ACTIVATION_TOKEN", token) };
        }
        self.session.borrow_mut().show_requested();
    }

    /// The thread's notification is shown, unless the chat is seen and shows
    /// that thread: then the user is looking at it.
    pub(super) fn notify(&self, thread: Id, kind: NotifyKind, title: String, body: String) {
        if self.window_active.get() && self.open.get() == Some(thread) {
            return;
        }
        self.notified.borrow_mut().insert(thread, kind);
        self.session.borrow_mut().notify(thread.to_string(), kind.event_id().into(), title, body);
    }

    /// Closes the thread's notification, if one is up.
    pub(super) fn unnotify(&self, thread: Id) {
        if self.notified.borrow_mut().remove(&thread).is_some() {
            self.session.borrow_mut().unnotify(thread.to_string());
        }
    }

    /// The notifications that no longer say anything true: a thread that
    /// stopped waiting, or is gone.
    pub(super) fn close_stale_notifications(&self) {
        let stale: Vec<Id> = {
            let threads = self.threads.borrow();
            self.notified
                .borrow()
                .iter()
                .filter(|(thread, kind)| match threads.iter().find(|view| view.thread.id == **thread) {
                    Some(view) => **kind == NotifyKind::Waiting && !view.needs_user,
                    None => true,
                })
                .map(|(thread, _)| *thread)
                .collect()
        };
        for thread in stale {
            self.unnotify(thread);
        }
    }

    /// The chat came into view or went out of it (the window gained or lost
    /// the focus, a layer went from over it or came): what it shows is seen
    /// now, or not.
    pub(super) fn set_window_active(&self, active: bool) {
        self.window_active.set(active);
        if let (true, Some(open)) = (active, self.open.get()) {
            self.unnotify(open);
        }
    }

    /// A notification was clicked: Kapelle comes forward on its thread, in
    /// its profile. A thread deleted since only brings the window forward.
    pub(super) fn open_notified(&self, thread: Id, token: Option<String>) {
        // Its notification is done with: picking the thread closes it. The
        // thread the profile had open, opened on the way, keeps its own.
        if self.exists(thread) {
            if let Some(profile) = self.profile_of_thread(thread) {
                self.show_profile(profile);
            }
            self.pick_thread(thread);
        }
        self.show_window(token);
    }

    pub(super) fn service_event(&self, event: Event) {
        let open = self.open.get();
        match event {
            Event::Sidebar { projects, threads, scratch, here } => {
                // The open thread's parent, if it is a task.
                let parent = open.and_then(|open| self.threads.borrow().iter().find(|view| view.thread.id == open)?.thread.task.as_ref().map(|task| task.parent));
                self.scratch.set(scratch);
                self.here.set(here);
                *self.projects.borrow_mut() = projects;
                *self.threads.borrow_mut() = threads;
                self.sidebar_known.set(true);
                // A machine's projects are named on the Machines page.
                self.refresh_machines();
                self.apply_start_activity();
                self.refresh_sidebar();
                self.refresh_tasks();
                self.close_stale_notifications();
                // The task shown was deleted: its parent is shown, or with that
                // gone too nothing, never a view of nothing.
                if let (Some(open), Some(parent)) = (open, parent)
                    && !self.exists(open)
                {
                    if self.exists(parent) {
                        self.open_thread(parent);
                    } else {
                        self.close_thread();
                        self.forget_open();
                    }
                    return;
                }
                if self.open_newest.take() {
                    let newest = self.threads.borrow().iter().max_by_key(|view| view.thread.last_activity_at).map(|view| view.thread.id);
                    if let Some(newest) = newest {
                        self.open_thread(newest);
                        if let Some(target) = self.open_file.take() {
                            self.read_file(target);
                        }
                        let first = self.send_first.take();
                        let known = self.threads.borrow().iter().find(|view| view.thread.id == newest).map(|view| view.thread.clone());
                        if let (Some(text), Some(known)) = (first, known) {
                            self.send(Command::Send {
                                thread: known.id,
                                project: known.project,
                                text,
                                images: Vec::new(),
                                files: Vec::new(),
                                model: known.model,
                                permission_mode: known.permission_mode,
                                profile: None,
                            });
                        }
                        return;
                    }
                }
                self.refresh_thread();
            }
            // Its rows were built on the service's thread: see `Opened`.
            Event::ThreadOpened { .. } => {}
            Event::ItemAdded { item } if Some(item.thread) == open => {
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_added(item);
                self.apply(ops);
                // A subagent of the agent's own may wait for the user now.
                if asks {
                    self.refresh_background();
                }
            }
            Event::ItemChanged { item } if Some(item.thread) == open => {
                // The subagent shown is titled by its call.
                let focused = self.view.borrow().focus() == Some(item.id);
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_changed(item);
                self.apply(ops);
                if focused {
                    self.refresh_thread();
                }
                if asks {
                    self.refresh_background();
                }
            }
            Event::TextAppended { thread, item, delta } if Some(thread) == open => {
                let ops = self.view.borrow_mut().text_appended(item, &delta);
                self.apply(ops);
            }
            Event::QueueChanged { thread, queue } if Some(thread) == open => {
                let ops = self.view.borrow_mut().queue_changed(queue);
                self.apply(ops);
            }
            Event::ItemAdded { .. } | Event::ItemChanged { .. } | Event::TextAppended { .. } | Event::QueueChanged { .. } => {}
            Event::Providers { providers } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.providers = serde_json::to_value(&providers).unwrap_or_default();
                    session.providers_changed();
                }
                *self.providers.borrow_mut() = providers;
                self.refresh_read_only();
                self.refresh_subagent();
                self.refresh_speakers();
                self.refresh_tasks();
            }
            Event::Settings { settings } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.title_model = serde_json::to_value(&settings.title_model).unwrap_or_default();
                    session.text_size = settings.text_size.map_or(0, |size| size as i32);
                    session.show_claude_usage = settings.show_claude_usage;
                    session.show_codex_usage = settings.show_codex_usage;
                    session.show_antigravity_usage = settings.show_antigravity_usage;
                    session.settings_changed();
                    let listed = serde_json::to_value(&settings.profiles).unwrap_or_default();
                    if session.profile_settings != listed {
                        session.profile_settings = listed;
                        session.profile_settings_changed();
                    }
                }
                *self.settings.borrow_mut() = Some(settings);
                self.refresh_thread();
                self.apply_start_activity();
                self.refresh_sidebar();
            }
            Event::SendFailed { thread, text, message, images, files } => {
                if Some(thread) == open {
                    self.session.borrow_mut().send_failed(text, message, held_images(&images), held_files(&files));
                } else {
                    self.set_problem(message);
                }
            }
            Event::Problem { message } => self.set_problem(message),
            // Its rows were built on the service's thread: see `File`.
            Event::FileOpened { .. } => {}
            Event::ImageRead { project, thread, target, body } => {
                let result = match &body {
                    ImageBody::Image { url } => Ok(url.clone()),
                    other => Err(image_problem(other)),
                };
                let (url, problem) = match &result {
                    Ok(url) => (url.clone(), String::new()),
                    Err(problem) => (String::new(), problem.clone()),
                };
                let key = ((project, thread), target.clone());
                // Another machine's image may be read once it is back: a
                // failure isn't kept, and it is asked again when next shown.
                if result.is_err() && self.on_another_machine(project) {
                    self.images.borrow_mut().asked.remove(&key);
                } else {
                    self.images.borrow_mut().keep(key, result);
                }
                if self.open_place() == Some((project, thread)) {
                    self.session.borrow_mut().image_ready(target, url, problem);
                }
            }
            Event::Commands { project, commands } => {
                self.slash.borrow_mut().insert(project, commands);
                self.refresh_commands();
            }
            Event::Background { thread, tasks } => {
                {
                    let mut tools = self.task_tools.borrow_mut();
                    for task in tasks.iter().filter(|task| task.kind == "task" && !task.last_tool.is_empty()) {
                        if let Some(task_thread) = id(&task.id) {
                            tools.insert(task_thread, task.last_tool.clone());
                        }
                    }
                }
                if tasks.is_empty() {
                    self.background.borrow_mut().remove(&thread);
                } else {
                    self.background.borrow_mut().insert(thread, tasks);
                }
                if open == Some(thread) {
                    self.refresh_tasks();
                    self.refresh_background();
                }
            }
            Event::T3Chats { chats } => {
                {
                    let mut session = self.session.borrow_mut();
                    session.t3_chats = serde_json::to_value(&chats).unwrap_or_default();
                    session.t3_problem.clear();
                    session.t3_changed();
                }
                *self.t3_chats.borrow_mut() = chats;
            }
            Event::T3Unavailable { message } => {
                self.t3_chats.borrow_mut().clear();
                let mut session = self.session.borrow_mut();
                session.t3_chats = json!([]);
                session.t3_problem = message;
                session.t3_changed();
            }
            Event::T3ImportProgress { done, total } => {
                let mut session = self.session.borrow_mut();
                session.t3_importing = true;
                session.t3_progress = import_progress(done, total);
                session.t3_changed();
            }
            Event::T3ImportDone { imported, failed } => {
                let done = import_done(imported, &failed, &self.t3_chats.borrow());
                {
                    let mut session = self.session.borrow_mut();
                    session.t3_importing = false;
                    session.t3_progress.clear();
                    session.t3_done = done;
                    session.t3_changed();
                }
                // The list again, with the chats just imported marked.
                self.send(Command::ListT3Chats);
            }
            Event::Machines { machines } => {
                self.follow_tests(&machines);
                *self.machines.borrow_mut() = machines;
                self.refresh_machines();
                // Their projects and the open thread say which are away.
                self.refresh_sidebar();
                self.refresh_thread_machine();
            }
            Event::MachineTested { name, check, problem } => {
                let tested = match check {
                    Some(check) => Tested { lines: test_lines(&name, &check), problem: String::new() },
                    None => Tested { lines: Vec::new(), problem: problem.unwrap_or_default() },
                };
                self.tests.borrow_mut().insert(name, Some(tested));
                self.refresh_machines();
            }
            Event::Folders { request, machine, path, folders, problem } => {
                if self.folders_asked.get() == Some(request) {
                    self.show_folders(folders_shown(Some(request), &machine, &path, &folders, problem.as_deref().unwrap_or_default(), false));
                }
            }
            Event::JobOutput { thread, job, text } if Some(thread) == open => {
                // Only while it is shown: what was sent before it was
                // hidden may still come.
                let kept = match self.job_outputs.borrow_mut().get_mut(&job) {
                    Some(shown) => {
                        shown.push_str(&text);
                        keep_tail(shown, SHOWN_OUTPUT);
                        true
                    }
                    None => false,
                };
                if kept {
                    self.refresh_job_outputs();
                }
            }
            Event::JobOutput { .. } => {}
            Event::Notify { thread, kind, title, body } => self.notify(thread, kind, title, body),
            Event::RemoteAccess { view } => {
                let mut session = self.session.borrow_mut();
                session.remote_access = serde_json::to_value(view).unwrap_or_default();
                session.remote_access_changed();
            }
            Event::RemoteHost { name, connected, reason } => {
                let mut session = self.session.borrow_mut();
                session.remote_state = if connected {
                    String::new()
                } else {
                    format!("Not connected to {name}: {}. Trying again…", reason.unwrap_or_default().trim_end_matches('.'))
                };
                session.remote_host = name;
                session.remote_host_changed();
            }
            Event::Secrets { thread, asks } => {
                if asks.is_empty() {
                    self.secrets.borrow_mut().remove(&thread);
                } else {
                    self.secrets.borrow_mut().insert(thread, asks);
                }
                if open == Some(thread) {
                    self.refresh_secrets();
                }
            }
            Event::Usage { usage } => {
                let mut session = self.session.borrow_mut();
                session.usage = serde_json::to_value(&usage).unwrap_or_default();
                session.usage_changed();
            }
        }
    }

    /// What the open thread's agents are called, each over its own time; a
    /// new thread's is the one picked for it.
    pub(super) fn speakers(&self) -> Speakers {
        let providers = self.providers.borrow();
        // One Kapelle doesn't have (an imported chat's) goes by its id.
        let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
        let open = self.open.get();
        let threads = self.threads.borrow();
        match threads.iter().find(|view| Some(view.thread.id) == open) {
            Some(view) => {
                // A task's text was written by its parent's agent, the one it had then.
                let parent = view.thread.task.as_ref().and_then(|task| threads.iter().find(|known| known.thread.id == task.parent));
                let first_message = parent.map(|parent| Speakers::of(&parent.thread, &name).at(view.thread.created_at).to_string());
                Speakers { first_message, ..Speakers::of(&view.thread, &name) }
            }
            None => Speakers { until: Vec::new(), first_message: None, now: self.picked.borrow().as_ref().map(|(model, _)| name(&model.provider)).unwrap_or_default() },
        }
    }

    /// Heads what the agents said with their names, as they are known now.
    pub(super) fn refresh_speakers(&self) {
        let ops = self.view.borrow_mut().set_speakers(self.speakers());
        self.apply(ops);
    }

    /// Whether the open thread can only be read: its provider isn't among
    /// those Kapelle has.
    pub(super) fn refresh_read_only(&self) {
        let open = self.open.get();
        let provider = self.threads.borrow().iter().find(|view| Some(view.thread.id) == open).map(|view| view.thread.provider.clone());
        let read_only = provider.is_some_and(|provider| !self.providers.borrow().iter().any(|known| known.id == provider));
        let mut session = self.session.borrow_mut();
        if session.thread_read_only != read_only {
            session.thread_read_only = read_only;
            session.thread_changed();
        }
    }

    /// What the session says of the subagent shown, if one is: a task's
    /// thread, or the agent's own subagent in the open thread (`focus`).
    pub(super) fn refresh_subagent(&self) {
        let open = self.open.get();
        let (of, agent, read_only) = {
            let threads = self.threads.borrow();
            let view = self.view.borrow();
            let known = |thread: Id| threads.iter().find(|known| known.thread.id == thread);
            let providers = self.providers.borrow();
            let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
            match (view.focused(), open.and_then(known)) {
                (Some(call), Some(thread)) => (thread.thread.title.clone(), self.speakers().at(call.created_at).to_string(), true),
                (None, Some(thread)) => match thread.thread.task.as_ref() {
                    Some(task) => (known(task.parent).map(|parent| parent.thread.title.clone()).unwrap_or_default(), name(&thread.thread.provider), false),
                    None => (String::new(), String::new(), false),
                },
                _ => (String::new(), String::new(), false),
            }
        };
        let mut session = self.session.borrow_mut();
        let reason = if read_only {
            format!("This subagent belongs to {agent}'s conversation; write to {of} instead.")
        } else if session.thread_read_only {
            "Imported from T3 Code; Kapelle can't carry on Codex chats yet".to_string()
        } else {
            String::new()
        };
        if (&session.subagent_of, &session.subagent_agent, session.subagent_read_only, &session.read_only_reason) != (&of, &agent, read_only, &reason) {
            session.subagent_of = of;
            session.subagent_agent = agent;
            session.subagent_read_only = read_only;
            session.read_only_reason = reason;
            session.thread_changed();
        }
    }

    /// How the open thread's tasks are, by the call that started each, for
    /// their rows in it.
    pub(super) fn task_states(&self) -> HashMap<Id, SubagentState> {
        let Some(open) = self.open.get() else { return HashMap::new() };
        let providers = self.providers.borrow();
        let name = |provider: &str| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone());
        let tools = self.task_tools.borrow();
        self.threads
            .borrow()
            .iter()
            .filter_map(|view| {
                let link = view.thread.task.as_ref().filter(|link| link.parent == open)?;
                let state = if view.needs_user {
                    "needs the user"
                } else if view.state == ThreadState::Working {
                    "running"
                } else {
                    match link.ended {
                        Some(TaskEnd::Done) => "done",
                        Some(TaskEnd::Failed) => "failed",
                        Some(TaskEnd::Stopped) | None => "stopped",
                    }
                };
                let model = &view.thread.model.model;
                let agent = if model.is_empty() { name(&view.thread.provider) } else { format!("{} · {model}", name(&view.thread.provider)) };
                let last_tool = tools.get(&view.thread.id).cloned().unwrap_or_default();
                Some((link.item?, SubagentState { state: state.into(), agent, last_tool }))
            })
            .collect()
    }

    /// The rows of the open thread's tasks follow how they are.
    pub(super) fn refresh_tasks(&self) {
        let tasks = self.task_states();
        let ops = self.view.borrow_mut().set_tasks(tasks);
        self.apply(ops);
    }

    /// How many threads of `project` the sidebar shows: its tasks go with
    /// their parents.
    pub(super) fn threads_shown_in(&self, project: Id) -> usize {
        self.threads.borrow().iter().filter(|view| view.thread.project == project && !view.is_task()).count()
    }

    /// Whether the service knows `thread`.
    pub(super) fn exists(&self, thread: Id) -> bool {
        self.threads.borrow().iter().any(|view| view.thread.id == thread)
    }

    /// The open thread's project, made or not.
    pub(super) fn open_project(&self) -> Option<Id> {
        let open = self.open.get()?;
        self.threads.borrow().iter().find(|view| view.thread.id == open).map(|view| view.thread.project).or(self.new_in.get())
    }

    /// Where the open thread works: its project, and the thread itself when
    /// it has a folder of its own (a scratch chat).
    pub(super) fn open_place(&self) -> Option<Place> {
        let project = self.open_project()?;
        let open = self.open.get();
        let own = self.threads.borrow().iter().any(|view| Some(view.thread.id) == open && view.thread.folder.is_some());
        Some((project, open.filter(|_| own)))
    }

    /// The commands of the open thread's project, asked for the first time
    /// it is seen.
    pub(super) fn refresh_commands(&self) {
        let project = self.open_project();
        if let Some(project) = project
            && self.slash_asked.borrow_mut().insert(project)
        {
            self.send(Command::ListCommands { project });
        }
        let commands = project.and_then(|project| self.slash.borrow().get(&project).cloned()).unwrap_or_default();
        let value = serde_json::to_value(commands).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.commands != value {
            session.commands = value;
            session.commands_changed();
        }
    }

    /// The open thread's strip of running work. In a view of the agent's own
    /// subagent, that subagent isn't listed; a subagent that waits for the
    /// user says so.
    pub(super) fn refresh_background(&self) {
        let mut tasks = self.open.get().and_then(|thread| self.background.borrow().get(&thread).cloned()).unwrap_or_default();
        {
            let view = self.view.borrow();
            tasks.retain(|task| task.kind != "subagent" || task.item.is_none() || task.item != view.focus());
            for task in tasks.iter_mut().filter(|task| task.kind == "subagent") {
                if let Some(state) = task.item.and_then(|call| view.subagent(call)).filter(|state| state.state == "needs the user") {
                    task.state = state.state;
                }
            }
        }
        let value = serde_json::to_value(tasks).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.background != value {
            session.background = value;
            session.background_changed();
        }
    }

    /// The open thread's cards of secrets asked for.
    pub(super) fn refresh_secrets(&self) {
        let asks = self.open.get().and_then(|thread| self.secrets.borrow().get(&thread).cloned()).unwrap_or_default();
        let value = serde_json::to_value(asks).unwrap_or_default();
        let mut session = self.session.borrow_mut();
        if session.secrets != value {
            session.secrets = value;
            session.secrets_changed();
        }
    }

    /// The user gives the secret `ask` of the open thread. The value is only passed on: no copy is
    /// kept here, and the card goes when the service says the ask is answered.
    pub(super) fn give_secret(&self, ask: &str, value: String) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::GiveSecret { thread, ask, value: Secret(value) });
        }
    }

    pub(super) fn set_problem(&self, message: String) {
        let mut session = self.session.borrow_mut();
        session.problem = message;
        session.problem_changed();
    }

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

    /// The sidebar's rows from what the service last said and what is folded.
    pub(super) fn refresh_sidebar(&self) {
        let profiles = self.profiles();
        let shown = self.shown_profile();
        let rows = {
            let (projects, threads) = profiles::in_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles, shown);
            sidebar::sidebar(&projects, &threads, self.here(), &self.other_machines(), &self.state.borrow().folds, &self.filter.borrow())
        };
        let waiting = profiles::waiting_by_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles);
        let listed: Vec<Value> = profiles
            .iter()
            .map(|profile| {
                let waiting = waiting.get(&profile.id).copied().unwrap_or(0);
                json!({ "id": profile.id.to_string(), "name": profile.name, "activity": profile.activity.clone().unwrap_or_default(), "waiting": waiting })
            })
            .collect();
        let elsewhere = waiting.iter().filter(|(profile, _)| Some(**profile) != shown).map(|(_, count)| *count as i32).sum();
        {
            let mut session = self.session.borrow_mut();
            let (listed, shown) = (Value::Array(listed), shown.map(|id| id.to_string()).unwrap_or_default());
            if session.profiles != listed || session.profile != shown || session.elsewhere_waiting != elsewhere {
                session.profiles = listed;
                session.profile = shown;
                session.elsewhere_waiting = elsewhere;
                session.profiles_changed();
            }
        }
        // A task is counted through its parent, which works and waits while it does (here and in the quit question).
        let working = self.threads.borrow().iter().filter(|view| view.state == ThreadState::Working && !view.is_task()).count() as i32;
        let waiting = self.threads.borrow().iter().filter(|view| view.needs_user && !view.is_task()).count() as i32;
        let question = sidebar::quit_question(&self.threads.borrow(), &self.machines.borrow());
        sync_model(&mut *self.sidebar.borrow_mut(), rows.into_iter().map(SideItem::from).collect());
        let mut session = self.session.borrow_mut();
        if session.working_count != working || session.waiting_count != waiting || session.quit_question != question {
            session.working_count = working;
            session.waiting_count = waiting;
            session.quit_question = question;
            session.counts_changed();
        }
    }

    /// What the session says of the open thread, from what is known of it.
    pub(super) fn refresh_thread(&self) {
        let known = self.open.get().and_then(|id| self.threads.borrow().iter().find(|view| view.thread.id == id).cloned());
        let defaults = self.settings.borrow().as_ref().map(|s| (s.default_model.clone(), s.default_permission_mode));
        let (thread, options) = match (&known, self.open.get()) {
            (Some(view), _) => {
                // It exists now, whoever made it.
                self.new_in.set(None);
                let state = match view.state {
                    ThreadState::Working => "working",
                    ThreadState::Active => "active",
                    ThreadState::Settled => "settled",
                };
                // A subagent of its own shown is titled by its call.
                let title = match self.view.borrow().focused().map(|call| &call.body) {
                    Some(ItemBody::ToolCall { title, .. }) => title.clone(),
                    _ => view.thread.title.clone(),
                };
                (
                    (
                        view.thread.id.to_string(),
                        title,
                        state,
                        view.thread.project.to_string(),
                        view.needs_user,
                        false,
                        view.thread.session.is_some(),
                    ),
                    Some((view.thread.model.clone(), view.thread.permission_mode)),
                )
            }
            (None, Some(id)) => {
                let project = self.new_in.get().map(|project| project.to_string()).unwrap_or_default();
                // What was picked for it so far stays; else it starts with the defaults.
                let picked = self.picked.borrow().clone();
                ((id.to_string(), "New thread".into(), "", project, false, true, false), picked.or(defaults))
            }
            (None, None) => ((String::new(), String::new(), "", String::new(), false, false, false), defaults),
        };
        *self.picked.borrow_mut() = options.clone();
        // Its last turn's answer is known once the turn has ended.
        let running = known.as_ref().is_some_and(|view| view.turn_running);
        let ops = self.view.borrow_mut().set_running(running);
        self.apply(ops);
        self.refresh_speakers();
        let context = known.as_ref().and_then(|view| view.thread.context).map_or((0, 0), |context| {
            (context.used.min(i32::MAX as u64) as i32, context.window.min(i32::MAX as u64) as i32)
        });
        {
            let mut session = self.session.borrow_mut();
            if (session.context_used, session.context_window) != context {
                (session.context_used, session.context_window) = context;
                session.context_changed();
            }
        }
        self.refresh_commands();
        self.refresh_read_only();
        self.refresh_subagent();
        self.refresh_thread_machine();
        self.refresh_pc_jobs();
        let mut session = self.session.borrow_mut();
        let now = (
            session.thread_id.clone(),
            session.thread_title.clone(),
            session.thread_state.as_str(),
            session.thread_project.clone(),
            session.thread_needs_user,
            session.thread_is_new,
            session.thread_has_session,
        );
        if now != (thread.0.clone(), thread.1.clone(), thread.2, thread.3.clone(), thread.4, thread.5, thread.6) {
            session.thread_id = thread.0;
            session.thread_title = thread.1;
            session.thread_state = thread.2.into();
            session.thread_project = thread.3;
            session.thread_needs_user = thread.4;
            session.thread_is_new = thread.5;
            session.thread_has_session = thread.6;
            session.thread_changed();
        }
        let (model, mode) = match options {
            Some((model, mode)) => (serde_json::to_value(model).unwrap_or_default(), permission_name(mode)),
            None => (Value::Null, String::new()),
        };
        if session.model != model || session.permission_mode != mode {
            session.model = model;
            session.permission_mode = mode;
            session.options_changed();
        }
    }

    /// Asks for a file for the reader: the one `target` means in the open
    /// thread's project.
    pub(super) fn read_file(&self, target: String) {
        let Some((project, thread)) = self.open_place() else { return };
        let request = Id::new();
        *self.reading.borrow_mut() = Some((request, project, target.clone()));
        self.send(Command::ReadFile { request, project, thread, target });
    }

    /// Shows a thread: its rows come when the service has read it.
    pub(super) fn open_thread(&self, thread: Id) {
        // The service stops showing the other thread's jobs' output.
        if self.open.replace(Some(thread)) != Some(thread) {
            self.job_outputs.borrow_mut().clear();
            self.refresh_job_outputs();
        }
        self.opening.set(Some(std::time::Instant::now()));
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.picked.borrow_mut() = None;
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
        self.refresh_secrets();
        self.send(Command::OpenThread { thread });
    }

    /// The user picked `thread` (in the sidebar): it is shown itself, not
    /// one of its subagents, and no way back is kept.
    pub(super) fn pick_thread(&self, thread: Id) {
        // The user goes to it: its notification has done its work. A thread
        // opened otherwise (a profile's, when the activity changes) may be
        // opened with nobody looking, and keeps its notification until the
        // window is looked at (`set_window_active`).
        self.unnotify(thread);
        if self.open.get() != Some(thread) {
            return self.open_thread(thread);
        }
        self.back.set(None);
        if self.view.borrow_mut().set_focus(None) {
            self.focus_changed();
        }
    }

    /// The view shows another subagent, or the thread: its rows are taken
    /// whole, in one reset of the chat's model.
    pub(super) fn focus_changed(&self) {
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
    }

    /// What is shown now, to come back to.
    pub(super) fn shown_place(&self) -> Option<Back> {
        Some(Back { thread: self.open.get()?, focus: self.view.borrow().focus() })
    }

    /// Shows the subagent the open thread's call `item` started: the task's
    /// thread if it was a Kapelle task, else its view in the thread. Back
    /// leads to what is shown now.
    pub(super) fn open_subagent(&self, item: Id) {
        let Some(here) = self.shown_place() else { return };
        let task = self
            .threads
            .borrow()
            .iter()
            .find(|view| view.thread.task.as_ref().is_some_and(|task| task.parent == here.thread && task.item == Some(item)))
            .map(|view| view.thread.id);
        if let Some(task) = task {
            return self.open_task(task);
        }
        if here.focus == Some(item) {
            return;
        }
        // Nothing of the thread's started a subagent so.
        if !self.view.borrow_mut().set_focus(Some(item)) {
            return;
        }
        self.back.set(Some(here));
        self.focus_changed();
    }

    /// Shows the open thread's task `task`; back leads to what is shown now.
    pub(super) fn open_task(&self, task: Id) {
        let Some(here) = self.shown_place() else { return };
        let ours = self.threads.borrow().iter().any(|view| view.thread.id == task && view.thread.task.as_ref().is_some_and(|link| link.parent == here.thread));
        if ours {
            self.open_thread(task);
            self.back.set(Some(here));
        }
    }

    /// Leaves a subagent's view: for the place kept, if it is still there,
    /// else for the thread the subagent is of. Gives the subagent left when
    /// its thread stays shown, for showing its row there.
    pub(super) fn go_back(&self) -> Option<Id> {
        let here = self.shown_place()?;
        let kept = self.back.take().filter(|back| back.thread == here.thread || self.exists(back.thread));
        let parent = || {
            let threads = self.threads.borrow();
            let task = threads.iter().find(|view| view.thread.id == here.thread)?.thread.task.as_ref()?;
            self.exists(task.parent).then_some(Back { thread: task.parent, focus: None })
        };
        let back = kept.or_else(|| here.focus.map(|_| Back { thread: here.thread, focus: None })).or_else(parent)?;
        if back.thread != here.thread {
            self.open_thread(back.thread);
            self.focus_when_open.set(back.focus);
            return None;
        }
        if self.view.borrow_mut().set_focus(back.focus) {
            self.focus_changed();
        }
        here.focus
    }

    /// Shows `item`'s row, opened: in the thread's view or a subagent's of
    /// it, wherever it is. A command in the strip of running work may be
    /// a subagent's or the thread's whatever is shown; to show it, the view
    /// it is in is shown, and back leads to what is shown now.
    pub(super) fn reveal(&self, item: Id) {
        let place = if self.view.borrow().row_of(item).is_some() { None } else { self.view.borrow().focus_of(item) };
        if let Some(place) = place {
            let here = self.shown_place();
            if self.view.borrow_mut().set_focus(place) {
                self.back.set(if place.is_some() { here } else { None });
                self.focus_changed();
            }
        }
        let ops = self.view.borrow_mut().expand(item);
        self.apply(ops);
    }

    /// Shows no thread.
    pub(super) fn close_thread(&self) {
        self.open.set(None);
        self.back.set(None);
        self.focus_when_open.set(None);
        self.job_outputs.borrow_mut().clear();
        self.refresh_job_outputs();
        self.new_in.set(None);
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.send(Command::CloseThread);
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

    /// Replaces the chat's rows with the view's (newest first: see
    /// `newest_first`).
    pub(super) fn reset_chat(&self) {
        let rows: Vec<ChatItem> = self.view.borrow().rows().into_iter().rev().map(ChatItem::from).collect();
        let mut chat = self.chat.borrow_mut();
        chat.stage(rows);
        chat.reset();
    }

    /// Makes the changes to the chat's rows that the view worked out.
    pub(super) fn apply(&self, ops: Vec<RowOp>) {
        let mut chat = self.chat.borrow_mut();
        for op in ops {
            let len = chat.len();
            match newest_first(op, len) {
                RowOp::Set(at, row) => {
                    chat.set(at, row.into());
                }
                RowOp::Insert(at, row) => chat.insert(at, row.into()),
                RowOp::Remove(at) => {
                    chat.remove(at);
                }
            }
        }
    }

    pub(super) fn save_state(&self) {
        let text = serde_json::to_string_pretty(&*self.state.borrow()).unwrap_or_default();
        let saved = self.ui_file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.ui_file, text));
        if let Err(err) = saved {
            log::warn!("couldn't save {}: {err}", self.ui_file.display());
        }
    }
}

pub(super) fn load_state(path: &Path) -> UiState {
    std::fs::read(path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

/// Whether an item asks the user something: a question or an approval.
pub(super) fn asks(body: &ItemBody) -> bool {
    matches!(body, ItemBody::Question { .. } | ItemBody::Approval { .. })
}

pub(super) fn id(text: &str) -> Option<Id> {
    text.parse().ok()
}

/// A folder as a dialog hands it over (`file:///a%20b`), as a path.
pub(super) fn path_from_url(url: &str) -> PathBuf {
    let Some(rest) = url.strip_prefix("file://") else { return url.into() };
    let mut bytes = Vec::with_capacity(rest.len());
    let mut rest = rest.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |pair: &[u8]| std::str::from_utf8(pair).ok().and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (first, tail.get(..2).and_then(hex)) {
            (b'%', Some(byte)) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned().into()
}

/// Threads opened with "+" and not sent to yet, by project (Scratch's by
/// profile). "+" on the same project gives the same thread again, so that
/// what was typed for it before looking elsewhere is still its draft.
#[derive(Default)]
pub(super) struct NewThreads {
    pub(super) by_project: std::collections::HashMap<Id, Id>,
}

impl NewThreads {
    /// The thread "+" opens in `project`. `exists`: whether a thread has
    /// been sent to, and so is no longer new.
    pub(super) fn for_project(&mut self, project: Id, exists: impl Fn(Id) -> bool) -> Id {
        match self.by_project.get(&project) {
            Some(thread) if !exists(*thread) => *thread,
            _ => {
                let thread = Id::new();
                self.by_project.insert(project, thread);
                thread
            }
        }
    }
}
