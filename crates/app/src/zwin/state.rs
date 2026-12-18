//! What the zax window knows, and how what the service says changes what it shows: the same
//! rules as the Qt window's (`ui::state`), kept in signals instead of a Qt session object.
//!
//! `Win` holds what only the window's logic reads (the threads, the open thread's rows as a
//! `ChatView`, what is folded); `Shown` holds what the views read, as signals, each set only
//! when what it says changed.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use kapelle_core::model::{BackgroundTask, Id, ItemBody, ModelChoice, PermissionMode, Project, ProviderInfo, SlashCommand, TaskEnd, ThreadState};
use kapelle_core::profiles::{self, Profile};
use kapelle_core::protocol::{Command, Event, MachineView, SecretAsk, SettingsView, ThreadView, UsageView};
use kapelle_core::protocol as places;
use kapelle_core::service::Handle;
use kapelle_core::window::UiState;
use kapelle_core::window::chat::{ChatRow, ChatView, Known, RowKind, RowOp, Speakers, SubagentState};
use kapelle_core::window::sidebar::{self, SideRow};
use zax::{Rows, Signal, WindowControl};

use crate::ui::{Local, NewThreads, UiEvent, asks, id, load_state, local_command};

/// What the window shows of the open thread, as one value: its views follow it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadShown {
    /// None with no thread open.
    pub id: Option<Id>,
    pub title: String,
    /// `working`, `active`, `settled`; empty for a thread not sent to yet.
    pub state: String,
    pub project: Option<Id>,
    pub needs_user: bool,
    /// Opened with "+": it exists once its first message is sent.
    pub is_new: bool,
    /// Why nothing can be sent, said in the composer's place; empty when something can.
    pub read_only: String,
    /// In a subagent's view: the title of the thread it is a subagent of.
    pub subagent_of: String,
    /// The project's machine, when it is another computer: its name, and whether it is away.
    pub machine: String,
    pub machine_away: bool,
}

/// A profile as the window lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileShown {
    pub id: Id,
    pub name: String,
    /// How many of its chats wait for the user.
    pub waiting: u32,
}

/// What the views read. Each is set only when what it says changed.
#[derive(Clone, Copy)]
pub struct Shown {
    pub sidebar: Rows<SideRow>,
    pub chat: Rows<ChatRow>,
    pub thread: Signal<ThreadShown>,
    pub providers: Signal<Vec<ProviderInfo>>,
    /// The model and mode the open thread's next message goes with.
    pub picked: Signal<Option<(ModelChoice, PermissionMode)>>,
    /// Why Kapelle can't do its job; empty when it can.
    pub problem: Signal<String>,
    /// How the service is, when it isn't simply there (restarting, gone); empty when it is.
    pub service: Signal<String>,
    /// The agent's `/` commands in the open thread's project.
    pub commands: Signal<Vec<SlashCommand>>,
    /// What the open thread's agent runs in the background.
    pub background: Signal<Vec<BackgroundTask>>,
    /// The secrets the open thread's agent waits on.
    pub secrets: Signal<Vec<SecretAsk>>,
    /// Threads working, and threads waiting for the user.
    pub counts: Signal<(u32, u32)>,
    /// What to ask before quitting; empty when nothing would be lost.
    pub quit_question: Signal<String>,
    /// A message that wasn't taken: its text, to go back into the composer, and why. The number
    /// tells one from the next.
    pub refill: Signal<(u64, String, String)>,
    pub profiles: Signal<Vec<ProfileShown>>,
    pub profile: Signal<Option<Id>>,
    pub sidebar_hidden: Signal<bool>,
    /// What the sidebar is narrowed to.
    pub filter: Signal<String>,
    pub usage: Signal<Option<UsageView>>,
    /// The chat's text size in points; 0 for the theme's.
    pub text_size: Signal<u32>,
    /// The model picker is asked to open (`/model` alone); the number tells one ask from the next.
    pub picker_asked: Signal<u64>,
}

/// A place in the window going back from a subagent's view returns to.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Back {
    thread: Id,
    focus: Option<Id>,
}

