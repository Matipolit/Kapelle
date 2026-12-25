//! Sessions of projects on other machines, and of those here that run through this computer's own
//! machine service (`Project::screen`). Claude Code runs on this computer, in a stand-in folder, its tools the `kapelle` ones; each process waits until the machine has said what the
//! project's instructions are, which go into its prompt. The message stays shown and the
//! thread working meanwhile, as a message waits for any agent's start.
//!
//! An agent that doesn't ask the user about its `kapelle` tool calls itself (Codex) has Kapelle
//! ask: the MCP server holds such a call while an approval of Kapelle's own waits for the user.

use std::collections::HashSet;

use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::Service;
use super::machines::Asked;
use crate::agent::antigravity::hook as agy_hook;
use crate::agent::approval_summary;
use crate::agent::{AgentError, Answer, MachineSession, SessionCommand, is_kapelle_task_tool, machine as agent_machine};
use crate::model::{ApprovalState, Id, ItemBody, ModelChoice, PermissionMode, Project};
use crate::machine::link::LinkHandle;
use crate::mcp::Verdict;
use crate::machine::wire::{CallId, Outcome, Reply, Request};

/// What a thread's session waits for before it starts.
pub(super) struct Starting {
    /// The question for the project's instructions, and the link it went by.
    link: LinkHandle,
    call: CallId,
    /// When the session starts without the answer.
    deadline: Instant,
    then: Then,
    /// The model, its options and the permission mode picked when it began: it starts with them,
    /// whatever is picked for the messages after.
    picked: (ModelChoice, PermissionMode),
}

impl Starting {
    /// No answer is wanted any more.
    pub fn give_up(self) {
        self.link.cancel(self.call);
    }
}

/// What a session that waited is started for.
pub(super) enum Then {
    /// To be handed the user's message, or Kapelle's note, as the agent is to get it.
    Deliver(String),
    /// To carry on the conversation a process found missing, with the message it was sent, if any.
    Missing(Option<String>),
}

/// Said of the machine when it gave no answer in time.
const NO_ANSWER: &str = "it didn't answer in time";

/// How the request of a held call's approval begins, which no agent's does.
pub(super) const HELD: &str = "kapelle:";

/// A tool call that is held until the user answers its approval: a `kapelle` one by the MCP server,
/// an edit of Antigravity's own by its hook.
pub(super) struct Held {
    pub thread: Id,
    /// Whether the call may go, or why not.
    pub reply: oneshot::Sender<Verdict>,
    /// The edit it is, under review, until its card is shown.
    pub edit: Option<super::review::HeldEdit>,
}

impl Held {
    /// The user's answer to its approval.
    pub fn answer(self, answer: Answer) {
        let _ = self.reply.send(match answer {
            Answer::Allow => Verdict::Go(None),
            Answer::Change(input) => Verdict::Go(Some(input)),
            Answer::Deny { message } => Verdict::No(message),
            Answer::Questions(_) => Verdict::No("The user answered something else.".into()),
        });
    }

    /// It never goes, for `why`.
    pub fn refuse(self, why: &str) {
        let _ = self.reply.send(Verdict::No(why.into()));
    }
}

impl Service {
    /// The project, if it runs through a machine: the one its folder is on, or this one's own.
    pub(super) fn machine_project(&self, project: Id) -> Option<Project> {
        self.projects.iter().find(|known| known.id == project && known.through_machine(self.store.machine())).cloned()
    }

    /// `thread`'s project, if what goes on in the thread now goes through a machine: as its session
    /// was started, or as one starting is, whatever the project's screen's switch says since; as
    /// its jobs and commands there tell, with no session; else as its next session will.
    pub(super) fn machine_project_of(&self, thread: Id) -> Option<Project> {
        let known = self.threads.get(&thread)?;
        let live = self.live.get(&thread);
        let through = match live.and_then(|live| live.session.as_ref()) {
            Some(session) if session.remote => true,
            _ => live.is_some_and(|live| live.starting.is_some()) || !known.pc_jobs.is_empty() || !known.pc_calls.is_empty(),
        };
        if through {
            return self.projects.iter().find(|project| project.id == known.project).cloned();
        }
        self.machine_project(known.project)
    }

