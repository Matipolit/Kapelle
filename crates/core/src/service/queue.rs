//! Settling threads, by hand and by the calendar, and the messages that
//! wait while an agent is busy.

use std::time::Duration;

use tokio::time::Instant;

use super::Service;
use super::machine_jobs::agent_note;
use crate::model::{Id, ItemBody, QueuedMessage, settles_at};
use crate::protocol::Event;

impl Service {
    // ---- Settled

    /// The user is done with a thread. Not while it is working. The secrets it was given go.
    pub(super) fn settle(&mut self, thread: Id) {
        if self.live.get(&thread).is_some_and(|live| live.working()) {
            return;
        }
        let now = self.clock.now();
        self.change_thread(thread, |known| known.settled_at = Some(now));
        self.forget_secret_files(thread);
    }

    pub(super) fn unsettle(&mut self, thread: Id) {
        let now = self.clock.now();
        self.change_thread(thread, |known| {
            known.settled_at = None;
            known.unsettled_at = Some(now);
        });
    }

    /// Changes a thread, writes it down and has the sidebar sent.
    pub(super) fn change_thread(&mut self, thread: Id, change: impl FnOnce(&mut crate::model::Thread)) {
        let Some(known) = self.threads.get_mut(&thread) else { return };
        change(known);
        let stored = self.store.put_thread(known);
        self.check(stored);
        self.sidebar_dirty = true;
    }

