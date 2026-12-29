//! Changing where a project runs: its folder put elsewhere, and its threads given to another
//! computer, or taken from one. Who asks (the window, `window::moving`) holds a connection to both
//! and carries each part from one to the other; the two services don't speak.
//!
//! A thread goes with its tasks, as one: in parts (`ThreadPart`), kept aside where they arrive
//! until the last, and then written in one transaction. Only once that is answered is it removed
//! where it was (`ThreadMoved`), so a move cut anywhere leaves it on one side, or for the moment
//! until it is moved again on both, never on neither. What it was given in the meantime can't be
//! lost: from its first part on it takes nothing (`unless_moving`), and it is removed only as it
//! was when it was given.
//!
//! Whether it is still that is told by a digest of all that is in it and its tasks (`digest`), not
//! by a time: a task's news doesn't change its parent's, and a clock can be put back. A thread that
//! arrived keeps the digest it was given with and its own (`Thread::arrived`), so that one given
//! again is known: as it was, it is here already; gone on there and not here, it takes the place of
//! the copy here, if all that is in that is in it too (it may come from a third computer, older);
//! else nobody but the user can say which it is.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use super::machines::Asked;
use super::Service;
use super::secrets_moved::Then;
use crate::access::host::ClientId;
use crate::access::pairing::host_name;
use crate::attachments::moved::{self, Source};
use crate::files::{base64, base64_decode};
use crate::machine::wire::{Outcome, Reply, Request};
use crate::model::{Arrived, Id, Item, ItemBody, QueuedMessage, TaskEnd, Thread};
use crate::protocol::{Command, Event, MovedFile, MovedFolders, MovedKind, MovedSecret, ThreadPart};

/// How much of a thread goes in one part: a part ends with what passes it.
const PART_BYTES: usize = 4 << 20;
/// How much of a file goes in one piece, before base64.
const PIECE_BYTES: usize = 3 << 20;

/// How many of a replaced thread's last rows those who have it open are sent.
const SHOWN_AGAIN: usize = 150;

#[derive(Default)]
pub(super) struct Moving {
    /// By the thread asked for; its tasks go with it.
    leaving: HashMap<Id, Leaving>,
    /// Asked for while a title was being written for it: given once it is.
    waiting: HashMap<Id, ClientId>,
    arriving: HashMap<Id, Arriving>,
}

/// A thread being given to another computer.
struct Leaving {
    /// Who carries it.
    client: ClientId,
    /// It and its tasks.
    threads: HashSet<Id>,
    /// The number of the next part, and what is left for it and those after.
    next: u32,
    items: VecDeque<Item>,
    files: VecDeque<Source>,
    /// How much of the first of `files` has gone.
    read: u64,
}

/// A thread being taken from another computer.
struct Arriving {
    client: ClientId,
    project: Id,
    /// The number of the part that comes next.
    next: u32,
    /// As its first part said.
    digest: String,
    threads: Vec<Thread>,
    folders: MovedFolders,
    items: Vec<Item>,
    queue: Vec<QueuedMessage>,
    files: HashSet<(MovedKind, String, String)>,
    secrets: Vec<MovedSecret>,
    /// Its files are kept here until it is whole.
    aside: PathBuf,
}

impl Drop for Arriving {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.aside);
    }
}

/// Whether `command` changes its thread, which one on its way elsewhere doesn't take.
fn changes(command: &Command) -> bool {
    matches!(
        command,
        Command::Send { .. }
            | Command::SendQueuedNow { .. }
            | Command::RemoveQueued { .. }
            | Command::SetThreadOptions { .. }
            | Command::SetReviewEdits { .. }
            | Command::RenameThread { .. }
            | Command::RegenerateTitle { .. }
            | Command::Settle { .. }
            | Command::Unsettle { .. }
            | Command::DeleteThread { .. }
    )
}

const ON_ITS_WAY: &str = "This thread is moving to another computer.";

// ---- The folder

impl Service {
    /// Whether anything goes on in `thread`: its agent works or waits, or a job of it runs.
    fn thread_busy(&self, thread: Id) -> bool {
        self.live.get(&thread).is_some_and(|live| live.working()) || self.threads.get(&thread).is_some_and(|known| !known.pc_jobs.is_empty())
    }

