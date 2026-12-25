//! Files attached to a message, put where the thread's agent can read them. In a project here
//! they already are; for a project on another machine each is copied there through the link
//! before the agent is handed the message, which then names the paths there. A file that can't
//! be copied is named as not available, with why, and the turn goes on.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::Service;
use super::machines::Asked;
use crate::agent::machine::TOOL_PREFIX;
use crate::attachments::attached;
use crate::model::Id;
use crate::machine::wire::{Outcome, Reply, Request};

/// Where each attached file of a message is for the agent, by its path here; or why it isn't.
pub(super) type Placed = HashMap<PathBuf, Result<String, String>>;

/// How fast a file is taken to go to another machine, at the slowest, beyond the usual wait for
/// an answer: about 1 Mbit/s. Files go one after another on the link.
const SLOWEST_BYTES_PER_SECOND: u64 = 100_000;

/// A message whose files are being copied to the machine its thread's project is on.
pub(super) struct Placing {
    /// Answers for the files of another message (stopped, or whose session ended) are not its.
    id: Id,
    text: String,
    /// The session was started for it.
    fresh: bool,
    /// The session carries on a conversation that was lost.
    missing: bool,
    placed: Placed,
    /// The files whose answer it waits for, by their paths here.
    waiting: HashSet<PathBuf>,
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
        // A folder here, whichever tools read it: they are where Kapelle keeps them.
        let project = self.threads.get(&thread).and_then(|known| self.machine_project(known.project)).filter(|project| project.is_remote(self.store.machine()));
        let Some(project) = project else { return false };
        let name = self.machine_name(project.machine);
        let link = match self.machine_refused(&name) {
            Some(reason) => Err(reason.to_owned()),
            None if !self.machine_connected(&name) => Err(format!("{name} isn't connected")),
            None => self.link(project.machine),
        };
        let mut placing = Placing { id: Id::new(), text: text.to_string(), fresh, missing, placed: Placed::new(), waiting: HashSet::new() };
        // Each is waited for longer than the one before it, which goes first.
        let mut sent: u64 = 0;
        for file in files {
            if placing.placed.contains_key(&file.path) || placing.waiting.contains(&file.path) {
                continue;
            }
            let result = match (&link, std::fs::read(&file.path)) {
                (_, Err(_)) => Err("it was deleted from Kapelle's folder".to_owned()),
                (Err(why), _) => Err(format!("it couldn't be copied to {name}: {why}")),
                (Ok(link), Ok(bytes)) => {
                    sent += bytes.len() as u64;
                    let wait = self.timings.ask_wait + Duration::from_secs(sent / SLOWEST_BYTES_PER_SECOND);
                    // Before it goes: it may arrive, and nobody hear of it.
                    self.mark_copied(thread, project.machine);
                    let (call, outcome) = link.call(Request::PutFile { thread, name: file.name.clone(), data: bytes.into() });
                    self.ask_until(call, Asked::PutFile { thread, placing: placing.id, machine: name.clone(), path: file.path.clone() }, outcome, wait);
                    placing.waiting.insert(file.path);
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
    /// `thread`'s message that is at `path` here, for the message's placing `id`.
    pub(super) fn file_put(&mut self, thread: Id, id: Id, machine: &str, path: &Path, outcome: Option<Outcome>) {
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
        let Some(placing) = self.live.get_mut(&thread).and_then(|live| live.placing.as_mut()).filter(|placing| placing.id == id) else { return };
        if placing.waiting.remove(path) {
            placing.placed.insert(path.to_path_buf(), result);
            self.placing_done(thread);
        }
    }

    /// Hands the agent `thread`'s message if all its files are answered for.
    fn placing_done(&mut self, thread: Id) {
        let Some(live) = self.live.get_mut(&thread) else { return };
        if live.placing.as_ref().is_none_or(|placing| !placing.waiting.is_empty()) {
            return;
        }
        let Some(placing) = live.placing.take() else { return };
        live.placed_files.extend(placing.placed.values().filter_map(|placed| placed.as_ref().ok().cloned()));
        // Its session ended meanwhile (a stop takes the placing away).
        if live.session.is_none() {
            return;
        }
        if placing.missing {
            self.carry_on_missing_placed(thread, placing.text, Some(&placing.placed));
        } else {
            self.hand_over_placed(thread, &placing.text, placing.fresh, Some(&placing.placed));
        }
    }

    /// Whether `tool` with `input` is `thread`'s agent reading a file attached to one of its
    /// messages where it was copied, on the machine the project is on, or, for a folder here,
    /// where Kapelle keeps it: never asked of the user.
    pub(super) fn reads_attached(&self, thread: Id, tool: &str, input: &Value) -> bool {
        tool.strip_prefix(TOOL_PREFIX) == Some("Read")
            && input["file_path"].as_str().is_some_and(|path| {
                let placed = self.live.get(&thread).is_some_and(|live| live.placed_files.contains(path));
                let here = self.threads.get(&thread).is_some_and(|known| self.remote_machine_of(known.project).is_none());
                placed || here && crate::files::is_within(&self.paths.attached_dir(), Path::new(path), true)
            })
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
