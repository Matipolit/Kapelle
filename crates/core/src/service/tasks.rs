//! Tasks: one thread's agent hands work to another through the `kapelle` server's task tools
//! (`agents`, `delegate_task`, `task_status`, `task_wait`, `task_cancel`). A task is a thread of
//! the parent's project with a link to its parent; tasks get no task tools of their own.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::Service;
use crate::mcp;
use crate::model::{BackgroundTask, Id, Item, ItemBody, ModelChoice, Project, ProviderInfo, TaskEnd, TaskLink, Thread, TitleSource, ToolKind};

impl Service {
    /// The tools `thread`'s session is offered: the nine if its project is on another machine,
    /// the task tools unless it is itself a task, and `request_secret`. A thread that is gone is
    /// offered nothing, and so is every thread when the service couldn't listen for the bridges.
    pub(super) fn offer(&self, thread: Id) -> mcp::Offer {
        let Some(known) = self.threads.get(&thread).filter(|_| self.tools_socket.is_some()) else {
            return mcp::Offer::default();
        };
        let pc = self.projects.iter().find(|project| project.id == known.project).is_some_and(|project| project.is_remote(self.store.machine()));
        mcp::Offer { pc, tasks: known.task.is_none(), secrets: true }
    }

    /// A call of the task tool `name`, or of `request_secret`, by the session with `token`,
    /// answered on `reply`.
    pub(super) fn task_tool(&mut self, token: &str, name: &str, input: Value, reply: oneshot::Sender<Result<String, String>>) {
        let Some(&thread) = self.mcp_tokens.get(token) else {
            let _ = reply.send(Err("This session has ended in Kapelle.".into()));
            return;
        };
        let answer = match name {
            "agents" => self.agents(thread),
            "delegate_task" => self.delegate(thread, &input),
            "task_status" => self.task_status(thread, &input),
            "task_cancel" => self.task_cancel(thread, &input),
            "task_wait" => return self.task_wait(thread, &input, reply),
            "request_secret" => return self.request_secret(thread, &input, reply),
            _ => Err(format!("Kapelle has no task tool `{name}`.")),
        };
        let _ = reply.send(answer);
    }

    /// What `agents` answers `thread`: its own agent, model and effort, then each agent that can
    /// work in its project with its models and their efforts.
    fn agents(&self, thread: Id) -> Result<String, String> {
        let known = self.threads.get(&thread).ok_or("This thread is gone.")?;
        let project = self.projects.iter().find(|project| project.id == known.project).ok_or("This thread's project is gone.")?;
        let model = &known.model;
        let mut text = format!("You are {} ({}), model {}", model.provider, self.agent_name(&model.provider), model.model);
        if let Some(effort) = model.options.get("effort") {
            text.push_str(&format!(", effort {effort}"));
        }
        text.push_str(".\n\nThe agents a task can be given to, with their models and efforts:");
        for info in self.providers.iter().filter(|info| self.usable(info, project).is_ok()) {
            text.push_str(&format!("\n- {} ({}): ", info.id, info.name));
            if info.models.is_empty() {
                text.push_str("its models aren't known yet");
                continue;
            }
            // The efforts of all its models, in the order they are first offered.
            let mut efforts: Vec<&str> = Vec::new();
            let mut models = Vec::new();
            for model in &info.models {
                match model.options.iter().find(|option| option.id == "effort") {
                    Some(option) => {
                        for value in &option.values {
                            if !efforts.contains(&value.as_str()) {
                                efforts.push(value);
                            }
                        }
                        models.push(model.id.clone());
                    }
                    None => models.push(format!("{} (no effort)", model.id)),
                }
            }
            text.push_str(&models.join(", "));
            if !efforts.is_empty() {
                text.push_str(&format!("; effort: {}", efforts.join(", ")));
            }
        }
        Ok(text)
    }

