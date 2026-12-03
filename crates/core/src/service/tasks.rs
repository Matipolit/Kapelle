//! Tasks: one thread's agent hands work to another through the `kapelle` server's task tools
//! (`agents`, `delegate_task`, `task_status`, `task_wait`, `task_cancel`). A task is a thread of
//! the parent's project with a link to its parent; tasks get no task tools of their own.

use serde_json::Value;
use tokio::sync::oneshot;

use super::Service;
use crate::mcp;
use crate::model::{Id, ItemBody, ModelChoice, Project, ProviderInfo, TaskEnd, TaskLink, Thread, TitleSource};

impl Service {
    /// The tools `thread`'s session is offered: the nine if its project is on another machine,
    /// the task tools unless it is itself a task. A thread that is gone is offered nothing.
    pub(super) fn offer(&self, thread: Id) -> mcp::Offer {
        let Some(known) = self.threads.get(&thread) else {
            return mcp::Offer::default();
        };
        let pc = self.projects.iter().find(|project| project.id == known.project).is_some_and(|project| project.is_remote(self.store.machine()));
        mcp::Offer { pc, tasks: known.task.is_none() }
    }

    /// A call of the task tool `name` by the session with `token`, answered on `reply`.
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
            // What it is given is checked as for the others.
            _ => self.tasks_of(thread, named(&input)).and_then(|_| Err("Not built yet.".into())),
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
    /// The parent has been told of those that ended.
    fn task_status(&mut self, parent: Id, input: &Value) -> Result<String, String> {
        let tasks = self.tasks_of(parent, named(input))?;
        if tasks.is_empty() {
            return Ok("This thread has no tasks.".into());
        }
        Ok(self.reports(&tasks))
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

    /// The reports of `tasks`, one after the other. The parent has been told of those that ended.
    fn reports(&mut self, tasks: &[Id]) -> String {
        let reports: Vec<String> = tasks.iter().map(|task| self.task_report(*task)).collect();
        for &task in tasks {
            let untold = self.threads.get(&task).and_then(|known| known.task.as_ref()).is_some_and(|link| !link.told);
            if untold && self.task_state(task).ended() {
                self.change_thread(task, |known| known.task.iter_mut().for_each(|link| link.told = true));
            }
        }
        reports.join("\n\n")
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

    /// A task's turn ended as `end`. This is the one place a task's end is recorded, and from
    /// which what waits on it hears of it; the parent hasn't been told yet. A thread that isn't a
    /// task is left alone.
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

    /// A turn started in `task`: it runs again, whatever it had ended as.
    pub(super) fn task_started(&mut self, task: Id) {
        if self.threads.get(&task).and_then(|known| known.task.as_ref()).is_some_and(|link| link.ended.is_some()) {
            self.change_thread(task, |known| known.task.iter_mut().for_each(|link| link.ended = None));
        }
    }

    /// A task as the task tools report it: its line, and for one that ended what it said last.
    fn task_report(&self, task: Id) -> String {
        let mut report = self.task_line(task);
        if !self.task_state(task).ended() {
            return report;
        }
        let items = self.store.items(task).unwrap_or_default();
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
        let Some(known) = self.threads.get(&task) else {
            return format!("Task {task}: gone");
        };
        let state = self.task_state(task).word();
        let title = known.task.as_ref().map_or(&known.title, |link| &link.title);
        let mut line = format!("Task {task} \"{title}\" ({} · {}): {state}", self.agent_name(&known.provider), known.model.model);
        let items = self.store.items(task).unwrap_or_default();
        let last_tool = items.iter().rev().find_map(|item| match &item.body {
            ItemBody::ToolCall { title, .. } => Some(title),
            _ => None,
        });
        if let Some(tool) = last_tool {
            line.push_str(&format!("; last tool: {tool}"));
        }
        line
    }

    /// Whether the agent `provider` can work in `project`, and why not when it can't.
    pub(super) fn usable(&self, provider: &ProviderInfo, project: &Project) -> Result<(), String> {
        if !provider.available {
            return Err(provider.problem.clone());
        }
        if project.is_remote(self.store.machine()) && self.adapter(&provider.id).is_some_and(|adapter| !adapter.works_on_other_machines()) {
            return Err(format!("{} doesn't work in projects on another machine yet.", provider.name));
        }
        Ok(())
    }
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

/// The tasks a task tool's input names; `None` when it names none.
fn named(input: &Value) -> Option<&Value> {
    input.get("tasks").filter(|named| !named.is_null())
}