/// The window's logic: what the Qt window's `ui::Ui` is, for zax.
pub struct Win {
    pub shown: Shown,
    pub window: WindowControl,
    pub commands: RefCell<Option<Handle>>,
    /// The open thread as rows.
    view: RefCell<ChatView>,
    /// The open thread and what is known of it, shared with the service's thread (`ui::opened`).
    pub known_open: Arc<Mutex<Option<(Id, Known)>>>,
    open: Cell<Option<Id>>,
    back: Cell<Option<Back>>,
    focus_when_open: Cell<Option<Id>>,
    /// The project of the open thread while it is new.
    new_in: Cell<Option<Id>>,
    scratch: Cell<Option<Id>>,
    here: Cell<Option<Id>>,
    new_threads: RefCell<NewThreads>,
    projects: RefCell<Vec<Project>>,
    threads: RefCell<Vec<ThreadView>>,
    state: RefCell<UiState>,
    ui_file: PathBuf,
    settings: RefCell<Option<SettingsView>>,
    picked: RefCell<Option<(ModelChoice, PermissionMode)>>,
    open_newest: Cell<bool>,
    send_first: RefCell<Option<String>>,
    slash: RefCell<HashMap<Id, Vec<SlashCommand>>>,
    slash_asked: RefCell<std::collections::HashSet<Id>>,
    background: RefCell<HashMap<Id, Vec<BackgroundTask>>>,
    secrets: RefCell<HashMap<Id, Vec<SecretAsk>>>,
    task_tools: RefCell<HashMap<Id, String>>,
    machines: RefCell<Vec<MachineView>>,
    restarting: Cell<bool>,
    /// What was typed for each thread and not sent, kept while Kapelle runs.
    drafts: RefCell<HashMap<Id, String>>,
    refills: Cell<u64>,
}

impl Win {
    pub fn new(shown: Shown, window: WindowControl, ui_file: PathBuf, open_newest: bool, send_first: Option<String>) -> Win {
        let state = load_state(&ui_file);
        shown.sidebar_hidden.set(state.sidebar_hidden);
        Win {
            shown,
            window,
            commands: RefCell::default(),
            view: RefCell::new(ChatView::new("")),
            known_open: Arc::default(),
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
            ui_file,
            settings: RefCell::default(),
            picked: RefCell::default(),
            open_newest: Cell::new(open_newest),
            send_first: RefCell::new(send_first),
            slash: RefCell::default(),
            slash_asked: RefCell::default(),
            background: RefCell::default(),
            secrets: RefCell::default(),
            task_tools: RefCell::default(),
            machines: RefCell::default(),
            restarting: Cell::new(false),
            drafts: RefCell::default(),
            refills: Cell::new(0),
        }
    }

    pub fn send(&self, command: Command) {
        if let Some(service) = &*self.commands.borrow() {
            service.send(command);
        }
    }

    pub fn set_problem(&self, message: String) {
        self.shown.problem.set(message);
    }

    /// Something the service said, or another Kapelle asked.
    pub fn handle(&self, event: UiEvent) {
        match event {
            UiEvent::Opened { thread, view } => {
                if self.open.get() != Some(thread) {
                    return;
                }
                let mut view = *view;
                let known = self.open_known();
                view.set_running(known.running);
                view.set_speakers(known.speakers);
                view.set_tasks(known.tasks);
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
            }
            // The reader comes later.
            UiEvent::File { .. } => {}
            UiEvent::Instance(request) => {
                let token = match request {
                    crate::instance::Request::Show { activation_token } => activation_token,
                    crate::instance::Request::AddProject { machine, path, profile, activation_token } => {
                        self.send(Command::AddProject { path: path.into(), profile: profile.or_else(|| self.shown_profile()), machine: Some(machine) });
                        activation_token
                    }
                };
                self.window.show(token);
            }
            UiEvent::Service(event) => {
                let known_changes = matches!(event, Event::Sidebar { .. } | Event::Providers { .. } | Event::Background { .. });
                self.service_event(event);
                if known_changes {
                    self.share_known();
                }
            }
        }
    }