    /// What `delegate_task` does for `parent`: makes a task thread in its project and folder, in
    /// its permission mode, with the agent, model and effort asked for or the parent's, and hands
    /// the task to its agent. Something that can't run is refused, and leaves no thread.
    fn delegate(&mut self, parent: Id, input: &Value) -> Result<String, String> {
        let text = |name: &str| input.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
        let title = text("title").ok_or("delegate_task needs a title: a few words saying what the task is.")?.to_string();
        let task = text("task").ok_or("delegate_task needs the task: what it is to do, in full.")?.to_string();
        let known = self.threads.get(&parent).ok_or("This thread is gone.")?;
        let project = self.projects.iter().find(|project| project.id == known.project).ok_or("This thread's project is gone.")?.clone();
        let own = known.model.clone();
        let agent = text("agent").unwrap_or(own.provider.as_str());
        let info = self
            .providers
            .iter()
            .find(|info| info.id == agent)
            .ok_or_else(|| format!("Kapelle has no agent called `{agent}`. Call agents to see which there are."))?;
        self.usable(info, &project)?;
        let model = self.task_model(info, &own, text("model"), text("effort"))?;
        let now = self.clock.now();
        let id = Id::new();
        let permission_mode = self.mode_of(&info.id, known.permission_mode);
        let link = TaskLink { parent, title: title.clone(), item: None, ended: None, told: false };
        let made = Thread {
            title_source: TitleSource::Manual,
            folder: known.folder.clone(),
            profile: known.profile,
            task: Some(link),
            ..self.new_thread(id, &project, title, model, permission_mode, now)
        };
        self.threads.insert(id, made);
        if let Err(message) = self.deliver(id, &task, None) {
            // As if it had never been asked for.
            self.threads.remove(&id);
            self.live.remove(&id);
            let undone = self.store.delete_thread(id);
            self.check(undone);
            return Err(message);
        }
        let known = &self.threads[&id];
        Ok(format!(
            "Task {id} started: \"{}\" ({} · {}). It runs on its own. Call task_wait when you need its result; otherwise carry on, and you will be told when it ends.",
            known.title,
            self.agent_name(&known.provider),
            known.model.model
        ))
    }

    /// The model and effort a task of `info`'s agent is given, for a parent working with `own`:
    /// those `model` and `effort` name, else the parent's where the agent and model have them,
    /// else the agent's first model and that model's default effort.
    fn task_model(&self, info: &ProviderInfo, own: &ModelChoice, model: Option<&str>, effort: Option<&str>) -> Result<ModelChoice, String> {
        let name = &info.name;
        let model = match model {
            Some(model) => model,
            None if info.id == own.provider => own.model.as_str(),
            None => info.models.first().ok_or_else(|| format!("Kapelle doesn't know {name}'s models yet; try again in a moment."))?.id.as_str(),
        };
        let Some(listed) = info.models.iter().find(|listed| listed.id == model) else {
            if info.id == own.provider && model == own.model {
                // The parent's own model, as it works with it, though its agent doesn't list it.
                let mut options = own.options.clone();
                if let Some(effort) = effort {
                    options.insert("effort".into(), effort.into());
                }
                return Ok(ModelChoice { options, ..own.clone() });
            }
            if info.models.is_empty() {
                return Err(format!("Kapelle doesn't know {name}'s models yet; try again in a moment."));
            }
            return Err(format!("{name} has no model `{model}`. Call agents to see which there are."));
        };
        // The parent's other options go with its own model only.
        let mut options = if info.id == own.provider && model == own.model { own.options.clone() } else { Default::default() };
        options.remove("effort");
        let efforts = listed.options.iter().find(|option| option.id == "effort");
        let parents = own.options.get("effort").map(String::as_str);
        let effort = match (effort, efforts) {
            (Some(effort), Some(efforts)) if efforts.values.iter().any(|value| value == effort) => Some(effort.to_string()),
            (Some(effort), _) => return Err(format!("{name}'s {model} has no effort `{effort}`. Call agents to see which there are.")),
            (None, Some(efforts)) => match parents.filter(|parents| efforts.values.iter().any(|value| value == parents)) {
                Some(parents) => Some(parents.to_string()),
                None => efforts.default.clone(),
            },
            (None, None) => None,
        };
        if let Some(effort) = effort {
            options.insert("effort".into(), effort);
        }
        Ok(ModelChoice { provider: info.id.clone(), model: model.to_string(), options })
    }

    /// What `task_status` answers `parent`: the report of each task named, or of all its tasks.
    /// The parent has been told of those that ended, and that those that need the user do.
    fn task_status(&mut self, parent: Id, input: &Value) -> Result<String, String> {
        let tasks = self.tasks_of(parent, named(input))?;
        if tasks.is_empty() {
            return Ok("This thread has no tasks.".into());
        }
        Ok(self.reports(&tasks))
    }

