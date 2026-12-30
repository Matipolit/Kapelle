//! A thread as the window shows it, worked out here so that it can be tested without a window: a
//! flat list of rows, and each small change to the thread as the fewest changes to that list.
//!
//! A row is one block: a paragraph, a code block, a tool call. A reply that streams in changes
//! only its last row, and a list of thousands of rows costs the window only the ones on screen.

use std::collections::{BTreeSet, HashMap, HashSet};

use kapelle_text::call::{self, Call, Field, Part, Shown};
use kapelle_text::title;
use serde_json::{Value, json};

use crate::attachments::attached;
use crate::window::change;
use crate::markdown::{Block, source_blocks};
use crate::model::{ApprovalState, Id, Item, ItemBody, QueuedMessage, RequestState, Thread, ToolKind, ToolStatus, Ts};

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
    /// What a tool's call is for and its options, on one quiet line.
    Line,
    /// What a tool was given or answered, as labelled values.
    Fields,
    /// What a search of the web found.
    Links,
    /// An agent's plan, as a checklist.
    Steps,
    /// A file change, as the lines it took out and put in, under its
    /// opened row.
    Diff,
    Question,
    Approval,
    /// An edit under review that waits for the user.
    Edit,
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

/// What a row of an opened tool call offers to copy as the JSON it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Copy {
    #[default]
    None,
    Input,
    /// The same, on the output's row: the input has none, as the call's row says all of it.
    InputByOutput,
    Output,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRow {
    /// The row's own name: stable while the rows before it in its item
    /// stay as many.
    pub id: String,
    /// The item's (or queued message's) id.
    pub item: String,
    pub kind: RowKind,
    /// Speaker: the name. Text: HTML. Code and Detail: plain text. Diff:
    /// each line `+`, `-` or ` ` and the line (an imported one may have a
    /// unified diff's headers too).
    /// Edit: a diff too, what it changes. Approval: what the tool wants to do. Error, Notice, Queued: the text.
    /// JobNote: `Kapelle · ` and the note's title.
    /// Turn: when it began, in milliseconds since the epoch. Image: its
    /// address as written. Line: the options, ` · ` between.
    pub text: String,
    /// Code: its language. Detail: the same, or empty for plain text.
    pub lang: String,
    /// Tool: its title. Detail: "Input" or "Output", or under a JobNote
    /// "What the agent was told". Diff: "Change", or "Change, every
    /// occurrence" or "Change, 2 places". Fields, Links, Steps: as Detail. Line: what the call is
    /// for, as its agent said it, or empty. Approval: the tool. Edit: the file.
    /// Image: its description.
    pub title: String,
    /// Tool: running, done, failed. Question: pending, answered, cancelled.
    /// Approval: pending, allowed, denied, cancelled. Queued: held, queued.
    pub status: String,
    /// Tool: command, fileRead, fileChange, search, web, subagent, other.
    pub tool: String,
    /// Tool and Edit: lines added and removed; -1 when not known.
    pub added: i32,
    pub removed: i32,
    /// Text: the block's Markdown, for a window that draws Markdown itself.
    pub source: String,
    /// Thinking, Tool and JobNote: whether there is anything to open, and
    /// whether it is.
    pub openable: bool,
    pub open: bool,
    /// Detail, Diff and the other parts of an opened call: how many lines were cut off; 0 when all
    /// are shown.
    pub hidden_lines: u32,
    /// The last row of a message that is still arriving.
    pub streaming: bool,
    /// Question: `{questions, answers}`. Diff: the lines it took out and
    /// put in, as `[{first, count, added}]` (`change::runs`). A subagent's
    /// Tool row: `{subagent: true, state, agent, lastTool}`
    /// (`SubagentState`), for the window to show it and open its view. Edit:
    /// `{runs, editable}`, the first as a Diff's. The Tool row of an edit the
    /// user reviewed: `{review}`: accepted, edited or rejected. Fields, Links and Steps: a list of
    /// `kapelle_text::call`'s `Field`s, `Link`s or `Step`s.
    /// Otherwise null.
    pub data: Value,
    /// Under an opened tool call: what it offers to copy.
    pub copy: Copy,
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

/// What the window knows of a thread besides its items, for its rows to be
/// built with from the start: what its agents are called (`set_speakers`),
/// how its tasks are (`set_tasks`), and whether its last turn is still
/// running (`set_running`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub speakers: Speakers,
    pub tasks: HashMap<Id, SubagentState>,
    pub running: bool,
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
    /// The edits under review, by the call each is: its approval.
    reviews: HashMap<Id, Id>,
    /// Tool calls and reasoning the user opened.
    opened: HashSet<Id>,
    /// Tool calls whose output is shown whole.
    whole: HashSet<Id>,
    /// The thread has rows before these, not read yet (`prepend`).
    earlier: bool,
}

