//! Who has which thread open: the window and each remote client, and what each is shown of it.

use super::*;

impl Service {
    /// `client` shows this thread now: here is all of it, or with `rows` its last rows.
    pub(in crate::service) fn open_thread(&mut self, client: ClientId, thread: Id, rows: Option<usize>) {
        // Text gathered for others showing it goes to them first: what this client gets is
        // whole, and theirs isn't cut.
        self.flush();
        self.sink.view(client, Some(thread));
        self.thread_shown();
        let mut items = self.items_now(thread);
        // What looks unfinished and has no process behind it was left that
        // way by a Kapelle that ended without the chance to tidy up (a
        // crash, a logout): nothing more will come for it.
        let now = self.clock.now();
        let behind = self.live.get(&thread).and_then(|live| live.session.as_ref());
        let mut left_over = false;
        for item in &mut items {
            if behind.is_none_or(|session| !session.active.contains_key(&item.id)) && bring_to_rest(&mut item.body, false) {
                item.updated_at = now;
                self.sink.check(self.store.update_item(item));
                left_over = true;
            }
        }
        if left_over {
            let notice = Item {
                id: Id::new(),
                thread,
                parent: None,
                created_at: now,
                updated_at: now,
                body: ItemBody::notice("Kapelle ended while this was running."),
            };
            self.sink.check(self.store.append_item(&notice));
            items.push(notice);
        }
        let queue = self.sink.check(self.store.queue(thread)).unwrap_or_default();
        let (items, earlier) = match rows {
            Some(rows) => page(items, None, rows),
            None => (items, false),
        };
        self.sink.emit_to(client, Event::ThreadOpened { thread, items, queue, earlier });
        self.emit_background(thread);
        self.emit_secrets(thread);
    }

    /// `rows` of the thread's rows before `before`'s, or its last, for `client` alone; what it
    /// shows stays.
    pub(in crate::service) fn read_items(&mut self, client: ClientId, thread: Id, before: Option<Id>, rows: usize) {
        // Text gathered for those showing it goes first: what this read has of it, they have too.
        self.flush();
        let (items, earlier) = page(self.items_now(thread), before, rows);
        self.sink.emit_to(client, Event::ItemsRead { thread, items, earlier });
    }

    /// The item `id` of the thread and those right under it, for `client` alone.
    pub(in crate::service) fn read_item(&mut self, client: ClientId, thread: Id, id: Id) {
        self.flush();
        let kept = self.sink.check(self.store.item_and_under(thread, id)).unwrap_or_default();
        let mut items = self.as_now(thread, kept);
        items.sort_by_key(|item| item.id != id);
        // Without the item itself, there is nothing for those under it to go under.
        if items.first().is_some_and(|item| item.id != id) {
            items.clear();
        }
        self.sink.emit_to(client, Event::ItemRead { thread, items });
    }

    /// The thread's items as they are now.
    fn items_now(&self, thread: Id) -> Vec<Item> {
        let items = self.sink.check(self.store.items(thread)).unwrap_or_default();
        self.as_now(thread, items)
    }

    /// `items` of the thread as they are now: what still changes is newer in memory than saved.
    fn as_now(&self, thread: Id, mut items: Vec<Item>) -> Vec<Item> {
        if let Some(session) = self.live.get(&thread).and_then(|live| live.session.as_ref()) {
            for item in &mut items {
                if let Some(newer) = session.active.get(&item.id) {
                    *item = newer.clone();
                }
            }
        }
        items
    }

    /// Tells the window what a thread's agent runs in the background now, and which of its
    /// Kapelle tasks run or wait.
    pub(in crate::service) fn emit_background(&self, thread: Id) {
        let mut tasks = self.live.get(&thread).and_then(|live| live.session.as_ref()).map(|session| session.tasks.clone()).unwrap_or_default();
        tasks.extend(self.task_rows(thread));
        self.emit(Event::Background { thread, tasks });
    }

    /// `client` shows no thread now.
    pub(in crate::service) fn close_thread_for(&mut self, client: ClientId) {
        self.flush();
        self.sink.view(client, None);
        self.thread_shown();
    }
}

