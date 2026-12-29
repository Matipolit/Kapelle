//! "Include message text": the sidebar's filter finding threads by what was said in them. This
//! service and each connected computer with projects shown is asked for its own threads; what they
//! find is kept until the next search's first answer, so that the list doesn't blink as one types.

use std::collections::HashMap;

use kapelle_core::model::Id;
use kapelle_core::protocol::{Command, Found};
use kapelle_core::window::computers::{Origin, Reach};

use super::state::Win;

/// The search the filter last asked for.
#[derive(Default)]
pub struct Search {
    /// The requests not answered yet, one for each computer asked.
    asked: Vec<(Id, Origin)>,
    /// The threads found: by which item, and a line of it.
    said: HashMap<Id, (Id, String)>,
    /// `said` is an older search's still.
    stale: bool,
}

impl Win {
    pub fn set_search_messages(&self, on: bool) {
        self.shown.search_messages.set(on);
        if self.state.borrow().search_messages != on {
            self.state.borrow_mut().search_messages = on;
            self.save_state();
        }
    }

    /// Whether the filter has words to look for in the messages.
    pub fn searches_messages(&self) -> bool {
        self.shown.search_messages.get_untracked() && self.shown.filter.with_untracked(|filter| !filter.trim().is_empty())
    }

    /// Looks for the filter's words in the messages; without any, or not to, forgets what was found.
    pub fn search_messages(&self) {
        if !self.searches_messages() {
            let had = !std::mem::take(&mut *self.search.borrow_mut()).said.is_empty();
            self.shown.searching.set(false);
            if had {
                self.refresh_sidebar();
            }
            return;
        }
        let text = self.shown.filter.get_untracked();
        let mut origins = vec![Origin::Here];
        {
            let kept = self.state.borrow();
            let shown = |key: &str| kept.shown.iter().any(|shown| shown.computer == key);
            origins.extend(self.states.borrow().iter().filter(|state| state.reach == Reach::Connected && shown(&state.key)).map(|state| Origin::Computer(state.key.clone())));
        }
        let asked: Vec<(Id, Origin)> = origins.into_iter().map(|origin| (Id::new(), origin)).collect();
        {
            let mut search = self.search.borrow_mut();
            (search.asked, search.stale) = (asked.clone(), true);
        }
        self.shown.searching.set(true);
        for (request, origin) in asked {
            self.send_to(&origin, Command::SearchMessages { request, text: text.clone() });
        }
    }

    /// A computer answered the search `request`.
    pub(super) fn messages_found(&self, request: Id, found: Vec<Found>) {
        let over = {
            let mut search = self.search.borrow_mut();
            let Some(at) = search.asked.iter().position(|(asked, _)| *asked == request) else { return };
            let (_, origin) = search.asked.remove(at);
            if std::mem::take(&mut search.stale) {
                search.said.clear();
            }
            // Each speaks of its own threads.
            let router = self.router.borrow();
            search.said.extend(found.into_iter().filter(|found| router.thread(found.thread) == origin).map(|found| (found.thread, (found.item, found.line))));
            search.asked.is_empty()
        };
        self.refresh_sidebar();
        if over {
            self.shown.searching.set(false);
        }
    }

    /// Long enough was waited for the answers: nothing more says that it searches, nor is what an
    /// older search found shown any longer. An answer that comes yet is taken all the same.
    pub fn search_waited(&self) {
        {
            let mut search = self.search.borrow_mut();
            if std::mem::take(&mut search.stale) {
                search.said.clear();
            }
        }
        self.refresh_sidebar();
        self.shown.searching.set(false);
    }

    /// The threads found, and a line of what was said in each.
    pub(super) fn said(&self) -> HashMap<Id, String> {
        self.search.borrow().said.iter().map(|(thread, (_, line))| (*thread, line.clone())).collect()
    }

    /// The user picked `thread` in the section of `origin` in the sidebar: one the filter found by
    /// what was said in it is shown there.
    pub fn pick_row(&self, origin: Origin, thread: Id) {
        let item = self.search.borrow().said.get(&thread).map(|(item, _)| *item);
        let was_open = self.open() == Some(thread) && self.open_origin() == origin;
        self.pick_thread(origin, thread);
        if let Some(item) = item {
            self.go_to(item, was_open);
        }
    }

    #[cfg(test)]
    pub fn search_asked(&self, of: &Origin) -> Option<Id> {
        self.search.borrow().asked.iter().find(|(_, origin)| origin == of).map(|(request, _)| *request)
    }
}
