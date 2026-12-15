//! What the window shows, worked out here so that it can be tested without
//! a window: a thread as a flat list of rows, each small change to the
//! thread as the fewest changes to that list, and the sidebar's order.
//!
//! A row is one block: a paragraph, a code block, a tool call. A reply that
//! streams in changes only its last row, and a list of thousands of rows
//! costs the window only the ones on screen.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::attachments::attached;
use crate::change;
use crate::markdown::{Block, blocks, placed_blocks};
use crate::model::{
    ApprovalState, Id, Item, ItemBody, Project, QueuedMessage, RequestState, Thread, ThreadState, ToolKind, ToolStatus, Ts,
};
use crate::profiles::{self, Profile};
use crate::protocol::{MachineView, ThreadView};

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
    /// A file change, as the lines it took out and put in, under its
    /// opened row.
    Diff,
    Question,
    Approval,
    Error,
    Notice,
    /// Kapelle's note that jobs on another machine ended, by its title;
    /// opened, what the agent was told.
    JobNote,
    /// A message waiting its turn.
    Queued,
    /// Where a turn begins: a line with its time.
    Turn,
    /// An image on disk an agent showed.
    Image,
    /// The files attached to a user message: `data` is `{files: [{name, size, path}]}`.
    Attached,
}

/// Whose message a row is part of: drawn as a stripe down its left side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stripe {
    #[default]
    None,
    User,
    Agent,
}

/// Where a row is in a panel of the agent's work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Panel {
    /// Not in one.
    #[default]
    None,
    /// Its first row.
    Top,
    Middle,
    /// Its last row.
    Bottom,
    /// Its only row.
    Only,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRow {
    /// The row's own name: stable while the rows before it in its item
    /// stay as many.
    pub id: String,
    /// The item's (or queued message's) id.
    pub item: String,
    pub kind: RowKind,
    /// 0: a subagent's work is in a view of its own, not under its row.
    pub depth: u32,
    /// Speaker: the name. Text: HTML. Code and Detail: plain text. Diff:
    /// each line `+`, `-` or ` ` and the line (an imported one may have a
    /// unified diff's headers too).
    /// Approval: what the tool wants to do. Error, Notice, Queued: the text.
    /// JobNote: `Kapelle · ` and the note's title.
    /// Turn: when it began, in milliseconds since the epoch. Image: its
    /// address as written.
    pub text: String,
    /// Code: its language.
    pub lang: String,
    /// Tool: its title. Detail: "Input" or "Output", or under a JobNote
    /// "What the agent was told". Diff: "Change", or "Change, every
    /// occurrence". Approval: the tool.
    /// Image: its description.
    pub title: String,
    /// Tool: running, done, failed. Question: pending, answered, cancelled.
    /// Approval: pending, allowed, denied, cancelled. Queued: held, queued.
    pub status: String,
    /// Tool: command, fileRead, fileChange, search, web, subagent, other.
    pub tool: String,
    /// Tool: lines added and removed; -1 when not known.
    pub added: i32,
    pub removed: i32,
    /// Thinking, Tool and JobNote: whether there is anything to open, and
    /// whether it is.
    pub openable: bool,
    pub open: bool,
    /// Detail and Diff: how many lines were cut off; 0 when all are shown.
    pub hidden_lines: u32,
    /// The last row of a message that is still arriving.
    pub streaming: bool,
    /// Question: `{questions, answers}`. Diff: the lines it took out and
    /// put in, as `[{first, count, added}]` (`change::runs`). A subagent's
    /// Tool row: `{subagent: true, state, agent, lastTool}`
    /// (`SubagentState`), for the window to show it and open its view.
    /// Otherwise null.
    pub data: Value,
    pub stripe: Stripe,
    pub panel: Panel,
}

/// What a top-level item is in its turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Role {
    /// The user's, or Kapelle's own, or a question: none of the below.
    #[default]
    Other,
    /// What the agent did on the way to its answer.
    Work,
    /// What the agent said: its answer, or what introduces a question.
    Answer,
}

/// How a top-level item's group is laid out, which depends on the items
/// around it in its turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Layout {
    role: Role,
    /// Work that begins a panel, and work that ends one.
    panel_start: bool,
    panel_end: bool,
}

/// How a subagent is, as its row in its parent says: the same for every
/// kind, an agent's own or a Kapelle task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentState {
    /// `running`, `needs the user`, `done`, `failed` or `stopped`.
    pub state: String,
    /// Its agent, as the user knows it, and its model or type when known
    /// (`Codex · gpt-5.5`, `Claude · Explore`).
    pub agent: String,
    /// The title of the tool it used last; empty until it used one.
    pub last_tool: String,
}

impl SubagentState {
    /// What its row's `data` is.
    fn data(&self) -> Value {
        json!({"subagent": true, "state": self.state, "agent": self.agent, "lastTool": self.last_tool})
    }
}

/// The thread's rows as they were when a subagent was shown, kept to be
/// shown again as they are: only what changed meanwhile is rendered anew.
struct Kept {
    rows: Vec<ChatRow>,
    counts: Vec<usize>,
    layouts: Vec<Layout>,
    tail: usize,
    /// The top-level items (by where they are in `items`) whose groups
    /// changed meanwhile.
    stale: BTreeSet<usize>,
    /// Every group changed: the agents' names did.
    all: bool,
}

/// One change to a list of rows; a list of these is applied in order.
#[derive(Clone, Debug, PartialEq)]
pub enum RowOp {
    Set(usize, ChatRow),
    Insert(usize, ChatRow),
    Remove(usize),
}

/// What the agent is called over a thread's time: a thread's agent can be
/// changed, and what each one said stays its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Speakers {
    /// The agents it had before, oldest first: each one's name and when it
    /// was changed from.
    pub until: Vec<(Ts, String)>,
    /// The one it has now.
    pub now: String,
    /// Who wrote the thread's first message, when it wasn't the user: a
    /// task's text is its parent's agent's.
    pub first_message: Option<String>,
}

impl Speakers {
    /// `thread`'s; `name`: what a provider's agent is called.
    pub fn of(thread: &Thread, name: impl Fn(&str) -> String) -> Speakers {
        Speakers { until: thread.switched.iter().map(|switch| (switch.at, name(&switch.from))).collect(), now: name(&thread.provider), first_message: None }
    }

    /// The agent that spoke at `at`: what was said in a change's
    /// millisecond came before it.
    pub fn at(&self, at: Ts) -> &str {
        self.until.iter().find(|(until, _)| *until >= at).map_or(self.now.as_str(), |(_, name)| name.as_str())
    }
}

