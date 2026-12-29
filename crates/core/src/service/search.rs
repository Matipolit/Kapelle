//! Searching what was said in the threads (`crate::search`), beside the service's own work. Each
//! client has one search at a time: a newer one ends the one before it, which isn't answered.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Internal, Service};
use crate::access::host::ClientId;
use crate::model::Id;
use crate::protocol::{Event, Found};
use crate::search;

impl Service {
    pub(super) fn search_messages(&mut self, client: ClientId, request: Id, text: &str) {
        let newest: Arc<AtomicU64> = self.searches.entry(client).or_default().clone();
        let this = newest.fetch_add(1, Ordering::Relaxed) + 1;
        let (path, words, internal) = (self.paths.database(), search::words_of(text), self.internal.clone());
        crate::task::spawn_blocking(move || {
            let found = search::search(&path, &words, || newest.load(Ordering::Relaxed) == this).unwrap_or_else(|err| {
                log::error!("the messages couldn't be searched: {err}");
                Some(Vec::new())
            });
            if let Some(found) = found {
                let _ = internal.send(Internal::Searched { client, search: this, request, found });
            }
        });
    }

    /// A search of `client`'s is done: told, unless there is a newer one.
    pub(super) fn searched(&mut self, client: ClientId, search: u64, request: Id, found: Vec<Found>) {
        if self.searches.get(&client).is_some_and(|newest| newest.load(Ordering::Relaxed) == search) {
            self.sink.emit_to(client, Event::MessagesFound { request, found });
        }
    }

    /// `client` is gone, and nobody waits for its search.
    pub(super) fn forget_search(&mut self, client: ClientId) {
        if let Some(newest) = self.searches.remove(&client) {
            newest.fetch_add(1, Ordering::Relaxed);
        }
    }
}
