//! "Review edits": an agent's edits of a project's files wait for the user, who may change them
//! before they land. How each agent is made to wait differs:
//!
//! - Claude Code asks before each edit (`SessionCommand::Review`), and takes another input for it;
//!   what else it asks by that is answered here, as its permission mode would have it.
//! - Codex asks before each patch (`review_patch`). It takes yes or no for all of one: a patch that
//!   isn't accepted whole and as it is, is declined, and Kapelle writes what of it was accepted.
//! - Antigravity's hook asks here before each edit (`review_call`), and waits for the answer.
//! - Any agent of a project that runs through a machine edits with Kapelle's own tools, whose calls
//!   the MCP server holds (`may_run`); the file is read from the machine.
//!
//! What an edit would make of its file, and what the user's text answers, is `crate::edits`.

use std::path::Path;

use serde_json::json;

use super::machine_sessions::{HELD, Held};
use super::machines::Asked as Asking;
use super::*;
use crate::agent::{Answer, ReviewStarts, SessionCommand, machine as agent_machine};
use crate::edits::{self, Proposal};
use crate::machine::wire::{FileKind, Reply, Request};
use crate::mcp::Verdict;
use crate::model::{ApprovalState, EditAsked, ItemBody, PermissionMode, ToolKind, ToolStatus};
use crate::protocol::{EditAnswer, ProposalBody};
use crate::window::change;

/// Where an edit's file is.
#[derive(Clone, Debug)]
pub(super) enum Place {
    Here(PathBuf),
    /// On the machine of the thread's project.
    There(String),
}

/// An edit that waits: the tool's input as the agent gave it, and the file as it was then.
pub(super) struct EditWait {
    tool: String,
    input: Value,
    before: Option<String>,
    /// What its file held as its card was shown.
    seen: Option<Seen>,
    place: Place,
}

/// A file's bytes, `None` when there is no such file; or why it can't be shown.
type Bytes = Result<Option<Vec<u8>>, String>;

/// What a file held, to be told from what it holds later; `None`: there was none.
type Seen = Option<[u8; 32]>;

fn seen(bytes: &Bytes) -> Option<Seen> {
    use sha2::Digest;
    bytes.as_ref().ok().map(|bytes| bytes.as_ref().map(|bytes| sha2::Sha256::digest(bytes).into()))
}

impl EditWait {
    /// What it would make of its file, which holds `bytes` now.
    fn made(&self, bytes: Bytes) -> Result<Proposal, String> {
        let made = bytes.and_then(|bytes| edits::propose(&self.tool, &self.input, bytes.as_deref()))?;
        // Refused by the tool, whatever the user made of it (Claude Code's: tried live).
        if self.before.as_ref().is_some_and(|before| *before != made.before) {
            match self.tool.as_str() {
                "Write" => return Err("The file changed on the disk since Claude read it, and Claude Code won't write over that. Reject this, and Claude can read the file again.".into()),
                edits::KAPELLE_WRITE => return Err("The file changed on the disk since the agent read it, and its Write won't go over that. Reject this, and the agent can read the file again.".into()),
                _ => {}
            }
        }
        Ok(made)
    }
}

/// What an edit's file is read for.
#[derive(Debug)]
pub(super) enum Look {
    /// To show the edit that waits, which is held.
    Card,
    /// To tell the windows what the edit `item` would make of it.
    Proposal { item: Id },
    /// To let the edit `item` land as it is, if it is still what the user was shown.
    Accept { item: Id },
    /// To answer the edit `item` with the user's `text`, made from the file as `before`.
    Text { item: Id, text: String, before: String },
}

/// A held call that is an edit under review.
pub(super) struct HeldEdit {
    tool: String,
    input: Value,
    place: Place,
    /// Its file, from the project's folder.
    path: String,
    /// The row of its call.
    call: Option<Id>,
}

/// What landed in place of what the agent wrote, for its call's row.
pub(super) struct Landed {
    input: String,
    output: Option<String>,
    /// Kapelle wrote it, or not, whatever the agent says of its call.
    wrote: Option<bool>,
    added: u32,
    removed: u32,
}

impl Landed {
    /// Puts what landed into the row `body`, once its call is over.
    pub fn show_in(&self, body: &mut ItemBody) {
        let ItemBody::ToolCall { input, output, status, added, removed, .. } = body else { return };
        if *status == ToolStatus::Running || self.wrote.is_none() && *status != ToolStatus::Done {
            return;
        }
        *input = self.input.clone();
        if let Some(said) = &self.output {
            *output = said.clone();
        }
        if let Some(wrote) = self.wrote {
            *status = if wrote { ToolStatus::Done } else { ToolStatus::Failed };
        }
        (*added, *removed) = (Some(self.added), Some(self.removed));
    }
}

/// How the request of one file's part of a patch under review begins, which no agent's does.
const PATCHED: &str = "patch:";

/// A Codex patch under review, file by file.
pub(super) struct PatchWait {
    files: Vec<PatchFile>,
    /// The row of its call.
    row: Option<Id>,
}

