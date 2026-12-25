//! The `kapelle` tools' socket: each session's token, and where its calls go.

use super::*;

impl Service {
    /// Listens for the bridges the agents start for the `kapelle` tools (`mcp`). Without them no
    /// session is given the server, which an agent might fail to start without (Codex is told it is
    /// required): sessions of projects on other machines have no tools at all, and no thread can
    /// hand a task to another agent; the rest works.
    pub(super) fn listen_for_tools(&mut self) {
        let socket = self.paths.mcp_socket();
        match mcp::listen(&socket) {
            Ok((listener, file)) => {
                self.tools_socket = Some(file);
                crate::task::spawn(mcp::serve(listener, self.internal.clone()));
            }
            Err(err) => {
                log::error!("couldn't listen on {}: {err}", socket.display());
                self.emit(Event::Problem { message: format!("Kapelle couldn't listen on {}, so projects on other computers have no tools and no thread can hand off a task: {err}", socket.display()) });
            }
        }
    }

    /// The token the bridge of `thread`'s session shows, made the first time; it is dropped when
    /// the session ends.
    pub(crate) fn mcp_token_for(&mut self, thread: Id) -> String {
        if let Some((token, _)) = self.mcp_tokens.iter().find(|(_, known)| **known == thread) {
            return token.clone();
        }
        let token = mcp::new_token();
        self.mcp_tokens.insert(token.clone(), thread);
        token
    }

    /// `thread`'s session ended: its bridge's token is no longer good.
    pub(super) fn drop_mcp_token(&mut self, thread: Id) {
        self.mcp_tokens.retain(|_, known| *known != thread);
        // It holds that token.
        let _ = std::fs::remove_dir_all(self.review_dir(thread));
    }

    /// The folder of Kapelle's own that `thread`'s session is given for its edits to be reviewed.
    pub(super) fn review_dir(&self, thread: Id) -> PathBuf {
        self.paths.runtime_dir.join("review").join(thread.to_string())
    }

    /// Where the tool calls of the session with `token` go: its thread's machine, in its
    /// project's folder there.
    pub(super) fn tools_route(&mut self, token: &str) -> Result<mcp::Route, String> {
        let thread = *self.mcp_tokens.get(token).ok_or("This session has ended in Kapelle.")?;
        let project = self.threads.get(&thread).map(|known| known.project).ok_or("This thread is gone.")?;
        // A session keeps the tools it was started with, whatever its project's switch says since.
        let started_with_them = self.live.get(&thread).and_then(|live| live.session.as_ref()).is_some_and(|session| session.remote);
        let project = self.projects.iter().find(|known| known.id == project).ok_or("This thread's project is gone.")?;
        if !project.through_machine(self.store.machine()) && !started_with_them {
            return Err("This thread's project is on this computer, where its agent's own tools work; of the kapelle tools, only the task tools are for it.".into());
        }
        let (machine, dir) = (project.machine, project.path.to_string_lossy().into_owned());
        // It would wait for good.
        if let Some(reason) = self.machine_refused(&self.machine_name(machine)) {
            return Err(reason.to_owned());
        }
        Ok(mcp::Route { thread, link: self.link(machine)?, dir })
    }
}