    /// Starts the agent for a thread: at once, or, for a project on another machine, once the
    /// machine has said what the project's instructions are, for `then`. A conversation carried on
    /// waits too: the prompt is given anew to every process, and its folder here has none of them.
    /// Says whether it started at once.
    pub(super) fn begin_session(&mut self, thread: Id, then: Then) -> Result<bool, AgentError> {
        let known = &self.threads[&thread];
        let Some(project) = self.machine_project(known.project) else {
            return self.start_session(thread, None, None).map(|()| true);
        };
        if self.adapter(&known.provider).is_none() {
            return Err(AgentError(format!("Kapelle has no agent called `{}`", known.provider)));
        }
        let picked = (known.model.clone(), known.permission_mode);
        let (machine, dir) = (self.machine_name(project.machine), project.path.to_string_lossy().into_owned());
        let link = match self.machine_refused(&machine) {
            // It would never answer.
            Some(reason) => Err(reason.to_owned()),
            None => self.link(project.machine),
        };
        let link = match link {
            Ok(link) => link,
            Err(reason) => {
                let prompt = agent_machine::fallback_prompt(&machine, &dir, reason.trim_end_matches('.'));
                return self.start_session(thread, Some(prompt), None).map(|()| true);
            }
        };
        let (call, outcome) = link.call(Request::ProjectContext { dir });
        self.ask(call, Asked::Context { thread }, outcome);
        let deadline = Instant::now() + self.timings.context_wait;
        let live = self.live.entry(thread).or_default();
        live.unanswered = None;
        live.starting = Some(Starting { link, call, deadline, then, picked });
        // A process told to end is no longer the thread's, nor its token.
        if live.session.take().is_some() {
            self.drop_mcp_token(thread);
        }
        Ok(false)
    }

    /// The session of a thread of `project` on another machine, with its folder here made;
    /// `prompt` is said after Kapelle's own. Every start through `begin_session` gives one;
    /// without, it is the first paragraph alone. Antigravity's hook is Kapelle itself, the program
    /// the bridge runs; its adapter writes the hook into the folder, in agy's own format.
    pub(super) fn remote_session(&self, project: &Project, prompt: Option<String>) -> Result<MachineSession, AgentError> {
        let stand_in = self.paths.stand_in(project.id);
        std::fs::create_dir_all(&stand_in).map_err(|err| AgentError(format!("Kapelle couldn't make {}: {err}", stand_in.display())))?;
        let prompt = prompt.unwrap_or_else(|| {
            let machine = self.machine_name(project.machine);
            agent_machine::prompt(&machine, &project.path.to_string_lossy(), self.machine_status(&machine), &[])
        });
        Ok(agent_machine::session(prompt, agy_hook::command(&self.bridge_program)))
    }

    /// The machine answered, or not, what `thread`'s project's instructions are.
    pub(super) fn context_answered(&mut self, thread: Id, call: CallId, outcome: Option<Outcome>) {
        let Some(live) = self.live.get_mut(&thread) else { return };
        // Stopped, or given up on, meanwhile.
        if live.starting.as_ref().is_none_or(|starting| starting.call != call) {
            return;
        }
        let Some(starting) = live.starting.take() else { return };
        let (machine, dir) = self.place_of(thread);
        let prompt = match outcome {
            Some(Outcome::Done(Reply::ProjectContext { files, status })) => {
                let prompt = agent_machine::prompt(&machine, &dir, Some(&status), &files);
                self.learned_status(&machine, status);
                prompt
            }
            Some(Outcome::Failed { message }) => agent_machine::fallback_prompt(&machine, &dir, message.trim_end_matches('.')),
            Some(other) => {
                log::warn!("{machine} answered with something else than was asked: {other:?}");
                agent_machine::fallback_prompt(&machine, &dir, "it answered with something else")
            }
            None => agent_machine::fallback_prompt(&machine, &dir, NO_ANSWER),
        };
        self.start_waiting(thread, starting.then, prompt, starting.picked);
    }