struct PatchFile {
    change: Value,
    /// Its card.
    item: Option<Id>,
    /// What its file held as that was answered.
    seen: Option<Seen>,
    place: PathBuf,
    /// From the project's folder.
    path: String,
    decision: Option<Decision>,
}

enum Decision {
    AsWritten,
    /// The user's text, made from the file as `before`.
    Text { text: String, before: String },
    Rejected(String),
}

/// What the agent said with a request, besides what it is for.
pub(super) struct Asked<'a> {
    pub input: &'a Value,
    /// Its call's name, as its tool row was started with.
    pub call: Option<&'a str>,
    /// It asks whatever its permission mode.
    pub guarded: bool,
}

/// How many lines around what an edit changes its card shows.
const AROUND: usize = 2;

const REJECTED: &str = "The user rejected this change.";

fn rejected(why: &str) -> String {
    let why = why.trim();
    if why.is_empty() { REJECTED.to_string() } else { format!("The user rejected this change, and says: {why}") }
}

impl Service {
    /// Whether `thread`'s edits can be reviewed: by its agent.
    pub(super) fn can_review(&self, thread: Id) -> bool {
        self.threads.get(&thread).is_some_and(|known| self.adapter(&known.provider).is_some_and(|adapter| adapter.reviews_edits()))
    }

    /// Whether `thread`'s edits are to wait for the user.
    pub(super) fn reviews(&self, thread: Id) -> bool {
        self.threads.get(&thread).is_some_and(|known| known.review_edits) && self.can_review(thread)
    }

    /// Whether what `thread`'s agent does now is under review, whatever agent is picked for the next
    /// message.
    pub(super) fn under_review(&self, thread: Id) -> bool {
        match self.live.get(&thread).and_then(|live| live.session.as_ref()) {
            Some(session) => (session.reviewed || session.remote) && self.threads.get(&thread).is_some_and(|known| known.review_edits),
            None => self.reviews(thread),
        }
    }

    /// From when on the agent of `thread`'s session asks before its edits, once told to.
    fn review_starts(&self, thread: Id) -> ReviewStarts {
        let provider = self.live.get(&thread).and_then(|live| live.session.as_ref()).map(|session| session.started_with.0.provider.as_str());
        provider.and_then(|provider| self.adapter(provider)).map_or(ReviewStarts::NextEdit, |adapter| adapter.review_starts())
    }

    pub(super) fn set_review_edits(&mut self, thread: Id, on: bool) {
        if !self.threads.contains_key(&thread) {
            // Its first message makes it (`send`).
            if on { self.review_wanted.insert(thread) } else { self.review_wanted.remove(&thread) };
            return;
        }
        if on && !self.can_review(thread) || self.threads[&thread].review_edits == on {
            return;
        }
        self.change_thread(thread, |known| known.review_edits = on);
        let starts = self.review_starts(thread);
        let Some(live) = self.live.get_mut(&thread) else { return };
        live.rest = false;
        let running = live.turn_running;
        let Some(session) = live.session.as_mut().filter(|session| !session.closing && !session.remote) else { return };
        let asks = session.reviewed;
        match starts {
            ReviewStarts::NextEdit => session.reviewed |= on,
            ReviewStarts::NextTurn => session.reviewed |= on && !running,
            // Its next message starts one (`starts_anew_for_review`).
            ReviewStarts::NextSession => {}
        }
        session.handle.send(SessionCommand::Review(on));
        if on && running && !asks && starts != ReviewStarts::NextEdit {
            let provider = session.started_with.0.provider.clone();
            let name = self.agent_name(&provider);
            self.append_note(thread, ItemBody::notice(format!("Review edits starts with your next message: {name} can't begin to ask in the middle of a turn.")));
        }
    }

    /// Whether `thread`'s session has to be started anew for its edits to wait.
    pub(super) fn starts_anew_for_review(&self, thread: Id) -> bool {
        let Some(session) = self.live.get(&thread).and_then(|live| live.session.as_ref()) else { return false };
        !session.reviewed && !session.remote && self.reviews(thread) && self.review_starts(thread) == ReviewStarts::NextSession
    }

