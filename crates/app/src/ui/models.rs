//! The list models QML shows: the sidebar, the chat and the reader, each a `Vec` of rows.

use super::*;

// ---- The models' rows

/// A row of the sidebar: see `sidebar::SideRow`. QML reads the fields by
/// these names.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct SideItem {
    pub(super) row_id: String,
    /// `workingHeader`, `working`, `project`, `thread`, `settledHeader`, `settled`.
    pub(super) kind: String,
    pub(super) project: String,
    pub(super) thread: String,
    pub(super) title: String,
    pub(super) needs_user: bool,
    pub(super) failed: bool,
    pub(super) count: i32,
    pub(super) open: bool,
    /// Project and working rows: the project's tile colour; -1 for none.
    pub(super) color: i32,
    /// Working rows: the project's title.
    pub(super) project_title: String,
    /// Project rows: the one kept for scratch chats.
    pub(super) scratch: bool,
    /// Project and working rows: the other machine the project is on; empty
    /// for this computer.
    pub(super) machine: String,
    /// Why that machine is marked: it is disconnected
    /// (`places::machine_away`), or it isn't in the settings; empty when it
    /// isn't.
    pub(super) away: String,
    /// Working rows: `running on {name}` when its jobs there are all it does.
    pub(super) detail: String,
}

impl From<SideRow> for SideItem {
    fn from(row: SideRow) -> SideItem {
        let away = match (row.away, row.unknown_machine) {
            (_, true) => places::UNKNOWN_MACHINE_PROBLEM.to_owned(),
            (true, false) => format!("{} is disconnected", row.machine),
            (false, false) => String::new(),
        };
        SideItem {
            row_id: row.id,
            kind: row.kind.as_str().into(),
            project: row.project,
            thread: row.thread,
            title: row.title,
            needs_user: row.needs_user,
            failed: row.failed,
            count: row.count as i32,
            open: row.open,
            color: row.color,
            project_title: row.project_title,
            scratch: row.scratch,
            machine: row.machine,
            away,
            detail: row.detail,
        }
    }
}

/// A row of the chat: see `chat::ChatRow`.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct ChatItem {
    pub(super) row_id: String,
    pub(super) item: String,
    /// `speaker`, `text`, `code`, `rule`, `thinking`, `tool`, `detail`,
    /// `question`, `approval`, `error`, `notice`, `jobNote`, `queued`,
    /// `turn`, `image`.
    pub(super) kind: String,
    pub(super) depth: i32,
    pub(super) text: String,
    pub(super) lang: String,
    pub(super) title: String,
    pub(super) status: String,
    pub(super) tool: String,
    pub(super) openable: bool,
    pub(super) open: bool,
    pub(super) streaming: bool,
    /// What only some rows have (a model's row holds at most 15 fields),
    /// always an object. Every row: `stripe` (`user`, `agent` or empty) and
    /// `panel` (`top`, `middle`, `bottom`, `only` or empty). Tool: `added`
    /// and `removed`, -1 when not known. Detail: `hiddenLines`. Diff:
    /// `hiddenLines` and `runs`. Question: `questions` and `answers`.
    pub(super) extra: Value,
}

impl From<ChatRow> for ChatItem {
    fn from(row: ChatRow) -> ChatItem {
        ChatItem {
            row_id: row.id,
            item: row.item,
            kind: row.kind.as_str().into(),
            depth: row.depth as i32,
            text: row.text,
            lang: row.lang,
            title: row.title,
            status: row.status,
            tool: row.tool,
            openable: row.openable,
            open: row.open,
            streaming: row.streaming,
            extra: {
                let mut extra = match row.kind {
                    // A subagent's row says so (`subagent`).
                    RowKind::Tool => {
                        let mut extra = row.data.as_object().cloned().unwrap_or_default();
                        extra.insert("added".into(), json!(row.added));
                        extra.insert("removed".into(), json!(row.removed));
                        Value::Object(extra)
                    }
                    RowKind::Detail => json!({"hiddenLines": row.hidden_lines}),
                    RowKind::Diff => json!({"hiddenLines": row.hidden_lines, "runs": row.data}),
                    _ if row.data.is_object() => row.data,
                    _ => json!({}),
                };
                extra["stripe"] = json!(row.stripe.as_str());
                extra["panel"] = json!(row.panel.as_str());
                extra
            },
        }
    }
}