    pub(super) fn set_project_place(&mut self, client: ClientId, id: Id, machine: Option<String>, path: PathBuf) {
        if let Err(problem) = self.can_place(id) {
            return self.placed(client, id, Err(problem));
        }
        let Some(machine) = machine else {
            let here = self.store.machine();
            let result = if path.is_dir() { self.place_project(id, here, path) } else { Err(format!("{} isn't a folder.", path.display())) };
            return self.placed(client, id, result);
        };
        // Refused, it would never be asked.
        let refused = self.machine_refused(&machine).map(str::to_owned);
        let link = match refused.map_or_else(|| self.link_named(&machine), Err) {
            Ok(link) => link,
            Err(problem) => return self.placed(client, id, Err(problem)),
        };
        let (call, outcome) = link.call(Request::ListDir { path: path.to_string_lossy().into_owned() });
        self.ask_until(call, Asked::Place { machine, project: id, client }, outcome, self.timings.ask_wait);
    }

    /// The machine named `machine` said whether the folder is there.
    pub(super) fn place_answered(&mut self, client: ClientId, project: Id, machine: &str, outcome: Option<Outcome>) {
        let result = match outcome {
            Some(Outcome::Done(Reply::Dir { path, .. })) => match self.config.machines.iter().find(|known| known.name == machine).and_then(|known| known.id) {
                // Something may have begun meanwhile.
                Some(id) => self.can_place(project).and_then(|()| self.place_project(project, id, path.into())),
                None => Err(format!("{machine} hadn't said which computer it is yet. Try again.")),
            },
            Some(Outcome::Failed { message }) => Err(message),
            _ => Err(format!("{machine} answered with something else than was asked.")),
        };
        self.placed(client, project, result);
    }

    pub(super) fn placed(&mut self, client: ClientId, project: Id, result: Result<(), String>) {
        if result.is_ok() {
            // Before the answer: whoever reads it finds the project where it is now.
            self.emit_sidebar();
        }
        self.sink.emit_to(client, Event::ProjectPlaced { project, problem: result.err() });
    }

    /// Why the project's folder can't be changed now, if so.
    fn can_place(&self, id: Id) -> Result<(), String> {
        let Some(project) = self.projects.iter().find(|project| project.id == id && !project.scratch) else {
            return Err("This project isn't in Kapelle any more.".into());
        };
        let mut threads = self.threads.values().filter(|thread| thread.project == id);
        if threads.any(|thread| self.thread_busy(thread.id) || self.is_leaving(thread.id)) {
            return Err(format!("Threads of {} are working: stop them, or wait until they finish.", project.title));
        }
        Ok(())
    }

    /// The project's folder is `path` on `machine` from now on. No conversation goes on in another
    /// folder than it began in: each thread's next message starts one, given the thread's history.
    fn place_project(&mut self, id: Id, machine: Id, path: PathBuf) -> Result<(), String> {
        if let Some(other) = self.projects.iter().find(|project| project.id != id && project.machine == machine && project.path == path) {
            return Err(format!("{} is a project already: {}.", path.display(), other.title));
        }
        let Some(project) = self.projects.iter_mut().find(|project| project.id == id) else { return Ok(()) };
        if project.machine == machine && project.path == path {
            return Ok(());
        }
        let other_machine = project.machine != machine;
        (project.machine, project.path) = (machine, path);
        let through_machine = project.through_machine(self.store.machine());
        self.sink.check(self.store.put_project(project));
        let threads: Vec<Id> = self.threads.values().filter(|thread| thread.project == id).map(|thread| thread.id).collect();
        if other_machine {
            self.read_back_secrets(&threads, Then::Place);
        }
        for thread in threads {
            // An idle process still there works in the folder before.
            self.drop_mcp_token(thread);
            self.forget_jobs_of(thread);
            if let Some(live) = self.live.get_mut(&thread) {
                live.session = None;
                live.unanswered = None;
                live.placed_files.clear();
                self.emit_background(thread);
            }
            self.change_thread(thread, |known| {
                forget_sessions(known);
                known.pc_calls.clear();
                known.folder = None;
            });
        }
        if !through_machine {
            self.remove_stand_in(id);
        }
        self.drop_copies();
        // The commands of the folder before.
        for provider in self.commands.remove(&id).unwrap_or_default().into_keys() {
            self.list_commands(id, Some(provider));
        }
        self.sidebar_dirty = true;
        self.emit_machines();
        Ok(())
    }
}

