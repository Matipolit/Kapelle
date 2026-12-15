//! How long an agent's process is kept, and what Kapelle does when one is
//! stopped, has lost its conversation, or is gone.

use std::time::Duration;

use tokio::time::Instant;

use super::machine_attached::Placed;
use super::machine_sessions::Then;
use super::turns::{Live, Session};
use super::{Service, handover};
use crate::agent::{AgentError, SessionCommand};
use crate::model::{Id, ItemBody, TaskEnd};

impl Service {
    /// How long a process with nothing to do is kept.
    fn idle_time(&self) -> Duration {
        self.timings.idle_close.unwrap_or_else(|| Duration::from_secs(u64::from(self.config.idle_close_minutes) * 60))
    }

    /// Whether a thread's process is doing nothing and waiting for nothing. Jobs on another
    /// machine don't keep it: the note of their end brings it back.
    fn is_idle(live: &Live, session: &Session) -> bool {
        !session.closing && !live.busy()
    }

    /// When the first idle process is due to be closed.
    pub(super) fn idle_deadline(&self) -> Option<Instant> {
        let idle = self.idle_time();
        self.live
            .values()
            .filter_map(|live| live.session.as_ref().filter(|session| Self::is_idle(live, session)))
            .map(|session| session.last_active + idle)
            .min()
    }

    /// When a turn that was expected after background work is given up on.
    pub(super) fn expectation_deadline(&self) -> Option<Instant> {
        self.live.values().filter_map(|live| live.session.as_ref()?.turn_expected).min()
    }

    /// Stops waiting for turns that didn't come.
    pub(super) fn drop_expectations(&mut self, now: Instant) {
        for session in self.live.values_mut().filter_map(|live| live.session.as_mut()) {
            if session.turn_expected.is_some_and(|until| until <= now) {
                session.turn_expected = None;
                session.last_active = now;
                self.sidebar_dirty = true;
            }
        }
    }

    /// Closes the processes that have been idle long enough. Their
    /// conversations are resumed by the next message.
    pub(super) fn close_idle(&mut self, now: Instant) {
        let idle = self.idle_time();
        for live in self.live.values_mut() {
            let due = live.session.as_ref().is_some_and(|session| Self::is_idle(live, session) && session.last_active + idle <= now);
            if due && let Some(session) = &mut live.session {
                session.closing = true;
                session.handle.send(SessionCommand::Close);
            }
        }
    }

    /// The user wants what a thread is doing to stop.
    pub(super) fn stop(&mut self, thread: Id) {
        let Some(live) = self.live.get_mut(&thread) else { return };
        if !live.working() {
            return;
        }
        // Its commands on another machine die with what it was doing; its jobs there go on. Those
        // held for the user never go.
        self.stop_pc_calls(thread);
        self.cancel_held(thread, "The user stopped the thread.");
        self.withdraw_secrets(thread, "The user stopped the thread.");
        // A session waiting to start never does; the message stays as sent.
        if self.stop_starting(thread) || self.stop_placing(thread) {
            return self.end_stopped(thread);
        }
        let Some(live) = self.live.get_mut(&thread) else { return };
        if !live.busy() {
            // Only its jobs on another machine: what comes of them waits for the user.
            return self.end_stopped(thread);
        }
        let Some(session) = &mut live.session else { return };
        live.stopping = true;
        session.last_active = Instant::now();
        if live.turn_running {
            session.handle.send(SessionCommand::Stop);
        } else {
            // Nothing to interrupt, only background work: it ends with the process.
            self.end_stopped(thread);
        }
    }

    /// A turn ended because the user stopped it. Background work the agent
    /// still has running wasn't stopped by that; closing the process is
    /// what ends it.
    pub(super) fn stopped(&mut self, thread: Id) {
        let Some(live) = self.live.get_mut(&thread) else { return };
        live.stopping = false;
        if let Some(session) = &mut live.session
            && !session.tasks.is_empty()
        {
            session.tasks.clear();
            session.turn_expected = None;
            session.closing = true;
            session.handle.send(SessionCommand::Close);
            self.emit_background(thread);
        }
    }

    /// Stops a thread that has no turn to interrupt.
    fn end_stopped(&mut self, thread: Id) {
        self.settle_items(thread, false);
        self.append_note(thread, ItemBody::notice("Stopped."));
        self.stopped(thread);
        self.hold_queue(thread);
        self.sidebar_dirty = true;
        self.task_ended(thread, TaskEnd::Stopped);
    }

    /// The conversation a thread's process was to carry on is gone. A new
    /// one is started in its place, and says so.
    pub(super) fn session_missing(&mut self, thread: Id) {
        self.drop_mcp_token(thread);
        let Some(live) = self.live.get_mut(&thread) else { return };
        // The process that found nothing is ending by itself.
        live.session = None;
        let text = live.unanswered.take();
        self.emit_background(thread);
        if let Some(known) = self.threads.get_mut(&thread) {
            known.session = None;
            let stored = self.store.put_thread(known);
            self.check(stored);
        }
        match self.begin_session(thread, Then::Missing(text.clone())) {
            Ok(true) => self.carry_on_missing(thread, text),
            // Carried on once it starts.
            Ok(false) => {}
            Err(err) => self.missing_failed(thread, err),
        }
        self.sidebar_dirty = true;
    }

