//! Who has which thread open: the window and each remote client, and what each is shown of it.

use super::*;

impl Service {
    /// `client` shows this thread now: here is all of it.
    pub(in crate::service) fn open_thread(&mut self, client: ClientId, thread: Id) {
        // Text gathered for others showing it goes to them first: what this client gets is
        // whole, and theirs isn't cut.
        self.flush();
        self.sink.view(client, Some(thread));
        self.thread_shown();
        let mut items = self.sink.check(self.store.items(thread)).unwrap_or_default();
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
                self.sink.check(self.store.update_item(item));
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
            self.sink.check(self.store.append_item(&notice));
            items.push(notice);
        }
        let queue = self.sink.check(self.store.queue(thread)).unwrap_or_default();
        self.sink.emit_to(client, Event::ThreadOpened { thread, items, queue });
        self.emit_background(thread);
        self.emit_secrets(thread);
    }

    /// Tells the window what a thread's agent runs in the background now, and which of its
    /// Kapelle tasks run or wait.
    pub(in crate::service) fn emit_background(&self, thread: Id) {
        let mut tasks = self.live.get(&thread).and_then(|live| live.session.as_ref()).map(|session| session.tasks.clone()).unwrap_or_default();
        tasks.extend(self.task_rows(thread));
        self.emit(Event::Background { thread, tasks });
    }

    /// `client` shows no thread now.
    pub(in crate::service) fn close_thread_for(&mut self, client: ClientId) {
        self.flush();
        self.sink.view(client, None);
        self.thread_shown();
    }
}