/// None of the conversations `thread`'s agents had can be carried on from here.
fn forget_sessions(thread: &mut Thread) {
    (thread.session, thread.fork_session) = (None, false);
    for switch in &mut thread.switched {
        (switch.session, switch.fork_session) = (None, false);
    }
}

/// What tells whether `threads` (a thread and its tasks) and what is in them are as they were: not
/// their sessions, nor what Kapelle changes by itself as it starts (a queued message held).
fn digest(threads: &[Thread], items: &[Item], queue: &[QueuedMessage]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut add = |value: serde_json::Result<Vec<u8>>| {
        let bytes = value.unwrap_or_default();
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(&bytes);
    };
    for thread in threads {
        let of = (&thread.id, &thread.title, &thread.model, thread.permission_mode, thread.review_edits, thread.last_activity_at, thread.settled_at, thread.unsettled_at);
        add(serde_json::to_vec(&of));
    }
    items.iter().for_each(|item| add(serde_json::to_vec(item)));
    queue.iter().for_each(|message| add(serde_json::to_vec(&(&message.id, &message.thread, &message.text))));
    crate::access::hex(&hash.finalize())
}

/// A thread with its tasks, and all that is in them, each in order.
struct Family {
    threads: Vec<Thread>,
    items: Vec<Item>,
    queue: Vec<QueuedMessage>,
}

impl Family {
    fn digest(&self) -> String {
        digest(&self.threads, &self.items, &self.queue)
    }
}

// ---- A thread that leaves

impl Service {
    /// `id` and its tasks, oldest first.
    fn with_tasks(&self, id: Id) -> Vec<Id> {
        let mut tasks: Vec<&Thread> = self.threads.values().filter(|known| known.task.as_ref().is_some_and(|link| link.parent == id)).collect();
        tasks.sort_by_key(|task| (task.created_at, task.id));
        std::iter::once(id).chain(tasks.into_iter().map(|task| task.id)).collect()
    }

    fn family(&mut self, id: Id) -> Result<Family, String> {
        self.persist();
        let threads: Vec<Thread> = self.with_tasks(id).iter().filter_map(|thread| self.threads.get(thread)).cloned().collect();
        let title = threads.first().map(|thread| thread.title.clone()).unwrap_or_default();
        let unread = |err: crate::store::StoreError| format!("Kapelle couldn't read “{title}”: {err}");
        let (mut items, mut queue) = (Vec::new(), Vec::new());
        for thread in &threads {
            items.extend(self.store.items(thread.id).map_err(unread)?);
            queue.extend(self.store.queue(thread.id).map_err(unread)?);
        }
        Ok(Family { threads, items, queue })
    }

    fn is_leaving(&self, thread: Id) -> bool {
        self.moving.leaving.values().any(|leaving| leaving.threads.contains(&thread))
    }

    /// `command`, unless it would change a thread on its way to another computer: then who sent it
    /// is told, and a message is handed back.
    pub(super) fn unless_moving(&mut self, client: ClientId, command: Command) -> Option<Command> {
        if self.moving.leaving.is_empty() || !changes(&command) || !command.thread().is_some_and(|thread| self.is_leaving(thread)) {
            return Some(command);
        }
        let message = ON_ITS_WAY.to_string();
        self.sink.emit_to(client, match command {
            Command::Send { thread, text, images, files, .. } => Event::SendFailed { thread, text, message, images, files },
            _ => Event::Problem { message },
        });
        None
    }

    pub(super) fn export_thread(&mut self, client: ClientId, thread: Id, part: u32) {
        // Its title would come here, where it isn't any more.
        if part == 0 && self.with_tasks(thread).iter().any(|thread| self.titling.contains_key(thread)) {
            self.moving.waiting.insert(thread, client);
            return;
        }
        // Once the secrets it was given are read back (`export_with`).
        if part == 0 {
            return self.read_back_secrets(&self.with_tasks(thread), Then::Export { client, thread });
        }
        let made = self.next_part(client, thread, part);
        self.exported(client, thread, made);
    }

    /// Gives the first part of `thread`, with its `secrets`.
    pub(super) fn export_with(&mut self, client: ClientId, thread: Id, secrets: Vec<MovedSecret>) {
        let made = self.begin_leaving(client, thread).map(|part| ThreadPart { secrets, ..part });
        self.exported(client, thread, made);
    }

