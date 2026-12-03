//! Tasks: one thread's agent hands work to another through the `kapelle` server's task tools
//! (`agents`, `delegate_task`, `task_status`, `task_wait`, `task_cancel`). A task is a thread of
//! the parent's project with a link to its parent; tasks get no task tools of their own.

use serde_json::Value;
use tokio::sync::oneshot;

use super::Service;
use crate::mcp;
use crate::model::{Id, Project, ProviderInfo};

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
        let _ = input;
        let Some(&thread) = self.mcp_tokens.get(token) else {
            let _ = reply.send(Err("This session has ended in Kapelle.".into()));
            return;
        };
        let answer = match name {
            "agents" => self.agents(thread),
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