/// A thread as rows, kept up to date change by change.
///
/// The rows of one top-level item (with what is opened under it) are a
/// group; a change re-renders the one group it touches and compares it
/// with what was there, so the cost of a change doesn't grow with the
/// thread.
///
/// It can be focused on one subagent's call: the rows are then that
/// subagent's, its prompt and then its work, as if they were a thread of
/// their own. Every item is kept either way, so what happens out of sight
/// is there when the focus moves.
pub struct ChatView {
    speakers: Speakers,
    items: Vec<Item>,
    /// Where each item is in `items`.
    index: HashMap<Id, usize>,
    /// A tool call's children, in order.
    children: HashMap<Id, Vec<usize>>,
    /// The thread's top-level items, in order.
    roots: Vec<usize>,
    /// The call whose subagent is shown, if one is.
    focus: Option<Id>,
    /// The items shown at the top level, in order: the thread's, or the
    /// focused call's children.
    tops: Vec<usize>,
    /// How many rows the focused subagent's prompt has (0 in the thread).
    prelude: usize,
    /// How many rows each top-level item's group has.
    counts: Vec<usize>,
    /// How each top-level item's group is laid out.
    layouts: Vec<Layout>,
    /// How many rows come after the groups: the queue's in the thread, the
    /// subagent's answer in its view.
    tail: usize,
    /// The last turn is still running: its answer isn't known yet.
    running: bool,
    queue: Vec<QueuedMessage>,
    /// Every row: the prompt's, the groups', then the tail's.
    rows: Vec<ChatRow>,
    /// The thread's rows while a subagent is shown.
    kept: Option<Kept>,
    /// How the subagents that are Kapelle tasks are, by the call that
    /// started each: the window knows their threads. The agents' own are
    /// seen here, from their calls' children.
    tasks: HashMap<Id, SubagentState>,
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
            speakers: Speakers { now: speaker.into(), ..Speakers::default() },
            items: Vec::with_capacity(items.len()),
            index: HashMap::new(),
            children: HashMap::new(),
            roots: Vec::new(),
            focus: None,
            tops: Vec::new(),
            prelude: 0,
            counts: Vec::new(),
            layouts: Vec::new(),
            tail: 0,
            running: false,
            queue: Vec::new(),
            rows: Vec::new(),
            kept: None,
            tasks: HashMap::new(),
            opened: HashSet::new(),
            whole: HashSet::new(),
        };
        for item in items {
            view.place(item);
        }
        view.queue = queue;
        view.build();
        view
    }

    /// Lays out and renders every row anew, from `tops`.
    fn build(&mut self) {
        self.layouts = vec![Layout::default(); self.tops.len()];
        let mut group = 0;
        while group < self.tops.len() {
            let turn = self.turn_of(group);
            let layouts = self.lay_out(turn.clone());
            self.layouts[turn.clone()].copy_from_slice(&layouts);
            group = turn.end;
        }
        self.rows = self.render_prompt();
        self.prelude = self.rows.len();
        self.counts.clear();
        for group in 0..self.tops.len() {
            let rows = self.render_group(group);
            self.counts.push(rows.len());
            self.rows.extend(rows);
        }
        let tail = self.render_tail();
        self.tail = tail.len();
        self.rows.extend(tail);
    }

    /// Shows one subagent's view, `focus` being the call that started it,
    /// or with `None` the thread's; says whether the view changed, for the
    /// window to take its rows anew. Only an agent's own subagent has a
    /// view here (a task's is its thread): with anything else nothing
    /// changes.
    ///
    /// The thread's rows are kept while a subagent is shown, and shown
    /// again as they were but for what changed meanwhile.
    pub fn set_focus(&mut self, focus: Option<Id>) -> bool {
        if focus == self.focus {
            return false;
        }
        if let Some(call) = focus {
            let Some(&at) = self.index.get(&call) else { return false };
            if !self.focusable(at) {
                return false;
            }
        }
        let was = self.focus;
        self.focus = focus;
        match (was, focus) {
            (None, Some(_)) => {
                self.kept = Some(Kept {
                    rows: std::mem::take(&mut self.rows),
                    counts: std::mem::take(&mut self.counts),
                    layouts: std::mem::take(&mut self.layouts),
                    tail: self.tail,
                    stale: BTreeSet::new(),
                    all: false,
                });
            }
            (Some(_), None) => {
                if let Some(kept) = self.kept.take() {
                    self.restore(kept);
                    return true;
                }
            }
            _ => {}
        }
        self.tops = match focus {
            Some(call) => self.children.get(&call).cloned().unwrap_or_default(),
            None => self.roots.clone(),
        };
        self.build();
        true
    }

    /// The thread's rows again, as kept: the groups that changed while a
    /// subagent was shown, those added, and those laid out otherwise now
    /// are rendered anew, and nothing else.
    fn restore(&mut self, kept: Kept) {
        self.tops = self.roots.clone();
        if kept.all {
            return self.build();
        }
        self.rows = kept.rows;
        self.counts = kept.counts;
        self.layouts = kept.layouts;
        self.prelude = 0;
        self.tail = kept.tail;
        let known = self.counts.len();
        self.counts.resize(self.tops.len(), 0);
        self.layouts.resize(self.tops.len(), Layout::default());
        let mut groups: BTreeSet<usize> = (known..self.tops.len()).collect();
        let mut group = 0;
        while group < self.tops.len() {
            let end = self.turn_of(group).end;
            groups.extend(self.relayout(group));
            group = end;
        }
        groups.extend(kept.stale.iter().filter_map(|root| self.tops.binary_search(root).ok()));
        for group in groups {
            self.rerender_group(group);
        }
        self.rerender_tail();
    }

    /// Whether the call at `at` has a view of its own here: an agent's own
    /// subagent's.
    fn focusable(&self, at: usize) -> bool {
        let item = &self.items[at];
        let own = matches!(&item.body, ItemBody::ToolCall { tool: ToolKind::Subagent, input, .. } if !delegates(input));
        own && !self.tasks.contains_key(&item.id)
    }

    /// The view an item's row is in: the thread's (`Some(None)`), or that of
    /// the agent's own subagent it is under, the nearest; `None` for an item
    /// not known.
    pub fn focus_of(&self, item: Id) -> Option<Option<Id>> {
        let mut at = *self.index.get(&item)?;
        while let Some(&parent) = self.items[at].parent.and_then(|parent| self.index.get(&parent)) {
            if self.focusable(parent) {
                return Some(Some(self.items[parent].id));
            }
            at = parent;
        }
        Some(None)
    }

    /// How the subagent the call `call` started is, as its row says; `None`
    /// for what is no subagent, or a task handed to an agent that didn't
    /// start (`delegate_task` refused).
    pub fn subagent(&self, call: Id) -> Option<SubagentState> {
        self.subagent_at(*self.index.get(&call)?)
    }

    fn subagent_at(&self, at: usize) -> Option<SubagentState> {
        let item = &self.items[at];
        let ItemBody::ToolCall { tool: ToolKind::Subagent, input, status, .. } = &item.body else { return None };
        if let Some(task) = self.tasks.get(&item.id) {
            return Some(task.clone());
        }
        if delegates(input) {
            return None;
        }
        let state = if !self.asks_under(item.id).is_empty() {
            "needs the user"
        } else {
            match status {
                ToolStatus::Running => "running",
                ToolStatus::Done => "done",
                ToolStatus::Failed => "failed",
            }
        };
        let children = self.children.get(&item.id).map_or(&[][..], Vec::as_slice);
        let last_tool = children.iter().rev().find_map(|child| match &self.items[*child].body {
            ItemBody::ToolCall { title, .. } => Some(title.clone()),
            _ => None,
        });
        // The thread's agent, and the type it gave its subagent.
        let speaker = self.speakers.at(item.created_at);
        let agent = match subagent_type(input) {
            Some(kind) => format!("{speaker} · {kind}"),
            None => speaker.to_string(),
        };
        Some(SubagentState { state: state.into(), agent, last_tool: last_tool.unwrap_or_default() })
    }

    /// The questions and approvals waiting for the user under the call
    /// `call`, its subagents' included, in the order they were asked.
    fn asks_under(&self, call: Id) -> Vec<usize> {
        let mut asks = Vec::new();
        let mut next: Vec<Id> = vec![call];
        while let Some(parent) = next.pop() {
            for child in self.children.get(&parent).into_iter().flatten() {
                let item = &self.items[*child];
                match &item.body {
                    ItemBody::Approval { state: ApprovalState::Pending, .. } | ItemBody::Question { state: RequestState::Pending, .. } => {
                        asks.push(*child)
                    }
                    ItemBody::ToolCall { .. } => next.push(item.id),
                    _ => {}
                }
            }
        }
        asks.sort_unstable();
        asks
    }

    /// How the subagents that are Kapelle tasks are, by the call that
    /// started each (`SubagentState`); their rows follow. A task's call
    /// that isn't here started no task: it is a tool row like any other.
    pub fn set_tasks(&mut self, tasks: HashMap<Id, SubagentState>) -> Vec<RowOp> {
        let mut changed: Vec<Id> = tasks.iter().filter(|(call, state)| self.tasks.get(call) != Some(state)).map(|(call, _)| *call).collect();
        changed.extend(self.tasks.keys().filter(|call| !tasks.contains_key(call)));
        self.tasks = tasks;
        let mut ops = Vec::new();
        for call in changed {
            if let Some(&at) = self.index.get(&call) {
                ops.extend(self.rerender(at));
            }
        }
        self.and_tail(ops)
    }

    /// The call whose subagent is shown, if one is.
    pub fn focus(&self) -> Option<Id> {
        self.focus
    }

    /// The focused call.
    pub fn focused(&self) -> Option<&Item> {
        self.focus.and_then(|call| self.index.get(&call)).map(|at| &self.items[*at])
    }

    /// Whether what is shown is still running: the thread's last turn, or
    /// the focused subagent.
    fn shown_running(&self) -> bool {
        match self.focused().map(|call| &call.body) {
            Some(ItemBody::ToolCall { status, .. }) => *status == ToolStatus::Running,
            Some(_) => false,
            None => self.running,
        }
    }

    /// Who is named over the agent's output said at `at`: the thread's
    /// agent then, or the focused subagent, by its call's title.
    fn speaker_at(&self, at: Ts) -> &str {
        match self.focused().map(|call| &call.body) {
            Some(ItemBody::ToolCall { title, .. }) => title,
            _ => self.speakers.at(at),
        }
    }

    /// Who is named over the user message at `at`: the user, but for the
    /// thread's first when someone else wrote it.
    fn sender_of(&self, at: usize) -> &str {
        let Some(name) = &self.speakers.first_message else { return "You" };
        let first = self.roots.iter().find(|root| matches!(self.items[**root].body, ItemBody::UserMessage { .. }));
        if first == Some(&at) { name } else { "You" }
    }

    /// The focused subagent's prompt, as its first message, headed by the
    /// agent that gave it; none in the thread, or for an empty prompt.
    fn render_prompt(&self) -> Vec<ChatRow> {
        let Some(call) = self.focused() else { return Vec::new() };
        let ItemBody::ToolCall { input, .. } = &call.body else { return Vec::new() };
        let prompt = prompt_of(input);
        if prompt.trim().is_empty() {
            return Vec::new();
        }
        let id = call.id.to_string();
        let row = |part: &str, kind: RowKind| ChatRow {
            id: format!("{id}:p{part}"),
            item: id.clone(),
            kind,
            added: -1,
            removed: -1,
            stripe: Stripe::User,
            ..ChatRow::default()
        };
        let mut rows = vec![ChatRow { text: self.speakers.at(call.created_at).into(), ..row("s", RowKind::Speaker) }];
        markdown_rows(&prompt, false, &row, &mut rows);
        rows
    }

    /// The focused call itself changed: its prompt, its title over its
    /// subagent's output, and whether it still runs.
    fn focused_changed(&mut self) -> Vec<RowOp> {
        let new = self.render_prompt();
        let mut ops = diff(&self.rows[..self.prelude], &new, 0);
        self.rows.splice(..self.prelude, new.iter().cloned());
        self.prelude = new.len();
        let Some(last) = self.tops.len().checked_sub(1) else { return ops };
        let mut groups = self.relayout(last);
        groups.push(0);
        groups.sort_unstable();
        groups.dedup();
        for group in groups {
            ops.extend(self.rerender_group(group));
        }
        ops
    }

    /// The subagent's answer, after its work, when it isn't there already:
    /// its call's output, when that isn't what it said last; always when
    /// it failed. None in the thread: the queue is its tail.
    fn render_tail(&self) -> Vec<ChatRow> {
        let Some(call) = self.focused() else { return self.queue.iter().map(queued_row).collect() };
        let ItemBody::ToolCall { title, output, status, .. } = &call.body else { return Vec::new() };
        if output.trim().is_empty() {
            return Vec::new();
        }
        let failed = *status == ToolStatus::Failed;
        let said = self.tops.iter().rev().find_map(|at| match &self.items[*at].body {
            ItemBody::AssistantMessage { text, .. } => Some(text.trim()),
            _ => None,
        });
        if !failed && said.is_some_and(|said| !said.is_empty() && output.contains(said)) {
            return Vec::new();
        }
        let id = call.id.to_string();
        let row = |part: &str, kind: RowKind| ChatRow {
            id: format!("{id}:o{part}"),
            item: id.clone(),
            kind,
            added: -1,
            removed: -1,
            stripe: Stripe::Agent,
            ..ChatRow::default()
        };
        if failed {
            return vec![ChatRow { text: output.clone(), stripe: Stripe::None, ..row("e", RowKind::Error) }];
        }
        let mut rows = Vec::new();
        if !self.tops.last().is_some_and(|at| speaks(&self.items[*at].body)) {
            rows.push(ChatRow { text: title.clone(), ..row("s", RowKind::Speaker) });
        }
        markdown_rows(output, false, &row, &mut rows);
        rows
    }

    /// Renders the tail anew.
    fn rerender_tail(&mut self) -> Vec<RowOp> {
        let start = self.rows.len() - self.tail;
        let new = self.render_tail();
        let ops = diff(&self.rows[start..], &new, start);
        self.rows.truncate(start);
        self.tail = new.len();
        self.rows.extend(new);
        ops
    }

    /// `ops`, and in a subagent's view what they change of its answer
    /// after its work.
    fn and_tail(&mut self, mut ops: Vec<RowOp>) -> Vec<RowOp> {
        if self.focus.is_some() {
            ops.extend(self.rerender_tail());
        }
        ops
    }

    pub fn rows(&self) -> Vec<ChatRow> {
        self.rows.clone()
    }

    pub fn item_added(&mut self, item: Item) -> Vec<RowOp> {
        if self.index.contains_key(&item.id) {
            return self.item_changed(item);
        }
        let at = self.place(item);
        if self.tops.last() != Some(&at) {
            let ops = self.rerender(at);
            return self.and_tail(ops);
        }
        // A new top-level item: it may change how the rest of its turn is
        // laid out, and if it begins a turn, the turn before has ended.
        self.counts.push(0);
        let group = self.tops.len() - 1;
        let mut changed = self.relayout(group);
        if group > 0 && begins_turn(&self.items[at].body) {
            changed.extend(self.relayout(group - 1));
        }
        let mut ops = self.rerender(at);
        for other in changed.into_iter().filter(|other| *other != group) {
            ops.extend(self.rerender_group(other));
        }
        self.and_tail(ops)
    }

    /// What the agent is called, when the thread's agents are known or
    /// have changed: the headers of what each said follow.
    pub fn set_speakers(&mut self, speakers: Speakers) -> Vec<RowOp> {
        if self.speakers == speakers {
            return Vec::new();
        }
        self.speakers = speakers;
        if let Some(kept) = &mut self.kept {
            kept.all = true;
        }
        if self.focus.is_some() {
            // The prompt's header is the thread's agent's, and so are the
            // agents of its own subagents' rows.
            let mut ops = self.focused_changed();
            ops.extend((0..self.tops.len()).flat_map(|group| self.rerender_group(group)).collect::<Vec<_>>());
            return self.and_tail(ops);
        }
        (0..self.tops.len()).flat_map(|group| self.rerender_group(group)).collect()
    }

    /// Whether the last turn is still running. When it ends, its answer is
    /// known: its last text comes out of the panel.
    pub fn set_running(&mut self, running: bool) -> Vec<RowOp> {
        if self.running == running {
            return Vec::new();
        }
        self.running = running;
        // A subagent's view goes by its call; the thread's is laid out
        // anew when it is shown again.
        if self.focus.is_some() {
            return Vec::new();
        }
        let Some(last) = self.tops.len().checked_sub(1) else { return Vec::new() };
        let changed = self.relayout(last);
        changed.into_iter().flat_map(|group| self.rerender_group(group)).collect()
    }

    /// The groups of the turn `group` is in.
    fn turn_of(&self, group: usize) -> std::ops::Range<usize> {
        let begins = |group: usize| begins_turn(&self.items[self.tops[group]].body);
        let mut start = group;
        while start > 0 && !begins(start) {
            start -= 1;
        }
        let mut end = group + 1;
        while end < self.tops.len() && !begins(end) {
            end += 1;
        }
        start..end
    }

    /// How a turn's groups are laid out. Reasoning and tool calls are work;
    /// a text is work when more work came after it, unless it introduces a
    /// question. Once the turn has ended its last text is the answer,
    /// whatever came after it.
    fn lay_out(&self, turn: std::ops::Range<usize>) -> Vec<Layout> {
        let body = |group: usize| &self.items[self.tops[group]].body;
        let ended = turn.end < self.tops.len() || !self.shown_running();
        let last_text = turn.clone().rev().find(|group| matches!(body(*group), ItemBody::AssistantMessage { .. }));
        let mut roles = vec![Role::Other; turn.len()];
        let mut work_after = false;
        for group in turn.clone().rev() {
            let role = match body(group) {
                ItemBody::Reasoning { .. } | ItemBody::ToolCall { .. } => Role::Work,
                ItemBody::AssistantMessage { .. } => {
                    let asks = turn.contains(&(group + 1))
                        && matches!(body(group + 1), ItemBody::Question { .. } | ItemBody::Approval { .. });
                    if asks || (ended && Some(group) == last_text) || !work_after { Role::Answer } else { Role::Work }
                }
                _ => Role::Other,
            };
            work_after |= matches!(body(group), ItemBody::Reasoning { .. } | ItemBody::ToolCall { .. });
            roles[group - turn.start] = role;
        }
        let work = |n: Option<usize>| n.and_then(|n| roles.get(n)) == Some(&Role::Work);
        (0..roles.len())
            .map(|n| Layout {
                role: roles[n],
                panel_start: work(Some(n)) && !work(n.checked_sub(1)),
                panel_end: work(Some(n)) && !work(Some(n + 1)),
            })
            .collect()
    }

    /// Lays out anew the turn `group` is in; says which groups changed.
    fn relayout(&mut self, group: usize) -> Vec<usize> {
        let turn = self.turn_of(group);
        let layouts = self.lay_out(turn.clone());
        let mut changed = Vec::new();
        for (n, layout) in layouts.into_iter().enumerate() {
            if self.layouts[turn.start + n] != layout {
                self.layouts[turn.start + n] = layout;
                changed.push(turn.start + n);
            }
        }
        changed
    }

    pub fn item_changed(&mut self, item: Item) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item.id) else { return Vec::new() };
        // Where it hangs doesn't change.
        self.items[at] = Item { parent: self.items[at].parent, ..item };
        let ops = self.rerender(at);
        self.and_tail(ops)
    }

    /// More text for a streaming message or reasoning.
    pub fn text_appended(&mut self, item: Id, delta: &str) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        match &mut self.items[at].body {
            ItemBody::AssistantMessage { text, .. } | ItemBody::Reasoning { text, .. } => text.push_str(delta),
            _ => return Vec::new(),
        }
        let ops = self.rerender(at);
        self.and_tail(ops)
    }

    pub fn queue_changed(&mut self, queue: Vec<QueuedMessage>) -> Vec<RowOp> {
        self.queue = queue;
        // The queue is the thread's: not shown in a subagent's view.
        if self.focus.is_some() {
            return Vec::new();
        }
        self.rerender_tail()
    }

    /// Opens or closes a tool call, reasoning or a job note. One out of
    /// sight is opened or closed all the same, and shown so when it is
    /// in sight; so with `expand` and `show_all`.
    pub fn toggle(&mut self, item: Id) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        if !self.openable(at) {
            return Vec::new();
        }
        if !self.opened.remove(&item) {
            self.opened.insert(item);
        }
        let ops = self.rerender(at);
        self.and_tail(ops)
    }

    /// Opens a tool call if it isn't open.
    pub fn expand(&mut self, item: Id) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        if !self.openable(at) || !self.opened.insert(item) {
            return Vec::new();
        }
        let ops = self.rerender(at);
        self.and_tail(ops)
    }

    /// Where an item's first row is, if it has one.
    pub fn row_of(&self, item: Id) -> Option<usize> {
        let item = item.to_string();
        self.rows.iter().position(|row| row.item == item && row.kind != RowKind::Turn)
    }

    /// Shows all of a tool's output from now on.
    pub fn show_all(&mut self, item: Id) -> Vec<RowOp> {
        let Some(&at) = self.index.get(&item) else { return Vec::new() };
        self.whole.insert(item);
        let ops = self.rerender(at);
        self.and_tail(ops)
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
        let parent = item.parent.filter(|parent| self.index.contains_key(parent));
        match parent {
            Some(parent) => self.children.entry(parent).or_default().push(at),
            None => self.roots.push(at),
        }
        if parent == self.focus {
            self.tops.push(at);
            self.layouts.push(Layout::default());
        }
        self.items.push(item);
        at
    }

    /// The thread's top-level item an item is under: itself, if it is one.
    fn root_of(&self, mut at: usize) -> usize {
        while let Some(&parent) = self.items[at].parent.and_then(|parent| self.index.get(&parent)) {
            at = parent;
        }
        at
    }

    /// The item shown at the top level that an item is under: itself, if
    /// it is one; none when it is out of sight.
    fn top_of(&self, mut at: usize) -> Option<usize> {
        loop {
            let parent = self.items[at].parent.filter(|parent| self.index.contains_key(parent));
            if parent == self.focus {
                return Some(at);
            }
            at = self.index[&parent?];
        }
    }

    /// Renders anew the group the item at `at` is in, and says what that
    /// changes in the rows.
    fn rerender(&mut self, at: usize) -> Vec<RowOp> {
        // The thread's rows kept aside are now out of date there.
        if self.kept.is_some() {
            let root = self.root_of(at);
            self.kept.as_mut().into_iter().for_each(|kept| {
                kept.stale.insert(root);
            });
        }
        if self.focus == Some(self.items[at].id) {
            return self.focused_changed();
        }
        let Some(top) = self.top_of(at) else { return Vec::new() };
        let Ok(group) = self.tops.binary_search(&top) else { return Vec::new() };
        self.rerender_group(group)
    }

    fn rerender_group(&mut self, group: usize) -> Vec<RowOp> {
        let start: usize = self.prelude + self.counts[..group].iter().sum::<usize>();
        let new = self.render_group(group);
        let old = start..start + self.counts[group];
        let ops = diff(&self.rows[old.clone()], &new, start);
        self.counts[group] = new.len();
        self.rows.splice(old, new);
        ops
    }

    fn render_group(&self, group: usize) -> Vec<ChatRow> {
        let mut rows = Vec::new();
        let top = &self.items[self.tops[group]];
        // A line where each turn but the first begins.
        if group > 0 && begins_turn(&top.body) {
            let id = top.id.to_string();
            rows.push(ChatRow {
                id: format!("{id}:turn"),
                item: id,
                kind: RowKind::Turn,
                text: top.created_at.to_string(),
                added: -1,
                removed: -1,
                ..ChatRow::default()
            });
        }
        let before = group.checked_sub(1).map(|before| self.tops[before]);
        self.render(self.tops[group], before, &mut rows);
        let stripe = match &top.body {
            ItemBody::UserMessage { .. } => Stripe::User,
            ItemBody::AssistantMessage { .. }
            | ItemBody::Reasoning { .. }
            | ItemBody::ToolCall { .. }
            | ItemBody::Question { .. }
            | ItemBody::Approval { .. } => Stripe::Agent,
            _ => Stripe::None,
        };
        let layout = self.layouts[group];
        // A subagent's question or approval under its row is asked full size.
        // A note to the agent opens the way its work does, so it sits on a
        // panel too: one of its own, with what it opens to.
        let note = matches!(top.body, ItemBody::JobNote { .. });
        let in_panel: Vec<usize> = if layout.role == Role::Work {
            (0..rows.len()).filter(|n| !matches!(rows[*n].kind, RowKind::Speaker | RowKind::Turn | RowKind::Question | RowKind::Approval)).collect()
        } else if note {
            (0..rows.len()).filter(|n| matches!(rows[*n].kind, RowKind::JobNote | RowKind::Detail)).collect()
        } else {
            Vec::new()
        };
        for row in rows.iter_mut().filter(|row| row.kind != RowKind::Turn) {
            row.stripe = stripe;
        }
        for (n, at) in in_panel.iter().enumerate() {
            let top = (note || layout.panel_start) && n == 0;
            let bottom = (note || layout.panel_end) && n + 1 == in_panel.len();
            rows[*at].panel = match (top, bottom) {
                (true, true) => Panel::Only,
                (true, false) => Panel::Top,
                (false, true) => Panel::Bottom,
                (false, false) => Panel::Middle,
            };
        }
        rows
    }

    /// Whether there is anything under a row to open: a subagent's isn't,
    /// it opens its own view.
    fn openable(&self, at: usize) -> bool {
        match &self.items[at].body {
            ItemBody::Reasoning { text, .. } | ItemBody::JobNote { text, .. } => !text.is_empty(),
            ItemBody::ToolCall { input, output, .. } => (!input.is_empty() || !output.is_empty()) && self.subagent_at(at).is_none(),
            _ => false,
        }
    }

    /// An item's rows. `before`: the item before it among its siblings.
    fn render(&self, at: usize, before: Option<usize>, rows: &mut Vec<ChatRow>) {
        let item = &self.items[at];
        let id = item.id.to_string();
        let row = |part: &str, kind: RowKind| ChatRow {
            id: format!("{id}:{part}"),
            item: id.clone(),
            kind,
            added: -1,
            removed: -1,
            ..ChatRow::default()
        };
        // One header for a run of the agent's output (its questions
        // included).
        let speaker = match &item.body {
            ItemBody::UserMessage { .. } => Some(self.sender_of(at)),
            body if speaks(body) && !before.is_some_and(|before| speaks(&self.items[before].body)) => Some(self.speaker_at(item.created_at)),
            _ => None,
        };
        if let Some(name) = speaker {
            rows.push(ChatRow { text: name.into(), ..row("s", RowKind::Speaker) });
        }
        let (openable, open) = (self.openable(at), self.openable(at) && self.opened.contains(&item.id));
        match &item.body {
            ItemBody::UserMessage { text } => {
                // Its attached files are shown apart, under what was written.
                let (shown, files) = attached::split(text);
                markdown_rows(&shown, false, &row, rows);
                if !files.is_empty() {
                    let files: Vec<Value> = files.iter().map(|file| json!({"name": file.name, "size": file.size, "path": file.path})).collect();
                    rows.push(ChatRow { data: json!({ "files": files }), ..row("f", RowKind::Attached) });
                }
            }
            ItemBody::AssistantMessage { text, streaming } => markdown_rows(text, *streaming, &row, rows),
            ItemBody::Reasoning { text, streaming } => {
                rows.push(ChatRow { openable, open, streaming: *streaming, ..row("t", RowKind::Thinking) });
                if open {
                    rows.push(ChatRow { text: text.clone(), ..row("d", RowKind::Detail) });
                }
            }
            ItemBody::ToolCall { tool, title, input, output, status, added, removed } => {
                let subagent = self.subagent_at(at);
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
                    data: subagent.as_ref().map_or(Value::Null, SubagentState::data),
                    ..row("t", RowKind::Tool)
                });
                // What its subagent waits for the user on is asked here too,
                // until answered.
                if subagent.is_some() {
                    for ask in self.asks_under(item.id) {
                        self.render(ask, Some(at), rows);
                    }
                    return;
                }
                if !open {
                    return;
                }
                let shown = |text: &str| if self.whole.contains(&item.id) { (text.to_string(), 0) } else { head(text) };
                // A file change shows what it changed rather than what the
                // tool was given; one imported from T3 Code was given
                // nothing, and its output is the diff.
                let change = if *tool == ToolKind::FileChange { change::of_input(input) } else { None };
                match change {
                    Some(change) => {
                        let title = if change.every { "Change, every occurrence" } else { "Change" };
                        let (text, hidden_lines) = shown(&change.diff);
                        let data = json!(change::runs(&text));
                        rows.push(ChatRow { title: title.into(), text, hidden_lines, data, ..row("in", RowKind::Diff) });
                    }
                    None if !input.is_empty() => {
                        rows.push(ChatRow { title: "Input".into(), text: input.clone(), ..row("in", RowKind::Detail) })
                    }
                    None => {}
                }
                if !output.is_empty() {
                    let (text, hidden_lines) = shown(output);
                    // Only what T3 Code imported has no input; another's
                    // error may quote a diff it was given.
                    let row = if *tool == ToolKind::FileChange && input.is_empty() && change::is_unified(output) {
                        ChatRow { title: "Change".into(), data: json!(change::runs(&text)), text, hidden_lines, ..row("out", RowKind::Diff) }
                    } else {
                        ChatRow { title: "Output".into(), text, hidden_lines, ..row("out", RowKind::Detail) }
                    };
                    rows.push(row);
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
            ItemBody::Notice { text, working } => {
                rows.push(ChatRow { text: text.clone(), streaming: *working, ..row("t", RowKind::Notice) })
            }
            // Only the line its group begins with.
            ItemBody::TurnStart => {}
            ItemBody::JobNote { title, text, .. } => {
                rows.push(ChatRow { text: format!("Kapelle · {title}"), openable, open, ..row("t", RowKind::JobNote) });
                if open {
                    rows.push(ChatRow { title: "What the agent was told".into(), text: text.clone(), ..row("d", RowKind::Detail) });
                }
            }
        }
    }
}

