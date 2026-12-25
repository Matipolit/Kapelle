//! Secrets an agent asks the user for with `request_secret`. The call is held, and the ask shown
//! above the composer, until the user gives the secret or refuses it, the call goes away, the
//! thread is stopped or deleted, or `Timings::secret_wait` passes. A given secret is written to a
//! private file in the runtime folder and the agent told its path; the value goes nowhere else,
//! and is dropped once written. A thread's files are deleted when it settles or is deleted, and
//! all of them when Kapelle quits. When Kapelle restarts itself (an update, Restart now) they stay:
//! the thread goes on after it, and its agent with the path it was told. A Kapelle starting takes
//! back the files of the threads not settled, and deletes the rest, a crash's leftovers included.
//!
//! For a project on another machine the file is written there, where the agent's commands run:
//! the value goes over the link once, on the connection there is, and the path the PC answers is
//! the one the agent is told. A connection that drops first fails the call; it is never sent
//! again. The PC deletes the thread's files when told to, and all of them when its service ends:
//! quitting tells it, and waits a moment for its answer if it is connected.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::Service;
use super::machines::Asked;
use crate::model::{Id, ThreadState, thread_state};
use crate::protocol::{Event, SecretAsk};
use crate::machine::wire::{Outcome, Reply, Request};
use crate::secrets::{self, Given, Secret};

/// What a call that waited too long is answered.
const NO_ANSWER: &str = "No answer yet; ask again when you need it.";

/// What a call is answered when there is nowhere to write a secret.
const NO_RUNTIME_DIR: &str =
    "Kapelle can't take a secret here: XDG_RUNTIME_DIR isn't set, so there is no folder in memory to put it in, and Kapelle never writes a secret to disk.";

/// How long quitting waits for the machines it told to delete their secrets' files to say they
/// did: they answer at once, unless the connection is about to drop.
const QUIT_DROP_WAIT: Duration = Duration::from_secs(2);

/// The most characters a secret's label, reason or hint may have: they are shown on its card and
/// in a notification. A longer one is refused, for the agent to say it shorter.
const MAX_SHOWN: usize = 200;

/// A `request_secret` call waiting for the user.
pub(super) struct SecretWait {
    pub ask: SecretAsk,
    /// When it is answered that no answer came.
    until: Instant,
    reply: oneshot::Sender<Result<String, String>>,
}

impl Service {
    /// What `request_secret` does for `thread`: holds `reply` while the user is asked for the
    /// secret `input` names. Refused at once without its label or reason, with one of them or the
    /// hint over `MAX_SHOWN` characters, or without a folder to write it in here, for a project
    /// here: one on another machine is written there.
    pub(super) fn request_secret(&mut self, thread: Id, input: &Value, reply: oneshot::Sender<Result<String, String>>) {
        let text = |name: &str| input.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        let too_long = ["label", "reason", "placeholder"].into_iter().find(|name| text(name).is_some_and(|text| text.chars().count() > MAX_SHOWN));
        let asked = match (text("label"), text("reason"), too_long) {
            (None, _, _) => Err("request_secret needs a label: what the secret is, in a few words (\"sudo password for alice\").".to_owned()),
            (_, None, _) => Err("request_secret needs a reason: why you need the secret, in a sentence.".to_owned()),
            (_, _, Some(name)) => Err(format!("request_secret's {name} is too long: the user reads it on a card, so keep it to {MAX_SHOWN} characters at most.")),
            _ if self.secrets_dir.is_none() && self.threads.get(&thread).is_none_or(|known| self.remote_machine_of(known.project).is_none()) => Err(NO_RUNTIME_DIR.to_owned()),
            (Some(label), Some(reason), None) => Ok((label, reason)),
        };
        let (label, reason) = match asked {
            Ok(asked) => asked,
            Err(message) => {
                let _ = reply.send(Err(message));
                return;
            }
        };
        if !self.threads.contains_key(&thread) {
            let _ = reply.send(Err("This thread is gone.".into()));
            return;
        }
        // The call went away while it came.
        if reply.is_closed() {
            return;
        }
        let ask = SecretAsk { id: Id::new(), label, reason, placeholder: text("placeholder") };
        let until = Instant::now() + self.timings.secret_wait;
        self.live.entry(thread).or_default().secrets.push(SecretWait { ask, until, reply });
        self.secrets_changed(thread);
    }

