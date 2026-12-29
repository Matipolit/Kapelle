//! Importing T3 Code's chats. T3's database is read, and its chats made
//! into items, on a blocking worker; each chat is placed and written on the
//! service's thread, in one transaction, one chat after another.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use super::{Internal, Service};
use crate::model::{Id, Imported, Item, ModelChoice, PermissionMode, Project, Thread, TitleSource, Ts, next_project_color};
use crate::protocol::{Event, ImportFailure};
use crate::t3::{self, Attached, Chat, ChatInfo};

/// What imported threads name as where they came from.
const FROM: &str = "t3";

/// The model options Kapelle's agent takes; T3's others (`fastMode`) stay behind.
const OPTIONS: &[&str] = &["effort"];

/// A chat read and made into items.
pub(crate) struct Read {
    pub chat: Chat,
    pub items: Vec<Item>,
    /// What was copied for its attachments, removed if the chat isn't kept.
    pub copied: Vec<PathBuf>,
}

/// An import under way.
pub(crate) struct Importing {
    /// The chats still to read, in order.
    left: VecDeque<String>,
    /// The thread the chat being read becomes.
    thread: Id,
    total: usize,
    imported: usize,
    failed: Vec<ImportFailure>,
    /// Where the projects and scratch chats it makes go.
    profile: Option<Id>,
}

/// Where an imported chat goes.
struct Place {
    project: Project,
    /// The project is made for it, not stored yet.
    new: bool,
    /// The thread's own folder.
    folder: Option<PathBuf>,
}

impl Service {
    /// T3's chats, read in the background.
    pub(super) fn list_t3_chats(&self) {
        let (home, internal) = (self.t3_home.clone(), self.internal.clone());
        crate::task::spawn_blocking(move || {
            let _ = internal.send(Internal::T3Listed { result: t3::list(&home) });
        });
    }

    pub(super) fn t3_listed(&self, result: Result<Vec<ChatInfo>, String>) {
        match result {
            Ok(mut chats) => {
                let imported = self.imported_from_t3();
                for chat in &mut chats {
                    chat.imported = imported.contains(chat.id.as_str());
                }
                self.emit(Event::T3Chats { chats });
            }
            Err(message) => self.emit(Event::T3Unavailable { message }),
        }
    }

    /// The ids of the T3 chats there are threads of.
    fn imported_from_t3(&self) -> HashSet<&str> {
        self.threads
            .values()
            .filter_map(|thread| thread.imported.as_ref())
            .filter(|imported| imported.from == FROM)
            .map(|imported| imported.id.as_str())
            .collect()
    }

    /// Imports `chats` but those already imported (or named twice).
    pub(super) fn import_t3_chats(&mut self, chats: Vec<String>, profile: Option<Id>) {
        if self.importing.is_some() {
            return self.emit(Event::Problem { message: "An import is already running.".into() });
        }
        let mut seen: HashSet<String> = self.imported_from_t3().into_iter().map(str::to_string).collect();
        let left: VecDeque<String> = chats.into_iter().filter(|id| seen.insert(id.clone())).collect();
        self.importing = Some(Importing { total: left.len(), left, thread: Id::new(), imported: 0, failed: Vec::new(), profile });
        self.import_next();
    }

    /// Reads the next chat on a blocking worker, or ends the import.
    fn import_next(&mut self) {
        let Some(importing) = self.importing.as_mut() else { return };
        let Some(id) = importing.left.pop_front() else {
            let Importing { imported, failed, .. } = self.importing.take().expect("an import is under way");
            self.emit(Event::T3ImportDone { imported, failed });
            self.sidebar_dirty = true;
            return;
        };
        let thread = Id::new();
        importing.thread = thread;
        let (home, pasted_dir, imported_dir) = (self.t3_home.clone(), self.paths.pasted_dir(), self.paths.imported_dir());
        let internal = self.internal.clone();
        let read_id = id.clone();
        on_worker(
            move || read(&home, &read_id, thread, &pasted_dir, &imported_dir),
            move |result| {
                let _ = internal.send(Internal::T3Read { id, result });
            },
        );
    }

    /// A chat read: written, or failed; then the next.
    pub(super) fn t3_read(&mut self, id: String, result: Result<Box<Read>, String>) {
        let Some(thread) = self.importing.as_ref().map(|importing| importing.thread) else { return };
        let outcome = match result {
            Ok(read) => {
                let Read { chat, items, copied } = *read;
                let title = chat.info.title.clone();
                let written = self.write_imported(thread, chat, &items);
                if written.is_err() {
                    remove_copies(&copied);
                }
                written.map_err(|message| ImportFailure { title, message })
            }
            // Named by its id: its title couldn't be read.
            Err(message) => Err(ImportFailure { title: id, message }),
        };
        let importing = self.importing.as_mut().expect("an import is under way");
        match outcome {
            Ok(()) => importing.imported += 1,
            Err(failure) => importing.failed.push(failure),
        }
        let (done, total) = (importing.imported + importing.failed.len(), importing.total);
        self.emit(Event::T3ImportProgress { done, total });
        self.import_next();
    }

