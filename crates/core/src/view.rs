//! What the window shows, worked out here so that it can be tested without
//! a window: a thread as a flat list of rows, each small change to the
//! thread as the fewest changes to that list, and the sidebar's order.
//!
//! A row is one block: a paragraph, a code block, a tool call. A reply that
//! streams in changes only its last row, and a list of thousands of rows
//! costs the window only the ones on screen.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::markdown::{Block, blocks, placed_blocks};
use crate::model::{
    ApprovalState, Id, Item, ItemBody, Project, QueuedMessage, RequestState, ThreadState, ToolKind, ToolStatus,
};
use crate::protocol::ThreadView;

/// A tool's output is shown up to this many lines until asked for all.
pub const OUTPUT_LINES: usize = 40;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowKind {
    /// Who the rows below are from.
    Speaker,
    #[default]
    Text,
    Code,
    Rule,
    Thinking,
    Tool,
    /// A tool's input or output, or reasoning's text, under its opened row.
    Detail,
    Question,
    Approval,
    Error,
    Notice,
    /// A message waiting its turn.
    Queued,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRow {
    /// The row's own name: stable while the rows before it in its item
    /// stay as many.
    pub id: String,
    /// The item's (or queued message's) id.
    pub item: String,
    pub kind: RowKind,
    /// 0, or deeper inside an opened subagent.
    pub depth: u32,
    /// Speaker: the name. Text: HTML. Code and Detail: plain text.
    /// Approval: what the tool wants to do. Error, Notice, Queued: the text.
    pub text: String,
    /// Code: its language.
    pub lang: String,
    /// Tool: its title. Detail: "Input" or "Output". Approval: the tool.
    pub title: String,
    /// Tool: running, done, failed. Question: pending, answered, cancelled.
    /// Approval: pending, allowed, denied, cancelled. Queued: held, queued.
    pub status: String,
    /// Tool: command, fileRead, fileChange, search, web, subagent, other.
    pub tool: String,
    /// Tool: lines added and removed; -1 when not known.
    pub added: i32,
    pub removed: i32,
    /// Thinking and Tool: whether there is anything to open, and whether it is.
    pub openable: bool,
    pub open: bool,
    /// Detail: how many lines were cut off; 0 when all are shown.
    pub hidden_lines: u32,
    /// The last row of a message that is still arriving.
    pub streaming: bool,
    /// Question: `{questions, answers}`. Otherwise null.
    pub data: Value,
}

/// One change to a list of rows; a list of these is applied in order.
#[derive(Clone, Debug, PartialEq)]
pub enum RowOp {
    Set(usize, ChatRow),
    Insert(usize, ChatRow),
    Remove(usize),
}

/// A thread as rows, kept up to date change by change.
///
/// The rows of one top-level item (with what is opened under it) are a
/// group; a change re-renders the one group it touches and compares it
/// with what was there, so the cost of a change doesn't grow with the
/// thread.
pub struct ChatView {
    speaker: String,
    items: Vec<Item>,
    /// Where each item is in `items`.
    index: HashMap<Id, usize>,
    /// A tool call's children, in order.
    children: HashMap<Id, Vec<usize>>,
    /// The top-level items, in order.
    tops: Vec<usize>,
    /// How many rows each top-level item's group has.
    counts: Vec<usize>,
    queue: Vec<QueuedMessage>,
    /// Every row: the groups', then the queue's.
    rows: Vec<ChatRow>,
    /// Tool calls and reasoning the user opened.
    opened: HashSet<Id>,
    /// Tool calls whose output is shown whole.
    whole: HashSet<Id>,
}

impl ChatView {
    /// An empty thread. `speaker`: what the agent is called.
    pub fn new(speaker: &str) -> ChatView {
        ChatView::open(speaker, Vec::new(), Vec::new())
    }

    pub fn open(speaker: &str, items: Vec<Item>, queue: Vec<QueuedMessage>) -> ChatView {
        let mut view = ChatView {
            speaker: speaker.into(),
            items: Vec::with_capacity(items.len()),
            index: HashMap::new(),
            children: HashMap::new(),
            tops: Vec::new(),
            counts: Vec::new(),
            queue: Vec::new(),
            rows: Vec::new(),
            opened: HashSet::new(),
            whole: HashSet::new(),
        };
        for item in items {
            view.place(item);
        }
        for group in 0..view.tops.len() {
            let rows = view.render_group(group);
            view.counts.push(rows.len());
            view.rows.extend(rows);
        }
        view.rows.extend(queue.iter().map(queued_row));
        view.queue = queue;
        view
    }

    pub fn rows(&self) -> Vec<ChatRow> {
        self.rows.clone()
    }

    pub fn item_added(&mut self, item: Item) -> Vec<RowOp> {
        if self.index.contains_key(&item.id) {
            return self.item_changed(item);
        }
        let at = self.place(item);
        if self.tops.last() == Some(&at) && self.counts.len() < self.tops.len() {
            self.counts.push(0);
        }
        self.rerender(at)
    }

    pub fn item_changed(&mut self, item: Item) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item.id) else { return Vec::new() };
        // Where it hangs doesn't change.
        self.items[at] = Item { parent: self.items[at].parent, ..item };
        self.rerender(at)
    }

    /// More text for a streaming message or reasoning.
    pub fn text_appended(&mut self, item: Id, delta: &str) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        match &mut self.items[at].body {
            ItemBody::AssistantMessage { text, .. } | ItemBody::Reasoning { text, .. } => text.push_str(delta),
            _ => return Vec::new(),
        }
        self.rerender(at)
    }

    pub fn queue_changed(&mut self, queue: Vec<QueuedMessage>) -> Vec<RowOp> {
        let start = self.rows.len() - self.queue.len();
        let new: Vec<ChatRow> = queue.iter().map(queued_row).collect();
        let ops = diff(&self.rows[start..], &new, start);
        self.rows.truncate(start);
        self.rows.extend(new);
        self.queue = queue;
        ops
    }

    /// Opens or closes a tool call or reasoning.
    pub fn toggle(&mut self, item: Id) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        if !self.openable(at) {
            return Vec::new();
        }
        if !self.opened.remove(&item) {
            self.opened.insert(item);
        }
        self.rerender(at)
    }

    /// Shows all of a tool's output from now on.
    pub fn show_all(&mut self, item: Id) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        self.whole.insert(item);
        self.rerender(at)
    }

    /// A message's Markdown, for copying.
    pub fn markdown_of(&self, item: Id) -> Option<String> {
        match &self.items[*self.index.get(&item)?].body {
            ItemBody::UserMessage { text } | ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        }
    }

    /// Takes an item in, at the end; says where it is.
    fn place(&mut self, item: Item) -> usize {
        let at = self.items.len();
        self.index.insert(item.id, at);
        match item.parent.filter(|parent| self.index.contains_key(parent)) {
            Some(parent) => self.children.entry(parent).or_default().push(at),
            None => self.tops.push(at),
        }
        self.items.push(item);
        at
    }

    /// The top-level item an item is under: itself, if it is one.
    fn top_of(&self, mut at: usize) -> usize {
        while let Some(parent) = self.items[at].parent.and_then(|parent| self.index.get(&parent)) {
            at = *parent;
        }
        at
    }

    /// Renders anew the group the item at `at` is in, and says what that
    /// changes in the rows.
    fn rerender(&mut self, at: usize) -> Vec<RowOp> {
        let Ok(group) = self.tops.binary_search(&self.top_of(at)) else { return Vec::new() };
        let start: usize = self.counts[..group].iter().sum();
        let new = self.render_group(group);
        let old = start..start + self.counts[group];
        let ops = diff(&self.rows[old.clone()], &new, start);
        self.counts[group] = new.len();
        self.rows.splice(old, new);
        ops
    }

    fn render_group(&self, group: usize) -> Vec<ChatRow> {
        let mut rows = Vec::new();
        let before = group.checked_sub(1).map(|before| self.tops[before]);
        self.render(self.tops[group], 0, before, &mut rows);
        rows
    }

    /// Whether there is anything under a row to open.
    fn openable(&self, at: usize) -> bool {
        let item = &self.items[at];
        match &item.body {
            ItemBody::Reasoning { text, .. } => !text.is_empty(),
            ItemBody::ToolCall { input, output, .. } => {
                !input.is_empty() || !output.is_empty() || self.children.get(&item.id).is_some_and(|children| !children.is_empty())
            }
            _ => false,
        }
    }

    /// An item's rows, and under an opened tool call its children's.
    /// `before`: the item before it among its siblings.
    fn render(&self, at: usize, depth: u32, before: Option<usize>, rows: &mut Vec<ChatRow>) {
        let item = &self.items[at];
        let id = item.id.to_string();
        let row = |part: &str, kind: RowKind| ChatRow {
            id: format!("{id}:{part}"),
            item: id.clone(),
            kind,
            depth,
            added: -1,
            removed: -1,
            ..ChatRow::default()
        };
        // One header for a run of the agent's output; inside a subagent, none.
        let speaker = match &item.body {
            ItemBody::UserMessage { .. } => Some("You"),
            body if is_agents(body) && !before.is_some_and(|before| is_agents(&self.items[before].body)) => {
                Some(self.speaker.as_str())
            }
            _ => None,
        };
        if let Some(name) = speaker.filter(|_| depth == 0) {
            rows.push(ChatRow { text: name.into(), ..row("s", RowKind::Speaker) });
        }
        let (openable, open) = (self.openable(at), self.openable(at) && self.opened.contains(&item.id));
        match &item.body {
            ItemBody::UserMessage { text } => markdown_rows(text, false, &row, rows),
            ItemBody::AssistantMessage { text, streaming } => markdown_rows(text, *streaming, &row, rows),
            ItemBody::Reasoning { text, streaming } => {
                rows.push(ChatRow { openable, open, streaming: *streaming, ..row("t", RowKind::Thinking) });
                if open {
                    rows.push(ChatRow { text: text.clone(), ..row("d", RowKind::Detail) });
                }
            }
            ItemBody::ToolCall { tool, title, input, output, status, added, removed } => {
                rows.push(ChatRow {
                    title: title.clone(),
                    status: match status {
                        ToolStatus::Running => "running",
                        ToolStatus::Done => "done",
                        ToolStatus::Failed => "failed",
                    }
                    .into(),
                    tool: match tool {
                        ToolKind::Command => "command",
                        ToolKind::FileRead => "fileRead",
                        ToolKind::FileChange => "fileChange",
                        ToolKind::Search => "search",
                        ToolKind::Web => "web",
                        ToolKind::Subagent => "subagent",
                        ToolKind::Other => "other",
                    }
                    .into(),
                    added: added.map_or(-1, |n| n as i32),
                    removed: removed.map_or(-1, |n| n as i32),
                    openable,
                    open,
                    ..row("t", RowKind::Tool)
                });
                if !open {
                    return;
                }
                if !input.is_empty() {
                    rows.push(ChatRow { title: "Input".into(), text: input.clone(), ..row("in", RowKind::Detail) });
                }
                if !output.is_empty() {
                    let (text, hidden_lines) = if self.whole.contains(&item.id) { (output.clone(), 0) } else { head(output) };
                    rows.push(ChatRow { title: "Output".into(), text, hidden_lines, ..row("out", RowKind::Detail) });
                }
                let children = self.children.get(&item.id).map_or(&[][..], Vec::as_slice);
                for (n, child) in children.iter().enumerate() {
                    self.render(*child, depth + 1, n.checked_sub(1).map(|before| children[before]), rows);
                }
            }
            ItemBody::Question { questions, state, answers, .. } => rows.push(ChatRow {
                status: match state {
                    RequestState::Pending => "pending",
                    RequestState::Answered => "answered",
                    RequestState::Cancelled => "cancelled",
                }
                .into(),
                data: json!({"questions": questions, "answers": answers}),
                ..row("t", RowKind::Question)
            }),
            ItemBody::Approval { tool, summary, state, .. } => rows.push(ChatRow {
                title: tool.clone(),
                text: summary.clone(),
                status: match state {
                    ApprovalState::Pending => "pending",
                    ApprovalState::Allowed => "allowed",
                    ApprovalState::Denied => "denied",
                    ApprovalState::Cancelled => "cancelled",
                }
                .into(),
                ..row("t", RowKind::Approval)
            }),
            ItemBody::Error { message } => rows.push(ChatRow { text: message.clone(), ..row("t", RowKind::Error) }),
            ItemBody::Notice { text } => rows.push(ChatRow { text: text.clone(), ..row("t", RowKind::Notice) }),
        }
    }
}