    /// The user gives `thread`'s ask `ask` `value`: it is written to a file, whose path the agent
    /// is told; for a project on another machine, on that machine. An ask that is gone, or whose
    /// call is, takes nothing.
    pub(super) fn give_secret(&mut self, thread: Id, ask: Id, value: Secret) {
        let Some(wait) = self.take_secret(thread, ask) else { return };
        if !wait.reply.is_closed() {
            match self.threads.get(&thread).and_then(|known| self.machine_project(known.project)).filter(|project| project.is_remote(self.store.machine())) {
                Some(project) => self.put_secret_on(thread, project.machine, wait, value),
                None => self.write_secret(thread, wait, value),
            }
        }
        self.secrets_changed(thread);
    }

    /// Writes the secret `wait` asked for here, and answers its call.
    fn write_secret(&mut self, thread: Id, wait: SecretWait, value: Secret) {
        let Some(dir) = self.secrets_dir.clone() else {
            let _ = wait.reply.send(Err(NO_RUNTIME_DIR.into()));
            return;
        };
        let written = secrets::write(&secrets::thread_dir(&dir, thread), &value);
        drop(value);
        match written {
            Ok(path) => {
                if wait.reply.send(Ok(given(&wait.ask.label, &path))).is_ok() {
                    self.secret_files.entry(thread).or_default().push(path.clone());
                    self.note_given(thread, Given { label: wait.ask.label, path, machine: None });
                } else {
                    // No one to read it.
                    secrets::remove(&[path]);
                }
            }
            Err(err) => {
                log::warn!("couldn't write a secret in {}: {err}", dir.display());
                let _ = wait.reply.send(Err(format!("Kapelle couldn't write the secret to a file: {err}")));
            }
        }
    }

    /// Sends the secret `wait` asked for to the machine with the id `machine`, where `thread`'s
    /// project is, if it is connected now: its call is answered when the machine has written it.
    fn put_secret_on(&mut self, thread: Id, machine: Id, wait: SecretWait, value: Secret) {
        let name = self.machine_name(machine);
        let link = match self.machine_refused(&name) {
            Some(reason) => Err(reason.to_owned()),
            None if !self.machine_connected(&name) => Err(format!("{name} isn't connected, so the secret wasn't sent there; ask for it again once it is back.")),
            None => self.link(machine),
        };
        let link = match link {
            Ok(link) => link,
            Err(message) => {
                let _ = wait.reply.send(Err(message));
                return;
            }
        };
        // Its files there go with the thread's, whatever the answer: the machine may have written
        // the file and lost the connection before it could say so.
        self.secrets_go_to(thread, machine);
        let (call, outcome) = link.call(Request::PutSecret { thread, value });
        let asked = Asked::Secret { thread, machine: name, label: wait.ask.label, reply: wait.reply };
        self.ask_until(call, asked, outcome, self.timings.ask_wait);
    }

    /// `thread`'s secrets are on `machine` from now on, whatever comes of the one about to go there.
    pub(super) fn secrets_go_to(&mut self, thread: Id, machine: Id) {
        self.secrets_on_machines.insert(thread, machine);
        if let Some(dir) = &self.secrets_dir
            && let Err(err) = secrets::mark_machine(dir, thread, machine)
        {
            log::warn!("couldn't mark that thread {thread}'s secrets are on {}: {err}", self.machine_name(machine));
        }
    }

    /// The machine named `machine` answered, or not, where it wrote the secret `label` given to
    /// `thread`'s agent, whose call waits on `reply`.
    pub(super) fn secret_put(&mut self, thread: Id, machine: &str, label: &str, reply: oneshot::Sender<Result<String, String>>, outcome: Option<Outcome>) {
        let answer = match outcome {
            // Deleted meanwhile: its files there were dropped after this one was written.
            _ if !self.threads.contains_key(&thread) => Err("The thread was deleted.".to_owned()),
            Some(Outcome::Done(Reply::SecretPath(path))) => {
                let on = self.secrets_on_machines.get(&thread).copied();
                self.note_given(thread, Given { label: label.to_owned(), path: path.clone().into(), machine: on });
                Ok(given(label, Path::new(&path)))
            }
            Some(Outcome::Failed { message }) if unknown_request(&message) => Err(too_old(machine)),
            Some(Outcome::Failed { message }) => Err(message),
            Some(other) => {
                log::warn!("{machine} answered a secret with something else than its path: {other:?}");
                Err(format!("{machine} answered with something other than where it wrote the secret."))
            }
            None => Err(format!("The secret didn't reach {machine}; ask for it again.")),
        };
        let _ = reply.send(answer);
    }

    /// The user won't give `thread`'s ask `ask`.
    pub(super) fn refuse_secret(&mut self, thread: Id, ask: Id) {
        let Some(wait) = self.take_secret(thread, ask) else { return };
        let _ = wait.reply.send(Ok(format!("The user refused to give {}.", wait.ask.label)));
        self.secrets_changed(thread);
    }