    /// Places the chat and writes it as `thread`, all or nothing: a project
    /// made for it is kept only if the thread is.
    fn write_imported(&mut self, thread: Id, chat: Chat, items: &[Item]) -> Result<(), String> {
        let now = self.clock.now();
        let Place { mut project, new, folder } = self.place(&chat.info, now);
        let profile = self.importing.as_ref().and_then(|importing| importing.profile);
        if new && !project.scratch {
            project.profile = profile;
        }
        let provider = chat.info.provider.clone();
        let model = match chat.model {
            Some(model) => ModelChoice {
                provider: provider.clone(),
                // A 1M context is part of the model's name in Kapelle, as
                // Claude Code names it.
                model: match chat.options.get("contextWindow").map(String::as_str) {
                    Some("1m") if !model.ends_with("[1m]") => format!("{model}[1m]"),
                    _ => model,
                },
                options: chat.options.into_iter().filter(|(key, _)| OPTIONS.contains(&key.as_str())).collect(),
            },
            // The default is of one agent; another's chat isn't given its model.
            None if self.config.default_model.provider == provider => self.config.default_model.clone(),
            None => ModelChoice { provider: provider.clone(), ..crate::config::Config::default().default_model },
        };
        let thread = Thread {
            id: thread,
            project: project.id,
            title: chat.info.title,
            title_source: if chat.title_renamed { TitleSource::Manual } else { TitleSource::Generated },
            provider,
            fork_session: chat.session.is_some(),
            session: chat.session,
            model,
            permission_mode: PermissionMode::FullAccess,
            created_at: chat.created_at,
            last_activity_at: chat.info.last_activity_at,
            settled_at: chat.settled_at,
            unsettled_at: chat.unsettled_at,
            context: None,
            folder,
            imported: Some(Imported { from: FROM.into(), id: chat.info.id }),
            profile: if project.scratch { profile } else { None },
            pc_jobs: Vec::new(),
            pc_calls: Vec::new(),
            held: false,
            review_edits: false,
            switched: Vec::new(),
            arrived: None,
            task: None,
        };
        let unsaved = |err: crate::store::StoreError| format!("Kapelle couldn't save it: {err}");
        if new {
            self.store.put_project(&project).map_err(unsaved)?;
        }
        if let Err(err) = self.store.import_thread(&thread, items) {
            if new {
                self.sink.check(self.store.delete_project(project.id));
            }
            return Err(unsaved(err));
        }
        if new {
            self.projects.push(project);
        }
        self.threads.insert(thread.id, thread);
        Ok(())
    }

    /// Where a chat goes: the project of this machine whose folder is the
    /// one it ran in; if that is gone, its T3 project's root, with no folder
    /// of its own. A scratch chat goes to Scratch, keeping its folder if it
    /// is still there, and so does one whose folder and project root are
    /// both gone (a project moved on disk), with no folder. A project is
    /// made if none is, but never for a folder that is gone.
    fn place(&self, info: &ChatInfo, now: Ts) -> Place {
        let there = info.folder.is_dir();
        let scratch = |folder| match self.projects.iter().find(|known| known.id == self.store.scratch()) {
            Some(scratch) => Place { project: scratch.clone(), new: false, folder },
            None => Place { project: self.scratch_project(now), new: true, folder },
        };
        if info.scratch {
            return scratch(there.then(|| info.folder.clone()));
        }
        let path = if there { &info.folder } else { &info.project_root };
        let resolved = resolve(path);
        let machine = self.store.machine();
        if let Some(known) = self.projects.iter().find(|known| known.machine == machine && !known.scratch && resolve(&known.path) == resolved) {
            return Place { project: known.clone(), new: false, folder: None };
        }
        if !path.is_dir() {
            return scratch(None);
        }
        let title = match info.project_title.trim() {
            "" => path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned()),
            title => title.to_string(),
        };
        let project = Project {
            id: Id::new(),
            machine,
            title,
            path: path.clone(),
            created_at: now,
            last_used_at: now,
            color: Some(next_project_color(&self.projects)),
            scratch: false,
            profile: None,
            screen: false,
        };
        Place { project, new: true, folder: None }
    }
}

/// Reads chat `id` and makes its items for `thread`, copying its
/// attachments: images where pasted ones are, other files to `imported_dir`.
fn read(home: &Path, id: &str, thread: Id, pasted_dir: &Path, imported_dir: &Path) -> Result<Box<Read>, String> {
    let chat = t3::read_chat(home, id)?;
    let source = home.join("userdata").join("attachments");
    let mut copied = Vec::new();
    let items = t3::items(&chat, thread, pasted_dir, &mut |attachment| {
        let attached = t3::copy_attachment(&source, pasted_dir, imported_dir, attachment);
        match &attached {
            Attached::Image(path) => copied.push(path.clone()),
            // In a folder made for it.
            Attached::File { path, .. } => copied.extend(path.parent().map(Path::to_path_buf)),
            Attached::Missing { .. } => {}
        }
        attached
    });
    Ok(Box::new(Read { chat, items, copied }))
}

/// Runs `work` on a blocking worker and gives `done` what it returns. A
/// panic there is a failure like any other, so an import goes on.
fn on_worker<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static, done: impl FnOnce(Result<T, String>) + Send + 'static) {
    let worker = crate::task::spawn_blocking(work);
    crate::task::spawn(async move {
        done(match worker.await {
            Ok(result) => result,
            Err(err) => Err(match err.try_into_panic() {
                Ok(panic) => {
                    let why = panic.downcast_ref::<&str>().map(|why| why.to_string()).or_else(|| panic.downcast_ref::<String>().cloned());
                    format!("Kapelle failed reading it: {}", why.as_deref().unwrap_or("it panicked"))
                }
                Err(err) => format!("Kapelle failed reading it: {err}"),
            }),
        });
    });
}

/// Removes what was copied for a chat that isn't kept.
fn remove_copies(copied: &[PathBuf]) {
    for path in copied {
        let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    }
}

/// `path` with its symlinks resolved; as it is if it doesn't exist.
fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panic_on_the_worker_is_a_failure() {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        on_worker(|| -> Result<(), String> { panic!("a row T3 never wrote") }, move |result| {
            let _ = sender.send(result);
        });
        let result = receiver.await.expect("an outcome, so the import goes on");
        let message = result.expect_err("a failure");
        assert!(message.contains("a row T3 never wrote"), "{message}");
    }
}
