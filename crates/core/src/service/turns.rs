//! Sending a message, and what comes back from the agent: items that
//! start, grow and finish, and turns that end.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

use super::remote_jobs::agent_note;
use super::remote_sessions::{Starting, Then};
use super::attached_files::{Placed, Placing};
use super::secrets::SecretWait;
use super::{Internal, Service, handover};
use crate::access::host::ClientId;
use crate::agent::{AgentError, AgentEvent, AgentTask, Answer, Bridge, SessionCommand, SessionHandle, SessionSpec, TurnOutcome};
use crate::model::{
    AgentSwitch, ApprovalState, AttachedFile, BackgroundTask, ContextUse, Id, Item, ItemBody, ModelChoice, PastedImage, PermissionMode, Project, RequestState, TaskEnd,
    Thread, ThreadState, TitleSource, ToolStatus, Ts, first_line_title, next_project_color, thread_state,
};
use crate::protocol::Event;
use crate::{attached, pasted, scratch};

/// What a thread is doing right now. Threads with nothing going on have none.
#[derive(Default)]
pub(super) struct Live {
    pub session: Option<Session>,
    /// From a message being taken until the turn it started has ended.
    pub turn_running: bool,
    /// The last turn failed; cleared by the next message, or the agent's next turn of its own.
    pub failed: bool,
    /// The user asked for what is running to stop.
    pub stopping: bool,
    /// The message a just-started process was sent and hasn't begun on: if
    /// it turns out to have lost the conversation, the message goes to a
    /// fresh one.
    pub unanswered: Option<String>,
    /// The session waits to start, for a project on another machine.
    pub starting: Option<Starting>,
    /// Its jobs running on another machine.
    pub pc_jobs: u32,
    /// A note that some of them ended is being put together, or is owed from before a restart.
    pub noting: bool,
    /// A task's: the title of the tool it used last, empty if it used none; `None` until looked up.
    pub last_tool: Option<String>,
    /// A task's: when it began to run, kept while it runs or needs the user, whatever turns end
    /// or messages come meanwhile; `None` once it has ended.
    pub since: Option<Ts>,
    /// The secrets its agent asked the user for and waits on, oldest first.
    pub secrets: Vec<SecretWait>,
    /// The message the agent is handed once its attached files are on the machine the project
    /// is on.
    pub placing: Option<Placing>,
    /// The paths on the machine its project is on where files attached to its messages were
    /// copied: its agent reads them there unasked.
    pub placed_files: HashSet<String>,
}

impl Live {
    /// Busy, or with jobs on another machine running or just ended.
    pub fn working(&self) -> bool {
        self.busy() || self.pc_jobs > 0 || self.noting
    }

    /// Its agent is at work, or waits for an answer.
    pub fn busy(&self) -> bool {
        self.turn_running
            || self.needs_user()
            || self.session.as_ref().is_some_and(|session| !session.tasks.is_empty() || session.turn_expected.is_some())
    }

    /// The agent waits for an answer: to a question or an approval, or for a secret.
    pub fn needs_user(&self) -> bool {
        self.pending_request().is_some() || !self.secrets.is_empty()
    }

    /// The question or approval the agent waits on, the oldest if there are several.
    pub fn pending_request(&self) -> Option<&Item> {
        let session = self.session.as_ref()?;
        session
            .active
            .values()
            .filter(|item| {
                matches!(
                    item.body,
                    ItemBody::Question { state: RequestState::Pending, .. }
                        | ItemBody::Approval { state: ApprovalState::Pending, .. }
                )
            })
            .min_by_key(|item| (item.created_at, item.id))
    }

    /// Its agent's turn isn't over: it runs, waits for an answer, or has subagents at work whose
    /// findings the agent takes up in a turn of its own, which is about to begin once they ended;
    /// or a note that jobs ended is on its way to the agent. Commands it left running in the
    /// background don't count, nor do its jobs on another machine: the agent ended its turn on
    /// them, and that is the turn the user waits for.
    pub fn in_turn(&self) -> bool {
        self.turn_running
            || self.noting
            || self.needs_user()
            || self.session.as_ref().is_some_and(|session| {
                session.tasks.iter().any(|task| task.kind == "subagent") || (session.turn_expected.is_some() && session.subagents_ended)
            })
    }
}

/// An agent's process for one thread.
pub(super) struct Session {
    pub handle: SessionHandle,
    pub epoch: u64,
    /// The agent's names for the items it started, and ours.
    keys: HashMap<String, Id>,
    /// Items that can still change: streaming, running, waiting. What is in
    /// here is newer than the database's copy.
    pub active: HashMap<Id, Item>,
    /// Text that came since the window was last handed any, in order.
    pending: Vec<(Id, String)>,
    /// Items changed since they were last written to the database.
    dirty: HashSet<Id>,
    /// What the agent runs in the background (subagents, commands).
    pub tasks: Vec<BackgroundTask>,
    /// Its background work, or the last of its subagents, just ended: the
    /// agent is about to begin a turn of its own on what came of it. Until
    /// then, or until this moment passes, the thread still counts as
    /// working.
    pub turn_expected: Option<Instant>,
    /// Subagents were among the work that ended and set `turn_expected`: the turn to come takes
    /// up what they found. After commands alone it may not come at all.
    pub subagents_ended: bool,
    /// When it last did or was told anything.
    pub last_active: Instant,
    /// It was told to end.
    pub closing: bool,
    /// It was started without the thread's old conversation: the first
    /// message sent on it carries the thread's history.
    pub owes_history: bool,
    /// The model, its options and the permission mode it was started with.
    pub started_with: (ModelChoice, PermissionMode),
    /// Its project is on another machine.
    pub remote: bool,
    /// Why it couldn't begin, as its agent said before it exited.
    pub not_started: Option<String>,
}