    /// `thread`'s ask `ask`, taken out of those waiting.
    fn take_secret(&mut self, thread: Id, ask: Id) -> Option<SecretWait> {
        let waits = &mut self.live.get_mut(&thread)?.secrets;
        let at = waits.iter().position(|wait| wait.ask.id == ask)?;
        Some(waits.remove(at))
    }

    /// When the first ask is answered that no answer came.
    pub(super) fn secret_deadline(&self) -> Option<Instant> {
        self.live.values().flat_map(|live| &live.secrets).map(|wait| wait.until).min()
    }

    /// The asks whose time is up at `now` are answered that no answer came, and go.
    pub(super) fn withdraw_late_secrets(&mut self, now: Instant) {
        for wait in self.end_secrets(|_, wait| wait.until <= now) {
            let _ = wait.reply.send(Ok(NO_ANSWER.into()));
        }
    }

    /// Some calls went away: the asks no one waits for any more go.
    pub(super) fn let_go_of_secrets(&mut self) {
        self.end_secrets(|_, wait| wait.reply.is_closed());
    }

    /// `thread`'s asks go unanswered, for `why`.
    pub(super) fn withdraw_secrets(&mut self, thread: Id, why: &str) {
        for wait in self.end_secrets(|of, _| of == thread) {
            let _ = wait.reply.send(Err(why.into()));
        }
    }

    /// Takes out the asks `which` picks, and tells the window of each thread whose asks changed.
    fn end_secrets(&mut self, which: impl Fn(Id, &SecretWait) -> bool) -> Vec<SecretWait> {
        let mut ended = Vec::new();
        let mut threads = Vec::new();
        for (thread, live) in &mut self.live {
            let before = ended.len();
            let mut at = 0;
            while at < live.secrets.len() {
                if which(*thread, &live.secrets[at]) {
                    ended.push(live.secrets.remove(at));
                } else {
                    at += 1;
                }
            }
            if ended.len() > before {
                threads.push(*thread);
            }
        }
        for thread in threads {
            self.secrets_changed(thread);
        }
        ended
    }

    /// `thread`'s asks changed: the window is told, and the sidebar shows whether it waits.
    fn secrets_changed(&mut self, thread: Id) {
        self.emit_secrets(thread);
        self.sidebar_dirty = true;
    }

    /// Tells the window the secrets `thread`'s agent waits on.
    pub(super) fn emit_secrets(&self, thread: Id) {
        let asks = self.live.get(&thread).map(|live| live.secrets.iter().map(|wait| wait.ask.clone()).collect()).unwrap_or_default();
        self.emit(Event::Secrets { thread, asks });
    }

    /// The label of the oldest secret `thread`'s agent waits on.
    pub(super) fn secret_asked(&self, thread: Id) -> Option<&str> {
        self.live.get(&thread)?.secrets.first().map(|wait| wait.ask.label.as_str())
    }

    /// `thread` is settled or deleted: the files of the secrets it was given are deleted, here or
    /// on its machine. That machine's answer isn't waited for: the request waits across lost
    /// connections, and the PC's service deletes them all at its end anyway.
    pub(super) fn forget_secret_files(&mut self, thread: Id) {
        self.secrets_given.remove(&thread);
        if let Some(paths) = self.secret_files.remove(&thread) {
            secrets::remove(&paths);
        }
        if let Some(dir) = &self.secrets_dir {
            secrets::remove_thread(dir, thread);
        }
        if let Some(machine) = self.secrets_on_machines.remove(&thread) {
            match self.link(machine) {
                Ok(link) => {
                    let _ = link.call(Request::DropSecrets { thread });
                }
                Err(err) => log::warn!("couldn't delete the secrets of thread {thread} on {}: {err}", self.machine_name(machine)),
            }
        }
    }

    /// Kapelle starts: the files of the secrets given to threads before are taken back, as are the
    /// machines their secrets are on, so that settling or deleting them deletes those. What
    /// belongs to a thread that is gone or settled is deleted, here and on its machine, and so is
    /// what belongs to no thread.
    pub(super) fn take_back_secret_files(&mut self) {
        let Some(dir) = self.secrets_dir.clone() else { return };
        for found in secrets::found(&dir) {
            let thread = found.thread;
            if !found.files.is_empty() {
                self.secret_files.insert(thread, found.files);
            }
            if let Some(machine) = found.machine {
                self.secrets_on_machines.insert(thread, machine);
            }
            if !found.given.is_empty() {
                self.secrets_given.insert(thread, found.given);
            }
            let holds_any = self.secret_files.contains_key(&thread) || self.secrets_on_machines.contains_key(&thread);
            if !self.threads.contains_key(&thread) || !holds_any {
                self.forget_secret_files(thread);
            }
        }
        self.forget_settled_secret_files();
    }