    /// `thread`'s agent is handed a message: whatever it was told of reviews by then holds for the turn.
    pub(super) fn review_from_this_turn(&mut self, thread: Id) {
        let starts = self.review_starts(thread);
        if self.reviews(thread)
            && starts != ReviewStarts::NextSession
            && let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut())
        {
            session.reviewed |= !session.remote;
        }
    }

    /// The agent won't ask before each edit: the toggle goes back, and the chat says why.
    pub(super) fn review_refused(&mut self, thread: Id, message: &str) {
        // Off already: it wouldn't go back to its own mode.
        let message = match self.threads.get(&thread) {
            Some(known) if !known.review_edits => format!("The agent goes on asking, though Review edits is off ({message})."),
            _ => format!("Review edits is off: the agent wouldn't ask before its edits ({message})."),
        };
        self.change_thread(thread, |known| known.review_edits = false);
        self.append_note(thread, ItemBody::Error { message });
    }

    /// The folder `thread`'s agent works in here, its links followed.
    fn folder_here(&self, thread: Id) -> Option<PathBuf> {
        let folder = self.folder(self.threads.get(&thread)?.project, Some(thread))?;
        Some(edits::place(&folder, ""))
    }

    // ---- What an agent asks itself

    /// Answers what the agent of a thread under review asks only because of that, or makes `body`
    /// an edit that waits. Says whether it answered.
    pub(super) fn answer_for_review(&mut self, thread: Id, parent: Option<&str>, body: &mut ItemBody, asked: Asked) -> bool {
        let ItemBody::Approval { request, tool, edit, .. } = body else { return false };
        let Some(known) = self.threads.get(&thread) else { return false };
        let review = known.review_edits;
        let folder = self.folder_here(thread).unwrap_or_default();
        let Some(live) = self.live.get_mut(&thread) else { return false };
        let rest = live.rest;
        // By the session that asks, not by what is picked for the next message.
        let Some(session) = live.session.as_mut().filter(|session| session.reviewed && !session.remote) else { return false };
        // In Full access it wouldn't have asked, but for what it asks in any mode; and a request
        // may still come on its way as the toggle is turned off.
        let full = session.started_with.1 == PermissionMode::FullAccess && !asked.guarded;
        let waits = if let Some(changes) = asked.input["changes"].as_array() {
            let place = |path: &str| edits::place(&folder, path);
            // One that goes is the entry named, not what a link leads to.
            let goes = |change: &Value| edits::deletes(change) || edits::moved_to(change).is_some();
            let source = |change: &Value| {
                let named = edits::path_of(change).unwrap_or_default();
                if goes(change) { edits::entry(&folder, named) } else { place(named) }
            };
            let ours = |change: &Value| source(change).starts_with(&folder) || edits::moved_to(change).is_some_and(|to| place(to).starts_with(&folder));
            let waits = review && changes.iter().any(ours);
            if waits && !rest {
                let row = asked.call.and_then(|call| session.keys.get(call).copied());
                let files = changes
                    .iter()
                    .map(|change| {
                        let file = source(change);
                        let mut path = files::display_path(&folder, &file);
                        if let Some(to) = edits::moved_to(change) {
                            path = format!("{path} → {}", files::display_path(&folder, &place(to)));
                        }
                        // One elsewhere wouldn't wait on its own.
                        let decision = (full && !ours(change)).then_some(Decision::AsWritten);
                        PatchFile { change: change.clone(), item: None, seen: None, place: file, path, decision }
                    })
                    .collect();
                let request = request.clone();
                self.show_patch(thread, request, parent, PatchWait { files, row });
                return true;
            }
            waits
        } else {
            let file = edits::path_of(asked.input).filter(|_| edits::is_edit(tool)).map(|path| edits::place(&folder, path));
            let ours = file.filter(|file| file.starts_with(&folder));
            let waits = review && ours.is_some();
            if let Some(file) = ours.filter(|_| waits && !rest) {
                let shown = files::display_path(&folder, &file);
                let bytes = read(&file);
                let seen = seen(&bytes);
                let made = bytes.and_then(|bytes| edits::propose(tool, asked.input, bytes.as_deref()));
                *edit = Some(card(tool, asked.input, asked.call.and_then(|call| session.keys.get(call).copied()), shown, made.as_ref().ok()));
                session.edits.insert(request.clone(), EditWait { tool: tool.clone(), input: asked.input.clone(), before: made.ok().map(|made| made.before), seen, place: Place::Here(file) });
                return false;
            }
            waits
        };
        if !(full || waits && rest) {
            return false;
        }
        session.handle.send(SessionCommand::Answer { request: request.clone(), answer: Answer::Allow });
        true
    }

    /// The thread's agent is done, or the user said something: its next edits wait again.
    pub(super) fn end_rest(&mut self, thread: Id) {
        if let Some(live) = self.live.get_mut(&thread) {
            live.rest = false;
        }
    }

    // ---- Calls that are held

    /// Whether the call of Kapelle's own tool `tool` with `input`, by `thread`'s agent, is an edit
    /// that Kapelle holds, or lets go for the rest of the turn, itself: its agent isn't to have the
    /// user asked too. The project's folder is `dir` on its machine.
    pub(super) fn holds_edit(&self, thread: Id, tool: &str, input: &Value, dir: &str) -> bool {
        matches!(tool, edits::KAPELLE_EDIT | edits::KAPELLE_WRITE)
            && !dir.is_empty()
            && self.threads.get(&thread).is_some_and(|known| known.review_edits)
            && agent_machine::allowed_unasked(PermissionMode::AcceptEdits, tool, input, dir)
    }

    /// `thread`'s agent, which asks itself, was told yes to the edit `tool` with `input` because its
    /// call is to be held: it is, whatever the toggle says by then.
    pub(super) fn promise_to_hold(&mut self, thread: Id, tool: &str, input: &Value) {
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) {
            session.promised.push((tool.to_owned(), edits::path_of(input).unwrap_or_default().to_owned()));
        }
    }

    /// Whether the call `tool` with `input` was promised to be held.
    pub(super) fn was_promised(&mut self, thread: Id, tool: &str, input: &Value) -> bool {
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return false };
        let path = edits::path_of(input).unwrap_or_default();
        let at = session.promised.iter().position(|(of, file)| of == tool && file == path);
        at.map(|at| session.promised.remove(at)).is_some()
    }

    pub(super) fn resting(&self, thread: Id) -> bool {
        self.live.get(&thread).is_some_and(|live| live.rest)
    }

    /// Holds the edit `tool` with `input` of `thread`'s agent, in its project's folder `dir` on the
    /// project's machine, until the user answers its card on `reply`.
    pub(super) fn hold_edit_there(&mut self, thread: Id, tool: String, input: Value, dir: &str, reply: oneshot::Sender<Verdict>) {
        let given = edits::path_of(&input).unwrap_or_default().to_owned();
        let file = crate::machine::tools::resolve(Path::new(dir), &given);
        let path = file.strip_prefix(crate::machine::tools::resolve(Path::new("/"), dir)).unwrap_or(&file).to_string_lossy().into_owned();
        // The row its agent reported before it called, titled so.
        let call = self.live.get(&thread).and_then(|live| live.session.as_ref()).and_then(|session| {
            let taken: HashSet<Id> = session.active.values().filter_map(|item| if let ItemBody::Approval { edit: Some(edit), .. } = &item.body { edit.call } else { None }).collect();
            let its = |item: &&crate::model::Item| {
                matches!(&item.body, ItemBody::ToolCall { tool: ToolKind::FileChange, title, status: ToolStatus::Running, .. } if *title == given.trim()) && !taken.contains(&item.id)
            };
            session.active.values().filter(its).max_by_key(|item| (item.created_at, item.id)).map(|item| item.id)
        });
        let place = Place::There(file.to_string_lossy().into_owned());
        self.hold_edit(thread, HeldEdit { tool, input, place, path, call }, reply);
    }

    /// Antigravity is about to do `tool` with `input`, its call `call`, for the session with `token`:
    /// an edit under review waits for the user; any other goes as its permission mode has it.
    pub(super) fn review_call(&mut self, token: &str, call: &str, tool: String, input: Value, reply: oneshot::Sender<Verdict>) {
        let thread = self.mcp_tokens.get(token).copied();
        let folder = thread.and_then(|thread| self.folder_here(thread));
        let session = thread.and_then(|thread| self.live.get(&thread)?.session.as_ref());
        let (Some(thread), Some(folder), Some(session)) = (thread, folder, session) else {
            let _ = reply.send(Verdict::No("This session has ended in Kapelle.".into()));
            return;
        };
        let file = edits::path_of(&input).map(|path| edits::place(&folder, path));
        let ours = file.filter(|file| file.starts_with(&folder));
        let review = self.threads.get(&thread).is_some_and(|known| known.review_edits);
        let Some(file) = ours.clone().filter(|_| review && !self.resting(thread)) else {
            let unasked = match session.started_with.1 {
                PermissionMode::FullAccess => true,
                PermissionMode::AcceptEdits => ours.is_some(),
                PermissionMode::Ask => review && ours.is_some(),
            };
            let _ = reply.send(Verdict::Usual { ask: !unasked });
            return;
        };
        let named = format!("-tool-{call}");
        let row = session.keys.iter().find(|(key, _)| !call.is_empty() && key.ends_with(&named)).map(|(_, id)| *id);
        let path = files::display_path(&folder, &file);
        self.hold_edit(thread, HeldEdit { tool, input, place: Place::Here(file), path, call: row }, reply);
    }

    fn hold_edit(&mut self, thread: Id, edit: HeldEdit, reply: oneshot::Sender<Verdict>) {
        let request = format!("{HELD}{}", Id::new());
        let place = edit.place.clone();
        self.held.insert(request.clone(), Held { thread, reply, edit: Some(edit) });
        match place {
            Place::Here(file) => self.show_held(&request, read(&file)),
            Place::There(file) => self.look_there(thread, request, &file, Look::Card),
        }
    }

    /// Shows the card of the held edit `request`, whose file holds `bytes`.
    fn show_held(&mut self, request: &str, bytes: Bytes) {
        // Given up meanwhile.
        let Some((thread, edit)) = self.held.get_mut(request).and_then(|held| Some((held.thread, held.edit.take()?))) else { return };
        let HeldEdit { tool, input, place, path, call } = edit;
        let seen = seen(&bytes);
        let made = bytes.and_then(|bytes| edits::propose(&tool, &input, bytes.as_deref()));
        let asked = card(&tool, &input, call, path.clone(), made.as_ref().ok());
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else {
            return self.held.remove(request).into_iter().for_each(|held| held.refuse("This session has ended in Kapelle."));
        };
        session.last_active = Instant::now();
        session.edits.insert(request.to_owned(), EditWait { tool: tool.clone(), input, before: made.ok().map(|made| made.before), seen, place });
        let body = ItemBody::Approval { request: request.to_owned(), tool, summary: path, state: ApprovalState::Pending, edit: Some(asked) };
        self.add_item(thread, request.to_owned(), None, body);
    }

    // ---- The file

    /// Reads the file of `thread`'s edit `request` where it is, for `look`.
    fn look(&mut self, thread: Id, request: String, look: Look) {
        match self.edit_wait(thread, &request).map(|wait| wait.place.clone()) {
            Some(Place::Here(file)) => self.looked(thread, &request, look, read(&file)),
            Some(Place::There(file)) => self.look_there(thread, request, &file, look),
            None => {}
        }
    }

    fn look_there(&mut self, thread: Id, request: String, file: &str, look: Look) {
        let Some(project) = self.machine_project_of(thread) else {
            return self.looked(thread, &request, look, Err("The thread's project is gone.".into()));
        };
        let machine = self.machine_name(project.machine);
        match self.link(project.machine) {
            Ok(link) => {
                let (call, outcome) = link.call(Request::ReadFile { path: file.to_owned(), max: files::read_limit(Path::new(file)) });
                self.ask_until(call, Asking::EditFile { thread, machine, request, look }, outcome, self.timings.ask_wait);
            }
            Err(why) => self.looked(thread, &request, look, Err(why)),
        }
    }

    /// The machine answered, or not, with the file of `thread`'s edit `request`.
    pub(super) fn edit_file_read(&mut self, thread: Id, request: &str, look: Look, outcome: Option<Outcome>) {
        let bytes = match outcome {
            Some(Outcome::Done(Reply::File { kind: FileKind::Missing, .. })) => Ok(None),
            Some(Outcome::Done(Reply::File { kind: FileKind::File, size, bytes, .. })) if bytes.len() as u64 == size => Ok(Some(bytes.into())),
            Some(Outcome::Done(Reply::File { kind: FileKind::File, .. })) => Err(TOO_LARGE.into()),
            Some(Outcome::Done(Reply::File { .. })) => Err(NOT_A_FILE.into()),
            Some(Outcome::Failed { message }) => Err(format!("The file can't be read: {}", message)),
            _ => Err("The file can't be read: its computer didn't answer.".into()),
        };
        self.looked(thread, request, look, bytes);
    }

    fn looked(&mut self, thread: Id, request: &str, look: Look, bytes: Bytes) {
        if let Look::Card = look {
            return self.show_held(request, bytes);
        }
        if let Look::Accept { item } = look {
            return self.accept_if_same(thread, item, request, bytes);
        }
        let Some(wait) = self.edit_wait(thread, request) else { return };
        let now = seen(&bytes);
        let made = wait.made(bytes).and_then(|made| if edits::is_text(&wait.tool, &wait.input) { Ok(made) } else { Err("A file the agent moves or deletes isn't changed here.".into()) });
        match look {
            Look::Card | Look::Accept { .. } => {}
            Look::Proposal { item } => self.propose(thread, item, made, false),
            Look::Text { item, text, before } => match made {
                // What someone else wrote to the file since the user was shown it isn't written over.
                Ok(made) if made.before == before => {
                    let (state, answer, version) = match edits::outcome(&wait.tool, &wait.input, &made, &text) {
                        edits::Outcome::AsWritten => (ApprovalState::Allowed, Answer::Allow, None),
                        edits::Outcome::Kept => (ApprovalState::Denied, Answer::Deny { message: "The user kept the file as it was.".into() }, None),
                        edits::Outcome::Changed(input) => {
                            let version = diff_of("", &input, Some(&Proposal { after: text, ..made }));
                            (ApprovalState::Allowed, Answer::Change(input), Some(version))
                        }
                    };
                    // What the text was made from, whatever the file held as the card was shown.
                    if let Some(wait) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()).and_then(|session| session.edits.get_mut(request)) {
                        (wait.before, wait.seen) = (Some(before), now);
                    }
                    self.settle_edit(thread, item, request, state, answer, version);
                }
                made => self.propose(thread, item, made, true),
            },
        }
    }

    fn propose(&mut self, thread: Id, item: Id, made: Result<Proposal, String>, stale: bool) {
        let body = match made {
            Ok(made) => ProposalBody::Text { before: made.before, after: made.after, first_line: made.first_line },
            Err(why) => ProposalBody::None { why },
        };
        self.emit(Event::Proposal { thread, item, stale, body });
    }

    // ---- The user's answer

    /// The request of the edit `item`, if it waits.
    pub(super) fn waiting_edit(&self, thread: Id, item: Id) -> Option<String> {
        let session = self.live.get(&thread)?.session.as_ref()?;
        let ItemBody::Approval { request, edit: Some(_), .. } = &session.active.get(&item)?.body else { return None };
        session.edits.contains_key(request).then(|| request.clone())
    }

    fn edit_wait(&self, thread: Id, request: &str) -> Option<&EditWait> {
        self.live.get(&thread)?.session.as_ref()?.edits.get(request)
    }

    /// The user lets the edit `item` land as the agent wrote it. One that goes over all its file
    /// holds is looked at again first: that may be another file than the user was shown.
    fn accept_edit(&mut self, thread: Id, item: Id, request: String) {
        match self.edit_wait(thread, &request) {
            Some(wait) if edits::is_whole(&wait.tool, &wait.input) => self.look(thread, request, Look::Accept { item }),
            _ => self.settle_edit(thread, item, &request, ApprovalState::Allowed, Answer::Allow, None),
        }
    }

    /// The edit `item`, accepted, lands if its file, which holds `bytes`, is as it was shown; else its
    /// card says what it does to the file now, and waits.
    fn accept_if_same(&mut self, thread: Id, item: Id, request: &str, bytes: Bytes) {
        let is_open = self.sink.is_open(thread);
        let at = self.clock.now();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let (Some(wait), Some(card_item)) = (session.edits.get_mut(request), session.active.get_mut(&item)) else { return };
        let now = seen(&bytes);
        if wait.seen.is_none() || wait.seen == now {
            return self.settle_edit(thread, item, request, ApprovalState::Allowed, Answer::Allow, None);
        }
        let ItemBody::Approval { edit: Some(asked), .. } = &mut card_item.body else { return };
        let path = asked.path.clone();
        let problem = match (&bytes, now) {
            (Err(why), _) => format!("{path} wasn't changed: {why} Accept the edit again, or reject it."),
            (_, now) => {
                let made = bytes.and_then(|bytes| edits::propose(&wait.tool, &wait.input, bytes.as_deref()));
                *asked = card(&wait.tool, &wait.input, asked.call, path.clone(), made.as_ref().ok());
                wait.seen = now;
                // Kapelle's Write won't go over what its agent hasn't read, whatever the user made of it
                // (`EditWait::made`).
                if wait.tool != edits::KAPELLE_WRITE {
                    wait.before = made.ok().map(|made| made.before);
                }
                format!("{path} changed on the disk after you were shown this edit, so it hasn't landed. Its card shows what it does to the file as it is now.")
            }
        };
        card_item.updated_at = at;
        let changed = card_item.clone();
        let stored = self.store.update_item(&changed);
        self.sink.check(stored);
        if is_open {
            self.emit(Event::ItemChanged { item: changed });
        }
        self.emit(Event::Problem { message: problem });
    }

    /// Tells what the edit `item` would make of its file as it is now.
    pub(super) fn read_proposal(&mut self, thread: Id, item: Id) {
        if let Some(request) = self.waiting_edit(thread, item) {
            self.look(thread, request, Look::Proposal { item });
        }
    }

    pub(super) fn answer_edit(&mut self, thread: Id, item: Id, answer: EditAnswer) {
        let Some(request) = self.waiting_edit(thread, item) else { return };
        match answer {
            EditAnswer::Accept => self.accept_edit(thread, item, request),
            EditAnswer::AcceptRest => {
                if let Some(live) = self.live.get_mut(&thread) {
                    live.rest = true;
                }
                // Those that wait beside it are the window's to answer: the user may have changed one.
                self.accept_edit(thread, item, request);
            }
            EditAnswer::Reject { why } => self.settle_edit(thread, item, &request, ApprovalState::Denied, Answer::Deny { message: rejected(&why) }, None),
            EditAnswer::Text { text, before } => self.look(thread, request, Look::Text { item, text, before }),
        }
    }

    /// The edit `item` is answered with `answer`; `version`: the diff of what the user made of it.
    fn settle_edit(&mut self, thread: Id, item: Id, request: &str, state: ApprovalState, answer: Answer, version: Option<(String, u32, u32)>) {
        // Before it goes: the row of a call of Kapelle's own tool shows what lands. Any other's agent
        // says that itself.
        if let Some((diff, added, removed)) = &version
            && let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut())
            && let Some(ItemBody::Approval { edit: Some(EditAsked { call: Some(call), .. }), .. }) = session.active.get(&item).map(|item| &item.body)
            && let Some(wait) = session.edits.get(request).filter(|wait| matches!(wait.place, Place::There(_)))
        {
            let input = json!({ "file_path": edits::path_of(&wait.input), "landed": diff }).to_string();
            session.landed.insert(*call, Landed { input, output: None, wrote: None, added: *added, removed: *removed });
        }
        self.answer(thread, item, |body| match body {
            ItemBody::Approval { request, state: now, edit: Some(edit), .. } if *now == ApprovalState::Pending => {
                *now = state;
                if let Some((diff, added, removed)) = version {
                    *edit = EditAsked { diff, added, removed, changed: true, ..edit.clone() };
                }
                Some((request.clone(), answer))
            }
            _ => None,
        });
        if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) {
            session.edits.remove(request);
        }
    }

    // ---- A patch, file by file

    /// Has each file of the patch `request` asks about wait on a card of its own.
    fn show_patch(&mut self, thread: Id, request: String, parent: Option<&str>, patch: PatchWait) {
        // Alone, its card stands in for its call's row.
        let call = patch.row.filter(|_| patch.files.len() == 1);
        let mut cards = Vec::new();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        for (at, file) in patch.files.iter().enumerate().filter(|(_, file)| file.decision.is_none()) {
            let named = format!("{PATCHED}{at}:{request}");
            let bytes = read(&file.place);
            let seen = seen(&bytes);
            let made = bytes.and_then(|bytes| edits::propose(edits::PATCH, &file.change, bytes.as_deref()));
            let asked = card(edits::PATCH, &file.change, call, file.path.clone(), made.as_ref().ok());
            let wait = EditWait { tool: edits::PATCH.into(), input: file.change.clone(), before: made.ok().map(|made| made.before), seen, place: Place::Here(file.place.clone()) };
            session.edits.insert(named.clone(), wait);
            cards.push((at, named.clone(), ItemBody::Approval { request: named, tool: "Edit".into(), summary: file.path.clone(), state: ApprovalState::Pending, edit: Some(asked) }));
        }
        session.patches.insert(request.clone(), patch);
        for (at, key, body) in cards {
            self.add_item(thread, key.clone(), parent.map(String::from), body);
            if let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) {
                let item = session.keys.get(&key).copied();
                if let Some(file) = session.patches.get_mut(&request).and_then(|patch| patch.files.get_mut(at)) {
                    file.item = item;
                }
            }
        }
    }

    /// The patch `patch` was dropped before all its files were answered: nothing of it landed, those
    /// the user had accepted neither, which their cards said.
    pub(super) fn patch_dropped(&mut self, thread: Id, patch: PatchWait) {
        let answered: Vec<Id> = patch.files.iter().filter(|file| file.decision.is_some()).filter_map(|file| file.item).collect();
        if answered.is_empty() {
            return;
        }
        let (is_open, now) = (self.sink.is_open(thread), self.clock.now());
        let mut dropped = false;
        for mut item in self.sink.check(self.store.items(thread)).unwrap_or_default() {
            let ItemBody::Approval { state, .. } = &mut item.body else { continue };
            if !answered.contains(&item.id) || *state != ApprovalState::Allowed {
                continue;
            }
            (*state, item.updated_at, dropped) = (ApprovalState::Cancelled, now, true);
            self.sink.check(self.store.update_item(&item));
            if is_open {
                self.emit(Event::ItemChanged { item });
            }
        }
        if dropped {
            self.append_note(thread, ItemBody::notice("The patch ended before you had answered all its files: none of it landed, not what you had accepted either."));
        }
    }

    /// Codex withdrew the patch the approval `key` was for.
    pub(super) fn patch_withdrawn(&mut self, thread: Id, key: &str) {
        let Some(request) = key.strip_prefix("approval-") else { return };
        let session = self.live.get(&thread).and_then(|live| live.session.as_ref());
        if session.is_some_and(|session| session.patches.contains_key(request)) {
            let of = |item: &crate::model::Item| matches!(&item.body, ItemBody::Approval { request: named, .. } if patch_of(named).is_some_and(|(_, patch)| patch == request));
            self.settle_matching(thread, false, of, "");
        }
    }

    /// One file of a patch is answered: the request of its card is `named`.
    pub(super) fn patch_answered(&mut self, thread: Id, named: &str, answer: &Answer) {
        let Some((at, request)) = patch_of(named) else { return };
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let (before, seen) = session.edits.get(named).map(|wait| (wait.before.clone().unwrap_or_default(), wait.seen)).unwrap_or_default();
        let Some(patch) = session.patches.get_mut(request) else { return };
        if let Some(file) = patch.files.get_mut(at) {
            file.seen = seen;
            file.decision = Some(match answer {
                Answer::Change(input) => Decision::Text { text: input["content"].as_str().unwrap_or_default().to_owned(), before },
                Answer::Deny { message } => Decision::Rejected(message.clone()),
                Answer::Allow | Answer::Questions(_) => Decision::AsWritten,
            });
        }
        if patch.files.iter().all(|file| file.decision.is_some())
            && let Some(patch) = session.patches.remove(request)
        {
            self.finish_patch(thread, request, patch);
        }
    }

    /// Every file of a patch is answered: it goes, if each is accepted as it is; else it is declined,
    /// Kapelle writes what of it was accepted, and the agent is told.
    fn finish_patch(&mut self, thread: Id, request: &str, patch: PatchWait) {
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let answer = match patch.files.as_slice() {
            files if files.iter().all(|file| matches!(file.decision, Some(Decision::AsWritten)) && !file.changed_since()) => Answer::Allow,
            [PatchFile { decision: Some(Decision::Rejected(message)), .. }] => Answer::Deny { message: message.clone() },
            files => {
                let mut said = vec!["The user reviewed this patch, so it wasn't applied as you wrote it. Kapelle wrote what the user accepted, and it is on the disk:".to_owned()];
                let (mut shown, mut added, mut removed) = (Vec::new(), 0, 0);
                // Before any is written: one may be a link to another.
                let changed: Vec<bool> = files.iter().map(PatchFile::changed_since).collect();
                for (file, changed) in files.iter().zip(changed) {
                    let (line, landed) = file.land(changed);
                    said.push(format!("- {}: {line}", file.path));
                    if let Some((diff, more, less)) = landed {
                        shown.push(format!("--- a/{0}\n+++ b/{0}\n{diff}", file.path));
                        (added, removed) = (added + more, removed + less);
                    }
                }
                said.push("What the user left is what they want: read the files again and build on that, and don't put yours back.".into());
                if let Some(row) = patch.row {
                    let output = crate::agent::cut(shown.join("\n"), crate::agent::MAX_OUTPUT_BYTES);
                    session.landed.insert(row, Landed { input: String::new(), output: Some(output), wrote: Some(!shown.is_empty()), added, removed });
                }
                Answer::Deny { message: said.join("\n") }
            }
        };
        session.handle.send(SessionCommand::Answer { request: request.to_owned(), answer });
    }
}