/// A subagent's prompt from its call's input: Claude's is the `prompt` of
/// a JSON object (Antigravity's `Prompt`, a task's `task`), Codex's the
/// input itself.
fn prompt_of(input: &str) -> String {
    let field = |value: &Value| ["prompt", "Prompt", "task"].iter().find_map(|key| value[*key].as_str().map(String::from));
    serde_json::from_str::<Value>(input).ok().filter(Value::is_object).and_then(|value| field(&value)).unwrap_or_else(|| input.to_string())
}

/// Whether a subagent's call hands a task to an agent (`delegate_task`,
/// whatever agent calls it): its input names the `task`.
fn delegates(input: &str) -> bool {
    input.trim_start().starts_with('{') && serde_json::from_str::<Value>(input).is_ok_and(|value| value["task"].is_string())
}

/// The type an agent gave its own subagent (Claude's `subagent_type`).
fn subagent_type(input: &str) -> Option<String> {
    if !input.trim_start().starts_with('{') {
        return None;
    }
    let value = serde_json::from_str::<Value>(input).ok()?;
    value["subagent_type"].as_str().map(str::trim).filter(|kind| !kind.is_empty()).map(String::from)
}

/// What is headed by the agent's name: its output, and its questions.
fn speaks(body: &ItemBody) -> bool {
    is_agents(body) || matches!(body, ItemBody::Question { .. } | ItemBody::Approval { .. })
}

/// What a turn begins with: the user's message, Kapelle's note that jobs
/// ended (not one that came inside a turn), or the agent beginning one of
/// its own.
fn begins_turn(body: &ItemBody) -> bool {
    matches!(body, ItemBody::UserMessage { .. } | ItemBody::JobNote { in_turn: false, .. } | ItemBody::TurnStart)
}

/// What comes from the agent in the course of its work.
fn is_agents(body: &ItemBody) -> bool {
    matches!(body, ItemBody::AssistantMessage { .. } | ItemBody::Reasoning { .. } | ItemBody::ToolCall { .. })
}