/// A task as the agent describes it, as the window shows it: tied to the
/// item that started it, and since when it runs.
fn background_task(task: AgentTask, keys: &HashMap<String, Id>, known: &[BackgroundTask], now: crate::model::Ts) -> BackgroundTask {
    let started_at = known.iter().find(|known| known.id == task.id).map_or(now, |known| known.started_at);
    BackgroundTask {
        item: task.key.as_ref().and_then(|key| keys.get(key)).copied(),
        kind: if task.subagent { "subagent" } else { "command" }.into(),
        agent: task.agent,
        description: task.description,
        last_tool: task.last_tool,
        started_at,
        // What the agent runs in the background runs; the window sees whether its subagent waits.
        state: "running".into(),
        id: task.id,
    }
}

/// What the user is told when `provider`'s agent couldn't be started.
pub(super) fn start_failed(provider: &str, err: &AgentError) -> String {
    format!("Couldn't start {}: {err}. Run `{provider}` in a terminal to fix this.", handover::program(provider)).replace(".. Run", ". Run")
}

/// How long after its background work ended an agent is given to begin
/// the turn that reports on it, before the thread counts as idle.
const TURN_EXPECTED: std::time::Duration = std::time::Duration::from_secs(1);

/// Ends what is unfinished about an item: text no longer arriving, a
/// question no longer asked, and, unless the turn completed, a tool no
/// longer running. Says whether anything changed.
fn bring_to_rest(body: &mut ItemBody, completed: bool) -> bool {
    match body {
        ItemBody::AssistantMessage { streaming, .. } | ItemBody::Reasoning { streaming, .. } if *streaming => {
            *streaming = false;
            true
        }
        ItemBody::ToolCall { status, .. } if !completed && *status == ToolStatus::Running => {
            *status = ToolStatus::Failed;
            true
        }
        ItemBody::Question { state, .. } if *state == RequestState::Pending => {
            *state = RequestState::Cancelled;
            true
        }
        ItemBody::Approval { state, .. } if *state == ApprovalState::Pending => {
            *state = ApprovalState::Cancelled;
            true
        }
        ItemBody::Notice { working, .. } if *working => {
            *working = false;
            true
        }
        _ => false,
    }
}

/// Whether more is to come for an item.
fn changeable(body: &ItemBody) -> bool {
    match body {
        ItemBody::AssistantMessage { streaming, .. } | ItemBody::Reasoning { streaming, .. } => *streaming,
        ItemBody::ToolCall { status, .. } => *status == ToolStatus::Running,
        ItemBody::Question { state, .. } => *state == RequestState::Pending,
        ItemBody::Approval { state, .. } => *state == ApprovalState::Pending,
        ItemBody::Notice { working, .. } => *working,
        _ => false,
    }
}