    /// When the first session waiting for its project's instructions starts without them.
    pub(super) fn context_deadline(&self) -> Option<Instant> {
        self.live.values().filter_map(|live| Some(live.starting.as_ref()?.deadline)).min()
    }

    /// Starts the sessions that have waited long enough for their project's instructions.
    pub(super) fn start_without_context(&mut self, now: Instant) {
        let due: Vec<Id> =
            self.live.iter().filter(|(_, live)| live.starting.as_ref().is_some_and(|starting| starting.deadline <= now)).map(|(thread, _)| *thread).collect();
        for thread in due {
            let Some(starting) = self.live.get_mut(&thread).and_then(|live| live.starting.take()) else { continue };
            let Starting { link, call, then, picked, .. } = starting;
            link.cancel(call);
            let (machine, dir) = self.place_of(thread);
            self.start_waiting(thread, then, agent_machine::fallback_prompt(&machine, &dir, NO_ANSWER), picked);
        }
    }

    /// The name of the machine of `thread`'s project, and the project's folder there. If the
    /// project is gone, nothing: its session then fails to start.
    fn place_of(&self, thread: Id) -> (String, String) {
        let project = self.machine_project_of(thread);
        project.map(|project| (self.machine_name(project.machine), project.path.to_string_lossy().into_owned())).unwrap_or_default()
    }

    /// Starts a session that waited, with `prompt` and what was `picked` when it began, and goes on
    /// with what it was started for.
    fn start_waiting(&mut self, thread: Id, then: Then, prompt: String, picked: (ModelChoice, PermissionMode)) {
        match (self.start_session(thread, Some(prompt), Some(picked)), then) {
            (Ok(()), Then::Deliver(text)) => self.hand_over(thread, &text, true),
            (Ok(()), Then::Missing(text)) => self.carry_on_missing(thread, text),
            (Err(err), Then::Deliver(_)) => {
                let provider = self.threads.get(&thread).map(|known| known.provider.clone()).unwrap_or_default();
                self.fail(thread, super::turns::start_failed(&provider, &err));
                self.hold_queue(thread);
            }
            (Err(err), Then::Missing(_)) => self.missing_failed(thread, err),
        }
        self.sidebar_dirty = true;
    }

    /// The user stopped a thread whose session waits to start: it never does. Says whether it
    /// was waiting.
    pub(super) fn stop_starting(&mut self, thread: Id) -> bool {
        let Some(live) = self.live.get_mut(&thread) else { return false };
        let Some(starting) = live.starting.take() else { return false };
        starting.give_up();
        live.turn_running = false;
        true
    }

