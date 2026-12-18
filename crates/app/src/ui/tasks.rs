//! Subagents and tasks in the window: who speaks in a thread, a subagent's view and going back
//! from it, and the strip of tasks above the composer.

use super::*;

impl Ui {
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

    /// What is known of the open thread now, for its rows.
    pub(super) fn open_known(&self) -> Known {
        let open = self.open.get();
        let running = self.threads.borrow().iter().any(|view| Some(view.thread.id) == open && view.turn_running);
        Known { speakers: self.speakers(), tasks: self.task_states(), running }
    }

    /// Shares what is known of the open thread with the service's thread, for
    /// its rows to be built with when it is read.
    pub(super) fn share_known(&self) {
        let known = self.open.get().map(|thread| (thread, self.open_known()));
        *self.known_open.lock().unwrap() = known;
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
        show!(self, thread_read_only = read_only, thread_changed);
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

    /// The view shows another subagent, or the thread: its rows are taken
    /// whole, in one reset of the chat's model.
    pub(super) fn focus_changed(&self) {
        self.reset_chat();
        self.refresh_thread();
        self.refresh_background();
    }
}