impl ChatView {
    /// An empty thread. `speaker`: what the agent is called.
    pub fn new(speaker: &str) -> ChatView {
        ChatView::open(speaker, Vec::new(), Vec::new())
    }

    /// A thread with nothing known of it but its agent's name `speaker`.
    pub fn open(speaker: &str, items: Vec<Item>, queue: Vec<QueuedMessage>) -> ChatView {
        ChatView::open_with(Known { speakers: Speakers { now: speaker.into(), ..Speakers::default() }, ..Known::default() }, items, queue)
    }

    /// A thread as rows, rendered once with what is `known` of it: the same
    /// as `open` followed by `set_speakers`, `set_tasks` and `set_running`,
    /// without rendering it again for each.
    pub fn open_with(known: Known, items: Vec<Item>, queue: Vec<QueuedMessage>) -> ChatView {
        ChatView::open_end(known, items, queue, false)
    }

    /// As `open_with`, of the end of a thread when it has rows before `items` (`earlier`).
    pub fn open_end(known: Known, items: Vec<Item>, queue: Vec<QueuedMessage>, earlier: bool) -> ChatView {
        let Known { speakers, tasks, running } = known;
        let mut view = ChatView {
            speakers,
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
            running,
            queue: Vec::new(),
            rows: Vec::new(),
            kept: None,
            tasks,
            reviews: HashMap::new(),
            opened: HashSet::new(),
            whole: HashSet::new(),
            earlier,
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
            ItemBody::ToolCall { tool, title, input, .. } => Some(title::head(*tool, one_line(title), input).1),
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
            Some(ItemBody::ToolCall { title, .. }) => one_line(title),
            _ => self.speakers.at(at),
        }
    }

