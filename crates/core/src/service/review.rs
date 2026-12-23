//! "Review edits": Claude's edits of a project's files wait for the user, who may change them
//! before they land. The agent asks before each edit (`SessionCommand::Review`); what else it asks
//! by that is answered here, as its permission mode would have it. What an edit would make of its
//! file, and what the user's text answers, is `crate::edits`.

use std::path::Path;

use super::*;
use crate::agent::{Answer, SessionCommand};
use crate::edits::{self, Outcome, Proposal};
use crate::model::{ApprovalState, EditAsked, ItemBody, PermissionMode};
use crate::protocol::{EditAnswer, ProposalBody};
use crate::window::change;

/// An edit that waits: the tool's input as the agent gave it, and the file as it was then.
pub(super) struct EditWait {
    tool: String,
    input: Value,
    before: Option<String>,
}

impl EditWait {
    /// What it would make of `file` as it is now.
    fn made(&self, file: &Path) -> Result<Proposal, String> {
        let made = read(file).and_then(|bytes| edits::propose(&self.tool, &self.input, bytes.as_deref()))?;
        // Claude Code refuses it (tried live), whatever the user made of it.
        if self.tool == "Write" && self.before.as_ref().is_some_and(|before| *before != made.before) {
            return Err("The file changed on the disk since Claude read it, and Claude Code won't write over that. Reject this, and Claude can read the file again.".into());
        }
        Ok(made)
    }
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

impl Service {
    /// Whether `thread`'s edits can be reviewed: by its agent, and as it works on this computer's
    /// files itself.
    pub(super) fn can_review(&self, thread: Id) -> bool {
        self.threads.get(&thread).is_some_and(|known| {
            self.machine_project_of(thread).is_none() && self.adapter(&known.provider).is_some_and(|adapter| adapter.reviews_edits())
        })
    }

    /// Whether `thread`'s edits are to wait for the user.
    pub(super) fn reviews(&self, thread: Id) -> bool {
        self.threads.get(&thread).is_some_and(|known| known.review_edits) && self.can_review(thread)
    }