    fn exported(&mut self, client: ClientId, thread: Id, made: Result<ThreadPart, String>) {
        let (part, problem) = match made {
            Ok(part) => (Some(Box::new(part)), None),
            Err(problem) => {
                self.moving.leaving.remove(&thread);
                (None, Some(problem))
            }
        };
        self.sink.emit_to(client, Event::ThreadExported { thread, part, problem });
    }

    /// A title was written for `titled`: the thread that waited to be given for that is.
    pub(super) fn export_waiting(&mut self, titled: Id) {
        let of = self.threads.get(&titled).and_then(|known| known.task.as_ref()).map_or(titled, |link| link.parent);
        if let Some(client) = self.moving.waiting.remove(&of) {
            self.export_thread(client, of, 0);
        }
    }

    /// The first part of `thread`: from here on it takes nothing.
    fn begin_leaving(&mut self, client: ClientId, id: Id) -> Result<ThreadPart, String> {
        self.moving.leaving.remove(&id);
        let gone = || "This thread is gone.".to_string();
        let thread = self.threads.get(&id).ok_or_else(gone)?.clone();
        if thread.task.is_some() {
            return Err("A task goes with the thread it is of.".into());
        }
        if self.projects.iter().any(|project| project.id == thread.project && project.scratch) {
            return Err("A scratch chat stays where its folder is.".into());
        }
        if self.with_tasks(id).iter().any(|thread| self.thread_busy(*thread)) {
            return Err(format!("“{}” is working: stop it, or wait until it finishes.", thread.title));
        }
        let family = self.family(id)?;
        let digest = family.digest();
        let Family { threads, items, queue } = family;
        let mut files: VecDeque<Source> = VecDeque::new();
        let texts = items.iter().filter_map(|item| match &item.body {
            ItemBody::UserMessage { text } => Some(text),
            _ => None,
        });
        for file in texts.chain(queue.iter().map(|message| &message.text)).flat_map(|text| moved::files_of(text, &self.paths)) {
            // One gone from the disk is as gone there.
            if file.path.is_file() && !files.contains(&file) {
                files.push_back(file);
            }
        }
        let leaving = Leaving { client, threads: threads.iter().map(|thread| thread.id).collect(), next: 0, items: items.into(), files, read: 0 };
        self.moving.leaving.insert(id, leaving);
        let first = self.next_part(client, id, 0)?;
        Ok(ThreadPart { threads, digest, queue, folders: Some(moved::folders(&self.paths)), ..first })
    }

    fn next_part(&mut self, client: ClientId, thread: Id, part: u32) -> Result<ThreadPart, String> {
        let leaving = self.moving.leaving.get_mut(&thread).filter(|leaving| leaving.client == client && leaving.next == part);
        let leaving = leaving.ok_or("The move was interrupted; move it again.")?;
        leaving.next += 1;
        let mut made = ThreadPart { part, ..ThreadPart::default() };
        let mut size = 0;
        while size < PART_BYTES
            && let Some(item) = leaving.items.pop_front()
        {
            size += serde_json::to_vec(&item).map_or(0, |json| json.len());
            made.items.push(item);
        }
        while size < PART_BYTES
            && let Some(file) = leaving.files.front()
        {
            let (data, whole) = piece(file, leaving.read).map_err(|err| format!("Kapelle couldn't read {}: {err}", file.path.display()))?;
            made.files.push(MovedFile { kind: file.kind, folder: file.folder.clone(), name: file.name.clone(), data: base64(&data) });
            size += data.len() / 3 * 4;
            leaving.read += data.len() as u64;
            if whole {
                leaving.files.pop_front();
                leaving.read = 0;
            }
        }
        made.last = leaving.items.is_empty() && leaving.files.is_empty();
        Ok(made)
    }

    /// `thread` is on another computer, as it was when `given` was its digest.
    pub(super) fn thread_moved(&mut self, thread: Id, given: &str) {
        self.moving.leaving.remove(&thread);
        let Some(title) = self.threads.get(&thread).map(|known| known.title.clone()) else { return };
        let busy = self.with_tasks(thread).iter().any(|thread| self.thread_busy(*thread));
        let same = !busy && self.family(thread).is_ok_and(|family| family.digest() == given);
        if !same {
            return self.emit(Event::Problem { message: format!("“{title}” went on here since it was moved, so it is on both computers now. Move it again.") });
        }
        self.delete_thread(thread);
    }

    pub(super) fn keep_thread(&mut self, thread: Id) {
        self.moving.waiting.remove(&thread);
        self.moving.leaving.remove(&thread);
        self.stop_reading_back(|_, of| of == thread);
    }