    /// When each thread that is left alone settles by itself, for those
    /// that haven't yet as far as the window was told.
    fn settling(&self) -> impl Iterator<Item = i64> + '_ {
        let shown = self.sidebar_sent_at.get();
        self.threads
            .values()
            .filter(|thread| thread.settled_at.is_none())
            .filter_map(|thread| settles_at(thread, self.config.auto_settle_days))
            .filter(move |at| *at > shown)
    }

    /// The next moment a thread settles by itself: the sidebar is sent then.
    pub(super) fn settle_deadline(&self) -> Option<Instant> {
        let now = self.clock.now();
        let next = self.settling().min()?;
        Some(Instant::now() + Duration::from_millis((next - now).max(0) as u64))
    }

    /// Has the sidebar sent if a thread settled since it last was.
    pub(super) fn show_newly_settled(&mut self) {
        let now = self.clock.now();
        if self.settling().any(|at| at <= now) {
            self.sidebar_dirty = true;
        }
    }

    // ---- The queue

    /// A message for an agent that is busy.
    pub(super) fn enqueue(&mut self, thread: Id, text: String) {
        let message = QueuedMessage { id: Id::new(), thread, text, held: false, created_at: self.clock.now(), note: None };
        let stored = self.store.put_queued(&message);
        self.check(stored);
        self.emit_queue(thread);
    }

    /// Kapelle's note that jobs ended, titled `title`, goes as a message the user queued would:
    /// at once if the agent is free, after its turn if not, and held for the user after a stop
    /// or a failure, or when `hold` says so. In the queue, it is the id it waits under: a session
    /// whose hook asks for its notes gets it before its turn ends (`take_notes`).
    pub(super) fn enqueue_note(&mut self, thread: Id, title: String, text: String, hold: bool) -> Option<Id> {
        if !self.threads.contains_key(&thread) {
            return None;
        }
        let live = self.live.get(&thread);
        let held = hold || self.threads.get(&thread).is_some_and(|known| known.held) || live.is_some_and(|live| live.failed);
        let busy = live.is_some_and(|live| live.turn_running);
        let message = QueuedMessage { id: Id::new(), thread, text, held, created_at: self.clock.now(), note: Some(title) };
        if held || busy {
            let stored = self.store.put_queued(&message);
            self.check(stored);
            self.emit_queue(thread);
            Some(message.id)
        } else {
            self.send_queued(message);
            None
        }
    }

    /// The hook of the session with `token` asks for its notes after a tool call of its agent's:
    /// while its turn runs, the notes waiting in its queue for the agent go to it in the hook's
    /// answer, and into the thread where they came, inside the turn. `None`: there are none.
    pub(super) fn take_notes(&mut self, token: &str) -> Option<String> {
        let thread = *self.mcp_tokens.get(token)?;
        if !self.live.get(&thread).is_some_and(|live| live.turn_running && !live.stopping) {
            return None;
        }
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        let notes: Vec<QueuedMessage> = queue.into_iter().filter(|message| message.note.is_some() && !message.held).collect();
        if notes.is_empty() {
            return None;
        }
        let mut texts = Vec::new();
        for message in notes {
            let removed = self.store.delete_queued(message.id);
            self.check(removed);
            let title = message.note.unwrap_or_default();
            texts.push(agent_note(&message.text));
            self.append_note(thread, ItemBody::JobNote { title, text: message.text, in_turn: true });
        }
        self.emit_queue(thread);
        Some(texts.join("\n\n"))
    }

    /// `thread`'s queued message `queued`, if it still waits.
    pub(super) fn queued_message(&self, thread: Id, queued: Id) -> Option<QueuedMessage> {
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        queue.into_iter().find(|message| message.id == queued)
    }

    /// A queued message, changed, waits on in its place.
    pub(super) fn requeue(&mut self, message: QueuedMessage) {
        let stored = self.store.put_queued(&message);
        self.check(stored);
        self.emit_queue(message.thread);
    }

    /// The agent is free: the message that waited longest goes to it,
    /// unless it is held for the user.
    pub(super) fn send_next_queued(&mut self, thread: Id) {
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        if let Some(next) = queue.into_iter().find(|message| !message.held) {
            self.send_queued(next);
        }
    }

    /// The user wants a held message sent now. Not while a turn is running.
    pub(super) fn send_queued_now(&mut self, thread: Id, queued: Id) {
        if self.live.get(&thread).is_some_and(|live| live.turn_running) {
            return;
        }
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        if let Some(message) = queue.into_iter().find(|message| message.id == queued) {
            self.send_queued(message);
        }
    }

    /// Takes a message out of the queue and delivers it. If it can't be
    /// delivered it stays, held, and the thread says why.
    fn send_queued(&mut self, mut message: QueuedMessage) {
        let thread = message.thread;
        let removed = self.store.delete_queued(message.id);
        self.check(removed);
        if let Err(why) = self.deliver(thread, &message.text, message.note.as_deref()) {
            message.held = true;
            let kept = self.store.put_queued(&message);
            self.check(kept);
            self.emit(Event::SendFailed { thread, text: String::new(), message: why, images: Vec::new(), files: Vec::new() });
        }
        self.emit_queue(thread);
    }

    pub(super) fn remove_queued(&mut self, thread: Id, queued: Id) {
        let removed = self.store.delete_queued(queued);
        self.check(removed);
        self.emit_queue(thread);
    }

    /// What waits for a thread's agent waits for the user from now on, and what comes for it by
    /// itself, until the next message.
    pub(super) fn hold_queue(&mut self, thread: Id) {
        if self.threads.get(&thread).is_some_and(|known| !known.held) {
            self.change_thread(thread, |known| known.held = true);
        }
        let queue = self.check(self.store.queue(thread)).unwrap_or_default();
        let mut changed = false;
        for mut message in queue.into_iter().filter(|message| !message.held) {
            message.held = true;
            let stored = self.store.put_queued(&message);
            self.check(stored);
            changed = true;
        }
        if changed {
            self.emit_queue(thread);
        }
    }

    /// Tells the window a thread's queue, if it is the one it shows.
    fn emit_queue(&self, thread: Id) {
        if self.sink.is_open(thread) {
            let queue = self.check(self.store.queue(thread)).unwrap_or_default();
            self.emit(Event::QueueChanged { thread, queue });
        }
    }
}