/// The `rows` rows of `items` (in order) that end before the row of `before` (`None`: at the end),
/// each with the items under it, and whether rows come before them. A row is an item whose parent
/// isn't in the thread; an unknown `before` gives none.
pub(crate) fn page(items: Vec<Item>, before: Option<Id>, rows: usize) -> (Vec<Item>, bool) {
    let at: HashMap<Id, usize> = items.iter().enumerate().map(|(index, item)| (item.id, index)).collect();
    // Each item's row: the item it is under, however deep, that has no parent here.
    let row: Vec<usize> = (0..items.len())
        .map(|index| {
            let mut top = index;
            // At most as many steps as there are items: a loop of parents ends too.
            for _ in 0..items.len() {
                match items[top].parent.and_then(|parent| at.get(&parent)) {
                    Some(&parent) if parent != top => top = parent,
                    _ => break,
                }
            }
            top
        })
        .collect();
    let tops: Vec<usize> = (0..items.len()).filter(|&index| row[index] == index).collect();
    let end = match before {
        None => tops.len(),
        Some(before) => match at.get(&before).and_then(|&index| tops.iter().position(|&top| top == row[index])) {
            Some(end) => end,
            None => return (Vec::new(), false),
        },
    };
    let start = end.saturating_sub(rows.max(1));
    let chosen: HashSet<usize> = tops[start..end].iter().copied().collect();
    let page = items.into_iter().enumerate().filter(|(index, _)| chosen.contains(&row[*index])).map(|(_, item)| item).collect();
    (page, start > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemBody;

    fn item(thread: Id, parent: Option<Id>) -> Item {
        Item { id: Id::new(), thread, parent, created_at: 0, updated_at: 0, body: ItemBody::notice("n") }
    }

    /// Rows 0..5, the subagent items 2a and 2b under row 2 (2b after row 3).
    fn thread() -> Vec<Item> {
        let t = Id::new();
        let rows: Vec<Item> = (0..5).map(|_| item(t, None)).collect();
        let a = item(t, Some(rows[2].id));
        let b = item(t, Some(a.id));
        vec![rows[0].clone(), rows[1].clone(), rows[2].clone(), a, rows[3].clone(), b, rows[4].clone()]
    }

    fn ids(items: &[Item]) -> Vec<Id> {
        items.iter().map(|item| item.id).collect()
    }

    #[test]
    fn the_last_rows_come_with_what_is_under_them() {
        let all = thread();
        let (items, earlier) = page(all.clone(), None, 3);
        assert_eq!(ids(&items), ids(&all[2..]));
        assert!(earlier);
        let (items, earlier) = page(all.clone(), None, 5);
        assert_eq!(ids(&items), ids(&all));
        assert!(!earlier);
    }

    #[test]
    fn earlier_rows_end_before_the_row_of_the_item_given() {
        let all = thread();
        // Before row 3, or before 2b, which is under row 2: rows 1 and 2.
        let (items, earlier) = page(all.clone(), Some(all[4].id), 2);
        assert_eq!(ids(&items), ids(&[all[1].clone(), all[2].clone(), all[3].clone(), all[5].clone()]));
        assert!(earlier);
        let (items, earlier) = page(all.clone(), Some(all[5].id), 9);
        assert_eq!(ids(&items), ids(&all[..2]));
        assert!(!earlier);
        // Nothing before the first, and an item not there gives nothing.
        assert_eq!(page(all.clone(), Some(all[0].id), 9), (Vec::new(), false));
        assert_eq!(page(all, Some(Id::new()), 9), (Vec::new(), false));
    }

    #[test]
    fn an_item_whose_parent_is_gone_is_a_row() {
        let all = thread();
        let t = all[0].thread;
        let stray = item(t, Some(Id::new()));
        let mut items = all.clone();
        items.push(stray.clone());
        let (page, _) = page(items, None, 1);
        assert_eq!(ids(&page), vec![stray.id]);
    }
}