    /// Answers at once, allowed, what is never asked of the user: a task tool, by its full name, in
    /// any mode; and what a session of a project on another machine runs unasked in its permission
    /// mode, with `input`. Says whether it did.
    pub(super) fn allow_unasked(&mut self, thread: Id, body: &ItemBody, input: &Value) -> bool {
        let ItemBody::Approval { request, tool, .. } = body else { return false };
        let (_, dir) = self.place_of(thread);
        let attached = self.reads_attached(thread, tool, input);
        // Its card comes as the call does (`may_run`): the user isn't asked twice.
        let held = self.holds_edit(thread, tool, input, &dir);
        if held && self.live.get(&thread).and_then(|live| live.session.as_ref()).is_some_and(|session| session.remote) {
            self.promise_to_hold(thread, tool, input);
        }
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return false };
        let unasked = is_kapelle_task_tool(tool)
            || session.remote && held
            || session.remote && (attached || !dir.is_empty() && agent_machine::allowed_unasked(session.started_with.1, tool, input, &dir));
        if !unasked {
            return false;
        }
        session.handle.send(SessionCommand::Answer { request: request.clone(), answer: Answer::Allow });
        true
    }

    /// Whether the session with `token` may call the `kapelle` tool `name` with `input`, answered
    /// on `reply`: at once if its agent asks the user itself, in Full access, or where Claude Code
    /// would run it unasked in the session's mode; otherwise once the user has answered an
    /// approval, which the call is held for.
    pub(super) fn may_run(&mut self, token: &str, name: &str, input: Value, reply: oneshot::Sender<Verdict>) {
        let Some(&thread) = self.mcp_tokens.get(token) else {
            let _ = reply.send(Verdict::No("This session has ended in Kapelle.".into()));
            return;
        };
        let tool = format!("{}{name}", agent_machine::TOOL_PREFIX);
        let (_, dir) = self.place_of(thread);
        // The agent and mode its process was started with; the thread's before it has one.
        let session = self.live.get(&thread).and_then(|live| live.session.as_ref());
        let started = match (session, self.threads.get(&thread)) {
            (Some(session), _) => Some((session.started_with.0.provider.clone(), session.started_with.1)),
            (None, Some(known)) => Some((known.provider.clone(), known.permission_mode)),
            (None, None) => None,
        };
        let Some((provider, mode)) = started else {
            let _ = reply.send(Verdict::No("This session has ended in Kapelle.".into()));
            return;
        };
        // An edit under review waits whoever's it is, and once answered isn't asked about again.
        let (has_session, promised) = (session.is_some(), self.was_promised(thread, &tool, &input));
        if (self.holds_edit(thread, &tool, &input, &dir) || promised) && has_session {
            if self.resting(thread) {
                let _ = reply.send(Verdict::Go(None));
                return;
            }
            return self.hold_edit_there(thread, tool, input, &dir, reply);
        }
        // An agent Kapelle has no adapter for isn't taken to ask itself.
        let asks_itself = self.adapter(&provider).is_some_and(|adapter| adapter.asks_about_tools());
        let unasked = asks_itself
            || mode == PermissionMode::FullAccess
            || self.reads_attached(thread, &tool, &input)
            || !dir.is_empty() && agent_machine::allowed_unasked(mode, &tool, &input, &dir);
        if unasked {
            let _ = reply.send(Verdict::Go(None));
            return;
        }
        // Its approval is the session's to show.
        if !has_session {
            let _ = reply.send(Verdict::No("This session has ended in Kapelle.".into()));
            return;
        }
        let request = format!("{HELD}{}", Id::new());
        let body = ItemBody::Approval { request: request.clone(), summary: approval_summary(&tool, &input), tool, state: ApprovalState::Pending, edit: None };
        self.held.insert(request.clone(), Held { thread, reply, edit: None });
        self.add_item(thread, request, None, body);
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) {
            session.last_active = Instant::now();
        }
    }

    /// Some calls held for the user went away: those no one waits for any more are cancelled.
    pub(super) fn let_go_of_held(&mut self) {
        self.end_held(|held| held.reply.is_closed(), "");
    }

    /// `thread`'s calls held for the user never go, for `why`.
    pub(super) fn cancel_held(&mut self, thread: Id, why: &str) {
        self.end_held(|held| held.thread == thread, why);
    }

    /// Ends the held calls `which` picks: each is refused with `why`, and its approval cancelled.
    fn end_held(&mut self, which: impl Fn(&Held) -> bool, why: &str) {
        let requests: HashSet<String> = self.held.iter().filter(|(_, held)| which(held)).map(|(request, _)| request.clone()).collect();
        let mut threads = HashSet::new();
        for request in &requests {
            let Some(held) = self.held.remove(request) else { continue };
            threads.insert(held.thread);
            held.refuse(why);
        }
        for thread in threads {
            self.settle_matching(thread, false, |item| matches!(&item.body, ItemBody::Approval { request, .. } if requests.contains(request)), why);
        }
        if !requests.is_empty() {
            self.sidebar_dirty = true;
        }
    }

    /// A project on another machine is gone: so is its stand-in.
    pub(super) fn remove_stand_in(&self, project: Id) {
        let stand_in = self.paths.stand_in(project);
        if let Err(err) = std::fs::remove_dir_all(&stand_in)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("couldn't remove {}: {err}", stand_in.display());
        }
    }
}
