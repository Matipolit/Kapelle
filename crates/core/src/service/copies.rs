//! The copies on other machines of files attached to messages (`machine_attached`), deleted there
//! once their thread is gone, or works elsewhere. The machine may be away then, for longer than
//! Kapelle runs: that a machine has some is marked on the disk before the first goes there
//! (`<data>/copied/<machine>/<thread>`, an empty file), and the mark goes when the machine says that
//! its copies have. A mark whose thread isn't here, or whose project isn't on that machine, is one
//! the machine still has to be told of: when the thread goes, and each time the machine connects.

use std::path::{Path, PathBuf};

use super::Service;
use super::machines::Asked;
use crate::machine::wire::{Outcome, Reply, Request};
use crate::model::Id;

/// The marks' folder in the data folder `data`.
fn marks(data: &Path) -> PathBuf {
    data.join("copied")
}

/// The names in `dir` that are ids.
fn ids_in(dir: &Path) -> Vec<Id> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect()
}

impl Service {
    /// Files of `thread` are about to go to `machine`.
    pub(super) fn mark_copied(&self, thread: Id, machine: Id) {
        let dir = marks(&self.paths.data_dir).join(machine.to_string());
        if let Err(err) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(thread.to_string()), "")) {
            log::warn!("couldn't mark that {} has copies of thread {thread}'s files: {err}", self.machine_name(machine));
        }
    }

    /// The threads whose copies `machine` has and shouldn't any more.
    fn copies_owed(&self, machine: Id) -> Vec<Id> {
        let works_there = |thread: &Id| {
            let project = self.threads.get(thread).map(|known| known.project);
            self.projects.iter().any(|known| Some(known.id) == project && known.machine == machine)
        };
        ids_in(&marks(&self.paths.data_dir).join(machine.to_string())).into_iter().filter(|thread| !works_there(thread)).collect()
    }

    /// Threads were deleted, or a project's folder is elsewhere now: the machines with copies of
    /// their files are told, connected to for that if need be.
    pub(super) fn drop_copies(&mut self) {
        for machine in ids_in(&marks(&self.paths.data_dir)) {
            let owed = self.copies_owed(machine);
            if owed.is_empty() || !self.config.machines.iter().any(|known| known.id == Some(machine)) {
                continue;
            }
            let name = self.machine_name(machine);
            match self.link(machine) {
                // It is told as it connects.
                Ok(_) if !self.machine_connected(&name) => {}
                Ok(_) => self.drop_copies_on(&name),
                Err(err) => log::info!("{name} keeps copies of files until it is connected to again: {err}"),
            }
        }
    }

    /// Tells the machine named `name`, which is connected, what it has to delete.
    pub(super) fn drop_copies_on(&mut self, name: &str) {
        let machine = self.config.machines.iter().find(|known| known.name == name).and_then(|known| known.id);
        let (Some(machine), Some(link)) = (machine, self.link_if_any(name)) else { return };
        for thread in self.copies_owed(machine) {
            let (call, outcome) = link.call(Request::DropFiles { thread });
            self.ask(call, Asked::DropFiles { thread, machine }, outcome);
        }
    }

    /// `machine` answered, or not, that its copies of `thread`'s files are gone. If not (it is older
    /// than this, or the connection was lost), it is told again when it next connects.
    pub(super) fn copies_dropped(&mut self, thread: Id, machine: Id, outcome: Option<Outcome>) {
        match outcome {
            Some(Outcome::Done(Reply::Done)) => {
                let mark = marks(&self.paths.data_dir).join(machine.to_string()).join(thread.to_string());
                if let Err(err) = std::fs::remove_file(&mark)
                    && err.kind() != std::io::ErrorKind::NotFound
                {
                    log::warn!("couldn't remove {}: {err}", mark.display());
                }
            }
            Some(other) => log::info!("{} keeps its copies of thread {thread}'s files: {other:?}", self.machine_name(machine)),
            None => {}
        }
    }

    /// The files attached to `thread`'s messages, kept here, go with it.
    pub(super) fn remove_attached(&self, thread: Id) {
        let attached = self.paths.attached_dir().join(thread.to_string());
        if let Err(err) = std::fs::remove_dir_all(&attached)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("couldn't delete {}: {err}", attached.display());
        }
    }
}
