//! Secrets that go along: with a thread to another computer, or with a project's folder to where its
//! agent's commands run from then on. Their values are read back from their files, here or on the
//! machine they are on, and written to new ones there; nothing else keeps them on the way. The agent
//! starts a new conversation then, and is told of the new files with the history it is given. One
//! that couldn't go along is named in the chat: the agent asks for it again.
//!
//! What may give a thread away may already have its agent print such a file (it needs "see and steer
//! threads"), so its values go to no one who couldn't have them.

use std::path::{Path, PathBuf};

use super::Service;
use super::machines::Asked;
use super::secrets::unknown_request;
use crate::access::host::ClientId;
use crate::machine::wire::{Outcome, Reply, Request};
use crate::model::{Id, ItemBody};
use crate::protocol::MovedSecret;
use crate::secrets::{self, Given, Secret};

/// Secrets being read back.
pub(super) struct ReadingBack {
    id: Id,
    /// How many of them a machine hasn't answered for.
    waiting: usize,
    got: Vec<MovedSecret>,
    then: Then,
}

/// What they are read back for.
pub(super) enum Then {
    /// `thread` goes to another computer, by `client`.
    Export { client: ClientId, thread: Id },
    /// The folder of the threads' project is elsewhere now.
    Place,
}

impl Service {
    /// Reads back the secrets given to `threads`, then does `then`: at once, unless some are on
    /// another machine.
    pub(super) fn read_back_secrets(&mut self, threads: &[Id], then: Then) {
        let mut back = ReadingBack { id: Id::new(), waiting: 0, got: Vec::new(), then };
        for &thread in threads {
            for given in self.secrets_given.get(&thread).cloned().unwrap_or_default() {
                let Given { label, path, machine } = given;
                let value = match machine {
                    None => std::fs::read_to_string(&path).ok().map(Secret),
                    Some(machine) => {
                        if self.ask_secret_back(back.id, thread, machine, &label, &path) {
                            back.waiting += 1;
                            continue;
                        }
                        None
                    }
                };
                back.got.push(MovedSecret { thread, label, value });
            }
        }
        if back.waiting == 0 {
            return self.secrets_are_back(back);
        }
        self.reading_back.push(back);
    }

    /// Asks `machine` for the secret in its file `path`, if it is connected now; whether it was.
    fn ask_secret_back(&mut self, back: Id, thread: Id, machine: Id, label: &str, path: &Path) -> bool {
        let name = self.machine_name(machine);
        let Some(link) = self.link_if_any(&name).filter(|_| self.machine_connected(&name)) else { return false };
        let (call, outcome) = link.call(Request::ReadSecret { thread, path: path.to_string_lossy().into_owned() });
        self.ask_until(call, Asked::SecretBack { back, thread, machine: name, label: label.to_owned() }, outcome, self.timings.ask_wait);
        true
    }

    /// A machine answered, or not, with `thread`'s secret `label`.
    pub(super) fn secret_back(&mut self, back: Id, thread: Id, label: String, outcome: Option<Outcome>) {
        let Some(at) = self.reading_back.iter().position(|reading| reading.id == back) else { return };
        let value = match outcome {
            Some(Outcome::Done(Reply::Secret(value))) => Some(value),
            _ => None,
        };
        let reading = &mut self.reading_back[at];
        reading.got.push(MovedSecret { thread, label, value });
        reading.waiting -= 1;
        if reading.waiting == 0 {
            let back = self.reading_back.remove(at);
            self.secrets_are_back(back);
        }
    }

    fn secrets_are_back(&mut self, back: ReadingBack) {
        match back.then {
            Then::Export { client, thread } => self.export_with(client, thread, back.got),
            Then::Place => {
                let mut threads: Vec<Id> = back.got.iter().map(|secret| secret.thread).collect();
                threads.dedup();
                // The files before, wherever they are.
                for thread in threads {
                    self.forget_secret_files(thread);
                }
                self.keep_moved_secrets(back.got);
            }
        }
    }

    /// Who carried a thread is gone, or gave it up: its secrets aren't wanted.
    pub(super) fn stop_reading_back(&mut self, gone: impl Fn(ClientId, Id) -> bool) {
        self.reading_back.retain(|back| !matches!(back.then, Then::Export { client, thread } if gone(client, thread)));
    }