/// Which file of which patch the request of a card is for.
pub(super) fn patch_of(named: &str) -> Option<(usize, &str)> {
    let (at, request) = named.strip_prefix(PATCHED)?.split_once(':')?;
    Some((at.parse().ok()?, request))
}

impl PatchFile {
    /// Whether it would go over a file that isn't what the user was shown any more.
    fn changed_since(&self) -> bool {
        edits::is_whole(edits::PATCH, &self.change) && self.seen.is_some() && seen(&read(&self.place)) != self.seen
    }

    /// Does to its file what was decided: what the agent is told of it, and the diff of what landed.
    /// `changed`: the file wasn't what the user was shown any more.
    fn land(&self, changed: bool) -> (String, Option<(String, u32, u32)>) {
        let (decision, theirs) = match &self.decision {
            Some(Decision::Rejected(message)) => {
                let why = message.strip_prefix("The user rejected this change, and says: ");
                return (why.map_or("rejected".into(), |why| format!("rejected; the user says: {why}")), None);
            }
            Some(Decision::Text { text, before }) => (Some((text, before)), true),
            Some(Decision::AsWritten) | None => (None, false),
        };
        let made = read(&self.place).and_then(|bytes| edits::propose(edits::PATCH, &self.change, bytes.as_deref())).and_then(|made| match decision {
            None if changed => Err("The file changed on the disk meanwhile.".into()),
            None => Ok(made),
            Some((text, before)) if *before == made.before => Ok(Proposal { after: text.clone(), ..made }),
            Some(_) => Err("The file changed on the disk meanwhile.".into()),
        });
        let landed = made.and_then(|made| {
            let write = |to: &Path| {
                to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::machine::tools::write_file(to, edits::with_endings(&made.after, made.crlf).as_bytes()))
            };
            let done = if edits::deletes(&self.change) {
                std::fs::remove_file(&self.place)
            } else if let Some(to) = edits::moved_to(&self.change).map(|to| edits::place(self.place.parent().unwrap_or(Path::new("/")), to)) {
                write(&to).and_then(|()| std::fs::remove_file(&self.place))
            } else {
                write(&self.place)
            };
            done.map(|()| made).map_err(|err| format!("{err}."))
        });
        match landed {
            Err(why) => (format!("accepted, but it couldn't be written: {why} Do it again."), None),
            Ok(made) => {
                let landed = diff_of(edits::PATCH, &self.change, Some(&made));
                (if theirs { format!("changed by the user before it landed. What landed, against the file before:\n{}", landed.0) } else { "accepted as you wrote it".into() }, Some(landed))
            }
        }
    }
}

