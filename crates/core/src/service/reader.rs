//! The reader on this computer: a file of a thread's project, or an image an agent showed. Those
//! of projects on other machines are asked of the machine (`machine_files`).

use super::*;

impl Service {
    /// Whether `path` is a file or an image that went with a message: Kapelle keeps those on this
    /// computer, whichever the project's folder is on.
    pub(super) fn is_attachment(&self, path: &Path) -> bool {
        [self.paths.pasted_dir(), self.paths.attached_dir()].iter().any(|kept| files::is_within(kept, path, true))
    }

    /// Where a thread works: its own folder if it has one, else its
    /// project's. The scratch project's folder is known before it is made.
    pub(super) fn folder(&self, project: Id, thread: Option<Id>) -> Option<PathBuf> {
        if let Some(folder) = thread.and_then(|thread| self.threads.get(&thread)).and_then(|thread| thread.folder.clone()) {
            return Some(folder);
        }
        match self.projects.iter().find(|known| known.id == project) {
            Some(known) => Some(known.path.clone()),
            None if project == self.store.scratch() => Some(self.paths.scratch_dir()),
            None => None,
        }
    }

    /// Reads a file for the reader: the one `target` means in a project.
    /// Anew each time, as an agent may be changing it.
    pub(super) fn read_file(&mut self, request: Id, project: Id, thread: Option<Id>, target: &str) {
        let Some(folder) = self.folder(project, thread) else {
            return self.emit(Event::FileOpened {
                request,
                path: target.into(),
                display: target.into(),
                line: None,
                markdown: false,
                body: FileBody::Missing,
            });
        };
        let home = dirs::home_dir().unwrap_or_default();
        let kept = self.is_attachment(&files::resolve_target(&folder, &home, target).path);
        if !kept && self.on_unknown_machine(project) {
            let found = files::resolve_target(&folder, Path::new("~"), target);
            return self.file_opened(request, &folder, found.path, found.line, FileBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() });
        }
        if let Some(machine) = self.remote_machine_of(project).filter(|_| !kept) {
            return self.read_remote_file(request, machine, folder, target);
        }
        let found = files::resolve_target(&folder, &home, target);
        self.emit(Event::FileOpened {
            request,
            display: files::display_path(&folder, &found.path),
            line: found.line,
            markdown: files::is_markdown(&found.path),
            body: files::read(&found.path),
            path: found.path,
        });
    }

    /// Reads an image an agent showed: `target` as its Markdown wrote it.
    pub(super) fn read_image(&mut self, project: Id, thread: Option<Id>, target: String) {
        let home = dirs::home_dir().unwrap_or_default();
        let folder = self.folder(project, thread);
        let kept = folder.as_ref().map(|folder| files::resolve_image(folder, &home, &target)).filter(|path| self.is_attachment(path));
        if let Some(path) = kept {
            return self.emit(Event::ImageRead { project, thread, target, body: files::read_image(&path) });
        }
        let body = match (self.remote_machine_of(project), folder) {
            (Some(_), _) if self.on_unknown_machine(project) => ImageBody::Unreadable { message: UNKNOWN_MACHINE_PROBLEM.into() },
            (Some(machine), Some(folder)) => return self.read_remote_image(project, thread, target, machine, folder),
            (None, Some(folder)) => files::read_image(&files::resolve_image(&folder, &home, &target)),
            (_, None) => ImageBody::Missing,
        };
        self.emit(Event::ImageRead { project, thread, target, body });
    }
}
