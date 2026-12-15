//! The window's notifications: shown for a thread unless the user is looking at it, closed once
//! they no longer say anything true.

use super::*;

impl Ui {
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
}