/// A block of a Markdown file in the reader: see `reader::ReaderRow`. It
/// has the chat rows' fields too, as the same QML draws both.
#[derive(QModelItem, Default, Clone, PartialEq)]
pub struct ReaderItem {
    pub(super) row_id: String,
    pub(super) item: String,
    pub(super) kind: String,
    pub(super) depth: i32,
    pub(super) text: String,
    pub(super) lang: String,
    pub(super) title: String,
    pub(super) status: String,
    pub(super) tool: String,
    pub(super) openable: bool,
    pub(super) open: bool,
    pub(super) streaming: bool,
    pub(super) extra: Value,
    /// The lines of the file the block is from.
    pub(super) first_line: i32,
    pub(super) last_line: i32,
}

impl ReaderItem {
    pub(super) fn new(index: usize, row: ReaderRow) -> ReaderItem {
        ReaderItem {
            row_id: index.to_string(),
            kind: row.kind.as_str().into(),
            text: row.text,
            lang: row.lang,
            first_line: row.first_line as i32,
            last_line: row.last_line as i32,
            ..ReaderItem::default()
        }
    }
}

pub(super) trait Keyed {
    fn key(&self) -> &str;
}

impl Keyed for SideItem {
    fn key(&self) -> &str {
        &self.row_id
    }
}

/// `op`, a change to the view's rows, as a change to the chat's, which
/// holds the same `len` rows the other way round.
///
/// The chat is a list laid out from the bottom up with the newest row
/// first. So it opens at its newest row without laying out the rest: a
/// list in reading order has to make a delegate for every row of the
/// thread on its way to the end (they then stay in its pool of delegates
/// to reuse), which made Kapelle's memory grow with every thread opened.
/// And a row arriving or growing at the bottom stays in view by itself.
pub(super) fn newest_first(op: RowOp, len: usize) -> RowOp {
    match op {
        RowOp::Set(at, row) => RowOp::Set(len - 1 - at, row),
        RowOp::Insert(at, row) => RowOp::Insert(len - at, row),
        RowOp::Remove(at) => RowOp::Remove(len - 1 - at),
    }
}

/// A list model backed by a `Vec`, replaced wholesale via `reset`.
pub(super) trait VecModel: QListModelBase {
    fn items(&self) -> &[Self::Item];
    fn stage(&mut self, items: Vec<Self::Item>);
}

/// Brings the model to `new` row by row while the same items are there,
/// perhaps reordered: QML keeps its delegates and scroll position. A
/// different set of items resets the model. (qtcord's.)
pub(super) fn sync_model<M>(model: &mut M, new: Vec<M::Item>)
where
    M: VecModel,
    M::Item: Keyed + PartialEq + Clone,
{
    let old = model.items();
    let mut old_keys: Vec<&str> = old.iter().map(Keyed::key).collect();
    let mut new_keys: Vec<&str> = new.iter().map(Keyed::key).collect();
    old_keys.sort_unstable();
    new_keys.sort_unstable();
    if old_keys != new_keys {
        model.stage(new);
        model.reset();
        return;
    }
    for (index, item) in new.into_iter().enumerate() {
        if model.items()[index].key() != item.key() {
            // Further down, as the keys are the same.
            let from = model.items()[index..].iter().position(|i| i.key() == item.key()).map(|p| p + index);
            if let Some(from) = from {
                model.remove(from);
                model.insert(index, item);
                continue;
            }
        }
        if model.items()[index] != item {
            model.set(index, item);
        }
    }
}

macro_rules! vec_model {
    ($model:ident, $item:ty) => {
        #[derive(Default)]
        pub struct $model {
            items: Vec<$item>,
            staged: Vec<$item>,
        }

        #[qobject(Base = QListModel, NoQmlElement)]
        impl $model {}

        impl QListModel for $model {
            type Item = $item;

            fn len(&self) -> usize {
                self.items.len()
            }
            fn get(&self, index: usize) -> Option<&$item> {
                self.items.get(index)
            }
            fn set_unnotified(&mut self, index: usize, value: $item) -> bool {
                match self.items.get_mut(index) {
                    Some(slot) => {
                        *slot = value;
                        true
                    }
                    None => false,
                }
            }
            fn insert_unnotified(&mut self, index: usize, value: $item) {
                self.items.insert(index, value);
            }
            fn remove_unnotified(&mut self, index: usize) -> $item {
                self.items.remove(index)
            }
            fn reset_unnotified(&mut self) {
                self.items = std::mem::take(&mut self.staged);
            }
        }

        impl VecModel for $model {
            fn items(&self) -> &[$item] {
                &self.items
            }
            fn stage(&mut self, items: Vec<$item>) {
                self.staged = items;
            }
        }
    };
}

vec_model!(SidebarModel, SideItem);
vec_model!(ChatModel, ChatItem);
vec_model!(ReaderModel, ReaderItem);
