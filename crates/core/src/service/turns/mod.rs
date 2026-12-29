//! Sending a message, and what comes back from the agent: items that
//! start, grow and finish, and turns that end.

use std::collections::{BTreeMap, HashMap, HashSet};

use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

use super::machine_jobs::agent_note;
use super::machine_sessions::{Starting, Then};
use super::machine_attached::{Placed, Placing};
use super::secrets::SecretWait;
use super::{Internal, Service, handover};
use crate::access::host::ClientId;
use crate::agent::{AgentError, AgentEvent, AgentTask, Answer, Bridge, SessionCommand, SessionHandle, SessionSpec, TurnOutcome};
use crate::model::{
    AgentSwitch, ApprovalState, AttachedFile, BackgroundTask, ContextUse, Id, Item, ItemBody, ModelChoice, PastedImage, PermissionMode, Project, RequestState, TaskEnd,
    Thread, ThreadState, TitleSource, ToolStatus, Ts, first_line_title, next_project_color, thread_state,
};
use crate::protocol::Event;
use crate::attachments::{Staged, pasted};
use crate::scratch;

mod answers;
mod send;
mod viewers;

/// What a thread is doing right now, and what outlives its agent's process: how its last turn
/// ended, its task's last tool and since when it runs. A thread has one from the first time
/// anything goes on in it until it is deleted.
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
    /// Its edits under review land unasked until its agent is done, or the user's next message.
    pub rest: bool,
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
    pub keys: HashMap<String, Id>,
    /// Items that can still change: streaming, running, waiting. What is in
    /// here is newer than the database's copy.
    pub active: HashMap<Id, Item>,
    /// The edits under review that wait for the user, by request.
    pub edits: HashMap<String, super::review::EditWait>,
    /// It was told to ask before its edits, now or before.
    pub reviewed: bool,
    /// The patches under review that wait for the user, by the agent's request.
    pub patches: HashMap<String, super::review::PatchWait>,
    /// The edits its agent was told yes to because their calls will be held: their tool and file.
    pub promised: Vec<(String, String)>,
    /// What landed in place of what the agent wrote, by its call's row.
    pub landed: HashMap<Id, super::review::Landed>,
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
        if self.sink.check(stored).is_none() {
            if let Some(known) = self.threads.get_mut(&thread) {
                known.held = held;
            }
            return Err("The message couldn't be saved.".into());
        }
        // A process started with another model or mode, before the project's screen was switched, or
        // without what a review of its edits takes, is ended: the next one carries the conversation on with what is picked now.
        let through_machine = self.threads.get(&thread).is_some_and(|known| self.machine_project(known.project).is_some());
        let anew = self.starts_anew_for_review(thread);
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut())
            && !session.closing
            && (session.started_with != picked || session.remote != through_machine || anew)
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
        if note.is_none() {
            self.end_rest(thread);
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
                self.sink.check(self.store.delete_item(item.id));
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
            self.sink.check(self.store.put_project(project));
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
        self.review_from_this_turn(thread);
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
            review: false,
            review_dir: None,
        };
        let started_with = (model, permission_mode);
        let owes_history = spec.resume.is_none();
        // It runs through a machine: the agent works in a stand-in, and its
        // tools are the `kapelle` ones.
        let remote = self.machine_project(known.project);
        if let Some(project) = &remote {
            spec.remote = Some(self.remote_session(project, prompt)?);
            spec.cwd = self.paths.stand_in(project.id);
        } else {
            spec.review = self.reviews(thread);
            spec.review_dir = Some(self.review_dir(thread));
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
        let review = spec.review;
        let (events, mut receiver) = unbounded_channel();
        let handle = adapter.start(spec, events)?;
        let epoch = self.next_epoch;
        self.next_epoch += 1;
        let internal = self.internal.clone();
        crate::task::spawn(async move {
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
            edits: HashMap::new(),
            reviewed: review,
            patches: HashMap::new(),
            landed: HashMap::new(),
            promised: Vec::new(),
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
        let items = self.sink.check(self.store.items(thread)).unwrap_or_default();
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
        // The secrets it was given are where the history doesn't say.
        let text = format!("{}{text}", self.told_of_secrets(thread).unwrap_or_default());
        match handover::history(&items, &speaker, handover::budget(limit, &text)) {
            Some(history) => (format!("{history}{text}"), true),
            None => (text, false),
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
                    self.sink.check(self.store.put_thread(known));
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
            AgentEvent::ApprovalAsked { key, parent, mut body, input, call, guarded } => {
                let asked = super::review::Asked { input: &input, call: call.as_deref(), guarded };
                if !self.allow_unasked(thread, &body, &input) && !self.answer_for_review(thread, parent.as_deref(), &mut body, asked) {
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
                let Some(mut item) = session.keys.get(&key).and_then(|id| session.active.remove(id)) else {
                    if matches!(body, ItemBody::Approval { state: ApprovalState::Cancelled, .. }) {
                        self.patch_withdrawn(thread, &key);
                    }
                    return;
                };
                item.body = body;
                if let Some(landed) = session.landed.get(&item.id) {
                    landed.show_in(&mut item.body);
                }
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
                self.sink.check(stored);
            }
            AgentEvent::Tasks { tasks } => {
                let had_subagents = session.tasks.iter().any(|task| task.kind == "subagent");
                let has_subagents = tasks.iter().any(|task| task.subagent);
                // The last subagent ending is expected to bring a turn even while commands run on.
                if !live.turn_running && ((tasks.is_empty() && !session.tasks.is_empty()) || (had_subagents && !has_subagents)) {
                    session.turn_expected = Some(Instant::now() + TURN_EXPECTED);
                    session.subagents_ended = had_subagents;
                }
                // The sidebar shows only whether anything runs and whether a subagent does
                // (`Live::busy`, `Live::in_turn`); the strip shows the rest. A subagent using
                // another tool is sent again and again.
                if session.tasks.is_empty() != tasks.is_empty() || had_subagents != has_subagents {
                    self.sidebar_dirty = true;
                }
                session.tasks = tasks.into_iter().map(|task| background_task(task, &session.keys, &session.tasks, now)).collect();
                self.emit_background(thread);
            }
            AgentEvent::Context { used, window } => {
                let context = Some(ContextUse { used, window });
                if let Some(known) = self.threads.get_mut(&thread)
                    && known.context != context
                {
                    known.context = context;
                    self.sink.check(self.store.put_thread(known));
                    self.sidebar_dirty = true;
                }
            }
            AgentEvent::ReviewRefused { message } => self.review_refused(thread, &message),
            AgentEvent::Commands { commands } => {
                if let Some((project, provider)) = self.threads.get(&thread).map(|known| (known.project, known.provider.clone())) {
                    self.commands_listed(project, &provider, commands);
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
        self.sink.check(stored);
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
        // Before what waited its turn begins another.
        if !self.in_turn(thread) {
            self.end_rest(thread);
        }
        if let Some(known) = self.threads.get_mut(&thread) {
            known.last_activity_at = self.clock.now();
            self.sink.check(self.store.put_thread(known));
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
        let mut patches = Vec::new();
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
            if let ItemBody::Approval { request, .. } = &item.body {
                session.edits.remove(request);
                if let Some((_, patch)) = super::review::patch_of(request) {
                    patches.extend(session.patches.remove(patch));
                }
                if let Some(held) = self.held.remove(request) {
                    held.refuse(why);
                }
            }
            let stored = self.store.update_item(&item);
            if is_open {
                self.sink.emit(Event::ItemChanged { item });
            }
            if let Err(err) = stored {
                log::error!("{err}");
            }
        }
        for patch in patches {
            self.patch_dropped(thread, patch);
        }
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
        self.sink.check(self.store.append_item(&item));
        if self.sink.is_open(thread) {
            self.emit(Event::ItemAdded { item });
        }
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
