//! Files attached to a message, put where the thread's agent can read them. In a project here
//! they already are; for a project on another machine each is copied there through the link
//! before the agent is handed the message, which then names the paths there. A file that can't
//! be copied is named as not available, with why, and the turn goes on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::Service;
use super::machines::Asked;
use crate::agent::remote::TOOL_PREFIX;
use crate::attached;
use crate::model::Id;
use crate::remote::wire::{Outcome, Reply, Request};

/// Where each attached file of a message is for the agent, by its path here; or why it isn't.
pub(super) type Placed = HashMap<PathBuf, Result<String, String>>;

/// A message whose files are being copied to the machine its thread's project is on.
pub(super) struct Placing {
    text: String,
    /// The session was started for it.
    fresh: bool,
    /// The session carries on a conversation that was lost.
    missing: bool,
    placed: Placed,
    /// How many files it has.
    count: usize,
}

impl Service {
    /// `text` as `thread`'s agent is given it: its attached files listed with where they are,
    /// `placed` for a project on another machine, here otherwise.
    pub(super) fn for_agent(&self, text: &str, placed: Option<&Placed>) -> String {
        attached::for_agent(text, &self.paths.attached_dir(), |found| match placed {
            Some(placed) => placed.get(&found.path).cloned().unwrap_or_else(|| Err("it wasn't copied".into())),
            None => attached::here(found),
        })
    }

    /// For a project on another machine, copies the files `text` has attached there, and hands
    /// the agent the message once they are (`missing`: it carries on a lost conversation). Says
    /// whether it does: otherwise the message is for the caller to hand over now.
    pub(super) fn place_files(&mut self, thread: Id, text: &str, fresh: bool, missing: bool) -> bool {
        let files = attached::found_in(text, &self.paths.attached_dir());
        if files.is_empty() {
            return false;
        }
        let Some(project) = self.threads.get(&thread).and_then(|known| self.remote_project(known.project)) else { return false };
        let name = self.machine_name(project.machine);
        let link = match self.machine_refused(&name) {
            Some(reason) => Err(reason.to_owned()),
            None if !self.machine_connected(&name) => Err(format!("{name} isn't connected")),
            None => self.link(project.machine),
        };
        let mut placing = Placing { text: text.to_string(), fresh, missing, placed: Placed::new(), count: 0 };
        let mut asked = Vec::new();
        for file in files {
            if placing.placed.contains_key(&file.path) || asked.contains(&file.path) {
                continue;
            }
            placing.count += 1;
            let result = match (&link, std::fs::read(&file.path)) {
                (_, Err(_)) => Err("it was deleted from Kapelle's folder".to_owned()),
                (Err(why), _) => Err(format!("it couldn't be copied to {name}: {why}")),
                (Ok(link), Ok(bytes)) => {
                    let (call, outcome) = link.call(Request::PutFile { thread, name: file.name.clone(), data: bytes.into() });
                    self.ask_until(call, Asked::PutFile { thread, machine: name.clone(), path: file.path.clone() }, outcome, self.timings.ask_wait);
                    asked.push(file.path);
                    continue;
                }
            };
            placing.placed.insert(file.path, result);
        }
        self.live.entry(thread).or_default().placing = Some(placing);
        self.placing_done(thread);
        true
    }

    /// The machine named `machine` answered, or not, where it wrote the file attached to
    /// `thread`'s message that is at `path` here.
    pub(super) fn file_put(&mut self, thread: Id, machine: &str, path: &Path, outcome: Option<Outcome>) {
        let result = match outcome {
            Some(Outcome::Done(Reply::FilePath(there))) => Ok(there),
            Some(Outcome::Failed { message }) if super::secrets::unknown_request(&message) => {
                Err(format!("the Kapelle on {machine} is too old to take attached files; update it"))
            }
            Some(Outcome::Failed { message }) => Err(message),
            Some(other) => {
                log::warn!("{machine} answered an attached file with something else than its path: {other:?}");
                Err(format!("{machine} answered with something other than where it wrote it"))
            }
            None => Err(format!("it didn't reach {machine}")),
        };
        let Some(placing) = self.live.get_mut(&thread).and_then(|live| live.placing.as_mut()) else { return };
        placing.placed.insert(path.to_path_buf(), result);
        self.placing_done(thread);
    }

    /// Hands the agent `thread`'s message if all its files are answered for.
    fn placing_done(&mut self, thread: Id) {
        let Some(live) = self.live.get_mut(&thread) else { return };
        if live.placing.as_ref().is_none_or(|placing| placing.placed.len() < placing.count) {
            return;
        }
        let Some(placing) = live.placing.take() else { return };
        live.placed_files.extend(placing.placed.values().filter_map(|placed| placed.as_ref().ok().cloned()));
        // Stopped meanwhile.
        if !live.turn_running || live.session.is_none() {
            return;
        }
        if placing.missing {
            self.carry_on_missing_placed(thread, placing.text, Some(&placing.placed));
        } else {
            self.hand_over_placed(thread, &placing.text, placing.fresh, Some(&placing.placed));
        }
    }

    /// Whether `tool` with `input` is `thread`'s agent reading a file attached to one of its
    /// messages where it was copied, on the machine the project is on: never asked of the user.
    pub(super) fn reads_attached(&self, thread: Id, tool: &str, input: &Value) -> bool {
        tool.strip_prefix(TOOL_PREFIX) == Some("Read")
            && input["file_path"].as_str().is_some_and(|path| self.live.get(&thread).is_some_and(|live| live.placed_files.contains(path)))
    }

    /// The user stopped a thread whose message waits for its files to be copied: it is never
    /// handed over. Says whether it was waiting.
    pub(super) fn stop_placing(&mut self, thread: Id) -> bool {
        let Some(live) = self.live.get_mut(&thread) else { return false };
        if live.placing.take().is_none() {
            return false;
        }
        live.turn_running = false;
        true
    }
}
