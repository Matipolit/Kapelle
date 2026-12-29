//! What the service has for a client and hasn't gone yet. While it waits (for a slow link, or for a
//! connection at all) it is merged: text joins the text before it, a newer version takes the place
//! of an older one, and what a thread's opening shows anew is dropped. What the client ends up
//! with is the same.

use std::collections::VecDeque;

use crate::model::{Id, Item, ItemBody};
use crate::protocol::Event;

#[derive(Default)]
pub struct Outbox {
    events: VecDeque<Event>,
    /// The client shows one thread, and has no use for the opening of one it left.
    one_thread: bool,
}

/// The text of an item that streams.
fn text_of(body: &mut ItemBody) -> Option<&mut String> {
    match body {
        ItemBody::AssistantMessage { text, .. } | ItemBody::Reasoning { text, .. } => Some(text),
        _ => None,
    }
}

fn item_of(event: &mut Event) -> Option<&mut Item> {
    match event {
        Event::ItemAdded { item } | Event::ItemChanged { item } => Some(item),
        _ => None,
    }
}

/// The thread whose items `event` brings anew: nothing is merged into what came before it.
fn brings(event: &Event) -> Option<Id> {
    match event {
        Event::ThreadOpened { thread, .. } | Event::ItemsRead { thread, .. } | Event::ItemRead { thread, .. } => Some(*thread),
        _ => None,
    }
}

/// The thread `event` tells the news of, which opening it tells as well.
fn news_of(event: &Event) -> Option<Id> {
    match event {
        Event::ItemAdded { item } | Event::ItemChanged { item } => Some(item.thread),
        Event::TextAppended { thread, .. } | Event::QueueChanged { thread, .. } => Some(*thread),
        _ => None,
    }
}

/// Whether `new` says all that `old` did, as it is now: `old` needn't go.
fn replaces(new: &Event, old: &Event) -> bool {
    match (new, old) {
        (Event::Sidebar { .. }, Event::Sidebar { .. })
        | (Event::Settings { .. }, Event::Settings { .. })
        | (Event::Providers { .. }, Event::Providers { .. })
        | (Event::Machines { .. }, Event::Machines { .. })
        | (Event::Usage { .. }, Event::Usage { .. }) => true,
        (Event::QueueChanged { thread, .. }, Event::QueueChanged { thread: before, .. })
        | (Event::Background { thread, .. }, Event::Background { thread: before, .. })
        | (Event::Secrets { thread, .. }, Event::Secrets { thread: before, .. }) => thread == before,
        _ => false,
    }
}

fn weigh(event: &Event) -> usize {
    let of_item = |item: &Item| {
        200 + match &item.body {
            ItemBody::ToolCall { title, input, output, .. } => title.len() + input.len() + output.len(),
            ItemBody::UserMessage { text } | ItemBody::AssistantMessage { text, .. } | ItemBody::Reasoning { text, .. } | ItemBody::Notice { text, .. } | ItemBody::JobNote { text, .. } => text.len(),
            _ => 1_000,
        }
    };
    match event {
        Event::ItemAdded { item } | Event::ItemChanged { item } => of_item(item),
        Event::ThreadOpened { items, .. } | Event::ItemsRead { items, .. } | Event::ItemRead { items, .. } => items.iter().map(of_item).sum(),
        Event::TextAppended { delta, .. } => 100 + delta.len(),
        Event::JobOutput { text, .. } => 100 + text.len(),
        Event::Sidebar { threads, projects, .. } => 600 * (threads.len() + projects.len()),
        // Pictures and files, read for whoever asked.
        Event::ImageRead { .. } | Event::FileOpened { .. } | Event::ThreadExported { .. } => 200_000,
        _ => 1_000,
    }
}

impl Outbox {
    pub fn new(one_thread: bool) -> Outbox {
        Outbox { one_thread, ..Outbox::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// About how many bytes what waits is.
    pub fn weight(&self) -> usize {
        self.events.iter().map(weigh).sum()
    }

    /// Whether someone waits for some of it, and not only watches it change.
    pub fn urgent(&self) -> bool {
        self.events.iter().any(|event| {
            !matches!(
                event,
                Event::TextAppended { .. } | Event::JobOutput { .. } | Event::Sidebar { .. } | Event::Usage { .. } | Event::Background { .. } | Event::Machines { .. } | Event::Providers { .. } | Event::Settings { .. }
            )
        })
    }

    pub fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events).into()
    }