impl Service {
    /// The user's message for `thread`, with the images pasted into it;
    /// the first one makes the thread.
    pub(super) fn send(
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
        let pasted = match self.save_pasted(&images) {
            Ok(paths) => paths,
            Err(message) => return self.emit(Event::SendFailed { thread, text, message, images, files }),
        };
        let saved = match self.save_attached(thread, &files) {
            Ok(saved) => saved,
            Err(message) => {
                for path in pasted {
                    let _ = std::fs::remove_file(path);
                }
                return self.emit(Event::SendFailed { thread, text, message, images, files });
            }
        };
        let text = pasted::attach(&text, &pasted, &self.paths.pasted_dir());
        let text = attached::attach(&text, &saved, &self.paths.attached_dir());
        // A message not taken leaves nothing: what was saved for it goes, and
        // it goes back as it came, its images and files for the composer to
        // hold again.
        let refuse = |service: &Service, message: String| {
            for path in &pasted {
                let _ = std::fs::remove_file(path);
            }
            for file in &saved {
                let _ = std::fs::remove_file(&file.path);
            }
            // Only if empty: the thread's earlier files stay.
            let _ = std::fs::remove_dir(service.paths.attached_dir().join(thread.to_string()));
            service.emit(Event::SendFailed { thread, text: written.clone(), message, images: images.clone(), files: files.clone() });
        };
        let now = self.clock.now();
        // Scratch is made by its first chat; undone if that chat's message isn't taken.
        let made_scratch = project == self.store.scratch() && !self.projects.iter().any(|known| known.id == project);
        if made_scratch {
            self.make_scratch_project(now);
        }
        let Some(project) = self.projects.iter().find(|known| known.id == project).cloned() else {
            return refuse(self, "This project isn't in Kapelle any more.".into());
        };
        let unmake_scratch = |service: &mut Service| {
            if made_scratch {
                service.projects.retain(|known| known.id != project.id);
                let deleted = service.store.delete_project(project.id);
                service.check(deleted);
            }
        };
        if project.scratch {
            if let Err(err) = std::fs::create_dir_all(&project.path) {
                unmake_scratch(self);
                return refuse(self, format!("Kapelle couldn't make {}: {err}", project.path.display()));
            }
        } else if !project.is_remote(self.store.machine()) && !project.path.is_dir() {
            return refuse(self, format!("The project's folder is missing: {}", project.path.display()));
        }
        if project.is_remote(self.store.machine()) && self.adapter(&model.provider).is_some_and(|adapter| !adapter.works_on_other_machines()) {
            let name = self.agent_name(&model.provider);
            return refuse(self, format!("{name} doesn't work in projects on another machine; pick another agent for this thread."));
        }
        let is_new = !self.threads.contains_key(&thread);
        if is_new {
            // Named by what was written, before the images and files it
            // shows; without words, by its first image or file.
            let first_file = saved.first().and_then(|file| file.path.file_name()).map(|name| name.to_string_lossy().into_owned());
            let title = match first_file {
                _ if !written.trim().is_empty() => first_line_title(&written),
                Some(name) if pasted.is_empty() => first_line_title(&name),
                _ => first_line_title(&text),
            };
            let made = Thread { profile: if project.scratch { profile } else { None }, ..self.new_thread(thread, &project, title, model.clone(), permission_mode, now) };
            self.threads.insert(thread, made);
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
                return refuse(self, format!("The chat's folder is missing: {}", folder.display()));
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
            return refuse(self, format!("Kapelle couldn't make {}: {err}", folder.display()));
        }
        self.set_thread_options(thread, model, permission_mode);
        if self.live.get(&thread).is_some_and(|live| live.turn_running) {
            // The agent is busy: the message waits its turn.
            return self.enqueue(thread, text);
        }
        if let Err(message) = self.deliver(thread, &text, None) {
            if is_new {
                // As if it had never been sent.
                self.threads.remove(&thread);
                self.live.remove(&thread);
                let undone = self.store.delete_thread(thread);
                self.check(undone);
                // Only if empty: a folder that holds anything is never deleted.
                if let Some(folder) = made_folder {
                    let _ = std::fs::remove_dir(folder);
                }
                unmake_scratch(self);
            }
            return refuse(self, message);
        }
        if is_new {
            self.request_title(thread, super::titles::first_message_input(&text), false);
        }
    }