/// What comes from the agent in the course of its work.
fn is_agents(body: &ItemBody) -> bool {
    matches!(body, ItemBody::AssistantMessage { .. } | ItemBody::Reasoning { .. } | ItemBody::ToolCall { .. })
}

/// A message's Markdown as rows, one a block. The last is marked while the
/// message is still arriving; one that has nothing yet gets an empty row,
/// for the cursor to stand in.
fn markdown_rows(text: &str, streaming: bool, row: &impl Fn(&str, RowKind) -> ChatRow, rows: &mut Vec<ChatRow>) {
    let first = rows.len();
    for (n, block) in blocks(text).into_iter().enumerate() {
        let part = n.to_string();
        rows.push(match block {
            Block::Text { html } => ChatRow { text: html, ..row(&part, RowKind::Text) },
            Block::Code { lang, text } => ChatRow { text, lang, ..row(&part, RowKind::Code) },
            Block::Rule => row(&part, RowKind::Rule),
        });
    }
    if streaming {
        if rows.len() == first {
            rows.push(row("0", RowKind::Text));
        }
        if let Some(last) = rows.last_mut() {
            last.streaming = true;
        }
    }
}

/// The first `OUTPUT_LINES` lines, and how many more there are.
fn head(output: &str) -> (String, u32) {
    let total = output.lines().count();
    if total <= OUTPUT_LINES {
        return (output.to_string(), 0);
    }
    (output.lines().take(OUTPUT_LINES).collect::<Vec<_>>().join("\n"), (total - OUTPUT_LINES) as u32)
}

