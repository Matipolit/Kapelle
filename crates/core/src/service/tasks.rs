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
            _ => Err("Not built yet.".into()),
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

    /// A task in one line, as the task tools give it: its id, title, agent and model, its state,
    /// and the last tool it used.
    #[allow(dead_code)] // For task_status and task_wait.
    fn task_line(&self, task: Id) -> String {
        let Some(known) = self.threads.get(&task) else {
            return format!("Task {task}: gone");
        };
        let ended = known.task.as_ref().and_then(|link| link.ended.as_ref());
        let state = match ended {
            Some(TaskEnd::Done) => "done",
            Some(TaskEnd::Failed) => "failed",
            Some(TaskEnd::Stopped) => "stopped",
            None if self.live.get(&task).is_some_and(|live| live.needs_user()) => "needs the user",
            None => "running",
        };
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