    /// A thread of `project` as its first message makes it, before anything is stored.
    pub(super) fn new_thread(&self, id: Id, project: &Project, title: String, model: ModelChoice, permission_mode: PermissionMode, now: Ts) -> Thread {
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
            switched: Vec::new(),
            task: None,
        }
    }

    /// Saves pasted images; if one can't be, none is kept.
    fn save_pasted(&self, images: &[PastedImage]) -> Result<Vec<PathBuf>, String> {
        let dir = self.paths.pasted_dir();
        let mut saved = Vec::new();
        for image in images {
            match pasted::save(&dir, image) {
                Ok(path) => saved.push(path),
                Err(message) => {
                    for path in saved {
                        let _ = std::fs::remove_file(path);
                    }
                    return Err(message);
                }
            }
        }
        Ok(saved)
    }

    /// Saves attached files in `thread`'s folder; if one can't be, none is kept.
    fn save_attached(&self, thread: Id, files: &[AttachedFile]) -> Result<Vec<attached::Saved>, String> {
        let dir = self.paths.attached_dir().join(thread.to_string());
        let mut saved = Vec::new();
        for file in files {
            match attached::save(&dir, file) {
                Ok(file) => saved.push(file),
                Err(message) => {
                    for file in saved {
                        let _ = std::fs::remove_file(file.path);
                    }
                    // Only if empty: the thread's earlier files stay.
                    let _ = std::fs::remove_dir(&dir);
                    return Err(message);
                }
            }
        }
        Ok(saved)
    }

    /// The pasted images a message links to, read to go to the agent; those
    /// gone from the disk are left out.
    pub(super) fn attachments(&self, text: &str) -> Vec<PastedImage> {
        pasted::found_in(text, &self.paths.pasted_dir()).iter().filter_map(|path| pasted::load(path)).collect()
    }

    /// The project kept for scratch chats, as it is made.
    pub(super) fn scratch_project(&self, now: Ts) -> Project {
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
        }
    }

    /// Makes the project kept for scratch chats, in memory and stored.
    fn make_scratch_project(&mut self, now: Ts) {
        let project = self.scratch_project(now);
        let stored = self.store.put_project(&project);
        self.check(stored);
        self.projects.push(project);
    }

    /// Puts a message into a thread and before its agent, starting the
    /// agent if it isn't running. On `Err` nothing of the message is left.
    /// `note`: it is Kapelle's note that jobs ended, with this title.
    pub(super) fn deliver(&mut self, thread: Id, text: &str, note: Option<&str>) -> Result<(), String> {
        let now = self.clock.now();
        let Some(known) = self.threads.get_mut(&thread) else { return Err("This thread is gone.".into()) };
        // A message wakes a settled thread, however it came to be settled.
        let settled = thread_state(known, false, now, self.config.auto_settle_days) == ThreadState::Settled;
        if settled {
            known.settled_at = None;
            known.unsettled_at = Some(now);
        }
        known.last_activity_at = now;
        // What comes by itself goes to the agent again; held again if this fails.
        let held = std::mem::take(&mut known.held);
        let project = known.project;
        let picked = (known.model.clone(), known.permission_mode);
        let item = Item {
            id: Id::new(),
            thread,
            parent: None,
            created_at: now,
            updated_at: now,
            body: match note {
                Some(title) => ItemBody::JobNote { title: title.to_string(), text: text.to_string(), in_turn: false },
                None => ItemBody::UserMessage { text: text.to_string() },
            },
        };
        // The thread first: its items hang on it.
        let stored = self.store.put_thread(known).and_then(|()| self.store.append_item(&item));
        if self.check(stored).is_none() {
            if let Some(known) = self.threads.get_mut(&thread) {
                known.held = held;
            }
            return Err("The message couldn't be saved.".into());
        }
        // A process started with another model or mode is ended: the next one
        // carries the conversation on with what is picked now.
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut())
            && !session.closing
            && session.started_with != picked
        {
            session.closing = true;
            session.handle.send(SessionCommand::Close);
        }
        // A process that was told to end is as good as gone.
        let fresh = self.live.get(&thread).and_then(|live| live.session.as_ref()).is_none_or(|session| session.closing);
        if fresh {
            // What the process being replaced still had going ends with it.
            self.settle_items(thread, false);
        }
        // The agent is told a note is Kapelle's, not the user's.
        let outgoing = match note {
            Some(_) => agent_note(text),
            None => text.to_string(),
        };
        let started = if fresh { self.begin_session(thread, Then::Deliver(outgoing.clone())) } else { Ok(true) };
        let started = match started {
            Ok(started) => started,
            Err(err) => {
                let undone = self.store.delete_item(item.id);
                self.check(undone);
                if held {
                    self.change_thread(thread, |known| known.held = true);
                }
                return Err(start_failed(&self.threads[&thread].provider, &err));
            }
        };
        if self.sink.is_open(thread) {
            self.emit(Event::ItemAdded { item });
        }
        let live = self.live.entry(thread).or_default();
        live.turn_running = true;
        live.failed = false;
        live.stopping = false;
        self.task_started(thread);
        // A session that waits to start is handed the message when it does.
        if started {
            self.hand_over(thread, &outgoing, fresh);
        }
        if let Some(project) = self.projects.iter_mut().find(|known| known.id == project) {
            project.last_used_at = now;
            let stored = self.store.put_project(project);
            self.check(stored);
        }
        self.sidebar_dirty = true;
        Ok(())
    }

    /// Hands a thread's agent a message, after the thread's history if its
    /// session owes it. `fresh`: the session was started for it.
    pub(super) fn hand_over(&mut self, thread: Id, text: &str, fresh: bool) {
        if !self.place_files(thread, text, fresh, false) {
            self.hand_over_placed(thread, text, fresh, None);
        }
    }

    /// `hand_over`, with the files the message has attached where `placed` says, for a project
    /// on another machine; here if `None`.
    pub(super) fn hand_over_placed(&mut self, thread: Id, text: &str, fresh: bool, placed: Option<&Placed>) {
        let for_agent = self.for_agent(text, placed);
        let (outgoing, handed) = self.outgoing(thread, &for_agent);
        let images = self.attachments(text);
        if handed {
            // The first history a new agent gets says who it took over from.
            let switch = self.threads.get(&thread).and_then(|known| known.switched.last().filter(|switch| !switch.handed).map(|switch| (switch.from.clone(), known.provider.clone())));
            let note = match switch {
                Some((from, to)) => {
                    self.change_thread(thread, |known| known.switched.last_mut().into_iter().for_each(|switch| switch.handed = true));
                    format!("{} took over from {} and was given the thread's history.", self.agent_name(&to), self.agent_name(&from))
                }
                None => handover::HANDED.to_string(),
            };
            self.append_note(thread, ItemBody::notice(note));
        }
        let Some(live) = self.live.get_mut(&thread) else { return };
        live.unanswered = fresh.then(|| text.to_string());
        if let Some(session) = &mut live.session {
            session.last_active = Instant::now();
            session.handle.send(SessionCommand::User { text: outgoing, images });
        }
    }

    /// Starts the agent's process for a thread, carrying on its
    /// conversation if it has one, with the model, its options and the
    /// permission mode `picked`; the thread's if `None`. For a project on
    /// another machine, `prompt` says where it works and how; the plain one
    /// if `None`. A session that doesn't start takes its token with it.
    pub(super) fn start_session(&mut self, thread: Id, prompt: Option<String>, picked: Option<(ModelChoice, PermissionMode)>) -> Result<(), AgentError> {
        let started = self.start_process(thread, prompt, picked);
        if started.is_err() {
            self.drop_mcp_token(thread);
        }
        started
    }

    /// `start_session`, but for the token.
    fn start_process(&mut self, thread: Id, prompt: Option<String>, picked: Option<(ModelChoice, PermissionMode)>) -> Result<(), AgentError> {
        let known = &self.threads[&thread];
        let adapter = self
            .adapter(&known.provider)
            .ok_or_else(|| AgentError(format!("Kapelle has no agent called `{}`", known.provider)))?;
        let (model, permission_mode) = picked.unwrap_or_else(|| (known.model.clone(), known.permission_mode));
        let mut spec = SessionSpec {
            cwd: self.folder(known.project, Some(thread)).ok_or_else(|| AgentError("the thread's project is gone".into()))?,
            model: model.model.clone(),
            options: model.options.clone(),
            permission_mode,
            resume: known.session.clone(),
            fork: known.fork_session && known.session.is_some(),
            new_session: Id::new(),
            remote: None,
            usage: self.usage_for_agents(),
            bridge: None,
            tasks: false,
            read_dirs: Vec::new(),
        };
        let started_with = (model, permission_mode);
        let owes_history = spec.resume.is_none();
        // Its folder isn't here: it works in a stand-in, and its tools are
        // the `kapelle` ones.
        let remote = self.remote_project(known.project);
        if let Some(project) = &remote {
            spec.remote = Some(self.remote_session(project, prompt)?);
            spec.cwd = self.paths.stand_in(project.id);
        } else {
            // Here, the files attached to its messages are read where they are kept, unasked.
            let attached = self.paths.attached_dir();
            if std::fs::create_dir_all(&attached).is_ok() {
                spec.read_dirs.push(attached);
            }
        }
        // The `kapelle` server, reached by a bridge that shows the session's token, for a session
        // offered any of its tools.
        let offer = self.offer(thread);
        spec.tasks = offer.tasks;
        if offer.any() {
            let token = self.mcp_token_for(thread);
            spec.bridge = Some(Bridge::new(&self.bridge_program, &self.paths.mcp_socket(), &token));
        }
        let (events, mut receiver) = unbounded_channel();
        let handle = adapter.start(spec, events)?;
        let epoch = self.next_epoch;
        self.next_epoch += 1;
        let internal = self.internal.clone();
        tokio::spawn(async move {
            while let Some(event) = receiver.recv().await {
                if internal.send(Internal::Agent { thread, epoch, event }).is_err() {
                    break;
                }
            }
        });
        self.live.entry(thread).or_default().session = Some(Session {
            handle,
            epoch,
            keys: HashMap::new(),
            active: HashMap::new(),
            pending: Vec::new(),
            dirty: HashSet::new(),
            tasks: Vec::new(),
            turn_expected: None,
            subagents_ended: false,
            last_active: Instant::now(),
            closing: false,
            owes_history,
            started_with,
            remote: remote.is_some(),
            not_started: None,
        });
        Ok(())
    }

    /// What to send a thread's agent for `text`: the text, after the
    /// thread's history if its session owes it; and whether it went.
    pub(super) fn outgoing(&mut self, thread: Id, text: &str) -> (String, bool) {
        let owed = self
            .live
            .get_mut(&thread)
            .and_then(|live| live.session.as_mut())
            .is_some_and(|session| std::mem::take(&mut session.owes_history));
        if !owed {
            return (text.to_string(), false);
        }
        let items = self.check(self.store.items(thread)).unwrap_or_default();
        // A switch takes effect as the new agent is handed the thread: what the old one still
        // said after it was picked (it was mid-turn) is the old one's.
        let now = self.clock.now();
        if let Some(switch) = self.threads.get_mut(&thread).and_then(|known| known.switched.last_mut()).filter(|switch| !switch.handed) {
            switch.at = switch.at.max(now);
        }
        let Some(known) = self.threads.get(&thread) else { return (text.to_string(), false) };
        // The agent the message goes to: the session's.
        let provider = self.live.get(&thread).and_then(|live| live.session.as_ref()).map_or(known.provider.as_str(), |session| session.started_with.0.provider.as_str());
        let limit = self.adapter(provider).and_then(|adapter| adapter.message_bytes());
        let speaker = |at: Ts| self.agent_name(handover::speaker(known, at));
        match handover::history(&items, &speaker, handover::budget(limit, text)) {
            Some(history) => (format!("{history}{text}"), true),
            None => (text.to_string(), false),
        }
    }

    /// Something from a thread's agent.
    pub(super) fn agent_event(&mut self, thread: Id, epoch: u64, event: AgentEvent) {
        let is_open = self.sink.is_open(thread);
        let now = self.clock.now();
        let Some(live) = self.live.get_mut(&thread) else { return };
        // From a process this thread no longer uses.
        let Some(session) = live.session.as_mut().filter(|session| session.epoch == epoch) else { return };
        session.last_active = Instant::now();
        match event {
            AgentEvent::SessionStarted { session: name } => {
                let provider = session.started_with.0.provider.clone();
                if let Some(known) = self.threads.get_mut(&thread) {
                    match known.switched.last_mut() {
                        // The thread went to another agent while this one was starting: the
                        // conversation is the old agent's, kept with the switch.
                        Some(switch) if provider != known.provider && switch.from == provider && !switch.handed => {
                            switch.session = Some(name);
                            switch.fork_session = false;
                        }
                        _ => {
                            known.session = Some(name);
                            // A fork is made once: from here on the thread carries on its own session.
                            known.fork_session = false;
                        }
                    }
                    let stored = self.store.put_thread(known);
                    self.check(stored);
                    self.sidebar_dirty = true;
                }
            }
            AgentEvent::TurnStarted => {
                live.unanswered = None;
                session.turn_expected = None;
                if !live.turn_running {
                    // One of its own, after background work: the thread
                    // shows where it began. How the last turn ended is no
                    // longer the news.
                    live.turn_running = true;
                    live.failed = false;
                    self.sidebar_dirty = true;
                    self.append_note(thread, ItemBody::TurnStart);
                }
            }
            AgentEvent::ApprovalAsked { key, parent, body, input } => {
                if !self.allow_unasked(thread, &body, &input) {
                    self.agent_event(thread, epoch, AgentEvent::ItemStarted { key, parent, body });
                }
            }
            AgentEvent::ItemStarted { key, parent, body } => self.add_item(thread, key, parent, body),
            AgentEvent::TextDelta { key, delta } => {
                let Some(item) = session.keys.get(&key).and_then(|id| session.active.get_mut(id)) else { return };
                let (ItemBody::AssistantMessage { text, .. } | ItemBody::Reasoning { text, .. }) = &mut item.body else {
                    return;
                };
                text.push_str(&delta);
                item.updated_at = now;
                session.dirty.insert(item.id);
                self.persist_at.get_or_insert_with(|| Instant::now() + self.timings.persist);
                if is_open {
                    match session.pending.last_mut() {
                        Some((last, gathered)) if *last == item.id => gathered.push_str(&delta),
                        _ => session.pending.push((item.id, delta)),
                    }
                    self.flush_at.get_or_insert_with(|| Instant::now() + self.timings.flush);
                }
            }
            AgentEvent::ItemUpdated { key, body } => {
                let Some(mut item) = session.keys.get(&key).and_then(|id| session.active.remove(id)) else { return };
                item.body = body;
                item.updated_at = now;
                // Text still waiting for it goes out first, so that what was
                // appended is always the whole of what streamed.
                for (id, delta) in std::mem::take(&mut session.pending) {
                    if id == item.id {
                        self.sink.emit(Event::TextAppended { thread, item: id, delta });
                    } else {
                        session.pending.push((id, delta));
                    }
                }
                session.dirty.remove(&item.id);
                if changeable(&item.body) {
                    session.active.insert(item.id, item.clone());
                }
                let stored = self.store.update_item(&item);
                self.link_task_item(thread, item.id, &item.body);
                self.task_tool_used(thread, &item.body);
                if is_open {
                    self.sink.emit(Event::ItemChanged { item });
                }
                self.check(stored);
            }
            AgentEvent::Tasks { tasks } => {
                let had_subagents = session.tasks.iter().any(|task| task.kind == "subagent");
                let has_subagents = tasks.iter().any(|task| task.subagent);
                // The last subagent ending is expected to bring a turn even while commands run on.
                if !live.turn_running && ((tasks.is_empty() && !session.tasks.is_empty()) || (had_subagents && !has_subagents)) {
                    session.turn_expected = Some(Instant::now() + TURN_EXPECTED);
                    session.subagents_ended = had_subagents;
                }
                session.tasks = tasks.into_iter().map(|task| background_task(task, &session.keys, &session.tasks, now)).collect();
                self.sidebar_dirty = true;
                self.emit_background(thread);
            }
            AgentEvent::Context { used, window } => {
                let context = Some(ContextUse { used, window });
                if let Some(known) = self.threads.get_mut(&thread)
                    && known.context != context
                {
                    known.context = context;
                    let stored = self.store.put_thread(known);
                    self.check(stored);
                    self.sidebar_dirty = true;
                }
            }
            AgentEvent::Commands { commands } => {
                if let Some(project) = self.threads.get(&thread).map(|known| known.project) {
                    self.commands_listed(project, commands);
                }
            }
            AgentEvent::TurnFinished { outcome } => self.finish_turn(thread, outcome),
            AgentEvent::SessionMissing => self.session_missing(thread),
            AgentEvent::NotStarted { reason } => session.not_started = Some(reason),
            AgentEvent::Exited { detail } => self.session_exited(thread, detail),
        }
    }

    /// An item `thread`'s session started, by its key there, under the item keyed `parent`.
    pub(super) fn add_item(&mut self, thread: Id, key: String, parent: Option<String>, body: ItemBody) {
        let is_open = self.sink.is_open(thread);
        let now = self.clock.now();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let item = Item {
            id: Id::new(),
            thread,
            parent: parent.and_then(|parent| session.keys.get(&parent).copied()),
            created_at: now,
            updated_at: now,
            body,
        };
        session.keys.insert(key, item.id);
        if changeable(&item.body) {
            session.active.insert(item.id, item.clone());
        }
        let stored = self.store.append_item(&item);
        let asks = matches!(item.body, ItemBody::Question { .. } | ItemBody::Approval { .. });
        if asks {
            self.sidebar_dirty = true;
        }
        self.link_task_item(thread, item.id, &item.body);
        self.task_tool_used(thread, &item.body);
        if is_open {
            self.sink.emit(Event::ItemAdded { item });
        }
        self.check(stored);
    }

    /// A turn is over: what was still open is closed, and how it ended is
    /// said if it didn't end well.
    fn finish_turn(&mut self, thread: Id, outcome: TurnOutcome) {
        let completed = outcome == TurnOutcome::Completed;
        let end = match &outcome {
            TurnOutcome::Completed => TaskEnd::Done,
            TurnOutcome::Stopped => TaskEnd::Stopped,
            TurnOutcome::Failed(_) => TaskEnd::Failed,
        };
        self.settle_items(thread, completed);
        match outcome {
            TurnOutcome::Completed => {}
            TurnOutcome::Stopped => {
                self.append_note(thread, ItemBody::notice("Stopped."));
                self.stopped(thread);
            }
            TurnOutcome::Failed(message) => {
                self.append_note(thread, ItemBody::Error { message });
                if let Some(live) = self.live.get_mut(&thread) {
                    live.failed = true;
                }
            }
        }
        if let Some(live) = self.live.get_mut(&thread) {
            live.turn_running = false;
        }
        if let Some(known) = self.threads.get_mut(&thread) {
            known.last_activity_at = self.clock.now();
            let stored = self.store.put_thread(known);
            self.check(stored);
        }
        self.sidebar_dirty = true;
        self.task_ended(thread, end);
        if completed {
            self.send_next_queued(thread);
        } else {
            self.hold_queue(thread);
        }
    }

    /// Brings a thread's unfinished items to rest. After a turn that
    /// completed, what belongs to a subagent is left alone: it may still be
    /// at work in the background. Otherwise everything stops where it is.
    pub(super) fn settle_items(&mut self, thread: Id, completed: bool) {
        self.settle_matching(thread, completed, |item| !(completed && item.parent.is_some()), "The call was cancelled before the user answered.");
    }

    /// Brings those of a thread's unfinished items to rest that `which` picks. A call held for the
    /// user's answer to an approval brought to rest is refused with `why`.
    pub(super) fn settle_matching(&mut self, thread: Id, completed: bool, which: impl Fn(&Item) -> bool, why: &str) {
        let is_open = self.sink.is_open(thread);
        let now = self.clock.now();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let mut settled = Vec::new();
        for item in session.active.values_mut() {
            if !which(item) {
                continue;
            }
            if bring_to_rest(&mut item.body, completed) {
                item.updated_at = now;
                settled.push(item.clone());
            }
        }
        for item in settled {
            session.active.remove(&item.id);
            session.pending.retain(|(id, _)| *id != item.id);
            session.dirty.remove(&item.id);
            if let ItemBody::Approval { request, .. } = &item.body
                && let Some(held) = self.held.remove(request)
            {
                held.refuse(why);
            }
            let stored = self.store.update_item(&item);
            if is_open {
                self.sink.emit(Event::ItemChanged { item });
            }
            if let Err(err) = stored {
                log::error!("{err}");
            }
        }
    }

    /// The user's answer to a question the agent asked.
    pub(super) fn answer_question(&mut self, thread: Id, item: Id, answers: BTreeMap<String, Vec<String>>) {
        self.answer(thread, item, |body| match body {
            ItemBody::Question { request, state, answers: given, .. } if *state == RequestState::Pending => {
                *state = RequestState::Answered;
                *given = answers.clone();
                Some((request.clone(), Answer::Questions(answers)))
            }
            _ => None,
        });
    }

    /// The user's yes or no to a tool the agent wants to run.
    pub(super) fn answer_approval(&mut self, thread: Id, item: Id, allow: bool) {
        self.answer(thread, item, |body| match body {
            ItemBody::Approval { request, state, .. } if *state == ApprovalState::Pending => {
                *state = if allow { ApprovalState::Allowed } else { ApprovalState::Denied };
                let answer = if allow { Answer::Allow } else { Answer::Deny { message: "The user said no.".into() } };
                Some((request.clone(), answer))
            }
            _ => None,
        });
    }

    /// Answers a waiting item: `resolve` marks it answered and says what
    /// to tell the agent, or `None` if the item isn't waiting for this.
    fn answer(&mut self, thread: Id, item: Id, resolve: impl FnOnce(&mut ItemBody) -> Option<(String, Answer)>) {
        let is_open = self.sink.is_open(thread);
        let now = self.clock.now();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let Some(waiting) = session.active.get_mut(&item) else { return };
        let Some((request, answer)) = resolve(&mut waiting.body) else { return };
        waiting.updated_at = now;
        let answered = waiting.clone();
        session.active.remove(&item);
        session.last_active = Instant::now();
        // A call Kapelle held for the user's answer goes, or is refused; the agent wasn't asked.
        match self.held.remove(&request) {
            Some(held) => held.answer(answer),
            None => session.handle.send(SessionCommand::Answer { request, answer }),
        }
        let stored = self.store.update_item(&answered);
        if is_open {
            self.sink.emit(Event::ItemChanged { item: answered });
        }
        self.check(stored);
        self.sidebar_dirty = true;
    }

    /// The model, its options and the permission mode for a thread's next
    /// message. Another provider's model changes the thread's agent: the next
    /// message starts a session of it, given the thread's history.
    pub(super) fn set_thread_options(&mut self, thread: Id, model: ModelChoice, permission_mode: PermissionMode) {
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

    /// The permission mode `provider`'s agent works in when `picked` is: an agent without it
    /// (Codex has no Accept edits) asks instead.
    pub(super) fn mode_of(&self, provider: &str, picked: PermissionMode) -> PermissionMode {
        match self.adapter(provider) {
            Some(adapter) if !adapter.permission_modes().contains(&picked) => PermissionMode::Ask,
            _ => picked,
        }
    }

    /// What people call `provider`'s agent: `Claude`.
    pub(super) fn agent_name(&self, provider: &str) -> String {
        self.adapter(provider).map_or_else(|| provider.to_string(), |adapter| adapter.name().to_string())
    }

    /// Adds an item of Kapelle's own to the end of a thread.
    pub(super) fn append_note(&mut self, thread: Id, body: ItemBody) {
        let now = self.clock.now();
        let item = Item { id: Id::new(), thread, parent: None, created_at: now, updated_at: now, body };
        let stored = self.store.append_item(&item);
        self.check(stored);
        if self.sink.is_open(thread) {
            self.emit(Event::ItemAdded { item });
        }
    }

    /// `client` shows this thread now: here is all of it.
    pub(super) fn open_thread(&mut self, client: ClientId, thread: Id) {
        // Text gathered for others showing it goes to them first: what this client gets is
        // whole, and theirs isn't cut.
        self.flush();
        self.sink.view(client, Some(thread));
        self.thread_shown();
        let mut items = self.check(self.store.items(thread)).unwrap_or_default();
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) {
            // What is still changing is newer in memory.
            for item in &mut items {
                if let Some(newer) = session.active.get(&item.id) {
                    *item = newer.clone();
                }
            }
            session.pending.clear();
        }
        // What looks unfinished and has no process behind it was left that
        // way by a Kapelle that ended without the chance to tidy up (a
        // crash, a logout): nothing more will come for it.
        let now = self.clock.now();
        let behind = self.live.get(&thread).and_then(|live| live.session.as_ref());
        let mut left_over = false;
        for item in &mut items {
            if behind.is_none_or(|session| !session.active.contains_key(&item.id)) && bring_to_rest(&mut item.body, false) {
                item.updated_at = now;
                let stored = self.store.update_item(item);
                self.check(stored);
                left_over = true;
            }
        }
        if left_over {
            let notice = Item {
                id: Id::new(),
                thread,
                parent: None,
                created_at: now,
                updated_at: now,
                body: ItemBody::notice("Kapelle ended while this was running."),
            };
            let stored = self.store.append_item(&notice);
            self.check(stored);
            items.push(notice);
        }
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        self.sink.emit_to(client, Event::ThreadOpened { thread, items, queue });
        self.emit_background(thread);
        self.emit_secrets(thread);
    }

    /// Tells the window what a thread's agent runs in the background now, and which of its
    /// Kapelle tasks run or wait.
    pub(super) fn emit_background(&self, thread: Id) {
        let mut tasks = self.live.get(&thread).and_then(|live| live.session.as_ref()).map(|session| session.tasks.clone()).unwrap_or_default();
        tasks.extend(self.task_rows(thread));
        self.emit(Event::Background { thread, tasks });
    }

    /// `client` shows no thread now.
    pub(super) fn close_thread_for(&mut self, client: ClientId) {
        self.flush();
        self.sink.view(client, None);
        self.thread_shown();
    }

    /// Hands those showing a thread the text gathered since the last time.
    pub(super) fn flush(&mut self) {
        self.flush_at = None;
        for (thread, live) in &mut self.live {
            let Some(session) = live.session.as_mut() else { continue };
            if session.pending.is_empty() {
                continue;
            }
            let shown = self.sink.is_open(*thread);
            for (item, delta) in std::mem::take(&mut session.pending) {
                if shown {
                    self.sink.emit(Event::TextAppended { thread: *thread, item, delta });
                }
            }
        }
    }

    /// Writes every streaming item that changed to the database.
    pub(super) fn persist(&mut self) {
        self.persist_at = None;
        for session in self.live.values_mut().filter_map(|live| live.session.as_mut()) {
            for id in std::mem::take(&mut session.dirty) {
                if let Some(item) = session.active.get(&id)
                    && let Err(err) = self.store.update_item(item)
                {
                    log::error!("{err}");
                }
            }
        }
    }
}