fn queued_row(message: &QueuedMessage) -> ChatRow {
    let id = message.id.to_string();
    ChatRow {
        id: format!("{id}:q"),
        item: id,
        kind: RowKind::Queued,
        text: message.text.clone(),
        status: if message.held { "held" } else { "queued" }.into(),
        added: -1,
        removed: -1,
        ..ChatRow::default()
    }
}

/// The fewest changes that turn `old` into `new`, for rows that start at
/// `offset` in the whole list: what is the same at both ends is left alone.
fn diff(old: &[ChatRow], new: &[ChatRow], offset: usize) -> Vec<RowOp> {
    let same_start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..].iter().rev().zip(new[same_start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same_start..old.len() - same_end], &new[same_start..new.len() - same_end]);
    let at = offset + same_start;
    let shared = old.len().min(new.len());
    let mut ops: Vec<RowOp> = new[..shared].iter().enumerate().map(|(n, row)| RowOp::Set(at + n, row.clone())).collect();
    ops.extend(new[shared..].iter().enumerate().map(|(n, row)| RowOp::Insert(at + shared + n, row.clone())));
    ops.extend((shared..old.len()).map(|_| RowOp::Remove(at + shared)));
    ops
}

/// A block of a Markdown file in the reader, with the lines it is from.
#[derive(Clone, Debug, PartialEq)]
pub struct ReaderRow {
    /// Text, Code or Rule.
    pub kind: RowKind,
    /// Text: HTML. Code: plain text.
    pub text: String,
    pub lang: String,
    pub first_line: u32,
    pub last_line: u32,
}