    pub(super) fn project_moved(&mut self, project: Id) {
        let scratch = self.projects.iter().any(|known| known.id == project && known.scratch);
        if !scratch && !self.threads.values().any(|thread| thread.project == project) {
            self.remove_project(project);
        }
    }

    /// Who carried threads is gone: those it was given stay, and those it hadn't given whole go.
    pub(super) fn mover_gone(&mut self, client: ClientId) {
        self.moving.leaving.retain(|_, leaving| leaving.client != client);
        self.moving.waiting.retain(|_, waiting| *waiting != client);
        self.stop_reading_back(|by, _| by == client);
        self.moving.arriving.retain(|_, arriving| arriving.client != client);
    }
}

/// What comes of `file` from `from` on, and whether that is its end.
fn piece(file: &Source, from: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut read = std::fs::File::open(&file.path)?;
    read.seek(SeekFrom::Start(from))?;
    let mut data = Vec::new();
    // One more than goes, to know whether there is more.
    read.take(PIECE_BYTES as u64 + 1).read_to_end(&mut data)?;
    let whole = data.len() <= PIECE_BYTES;
    data.truncate(PIECE_BYTES);
    Ok((data, whole))
}

// ---- A thread that arrives

fn went_on_on_both(title: &str) -> String {
    format!("“{title}” is on {} already, and went on on both computers. Delete it on one of them, then move again.", host_name())
}

/// What a computer has of a thread it is given.
#[derive(Debug, PartialEq)]
enum Has {
    Nothing,
    /// The thread as it is given.
    It,
    /// It as it was given before, and not touched since: these, its tasks among them.
    Older(Vec<Id>),
}

impl Service {
    fn arriving_dir(&self) -> PathBuf {
        self.paths.data_dir.join("arriving")
    }

    /// What a Kapelle that ended during a move left aside.
    pub(super) fn forget_arriving(&self) {
        let _ = std::fs::remove_dir_all(self.arriving_dir());
    }

    pub(super) fn import_part(&mut self, client: ClientId, project: Id, thread: Id, part: ThreadPart) {
        let number = part.part;
        let taken = self.take_part(client, project, thread, part);
        if taken.is_err() {
            self.moving.arriving.remove(&thread);
        }
        if taken == Ok(true) {
            // Before the answer: whoever reads it finds the thread here.
            self.emit_sidebar();
        }
        self.sink.emit_to(client, Event::ThreadImported { thread, part: number, done: taken == Ok(true), problem: taken.err() });
    }