    /// Who is named over the user message at `at`: the user, but for the
    /// thread's first when someone else wrote it.
    fn sender_of(&self, at: usize) -> &str {
        // The thread's first isn't here while there are rows before these.
        let Some(name) = self.speakers.first_message.as_ref().filter(|_| !self.earlier) else { return "You" };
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

    /// The rows, borrowed: `rows` copies them all.
    pub fn shown_rows(&self) -> &[ChatRow] {
        &self.rows
    }

    /// Whether the thread has rows before these.
    pub fn earlier(&self) -> bool {
        self.earlier
    }

    /// The first row's item: what is read before it is `prepend`ed.
    pub fn first(&self) -> Option<Id> {
        self.roots.first().map(|at| self.items[*at].id)
    }

    pub fn knows(&self, item: Id) -> bool {
        self.index.contains_key(&item)
    }

    /// Whether a question or an approval here waits for the user.
    pub fn asks(&self) -> bool {
        let pending = |body: &ItemBody| matches!(body, ItemBody::Approval { state: ApprovalState::Pending, .. } | ItemBody::Question { state: RequestState::Pending, .. });
        self.items.iter().rev().any(|item| pending(&item.body))
    }

    /// The edits under review that wait for the user, in order.
    pub fn waiting_edits(&self) -> Vec<Id> {
        self.items.iter().map(|item| item.id).filter(|item| self.edit_waits(*item)).collect()
    }

    /// Whether `item` is an edit under review that waits for the user.
    pub fn edit_waits(&self, item: Id) -> bool {
        self.index.get(&item).is_some_and(|at| matches!(self.items[*at].body, ItemBody::Approval { state: ApprovalState::Pending, edit: Some(_), .. }))
    }

    /// Takes in the rows before the first, `items`, each row with what is under it; `earlier`:
    /// there are more before those. Only rows are put in above and changed: none goes, so that
    /// what the user looks at is still there to be kept in its place.
    pub fn prepend(&mut self, items: Vec<Item>, earlier: bool) -> Vec<RowOp> {
        self.earlier = earlier;
        let items: Vec<Item> = items.into_iter().filter(|item| !self.index.contains_key(&item.id)).collect();
        if items.is_empty() {
            return Vec::new();
        }
        let n = items.len();
        self.index.values_mut().for_each(|at| *at += n);
        self.children.values_mut().flatten().for_each(|at| *at += n);
        self.roots.iter_mut().for_each(|at| *at += n);
        self.tops.iter_mut().for_each(|at| *at += n);
        let mut roots = Vec::new();
        for (at, item) in items.iter().enumerate() {
            self.index.insert(item.id, at);
            if let Some(call) = reviewed_call(&item.body) {
                self.reviews.insert(call, item.id);
            }
            match item.parent.filter(|parent| self.index.contains_key(parent)) {
                Some(parent) => self.children.entry(parent).or_default().push(at),
                None => roots.push(at),
            }
        }
        self.items.splice(0..0, items);
        let new = roots.len();
        self.roots.splice(0..0, roots.iter().copied());
        if self.focus.is_some() {
            // The thread's rows kept aside are out of step: rendered when they show again.
            if let Some(kept) = &mut self.kept {
                kept.all = true;
            }
            return Vec::new();
        }
        self.tops = self.roots.clone();
        self.layouts.splice(0..0, vec![Layout::default(); new]);
        self.counts.splice(0..0, vec![0; new]);
        // The new rows' turns, the last of which may be the first one's here.
        let mut changed = BTreeSet::new();
        let mut group = 0;
        while group < new {
            let end = self.turn_of(group).end;
            changed.extend(self.relayout(group));
            group = end;
        }
        // The first row here has another before it now: its line, who says it.
        changed.insert(new);
        let mut ops = Vec::new();
        for group in (0..new).chain(changed.range(new..).copied()) {
            if group < self.tops.len() {
                ops.extend(self.rerender_group(group));
            }
        }
        ops
    }

    pub fn item_added(&mut self, item: Item) -> Vec<RowOp> {
        if self.index.contains_key(&item.id) {
            return self.item_changed(item);
        }
        // Under a row not read yet: it comes with it.
        if self.earlier && item.parent.is_some_and(|parent| !self.index.contains_key(&parent)) {
            return Vec::new();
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
        ops.extend(self.rerender_reviewed(at));
        for other in changed.into_iter().filter(|other| *other != group) {
            ops.extend(self.rerender_group(other));
        }
        self.and_tail(ops)
    }

    /// Renders anew the row of the call that the approval at `at` reviews: it gives way to the
    /// approval's card while that waits, and says after what became of it.
    fn rerender_reviewed(&mut self, at: usize) -> Vec<RowOp> {
        match reviewed_call(&self.items[at].body).and_then(|call| self.index.get(&call)) {
            Some(&call) => self.rerender(call),
            None => Vec::new(),
        }
    }

    /// The review of the call at `at`, if it is an edit that was, or is, under one.
    fn review_of(&self, at: usize) -> Option<(ApprovalState, bool)> {
        match &self.items[*self.index.get(self.reviews.get(&self.items[at].id)?)?].body {
            ItemBody::Approval { state, edit: Some(edit), .. } => Some((*state, edit.changed)),
            _ => None,
        }
    }

    /// The diff of the user's version of the edit at `at`, if they accepted one.
    fn lost_version(&self, at: usize) -> Option<&str> {
        match &self.items[*self.index.get(self.reviews.get(&self.items[at].id)?)?].body {
            ItemBody::Approval { state: ApprovalState::Allowed, edit: Some(edit), .. } if edit.changed => Some(&edit.diff),
            _ => None,
        }
    }

    /// Whether the item at `at` has no row of its own: an edit's call while its card waits, and
    /// that card once it is answered. An edit shows once.
    fn hidden(&self, at: usize) -> bool {
        match &self.items[at].body {
            ItemBody::Approval { state, .. } if reviewed_call(&self.items[at].body).is_some() => *state != ApprovalState::Pending,
            ItemBody::ToolCall { .. } => matches!(self.review_of(at), Some((ApprovalState::Pending, _))),
            _ => false,
        }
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
                _ if self.hidden(self.tops[group]) => Role::Other,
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
        // What has no row parts nothing.
        let seen = |n: &usize| !self.hidden(self.tops[turn.start + n]);
        let work = |n: Option<usize>| n.and_then(|n| roles.get(n)) == Some(&Role::Work);
        (0..roles.len())
            .map(|n| Layout {
                role: roles[n],
                panel_start: work(Some(n)) && !work((0..n).rev().find(seen)),
                panel_end: work(Some(n)) && !work((n + 1..roles.len()).find(seen)),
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
        let mut ops = self.rerender(at);
        if reviewed_call(&self.items[at].body).is_some() {
            ops.extend(self.rerender_reviewed(at));
            // Which of the two has a row changed: the panel around them closes or opens.
            if let Some(group) = self.top_of(at).and_then(|top| self.tops.binary_search(&top).ok()) {
                for changed in self.relayout(group) {
                    ops.extend(self.rerender_group(changed));
                }
            }
        }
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
        if let Some(call) = reviewed_call(&item.body) {
            self.reviews.insert(call, item.id);
        }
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
            (0..rows.len()).filter(|n| !matches!(rows[*n].kind, RowKind::Speaker | RowKind::Turn | RowKind::Question | RowKind::Approval | RowKind::Edit)).collect()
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
            // Codex's searches of the web say no more than their row.
            ItemBody::ToolCall { tool: ToolKind::Web, title, input, output, .. } if input == title => !output.is_empty(),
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
            // The first row of a thread's end: who was speaking before it isn't known yet, and a
            // header can be put above it then, but not taken from under the user's eyes.
            body if speaks(body) && before.is_none() && self.earlier && self.focus.is_none() && self.roots.first() == Some(&at) => None,
            body if speaks(body) && !before.is_some_and(|before| speaks(&self.items[before].body)) => Some(self.speaker_at(item.created_at)),
            _ => None,
        };
        if let Some(name) = speaker {
            rows.push(ChatRow { text: name.into(), ..row("s", RowKind::Speaker) });
        }
        if self.hidden(at) {
            return;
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
                let call = Call { kind: *tool, title: one_line(title), input, output };
                let (kind, title) = title::head(*tool, call.title, input);
                let (added, removed) = match (added, removed) {
                    (None, None) if *status == ToolStatus::Done => call::counts(&call).unzip(),
                    _ => (*added, *removed),
                };
                rows.push(ChatRow {
                    title,
                    status: match status {
                        ToolStatus::Running => "running",
                        ToolStatus::Done => "done",
                        ToolStatus::Failed => "failed",
                    }
                    .into(),
                    tool: match kind {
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
                    data: match (&subagent, self.review_of(at)) {
                        (Some(subagent), _) => subagent.data(),
                        (_, Some((ApprovalState::Allowed, true))) => json!({"review": "edited"}),
                        (_, Some((ApprovalState::Allowed, false))) => json!({"review": "accepted"}),
                        (_, Some((ApprovalState::Denied, _))) => json!({"review": "rejected"}),
                        _ => Value::Null,
                    },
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
                let mut shown = call::shown(&call);
                // An edit the user changed that failed: what they made of it, which is nowhere else.
                if let Some(diff) = self.lost_version(at).filter(|_| *status == ToolStatus::Failed) {
                    shown.input = vec![Part::Diff { title: "Your version, which didn't land".into(), text: diff.to_string() }];
                }
                self.render_call(item.id, shown, &row, rows);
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
            ItemBody::Approval { state: ApprovalState::Pending, edit: Some(edit), .. } => rows.push(ChatRow {
                title: edit.path.clone(),
                text: edit.diff.clone(),
                status: "pending".into(),
                added: edit.added as i32,
                removed: edit.removed as i32,
                data: json!({"runs": change::runs(&edit.diff), "editable": edit.editable}),
                ..row("t", RowKind::Edit)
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

/// What is under an opened tool call: a row for each part of what it was given, then of what came
/// back.
impl ChatView {
    fn render_call(&self, item: Id, shown: Shown, row: &impl Fn(&str, RowKind) -> ChatRow, rows: &mut Vec<ChatRow>) {
        let whole = self.whole.contains(&item);
        let cut = |text: String| if whole { (text, 0) } else { head(&text) };
        let first = rows.len();
        let inputs = shown.input.len();
        for (n, part) in shown.input.into_iter().chain(shown.output).enumerate() {
            let id = if n < inputs { format!("in{n}") } else { format!("out{}", n - inputs) };
            let listed = |kind, title, all: Vec<Value>| {
                let hidden = if whole { 0 } else { all.len().saturating_sub(OUTPUT_LINES) };
                let shown = all.len() - hidden;
                ChatRow { title, data: Value::Array(all.into_iter().take(shown).collect()), hidden_lines: hidden as u32, ..row(&id, kind) }
            };
            rows.push(match part {
                Part::Line { said, options } => ChatRow { title: said, text: options.join(" · "), ..row(&id, RowKind::Line) },
                Part::Code { text, lang } => {
                    let (text, hidden_lines) = cut(text);
                    ChatRow { text, lang, hidden_lines, ..row(&id, RowKind::Detail) }
                }
                Part::Text { title, text } => {
                    let (text, hidden_lines) = cut(text);
                    ChatRow { title, text, hidden_lines, ..row(&id, RowKind::Detail) }
                }
                Part::Diff { title, text } => {
                    let (text, hidden_lines) = cut(text);
                    ChatRow { title, data: json!(change::runs(&text)), text, hidden_lines, ..row(&id, RowKind::Diff) }
                }
                Part::Fields { title, fields } => {
                    let (fields, hidden_lines) = if whole { (fields, 0) } else { head_fields(fields) };
                    ChatRow { title, data: json!(fields), hidden_lines, ..row(&id, RowKind::Fields) }
                }
                Part::Links { title, links } => listed(RowKind::Links, title, links.iter().map(|link| json!(link)).collect()),
                Part::Steps { title, steps } => listed(RowKind::Steps, title, steps.iter().map(|step| json!(step)).collect()),
            });
        }
        if shown.output_json && let Some(row) = rows.get_mut(first + inputs) {
            row.copy = Copy::Output;
        }
        if shown.input_json && let Some(row) = rows[first..].first_mut().filter(|row| row.copy == Copy::None) {
            row.copy = if inputs > 0 { Copy::Input } else { Copy::InputByOutput };
        }
    }

    /// What the tool call `item` was given, or answered, as it was stored.
    pub fn json_of(&self, item: Id, which: Copy) -> Option<String> {
        match (&self.items[*self.index.get(&item)?].body, which) {
            (ItemBody::ToolCall { input, .. }, Copy::Input | Copy::InputByOutput) => Some(input.clone()),
            (ItemBody::ToolCall { output, .. }, Copy::Output) => Some(output.clone()),
            _ => None,
        }
    }
}

/// The first non-empty line, trimmed: a tool's title stays on one line even when a saved
/// thread holds a multi-line command.
fn one_line(text: &str) -> &str {
    text.trim_start().lines().next().unwrap_or("").trim_end()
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

/// The call an approval reviews as an edit, if it does.
fn reviewed_call(body: &ItemBody) -> Option<Id> {
    match body {
        ItemBody::Approval { edit: Some(edit), .. } => edit.call,
        _ => None,
    }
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
    let first = rows.len();
    for (n, (block, source)) in source_blocks(text).into_iter().enumerate() {
        let part = n.to_string();
        rows.push(match block {
            Block::Text { html } => ChatRow { text: html, source, ..row(&part, RowKind::Text) },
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

/// The first fields, up to `OUTPUT_LINES` lines of them, and how many more lines there are.
fn head_fields(fields: Vec<Field>) -> (Vec<Field>, u32) {
    let (mut kept, mut room, mut hidden) = (Vec::new(), OUTPUT_LINES, 0);
    for mut field in fields {
        let lines = if let call::Value::Block(text) = &field.value { text.lines().count().max(1) } else { 1 };
        if room == 0 {
            hidden += lines;
            continue;
        }
        if let call::Value::Block(text) = &mut field.value
            && lines > room
        {
            *text = text.lines().take(room).collect::<Vec<_>>().join("\n");
            hidden += lines - room;
        }
        room = room.saturating_sub(lines);
        kept.push(field);
    }
    (kept, hidden as u32)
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

#[cfg(test)]
mod tests;
