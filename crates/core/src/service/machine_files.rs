//! The reader on projects on other machines: the file is asked of the machine, as the window's
//! other questions are (given up after `Timings::ask_wait`), and shown as a file here would be. A
//! machine Kapelle has a link to that isn't connected is said to be so at once, rather than waited
//! for.

use std::path::{Path, PathBuf};

use crate::files;
use crate::model::Id;
use crate::protocol::{Event, FileBody, ImageBody};
use crate::machine::MAX_FRAME;
use crate::machine::link::LinkHandle;
use crate::machine::wire::{FileKind, Outcome, Reply, Request};

use super::Service;
use super::machines::Asked;

/// The most of an image asked of another machine: what a frame holds, with room to spare.
const MAX_IMAGE_ASKED: u64 = {
    let fits = MAX_FRAME as u64 - (1 << 20);
    if fits < files::MAX_IMAGE_BYTES { fits } else { files::MAX_IMAGE_BYTES }
};

/// The most of `path` the reader asks of another machine: as much as is shown here, up to what
/// a frame holds.
fn reader_asks(path: &Path) -> u64 {
    files::read_limit(path).min(MAX_IMAGE_ASKED)
}

impl Service {
    /// Reads `target`, as a chat wrote it, for the reader's `request`: in `folder` on the machine
    /// named `machine`, `~/` being its home there.
    pub(super) fn read_remote_file(&mut self, request: Id, machine: String, folder: PathBuf, target: &str) {
        let found = files::resolve_target(&folder, Path::new("~"), target);
        let link = match self.reader_link(&machine) {
            Ok(link) => link,
            Err(message) => return self.file_opened(request, &folder, found.path, found.line, FileBody::Unreadable { message }),
        };
        let (call, outcome) = link.call(Request::ReadFile { path: found.path.to_string_lossy().into_owned(), max: reader_asks(&found.path) });
        let asked = Asked::File { request, machine, folder, path: found.path, line: found.line };
        self.ask_until(call, asked, outcome, self.timings.ask_wait);
    }

    /// Reads an image an agent showed in `project`'s `thread`, `target` as its Markdown wrote it: in
    /// `folder` on the machine named `machine`.
    pub(super) fn read_remote_image(&mut self, project: Id, thread: Option<Id>, target: String, machine: String, folder: PathBuf) {
        let path = files::resolve_image(&folder, Path::new("~"), &target);
        let link = match self.reader_link(&machine) {
            Ok(link) => link,
            Err(message) => return self.emit(Event::ImageRead { project, thread, target, body: ImageBody::Unreadable { message } }),
        };
        let (call, outcome) = link.call(Request::ReadFile { path: path.to_string_lossy().into_owned(), max: MAX_IMAGE_ASKED });
        self.ask_until(call, Asked::Image { project, thread, target, machine }, outcome, self.timings.ask_wait);
    }

    /// The link to read through, or what the reader says instead: a refused machine's refusal, or
    /// that the machine is disconnected, where the window shows it so. A link on its first dial is
    /// waited for; with no link yet, one is started.
    pub(super) fn reader_link(&mut self, machine: &str) -> Result<LinkHandle, String> {
        if let Some(reason) = self.machine_refused(machine) {
            return Err(reason.to_owned());
        }
        if self.machine_lost(machine) {
            return Err(format!("{machine} is disconnected; its files can be read once it is back."));
        }
        self.link_named(machine)
    }

    /// The machine named `machine` answered the reader's `request` for `path`, a file in `folder`.
    pub(super) fn file_read(&mut self, request: Id, machine: &str, folder: &Path, path: PathBuf, line: Option<u32>, outcome: Option<Outcome>) {
        let (path, body) = match outcome {
            Some(Outcome::Done(Reply::File { path, kind, size, bytes })) => {
                let body = match kind {
                    // Its size alone came.
                    FileKind::File if size > reader_asks(Path::new(&path)) => FileBody::TooLarge { bytes: size },
                    FileKind::File => files::file_body(Path::new(&path), bytes.into(), size),
                    FileKind::Missing => FileBody::Missing,
                    FileKind::Folder => FileBody::Unreadable { message: files::IS_A_FOLDER.into() },
                    FileKind::Other => FileBody::Unreadable { message: files::NOT_A_FILE.into() },
                };
                (PathBuf::from(path), body)
            }
            Some(Outcome::Failed { message }) => (path, FileBody::Unreadable { message }),
            // The PC no longer has the answer: as if it hadn't come.
            None | Some(Outcome::Expired) => (path, FileBody::Unreadable { message: self.no_answer(machine, None) }),
            Some(other) => (path, FileBody::Unreadable { message: unexpected(machine, other) }),
        };
        self.file_opened(request, folder, path, line, body);
    }

    /// The machine named `machine` answered for the image `target` of `project`'s `thread`.
    pub(super) fn image_read(&mut self, project: Id, thread: Option<Id>, target: String, machine: &str, outcome: Option<Outcome>) {
        let body = match outcome {
            Some(Outcome::Done(Reply::File { path, kind, size, bytes })) => match kind {
                // Its size alone came.
                FileKind::File if size > MAX_IMAGE_ASKED => ImageBody::TooLarge { bytes: size },
                FileKind::File => files::image_body(Path::new(&path), &bytes, size),
                FileKind::Missing => ImageBody::Missing,
                FileKind::Folder | FileKind::Other => ImageBody::NotImage,
            },
            Some(Outcome::Failed { message }) => ImageBody::Unreadable { message },
            None | Some(Outcome::Expired) => ImageBody::Unreadable { message: self.no_answer(machine, None) },
            Some(other) => ImageBody::Unreadable { message: unexpected(machine, other) },
        };
        self.emit(Event::ImageRead { project, thread, target, body });
    }

    /// Tells the reader of `request` what `path`, a file in `folder`, holds.
    pub(super) fn file_opened(&self, request: Id, folder: &Path, path: PathBuf, line: Option<u32>, body: FileBody) {
        self.emit(Event::FileOpened {
            request,
            display: files::display_path(folder, &path),
            line,
            markdown: files::is_markdown(&path),
            body,
            path,
        });
    }
}

/// What the reader says of an answer that isn't a file.
fn unexpected(machine: &str, outcome: Outcome) -> String {
    log::warn!("{machine} answered a read with something else than was asked: {outcome:?}");
    format!("{machine} answered with something other than a file.")
}