    pub fn push(&mut self, event: Event) {
        if let Some(event) = self.merged(event) {
            self.events.push_back(event);
        }
    }

    /// Merges `event` into what waits; what is left of it to add at the end, if anything.
    fn merged(&mut self, mut event: Event) -> Option<Event> {
        match &mut event {
            Event::ThreadOpened { thread, .. } => {
                let (thread, one) = (*thread, self.one_thread);
                self.events.retain(|old| match old {
                    Event::ThreadOpened { thread: before, .. } => !one && *before != thread,
                    old => news_of(old).is_none_or(|of| !one && of != thread),
                });
                Some(event)
            }
            Event::TextAppended { thread, item, delta } => {
                for old in self.events.iter_mut().rev() {
                    match old {
                        Event::TextAppended { item: before, delta: text, .. } if before == item => {
                            text.push_str(delta);
                            return None;
                        }
                        old if brings(old) == Some(*thread) => break,
                        old => {
                            if let Some(text) = item_of(old).filter(|before| before.id == *item).and_then(|before| text_of(&mut before.body)) {
                                text.push_str(delta);
                                return None;
                            }
                        }
                    }
                }
                Some(event)
            }
            Event::ItemChanged { item } => {
                let mut at = self.events.len();
                while at > 0 {
                    at -= 1;
                    let old = &mut self.events[at];
                    if brings(old) == Some(item.thread) {
                        break;
                    }
                    // Its text up to now is in it.
                    if matches!(old, Event::TextAppended { item: before, .. } if *before == item.id) {
                        self.events.remove(at);
                    } else if let Some(before) = item_of(old).filter(|before| before.id == item.id) {
                        *before = item.clone();
                        return None;
                    }
                }
                Some(event)
            }
            Event::JobOutput { thread, job, text } => {
                for old in self.events.iter_mut().rev() {
                    match old {
                        Event::JobOutput { job: before, text: said, .. } if before == job => {
                            said.push_str(text);
                            return None;
                        }
                        old if brings(old) == Some(*thread) => break,
                        _ => {}
                    }
                }
                Some(event)
            }
            _ => {
                // In its place: a sidebar's notifications come after it.
                let after = news_of(&event).and_then(|thread| self.events.iter().rposition(|old| brings(old) == Some(thread))).map_or(0, |at| at + 1);
                match self.events.iter_mut().skip(after).find(|old| replaces(&event, old)) {
                    Some(old) => {
                        *old = event;
                        None
                    }
                    None => Some(event),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{QueuedMessage, ToolKind, ToolStatus};
    use crate::protocol::NotifyKind;

    fn reply(thread: Id, id: Id, text: &str, streaming: bool) -> Item {
        Item { id, thread, parent: None, created_at: 1, updated_at: 1, body: ItemBody::AssistantMessage { text: text.into(), streaming } }
    }

    fn tool(thread: Id, id: Id, output: &str) -> Item {
        let body = ItemBody::ToolCall { tool: ToolKind::Command, title: "ls".into(), input: "ls".into(), output: output.into(), status: ToolStatus::Running, added: None, removed: None };
        Item { id, thread, parent: None, created_at: 1, updated_at: 1, body }
    }

    fn text(thread: Id, item: Id, delta: &str) -> Event {
        Event::TextAppended { thread, item, delta: delta.into() }
    }

    fn opened(thread: Id, items: Vec<Item>) -> Event {
        Event::ThreadOpened { thread, items, queue: Vec::new(), earlier: false }
    }

    fn sidebar(here: Id) -> Event {
        Event::Sidebar { projects: Vec::new(), threads: Vec::new(), scratch: None, here: Some(here) }
    }

    fn merged(events: impl IntoIterator<Item = Event>) -> Vec<Event> {
        let mut outbox = Outbox::default();
        events.into_iter().for_each(|event| outbox.push(event));
        outbox.take()
    }

    #[test]
    fn a_reply_that_waits_is_one_item() {
        let (t, i) = (Id::new(), Id::new());
        assert_eq!(merged([text(t, i, "a"), text(t, i, "b"), text(t, i, "c")]), [text(t, i, "abc")]);
        let added = |text: &str| Event::ItemAdded { item: reply(t, i, text, true) };
        assert_eq!(merged([added(""), text(t, i, "a"), text(t, i, "b")]), [added("ab")]);
        let done = reply(t, i, "ab and the rest", false);
        assert_eq!(merged([added(""), text(t, i, "ab"), Event::ItemChanged { item: done.clone() }]), [Event::ItemAdded { item: done.clone() }]);
        assert_eq!(merged([text(t, i, "ab"), Event::ItemChanged { item: done.clone() }]), [Event::ItemChanged { item: done }]);
    }

    #[test]
    fn the_newest_sidebar_goes_where_the_first_would() {
        let (one, two) = (Id::new(), Id::new());
        let notify = Event::Notify { thread: Id::new(), kind: NotifyKind::Finished, title: "t".into(), body: String::new() };
        assert_eq!(merged([sidebar(one), notify.clone(), sidebar(two)]), [sidebar(two), notify]);
    }

    #[test]
    fn a_thread_opened_anew_takes_the_place_of_its_news() {
        let (t, other, i) = (Id::new(), Id::new(), Id::new());
        let queue = |text: &str| Event::QueueChanged { thread: t, queue: vec![QueuedMessage { id: i, thread: t, text: text.into(), held: false, created_at: 0, note: None }] };
        let open = opened(t, vec![reply(t, i, "ab", true)]);
        let events = [Event::ItemAdded { item: reply(t, i, "", true) }, text(t, i, "ab"), queue("old"), opened(other, Vec::new()), open.clone(), text(t, i, "c"), queue("new")];
        // What came after it isn't merged into what came before.
        assert_eq!(merged(events.clone()), [opened(other, Vec::new()), open.clone(), text(t, i, "c"), queue("new")]);
        // The other thread was left, for a client that shows one.
        let mut outbox = Outbox { one_thread: true, ..Outbox::default() };
        events.into_iter().for_each(|event| outbox.push(event));
        assert_eq!(outbox.take(), [open, text(t, i, "c"), queue("new")]);
    }

    /// Seen in review: what was merged away still counted, and a client away from a busy host lost
    /// its place within minutes.
    #[test]
    fn what_is_replaced_weighs_nothing() {
        let (t, i) = (Id::new(), Id::new());
        let mut outbox = Outbox::default();
        outbox.push(sidebar(t));
        outbox.push(Event::ItemAdded { item: tool(t, i, &"x".repeat(10_000)) });
        let once = outbox.weight();
        for _ in 0..100 {
            outbox.push(sidebar(t));
            outbox.push(Event::ItemChanged { item: tool(t, i, &"x".repeat(10_000)) });
        }
        assert_eq!(outbox.weight(), once);
        outbox.push(text(t, Id::new(), "more"));
        assert!(outbox.weight() > once);
    }

    #[test]
    fn what_is_told_once_stays_in_order() {
        let problem = |text: &str| Event::Problem { message: text.into() };
        let events = [problem("a"), problem("a"), problem("b")];
        assert_eq!(merged(events.clone()), events);
        let mut outbox = Outbox::default();
        outbox.push(text(Id::new(), Id::new(), "a"));
        assert!(!outbox.urgent() && outbox.weight() > 0);
        outbox.push(problem("a"));
        assert!(outbox.urgent());
        outbox.take();
        assert!(outbox.is_empty() && outbox.weight() == 0);
    }

    /// What a client shows after `events`.
    #[derive(Debug, Default, PartialEq)]
    struct Shown {
        open: Option<Id>,
        items: Vec<Item>,
        queue: Vec<QueuedMessage>,
        here: Option<Id>,
        output: String,
        problems: Vec<String>,
    }

    impl Shown {
        fn after(events: impl IntoIterator<Item = Event>) -> Shown {
            let mut shown = Shown::default();
            for event in events {
                match event {
                    Event::ThreadOpened { thread, items, queue, .. } => {
                        (shown.open, shown.items, shown.queue, shown.output) = (Some(thread), items, queue, String::new());
                    }
                    Event::ItemAdded { item } | Event::ItemChanged { item } if shown.open == Some(item.thread) => match shown.items.iter_mut().find(|known| known.id == item.id) {
                        Some(known) => *known = item,
                        None => shown.items.push(item),
                    },
                    Event::TextAppended { item, delta, .. } => {
                        if let Some(text) = shown.items.iter_mut().find(|known| known.id == item).and_then(|known| text_of(&mut known.body)) {
                            text.push_str(&delta);
                        }
                    }
                    Event::QueueChanged { thread, queue } if shown.open == Some(thread) => shown.queue = queue,
                    Event::JobOutput { thread, text, .. } if shown.open == Some(thread) => shown.output.push_str(&text),
                    Event::Sidebar { here, .. } => shown.here = here,
                    Event::Problem { message } => shown.problems.push(message),
                    _ => {}
                }
            }
            shown
        }
    }

    /// Whatever happens while a client is away, it ends up shown what one that was there is.
    #[test]
    fn merged_or_not_it_shows_the_same() {
        let mut seed = 1u64;
        let mut roll = |sides: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % sides
        };
        for _ in 0..2_000 {
            let threads = [Id::new(), Id::new()];
            let mut open = threads[0];
            // As the service has them: each thread's items, streaming ones growing.
            let mut items: [Vec<Item>; 2] = Default::default();
            let mut events = vec![opened(open, Vec::new())];
            for n in 0..roll(40) {
                let at = usize::from(open == threads[1]);
                match roll(10) {
                    0 => {
                        open = threads[roll(2)];
                        events.push(opened(open, items[usize::from(open == threads[1])].clone()));
                    }
                    1 | 2 => {
                        let item = if roll(3) == 0 { tool(open, Id::new(), "") } else { reply(open, Id::new(), "", true) };
                        items[at].push(item.clone());
                        events.push(Event::ItemAdded { item });
                    }
                    3..=6 if !items[at].is_empty() => {
                        let which = roll(items[at].len());
                        let item = &mut items[at][which];
                        let id = item.id;
                        match &mut item.body {
                            ItemBody::AssistantMessage { text: said, streaming: true } => {
                                said.push_str(&format!("{n} "));
                                events.push(text(open, id, &format!("{n} ")));
                            }
                            ItemBody::ToolCall { output, .. } => {
                                output.push_str(&format!("{n} "));
                                events.push(Event::ItemChanged { item: item.clone() });
                            }
                            _ => {}
                        }
                    }
                    7 if !items[at].is_empty() => {
                        let which = roll(items[at].len());
                        if let ItemBody::AssistantMessage { streaming, text } = &mut items[at][which].body {
                            *streaming = false;
                            text.push_str("end");
                            events.push(Event::ItemChanged { item: items[at][which].clone() });
                        }
                    }
                    8 => events.push(Event::QueueChanged { thread: open, queue: vec![QueuedMessage { id: Id::new(), thread: open, text: n.to_string(), held: false, created_at: 0, note: None }] }),
                    9 => events.push(Event::JobOutput { thread: open, job: threads[0], text: format!("{n} ") }),
                    _ => events.push(if roll(2) == 0 { sidebar(Id::new()) } else { Event::Problem { message: n.to_string() } }),
                }
            }
            for one_thread in [false, true] {
                let mut outbox = Outbox { one_thread, ..Outbox::default() };
                events.iter().cloned().for_each(|event| outbox.push(event));
                let mut merged = outbox.take();
                assert!(merged.len() <= events.len());
                // What an opened queue replaced is told by the opening, which here has none.
                merged.shrink_to_fit();
                assert_eq!(Shown::after(merged), Shown::after(events.clone()), "{events:#?}");
            }
        }
    }
}