    /// A new session was started for a thread whose conversation was gone:
    /// it is sent `text`, the message the old one was, after the thread's
    /// history when there is any.
    pub(super) fn carry_on_missing(&mut self, thread: Id, text: Option<String>) {
        let provider = self.threads.get(&thread).map(|known| known.provider.clone()).unwrap_or_default();
        let Some(text) = text else {
            return self.append_note(thread, ItemBody::notice(handover::lost(&provider)));
        };
        if !self.place_files(thread, &text, true, true) {
            self.carry_on_missing_placed(thread, text, None);
        }
    }

    /// `carry_on_missing` with `text`, its attached files where `placed` says, for a project on
    /// another machine; here if `None`.
    pub(super) fn carry_on_missing_placed(&mut self, thread: Id, text: String, placed: Option<&Placed>) {
        let provider = self.threads.get(&thread).map(|known| known.provider.clone()).unwrap_or_default();
        let for_agent = self.for_agent(&text, placed);
        let (outgoing, handed) = self.outgoing(thread, &for_agent);
        let images = self.attachments(&text);
        self.append_note(thread, ItemBody::notice(if handed { handover::handed_lost(&provider) } else { handover::lost(&provider) }));
        if let Some(live) = self.live.get_mut(&thread)
            && let Some(session) = &live.session
        {
            live.unanswered = Some(text);
            session.handle.send(SessionCommand::User { text: outgoing, images });
        }
    }

    /// No new session could be started for a thread whose conversation was gone.
    pub(super) fn missing_failed(&mut self, thread: Id, err: AgentError) {
        let provider = self.threads.get(&thread).map(|known| known.provider.clone()).unwrap_or_default();
        self.append_note(thread, ItemBody::notice(handover::lost(&provider)));
        self.fail(thread, format!("Couldn't start {}: {err}", handover::program(&provider)));
    }

    /// A thread's process is gone.
    pub(super) fn session_exited(&mut self, thread: Id, detail: String) {
        self.persist();
        self.drop_mcp_token(thread);
        let Some(live) = self.live.get_mut(&thread) else { return };
        let (was_working, stopping) = (live.busy(), live.stopping);
        let not_started = live.session.as_mut().and_then(|session| session.not_started.take());
        if !was_working {
            // It was idle, or told to end: nothing to say.
            live.session = None;
            self.emit_background(thread);
            return;
        }
        // Items are settled while the session still holds them.
        self.settle_items(thread, false);
        if let Some(live) = self.live.get_mut(&thread) {
            live.session = None;
            live.stopping = false;
        }
        self.emit_background(thread);
        if stopping {
            // The agent ignored the stop and was ended for it.
            if let Some(live) = self.live.get_mut(&thread) {
                live.turn_running = false;
            }
            self.append_note(thread, ItemBody::notice("Stopped."));
            self.task_ended(thread, TaskEnd::Stopped);
        } else if let Some(reason) = not_started {
            // It never began: the reason stands alone.
            self.fail(thread, reason);
        } else {
            let detail = detail.trim();
            let provider = self.threads.get(&thread).map(|known| known.provider.clone()).unwrap_or_default();
            let program = handover::program(&provider);
            self.fail(thread, if detail.is_empty() { format!("{program} stopped unexpectedly.") } else { format!("{program} stopped unexpectedly: {detail}") });
        }
        if let Some(known) = self.threads.get_mut(&thread) {
            known.last_activity_at = self.clock.now();
            let stored = self.store.put_thread(known);
            self.check(stored);
        }
        self.hold_queue(thread);
        self.sidebar_dirty = true;
    }

    /// Ends a thread's turn with an error. With no turn running (only background work was left)
    /// a task's turn had ended already, and stays as it ended.
    pub(super) fn fail(&mut self, thread: Id, message: String) {
        self.append_note(thread, ItemBody::Error { message });
        let mut turn = false;
        if let Some(live) = self.live.get_mut(&thread) {
            turn = std::mem::take(&mut live.turn_running);
            live.failed = true;
        }
        self.sidebar_dirty = true;
        if turn || !self.task_end_recorded(thread) {
            self.task_ended(thread, TaskEnd::Failed);
        }
    }

    /// Kapelle is quitting: what was running is stopped where it is, and
    /// says why. Held as a stopped thread is, so that a job ending after the restart doesn't wake
    /// it; a thread with only jobs on another machine running wasn't stopped, and isn't held. Its
    /// commands there run on, and are told of when they end, after the restart.
    pub(super) fn stop_for_quitting(&mut self) {
        self.save_pc_calls();
        let working: Vec<Id> = self.live.iter().filter(|(_, live)| live.busy()).map(|(thread, _)| *thread).collect();
        for thread in working {
            self.settle_items(thread, false);
            self.append_note(thread, ItemBody::notice("Stopped because Kapelle quit."));
            self.hold_queue(thread);
        }
    }

    /// Deletes a thread, and its tasks with it, each as a thread is deleted.
    pub(super) fn delete_thread(&mut self, thread: Id) {
        if !self.threads.contains_key(&thread) {
            return;
        }
        let tasks: Vec<Id> = self.threads.values().filter(|known| known.task.as_ref().is_some_and(|link| link.parent == thread)).map(|known| known.id).collect();
        for task in tasks {
            self.delete_thread(task);
        }
        self.task_gone(thread);
        self.forget_thread(thread);
        let deleted = self.store.delete_thread(thread);
        self.check(deleted);
        // The files attached to its messages go with it (pasted images,
        // in one folder for all threads, stay).
        let attached = self.paths.attached_dir().join(thread.to_string());
        if let Err(err) = std::fs::remove_dir_all(&attached)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("couldn't delete {}: {err}", attached.display());
        }
        self.sidebar_dirty = true;
    }
}