    /// What `task_wait` does for `parent`: holds `reply` until none of the tasks named, or of all
    /// its tasks, is running, until one needs the user and the parent hasn't been told so, or until
    /// the timeout asked for, 30 minutes if none is.
    fn task_wait(&mut self, parent: Id, input: &Value, reply: oneshot::Sender<Result<String, String>>) {
        let asked = self.tasks_of(parent, named(input)).and_then(|tasks| {
            let seconds = match input.get("timeout_seconds").filter(|seconds| !seconds.is_null()) {
                None => MAX_WAIT,
                // A whole number, `60.0` as well as `60`.
                Some(seconds) => seconds
                    .as_f64()
                    .filter(|seconds| seconds.fract() == 0.0 && (1.0..=MAX_WAIT as f64).contains(seconds))
                    .map(|seconds| seconds as u64)
                    .ok_or(format!("timeout_seconds is from 1 to {MAX_WAIT}."))?,
            };
            Ok((tasks, seconds))
        });
        let (tasks, seconds) = match asked {
            Ok((tasks, _)) if tasks.is_empty() => {
                let _ = reply.send(Ok("This thread has no tasks.".into()));
                return;
            }
            Ok(asked) => asked,
            Err(message) => {
                let _ = reply.send(Err(message));
                return;
            }
        };
        let now = Instant::now();
        self.waits.push(Wait { parent, tasks, until: now + Duration::from_secs(seconds), seconds, reply });
        self.answer_waits(now);
    }

    /// When the first wait times out.
    pub(super) fn wait_deadline(&self) -> Option<Instant> {
        self.waits.iter().map(|wait| wait.until).min()
    }