    /// The threads given secrets that have settled by themselves, left alone long enough, lose
    /// their files, as one settled by the user does. A parent works while its tasks do, as the
    /// sidebar shows it.
    pub(super) fn forget_settled_secret_files(&mut self) {
        let (now, days) = (self.clock.now(), self.config.auto_settle_days);
        let given: HashSet<Id> = self.secret_files.keys().chain(self.secrets_on_machines.keys()).copied().collect();
        if given.is_empty() {
            return;
        }
        let tasks = self.parents_by_tasks();
        let settled: Vec<Id> = given
            .into_iter()
            .filter(|thread| {
                let tasks_working = tasks.get(thread).is_some_and(|(working, _)| *working);
                let working = self.live.get(thread).is_some_and(|live| live.working()) || tasks_working;
                self.threads.get(thread).is_some_and(|known| thread_state(known, working, now, days) == ThreadState::Settled)
            })
            .collect();
        for thread in settled {
            self.forget_secret_files(thread);
        }
    }

    /// Kapelle is quitting: the asks are answered so, and every file of a given secret here is
    /// deleted. The machines with some are told to delete theirs, if their link is there to take
    /// it; the answers of those connected now are what `wait_for_drops` waits for. A machine that
    /// isn't connected keeps them until its service ends.
    ///
    /// With `restart`, Kapelle starts again at once: the asks are answered so, and the files stay,
    /// here and on the machines, for the Kapelle that starts to take back (`take_back_secret_files`).
    pub(super) fn secrets_for_quitting(&mut self, restart: bool) -> Vec<oneshot::Receiver<Outcome>> {
        let why = if restart { "Kapelle is restarting; ask again once it is back." } else { "Kapelle is quitting." };
        for wait in self.end_secrets(|_, _| true) {
            let _ = wait.reply.send(Err(why.into()));
        }
        if restart {
            return Vec::new();
        }
        for (_, paths) in self.secret_files.drain() {
            secrets::remove(&paths);
        }
        // With the threads' folders and marks, and whatever else was left there.
        if let Some(dir) = &self.secrets_dir {
            secrets::remove_all(dir);
        }
        let mut drops = Vec::new();
        let on_machines: Vec<(Id, Id)> = self.secrets_on_machines.drain().collect();
        for (thread, machine) in on_machines {
            let name = self.machine_name(machine);
            if let Some(link) = self.link_if_any(&name) {
                let (_, outcome) = link.call(Request::DropSecrets { thread });
                if self.machine_connected(&name) {
                    drops.push(outcome);
                }
            }
        }
        drops
    }
}

/// Waits for the machines' answers to `drops`, at most `QUIT_DROP_WAIT`: until then the links that
/// carry them are still there.
pub(super) async fn wait_for_drops(drops: Vec<oneshot::Receiver<Outcome>>) {
    let until = Instant::now() + QUIT_DROP_WAIT;
    for outcome in drops {
        let _ = tokio::time::timeout_at(until, outcome).await;
    }
}

/// What a call is answered when the Kapelle on the machine named `machine` doesn't know how to
/// take a secret.
pub(super) fn too_old(machine: &str) -> String {
    format!("The Kapelle on {machine} is too old to take a secret; update it.")
}

/// Whether a machine's failure says its service doesn't know the request, as one older than the
/// request answers it.
pub(super) fn unknown_request(message: &str) -> bool {
    message.ends_with("doesn't know this request; update it.")
}

/// What a call whose secret the user gave is answered: where it is, how to use it without
/// showing it, and not to.
fn given(label: &str, path: &Path) -> String {
    let path = path.display();
    format!(
        "The user gave {label}. It is in the file `{path}`, which only the user's account can read; Kapelle deletes it when this thread is settled or deleted, or when Kapelle quits (not when it restarts).\n\
Use it without showing it: `sshpass -f {path} ssh …`; `SSH_ASKPASS` (with `SSH_ASKPASS_REQUIRE=force`), or `SUDO_ASKPASS` with `sudo -A`, set to a script that runs `cat {path}`; \
`sudo -S … < {path}`; or a script that reads the file.\n\
Never print, echo, log or copy the value: not in a command's output, a command line, another file or your reply."
    )
}