/// A message's Markdown as rows, one a block. The last is marked while the
/// message is still arriving; one that has nothing yet gets an empty row,
/// for the cursor to stand in.
fn markdown_rows(text: &str, streaming: bool, row: &impl Fn(&str, RowKind) -> ChatRow, rows: &mut Vec<ChatRow>) {
    #[cfg(test)]
    tests::PARSED.with(|parsed| parsed.set(parsed.get() + 1));
    let first = rows.len();
    for (n, block) in blocks(text).into_iter().enumerate() {
        let part = n.to_string();
        rows.push(match block {
            Block::Text { html } => ChatRow { text: html, ..row(&part, RowKind::Text) },
            Block::Code { lang, text } => ChatRow { text, lang, ..row(&part, RowKind::Code) },
            Block::Rule => row(&part, RowKind::Rule),
            Block::Image { src, alt } => ChatRow { text: src, title: alt, ..row(&part, RowKind::Image) },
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
    // Its attached files by name, on a last line.
    let (shown, files) = attached::split(&message.text);
    let text = match files.is_empty() {
        true => message.text.clone(),
        false => {
            let names = files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join(", ");
            if shown.is_empty() { format!("Attached: {names}") } else { format!("{shown}\nAttached: {names}") }
        }
    };
    ChatRow {
        id: format!("{id}:q"),
        item: id,
        kind: RowKind::Queued,
        text,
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
                // Not made by `placed_blocks`.
                Block::Image { src, .. } => (RowKind::Text, src, String::new()),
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
    /// Project and Working: the project's tile colour; -1 for none.
    pub color: i32,
    /// Working: the project's title, shown under the thread's.
    pub project_title: String,
    /// Project: the one kept for scratch chats; a thread: a chat in it.
    pub scratch: bool,
    /// Project and Working: the name of the machine the project is on;
    /// empty for this computer.
    pub machine: String,
    /// Project and Working: that machine is disconnected (`machine_away`),
    /// or unknown.
    pub away: bool,
    /// Project and Working: the project's machine isn't in the settings
    /// (`Place::Unknown`); `machine` is `UNKNOWN_MACHINE`.
    pub unknown_machine: bool,
    /// Working: what it does, when it isn't the agent: `running on {name}`
    /// for a thread whose only work is its jobs on that machine.
    pub detail: String,
}

/// What is folded in the sidebar. Projects are open and "Settled" groups
/// closed unless listed here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folds {
    pub closed_projects: BTreeSet<Id>,
    pub open_settled: BTreeSet<Id>,
}

/// What the window keeps across restarts (`ui.json`): the folds, under
/// their own keys as the file had them before anything else was kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    #[serde(flatten)]
    pub folds: Folds,
    /// Put away by the user (it also hides by itself in a narrow window).
    pub sidebar_hidden: bool,
    /// The sidebar's width in pixels as last dragged; `None`: the default.
    pub sidebar_width: Option<u32>,
    /// The profile shown last (`crate::profiles`).
    pub profile: Option<Id>,
    /// The thread each profile had open when another was shown.
    pub open_threads: BTreeMap<Id, Id>,
    /// The providers whose limits are folded to one line in the usage
    /// meter: `claude`, `codex`, `antigravity`.
    pub folded_usage: BTreeSet<String>,
}

/// Whether `view` is another thread's task: it has no row of its own in the
/// sidebar, and is counted through its parent.
pub fn is_task(view: &ThreadView) -> bool {
    view.thread.task.is_some()
}

/// The projects and threads of profile `shown` (`crate::profiles::resolve`
/// gives it): all of them while there are no profiles. Scratch is kept,
/// with only the profile's chats.
pub fn in_profile(projects: &[Project], threads: &[ThreadView], profiles: &[Profile], shown: Option<Id>) -> (Vec<Project>, Vec<ThreadView>) {
    if profiles.is_empty() {
        return (projects.to_vec(), threads.to_vec());
    }
    let projects: Vec<Project> =
        projects.iter().filter(|project| project.scratch || profiles::of_project(profiles, project) == shown).cloned().collect();
    let threads = threads
        .iter()
        .filter(|view| {
            let project = projects.iter().find(|project| project.id == view.thread.project);
            project.is_some() && profiles::of_thread(profiles, &view.thread, project) == shown
        })
        .cloned()
        .collect();
    (projects, threads)
}

/// How many threads wait for the user (a question, a permission prompt) in
/// each profile that has any. A task is counted through its parent, which
/// waits while it does.
pub fn waiting_by_profile(projects: &[Project], threads: &[ThreadView], profiles: &[Profile]) -> BTreeMap<Id, u32> {
    let mut waiting = BTreeMap::new();
    for view in threads.iter().filter(|view| view.needs_user && !is_task(view)) {
        let project = projects.iter().find(|project| project.id == view.thread.project);
        if let Some(profile) = profiles::of_thread(profiles, &view.thread, project) {
            *waiting.entry(profile).or_insert(0) += 1;
        }
    }
    waiting
}

/// What the window calls the machine of a project whose machine isn't in
/// the settings any more, or is there without an id.
pub const UNKNOWN_MACHINE: &str = "unknown machine";

/// Why such a project's machine can't be reached.
pub const UNKNOWN_MACHINE_PROBLEM: &str = "This project's machine isn't in Kapelle's settings any more.";

/// Where a project is, as the window shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place<'a> {
    /// This computer.
    Here,
    /// One of the other machines in the settings.
    On(&'a MachineView),
    /// Another machine than this computer, but none in the settings (or
    /// one there without an id): nothing can reach it.
    Unknown,
}

/// Where a project on the machine with the id `machine` is. `here` is this
/// computer's id; until it is known, a project on none of `machines` is
/// taken to be here.
pub fn place(machine: Id, here: Option<Id>, machines: &[MachineView]) -> Place<'_> {
    if here == Some(machine) {
        return Place::Here;
    }
    match machines.iter().find(|known| known.id == Some(machine)) {
        Some(known) => Place::On(known),
        None if here.is_some() => Place::Unknown,
        None => Place::Here,
    }
}

/// Whether `machine` is shown as disconnected: Kapelle keeps a link to it
/// that isn't connected and has failed (a link on its first try is
/// connecting, as the Machines page says), or it was refused.
pub fn machine_away(machine: &MachineView) -> bool {
    machine.refused || (machine.linked && !machine.connected && machine.reason.as_deref().is_some_and(|reason| !reason.is_empty()))
}

/// What to ask before quitting; "" when nothing would be lost. Quitting
/// stops the threads that work, but not one whose only work is its jobs on
/// another machine; the commands running on other machines, jobs or calls
/// waited for, run on, and are named by machine. Only the threads the
/// sidebar shows are counted: a working task's parent works while it does,
/// and stands for it.
pub fn quit_question(threads: &[ThreadView], machines: &[MachineView]) -> String {
    let only_jobs = |view: &ThreadView| view.jobs_running > 0 && !view.turn_running && !view.needs_user;
    let stopped = threads.iter().filter(|view| view.state == ThreadState::Working && !only_jobs(view) && !is_task(view)).count();
    let mut sentences = Vec::new();
    match stopped {
        0 => {}
        1 => sentences.push("A thread is still working. Quitting stops it; you can continue it later.".to_owned()),
        n => sentences.push(format!("{n} threads are still working. Quitting stops them; you can continue them later.")),
    }
    let running: Vec<(u32, &str)> =
        machines.iter().map(|machine| (machine.jobs_running + machine.calls_running, machine.name.as_str())).filter(|(count, _)| *count > 0).collect();
    if let [(count, name), rest @ ..] = running.as_slice() {
        let keep = if *count == 1 { "command keeps" } else { "commands keep" };
        let others: String = rest.iter().map(|(count, name)| format!(", {count} on {name}")).collect();
        sentences.push(format!("{count} {keep} running on {name}{others}."));
        sentences.push("Their threads are told when they end, once Kapelle runs again.".to_owned());
    }
    sentences.join(" ")
}

/// The sidebar's rows, top to bottom: what is working, whatever project it
/// is in; then the projects, last used first, each with its active threads
/// and its settled ones folded away. Scratch is left out while it has no
/// chats.
///
/// A project on one of `machines` (the others: this computer, `here`, is
/// none of them) and its working threads say which, and whether it is
/// away; one on another machine that isn't in the settings says so
/// (`place`).
///
/// With words in `filter`, only the threads whose title or project's title
/// holds every one of them (in any case) are listed, every group with one
/// open whatever is folded, and projects without one left out.
///
/// Tasks have no rows: each is shown in its parent, which works and waits
/// for the user while it does.
pub fn sidebar(projects: &[Project], threads: &[ThreadView], here: Option<Id>, machines: &[MachineView], folds: &Folds, filter: &str) -> Vec<SideRow> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let filtering = !words.is_empty();
    // Tasks are shown in their parents, not here.
    let threads: Vec<&ThreadView> = threads
        .iter()
        .filter(|view| !is_task(view))
        .filter(|view| {
            if !filtering {
                return true;
            }
            let project = projects.iter().find(|project| project.id == view.thread.project);
            let title = view.thread.title.to_lowercase();
            let project_title = project.map(|project| project.title.to_lowercase()).unwrap_or_default();
            words.iter().all(|word| title.contains(word.as_str()) || project_title.contains(word.as_str()))
        })
        .collect();
    // The machine a project is on, if it is another: its name, whether it
    // is away, and whether it is unknown.
    let machine_of = |project: &Project| match place(project.machine, here, machines) {
        Place::Here => (String::new(), false, false),
        Place::On(machine) => (machine.name.clone(), machine_away(machine), false),
        Place::Unknown => (UNKNOWN_MACHINE.to_owned(), true, true),
    };
    let thread_row = |view: &ThreadView, kind: SideKind, prefix: &str| {
        let project = projects.iter().find(|project| project.id == view.thread.project).filter(|_| kind == SideKind::Working);
        let (machine, away, unknown_machine) = project.map(machine_of).unwrap_or_default();
        // Its jobs there are all that is going on.
        let only_jobs = view.jobs_running > 0 && !view.turn_running && !view.needs_user;
        SideRow {
            id: format!("{prefix}:{}", view.thread.id),
            kind,
            project: view.thread.project.to_string(),
            thread: view.thread.id.to_string(),
            title: view.thread.title.clone(),
            needs_user: view.needs_user,
            failed: view.failed,
            count: 0,
            open: false,
            color: project.and_then(|project| project.color).map_or(-1, i32::from),
            project_title: project.map(|project| project.title.clone()).unwrap_or_default(),
            scratch: projects.iter().any(|project| project.id == view.thread.project && project.scratch),
            detail: if only_jobs && !machine.is_empty() { format!("running on {machine}") } else { String::new() },
            machine,
            away,
            unknown_machine,
        }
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
        color: -1,
        project_title: String::new(),
        scratch: false,
        machine: String::new(),
        away: false,
        unknown_machine: false,
        detail: String::new(),
    };
    let newest_first = |list: &mut Vec<&ThreadView>| {
        list.sort_by_key(|view| (std::cmp::Reverse(view.thread.last_activity_at), view.thread.id));
    };
    let mut rows = Vec::new();

    let mut working: Vec<&ThreadView> = threads
        .iter()
        .copied()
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
        // Scratch is listed only while it has chats; while filtering, any
        // project only while it has a match.
        if (project.scratch || filtering) && !threads.iter().any(|view| view.thread.project == project.id) {
            continue;
        }
        let id = project.id.to_string();
        let open = filtering || !folds.closed_projects.contains(&project.id);
        let (machine, away, unknown_machine) = machine_of(project);
        rows.push(SideRow {
            color: project.color.map_or(-1, i32::from),
            scratch: project.scratch,
            machine,
            away,
            unknown_machine,
            ..header(format!("project:{id}"), SideKind::Project, &id, &project.title, 0, open)
        });
        if !open {
            continue;
        }
        let of = |state: ThreadState| -> Vec<&ThreadView> {
            let mut list: Vec<&ThreadView> =
                threads.iter().copied().filter(|view| view.thread.project == project.id && view.state == state).collect();
            newest_first(&mut list);
            list
        };
        rows.extend(of(ThreadState::Active).into_iter().map(|view| thread_row(view, SideKind::Thread, "thread")));
        let settled = of(ThreadState::Settled);
        if !settled.is_empty() {
            let unfolded = filtering || folds.open_settled.contains(&project.id);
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
    #[test]
    fn ui_state_reads_the_folds_kept_before_it() {
        let a = Id::new();
        let old = format!(r#"{{ "closedProjects": ["{a}"], "openSettled": [] }}"#);
        let state: UiState = serde_json::from_str(&old).unwrap();
        assert_eq!(state.folds.closed_projects, [a].into());
        assert!(!state.sidebar_hidden);
        assert_eq!(state.sidebar_width, None);
        assert!(state.folded_usage.is_empty());
        let state = UiState {
            sidebar_hidden: true,
            sidebar_width: Some(300),
            profile: Some(a),
            open_threads: [(a, Id::new())].into(),
            folded_usage: ["codex".to_owned()].into(),
            ..state
        };
        let text = serde_json::to_string(&state).unwrap();
        assert!(text.contains("\"closedProjects\""), "{text}");
        assert_eq!(serde_json::from_str::<UiState>(&text).unwrap(), state);
    }

    use super::*;
    use crate::model::tests::thread_at;
    use crate::model::{AgentSwitch, Question, QuestionOption};

    thread_local! {
        /// How many times Markdown was parsed into rows, on this test's thread.
        pub(super) static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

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
        QueuedMessage { id: Id::new(), thread: Id(uuid::Uuid::nil()), text: text.into(), held, created_at: 0, note: None }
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
        // A focus change is taken whole by the window.
        assert!(view.set_focus(Some(agent.id)));
        rows = view.rows();
        let ops = view.toggle(inner.id);
        check(&view, &mut rows, ops, "opening the subagent's command");
        let ops = view.item_added(child(&agent, assistant("more", true).body));
        check(&view, &mut rows, ops, "a child while focused");
        let ask = child(&agent, pending_approval());
        let ops = view.item_added(ask.clone());
        check(&view, &mut rows, ops, "the subagent asking, while focused");
        let ops = view.item_added(reply.clone());
        check(&view, &mut rows, ops, "a reply beginning in the parent, while focused");
        assert!(view.set_focus(None));
        rows = view.rows();
        let ops = view.item_changed(Item { body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Allowed }, ..ask });
        check(&view, &mut rows, ops, "the subagent's approval answered in the parent");
        let ops = view.set_tasks([(agent.id, SubagentState { state: "running".into(), ..SubagentState::default() })].into());
        check(&view, &mut rows, ops, "tasks known (none of them this thread's)");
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
        let ops = view.item_added(item(ItemBody::notice("Stopped.")));
        check(&view, &mut rows, ops, "a notice");
        let ops = view.toggle(Id::new());
        check(&view, &mut rows, ops, "toggling nothing");
        assert_eq!(rows.last().map(|row| (row.kind, row.text.as_str())), Some((RowKind::Notice, "Stopped.")));
    }

    #[test]
    fn a_tool_row_opens_to_input_and_output() {
        let output: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let agent = item(tool(ToolKind::Command, "grep x", "{\"pattern\": \"x\"}", &output));
        let mut view = ChatView::open("Claude", vec![agent.clone()], vec![]);
        use RowKind::*;
        assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
        assert!(view.rows()[1].openable && !view.rows()[1].open);

        view.toggle(agent.id);
        let rows = view.rows();
        assert_eq!(kinds(&rows), [Speaker, Tool, Detail, Detail]);
        assert!(rows[1].open);
        assert_eq!((rows[2].title.as_str(), rows[2].text.as_str(), rows[2].hidden_lines), ("Input", "{\"pattern\": \"x\"}", 0));
        assert_eq!((rows[3].title.as_str(), rows[3].text.lines().count(), rows[3].hidden_lines), ("Output", 40, 60));
        assert!(rows[3].text.starts_with("line 1\n") && rows[3].text.ends_with("line 40"));
        assert!(rows.iter().all(|row| row.depth == 0));

        view.show_all(agent.id);
        let rows = view.rows();
        assert_eq!((rows[3].text.lines().count(), rows[3].hidden_lines), (100, 0));

        view.toggle(agent.id);
        assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
        // Opened again, the output is still shown whole.
        view.toggle(agent.id);
        assert_eq!(view.rows()[3].hidden_lines, 0);
    }

    /// A Claude subagent with three children, after the user's message.
    fn subagent() -> (Item, Vec<Item>) {
        let call = Item {
            created_at: 1_000,
            ..item(tool(ToolKind::Subagent, "Find it", "{\n  \"description\": \"Find it\",\n  \"prompt\": \"Find the **bug**.\"\n}", "It is in a.rs."))
        };
        let children = vec![
            child(&call, ItemBody::Reasoning { text: String::new(), streaming: false }),
            child(&call, tool(ToolKind::Search, "bug", "", "")),
            child(&call, assistant("It is in a.rs.", false).body),
        ];
        let items = [vec![user("go"), call.clone()], children, vec![assistant("Found it.", false)]].concat();
        (call, items)
    }

    #[test]
    fn a_subagent_is_one_row_in_its_parent() {
        let (call, items) = subagent();
        let view = ChatView::open("Claude", items, vec![]);
        let rows = view.rows();
        use RowKind::*;
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool, Text]);
        assert_eq!((rows[3].item.clone(), rows[3].tool.as_str()), (call.id.to_string(), "subagent"));
        assert_eq!(rows[3].data, json!({"subagent": true, "state": "done", "agent": "Claude", "lastTool": "bug"}));
        // Other tools carry nothing.
        let (_, _, rows) = opened(tool(ToolKind::Command, "ls", "ls", "a"));
        assert_eq!(rows[1].data, Value::Null);
    }

    #[test]
    fn a_focused_view_is_the_subagents_prompt_then_its_work() {
        let (call, items) = subagent();
        let mut view = ChatView::open("Claude", items.clone(), vec![queued("next", false)]);
        assert!(view.set_focus(Some(call.id)));
        let mut rows = view.rows();
        assert_eq!(view.focus(), Some(call.id));
        use RowKind::*;
        let shown: Vec<(RowKind, &str)> = rows.iter().map(|row| (row.kind, row.text.as_str())).collect();
        assert_eq!(
            shown,
            [
                (Speaker, "Claude"),
                (Text, "<p>Find the <b>bug</b>.</p>"),
                (Speaker, "Find it"),
                (Thinking, ""),
                (Tool, ""),
                (Text, "<p>It is in a.rs.</p>"),
            ]
        );
        // Laid out as a thread's turn: the work in a panel, the answer outside it.
        assert_eq!(
            panels(&rows),
            [
                (Speaker, Panel::None),
                (Text, Panel::None),
                (Speaker, Panel::None),
                (Thinking, Panel::Top),
                (Tool, Panel::Bottom),
                (Text, Panel::None),
            ]
        );
        assert_eq!((rows[1].stripe, rows[3].stripe), (Stripe::User, Stripe::Agent));
        assert!(rows.iter().all(|row| row.depth == 0));
        assert_eq!(view.row_of(items[1].id), Some(0));
        assert_eq!(view.row_of(items[0].id), None);

        // A child is one row more; and as what it said last isn't its call's
        // answer any more, that is shown after it. What happens elsewhere
        // changes nothing.
        let ops = view.item_added(child(&call, assistant("And in b.rs.", false).body));
        assert!(
            matches!(ops.as_slice(), [RowOp::Insert(6, row), RowOp::Insert(7, answer)] if row.text == "<p>And in b.rs.</p>" && answer.text == "<p>It is in a.rs.</p>"),
            "{ops:?}"
        );
        apply(&mut rows, ops);
        let elsewhere = assistant("Fixed.", false);
        assert!(view.item_added(elsewhere.clone()).is_empty());
        assert!(view.queue_changed(vec![]).is_empty());
        assert!(view.set_running(true).is_empty());
        assert_eq!(rows, view.rows());

        // Back in the parent: the same rows as opening it anew.
        assert!(view.set_focus(None));
        let mut all = items;
        all.insert(5, child(&call, assistant("And in b.rs.", false).body));
        all.push(elsewhere);
        let mut fresh = ChatView::open("Claude", all, vec![]);
        fresh.set_running(true);
        assert_eq!(view.rows(), fresh.rows());
        assert_eq!(view.focus(), None);
    }

    #[test]
    fn a_focused_view_follows_its_call() {
        // Codex's and Antigravity's prompt is the input itself.
        let call = item(ItemBody::ToolCall {
            tool: ToolKind::Subagent,
            title: "Count files".into(),
            input: "Count the files.".into(),
            output: String::new(),
            status: ToolStatus::Running,
            added: None,
            removed: None,
        });
        let said = child(&call, assistant("Looking.", false).body);
        let work = child(&call, tool(ToolKind::Command, "ls", "", ""));
        let mut view = ChatView::open("Codex", vec![user("go"), call.clone(), said, work], vec![]);
        // Focusing on what isn't a call does nothing.
        assert!(!view.set_focus(Some(Id::new())));
        assert!(view.set_focus(Some(call.id)));
        let mut rows = view.rows();
        use RowKind::*;
        assert_eq!((rows[0].text.as_str(), rows[1].text.as_str()), ("Codex", "<p>Count the files.</p>"));
        // While the subagent runs, its last text may still be work.
        assert_eq!(panels(&rows)[3..], [(Text, Panel::Top), (Tool, Panel::Bottom)]);
        // It ends: its answer is known.
        let done = Item { body: tool(ToolKind::Subagent, "Count files", "Count the files.", "Three."), ..call };
        let ops = view.item_changed(done);
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(panels(&rows)[3..], [(Text, Panel::None), (Tool, Panel::Only), (Text, Panel::None)]);
        assert_eq!(rows[5].text, "<p>Three.</p>");
        // The thread's agent was Claude when it asked.
        let ops = view.set_speakers(Speakers { until: vec![(1_000, "Claude".into())], now: "Codex".into(), first_message: None });
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(rows[0].text, "Claude");
    }

    fn pending_approval() -> ItemBody {
        ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Pending }
    }

    fn running(body: ItemBody) -> ItemBody {
        match body {
            ItemBody::ToolCall { tool, title, input, output, added, removed, .. } => {
                ItemBody::ToolCall { tool, title, input, output, status: ToolStatus::Running, added, removed }
            }
            body => body,
        }
    }

    /// A row's subagent state, as `(state, agent, lastTool)`.
    fn state_of(row: &ChatRow) -> (String, String, String) {
        assert_eq!(row.data["subagent"], true, "{row:?}");
        let field = |name: &str| row.data[name].as_str().unwrap_or_default().to_string();
        (field("state"), field("agent"), field("lastTool"))
    }

    #[test]
    fn an_agents_own_subagent_says_how_it_is() {
        let call = item(running(tool(ToolKind::Subagent, "Find it", "{\"prompt\": \"Find it.\", \"subagent_type\": \"Explore\"}", "")));
        let mut view = ChatView::open("Claude", vec![user("go"), call.clone(), child(&call, tool(ToolKind::Search, "bug", "", ""))], vec![]);
        let mut rows = view.rows();
        let check = |view: &ChatView, rows: &mut Vec<ChatRow>, ops: Vec<RowOp>| {
            apply(rows, ops);
            assert_eq!(*rows, view.rows());
        };
        use RowKind::*;
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool]);
        let said = |what: (&str, &str, &str)| (what.0.to_string(), what.1.to_string(), what.2.to_string());
        assert_eq!(state_of(&rows[3]), said(("running", "Claude · Explore", "bug")));
        assert!(!rows[3].openable);
        assert_eq!(view.subagent(call.id).map(|state| state.state), Some("running".into()));
        let ops = view.item_added(child(&call, tool(ToolKind::Command, "cargo test", "", "")));
        check(&view, &mut rows, ops);
        assert_eq!(state_of(&rows[3]).2, "cargo test");

        // It asks: the parent asks too, right after its row, and its row waits.
        let ask = child(&call, pending_approval());
        let ops = view.item_added(ask.clone());
        check(&view, &mut rows, ops);
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool, Approval]);
        assert_eq!((rows[4].item.clone(), rows[4].status.as_str(), rows[4].panel), (ask.id.to_string(), "pending", Panel::None));
        assert_eq!(state_of(&rows[3]).0, "needs the user");
        assert_eq!(view.row_of(ask.id), Some(4));
        // And so does its view.
        assert!(view.set_focus(Some(call.id)));
        assert!(view.rows().iter().any(|row| row.kind == Approval && row.item == ask.id.to_string()));
        assert!(view.set_focus(None));
        assert_eq!(view.rows(), rows);

        // Answered, it is only in the subagent's view.
        let answered = Item { body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Allowed }, ..ask.clone() };
        let ops = view.item_changed(answered);
        check(&view, &mut rows, ops);
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool]);
        assert_eq!(state_of(&rows[3]).0, "running");
        assert!(view.set_focus(Some(call.id)));
        assert!(view.rows().iter().any(|row| row.kind == Approval && row.status == "allowed"));
        assert!(view.set_focus(None));

        // A question of a subagent's own subagent is asked in the thread too.
        let inner = child(&call, running(tool(ToolKind::Subagent, "Look closer", "Look.", "")));
        let question = child(&inner, ItemBody::Question { request: "q".into(), questions: vec![], state: RequestState::Pending, answers: Default::default() });
        rows = view.rows();
        for added in [inner.clone(), question.clone()] {
            let ops = view.item_added(added);
            check(&view, &mut rows, ops);
        }
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool, Question]);
        assert_eq!(state_of(&rows[3]), said(("needs the user", "Claude · Explore", "Look closer")));
        let ops = view.item_changed(Item { body: ItemBody::Question { request: "q".into(), questions: vec![], state: RequestState::Cancelled, answers: Default::default() }, ..question });

        // It ends.
        check(&view, &mut rows, ops);
        for (status, word) in [(ToolStatus::Done, "done"), (ToolStatus::Failed, "failed")] {
            let ItemBody::ToolCall { tool, title, input, output, added, removed, .. } = call.body.clone() else { panic!() };
            let ops = view.item_changed(Item { body: ItemBody::ToolCall { tool, title, input, output, status, added, removed }, ..call.clone() });
            check(&view, &mut rows, ops);
            assert_eq!(state_of(&rows[3]).0, word);
        }
        // Codex's subagent has no type: its agent is the thread's.
        let codex = item(running(tool(ToolKind::Subagent, "Count", "Count the files.", "")));
        let view = ChatView::open("Codex", vec![codex], vec![]);
        assert_eq!(state_of(&view.rows()[1]), said(("running", "Codex", "")));
    }

    #[test]
    fn a_tasks_row_says_how_its_task_is() {
        let input = "{\n  \"title\": \"Count files\",\n  \"task\": \"Count the files.\"\n}";
        let call = item(tool(ToolKind::Subagent, "Count files", input, "Task 1 started."));
        let mut view = ChatView::open("Claude", vec![user("go"), call.clone()], vec![]);
        let mut rows = view.rows();
        use RowKind::*;
        // While no task is known for it (refused, or not yet linked), it is a
        // tool row: it opens to its input and output, not to a view.
        assert_eq!((rows[3].data.clone(), rows[3].openable), (Value::Null, true));
        assert!(!view.set_focus(Some(call.id)));
        assert_eq!(view.subagent(call.id), None);
        let ops = view.toggle(call.id);
        apply(&mut rows, ops);
        assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool, Detail, Detail]);
        assert_eq!((rows[4].text.as_str(), rows[5].text.as_str()), (input, "Task 1 started."));
        let ops = view.toggle(call.id);
        apply(&mut rows, ops);

        // Its task is known: its row is the task's, whatever the call says.
        for state in ["running", "needs the user", "done", "failed", "stopped"] {
            let task = SubagentState { state: state.into(), agent: "Codex · gpt-5.5".into(), last_tool: "ls".into() };
            let ops = view.set_tasks([(call.id, task.clone())].into());
            apply(&mut rows, ops);
            assert_eq!(rows, view.rows());
            assert_eq!(kinds(&rows), [Speaker, Text, Speaker, Tool]);
            assert_eq!(rows[3].data, json!({"subagent": true, "state": state, "agent": "Codex · gpt-5.5", "lastTool": "ls"}));
            assert!(!rows[3].openable);
            assert_eq!(view.subagent(call.id), Some(task));
        }
        // The same again changes nothing.
        let same = SubagentState { state: "stopped".into(), agent: "Codex · gpt-5.5".into(), last_tool: "ls".into() };
        assert!(view.set_tasks([(call.id, same)].into()).is_empty());
        // Its task is no more: a tool row again.
        let ops = view.set_tasks(HashMap::new());
        apply(&mut rows, ops);
        assert_eq!((rows[3].data.clone(), rows[3].openable), (Value::Null, true));
    }

    #[test]
    fn a_subagents_view_ends_with_its_answer_when_it_isnt_there() {
        let (call, items) = subagent();
        // What it said last is its answer: nothing more.
        let mut view = ChatView::open("Claude", items.clone(), vec![]);
        view.set_focus(Some(call.id));
        assert_eq!(view.rows().last().map(|row| row.text.clone()), Some("<p>It is in a.rs.</p>".into()));
        let shown = view.rows().len();
        // Its answer is more than it said: shown after its work.
        let ItemBody::ToolCall { tool: kind, title, input, added, removed, .. } = call.body.clone() else { panic!() };
        let answer = |output: &str, status: ToolStatus| Item {
            body: ItemBody::ToolCall { tool: kind, title: title.clone(), input: input.clone(), output: output.into(), status, added, removed },
            ..call.clone()
        };
        let mut rows = view.rows();
        let ops = view.item_changed(answer("It is in **b.rs**.", ToolStatus::Done));
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(rows.len(), shown + 1);
        assert_eq!((rows[shown].kind, rows[shown].text.as_str(), rows[shown].stripe), (RowKind::Text, "<p>It is in <b>b.rs</b>.</p>", Stripe::Agent));
        // A failure is always shown, as one.
        let ops = view.item_changed(answer("It is in a.rs.", ToolStatus::Failed));
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!((rows[shown].kind, rows[shown].text.as_str()), (RowKind::Error, "It is in a.rs."));
        // A child after it: the answer stays last.
        let ops = view.item_added(child(&call, tool(ToolKind::Command, "ls", "", "")));
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(rows.last().map(|row| row.kind), Some(RowKind::Error));
        // With no work of its own, under its name.
        let lone = item(tool(ToolKind::Subagent, "Look", "Look around.", "Nothing here."));
        let mut view = ChatView::open("Codex", vec![lone.clone()], vec![]);
        view.set_focus(Some(lone.id));
        let shown: Vec<(RowKind, String)> = view.rows().into_iter().map(|row| (row.kind, row.text)).collect();
        assert_eq!(
            shown,
            [
                (RowKind::Speaker, "Codex".into()),
                (RowKind::Text, "<p>Look around.</p>".into()),
                (RowKind::Speaker, "Look".into()),
                (RowKind::Text, "<p>Nothing here.</p>".into())
            ]
        );
    }

    #[test]
    fn a_tasks_prompt_is_its_task() {
        assert_eq!(prompt_of("{\"title\": \"Count\", \"task\": \"Count the files.\"}"), "Count the files.");
        assert_eq!(prompt_of("{\"prompt\": \"p\"}"), "p");
        assert_eq!(prompt_of("Just do it."), "Just do it.");
    }

    #[test]
    fn going_back_shows_the_kept_rows_and_what_changed() {
        let (call, items) = subagent();
        let earlier = assistant("Thinking it over.", false);
        let items = [vec![user("first"), earlier.clone()], items].concat();
        let mut view = ChatView::open("Claude", items.clone(), vec![]);
        let before = view.rows();
        // Nothing changed meanwhile: nothing is parsed again.
        view.set_focus(Some(call.id));
        PARSED.with(|parsed| parsed.set(0));
        assert!(view.set_focus(None));
        assert_eq!(PARSED.with(|parsed| parsed.get()), 0);
        assert_eq!(view.rows(), before);

        // What changed meanwhile is shown: the subagent's row, a message
        // changed and one added, the queue, the turn running.
        view.set_focus(Some(call.id));
        let more = child(&call, tool(ToolKind::Command, "cargo test", "", ""));
        view.item_added(more.clone());
        let changed = Item { body: ItemBody::AssistantMessage { text: "Thought it over.".into(), streaming: false }, ..earlier };
        view.item_changed(changed.clone());
        let next = assistant("And more.", true);
        view.item_added(next.clone());
        view.queue_changed(vec![queued("then", false)]);
        view.set_running(true);
        PARSED.with(|parsed| parsed.set(0));
        assert!(view.set_focus(None));
        // Only the groups that changed: the earlier message and the new one.
        assert_eq!(PARSED.with(|parsed| parsed.get()), 2);
        let mut all = items;
        all.insert(7, more);
        all[1] = changed;
        all.push(next);
        let mut fresh = ChatView::open("Claude", all, view.queue.clone());
        fresh.set_running(true);
        assert_eq!(view.rows(), fresh.rows());
        let row = view.rows().into_iter().find(|row| row.item == call.id.to_string() && row.kind == RowKind::Tool).unwrap();
        assert_eq!(state_of(&row).2, "cargo test");

        // The agents' names changed meanwhile: everything is rendered anew.
        view.set_focus(Some(call.id));
        view.set_speakers(Speakers { until: vec![], now: "Codex".into(), first_message: None });
        assert!(view.set_focus(None));
        fresh.set_speakers(Speakers { until: vec![], now: "Codex".into(), first_message: None });
        assert_eq!(view.rows(), fresh.rows());
    }

    /// The rows of one tool call, opened.
    fn opened(body: ItemBody) -> (ChatView, Id, Vec<ChatRow>) {
        let call = item(body);
        let mut view = ChatView::open("Claude", vec![call.clone()], vec![]);
        view.toggle(call.id);
        let rows = view.rows();
        (view, call.id, rows)
    }

    #[test]
    fn an_opened_edit_shows_its_diff_in_place_of_its_input() {
        let input = r#"{"file_path": "a.rs", "old_string": "a\nb", "new_string": "a\nc", "replace_all": true}"#;
        let (_, _, rows) = opened(tool(ToolKind::FileChange, "a.rs", input, "The file has been updated."));
        use RowKind::*;
        assert_eq!(kinds(&rows), [Speaker, Tool, Diff, Detail]);
        assert_eq!((rows[2].title.as_str(), rows[2].text.as_str()), ("Change, every occurrence", " a\n-b\n+c"));
        assert_eq!(rows[2].data, json!([{"first": 1, "count": 1, "added": false}, {"first": 2, "count": 1, "added": true}]));
        assert_eq!(rows[3].title, "Output");
    }

    #[test]
    fn a_failed_edits_error_is_output_even_when_it_quotes_a_diff() {
        // Editing a patch: the error repeats the text it didn't find.
        let input = r#"{"file_path": "x.patch", "old_string": "+++ b/x\n@@ -1 +1 @@\n-a", "new_string": "+++ b/x\n@@ -1 +1 @@\n-b"}"#;
        let output = "String to replace not found in file.\nString: +++ b/x\n@@ -1 +1 @@\n-a";
        let (_, _, rows) = opened(tool(ToolKind::FileChange, "x.patch", input, output));
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Diff, RowKind::Detail]);
        assert_eq!(rows[3].title, "Output");
    }

    #[test]
    fn an_edit_still_running_shows_its_diff() {
        let input = r#"{"file_path": "a.rs", "old_string": "a\nb", "new_string": "a\nc", "replace_all": false}"#;
        let mut body = tool(ToolKind::FileChange, "a.rs", input, "");
        if let ItemBody::ToolCall { status, .. } = &mut body {
            *status = ToolStatus::Running;
        }
        let (_, _, rows) = opened(body);
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Diff]);
        assert_eq!(rows[2].title, "Change");
    }

    #[test]
    fn a_long_write_is_cut_like_output() {
        let content: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let input = serde_json::to_string(&json!({"file_path": "a.rs", "content": content})).unwrap();
        let (mut view, id, rows) = opened(tool(ToolKind::FileChange, "a.rs", &input, "File created successfully at: a.rs"));
        assert_eq!((rows[2].kind, rows[2].text.lines().count(), rows[2].hidden_lines), (RowKind::Diff, 40, 60));
        assert!(rows[2].text.starts_with("+line 1\n") && rows[2].text.ends_with("+line 40"));
        view.show_all(id);
        assert_eq!((view.rows()[2].text.lines().count(), view.rows()[2].hidden_lines), (100, 0));
    }

    #[test]
    fn an_input_that_doesnt_parse_shows_as_it_is() {
        let (_, _, rows) = opened(tool(ToolKind::FileChange, "a.rs", "{\n  \"content\": \"cut off\n… (truncated)", ""));
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Detail]);
        assert_eq!(rows[2].title, "Input");
    }

    #[test]
    fn an_imported_change_shows_its_unified_diff() {
        let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b";
        let (_, _, rows) = opened(tool(ToolKind::FileChange, "x", "", diff));
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Diff]);
        assert_eq!((rows[2].title.as_str(), rows[2].text.as_str()), ("Change", diff));
        assert_eq!(rows[2].data, json!([{"first": 3, "count": 1, "added": false}, {"first": 4, "count": 1, "added": true}]));
    }

    #[test]
    fn only_file_changes_get_a_diff() {
        let (_, _, rows) = opened(tool(ToolKind::Command, "x", r#"{"content": "x"}"#, ""));
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Detail]);
        assert_eq!(rows[2].title, "Input");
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
                item(ItemBody::notice("Stopped.")),
                assistant("three", false),
                user("b"),
                user("c"),
            ],
            vec![],
        );
        use RowKind::*;
        assert_eq!(
            kinds(&view.rows()),
            [Speaker, Text, Speaker, Text, Tool, Text, Notice, Speaker, Text, Turn, Speaker, Text, Turn, Speaker, Text]
        );
    }

    fn reasoning() -> Item {
        item(ItemBody::Reasoning { text: String::new(), streaming: false })
    }

    /// Each row as (kind, panel), for the rows that matter here.
    fn panels(rows: &[ChatRow]) -> Vec<(RowKind, Panel)> {
        rows.iter().map(|row| (row.kind, row.panel)).collect()
    }

    #[test]
    fn stripes_say_whose_message_and_turns_get_a_line() {
        let first = Item { created_at: 1_000, ..user("a") };
        let second = Item { created_at: 2_000, ..user("b") };
        let view = ChatView::open(
            "Claude",
            vec![first, assistant("one", false), item(ItemBody::notice("Stopped.")), second.clone()],
            vec![],
        );
        let rows = view.rows();
        let stripes: Vec<(RowKind, Stripe)> = rows.iter().map(|row| (row.kind, row.stripe)).collect();
        use RowKind::*;
        assert_eq!(
            stripes,
            [
                (Speaker, Stripe::User),
                (Text, Stripe::User),
                (Speaker, Stripe::Agent),
                (Text, Stripe::Agent),
                (Notice, Stripe::None),
                (Turn, Stripe::None),
                (Speaker, Stripe::User),
                (Text, Stripe::User),
            ]
        );
        // The line says when the turn began.
        assert_eq!((rows[5].text.as_str(), rows[5].item.as_str()), ("2000", second.id.to_string().as_str()));
    }

    #[test]
    fn a_job_note_begins_a_turn() {
        let note = Item { created_at: 3_000, ..item(ItemBody::JobNote { title: "job `train` ended, exit 0, 3 h 12 min".into(), text: "Job `train` …".into(), in_turn: false }) };
        let view = ChatView::open("Claude", vec![user("a"), assistant("started", false), note.clone(), assistant("it trained", false)], vec![]);
        let rows = view.rows();
        let shown: Vec<(RowKind, &str)> = rows.iter().map(|row| (row.kind, row.text.as_str())).collect();
        use RowKind::*;
        assert_eq!(
            shown[4..],
            [(Turn, "3000"), (JobNote, "Kapelle · job `train` ended, exit 0, 3 h 12 min"), (Speaker, "Claude"), (Text, "<p>it trained</p>")]
        );
        assert_eq!(rows[4].item, note.id.to_string());
    }

    #[test]
    fn a_note_that_came_inside_a_turn_begins_none() {
        let note = item(ItemBody::JobNote { title: "job `train` ended, exit 0, 3 s".into(), text: "Job `train` …".into(), in_turn: true });
        let items = vec![user("a"), assistant("Let me look.", false), item(tool(ToolKind::Command, "cargo build", "", "")), note, item(tool(ToolKind::Command, "cargo test", "", "")), assistant("Fixed.", false)];
        let view = ChatView::open("Claude", items, vec![]);
        use RowKind::*;
        // No line where a turn begins: what came before the note is work of the turn's, not an
        // answer. The note is on a panel of its own, as any note is.
        assert_eq!(
            panels(&view.rows()),
            [
                (Speaker, Panel::None),
                (Text, Panel::None),
                (Speaker, Panel::None),
                (Text, Panel::Top),
                (Tool, Panel::Bottom),
                (JobNote, Panel::Only),
                (Speaker, Panel::None),
                (Tool, Panel::Only),
                (Text, Panel::None),
            ]
        );
    }

    #[test]
    fn each_run_is_headed_by_the_agent_that_wrote_it() {
        let at = |at: Ts, item: Item| Item { created_at: at, ..item };
        let items = vec![at(1_000, user("a")), at(1_100, assistant("one", false)), at(2_000, user("b")), at(2_100, assistant("two", false))];
        let mut view = ChatView::open("Codex", items, vec![]);
        let mut rows = view.rows();
        let speakers = |rows: &[ChatRow]| -> Vec<String> {
            rows.iter().filter(|row| row.kind == RowKind::Speaker).map(|row| row.text.clone()).collect()
        };
        assert_eq!(speakers(&rows), ["You", "Codex", "You", "Codex"]);
        // The thread was Claude's until 1500: what was said by then is Claude's.
        let ops = view.set_speakers(Speakers { until: vec![(1_500, "Claude".into())], now: "Codex".into(), first_message: None });
        assert_eq!(ops.len(), 1);
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(speakers(&rows), ["You", "Claude", "You", "Codex"]);
        // Nothing changed: nothing to do.
        assert!(view.set_speakers(Speakers { until: vec![(1_500, "Claude".into())], now: "Codex".into(), first_message: None }).is_empty());
    }

    #[test]
    fn a_tasks_first_message_is_its_parents() {
        let note = item(ItemBody::JobNote { title: "job `train` ended".into(), text: "ended".into(), in_turn: false });
        let items = vec![note, user("count the seeds"), assistant("twelve", false), user("and the beans?"), assistant("eight", false)];
        let mut view = ChatView::open("Codex", items, vec![]);
        let mut rows = view.rows();
        let speakers = |rows: &[ChatRow]| -> Vec<String> {
            rows.iter().filter(|row| row.kind == RowKind::Speaker).map(|row| row.text.clone()).collect()
        };
        // The task's text was the parent agent's; what the user wrote later is theirs.
        let ops = view.set_speakers(Speakers { until: Vec::new(), now: "Codex".into(), first_message: Some("Claude".into()) });
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
        assert_eq!(speakers(&rows), ["Claude", "Codex", "You", "Codex"]);
    }

    #[test]
    fn speakers_follow_a_threads_switches() {
        let thread = Thread {
            provider: "codex".into(),
            switched: vec![AgentSwitch { at: 1_500, from: "claude".into(), handed: true, session: None, fork_session: false }],
            ..thread_at(0)
        };
        let speakers = Speakers::of(&thread, |provider| provider.to_uppercase());
        // What was said in the switch's millisecond came before it.
        assert_eq!((speakers.at(1_499), speakers.at(1_500), speakers.at(1_501)), ("CLAUDE", "CLAUDE", "CODEX"));
    }

    #[test]
    fn a_job_note_opens_to_its_text() {
        let text = "Job `train` (7) ended: exit 0, after 3 s. Command: make train\n\nRead the rest with the JobOutput tool.";
        let note = item(ItemBody::JobNote { title: "job `train` ended, exit 0, 3 s".into(), text: text.into(), in_turn: false });
        let mut view = ChatView::open("Claude", vec![note.clone()], vec![]);
        let mut rows = view.rows();
        let shown = |rows: &[ChatRow]| rows.iter().map(|row| (row.kind, row.title.clone(), row.text.clone(), row.openable, row.open)).collect::<Vec<_>>();
        let closed = (RowKind::JobNote, String::new(), "Kapelle · job `train` ended, exit 0, 3 s".to_owned(), true, false);
        assert_eq!(shown(&rows), [closed.clone()]);
        // On a panel of its own, as the agent's work is, with what it opens to.
        assert_eq!(panels(&rows), [(RowKind::JobNote, Panel::Only)]);
        apply(&mut rows, view.toggle(note.id));
        assert_eq!(rows, view.rows(), "after opening the note");
        let opened = (RowKind::JobNote, String::new(), closed.2.clone(), true, true);
        assert_eq!(shown(&rows), [opened, (RowKind::Detail, "What the agent was told".to_owned(), text.to_owned(), false, false)]);
        assert_eq!(panels(&rows), [(RowKind::JobNote, Panel::Top), (RowKind::Detail, Panel::Bottom)]);
        assert_eq!(rows[1].item, note.id.to_string());
        apply(&mut rows, view.toggle(note.id));
        assert_eq!(rows, view.rows(), "after closing the note");
        assert_eq!(shown(&rows), [closed]);
    }

    #[test]
    fn work_sits_in_one_panel_and_the_answer_outside() {
        let view = ChatView::open(
            "Claude",
            vec![
                user("a"),
                reasoning(),
                assistant("Let me look.", false),
                item(tool(ToolKind::FileRead, "src/ui.rs", "", "")),
                item(tool(ToolKind::Command, "cargo test", "", "")),
                assistant("Fixed.", false),
            ],
            vec![],
        );
        use RowKind::*;
        assert_eq!(
            panels(&view.rows()),
            [
                (Speaker, Panel::None),
                (Text, Panel::None),
                (Speaker, Panel::None),
                (Thinking, Panel::Top),
                (Text, Panel::Middle),
                (Tool, Panel::Middle),
                (Tool, Panel::Bottom),
                (Text, Panel::None),
            ]
        );
    }

    #[test]
    fn while_streaming_text_joins_the_panel_when_work_follows_it() {
        let mut view = ChatView::new("Claude");
        let mut rows = Vec::new();
        apply(&mut rows, view.set_running(true));
        for event in [user("a"), assistant("Let me look.", false)] {
            apply(&mut rows, view.item_added(event));
        }
        // Newest text: the answer, for now.
        assert_eq!(rows.last().map(|row| row.panel), Some(Panel::None));
        let read = item(tool(ToolKind::FileRead, "a.rs", "", ""));
        apply(&mut rows, view.item_added(read));
        assert_eq!(rows, view.rows());
        use RowKind::*;
        assert_eq!(panels(&rows)[2..], [(Speaker, Panel::None), (Text, Panel::Top), (Tool, Panel::Bottom)]);
        // A last word, then one more call (a to-do update): still work while it runs…
        apply(&mut rows, view.item_added(assistant("Done.", false)));
        apply(&mut rows, view.item_added(item(tool(ToolKind::Other, "TodoWrite", "", ""))));
        assert_eq!(rows, view.rows());
        assert_eq!(panels(&rows)[5..], [(Text, Panel::Middle), (Tool, Panel::Bottom)]);
        // …and the answer once the turn ends.
        apply(&mut rows, view.set_running(false));
        assert_eq!(rows, view.rows());
        assert_eq!(
            panels(&rows)[2..],
            [(Speaker, Panel::None), (Text, Panel::Top), (Tool, Panel::Bottom), (Text, Panel::None), (Tool, Panel::Only)]
        );
    }

    #[test]
    fn a_question_breaks_the_panel_and_what_introduces_it_is_full_size() {
        let question = item(ItemBody::Question {
            request: "r".into(),
            questions: vec![],
            state: RequestState::Pending,
            answers: Default::default(),
        });
        let view = ChatView::open(
            "Claude",
            vec![
                user("a"),
                item(tool(ToolKind::FileRead, "a.rs", "", "")),
                assistant("Which one?", false),
                question,
                item(tool(ToolKind::FileChange, "a.rs", "", "")),
                assistant("Done.", false),
            ],
            vec![],
        );
        use RowKind::*;
        assert_eq!(
            panels(&view.rows())[2..],
            [
                (Speaker, Panel::None),
                (Tool, Panel::Only),
                (Text, Panel::None),
                (Question, Panel::None),
                (Tool, Panel::Only),
                (Text, Panel::None),
            ]
        );
    }

    #[test]
    fn a_turn_the_agent_began_itself_keeps_the_answer_before_it() {
        let mut view = ChatView::new("Claude");
        let mut rows = Vec::new();
        apply(&mut rows, view.set_running(true));
        let agent = item(tool(ToolKind::Subagent, "Find it", "", ""));
        for event in [user("a"), assistant("I've started an agent.", false), agent.clone()] {
            apply(&mut rows, view.item_added(event));
        }
        apply(&mut rows, view.set_running(false));
        // The subagent's own work nests under its row; it changes nothing outside.
        apply(&mut rows, view.item_added(child(&agent, tool(ToolKind::Search, "fn main", "", ""))));
        let turn = Item { created_at: 9, ..item(ItemBody::TurnStart) };
        apply(&mut rows, view.set_running(true));
        for event in [turn, item(tool(ToolKind::Command, "ls", "", "")), assistant("It found it.", false)] {
            apply(&mut rows, view.item_added(event));
        }
        apply(&mut rows, view.set_running(false));
        assert_eq!(rows, view.rows());
        use RowKind::*;
        assert_eq!(
            panels(&rows)[2..],
            [
                (Speaker, Panel::None),
                (Text, Panel::None),
                (Tool, Panel::Only),
                (Turn, Panel::None),
                (Speaker, Panel::None),
                (Tool, Panel::Only),
                (Text, Panel::None),
            ]
        );
    }

    #[test]
    fn attached_files_are_a_row_under_the_message() {
        let text = "read these\n\n[a\\.txt](</d/attached/t/a.txt> \"5 B\")\n[b\\.pdf](</d/attached/t/b.pdf> \"2.0 KB\")";
        let view = ChatView::open("Claude", vec![item(ItemBody::UserMessage { text: text.into() })], vec![]);
        let rows = view.rows();
        let kinds: Vec<RowKind> = rows.iter().map(|row| row.kind).collect();
        assert_eq!(kinds, [RowKind::Speaker, RowKind::Text, RowKind::Attached]);
        assert!(!rows[1].text.contains("a.txt"), "{}", rows[1].text);
        assert_eq!(rows[2].data, json!({"files": [{"name": "a.txt", "size": "5 B", "path": "/d/attached/t/a.txt"}, {"name": "b.pdf", "size": "2.0 KB", "path": "/d/attached/t/b.pdf"}]}));
        assert_eq!(rows[2].stripe, Stripe::User);
        // Files alone: no text row.
        let view = ChatView::open("Claude", vec![item(ItemBody::UserMessage { text: "[a](</d/attached/t/a.txt> \"5 B\")".into() })], vec![]);
        assert_eq!(view.rows().iter().map(|row| row.kind).collect::<Vec<_>>(), [RowKind::Speaker, RowKind::Attached]);
    }

    #[test]
    fn images_on_disk_are_rows() {
        let view = ChatView::open("Claude", vec![assistant("Look: ![the list](/tmp/a.png)", false)], vec![]);
        let rows = view.rows();
        let image = rows.iter().find(|row| row.kind == RowKind::Image).expect("an image row");
        assert_eq!((image.text.as_str(), image.title.as_str(), image.stripe), ("/tmp/a.png", "the list", Stripe::Agent));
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
        // A question begins the agent's message like anything it says.
        assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Question, RowKind::Approval, RowKind::Error]);
        let rows = &rows[1..];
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
    fn a_queued_message_names_its_files() {
        let files = "[a](</d/attached/t/a.txt> \"5 B\")\n[b](</d/attached/t/b.log> \"1 B\")";
        let view = ChatView::open("Claude", vec![], vec![queued(&format!("look\n\n{files}"), false), queued(files, true)]);
        let rows = view.rows();
        assert_eq!((rows[0].text.as_str(), rows[1].text.as_str()), ("look\nAttached: a.txt, b.log", "Attached: a.txt, b.log"));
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
        Project { id: Id::new(), machine: Id::new(), title: title.into(), path: "/p".into(), created_at: 0, last_used_at: used, color: Some(2), scratch: false, profile: None }
    }

    fn thread(project: &Project, title: &str, active: Ts, state: ThreadState, needs_user: bool) -> ThreadView {
        let mut thread = thread_at(active);
        thread.project = project.id;
        thread.title = title.into();
        ThreadView { thread, state, needs_user, failed: false, turn_running: false, jobs_running: 0 }
    }

    fn shape(rows: &[SideRow]) -> Vec<(SideKind, &str)> {
        rows.iter().map(|row| (row.kind, row.title.as_str())).collect()
    }

    #[test]
    fn a_profile_lists_its_projects_and_scratch_chats() {
        let work = Profile { id: Id::new(), name: "Work".into(), activity: None };
        let home = Profile { id: Id::new(), name: "Personal".into(), activity: None };
        let profiles = [work.clone(), home.clone()];
        let a = project("Billing", 10);
        let b = crate::model::Project { profile: Some(home.id), ..project("Garden", 20) };
        let scratch = crate::model::Project { scratch: true, ..project("Scratch", 30) };
        let mut tv = thread(&scratch, "Check the TV", 3, ThreadState::Active, true);
        tv.thread.profile = Some(home.id);
        let threads = vec![
            thread(&a, "Fix the invoice", 5, ThreadState::Working, false),
            thread(&b, "Plan the beds", 4, ThreadState::Active, true),
            tv,
            thread(&scratch, "Ask about VAT", 2, ThreadState::Active, false),
        ];
        let projects = vec![a.clone(), b.clone(), scratch.clone()];
        use SideKind::*;
        let shown = |profile| {
            let (projects, threads) = in_profile(&projects, &threads, &profiles, Some(profile));
            sidebar(&projects, &threads, None, &[], &Folds::default(), "").into_iter().map(|row| (row.kind, row.title)).collect::<Vec<_>>()
        };
        let owned = |rows: &[(SideKind, &str)]| rows.iter().map(|(kind, title)| (*kind, title.to_string())).collect::<Vec<_>>();
        assert_eq!(
            shown(work.id),
            owned(&[(WorkingHeader, "Working"), (Working, "Fix the invoice"), (Project, "Scratch"), (Thread, "Ask about VAT"), (Project, "Billing")])
        );
        assert_eq!(shown(home.id), owned(&[(Project, "Scratch"), (Thread, "Check the TV"), (Project, "Garden"), (Thread, "Plan the beds")]));
        // No profiles: everything, as before.
        assert_eq!(in_profile(&projects, &threads, &[], None).1.len(), 4);
        assert_eq!(waiting_by_profile(&projects, &threads, &profiles), [(home.id, 2)].into());
        assert!(waiting_by_profile(&projects, &threads, &[]).is_empty());
    }

    #[test]
    fn a_filter_keeps_the_threads_that_match_and_opens_their_groups() {
        let (a, b) = (project("Kapelle", 10), project("Canopy", 20));
        let threads = vec![
            thread(&a, "Chat memory layout", 5, ThreadState::Active, false),
            thread(&a, "Port the composer", 4, ThreadState::Settled, false),
            thread(&b, "Memory of the mixer", 3, ThreadState::Working, false),
            thread(&b, "Żółw w ogrodzie", 2, ThreadState::Settled, false),
        ];
        let projects = vec![a.clone(), b.clone()];
        // Folds that would hide everything: a filter ignores them.
        let folds = Folds { closed_projects: [a.id, b.id].into(), open_settled: Default::default() };
        use SideKind::*;
        assert_eq!(
            shape(&sidebar(&projects, &threads, None, &[], &folds, "MEMORY")),
            [(WorkingHeader, "Working"), (Working, "Memory of the mixer"), (Project, "Canopy"), (Project, "Kapelle"), (Thread, "Chat memory layout")]
        );
        // Every word must be found, in the thread's or its project's title.
        let rows = sidebar(&projects, &threads, None, &[], &folds, "kapelle composer");
        assert_eq!(shape(&rows), [(Project, "Kapelle"), (SettledHeader, "Settled"), (Settled, "Port the composer")]);
        assert_eq!((rows[1].count, rows[1].open), (1, true));
        assert_eq!(shape(&sidebar(&projects, &threads, None, &[], &folds, "ŻÓŁW")).last(), Some(&(Settled, "Żółw w ogrodzie")));
        assert!(sidebar(&projects, &threads, None, &[], &folds, "nothing like it").is_empty());
        // Spaces alone are no filter.
        assert_eq!(sidebar(&projects, &threads, None, &[], &folds, "  "), sidebar(&projects, &threads, None, &[], &folds, ""));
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
        let rows = sidebar(&projects, &threads, None, &[], &Folds::default(), "");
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
        let rows = sidebar(&projects, &threads, None, &[], &folds, "");
        assert_eq!(shape(&rows)[7..], [(SettledHeader, "Settled"), (Settled, "s3"), (Settled, "s2"), (Settled, "s1")]);
        assert!(rows[7].open);

        let folds = Folds { closed_projects: [a.id].into(), open_settled: [a.id].into() };
        let rows = sidebar(&projects, &threads, None, &[], &folds, "");
        assert_eq!(shape(&rows)[3..], [(Project, "B"), (Project, "A")]);
        assert!(!rows[4].open);
    }

    #[test]
    fn no_working_section_when_nothing_works() {
        let a = project("A", 1);
        let rows = sidebar(&[a.clone()], &[thread(&a, "t", 1, ThreadState::Active, false)], None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(SideKind::Project, "A"), (SideKind::Thread, "t")]);
        assert!(sidebar(&[], &[], None, &[], &Folds::default(), "").is_empty());
        // A thread whose project is gone isn't shown.
        let stray = thread(&project("gone", 1), "x", 1, ThreadState::Active, false);
        assert_eq!(shape(&sidebar(&[a], &[stray], None, &[], &Folds::default(), "")), [(SideKind::Project, "A")]);
    }

    #[test]
    fn a_task_is_no_row_and_counts_through_its_parent() {
        let work = Profile { id: Id::new(), name: "Work".into(), activity: None };
        let a = project("A", 1);
        // The parent works and waits for the user while its task does (task 1).
        let parent = thread(&a, "parent", 2, ThreadState::Working, true);
        let as_task = |title: &str, state: ThreadState| {
            let mut view = thread(&a, title, 3, state, state == ThreadState::Working);
            view.thread.task = Some(crate::model::TaskLink { parent: parent.thread.id, title: title.into(), item: None, ended: None, told: false });
            view
        };
        let threads = [parent.clone(), as_task("asks", ThreadState::Working), as_task("rests", ThreadState::Active), as_task("done", ThreadState::Settled)];
        assert!(is_task(&threads[1]) && !is_task(&parent));
        use SideKind::*;
        let rows = sidebar(&[a.clone()], &threads, None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(WorkingHeader, "Working"), (Working, "parent"), (Project, "A")]);
        assert_eq!(rows[0].count, 1);
        // Nor does a filter find it.
        assert_eq!(shape(&sidebar(&[a.clone()], &threads, None, &[], &Folds::default(), "asks")), []);
        // Only the parent waits.
        assert_eq!(waiting_by_profile(&[a.clone()], &threads, &[work.clone()]), [(work.id, 1)].into());
        // Quitting stops the one thread the user sees.
        assert_eq!(quit_question(&threads, &[]), "A thread is still working. Quitting stops it; you can continue it later.");
        // A Scratch holding only a task stays hidden.
        let scratch = crate::model::Project { scratch: true, ..project("Scratch", 5) };
        let mut chat = as_task("in scratch", ThreadState::Active);
        chat.thread.project = scratch.id;
        assert_eq!(shape(&sidebar(&[a, scratch], &[chat], None, &[], &Folds::default(), "")), [(Project, "A")]);
    }

    fn machine(name: &str, id: Id) -> MachineView {
        MachineView {
            name: name.into(),
            id: Some(id),
            connected: true,
            since: 0,
            reason: None,
            jobs_running: 0,
            ssh: "pc".into(),
            data: None,
            linked: true,
            refused: false,
            lingering: None,
            calls_running: 0,
            other_id_answered: false,
            show_me: String::new(),
        }
    }

    #[test]
    fn the_sidebar_names_a_projects_machine() {
        let pc = Id::new();
        let here = project("Here", 1);
        let render = Project { machine: pc, ..project("render", 2) };
        let threads = [thread(&render, "train", 3, ThreadState::Working, false), thread(&here, "t", 1, ThreadState::Working, false)];
        let rows = sidebar(&[here, render], &threads, None, &[machine("PC", pc), machine("Lab", Id::new())], &Folds::default(), "");
        let named: Vec<(SideKind, &str, &str)> = rows.iter().map(|row| (row.kind, row.title.as_str(), row.machine.as_str())).collect();
        let (header, working, project) = (SideKind::WorkingHeader, SideKind::Working, SideKind::Project);
        assert_eq!(
            named,
            [(header, "Working", ""), (working, "train", "PC"), (working, "t", ""), (project, "render", "PC"), (project, "Here", "")]
        );
        assert!(rows.iter().all(|row| !row.away));
    }

    #[test]
    fn a_disconnected_machines_projects_are_marked() {
        let (pc, lab, idle, box_) = (Id::new(), Id::new(), Id::new(), Id::new());
        let on = |title: &str, machine: Id| Project { machine, ..project(title, 1) };
        let projects = [on("render", pc), on("weights", lab), on("notes", idle), on("boxed", box_), on("dialing", Id::new())];
        let away = |machine: MachineView| {
            let rows = sidebar(&projects, &[], None, &[machine], &Folds::default(), "");
            rows.iter().filter(|row| row.away).map(|row| row.title.clone()).collect::<Vec<_>>()
        };
        // Linked and not connected: a try failed.
        let lost = MachineView { connected: false, reason: Some("PC closed the connection before saying hello.".into()), ..machine("PC", pc) };
        assert_eq!(away(lost), ["render"]);
        // Refused: nothing is tried until asked.
        let refused = MachineView { connected: false, refused: true, reason: Some("Lab answers as another computer.".into()), ..machine("Lab", lab) };
        assert_eq!(away(refused), ["weights"]);
        // Not linked: Kapelle doesn't know, and says nothing.
        let unlinked = MachineView { connected: false, linked: false, reason: Some("gone".into()), ..machine("Idle", idle) };
        assert!(away(unlinked).is_empty());
        // Connected.
        assert!(away(machine("Box", box_)).is_empty());
        // Linked, on its first try: connecting, not disconnected.
        assert!(away(MachineView { connected: false, ..machine("PC", pc) }).is_empty());
    }

    #[test]
    fn a_project_whose_machine_isnt_in_the_settings_is_on_an_unknown_one() {
        // Gone from the settings, or there without an id: no machine has the project's.
        let (here, gone) = (Id::new(), Id::new());
        let local = Project { machine: here, ..project("Here", 1) };
        let lost = Project { machine: gone, ..project("render", 2) };
        let threads = [thread(&lost, "train", 3, ThreadState::Working, false)];
        let no_id = MachineView { id: None, ..machine("PC", gone) };
        let rows = sidebar(&[local.clone(), lost.clone()], &threads, Some(here), &[no_id], &Folds::default(), "");
        let shown: Vec<(&str, &str, bool, bool)> = rows.iter().map(|row| (row.title.as_str(), row.machine.as_str(), row.away, row.unknown_machine)).collect();
        assert_eq!(
            shown,
            [("Working", "", false, false), ("train", UNKNOWN_MACHINE, true, true), ("render", UNKNOWN_MACHINE, true, true), ("Here", "", false, false)]
        );
        // Until this computer is known, a project on none of the machines is taken to be here.
        let rows = sidebar(&[local, lost], &threads, None, &[], &Folds::default(), "");
        assert!(rows.iter().all(|row| row.machine.is_empty() && !row.away && !row.unknown_machine));
    }

    #[test]
    fn a_thread_with_only_pc_jobs_says_running_on_pc() {
        let pc = Id::new();
        let render = Project { machine: pc, ..project("render", 2) };
        let here = project("Here", 1);
        let working = |project: &Project, title: &str, jobs: u32, turn: bool, needs_user: bool| ThreadView {
            jobs_running: jobs,
            turn_running: turn,
            ..thread(project, title, 1, ThreadState::Working, needs_user)
        };
        let threads = [
            working(&render, "jobs only", 2, false, false),
            working(&render, "jobs and a turn", 1, true, false),
            working(&render, "jobs and a question", 1, false, true),
            working(&render, "a turn", 0, true, false),
            working(&here, "here", 0, true, false),
        ];
        let rows = sidebar(&[render, here], &threads, None, &[machine("PC", pc)], &Folds::default(), "");
        let mut details: Vec<(&str, &str)> =
            rows.iter().filter(|row| row.kind == SideKind::Working).map(|row| (row.title.as_str(), row.detail.as_str())).collect();
        details.sort();
        assert_eq!(
            details,
            [("a turn", ""), ("here", ""), ("jobs and a question", ""), ("jobs and a turn", ""), ("jobs only", "running on PC")]
        );
    }

    #[test]
    fn quit_question_names_pc_commands() {
        let (pc, lab) = (Id::new(), Id::new());
        let render = Project { machine: pc, ..project("render", 2) };
        let working = |title: &str, jobs: u32, turn: bool, needs_user: bool| ThreadView {
            jobs_running: jobs,
            turn_running: turn,
            ..thread(&render, title, 1, ThreadState::Working, needs_user)
        };
        let (jobs_only, turn, asking) = (working("jobs only", 3, false, false), working("a turn", 0, true, false), working("a question", 1, false, true));
        let resting = thread(&render, "done", 1, ThreadState::Active, false);
        // PC's three: two jobs, and a command a turn waits for.
        let (on_pc, on_lab) = (MachineView { jobs_running: 2, calls_running: 1, ..machine("PC", pc) }, MachineView { jobs_running: 1, ..machine("Lab", lab) });
        let machines = [on_pc.clone(), machine("Idle", Id::new()), on_lab.clone()];
        let after = " Their threads are told when they end, once Kapelle runs again.";
        assert_eq!(
            quit_question(&[jobs_only.clone(), turn.clone(), resting.clone()], &machines),
            format!("A thread is still working. Quitting stops it; you can continue it later. 3 commands keep running on PC, 1 on Lab.{after}")
        );
        // Only jobs on a PC: nothing is stopped.
        assert_eq!(quit_question(&[jobs_only.clone(), resting.clone()], &machines[..2]), format!("3 commands keep running on PC.{after}"));
        assert_eq!(quit_question(std::slice::from_ref(&jobs_only), &[on_lab.clone(), on_pc]), format!("1 command keeps running on Lab, 3 on PC.{after}"));
        // A thread asking the user, jobs or not, is stopped; as are several.
        assert_eq!(
            quit_question(&[asking, turn, jobs_only.clone()], &[machine("PC", pc)]),
            "2 threads are still working. Quitting stops them; you can continue them later."
        );
        // Nothing to lose: no question.
        assert_eq!(quit_question(&[resting], &[machine("PC", pc)]), "");
        assert_eq!(quit_question(&[], &[]), "");
    }

    #[test]
    fn an_empty_scratch_project_is_not_shown() {
        let a = project("A", 1);
        let scratch = Project { scratch: true, ..project("Scratch", 5) };
        let rows = sidebar(&[a.clone(), scratch], &[thread(&a, "t", 1, ThreadState::Active, false)], None, &[], &Folds::default(), "");
        assert_eq!(shape(&rows), [(SideKind::Project, "A"), (SideKind::Thread, "t")]);
    }

    #[test]
    fn the_scratch_project_row_says_so() {
        let a = project("A", 1);
        let scratch = Project { scratch: true, ..project("Scratch", 5) };
        let threads = [thread(&scratch, "tv", 5, ThreadState::Active, false), thread(&a, "t", 1, ThreadState::Active, false)];
        let rows = sidebar(&[a, scratch], &threads, None, &[], &Folds::default(), "");
        let flags: Vec<(&str, bool)> = rows.iter().map(|row| (row.title.as_str(), row.scratch)).collect();
        // A scratch chat says so too (its menu moves it between profiles).
        assert_eq!(flags, [("Scratch", true), ("tv", true), ("A", false), ("t", false)]);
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