    /// Answers each wait none of whose tasks is running any more, one of whose tasks needs the
    /// user and its parent hasn't been told so, or whose time is up at `now`. A wait no one listens
    /// for any more, or whose thread is gone, is dropped unanswered.
    fn answer_waits(&mut self, now: Instant) {
        // A task that no longer needs the user is told of anew when it needs the user again.
        let needs: Vec<Id> = self.needs_told.iter().copied().filter(|task| self.task_state(*task) == TaskState::NeedsUser).collect();
        self.needs_told = needs.into_iter().collect();
        let mut at = 0;
        while at < self.waits.len() {
            let wait = &self.waits[at];
            if wait.reply.is_closed() || !self.threads.contains_key(&wait.parent) {
                self.waits.remove(at);
                continue;
            }
            let states: Vec<TaskState> = wait.tasks.iter().map(|task| self.task_state(*task)).collect();
            let new_need = wait.tasks.iter().zip(&states).any(|(task, state)| *state == TaskState::NeedsUser && !self.needs_told.contains(task));
            let going = states.iter().filter(|state| !state.ended()).count();
            let timed_out = !new_need && going > 0;
            if timed_out && now < wait.until {
                at += 1;
                continue;
            }
            let wait = self.waits.remove(at);
            let mut text = wait
                .tasks
                .iter()
                .map(|task| match self.task_state(*task) {
                    TaskState::NeedsUser => {
                        format!("{}: needs the user. The user has been asked in its thread; wait again, or carry on.", self.task_name(*task))
                    }
                    _ => self.task_report(*task),
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            if timed_out {
                text = format!("Waited {} s; still running: {going}.\n{text}", wait.seconds);
            }
            if wait.reply.send(Ok(text)).is_ok() {
                self.told(&wait.tasks);
            }
        }
    }

    /// What `task_cancel` does for `parent`: stops each task named that is running, and says so,
    /// or how it had ended.
    fn task_cancel(&mut self, parent: Id, input: &Value) -> Result<String, String> {
        let Some(named) = named(input) else {
            return Err("task_cancel needs the tasks: their ids, as delegate_task gave them.".into());
        };
        let tasks = self.tasks_of(parent, Some(named))?;
        let mut lines = Vec::new();
        for task in tasks {
            let title = self.threads[&task].task.as_ref().map_or_else(String::new, |link| link.title.clone());
            let line = match self.task_state(task) {
                TaskState::Running | TaskState::NeedsUser => {
                    self.stop(task);
                    format!("Task {task} \"{title}\": stopped.")
                }
                ended => format!("Task {task} \"{title}\": had already ended ({}).", ended.word()),
            };
            lines.push(line);
        }
        Ok(lines.join("\n"))
    }

    /// The tasks of `parent` that `named` names, in its order, or all of them, oldest first. A
    /// name that isn't the id of one of its tasks is refused.
    fn tasks_of(&self, parent: Id, named: Option<&Value>) -> Result<Vec<Id>, String> {
        let of_parent = |thread: &Thread| thread.task.as_ref().is_some_and(|link| link.parent == parent);
        let Some(named) = named else {
            let mut all: Vec<&Thread> = self.threads.values().filter(|known| of_parent(known)).collect();
            all.sort_by_key(|known| (known.created_at, known.id));
            return Ok(all.into_iter().map(|known| known.id).collect());
        };
        let named = match named {
            Value::Array(list) => list.as_slice(),
            one => std::slice::from_ref(one),
        };
        named
            .iter()
            .map(|name| {
                let name = name.as_str().map_or_else(|| name.to_string(), str::to_string);
                let task = name.trim().parse::<Id>().ok().filter(|task| self.threads.get(task).is_some_and(of_parent));
                task.ok_or_else(|| format!("No task `{name}` of this thread."))
            })
            .collect()
    }

    /// The reports of `tasks`, one after the other. The parent has been told of those that ended,
    /// and that those that need the user do.
    fn reports(&mut self, tasks: &[Id]) -> String {
        let reports: Vec<String> = tasks.iter().map(|task| self.task_report(*task)).collect();
        self.told(tasks);
        reports.join("\n\n")
    }

    /// The parent has been told of those of `tasks` that ended, and that those that need the
    /// user do. A note of one's end still in the parent's queue has nothing more to tell: it goes.
    fn told(&mut self, tasks: &[Id]) {
        for &task in tasks {
            if self.task_state(task) == TaskState::NeedsUser {
                self.needs_told.insert(task);
            }
            let Some(link) = self.threads.get(&task).and_then(|known| known.task.as_ref()) else { continue };
            let (untold, parent) = (!link.told, link.parent);
            if !self.task_state(task).ended() {
                continue;
            }
            if untold {
                self.change_thread(task, |known| known.task.iter_mut().for_each(|link| link.told = true));
            }
            if let Some(queued) = self.task_notes.remove(&task)
                && self.queued_message(parent, queued).is_some()
            {
                self.remove_queued(parent, queued);
            }
        }
    }

    /// How a task is doing. One that has no turn running and no end recorded was running when
    /// Kapelle last quit.
    pub(super) fn task_state(&self, task: Id) -> TaskState {
        if let Some(live) = self.live.get(&task) {
            if live.needs_user() {
                return TaskState::NeedsUser;
            }
            if live.working() {
                return TaskState::Running;
            }
        }
        match self.threads.get(&task).and_then(|known| known.task.as_ref()).and_then(|link| link.ended.as_ref()) {
            Some(TaskEnd::Done) => TaskState::Done,
            Some(TaskEnd::Failed) => TaskState::Failed,
            Some(TaskEnd::Stopped) | None => TaskState::Stopped,
        }
    }

    /// A task's turn ended as `end`. This is the one place a task's end is recorded; the task has
    /// ended once its thread no longer works too, which `settle_tasks` sees to. A thread that isn't
    /// a task is left alone.
    pub(super) fn task_ended(&mut self, task: Id, end: TaskEnd) {
        if self.threads.get(&task).is_none_or(|known| known.task.is_none()) {
            return;
        }
        self.change_thread(task, |known| {
            if let Some(link) = &mut known.task {
                link.ended = Some(end);
                link.told = false;
            }
        });
    }

    /// Whether `task` has an end recorded, whether or not it works still.
    pub(super) fn task_end_recorded(&self, task: Id) -> bool {
        self.threads.get(&task).and_then(|known| known.task.as_ref()).is_some_and(|link| link.ended.is_some())
    }

    /// What follows from how the tasks are doing now: the waits that can be answered are, and
    /// the parent of each task that ended is told, unless a wait of its tells it. Run whenever a
    /// thread changed, which is when a task can have ended: its end recorded and its thread no
    /// longer working, background work and all.
    pub(super) fn settle_tasks(&mut self) {
        self.answer_waits(Instant::now());
        for task in self.untold() {
            self.tell_parent(task, false);
        }
    }

    /// The tasks that ended and whose parents haven't been told, oldest first; not those a wait is
    /// for, which tells them.
    fn untold(&self) -> Vec<Id> {
        let waited: Vec<Id> = self.waits.iter().flat_map(|wait| wait.tasks.iter().copied()).collect();
        let mut untold: Vec<&Thread> = self
            .threads
            .values()
            .filter(|known| known.task.as_ref().is_some_and(|link| link.ended.is_some() && !link.told) && !waited.contains(&known.id))
            .collect();
        untold.sort_by_key(|known| (known.created_at, known.id));
        untold.into_iter().map(|known| known.id).collect()
    }

    /// Tells `task`'s parent that it ended, in a note with its report, if it has ended and the
    /// parent hasn't been told. The note goes as a job's does: at once, after the parent's turn,
    /// or held for the user, as it always is when `hold` says so.
    fn tell_parent(&mut self, task: Id, hold: bool) {
        let Some(link) = self.threads.get(&task).and_then(|known| known.task.as_ref()) else { return };
        let state = self.task_state(task);
        if link.told || link.ended.is_none() || !state.ended() {
            return;
        }
        let (parent, title) = (link.parent, format!("task `{}` ended: {}", link.title, state.word()));
        let report = self.task_report(task);
        // Written down first: a crash now can't have the parent told twice.
        self.change_thread(task, |known| known.task.iter_mut().for_each(|link| link.told = true));
        if let Some(queued) = self.enqueue_note(parent, title, report, hold) {
            self.task_notes.insert(task, queued);
        }
    }

    /// Kapelle starts: a task whose turn was running when it last ended was stopped by that, and
    /// the parent of each task that ended and wasn't told yet is told now, in a note held for the
    /// user as everything waiting at start is: no agent is started by itself.
    pub(super) fn restore_tasks(&mut self) {
        let running: Vec<Id> = self.threads.values().filter(|known| known.task.as_ref().is_some_and(|link| link.ended.is_none())).map(|known| known.id).collect();
        for task in running {
            self.task_ended(task, TaskEnd::Stopped);
        }
        for task in self.untold() {
            self.tell_parent(task, true);
        }
    }

    /// `task` is being deleted: what waits on it is told it is no task any more.
    pub(super) fn task_gone(&mut self, task: Id) {
        let mut at = 0;
        while at < self.waits.len() {
            if !self.waits[at].tasks.contains(&task) {
                at += 1;
                continue;
            }
            let wait = self.waits.remove(at);
            let _ = wait.reply.send(Err(format!("No task `{task}` of this thread.")));
        }
    }

    /// A turn started in `task`: it runs again, whatever it had ended as, and its parent is told
    /// again when it ends again.
    pub(super) fn task_started(&mut self, task: Id) {
        // The tool it used last, for its parent's strip, looked up once.
        let unknown = self.live.get(&task).is_some_and(|live| live.last_tool.is_none());
        if unknown && self.threads.get(&task).is_some_and(|known| known.task.is_some()) {
            let items = self.store.items(task).unwrap_or_default();
            let used = last_tool(&items).cloned().unwrap_or_default();
            if let Some(live) = self.live.get_mut(&task) {
                live.last_tool = Some(used);
            }
        }
        // Running from now, unless it was already.
        let now = self.clock.now();
        if self.threads.get(&task).is_some_and(|known| known.task.is_some())
            && let Some(live) = self.live.get_mut(&task).filter(|live| live.since.is_none())
        {
            live.since = Some(now);
        }
        if self.threads.get(&task).and_then(|known| known.task.as_ref()).is_some_and(|link| link.ended.is_some() || link.told) {
            self.change_thread(task, |known| {
                known.task.iter_mut().for_each(|link| {
                    link.ended = None;
                    link.told = false;
                })
            });
        }
    }

    /// `item`, a row of `thread`'s, is now `body`: a subagent row whose output is the answer of
    /// `delegate_task` naming a task of `thread`'s that has no row yet is that task's row. The
    /// agents' own subagents' rows never answer so.
    pub(super) fn link_task_item(&mut self, thread: Id, item: Id, body: &ItemBody) {
        let ItemBody::ToolCall { tool: ToolKind::Subagent, output, .. } = body else { return };
        let Some(task) = task_named(output) else { return };
        let unlinked = self.threads.get(&task).and_then(|known| known.task.as_ref()).is_some_and(|link| link.parent == thread && link.item.is_none());
        if unlinked {
            self.change_thread(task, |known| known.task.iter_mut().for_each(|link| link.item = Some(item)));
        }
    }

    /// A task as the task tools report it: its line, and for one that ended what it said last,
    /// after why it failed if it did.
    fn task_report(&self, task: Id) -> String {
        let mut report = self.task_line(task);
        let state = self.task_state(task);
        if !state.ended() {
            return report;
        }
        let items = self.store.items(task).unwrap_or_default();
        if state == TaskState::Failed {
            let why = items.iter().rev().find_map(|item| match &item.body {
                ItemBody::Error { message } => Some(message),
                _ => None,
            });
            if let Some(why) = why {
                report.push_str(&format!("\nError: {why}"));
            }
        }
        let said = items.iter().rev().find_map(|item| match &item.body {
            ItemBody::AssistantMessage { text, .. } if item.parent.is_none() => Some(text),
            _ => None,
        });
        match said {
            Some(text) => report.push_str(&format!("\nResult:\n{text}")),
            None => report.push_str("\nIt said nothing."),
        }
        report
    }

    /// A task in one line, as the task tools give it: its id, title, agent and model, its state,
    /// and the last tool it used.
    fn task_line(&self, task: Id) -> String {
        if !self.threads.contains_key(&task) {
            return format!("Task {task}: gone");
        }
        let mut line = format!("{}: {}", self.task_name(task), self.task_state(task).word());
        let items = self.store.items(task).unwrap_or_default();
        if let Some(tool) = last_tool(&items) {
            line.push_str(&format!("; last tool: {tool}"));
        }
        line
    }

    /// A task as its line starts: its id, title, agent and model.
    fn task_name(&self, task: Id) -> String {
        let Some(known) = self.threads.get(&task) else {
            return format!("Task {task}");
        };
        let title = known.task.as_ref().map_or(&known.title, |link| &link.title);
        format!("Task {task} \"{title}\" ({} · {})", self.agent_name(&known.provider), known.model.model)
    }

    /// `thread`'s item is now `body`: a tool call of a task's is the tool it used last, which its
    /// parent's strip shows.
    pub(super) fn task_tool_used(&mut self, thread: Id, body: &ItemBody) {
        let ItemBody::ToolCall { title, .. } = body else { return };
        if self.threads.get(&thread).is_none_or(|known| known.task.is_none()) {
            return;
        }
        let Some(live) = self.live.get_mut(&thread) else { return };
        if live.last_tool.as_ref() != Some(title) {
            live.last_tool = Some(title.clone());
            self.tasks_dirty = true;
        }
    }

    /// For each parent with a task that runs or needs the user: whether one does, and whether
    /// one needs the user.
    pub(super) fn parents_by_tasks(&self) -> HashMap<Id, (bool, bool)> {
        let mut parents: HashMap<Id, (bool, bool)> = HashMap::new();
        for known in self.threads.values() {
            let Some(link) = &known.task else { continue };
            match self.task_state(known.id) {
                TaskState::Running => parents.entry(link.parent).or_default().0 = true,
                TaskState::NeedsUser => *parents.entry(link.parent).or_default() = (true, true),
                _ => {}
            }
        }
        parents
    }

    /// `parent`'s tasks that run or need the user, oldest first, as rows of its strip.
    pub(super) fn task_rows(&self, parent: Id) -> Vec<BackgroundTask> {
        let mut going: Vec<&Thread> = self
            .threads
            .values()
            .filter(|known| known.task.as_ref().is_some_and(|link| link.parent == parent) && !self.task_state(known.id).ended())
            .collect();
        going.sort_by_key(|known| (known.created_at, known.id));
        going
            .into_iter()
            .map(|known| BackgroundTask {
                id: known.id.to_string(),
                kind: "task".into(),
                agent: format!("{} · {}", self.agent_name(&known.provider), known.model.model),
                description: known.task.as_ref().map_or_else(String::new, |link| link.title.clone()),
                item: known.task.as_ref().and_then(|link| link.item),
                last_tool: self.live.get(&known.id).and_then(|live| live.last_tool.clone()).unwrap_or_default(),
                // Its last message came then if it began to run before Kapelle could note when.
                started_at: self.live.get(&known.id).and_then(|live| live.since).unwrap_or(known.last_activity_at),
                state: self.task_state(known.id).word().into(),
            })
            .collect()
    }

    /// Sends the strip of each parent whose tasks' rows changed since it was last sent: a task
    /// started, ended, changed state or used a tool.
    pub(super) fn follow_task_strips(&mut self) {
        // A task that ended runs from its next start.
        let ended: Vec<Id> = self.live.iter().filter(|(task, live)| live.since.is_some() && self.task_state(**task).ended()).map(|(task, _)| *task).collect();
        for task in ended {
            self.live.get_mut(&task).into_iter().for_each(|live| live.since = None);
        }
        let mut parents: Vec<Id> = self.task_strips.keys().copied().collect();
        for known in self.threads.values() {
            if let Some(link) = &known.task
                && !parents.contains(&link.parent)
                && !self.task_state(known.id).ended()
            {
                parents.push(link.parent);
            }
        }
        for parent in parents {
            if !self.threads.contains_key(&parent) {
                self.task_strips.remove(&parent);
                continue;
            }
            let rows = self.task_rows(parent);
            if self.task_strips.get(&parent).map_or(rows.is_empty(), |sent| *sent == rows) {
                continue;
            }
            if rows.is_empty() {
                self.task_strips.remove(&parent);
            } else {
                self.task_strips.insert(parent, rows);
            }
            self.emit_background(parent);
        }
    }

    /// Whether the agent `provider` can work in `project`, and why not when it can't.
    pub(super) fn usable(&self, provider: &ProviderInfo, project: &Project) -> Result<(), String> {
        if !provider.available {
            return Err(provider.problem.clone());
        }
        if project.is_remote(self.store.machine()) && self.adapter(&provider.id).is_some_and(|adapter| !adapter.works_on_other_machines()) {
            return Err(format!("{} doesn't work in projects on another machine.", provider.name));
        }
        Ok(())
    }
}

/// The longest a `task_wait` waits, in seconds, and how long it waits when it isn't told.
const MAX_WAIT: u64 = 1800;

/// A `task_wait` call waiting for its answer.
pub(super) struct Wait {
    /// The thread whose agent waits.
    pub parent: Id,
    pub tasks: Vec<Id>,
    /// When it is answered, however its tasks are doing.
    pub until: Instant,
    /// How long it was asked to wait, as its answer then says.
    pub seconds: u64,
    pub reply: oneshot::Sender<Result<String, String>>,
}

/// How a task is doing, as the task tools say it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TaskState {
    Running,
    NeedsUser,
    Done,
    Failed,
    Stopped,
}

impl TaskState {
    pub(super) fn word(self) -> &'static str {
        match self {
            TaskState::Running => "running",
            TaskState::NeedsUser => "needs the user",
            TaskState::Done => "done",
            TaskState::Failed => "failed",
            TaskState::Stopped => "stopped",
        }
    }