const TOO_LARGE: &str = "The file is too large to be shown here.";
const NOT_A_FILE: &str = "It isn't a file.";

/// A file's bytes; `None` when there is no such file. `Err` says why it can't be shown.
fn read(file: &Path) -> Bytes {
    match std::fs::metadata(file) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("The file can't be read: {err}.")),
        Ok(about) if !about.is_file() => Err(NOT_A_FILE.into()),
        Ok(about) if about.len() > files::read_limit(file) => Err(TOO_LARGE.into()),
        Ok(_) => std::fs::read(file).map(Some).map_err(|err| format!("The file can't be read: {err}.")),
    }
}

/// The card of an edit with `tool` and `input` that waits, and would make `made` of its file `path`.
fn card(tool: &str, input: &Value, call: Option<Id>, path: String, made: Option<&Proposal>) -> EditAsked {
    let (diff, added, removed) = diff_of(tool, input, made);
    EditAsked { call, path, diff, added, removed, editable: made.is_some() && edits::is_text(tool, input), changed: false }
}

/// What an edit changes, for its card: in its file with some lines around, or as its input says.
fn diff_of(tool: &str, input: &Value, made: Option<&Proposal>) -> (String, u32, u32) {
    let diff = match made {
        Some(made) => change::near(&change::lines(&made.before, &made.after), AROUND),
        None if tool == edits::PATCH => input["diff"].as_str().unwrap_or_default().trim_end().to_owned(),
        None => change::of_input(&input.to_string()).map(|change| change.diff).unwrap_or_default(),
    };
    let count = |added: bool| change::runs(&diff).iter().filter(|run| run.added == added).map(|run| run.count as u32).sum();
    let (added, removed) = (count(true), count(false));
    (crate::agent::cut(diff, crate::agent::MAX_OUTPUT_BYTES), added, removed)
}
