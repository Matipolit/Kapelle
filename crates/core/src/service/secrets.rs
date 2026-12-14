//! Secrets an agent asks the user for with `request_secret`. The call is held, and the ask shown
//! above the composer, until the user gives the secret or refuses it, the call goes away, the
//! thread is stopped or deleted, or `Timings::secret_wait` passes. A given secret is written to a
//! private file in the runtime folder and the agent told its path; the value goes nowhere else,
//! and is dropped once written. A thread's files are deleted when it settles or is deleted, and
//! all of them when Kapelle quits.

use std::path::Path;

use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::Service;
use crate::model::{Id, ThreadState, thread_state};
use crate::protocol::{Event, SecretAsk};
use crate::secrets::{self, Secret};

/// What a call that waited too long is answered.
const NO_ANSWER: &str = "No answer yet; ask again when you need it.";

/// What a call is answered when there is nowhere to write a secret.
const NO_RUNTIME_DIR: &str =
    "Kapelle can't take a secret here: XDG_RUNTIME_DIR isn't set, so there is no folder in memory to put it in, and Kapelle never writes a secret to disk.";

/// A `request_secret` call waiting for the user.
pub(super) struct SecretWait {
    pub ask: SecretAsk,
    /// When it is answered that no answer came.
    until: Instant,
    reply: oneshot::Sender<Result<String, String>>,
}

impl Service {
    /// What `request_secret` does for `thread`: holds `reply` while the user is asked for the
    /// secret `input` names. Refused at once without its label or reason, or without a folder to
    /// write it in.
    pub(super) fn request_secret(&mut self, thread: Id, input: &Value, reply: oneshot::Sender<Result<String, String>>) {
        let text = |name: &str| input.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        let asked = match (text("label"), text("reason")) {
            (None, _) => Err("request_secret needs a label: what the secret is, in a few words (\"sudo password for alice\")."),
            (_, None) => Err("request_secret needs a reason: why you need the secret, in a sentence."),
            _ if self.secrets_dir.is_none() => Err(NO_RUNTIME_DIR),
            (Some(label), Some(reason)) => Ok((label, reason)),
        };
        let (label, reason) = match asked {
            Ok(asked) => asked,
            Err(message) => {
                let _ = reply.send(Err(message.into()));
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
        // A project on another machine is asked for its secrets here too, for now; that they are
        // written on that machine, where its agent's commands run, is still to come.
        self.live.entry(thread).or_default().secrets.push(SecretWait { ask, until, reply });
        self.secrets_changed(thread);
    }

    /// The user gives `thread`'s ask `ask` `value`: it is written to a file, whose path the agent
    /// is told. An ask that is gone takes nothing. The file is on this computer, for a project on
    /// another machine too, for now: writing it on that machine, over the link, is still to come.
    pub(super) fn give_secret(&mut self, thread: Id, ask: Id, value: Secret) {
        // There is no ask without the folder.
        let Some(dir) = self.secrets_dir.clone() else { return };
        let Some(wait) = self.take_secret(thread, ask) else { return };
        let written = if wait.reply.is_closed() { None } else { Some(secrets::write(&dir, &value)) };
        drop(value);
        match written {
            None => {}
            Some(Ok(path)) => {
                if wait.reply.send(Ok(given(&wait.ask.label, &path))).is_ok() {
                    self.secret_files.entry(thread).or_default().push(path);
                } else {
                    // No one to read it.
                    secrets::remove(&[path]);
                }
            }
            Some(Err(err)) => {
                log::warn!("couldn't write a secret in {}: {err}", dir.display());
                let _ = wait.reply.send(Err(format!("Kapelle couldn't write the secret to a file: {err}")));
            }
        }
        self.secrets_changed(thread);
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

    /// `thread` is settled or deleted: the files of the secrets it was given are deleted.
    pub(super) fn forget_secret_files(&mut self, thread: Id) {
        if let Some(paths) = self.secret_files.remove(&thread) {
            secrets::remove(&paths);
        }
    }

    /// The threads given secrets that have settled by themselves, left alone long enough, lose
    /// their files, as one settled by the user does.
    pub(super) fn forget_settled_secret_files(&mut self) {
        let (now, days) = (self.clock.now(), self.config.auto_settle_days);
        let settled: Vec<Id> = self
            .secret_files
            .keys()
            .copied()
            .filter(|thread| {
                let working = self.live.get(thread).is_some_and(|live| live.working());
                self.threads.get(thread).is_some_and(|known| thread_state(known, working, now, days) == ThreadState::Settled)
            })
            .collect();
        for thread in settled {
            self.forget_secret_files(thread);
        }
    }

    /// Kapelle is quitting: the asks are answered so, and every file of a given secret is deleted.
    pub(super) fn secrets_for_quitting(&mut self) {
        for wait in self.end_secrets(|_, _| true) {
            let _ = wait.reply.send(Err("Kapelle is quitting.".into()));
        }
        for (_, paths) in self.secret_files.drain() {
            secrets::remove(&paths);
        }
    }
}

/// What a call whose secret the user gave is answered: where it is, how to use it without
/// showing it, and not to.
fn given(label: &str, path: &Path) -> String {
    let path = path.display();
    format!(
        "The user gave {label}. It is in the file `{path}`, which only the user's account can read; Kapelle deletes it when this thread is settled or deleted, or when Kapelle quits.\n\
Use it without showing it: `sshpass -f {path} ssh …`; `SSH_ASKPASS` (with `SSH_ASKPASS_REQUIRE=force`), or `SUDO_ASKPASS` with `sudo -A`, set to a script that runs `cat {path}`; \
`sudo -S … < {path}`; or a script that reads the file.\n\
Never print, echo, log or copy the value: not in a command's output, a command line, another file or your reply."
    )
}