    /// Whether what `thread`'s agent does now is under review, whatever agent is picked for the next
    /// message.
    pub(super) fn under_review(&self, thread: Id) -> bool {
        match self.live.get(&thread).and_then(|live| live.session.as_ref()) {
            Some(session) => session.reviewed && !session.remote && self.threads.get(&thread).is_some_and(|known| known.review_edits),
            None => self.reviews(thread),
        }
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
        let Some(live) = self.live.get_mut(&thread) else { return };
        live.rest = false;
        if let Some(session) = live.session.as_mut().filter(|session| !session.closing && !session.remote) {
            session.reviewed |= on;
            session.handle.send(SessionCommand::Review(on));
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

    /// Answers what the agent of a thread under review asks only because of that, or makes `body`
    /// an edit that waits. Says whether it answered.
    pub(super) fn answer_for_review(&mut self, thread: Id, body: &mut ItemBody, asked: Asked) -> bool {
        let ItemBody::Approval { request, tool, edit, .. } = body else { return false };
        let Some(known) = self.threads.get(&thread) else { return false };
        let folder = self.folder(known.project, Some(thread)).unwrap_or_default();
        let Some(live) = self.live.get_mut(&thread) else { return false };
        let rest = live.rest;
        // By the session that asks, not by what is picked for the next message.
        let Some(session) = live.session.as_mut().filter(|session| session.reviewed && !session.remote) else { return false };
        let is_edit = edits::is_edit(tool);
        let file = edits::path_of(asked.input).filter(|_| is_edit).map(|path| edits::place(&folder, path));
        let ours = file.as_ref().filter(|file| file.starts_with(edits::place(&folder, "")));
        let waits = known.review_edits && ours.is_some();
        if let Some(file) = ours.filter(|_| waits && !rest) {
            let shown = files::display_path(&edits::place(&folder, ""), file);
            let made = read(file).and_then(|bytes| edits::propose(tool, asked.input, bytes.as_deref()));
            let (diff, added, removed) = diff_of(asked.input, made.as_ref().ok());
            *edit = Some(EditAsked { call: asked.call.and_then(|call| session.keys.get(call).copied()), path: shown, diff, added, removed, editable: made.is_ok(), changed: false });
            session.edits.insert(request.clone(), EditWait { tool: tool.clone(), input: asked.input.clone(), before: made.ok().map(|made| made.before) });
            return false;
        }
        // In Full access it wouldn't have asked, but for what it asks in any mode; and a request
        // may still come on its way as the toggle is turned off.
        let full = session.started_with.1 == PermissionMode::FullAccess && !asked.guarded;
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

    /// The input and place of the edit `item`, if it waits.
    fn waiting_edit(&self, thread: Id, item: Id) -> Option<(String, PathBuf)> {
        let session = self.live.get(&thread)?.session.as_ref()?;
        let ItemBody::Approval { request, edit: Some(_), .. } = &session.active.get(&item)?.body else { return None };
        let folder = self.folder(self.threads.get(&thread)?.project, Some(thread))?;
        let path = edits::path_of(&session.edits.get(request)?.input)?;
        Some((request.clone(), edits::place(&folder, path)))
    }

    /// Tells what the edit `item` would make of its file as it is now.
    pub(super) fn read_proposal(&mut self, thread: Id, item: Id) {
        if let Some((request, file)) = self.waiting_edit(thread, item) {
            self.propose(thread, item, &request, &file, false);
        }
    }

    fn propose(&mut self, thread: Id, item: Id, request: &str, file: &Path, stale: bool) {
        let Some(wait) = self.edit_wait(thread, request) else { return };
        let body = match wait.made(file) {
            Ok(made) => ProposalBody::Text { before: made.before, after: made.after, first_line: made.first_line },
            Err(why) => ProposalBody::None { why },
        };
        self.emit(Event::Proposal { thread, item, stale, body });
    }

    fn edit_wait(&mut self, thread: Id, request: &str) -> Option<&mut EditWait> {
        self.live.get_mut(&thread)?.session.as_mut()?.edits.get_mut(request)
    }

    pub(super) fn answer_edit(&mut self, thread: Id, item: Id, answer: EditAnswer) {
        let Some((request, file)) = self.waiting_edit(thread, item) else { return };
        let (state, answer, version) = match answer {
            EditAnswer::Accept => (ApprovalState::Allowed, Answer::Allow, None),
            EditAnswer::AcceptRest => {
                if let Some(live) = self.live.get_mut(&thread) {
                    live.rest = true;
                }
                (ApprovalState::Allowed, Answer::Allow, None)
            }
            EditAnswer::Reject { why } => {
                let why = why.trim();
                let message = if why.is_empty() { "The user rejected this change.".to_string() } else { format!("The user rejected this change, and says: {why}") };
                (ApprovalState::Denied, Answer::Deny { message }, None)
            }
            EditAnswer::Text { text, before } => {
                let Some(wait) = self.edit_wait(thread, &request) else { return };
                // What someone else wrote to the file since the user was shown it isn't written over.
                let made = match wait.made(&file) {
                    Ok(made) if made.before == before => made,
                    _ => return self.propose(thread, item, &request, &file, true),
                };
                match edits::outcome(&wait.tool, &wait.input, &made, &text) {
                    Outcome::AsWritten => (ApprovalState::Allowed, Answer::Allow, None),
                    Outcome::Kept => (ApprovalState::Denied, Answer::Deny { message: "The user kept the file as it was.".into() }, None),
                    Outcome::Changed(input) => {
                        let version = diff_of(&input, Some(&Proposal { after: text, ..made }));
                        (ApprovalState::Allowed, Answer::Change(input), Some(version))
                    }
                }
            }
        };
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
            session.edits.remove(&request);
        }
    }
}

/// A file's bytes; `None` when there is no such file. `Err` says why it can't be shown.
fn read(file: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::metadata(file) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("The file can't be read: {err}.")),
        Ok(about) if !about.is_file() => Err("It isn't a file.".into()),
        Ok(about) if about.len() > files::read_limit(file) => Err("The file is too large to be shown here.".into()),
        Ok(_) => std::fs::read(file).map(Some).map_err(|err| format!("The file can't be read: {err}.")),
    }
}

/// What an edit changes, for its card: in its file with some lines around, or as its input says.
fn diff_of(input: &Value, made: Option<&Proposal>) -> (String, u32, u32) {
    let diff = match made {
        Some(made) => change::near(&change::lines(&made.before, &made.after), AROUND),
        None => change::of_input(&input.to_string()).map(|change| change.diff).unwrap_or_default(),
    };
    let count = |added: bool| change::runs(&diff).iter().filter(|run| run.added == added).map(|run| run.count as u32).sum();
    let (added, removed) = (count(true), count(false));
    (crate::agent::cut(diff, crate::agent::MAX_OUTPUT_BYTES), added, removed)
}