/// A Markdown file as the reader shows it.
pub fn reader_rows(source: &str) -> Vec<ReaderRow> {
    placed_blocks(source)
        .into_iter()
        .map(|placed| {
            let (kind, text, lang) = match placed.block {
                Block::Text { html } => (RowKind::Text, html, String::new()),
                Block::Code { lang, text } => (RowKind::Code, text, lang),
                Block::Rule => (RowKind::Rule, String::new(), String::new()),
            };
            ReaderRow { kind, text, lang, first_line: placed.first_line, last_line: placed.last_line }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideKind {
    WorkingHeader,
    /// A working thread, in the section on top.
    Working,
    Project,
    /// An active thread under its project.
    Thread,
    SettledHeader,
    Settled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SideRow {
    pub id: String,
    pub kind: SideKind,
    /// The project's id; empty for the Working header.
    pub project: String,
    /// The thread's id, for a thread's row.
    pub thread: String,
    pub title: String,
    pub needs_user: bool,
    pub failed: bool,
    /// SettledHeader: how many settled threads the project has.
    pub count: u32,
    /// Project and SettledHeader: unfolded.
    pub open: bool,
}

/// What is folded in the sidebar. Projects are open and "Settled" groups
/// closed unless listed here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folds {
    pub closed_projects: BTreeSet<Id>,
    pub open_settled: BTreeSet<Id>,
}

/// The sidebar's rows, top to bottom: what is working, whatever project it
/// is in; then the projects, last used first, each with its active threads
/// and its settled ones folded away.
pub fn sidebar(projects: &[Project], threads: &[ThreadView], folds: &Folds) -> Vec<SideRow> {
    let thread_row = |view: &ThreadView, kind: SideKind, prefix: &str| SideRow {
        id: format!("{prefix}:{}", view.thread.id),
        kind,
        project: view.thread.project.to_string(),
        thread: view.thread.id.to_string(),
        title: view.thread.title.clone(),
        needs_user: view.needs_user,
        failed: view.failed,
        count: 0,
        open: false,
    };
    let header = |id: String, kind: SideKind, project: &str, title: &str, count: usize, open: bool| SideRow {
        id,
        kind,
        project: project.into(),
        thread: String::new(),
        title: title.into(),
        needs_user: false,
        failed: false,
        count: count as u32,
        open,
    };
    let newest_first = |list: &mut Vec<&ThreadView>| {
        list.sort_by_key(|view| (std::cmp::Reverse(view.thread.last_activity_at), view.thread.id));
    };
    let mut rows = Vec::new();

    let mut working: Vec<&ThreadView> = threads
        .iter()
        .filter(|view| view.state == ThreadState::Working && projects.iter().any(|project| project.id == view.thread.project))
        .collect();
    if !working.is_empty() {
        newest_first(&mut working);
        // Those that wait for the user first; the sort is stable.
        working.sort_by_key(|view| !view.needs_user);
        rows.push(header("working".into(), SideKind::WorkingHeader, "", "Working", working.len(), true));
        rows.extend(working.into_iter().map(|view| thread_row(view, SideKind::Working, "working")));
    }

    let mut projects: Vec<&Project> = projects.iter().collect();
    projects.sort_by_key(|project| (std::cmp::Reverse(project.last_used_at), project.id));
    for project in projects {
        let id = project.id.to_string();
        let open = !folds.closed_projects.contains(&project.id);
        rows.push(header(format!("project:{id}"), SideKind::Project, &id, &project.title, 0, open));
        if !open {
            continue;
        }
        let of = |state: ThreadState| -> Vec<&ThreadView> {
            let mut list: Vec<&ThreadView> =
                threads.iter().filter(|view| view.thread.project == project.id && view.state == state).collect();
            newest_first(&mut list);
            list
        };
        rows.extend(of(ThreadState::Active).into_iter().map(|view| thread_row(view, SideKind::Thread, "thread")));
        let settled = of(ThreadState::Settled);
        if !settled.is_empty() {
            let unfolded = folds.open_settled.contains(&project.id);
            rows.push(header(format!("settled:{id}"), SideKind::SettledHeader, &id, "Settled", settled.len(), unfolded));
            if unfolded {
                rows.extend(settled.into_iter().map(|view| thread_row(view, SideKind::Settled, "thread")));
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::thread_at;
    use crate::model::{Question, QuestionOption, Ts};

    fn item(body: ItemBody) -> Item {
        Item { id: Id::new(), thread: Id(uuid::Uuid::nil()), parent: None, created_at: 0, updated_at: 0, body }
    }

    fn child(parent: &Item, body: ItemBody) -> Item {
        Item { parent: Some(parent.id), ..item(body) }
    }

    fn user(text: &str) -> Item {
        item(ItemBody::UserMessage { text: text.into() })
    }

    fn assistant(text: &str, streaming: bool) -> Item {
        item(ItemBody::AssistantMessage { text: text.into(), streaming })
    }

    fn tool(kind: ToolKind, title: &str, input: &str, output: &str) -> ItemBody {
        ItemBody::ToolCall {
            tool: kind,
            title: title.into(),
            input: input.into(),
            output: output.into(),
            status: ToolStatus::Done,
            added: None,
            removed: None,
        }
    }

    fn queued(text: &str, held: bool) -> QueuedMessage {
        QueuedMessage { id: Id::new(), thread: Id(uuid::Uuid::nil()), text: text.into(), held, created_at: 0 }
    }

    fn kinds(rows: &[ChatRow]) -> Vec<RowKind> {
        rows.iter().map(|row| row.kind).collect()
    }

    /// Does to `rows` what the window does with the ops it is handed.
    fn apply(rows: &mut Vec<ChatRow>, ops: Vec<RowOp>) {
        for op in ops {
            match op {
                RowOp::Set(at, row) => rows[at] = row,
                RowOp::Insert(at, row) => rows.insert(at, row),
                RowOp::Remove(at) => {
                    rows.remove(at);
                }
            }
        }
    }

    #[test]
    fn a_conversation_becomes_rows() {
        let items = vec![
            user("hi"),
            item(ItemBody::Reasoning { text: String::new(), streaming: false }),
            item(tool(ToolKind::Command, "ls", "", "a")),
            assistant("ok\n\n```rs\nx\n```", false),
        ];
        let view = ChatView::open("Claude", items.clone(), vec![]);
        let rows = view.rows();
        use RowKind::*;
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Thinking, Tool, Text, Code]);
        assert_eq!((rows[0].text.as_str(), rows[2].text.as_str()), ("You", "Claude"));
        assert_eq!(rows[1].text, "<p>hi</p>");
        assert!(!rows[3].openable && !rows[3].open);
        assert_eq!((rows[4].title.as_str(), rows[4].status.as_str(), rows[4].tool.as_str()), ("ls", "done", "command"));
        assert_eq!((rows[4].added, rows[4].removed, rows[4].openable), (-1, -1, true));
        assert_eq!((rows[6].lang.as_str(), rows[6].text.as_str()), ("rs", "x\n"));
        assert!(rows.iter().all(|row| row.depth == 0 && !row.streaming));
        // Every row knows its item, and no two rows share a name.
        assert_eq!(rows[5].item, items[3].id.to_string());
        let names: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(names.len(), rows.len());
    }

    #[test]
    fn streaming_touches_only_the_last_row() {
        let mut items = Vec::new();
        for n in 0..100 {
            items.push(user(&format!("question {n}")));
            items.push(assistant(&format!("answer {n}\n\nwith `code`"), false));
        }
        let last = assistant("hello", true);
        items.push(user("and now?"));
        items.push(last.clone());
        let mut view = ChatView::open("Claude", items, vec![]);
        let before = view.rows().len();
        assert!(view.rows()[before - 1].streaming);

        let ops = view.text_appended(last.id, " more");
        assert!(
            matches!(ops.as_slice(), [RowOp::Set(at, row)] if *at == before - 1 && row.streaming && row.text == "<p>hello more</p>"),
            "{ops:?}"
        );
        // A new block starts: the old last row stops being the streaming one.
        let ops = view.text_appended(last.id, "\n\n```py\nprint(1");
        assert!(
            matches!(ops.as_slice(), [RowOp::Set(at, was_last), RowOp::Insert(next, row)]
                if *at == before - 1 && !was_last.streaming && *next == before && row.kind == RowKind::Code && row.streaming),
            "{ops:?}"
        );
        // The message is done.
        let done = Item { body: ItemBody::AssistantMessage { text: "hello more\n\n```py\nprint(1)\n```".into(), streaming: false }, ..last };
        let ops = view.item_changed(done);
        assert!(matches!(ops.as_slice(), [RowOp::Set(at, row)] if *at == before && !row.streaming && row.text == "print(1)\n"), "{ops:?}");
    }

    #[test]
    fn a_message_with_nothing_yet_still_has_a_row() {
        let mut view = ChatView::new("Claude");
        let empty = assistant("", true);
        let ops = view.item_added(empty.clone());
        assert_eq!(ops.len(), 2);
        assert_eq!(kinds(&view.rows()), [RowKind::Speaker, RowKind::Text]);
        assert!(view.rows()[1].streaming && view.rows()[1].text.is_empty());
        // Done with nothing said: its row goes; the header stays for what the agent does next.
        let ops = view.item_changed(Item { body: ItemBody::AssistantMessage { text: String::new(), streaming: false }, ..empty });
        assert_eq!(ops, [RowOp::Remove(1)]);
        assert_eq!(kinds(&view.rows()), [RowKind::Speaker]);
    }

    #[test]
    fn ops_replayed_on_the_old_rows_give_the_new_rows() {
        let agent = item(tool(ToolKind::Subagent, "Find it", "{}", &"line\n".repeat(100)));
        let inner = child(&agent, tool(ToolKind::Command, "grep x", "{\"command\": \"grep x\"}", "found"));
        let reply = assistant("", true);
        let thinking = item(ItemBody::Reasoning { text: "hm".into(), streaming: false });
        let mut view = ChatView::open("Claude", vec![user("go"), thinking.clone()], vec![]);
        let mut rows = view.rows();
        let check = |view: &ChatView, rows: &mut Vec<ChatRow>, ops: Vec<RowOp>, what: &str| {
            apply(rows, ops);
            assert_eq!(*rows, view.rows(), "after {what}");
        };
        let ops = view.item_added(agent.clone());
        check(&view, &mut rows, ops, "a tool call");
        let ops = view.toggle(agent.id);
        check(&view, &mut rows, ops, "opening it");
        let ops = view.item_added(inner.clone());
        check(&view, &mut rows, ops, "a child while open");
        let ops = view.item_added(child(&agent, assistant("inner answer", false).body));
        check(&view, &mut rows, ops, "another child");
        let ops = view.show_all(agent.id);
        check(&view, &mut rows, ops, "showing all the output");
        let ops = view.queue_changed(vec![queued("next", false)]);
        check(&view, &mut rows, ops, "a queued message");
        let ops = view.item_added(reply.clone());
        check(&view, &mut rows, ops, "a reply beginning, above the queue");
        let ops = view.text_appended(reply.id, "# Head\n\ntext");
        check(&view, &mut rows, ops, "text");
        let ops = view.text_appended(reply.id, " more\n\n- a\n- b\n\n```sh\nls");
        check(&view, &mut rows, ops, "more text");
        let ops = view.toggle(thinking.id);
        check(&view, &mut rows, ops, "opening the reasoning");
        let ops = view.toggle(agent.id);
        check(&view, &mut rows, ops, "closing the tool call");
        let ops = view.item_changed(Item { body: ItemBody::AssistantMessage { text: "short".into(), streaming: false }, ..reply });
        check(&view, &mut rows, ops, "the reply ending shorter");
        let ops = view.queue_changed(vec![queued("next", true), queued("then", true)]);
        check(&view, &mut rows, ops, "the queue held");
        let ops = view.queue_changed(vec![]);
        check(&view, &mut rows, ops, "the queue emptied");
        let ops = view.item_added(item(ItemBody::Notice { text: "Stopped.".into() }));
        check(&view, &mut rows, ops, "a notice");
        let ops = view.toggle(Id::new());
        check(&view, &mut rows, ops, "toggling nothing");
        assert_eq!(rows.last().map(|row| (row.kind, row.text.as_str())), Some((RowKind::Notice, "Stopped.")));
    }

    #[test]
    fn a_tool_row_opens_to_input_output_and_children() {
        let output: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let agent = item(tool(ToolKind::Subagent, "Find it", "{\"prompt\": \"x\"}", &output));
        let children = vec![child(&agent, tool(ToolKind::Command, "grep x", "", "")), child(&agent, assistant("found it", false).body)];
        let mut view = ChatView::open("Claude", [vec![agent.clone()], children].concat(), vec![]);
        use RowKind::*;
        assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
        assert!(view.rows()[1].openable && !view.rows()[1].open);

        view.toggle(agent.id);
        let rows = view.rows();
        assert_eq!(kinds(&rows), [Speaker, Tool, Detail, Detail, Tool, Text]);
        assert!(rows[1].open);
        assert_eq!((rows[2].title.as_str(), rows[2].text.as_str(), rows[2].hidden_lines), ("Input", "{\"prompt\": \"x\"}", 0));
        assert_eq!((rows[3].title.as_str(), rows[3].text.lines().count(), rows[3].hidden_lines), ("Output", 40, 60));
        assert!(rows[3].text.starts_with("line 1\n") && rows[3].text.ends_with("line 40"));
        // The subagent's own doings, one step in, under one header of their own... none: they follow their tool row.
        assert_eq!((rows[4].depth, rows[5].depth, rows[2].depth), (1, 1, 0));
        assert!(!rows[4].openable);

        view.show_all(agent.id);
        let rows = view.rows();
        assert_eq!((rows[3].text.lines().count(), rows[3].hidden_lines), (100, 0));

        view.toggle(agent.id);
        assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
        // Opened again, the output is still shown whole.
        view.toggle(agent.id);
        assert_eq!(view.rows()[3].hidden_lines, 0);
    }

    #[test]
    fn reasoning_opens_only_when_it_has_text() {
        let (empty, full) = (
            item(ItemBody::Reasoning { text: String::new(), streaming: false }),
            item(ItemBody::Reasoning { text: "because".into(), streaming: false }),
        );
        let mut view = ChatView::open("Claude", vec![empty.clone(), full.clone()], vec![]);
        assert!(view.toggle(empty.id).is_empty());
        view.toggle(full.id);
        let rows = view.rows();
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Thinking, RowKind::Thinking, RowKind::Detail]);
        assert_eq!((rows[2].openable, rows[2].open, rows[3].text.as_str()), (true, true, "because"));
    }

    #[test]
    fn consecutive_agent_output_has_one_speaker_row() {
        let view = ChatView::open(
            "Claude",
            vec![
                user("a"),
                assistant("one", false),
                item(tool(ToolKind::Command, "ls", "", "")),
                assistant("two", false),
                item(ItemBody::Notice { text: "Stopped.".into() }),
                assistant("three", false),
                user("b"),
                user("c"),
            ],
            vec![],
        );
        use RowKind::*;
        assert_eq!(
            kinds(&view.rows()),
            [Speaker, Text, Speaker, Text, Tool, Text, Notice, Speaker, Text, Speaker, Text, Speaker, Text]
        );
    }

    #[test]
    fn questions_approvals_and_errors() {
        let question = Question {
            question: "Tea or coffee?".into(),
            header: "Drink".into(),
            options: vec![QuestionOption { label: "Tea".into(), description: "Leaves".into() }],
            multi_select: true,
        };
        let view = ChatView::open(
            "Claude",
            vec![
                item(ItemBody::Question {
                    request: "r1".into(),
                    questions: vec![question],
                    state: RequestState::Answered,
                    answers: [("Tea or coffee?".to_string(), vec!["Tea".to_string()])].into(),
                }),
                item(ItemBody::Approval {
                    request: "r2".into(),
                    tool: "Bash".into(),
                    summary: "rm -rf x".into(),
                    state: ApprovalState::Pending,
                }),
                item(ItemBody::Error { message: "boom".into() }),
            ],
            vec![],
        );
        let rows = view.rows();
        assert_eq!(kinds(&rows), [RowKind::Question, RowKind::Approval, RowKind::Error]);
        assert_eq!(rows[0].status, "answered");
        assert_eq!(rows[0].data["questions"][0]["multiSelect"], true);
        assert_eq!(rows[0].data["questions"][0]["options"][0]["label"], "Tea");
        assert_eq!(rows[0].data["answers"]["Tea or coffee?"][0], "Tea");
        assert_eq!((rows[1].title.as_str(), rows[1].text.as_str(), rows[1].status.as_str()), ("Bash", "rm -rf x", "pending"));
        assert_eq!(rows[2].text, "boom");
    }

    #[test]
    fn queued_rows_come_last_and_say_held() {
        let (first, second) = (queued("first", false), queued("second", true));
        let mut view = ChatView::open("Claude", vec![user("a")], vec![first.clone(), second]);
        let rows = view.rows();
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Text, RowKind::Queued, RowKind::Queued]);
        assert_eq!((rows[2].text.as_str(), rows[2].status.as_str(), rows[2].item.as_str()), ("first", "queued", first.id.to_string().as_str()));
        assert_eq!(rows[3].status, "held");
        // What is added to the thread goes above them.
        view.item_added(assistant("reply", false));
        assert_eq!(kinds(&view.rows())[2..], [RowKind::Speaker, RowKind::Text, RowKind::Queued, RowKind::Queued]);
    }

    #[test]
    fn copy_gives_the_markdown_source() {
        let (said, reply, call) = (user("**hi**"), assistant("# Yes\n\n`x`", false), item(tool(ToolKind::Command, "ls", "", "")));
        let view = ChatView::open("Claude", vec![said.clone(), reply.clone(), call.clone()], vec![]);
        assert_eq!(view.markdown_of(reply.id).as_deref(), Some("# Yes\n\n`x`"));
        assert_eq!(view.markdown_of(said.id).as_deref(), Some("**hi**"));
        assert_eq!(view.markdown_of(call.id), None);
        assert_eq!(view.markdown_of(Id::new()), None);
    }

    fn project(title: &str, used: Ts) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/p".into(), created_at: 0, last_used_at: used }
    }

    fn thread(project: &Project, title: &str, active: Ts, state: ThreadState, needs_user: bool) -> ThreadView {
        let mut thread = thread_at(active);
        thread.project = project.id;
        thread.title = title.into();
        ThreadView { thread, state, needs_user, failed: false }
    }

    fn shape(rows: &[SideRow]) -> Vec<(SideKind, &str)> {
        rows.iter().map(|row| (row.kind, row.title.as_str())).collect()
    }

    #[test]
    fn the_sidebar_order() {
        let (a, b) = (project("A", 10), project("B", 20));
        let threads = vec![
            thread(&a, "a old", 1, ThreadState::Active, false),
            thread(&a, "a asks", 2, ThreadState::Working, true),
            thread(&b, "b busy", 9, ThreadState::Working, false),
            thread(&a, "a new", 5, ThreadState::Active, false),
            thread(&a, "s1", 3, ThreadState::Settled, false),
            thread(&a, "s3", 7, ThreadState::Settled, false),
            thread(&a, "s2", 4, ThreadState::Settled, false),
        ];
        let projects = vec![a.clone(), b.clone()];
        use SideKind::*;
        let rows = sidebar(&projects, &threads, &Folds::default());
        assert_eq!(
            shape(&rows),
            [
                (WorkingHeader, "Working"),
                (Working, "a asks"),
                (Working, "b busy"),
                (Project, "B"),
                (Project, "A"),
                (Thread, "a new"),
                (Thread, "a old"),
                (SettledHeader, "Settled"),
            ]
        );
        assert!(rows[1].needs_user && !rows[2].needs_user);
        assert_eq!((rows[7].count, rows[7].open, rows[7].project.as_str()), (3, false, a.id.to_string().as_str()));
        assert!(rows[3].open && rows[4].open);
        assert_eq!(rows[5].thread, threads[3].thread.id.to_string());
        let names: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(names.len(), rows.len());

        let folds = Folds { open_settled: [a.id].into(), ..Folds::default() };
        let rows = sidebar(&projects, &threads, &folds);
        assert_eq!(shape(&rows)[7..], [(SettledHeader, "Settled"), (Settled, "s3"), (Settled, "s2"), (Settled, "s1")]);
        assert!(rows[7].open);

        let folds = Folds { closed_projects: [a.id].into(), open_settled: [a.id].into() };
        let rows = sidebar(&projects, &threads, &folds);
        assert_eq!(shape(&rows)[3..], [(Project, "B"), (Project, "A")]);
        assert!(!rows[4].open);
    }

    #[test]
    fn no_working_section_when_nothing_works() {
        let a = project("A", 1);
        let rows = sidebar(&[a.clone()], &[thread(&a, "t", 1, ThreadState::Active, false)], &Folds::default());
        assert_eq!(shape(&rows), [(SideKind::Project, "A"), (SideKind::Thread, "t")]);
        assert!(sidebar(&[], &[], &Folds::default()).is_empty());
        // A thread whose project is gone isn't shown.
        let stray = thread(&project("gone", 1), "x", 1, ThreadState::Active, false);
        assert_eq!(shape(&sidebar(&[a], &[stray], &Folds::default())), [(SideKind::Project, "A")]);
    }

    #[test]
    fn reader_rows_know_their_lines() {
        let rows = reader_rows("# T\n\npara\nmore\n\n```rs\nx\n```\n\n---\n");
        assert_eq!(
            rows.iter().map(|r| (r.kind, r.first_line, r.last_line)).collect::<Vec<_>>(),
            [(RowKind::Text, 1, 1), (RowKind::Text, 3, 4), (RowKind::Code, 6, 8), (RowKind::Rule, 10, 10)]
        );
        assert_eq!((rows[2].lang.as_str(), rows[2].text.as_str()), ("rs", "x\n"));
        assert_eq!(rows[0].text, "<h1>T</h1>");
        assert!(reader_rows("").is_empty());
    }

    #[test]
    fn folds_are_kept_as_json() {
        let folds = Folds { closed_projects: [Id::new()].into(), open_settled: [Id::new()].into() };
        let text = serde_json::to_string(&folds).unwrap();
        assert!(text.contains("closedProjects"));
        assert_eq!(serde_json::from_str::<Folds>(&text).unwrap(), folds);
        assert_eq!(serde_json::from_str::<Folds>("{}").unwrap(), Folds::default());
    }
}
