//! What the window hears from the service's thread, and what it knows of threads.

use std::path::PathBuf;
use std::sync::Mutex;

use kapelle_core::model::{Id, Item, ItemBody, QueuedMessage};
use kapelle_core::protocol::{Event, FileBody};
use kapelle_core::window::chat::{ChatView, Known};
use kapelle_core::window::reader::ReaderRow;

use crate::instance;

pub(crate) enum UiEvent {
    Service(Event),
    /// The same from the paired computer with this key.
    Computer { key: String, event: Box<UiEvent> },
    /// A thread was read: its rows, built where they were read.
    Opened { thread: Id, view: Box<ChatView> },
    /// A file was read: what the service said, and for a Markdown file
    /// its rows, built where it was read.
    File {
        request: Id,
        path: PathBuf,
        display: String,
        line: Option<u32>,
        markdown: bool,
        body: FileBody,
        rows: Vec<ReaderRow>,
    },
    /// Another Kapelle on this data started, with a request.
    Instance(instance::Request),
}

/// `thread`'s rows, built on the service's thread when it was read, so that
/// opening a long thread doesn't hold up the window; with what the window
/// knows of it (`Win::known_open`), so that they needn't be built again on
/// its thread. Should that have changed by the time they are taken in,
/// what changed is rendered anew there. `earlier`: the thread has rows before these.
pub(crate) fn opened(known_open: &Mutex<Option<(Id, Known)>>, thread: Id, items: Vec<Item>, queue: Vec<QueuedMessage>, earlier: bool) -> UiEvent {
    let known = match &*known_open.lock().unwrap() {
        Some((open, known)) if *open == thread => known.clone(),
        _ => Known::default(),
    };
    UiEvent::Opened { thread, view: Box::new(ChatView::open_end(known, items, queue, earlier)) }
}

/// Whether an item asks the user something: a question or an approval.
pub(crate) fn asks(body: &ItemBody) -> bool {
    matches!(body, ItemBody::Question { .. } | ItemBody::Approval { .. })
}

pub(crate) fn id(text: &str) -> Option<Id> {
    text.parse().ok()
}

/// A command Kapelle carries out itself, so that what it shows stays true.
#[derive(Debug, PartialEq)]
pub(crate) enum Local {
    Model(String),
    Effort(String),
    Clear,
    Rename(String),
}

/// `text` as one of the commands Kapelle carries out itself, if it is one.
pub(crate) fn local_command(text: &str) -> Option<Local> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    let (name, argument) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(name, argument)| (name, argument.trim()));
    let argument = argument.to_string();
    match name {
        "model" => Some(Local::Model(argument)),
        "effort" => Some(Local::Effort(argument)),
        "clear" if argument.is_empty() => Some(Local::Clear),
        "rename" => Some(Local::Rename(argument)),
        _ => None,
    }
}

/// Cuts `text` to its last `max` bytes or a few fewer, between characters.
pub(crate) fn keep_tail(text: &mut String, max: usize) {
    if text.len() > max {
        let cut = text.ceil_char_boundary(text.len() - max);
        text.drain(..cut);
    }
}

/// Threads opened with "+" and not sent to yet, by project (Scratch's by
/// profile). "+" on the same project gives the same thread again, so that
/// what was typed for it before looking elsewhere is still its draft.
#[derive(Default)]
pub(crate) struct NewThreads {
    pub(crate) by_project: std::collections::HashMap<Id, Id>,
}

impl NewThreads {
    /// The thread "+" opens in `project`. `exists`: whether a thread has
    /// been sent to, and so is no longer new.
    pub(crate) fn for_project(&mut self, project: Id, exists: impl Fn(Id) -> bool) -> Id {
        match self.by_project.get(&project) {
            Some(thread) if !exists(*thread) => *thread,
            _ => {
                let thread = Id::new();
                self.by_project.insert(project, thread);
                thread
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_thread_keeps_its_id_until_it_is_sent_to() {
        let (a, b) = (Id::new(), Id::new());
        let mut pending = NewThreads::default();
        let first = pending.for_project(a, |_| false);
        // "+" again on the same project, after looking elsewhere: the same thread, so its draft is still there.
        assert_eq!(pending.for_project(a, |_| false), first);
        // Another project has its own.
        assert_ne!(pending.for_project(b, |_| false), first);
        // Once it was sent to, it is a thread like any other, and "+" starts a fresh one.
        let next = pending.for_project(a, |thread| thread == first);
        assert_ne!(next, first);
        assert_eq!(pending.for_project(a, |thread| thread == first), next);
    }

    #[test]
    fn commands_kapelle_carries_out_itself() {
        assert_eq!(local_command("/model opus"), Some(Local::Model("opus".into())));
        assert_eq!(local_command("  /model  "), Some(Local::Model(String::new())));
        assert_eq!(local_command("/effort High"), Some(Local::Effort("High".into())));
        assert_eq!(local_command("/clear"), Some(Local::Clear));
        assert_eq!(local_command("/rename Fix the  list"), Some(Local::Rename("Fix the  list".into())));
        // Everything else goes to the agent.
        for text in ["/compact", "/context", "/clear the cache please", "model opus", "say /model", "/modelx"] {
            assert_eq!(local_command(text), None, "{text}");
        }
    }
}
