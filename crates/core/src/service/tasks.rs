//! Tasks: one thread's agent hands work to another through the `kapelle` server's task tools
//! (`agents`, `delegate_task`, `task_status`, `task_wait`, `task_cancel`). A task is a thread of
//! the parent's project with a link to its parent; tasks get no task tools of their own.

use serde_json::Value;
use tokio::sync::oneshot;

use super::Service;
use crate::mcp;
use crate::model::Id;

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
        let _ = (token, name, input);
        let _ = reply.send(Err("Not built yet.".into()));
    }
}
