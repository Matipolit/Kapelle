//! A project's files and folders, for the window to name one in a message (`crate::listing`): walked
//! beside the service's own work here, asked of the machine for a folder on another one.

use std::path::PathBuf;

use super::machines::Asked;
use super::{Internal, Service, UNKNOWN_MACHINE_PROBLEM};
use crate::listing::{self, Listing};
use crate::machine::wire::{Outcome, Reply, Request};
use crate::model::Id;
use crate::protocol::Event;

impl Service {
    pub(super) fn list_files(&mut self, request: Id, project: Id, thread: Option<Id>) {
        let Some(folder) = self.folder(project, thread) else {
            return self.files_listed(request, Err("The project is gone.".into()));
        };
        if self.on_unknown_machine(project) {
            return self.files_listed(request, Err(UNKNOWN_MACHINE_PROBLEM.into()));
        }
        if let Some(machine) = self.remote_machine_of(project) {
            return self.list_remote_files(request, machine, folder);
        }
        let internal = self.internal.clone();
        crate::task::spawn_blocking(move || {
            let listed = listing::list(&folder).map_err(|err| format!("Kapelle couldn't read {}: {err}", folder.display()));
            let _ = internal.send(Internal::FilesListed { request, listed });
        });
    }

    fn list_remote_files(&mut self, request: Id, machine: String, folder: PathBuf) {
        let link = match self.reader_link(&machine) {
            Ok(link) => link,
            Err(message) => return self.files_listed(request, Err(message)),
        };
        let (call, outcome) = link.call(Request::ListFiles { dir: folder.to_string_lossy().into_owned() });
        self.ask_until(call, Asked::Files { request, machine }, outcome, self.timings.ask_wait);
    }

    /// The machine named `machine` answered the window's `request` for the files there.
    pub(super) fn remote_files_listed(&mut self, request: Id, machine: &str, outcome: Option<Outcome>) {
        let listed = match outcome {
            Some(Outcome::Done(Reply::Files { paths, more })) => Ok(Listing { paths, more }),
            // An older Kapelle there doesn't know the request.
            Some(Outcome::Failed { message }) => Err(message),
            None | Some(Outcome::Expired) => Err(self.no_answer(machine, None)),
            Some(other) => {
                log::warn!("{machine} answered a listing with something else than was asked: {other:?}");
                Err(format!("{machine} answered with something other than its files."))
            }
        };
        self.files_listed(request, listed);
    }

    pub(super) fn files_listed(&self, request: Id, listed: Result<Listing, String>) {
        self.emit(match listed {
            Ok(Listing { paths, more }) => Event::FilesListed { request, paths, more, problem: None },
            Err(problem) => Event::FilesListed { request, paths: Vec::new(), more: false, problem: Some(problem) },
        });
    }
}