    /// Its turn is over, however it ended.
    pub(super) fn ended(self) -> bool {
        matches!(self, TaskState::Done | TaskState::Failed | TaskState::Stopped)
    }
}

/// The title of the last tool call among `items`.
fn last_tool(items: &[Item]) -> Option<&String> {
    items.iter().rev().find_map(|item| match &item.body {
        ItemBody::ToolCall { title, .. } => Some(title),
        _ => None,
    })
}

/// The tasks a task tool's input names; `None` when it names none.
fn named(input: &Value) -> Option<&Value> {
    input.get("tasks").filter(|named| !named.is_null())
}

/// The task a tool's output names if it is `delegate_task`'s answer: `Task <id> started: …`.
fn task_named(output: &str) -> Option<Id> {
    let (id, _) = output.trim_start().strip_prefix("Task ")?.split_once(" started:")?;
    id.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_named_by_delegate_tasks_answer_only() {
        let id = Id::new();
        let answer = format!("Task {id} started: \"Count files\" (Codex · gpt-6.2-sol). It runs on its own.");
        assert_eq!(task_named(&answer), Some(id));
        for output in [
            String::new(),
            format!("Task {id} \"Count files\" (Codex · gpt-6.2-sol): done"),
            format!("Task {id}: started: x"),
            "Task nonsense started: x".to_string(),
            format!("The task: Task {id} started: x"),
            "Found 3 Rust files.".to_string(),
        ] {
            assert_eq!(task_named(&output), None, "{output}");
        }
    }
}