    /// Whether the thread is here now, whole.
    fn take_part(&mut self, client: ClientId, project: Id, thread: Id, part: ThreadPart) -> Result<bool, String> {
        if part.part == 0 {
            self.moving.arriving.remove(&thread);
            if !self.projects.iter().any(|known| known.id == project && !known.scratch) {
                return Err(format!("The project isn't on {} any more.", host_name()));
            }
            if self.has_already(thread, &part.threads, &part.digest)? == Has::It {
                return Ok(true);
            }
            let aside = self.arriving_dir().join(thread.to_string());
            let folders = part.folders.clone().unwrap_or_default();
            let arriving = Arriving { client, project, next: 0, digest: part.digest.clone(), threads: Vec::new(), folders, items: Vec::new(), queue: Vec::new(), files: HashSet::new(), secrets: part.secrets, aside };
            self.moving.arriving.insert(thread, arriving);
        }
        let arriving = self.moving.arriving.get_mut(&thread).filter(|arriving| arriving.client == client && arriving.project == project && arriving.next == part.part);
        let arriving = arriving.ok_or("The move was interrupted; move it again.")?;
        arriving.next += 1;
        // Whose they are was looked at with the first.
        if part.part > 0 && !(part.threads.is_empty() && part.queue.is_empty()) {
            return Err("Only the first part of a thread names it.".into());
        }
        arriving.threads.extend(part.threads);
        arriving.items.extend(part.items);
        arriving.queue.extend(part.queue);
        for file in part.files {
            let root = arriving.aside.join(kind_folder(file.kind));
            let path = moved::place_in(&root, file.kind, &file.folder, &file.name).ok_or("A file of the thread has a name Kapelle doesn't take.")?;
            let data = base64_decode(&file.data).ok_or_else(|| format!("{} didn't arrive whole.", file.name))?;
            let kept = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::File::options().create(true).append(true).open(&path)).and_then(|mut to| to.write_all(&data));
            kept.map_err(|err| format!("{} couldn't keep {}: {err}", host_name(), file.name))?;
            arriving.files.insert((file.kind, file.folder, file.name));
        }
        if !part.last {
            return Ok(false);
        }
        let arriving = self.moving.arriving.remove(&thread).expect("found above");
        self.keep_arrived(arriving).map(|()| true)
    }

    /// What of `thread`, given with its tasks (`given`) and `digest`, is here already. `Err`: it
    /// went on here too, or what is here isn't it.
    fn has_already(&mut self, thread: Id, given: &[Thread], digest: &str) -> Result<Has, String> {
        let first = given.first().filter(|first| first.id == thread && first.task.is_none()).ok_or("The first part of a thread names it.")?;
        if given[1..].iter().any(|task| task.task.as_ref().is_none_or(|link| link.parent != thread)) {
            return Err("A thread comes with its own tasks only.".into());
        }
        let here: HashSet<Id> = if self.threads.contains_key(&thread) { self.with_tasks(thread).into_iter().collect() } else { HashSet::new() };
        let refused = || went_on_on_both(&first.title);
        // An id of its tasks' that is another thread's here.
        if given.iter().any(|thread| self.threads.contains_key(&thread.id) && !here.contains(&thread.id)) {
            return Err(refused());
        }
        let Some(known) = self.threads.get(&thread) else { return Ok(Has::Nothing) };
        let Some(arrived) = known.arrived.clone() else { return Err(refused()) };
        if arrived.given == digest {
            return Ok(Has::It);
        }
        let untouched = !here.iter().any(|thread| self.thread_busy(*thread) || self.is_leaving(*thread)) && self.family(thread)?.digest() == arrived.kept;
        if untouched { Ok(Has::Older(here.into_iter().collect())) } else { Err(refused()) }
    }

    /// Whether `thread` came from another computer and is as it came.
    pub(super) fn as_it_arrived(&mut self, thread: Id) -> bool {
        let Some(kept) = self.threads.get(&thread).and_then(|known| known.arrived.as_ref()).map(|arrived| arrived.kept.clone()) else { return false };
        self.family(thread).is_ok_and(|family| family.digest() == kept)
    }

    /// What Kapelle itself added to `thread` since it came isn't taken for the user's.
    pub(super) fn keep_as_arrived(&mut self, thread: Id) {
        let Ok(kept) = self.family(thread).map(|family| family.digest()) else { return };
        self.change_thread(thread, |known| known.arrived.iter_mut().for_each(|arrived| arrived.kept = kept.clone()));
    }

    /// Whether all that `thread` and its tasks have here is in what `arriving` brings, but for what
    /// Kapelle notes in it, of its arrival and the like: only then can it take their place.
    fn holds_all_of(&mut self, arriving: &Arriving, thread: Id) -> Result<bool, String> {
        let here = self.family(thread)?;
        let brought: HashMap<Id, &Item> = arriving.items.iter().map(|item| (item.id, item)).collect();
        let waiting: HashMap<Id, &str> = arriving.queue.iter().map(|message| (message.id, message.text.as_str())).collect();
        Ok(here.threads.iter().all(|thread| arriving.threads.iter().any(|brought| brought.id == thread.id))
            && here.items.iter().all(|item| matches!(item.body, ItemBody::Notice { .. }) || brought.get(&item.id) == Some(&item))
            && here.queue.iter().all(|message| waiting.get(&message.id) == Some(&message.text.as_str())))
    }

    /// Writes a thread that arrived whole, all or nothing.
    fn keep_arrived(&mut self, mut arriving: Arriving) -> Result<(), String> {
        let now = self.clock.now();
        // Once more: the parts took a while.
        let thread = arriving.threads.first().map(|thread| thread.id).ok_or("The first part of a thread names it.")?;
        let digest_given = arriving.digest.clone();
        let instead = match self.has_already(thread, &arriving.threads, &digest_given)? {
            Has::It => return Ok(()),
            Has::Older(threads) => threads,
            Has::Nothing => Vec::new(),
        };
        let ids: HashSet<Id> = arriving.threads.iter().map(|thread| thread.id).collect();
        if !arriving.items.iter().all(|item| ids.contains(&item.thread)) || !arriving.queue.iter().all(|message| ids.contains(&message.thread)) {
            return Err("A thread comes with its own messages only.".into());
        }
        let ours = moved::folders(&self.paths);
        for item in &mut arriving.items {
            if let ItemBody::UserMessage { text } = &mut item.body {
                *text = moved::rewritten(text, &arriving.folders, &ours);
            }
        }
        for message in &mut arriving.queue {
            message.text = moved::rewritten(&message.text, &arriving.folders, &ours);
            // Nobody here has said to send it.
            message.held = true;
        }
        for thread in &mut arriving.threads {
            forget_sessions(thread);
            thread.project = arriving.project;
            thread.arrived = None;
            // Its profile and folder were the other computer's, and its jobs ended there.
            (thread.profile, thread.folder) = (None, None);
            thread.pc_jobs.clear();
            thread.pc_calls.clear();
            if let Some(link) = &mut thread.task {
                link.ended.get_or_insert(TaskEnd::Stopped);
                link.told = true;
            }
        }
        let note = Id::new();
        let said = ItemBody::notice(format!("Moved to {}: its agent goes on with the history Kapelle gave it.", host_name()));
        arriving.items.push(Item { id: note, thread, parent: None, created_at: now, updated_at: now, body: said });
        // Each thread's together, as they are read again (`family`).
        let order: HashMap<Id, usize> = arriving.threads.iter().enumerate().map(|(at, thread)| (thread.id, at)).collect();
        arriving.items.sort_by_key(|item| order.get(&item.thread).copied());
        arriving.queue.sort_by_key(|message| (order.get(&message.thread).copied(), message.created_at));
        let kept = digest(&arriving.threads, &arriving.items, &arriving.queue);
        arriving.threads[0].arrived = Some(Arrived { given: digest_given, kept, note });

        if !instead.is_empty() && !self.holds_all_of(&arriving, thread)? {
            return Err(went_on_on_both(&arriving.threads[0].title));
        }

        let mut placed = Vec::new();
        let written = self.place_arrived(&arriving, &ids, &mut placed).and_then(|()| {
            self.store.import_threads(&instead, &arriving.threads, &arriving.items, &arriving.queue).map_err(|err| format!("{} couldn't save the thread: {err}", host_name()))
        });
        if let Err(problem) = written {
            for path in placed {
                let _ = std::fs::remove_file(path);
            }
            return Err(problem);
        }
        // Whoever had the copy before open is shown the thread as it is now.
        let viewers: Vec<(ClientId, Id)> = instead.iter().flat_map(|thread| self.sink.viewers(*thread).into_iter().map(|client| (client, *thread))).collect();
        for thread in instead {
            self.forget_thread(thread);
        }
        for thread in std::mem::take(&mut arriving.threads) {
            self.threads.insert(thread.id, thread);
        }
        let mut secrets = std::mem::take(&mut arriving.secrets);
        secrets.retain(|secret| ids.contains(&secret.thread));
        self.keep_moved_secrets(secrets);
        for (client, thread) in viewers {
            self.open_thread(client, thread, Some(SHOWN_AGAIN));
        }
        self.sidebar_dirty = true;
        Ok(())
    }

    /// Puts the files kept aside where files of their kind are, each noted in `placed`.
    fn place_arrived(&self, arriving: &Arriving, threads: &HashSet<Id>, placed: &mut Vec<PathBuf>) -> Result<(), String> {
        for (kind, folder, name) in &arriving.files {
            let root = match kind {
                MovedKind::Pasted => self.paths.pasted_dir(),
                MovedKind::Attached if !folder.parse().is_ok_and(|thread: Id| threads.contains(&thread)) => continue,
                MovedKind::Attached => self.paths.attached_dir(),
                MovedKind::Imported => self.paths.imported_dir(),
            };
            let from = moved::place_in(&arriving.aside.join(kind_folder(*kind)), *kind, folder, name);
            let (Some(from), Some(to)) = (from, moved::place_in(&root, *kind, folder, name)) else { continue };
            // Left from when the thread was here before: the same file, or another thread's.
            if to.exists() {
                continue;
            }
            let moved = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(&from, &to));
            moved.map_err(|err| format!("{} couldn't keep {name}: {err}", host_name()))?;
            placed.push(to);
        }
        Ok(())
    }
}

fn kind_folder(kind: MovedKind) -> &'static str {
    match kind {
        MovedKind::Pasted => "pasted",
        MovedKind::Attached => "attached",
        MovedKind::Imported => "imported",
    }
}