    fn service_event(&self, event: Event) {
        let open = self.open.get();
        match event {
            Event::Sidebar { projects, threads, scratch, here } => {
                let parent = open.and_then(|open| self.threads.borrow().iter().find(|view| view.thread.id == open)?.thread.task.as_ref().map(|task| task.parent));
                self.scratch.set(scratch);
                self.here.set(here);
                *self.projects.borrow_mut() = projects;
                *self.threads.borrow_mut() = threads;
                self.refresh_sidebar();
                self.refresh_tasks();
                if let (Some(open), Some(parent)) = (open, parent)
                    && !self.exists(open)
                {
                    if self.exists(parent) {
                        self.open_thread(parent);
                    } else {
                        self.close_thread();
                    }
                    return;
                }
                if self.open_newest.take() {
                    let newest = self.threads.borrow().iter().filter(|view| !view.is_task()).max_by_key(|view| view.thread.last_activity_at).map(|view| view.thread.clone());
                    if let Some(newest) = newest {
                        self.open_thread(newest.id);
                        if let Some(text) = self.send_first.take() {
                            self.send(Command::Send {
                                thread: newest.id,
                                project: newest.project,
                                text,
                                images: Vec::new(),
                                files: Vec::new(),
                                model: newest.model,
                                permission_mode: newest.permission_mode,
                                profile: None,
                            });
                        }
                        return;
                    }
                }
                self.refresh_thread();
            }
            Event::ThreadOpened { .. } | Event::ItemsRead { .. } | Event::FileOpened { .. } => {}
            Event::ItemAdded { item } if Some(item.thread) == open => {
                let asks = asks(&item.body);
                let ops = self.view.borrow_mut().item_added(item);
                self.apply(ops);
                if asks {
                    self.refresh_background();
                }
            }
            Event::ItemChanged { item } if Some(item.thread) == open => {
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
                if self.shown.providers.with_untracked(|known| *known == providers) {
                    return;
                }
                self.shown.providers.set(providers);
                self.refresh_thread();
                self.refresh_tasks();
            }
            Event::Settings { settings } => {
                self.shown.text_size.set(settings.text_size.unwrap_or(0));
                *self.settings.borrow_mut() = Some(settings);
                self.refresh_thread();
                self.refresh_sidebar();
            }
            Event::SendFailed { thread, text, message, .. } => {
                if Some(thread) == open {
                    self.refill(text, message);
                } else {
                    self.set_problem(message);
                }
            }
            Event::Problem { message } => self.set_problem(message),
            Event::ImageRead { .. } => {}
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
            Event::T3Chats { .. } | Event::T3Unavailable { .. } | Event::T3ImportProgress { .. } | Event::T3ImportDone { .. } => {}
            Event::Machines { machines } => {
                *self.machines.borrow_mut() = machines;
                self.refresh_sidebar();
                self.refresh_thread();
            }
            Event::MachineTested { .. } | Event::Folders { .. } | Event::JobOutput { .. } | Event::RemoteAccess { .. } => {}
            Event::Notify { thread, kind, title, body } => crate::zwin::notify::notify(self, thread, kind, title, body),
            Event::Stopping { restart: true } => {
                self.restarting.set(true);
                self.shown.service.set("Kapelle is restarting…".into());
            }
            Event::Stopping { restart: false } => self.window.quit(),
            Event::Raise { activation_token } => self.window.show(activation_token),
            Event::Service { connected: true, .. } => {
                self.restarting.set(false);
                self.shown.service.set(String::new());
            }
            Event::Service { connected: false, reason } => {
                if !self.restarting.get() {
                    let reason = reason.unwrap_or_default();
                    self.shown.service.set(format!("Kapelle stopped running on this computer: {}. Trying again…", reason.trim_end_matches('.')));
                }
            }
            Event::ServiceOutdated { kapelle, .. } => {
                self.shown.service.set(format!("Kapelle {kapelle} runs on this computer; this window is another version. Restart Kapelle to use this one."));
            }
            Event::RemoteHost { name, connected, reason } => {
                self.shown.service.set(if connected { String::new() } else { format!("Not connected to {name}: {}. Trying again…", reason.unwrap_or_default().trim_end_matches('.')) });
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
            Event::Usage { usage } => self.shown.usage.set(Some(usage)),
        }
    }

    // ---- What is known

    pub fn exists(&self, thread: Id) -> bool {
        self.threads.borrow().iter().any(|view| view.thread.id == thread)
    }

    /// A thread as the service last said.
    pub fn thread(&self, thread: Id) -> Option<ThreadView> {
        self.threads.borrow().iter().find(|view| view.thread.id == thread).cloned()
    }

    /// A project as the service last said.
    pub fn project(&self, project: Id) -> Option<Project> {
        self.projects.borrow().iter().find(|known| known.id == project).cloned()
    }

    pub fn open(&self) -> Option<Id> {
        self.open.get()
    }

    /// The open thread's project, made or not.
    pub fn open_project(&self) -> Option<Id> {
        let open = self.open.get()?;
        self.threads.borrow().iter().find(|view| view.thread.id == open).map(|view| view.thread.project).or(self.new_in.get())
    }

    pub fn profiles(&self) -> Vec<Profile> {
        self.settings.borrow().as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()
    }

    pub fn shown_profile(&self) -> Option<Id> {
        profiles::resolve(&self.profiles(), self.state.borrow().profile)
    }

    pub fn scratch(&self) -> Option<Id> {
        self.scratch.get()
    }

    fn here(&self) -> Option<Id> {
        if let Some(here) = self.here.get() {
            return Some(here);
        }
        let scratch = self.scratch.get()?;
        self.projects.borrow().iter().find(|project| project.id == scratch).map(|project| project.machine)
    }

    fn other_machines(&self) -> Vec<MachineView> {
        let here = self.here();
        self.machines.borrow().iter().filter(|machine| machine.id.is_some() && machine.id != here).cloned().collect()
    }

    /// The name an agent goes by: its provider's, or its id for one Kapelle doesn't have.
    fn provider_name(&self, provider: &str) -> String {
        self.shown.providers.with_untracked(|providers| providers.iter().find(|known| known.id == provider).map_or_else(|| provider.to_string(), |known| known.name.clone()))
    }

    fn speakers(&self) -> Speakers {
        let name = |provider: &str| self.provider_name(provider);
        let open = self.open.get();
        let threads = self.threads.borrow();
        match threads.iter().find(|view| Some(view.thread.id) == open) {
            Some(view) => {
                let parent = view.thread.task.as_ref().and_then(|task| threads.iter().find(|known| known.thread.id == task.parent));
                let first_message = parent.map(|parent| Speakers::of(&parent.thread, name).at(view.thread.created_at).to_string());
                Speakers { first_message, ..Speakers::of(&view.thread, name) }
            }
            None => Speakers { until: Vec::new(), first_message: None, now: self.picked.borrow().as_ref().map(|(model, _)| name(&model.provider)).unwrap_or_default() },
        }
    }

    fn open_known(&self) -> Known {
        let open = self.open.get();
        let running = self.threads.borrow().iter().any(|view| Some(view.thread.id) == open && view.turn_running);
        Known { speakers: self.speakers(), tasks: self.task_states(), running }
    }

    fn share_known(&self) {
        let known = self.open.get().map(|thread| (thread, self.open_known()));
        *self.known_open.lock().unwrap() = known;
    }

    fn task_states(&self) -> HashMap<Id, SubagentState> {
        let Some(open) = self.open.get() else { return HashMap::new() };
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
                let provider = self.provider_name(&view.thread.provider);
                let agent = if model.is_empty() { provider } else { format!("{provider} · {model}") };
                let last_tool = tools.get(&view.thread.id).cloned().unwrap_or_default();
                Some((link.item?, SubagentState { state: state.into(), agent, last_tool }))
            })
            .collect()
    }

    // ---- Refreshing what is shown

    fn refresh_tasks(&self) {
        let tasks = self.task_states();
        let ops = self.view.borrow_mut().set_tasks(tasks);
        self.apply(ops);
    }

    fn refresh_speakers(&self) {
        let ops = self.view.borrow_mut().set_speakers(self.speakers());
        self.apply(ops);
    }

    fn refresh_commands(&self) {
        let project = self.open_project();
        if let Some(project) = project
            && self.slash_asked.borrow_mut().insert(project)
        {
            self.send(Command::ListCommands { project });
        }
        let commands = project.and_then(|project| self.slash.borrow().get(&project).cloned()).unwrap_or_default();
        self.shown.commands.set(commands);
    }

    fn refresh_background(&self) {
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
        self.shown.background.set(tasks);
    }

    fn refresh_secrets(&self) {
        let asks = self.open.get().and_then(|thread| self.secrets.borrow().get(&thread).cloned()).unwrap_or_default();
        self.shown.secrets.set(asks);
    }

    /// The sidebar's rows from what the service last said and what is folded.
    pub fn refresh_sidebar(&self) {
        let profiles = self.profiles();
        let shown = self.shown_profile();
        let rows = {
            let (projects, threads) = profiles::in_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles, shown);
            self.shown.filter.with_untracked(|filter| sidebar::sidebar(&projects, &threads, self.here(), &self.other_machines(), &self.state.borrow().folds, filter))
        };
        sync_rows(self.shown.sidebar, rows);
        let waiting = profiles::waiting_by_profile(&self.projects.borrow(), &self.threads.borrow(), &profiles);
        let listed = profiles.iter().map(|profile| ProfileShown { id: profile.id, name: profile.name.clone(), waiting: waiting.get(&profile.id).copied().unwrap_or(0) }).collect();
        self.shown.profiles.set(listed);
        self.shown.profile.set(shown);
        let threads = self.threads.borrow();
        let working = threads.iter().filter(|view| view.state == ThreadState::Working && !view.is_task()).count() as u32;
        let waiting = threads.iter().filter(|view| view.needs_user && !view.is_task()).count() as u32;
        self.shown.counts.set((working, waiting));
        self.shown.quit_question.set(sidebar::quit_question(&threads, &self.machines.borrow()));
    }

    /// What is shown of the open thread, from what is known of it.
    pub fn refresh_thread(&self) {
        let known = self.open.get().and_then(|id| self.thread(id));
        let defaults = self.settings.borrow().as_ref().map(|s| (s.default_model.clone(), s.default_permission_mode));
        let mut shown = ThreadShown::default();
        let options = match (&known, self.open.get()) {
            (Some(view), _) => {
                self.new_in.set(None);
                shown.id = Some(view.thread.id);
                shown.state = match view.state {
                    ThreadState::Working => "working",
                    ThreadState::Active => "active",
                    ThreadState::Settled => "settled",
                }
                .into();
                shown.title = match self.view.borrow().focused().map(|call| &call.body) {
                    Some(ItemBody::ToolCall { title, .. }) => title.clone(),
                    _ => view.thread.title.clone(),
                };
                shown.project = Some(view.thread.project);
                shown.needs_user = view.needs_user;
                Some((view.thread.model.clone(), view.thread.permission_mode))
            }
            (None, Some(id)) => {
                shown.id = Some(id);
                shown.title = "New thread".into();
                shown.project = self.new_in.get();
                shown.is_new = true;
                self.picked.borrow().clone().or(defaults)
            }
            (None, None) => defaults,
        };
        *self.picked.borrow_mut() = options.clone();
        self.shown.picked.set(options);
        let running = known.as_ref().is_some_and(|view| view.turn_running);
        let ops = self.view.borrow_mut().set_running(running);
        self.apply(ops);
        self.refresh_speakers();
        self.refresh_commands();
        // Who it is from, and whether it takes messages.
        let threads = self.threads.borrow();
        let view = self.view.borrow();
        let read_only_provider = known.as_ref().is_some_and(|view| self.shown.providers.with_untracked(|providers| !providers.is_empty() && !providers.iter().any(|known| known.id == view.thread.provider)));
        match (view.focused(), &known) {
            (Some(call), Some(thread)) => {
                let agent = self.speakers().at(call.created_at).to_string();
                shown.subagent_of = thread.thread.title.clone();
                shown.read_only = format!("This subagent belongs to {agent}'s conversation; write to {} instead.", thread.thread.title);
            }
            (None, Some(thread)) => {
                if let Some(task) = &thread.thread.task {
                    shown.subagent_of = threads.iter().find(|known| known.thread.id == task.parent).map(|parent| parent.thread.title.clone()).unwrap_or_default();
                }
                if read_only_provider {
                    shown.read_only = "Imported from T3 Code; Kapelle can't carry on Codex chats yet".into();
                }
            }
            _ => {}
        }
        drop((threads, view));
        // The machine it works on, when it is another.
        let machine = shown.project.and_then(|project| self.project(project)).map(|project| project.machine);
        let others = self.other_machines();
        match machine.map(|machine| places::place(machine, self.here(), &others)) {
            Some(places::Place::On(machine)) => {
                shown.machine = machine.name.clone();
                shown.machine_away = places::machine_away(machine);
            }
            Some(places::Place::Unknown) => {
                shown.machine = places::UNKNOWN_MACHINE.to_owned();
                shown.machine_away = true;
            }
            _ => {}
        }
        self.shown.thread.set(shown);
    }

    // ---- The chat's rows

    /// Replaces the chat's rows with the view's.
    fn reset_chat(&self) {
        let rows = self.view.borrow().rows();
        self.shown.chat.replace(rows);
    }

    /// Makes the changes to the chat's rows that the view worked out.
    fn apply(&self, ops: Vec<RowOp>) {
        let chat = self.shown.chat;
        for op in ops {
            match op {
                RowOp::Set(at, row) => chat.set(at, row),
                RowOp::Insert(at, row) => chat.insert(at, row),
                RowOp::Remove(at) => chat.remove(at),
            }
        }
    }

    /// Opens or closes a tool call or reasoning.
    pub fn toggle_row(&self, item: &str) {
        if let Some(item) = id(item) {
            let ops = self.view.borrow_mut().toggle(item);
            self.apply(ops);
        }
    }

    /// Shows all of a tool's output.
    pub fn show_all(&self, item: &str) {
        if let Some(item) = id(item) {
            let ops = self.view.borrow_mut().show_all(item);
            self.apply(ops);
        }
    }

    /// A message's Markdown, for copying.
    pub fn message_markdown(&self, item: &str) -> Option<String> {
        id(item).and_then(|item| self.view.borrow().markdown_of(item))
    }

    // ---- Threads

    /// Shows a thread: its rows come when the service has read it.
    pub fn open_thread(&self, thread: Id) {
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.picked.borrow_mut() = None;
        self.open.set(Some(thread));
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
        self.refresh_secrets();
        self.share_known();
        self.send(Command::OpenThread { thread });
        crate::zwin::notify::unnotify(thread);
    }

    /// The user picked `thread` in the sidebar: it is shown itself, not one of its subagents.
    pub fn pick_thread(&self, thread: Id) {
        if self.open.get() != Some(thread) {
            return self.open_thread(thread);
        }
        self.back.set(None);
        if self.view.borrow_mut().set_focus(None) {
            self.focus_changed();
        }
    }

    /// Shows no thread.
    pub fn close_thread(&self) {
        self.open.set(None);
        self.back.set(None);
        self.focus_when_open.set(None);
        self.new_in.set(None);
        *self.view.borrow_mut() = ChatView::new("");
        self.reset_chat();
        self.refresh_thread();
        self.share_known();
        self.send(Command::CloseThread);
    }

    /// An empty chat in a project; the thread is made by its first message.
    pub fn new_thread(&self, project: Id) {
        let key = match self.shown_profile() {
            Some(profile) if self.scratch.get() == Some(project) => profile,
            _ => project,
        };
        let thread = {
            let threads = self.threads.borrow();
            self.new_threads.borrow_mut().for_project(key, |thread| threads.iter().any(|view| view.thread.id == thread))
        };
        self.open_thread(thread);
        self.new_in.set(Some(project));
        self.refresh_thread();
    }

    pub fn new_scratch_chat(&self) {
        if let Some(scratch) = self.scratch.get() {
            self.new_thread(scratch);
        }
    }

    pub fn delete_thread(&self, thread: Id) {
        if self.open.get() == Some(thread) {
            self.close_thread();
        }
        self.send(Command::DeleteThread { thread });
    }

    fn shown_place(&self) -> Option<Back> {
        Some(Back { thread: self.open.get()?, focus: self.view.borrow().focus() })
    }

    /// Shows the subagent the open thread's call `item` started: the task's thread if it was a
    /// Kapelle task, else its view in the thread.
    pub fn open_subagent(&self, item: &str) {
        let Some(item) = id(item) else { return };
        let Some(here) = self.shown_place() else { return };
        let task = self
            .threads
            .borrow()
            .iter()
            .find(|view| view.thread.task.as_ref().is_some_and(|task| task.parent == here.thread && task.item == Some(item)))
            .map(|view| view.thread.id);
        if let Some(task) = task {
            self.open_thread(task);
            self.back.set(Some(here));
            return;
        }
        if here.focus == Some(item) || !self.view.borrow_mut().set_focus(Some(item)) {
            return;
        }
        self.back.set(Some(here));
        self.focus_changed();
    }

    /// Whether there is somewhere to go back to: a subagent or a task is shown.
    pub fn can_go_back(&self) -> bool {
        self.shown.thread.with(|shown| !shown.subagent_of.is_empty())
    }

    /// Leaves a subagent's view.
    pub fn go_back(&self) {
        let Some(here) = self.shown_place() else { return };
        let kept = self.back.take().filter(|back| back.thread == here.thread || self.exists(back.thread));
        let parent = || {
            let threads = self.threads.borrow();
            let task = threads.iter().find(|view| view.thread.id == here.thread)?.thread.task.as_ref()?;
            self.exists(task.parent).then_some(Back { thread: task.parent, focus: None })
        };
        let Some(back) = kept.or_else(|| here.focus.map(|_| Back { thread: here.thread, focus: None })).or_else(parent) else { return };
        if back.thread != here.thread {
            self.open_thread(back.thread);
            self.focus_when_open.set(back.focus);
            return;
        }
        if self.view.borrow_mut().set_focus(back.focus) {
            self.focus_changed();
        }
    }

    fn focus_changed(&self) {
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
    }

    // ---- Sending

    /// Puts `text` back into the composer, saying why it wasn't sent.
    pub fn refill(&self, text: String, message: String) {
        self.refills.set(self.refills.get() + 1);
        self.shown.refill.set((self.refills.get(), text, message));
    }

    /// The user's message for the open thread. A command Kapelle carries out itself (`/model`,
    /// `/effort`, `/clear`, `/rename`) is carried out instead. `Err`: why it wasn't sent.
    pub fn send_message(&self, text: String) -> Result<(), String> {
        let Some(thread) = self.open.get() else { return Err("Open a thread first.".into()) };
        let reason = self.shown.thread.with_untracked(|shown| shown.read_only.clone());
        if !reason.is_empty() {
            return Err(reason);
        }
        if let Some(local) = local_command(&text) {
            return self.run_local(thread, local);
        }
        let project = self.threads.borrow().iter().find(|view| view.thread.id == thread).map(|view| view.thread.project).or(self.new_in.get());
        let picked = self.picked.borrow().clone();
        match (project, picked) {
            (Some(project), Some((model, permission_mode))) => {
                let profile = self.shown_profile();
                self.send(Command::Send { thread, project, text, images: Vec::new(), files: Vec::new(), model, permission_mode, profile });
                Ok(())
            }
            _ => Err("Kapelle isn't ready yet.".into()),
        }
    }

    fn run_local(&self, thread: Id, local: Local) -> Result<(), String> {
        let picked = self.picked.borrow().clone();
        let exists = self.exists(thread);
        match local {
            Local::Model(name) | Local::Effort(name) if name.is_empty() => {
                self.shown.picker_asked.update(|n| *n += 1);
                Ok(())
            }
            Local::Model(name) => {
                let Some((current, mode)) = picked else { return Err("Kapelle isn't ready yet.".into()) };
                let wanted = name.to_lowercase();
                let found = self.shown.providers.with_untracked(|providers| {
                    providers
                        .iter()
                        .filter(|provider| provider.id == current.provider)
                        .flat_map(|provider| &provider.models)
                        .find(|model| model.id.to_lowercase() == wanted || model.name.to_lowercase() == wanted)
                        .cloned()
                });
                let Some(model) = found else { return Err(format!("There is no model called “{name}”.")) };
                let options = model
                    .options
                    .iter()
                    .filter_map(|option| {
                        let now = current.options.get(&option.id).filter(|value| option.values.contains(value));
                        now.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
                    })
                    .collect();
                self.pick(ModelChoice { provider: current.provider.clone(), model: model.id.clone(), options }, mode);
                Ok(())
            }
            Local::Effort(level) => {
                let Some((mut current, mode)) = picked else { return Err("Kapelle isn't ready yet.".into()) };
                let option = self.shown.providers.with_untracked(|providers| {
                    providers
                        .iter()
                        .filter(|provider| provider.id == current.provider)
                        .flat_map(|provider| &provider.models)
                        .find(|model| model.id == current.model)
                        .and_then(|model| model.options.iter().find(|option| option.id == "effort"))
                        .cloned()
                });
                let Some(option) = option else { return Err("This model has no effort to set.".into()) };
                let Some(value) = option.values.iter().find(|value| value.eq_ignore_ascii_case(&level)) else {
                    return Err(format!("The effort can be {}.", option.values.join(", ")));
                };
                current.options.insert("effort".into(), value.clone());
                self.pick(current, mode);
                Ok(())
            }
            Local::Clear => match self.open_project() {
                Some(project) => {
                    self.new_thread(project);
                    Ok(())
                }
                None => Err("This thread has no project.".into()),
            },
            Local::Rename(title) if title.is_empty() => Err("Say the new name after /rename.".into()),
            Local::Rename(_) if !exists => Err("A thread can be renamed once it has a message.".into()),
            Local::Rename(title) => {
                self.send(Command::RenameThread { thread, title });
                Ok(())
            }
        }
    }

    /// The model and mode for the open thread's next message.
    pub fn pick(&self, model: ModelChoice, permission_mode: PermissionMode) {
        *self.picked.borrow_mut() = Some((model.clone(), permission_mode));
        self.shown.picked.set(Some((model.clone(), permission_mode)));
        let exists = self.open.get().filter(|thread| self.exists(*thread));
        if let Some(thread) = exists {
            self.send(Command::SetThreadOptions { thread, model, permission_mode });
        } else {
            self.refresh_speakers();
        }
    }

    pub fn stop(&self) {
        if let Some(thread) = self.open.get() {
            self.send(Command::Stop { thread });
        }
    }

    pub fn answer_approval(&self, item: &str, allow: bool) {
        if let (Some(thread), Some(item)) = (self.open.get(), id(item)) {
            self.send(Command::AnswerApproval { thread, item, allow });
        }
    }

    pub fn answer_question(&self, item: &str, answers: std::collections::BTreeMap<String, Vec<String>>) {
        if let (Some(thread), Some(item)) = (self.open.get(), id(item)) {
            self.send(Command::AnswerQuestion { thread, item, answers });
        }
    }

    pub fn send_queued_now(&self, queued: &str) {
        if let (Some(thread), Some(queued)) = (self.open.get(), id(queued)) {
            self.send(Command::SendQueuedNow { thread, queued });
        }
    }

    pub fn remove_queued(&self, queued: &str) {
        if let (Some(thread), Some(queued)) = (self.open.get(), id(queued)) {
            self.send(Command::RemoveQueued { thread, queued });
        }
    }

    /// Takes a waiting message out of the queue and gives its text, for editing.
    pub fn take_queued(&self, queued: &str) -> String {
        let text = self.view.borrow().shown_rows().iter().rev().find(|row| row.kind == RowKind::Queued && row.item == queued).map(|row| row.text.clone()).unwrap_or_default();
        self.remove_queued(queued);
        text
    }

    pub fn give_secret(&self, ask: &str, value: String) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::GiveSecret { thread, ask, value: kapelle_core::secrets::Secret(value) });
        }
    }

    pub fn refuse_secret(&self, ask: &str) {
        if let (Some(thread), Some(ask)) = (self.open.get(), id(ask)) {
            self.send(Command::RefuseSecret { thread, ask });
        }
    }

    /// What was typed for `thread` and not sent.
    pub fn draft(&self, thread: Id) -> String {
        self.drafts.borrow().get(&thread).cloned().unwrap_or_default()
    }

    pub fn keep_draft(&self, thread: Id, text: String) {
        if text.is_empty() {
            self.drafts.borrow_mut().remove(&thread);
        } else {
            self.drafts.borrow_mut().insert(thread, text);
        }
    }

    // ---- The sidebar

    /// Folds or unfolds a project (`project:<id>`) or a project's "Settled" group
    /// (`settled:<id>`). Not while filtering.
    pub fn toggle_fold(&self, row: &str) {
        if self.shown.filter.with_untracked(|filter| !filter.trim().is_empty()) {
            return;
        }
        let Some((what, project)) = row.split_once(':').and_then(|(what, project)| Some((what, id(project)?))) else { return };
        {
            let mut state = self.state.borrow_mut();
            let set = match what {
                "project" => &mut state.folds.closed_projects,
                "settled" => &mut state.folds.open_settled,
                _ => return,
            };
            if !set.remove(&project) {
                set.insert(project);
            }
        }
        self.save_state();
        self.refresh_sidebar();
    }

    pub fn set_filter(&self, text: String) {
        self.shown.filter.set(text);
        self.refresh_sidebar();
    }

    pub fn set_sidebar_hidden(&self, hidden: bool) {
        self.shown.sidebar_hidden.set(hidden);
        self.state.borrow_mut().sidebar_hidden = hidden;
        self.save_state();
    }

    /// Shows `profile`'s projects, and the thread it had open when another was shown.
    pub fn show_profile(&self, profile: Id) {
        if self.shown_profile() == Some(profile) {
            return;
        }
        if let (Some(shown), Some(open)) = (self.shown_profile(), self.open.get())
            && self.exists(open)
        {
            self.state.borrow_mut().open_threads.insert(shown, open);
        }
        self.state.borrow_mut().profile = Some(profile);
        self.save_state();
        let remembered = self.state.borrow().open_threads.get(&profile).copied().filter(|thread| self.exists(*thread));
        match remembered {
            Some(thread) => self.open_thread(thread),
            None => self.close_thread(),
        }
        self.refresh_sidebar();
    }

    fn save_state(&self) {
        let text = serde_json::to_string_pretty(&*self.state.borrow()).unwrap_or_default();
        let saved = self.ui_file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.ui_file, text));
        if let Err(err) = saved {
            log::warn!("couldn't save {}: {err}", self.ui_file.display());
        }
    }
}

/// Makes `rows` hold `new` with the fewest changes: what is the same at both ends stays.
pub fn sync_rows<T: PartialEq + Clone + 'static>(rows: Rows<T>, new: Vec<T>) {
    let old_len = rows.len_untracked();
    let same_start = (0..old_len.min(new.len())).take_while(|&i| rows.row(i).with_untracked(|row| *row == new[i])).count();
    let room = old_len.min(new.len()) - same_start;
    let same_end = (1..=room).take_while(|&k| rows.row(old_len - k).with_untracked(|row| *row == new[new.len() - k])).count();
    let (old_mid, new_mid) = (old_len - same_end - same_start, new.len() - same_end - same_start);
    let shared = old_mid.min(new_mid);
    for (n, row) in new[same_start..same_start + shared].iter().enumerate() {
        rows.set(same_start + n, row.clone());
    }
    for (n, row) in new[same_start + shared..same_start + new_mid].iter().enumerate() {
        rows.insert(same_start + shared + n, row.clone());
    }
    for _ in shared..old_mid {
        rows.remove(same_start + shared);
    }
}

/// An `Rc<Win>` the views share.
pub type Shared = Rc<Win>;