    /// Writes `moved` where the commands of each one's thread run.
    pub(super) fn keep_moved_secrets(&mut self, moved: Vec<MovedSecret>) {
        for MovedSecret { thread, label, value } in moved {
            let Some(project) = self.threads.get(&thread).map(|known| known.project) else { continue };
            let Some(value) = value else {
                self.secret_left_behind(thread, &label, "it couldn't be read where it was");
                continue;
            };
            match self.machine_project(project).filter(|project| project.is_remote(self.store.machine())) {
                Some(project) => self.keep_moved_on(thread, project.machine, label, value),
                None => {
                    let written = self.secrets_dir.clone().ok_or("there is no folder in memory to put it in".to_owned());
                    match written.and_then(|dir| secrets::write(&secrets::thread_dir(&dir, thread), &value).map_err(|err| err.to_string())) {
                        Ok(path) => {
                            self.secret_files.entry(thread).or_default().push(path.clone());
                            self.note_given(thread, Given { label, path, machine: None });
                        }
                        Err(why) => self.secret_left_behind(thread, &label, &why),
                    }
                }
            }
        }
    }

    fn keep_moved_on(&mut self, thread: Id, machine: Id, label: String, value: Secret) {
        let name = self.machine_name(machine);
        match self.link(machine) {
            Ok(link) if self.machine_connected(&name) => {
                self.secrets_go_to(thread, machine);
                let (call, outcome) = link.call(Request::PutSecret { thread, value });
                self.ask_until(call, Asked::SecretMoved { thread, machine: name, label }, outcome, self.timings.ask_wait);
            }
            _ => self.secret_left_behind(thread, &label, &format!("{name} isn't connected")),
        }
    }

    /// The machine named `machine` answered, or not, where it wrote the secret `label` that came
    /// along with `thread`.
    pub(super) fn secret_moved(&mut self, thread: Id, machine: &str, label: String, outcome: Option<Outcome>) {
        let why = match outcome {
            Some(Outcome::Done(Reply::SecretPath(path))) => {
                let on = self.secrets_on_machines.get(&thread).copied();
                return self.note_given(thread, Given { label, path: PathBuf::from(path), machine: on });
            }
            Some(Outcome::Failed { message }) if unknown_request(&message) => format!("the Kapelle on {machine} is too old to take it"),
            Some(Outcome::Failed { message }) => message.trim_end_matches('.').to_owned(),
            _ => format!("it didn't reach {machine}"),
        };
        self.secret_left_behind(thread, &label, &why);
    }

    fn secret_left_behind(&mut self, thread: Id, label: &str, why: &str) {
        // A thread that arrived and wasn't touched since still is one after this.
        let arrived = self.threads.get(&thread).and_then(|known| known.task.as_ref()).map_or(thread, |link| link.parent);
        let untouched = self.as_it_arrived(arrived);
        if self.threads.contains_key(&thread) {
            self.append_note(thread, ItemBody::notice(format!("You gave this thread “{label}”, which didn't come along ({why}). Its agent has to ask for it again.")));
        }
        if untouched {
            self.keep_as_arrived(arrived);
        }
    }

    /// A secret given to `thread` is where `given` says: written down beside its files, for a
    /// Kapelle starting again to know of it.
    pub(super) fn note_given(&mut self, thread: Id, given: Given) {
        if !self.threads.contains_key(&thread) {
            return;
        }
        let all = self.secrets_given.entry(thread).or_default();
        all.push(given);
        if let Some(dir) = &self.secrets_dir
            && let Err(err) = secrets::note(dir, thread, all)
        {
            log::warn!("couldn't note where thread {thread}'s secrets are: {err}");
        }
    }

    /// What an agent new to `thread` is told of the secrets given in it.
    pub(super) fn told_of_secrets(&self, thread: Id) -> Option<String> {
        let given = self.secrets_given.get(&thread).filter(|given| !given.is_empty())?;
        let list: Vec<String> = given.iter().map(|given| format!("- {}: `{}`", given.label, given.path.display())).collect();
        Some(format!(
            "Secrets the user gave in this thread, each now in a file only the user's account can read (no longer where the history may say):\n{}\n\
Have programs read them from there, and never print, echo, log or copy a value.\n\n",
            list.join("\n")
        ))
    }
}
