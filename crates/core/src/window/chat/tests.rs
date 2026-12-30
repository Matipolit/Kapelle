use super::*;
use crate::model::tests::thread_at;
use crate::model::{AgentSwitch, Question, QuestionOption};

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
    assert!(rows.iter().all(|row| !row.streaming));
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
    let ops = view.item_changed(Item { body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Allowed, edit: None }, ..ask });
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
    let agent = item(tool(ToolKind::Command, "grep x", "{\"command\": \"grep x\"}", &output));
    let mut view = ChatView::open("Claude", vec![agent.clone()], vec![]);
    use RowKind::*;
    assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
    assert!(view.rows()[1].openable && !view.rows()[1].open);

    view.toggle(agent.id);
    let rows = view.rows();
    assert_eq!(kinds(&rows), [Speaker, Tool, Detail, Detail]);
    assert!(rows[1].open);
    assert_eq!((rows[2].title.as_str(), rows[2].text.as_str(), rows[2].hidden_lines), ("", "grep x", 0));
    assert_eq!((rows[3].title.as_str(), rows[3].text.lines().count(), rows[3].hidden_lines), ("Output", 40, 60));
    assert!(rows[3].text.starts_with("line 1\n") && rows[3].text.ends_with("line 40"));

    view.show_all(agent.id);
    let rows = view.rows();
    assert_eq!((rows[3].text.lines().count(), rows[3].hidden_lines), (100, 0));

    view.toggle(agent.id);
    assert_eq!(kinds(&view.rows()), [Speaker, Tool]);
    // Opened again, the output is still shown whole.
    view.toggle(agent.id);
    assert_eq!(view.rows()[3].hidden_lines, 0);

    // Long lines are shown whole, an endless one isn't until asked for.
    for (output, shown) in [(["x".repeat(900), "y".repeat(3_000)].join("\n"), 3_901), ("x".repeat(256_000), 40_000)] {
        let agent = item(tool(ToolKind::Command, "cat x", "{\"command\": \"cat x\"}", &output));
        let mut view = ChatView::open("Claude", vec![agent.clone()], vec![]);
        view.toggle(agent.id);
        assert_eq!((view.rows()[3].text.len(), view.rows()[3].hidden_lines), (shown, u32::from(shown < output.len())));
        view.show_all(agent.id);
        assert_eq!(view.rows()[3].text.len(), output.len());
    }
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
    ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Pending, edit: None }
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
    let answered = Item { body: ItemBody::Approval { request: "r1".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Allowed, edit: None }, ..ask.clone() };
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
    assert_eq!((rows[4].title.as_str(), rows[4].text.as_str(), rows[5].text.as_str()), ("Prompt", "Count the files.", "Task 1 started."));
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
fn a_thread_opened_with_what_is_known_needs_telling_no_more() {
    let at = |at: Ts, item: Item| Item { created_at: at, ..item };
    let input = "{\n  \"title\": \"Count files\",\n  \"task\": \"Count the files.\"\n}";
    let call = at(1_200, item(tool(ToolKind::Subagent, "Count files", input, "Task 1 started.")));
    let items = vec![at(1_000, user("a")), at(1_100, assistant("one", false)), call.clone(), at(2_000, user("b")), at(2_100, assistant("two", true))];
    let known = Known {
        speakers: Speakers { until: vec![(1_500, "Claude".into())], now: "Codex".into(), first_message: None },
        tasks: [(call.id, SubagentState { state: "running".into(), agent: "Codex · gpt-5.5".into(), last_tool: "ls".into() })].into(),
        running: true,
    };
    let queue = vec![queued("next", false)];
    // The same rows as a thread opened bare and told afterwards.
    let mut told = ChatView::open("", items.clone(), queue.clone());
    told.set_speakers(known.speakers.clone());
    told.set_tasks(known.tasks.clone());
    told.set_running(true);
    let mut view = ChatView::open_with(known.clone(), items, queue);
    assert_eq!(view.rows(), told.rows());
    assert_eq!(view.shown_rows(), told.shown_rows());
    // Told the same again, it has nothing to do.
    assert!(view.set_speakers(known.speakers).is_empty());
    assert!(view.set_tasks(known.tasks).is_empty());
    assert!(view.set_running(true).is_empty());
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
    // Nothing changed meanwhile: the same rows.
    view.set_focus(Some(call.id));
    assert!(view.set_focus(None));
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
    assert!(view.set_focus(None));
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
    assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Line]);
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
                edit: None,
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

// ---- A thread a part at a time

/// A thread of three turns, each a message, work and an answer, with a subagent in the second.
fn long_thread() -> Vec<Item> {
    let mut items = Vec::new();
    for turn in ["one", "two", "three"] {
        items.push(user(turn));
        items.push(reasoning());
        let agent = item(tool(ToolKind::Subagent, "Look", r#"{"prompt": "Look."}"#, "found"));
        let under = child(&agent, tool(ToolKind::Search, "fn main", "", "x"));
        items.extend([agent, under]);
        items.push(item(tool(ToolKind::Command, "ls", "", "a")));
        items.push(assistant(&format!("answer {turn}"), false));
    }
    items
}

fn end_of(items: &[Item], from: usize) -> ChatView {
    ChatView::open_end(Known { speakers: Speakers { now: "Claude".into(), ..Speakers::default() }, ..Known::default() }, items[from..].to_vec(), vec![QueuedMessage { id: Id(uuid::Uuid::nil()), ..queued("next", false) }], from > 0)
}

#[test]
fn earlier_items_go_before_and_keep_the_rows_after() {
    let items = long_thread();
    let whole = end_of(&items, 0);
    // Cut anywhere between rows: a subagent's work comes with its call.
    let cuts = (1..items.len()).filter(|at| items[*at].parent.is_none());
    for cut in cuts {
        let mut view = end_of(&items, cut);
        assert_eq!(view.first(), Some(items[cut].id));
        let mut rows = view.rows();
        let before: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let ops = view.prepend(items[..cut].to_vec(), false);
        // None of the rows there goes: what the user looks at stays where it is.
        assert!(!ops.iter().any(|op| matches!(op, RowOp::Remove(_))), "cut at {cut}");
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows(), "cut at {cut}: the changes give the rows");
        assert_eq!(rows, whole.rows(), "cut at {cut}: as if opened whole");
        let after: Vec<String> = rows.iter().map(|row| row.id.clone()).filter(|id| before.contains(id)).collect();
        assert_eq!(after, before, "cut at {cut}: in order");
        // It goes on as one that was opened whole.
        let more = assistant("and more", false);
        let mut same = end_of(&items, 0);
        same.item_added(more.clone());
        apply(&mut rows, view.item_added(more));
        assert_eq!((&rows, view.rows()), (&same.rows(), same.rows()));
    }
}

#[test]
fn pages_put_together_are_the_thread() {
    let items = long_thread();
    let roots: Vec<usize> = (0..items.len()).filter(|at| items[*at].parent.is_none()).collect();
    let mut view = end_of(&items, roots[11]);
    let mut rows = view.rows();
    for page in [7..11, 3..7, 0..3] {
        assert!(view.earlier());
        let ops = view.prepend(items[roots[page.start]..roots[page.end]].to_vec(), page.start > 0);
        apply(&mut rows, ops);
        assert_eq!(rows, view.rows());
    }
    assert_eq!(rows, end_of(&items, 0).rows());
}

#[test]
fn no_more_is_asked_once_there_is_none_earlier() {
    let items = long_thread();
    let mut view = end_of(&items, 6);
    assert!(view.earlier());
    view.prepend(items[..6].to_vec(), false);
    assert!(!view.earlier());
    // Items it has already are taken once.
    let rows = view.rows();
    assert!(view.prepend(items[..6].to_vec(), false).is_empty());
    assert_eq!(view.rows(), rows);
    assert!(!ChatView::open("Claude", items, vec![]).earlier());
}

#[test]
fn what_comes_under_a_row_not_loaded_waits_for_it() {
    let items = long_thread();
    let mut view = end_of(&items, 6);
    let rows = view.rows();
    // The first turn's subagent, whose call isn't here, asks something.
    let ask = child(&items[2], pending_approval());
    assert!(view.item_added(ask.clone()).is_empty());
    assert_eq!(view.rows(), rows, "no row of its own out of nowhere");
    assert!(!view.knows(ask.id) && !view.asks());
    let mut page = items[..6].to_vec();
    page.insert(4, ask.clone());
    view.prepend(page, false);
    assert!(view.knows(ask.id) && view.asks());
}

#[test]
fn earlier_items_come_in_while_a_subagent_is_shown() {
    let items = long_thread();
    let mut view = end_of(&items, 6);
    view.set_focus(Some(items[8].id));
    let shown = view.rows();
    assert!(view.prepend(items[..6].to_vec(), false).is_empty());
    assert_eq!(view.rows(), shown);
    view.set_focus(None);
    assert_eq!(view.rows(), end_of(&items, 0).rows());
}

#[test]
fn a_tasks_first_message_is_named_only_once_it_is_known() {
    let items = long_thread();
    let known = || Known { speakers: Speakers { now: "Codex".into(), first_message: Some("Claude".into()), ..Speakers::default() }, ..Known::default() };
    let mut view = ChatView::open_end(known(), items[6..].to_vec(), vec![], true);
    assert_eq!(view.rows()[0].text, "You", "not the thread's first");
    view.prepend(items[..6].to_vec(), false);
    let speakers: Vec<String> = view.rows().into_iter().filter(|row| row.kind == RowKind::Speaker && row.stripe == Stripe::User).map(|row| row.text).collect();
    assert_eq!(speakers, ["Claude", "You", "You"]);
}

// Edits under review.

fn review(call: &Item, state: ApprovalState, changed: bool) -> ItemBody {
    let edit = crate::model::EditAsked { call: Some(call.id), path: "src/a.rs".into(), diff: " x\n-a\n+b".into(), added: 1, removed: 1, editable: true, changed };
    ItemBody::Approval { request: "r1".into(), tool: "Edit".into(), summary: "{}".into(), state, edit: Some(edit) }
}

fn change_call() -> Item {
    item(running(tool(ToolKind::FileChange, "/w/src/a.rs", r#"{"file_path":"/w/src/a.rs","old_string":"a","new_string":"b"}"#, "")))
}

#[test]
fn an_edit_that_waits_is_one_row_and_one_line_once_answered() {
    use RowKind::*;
    for (state, changed, tag) in [
        (ApprovalState::Allowed, false, json!("accepted")),
        (ApprovalState::Allowed, true, json!("edited")),
        (ApprovalState::Denied, false, json!("rejected")),
        (ApprovalState::Cancelled, false, Value::Null),
    ] {
        let (read, call) = (item(tool(ToolKind::FileRead, "src/a.rs", "", "")), change_call());
        let ask = item(review(&call, ApprovalState::Pending, false));
        let mut view = ChatView::open("Claude", vec![user("go"), read, call.clone()], vec![]);
        view.set_running(true);
        let mut rows = view.rows();
        let step = |ops: Vec<RowOp>, view: &ChatView, rows: &mut Vec<ChatRow>| {
            apply(rows, ops);
            assert_eq!(*rows, view.rows());
        };
        let ops = view.item_added(ask.clone());
        step(ops, &view, &mut rows);
        // Its call's own row gives way to the card, and the panel before it closes.
        assert_eq!(panels(&rows)[3..], [(Tool, Panel::Only), (Edit, Panel::None)]);
        let card = &rows[4];
        assert_eq!((card.title.as_str(), card.text.as_str(), card.added, card.removed, card.status.as_str(), card.item.clone()), ("src/a.rs", " x\n-a\n+b", 1, 1, "pending", ask.id.to_string()));
        assert_eq!(card.data, json!({ "runs": change::runs(" x\n-a\n+b"), "editable": true }));
        assert!(view.asks());
        assert_eq!(view.row_of(ask.id), Some(4));

        let ops = view.item_changed(Item { body: review(&call, state, changed), ..ask.clone() });
        step(ops, &view, &mut rows);
        assert_eq!(panels(&rows)[3..], [(Tool, Panel::Top), (Tool, Panel::Bottom)], "the call's row alone, in the panel");
        assert_eq!(rows[4].data["review"], tag);
        // More work: the panel goes on past the answered card.
        let ops = view.item_added(item(tool(ToolKind::Command, "cargo test", "", "")));
        step(ops, &view, &mut rows);
        assert_eq!(panels(&rows)[3..], [(Tool, Panel::Top), (Tool, Panel::Middle), (Tool, Panel::Bottom)]);
        // Read again from the store, the same.
        let items = view.items.clone();
        let mut again = ChatView::open("Claude", items, vec![]);
        again.set_running(true);
        assert_eq!(again.rows(), rows);
    }
}

#[test]
fn an_edit_of_a_subagent_is_asked_in_the_thread_and_in_its_view() {
    let start = item(running(tool(ToolKind::Subagent, "Tidy", "{\"prompt\": \"Tidy.\"}", "")));
    let call = Item { parent: Some(start.id), ..change_call() };
    let ask = child(&start, review(&call, ApprovalState::Pending, false));
    let mut view = ChatView::open("Claude", vec![user("go"), start.clone(), call.clone(), ask.clone()], vec![]);
    assert_eq!(view.rows().iter().filter(|row| row.kind == RowKind::Edit).count(), 1);
    assert!(view.set_focus(Some(start.id)));
    let kinds: Vec<RowKind> = view.rows().iter().map(|row| row.kind).filter(|kind| matches!(kind, RowKind::Edit | RowKind::Tool)).collect();
    assert_eq!(kinds, [RowKind::Edit], "not its call's row too");
    let ops = view.item_changed(Item { body: review(&call, ApprovalState::Allowed, true), ..ask });
    assert!(!ops.is_empty());
    assert!(view.set_focus(None));
    assert!(!view.rows().iter().any(|row| row.kind == RowKind::Edit));
}

#[test]
fn the_call_of_an_edit_read_later_has_its_tag_too() {
    let call = change_call();
    let ask = item(review(&call, ApprovalState::Allowed, true));
    let mut view = ChatView::open_end(Known::default(), vec![ask, item(tool(ToolKind::Command, "ls", "", ""))], vec![], true);
    assert!(!view.rows().iter().any(|row| row.kind == RowKind::Edit));
    let mut rows = view.rows();
    let ops = view.prepend(vec![user("go"), call.clone()], false);
    apply(&mut rows, ops);
    assert_eq!(rows, view.rows());
    let row = rows.iter().find(|row| row.kind == RowKind::Tool && row.item == call.id.to_string()).unwrap();
    assert_eq!(row.data["review"], "edited");
}

#[test]
fn an_edit_of_the_users_that_failed_shows_their_version() {
    let failed = ItemBody::ToolCall { tool: ToolKind::FileChange, title: "/w/src/a.rs".into(), input: r#"{"file_path":"/w/src/a.rs","old_string":"a","new_string":"agents"}"#.into(), output: "File changed.".into(), status: ToolStatus::Failed, added: None, removed: None };
    let call = item(failed);
    let mut view = ChatView::open("Claude", vec![user("go"), call.clone(), item(review(&call, ApprovalState::Allowed, true))], vec![]);
    view.toggle(call.id);
    let rows = view.rows();
    let diff = rows.iter().find(|row| row.kind == RowKind::Diff).unwrap();
    assert_eq!((diff.title.as_str(), diff.text.as_str()), ("Your version, which didn't land", " x\n-a\n+b"));
}

#[test]
fn a_tools_row_shows_what_landed() {
    let input = json!({ "file_path": "/w/a", "landed": " x\n-a\n+mine\n@@\n+more" }).to_string();
    let call = item(tool(ToolKind::FileChange, "/w/a", &input, "ok"));
    let mut view = ChatView::open("Claude", vec![user("go"), call.clone()], vec![]);
    view.toggle(call.id);
    let diff = view.rows().into_iter().find(|row| row.kind == RowKind::Diff).unwrap();
    assert_eq!(diff.text, " x\n-a\n+mine\n@@\n+more");
    assert_eq!(diff.data, json!([{ "first": 1, "count": 1, "added": false }, { "first": 2, "count": 1, "added": true }, { "first": 4, "count": 1, "added": true }]));
}

#[test]
fn a_multiline_tool_title_shows_only_its_first_line() {
    let call = item(tool(ToolKind::Command, "echo one\necho two\n", "{\"CommandLine\":\"echo one\\necho two\\n\"}", "one\ntwo\n"));
    let view = ChatView::open("Antigravity", vec![user("go"), call], vec![]);
    let row = view.rows().into_iter().find(|row| row.kind == RowKind::Tool).unwrap();
    assert_eq!(row.title, "echo one");
}

#[test]
fn a_call_is_titled_in_words_wherever_it_shows() {
    let read = tool(ToolKind::Other, "Run mcp_kapelle_be5802e6_Read", r#"{"file_path": "/a/b.rs"}"#, "x");
    let jira = tool(ToolKind::Other, "mcp__atlassian__getJiraIssue", "{}", "x");
    let rows = ChatView::open("Claude", vec![item(read.clone()), item(jira)], vec![]).rows();
    assert_eq!((rows[1].tool.as_str(), rows[1].title.as_str()), ("fileRead", "/a/b.rs"));
    assert_eq!((rows[2].tool.as_str(), rows[2].title.as_str()), ("other", "Atlassian · Get Jira issue"));
    // As what a subagent used last, too.
    let call = item(tool(ToolKind::Subagent, "Look", "{\"prompt\": \"look\"}", ""));
    let rows = ChatView::open("Claude", vec![call.clone(), child(&call, read)], vec![]).rows();
    assert_eq!(rows[1].data["lastTool"], "/a/b.rs");
}

#[test]
fn an_opened_command_reads_as_one() {
    let input = r#"{"command": "a\nb", "description": "Do it", "timeout": 600000}"#;
    let (view, id, rows) = opened(tool(ToolKind::Command, "a", input, "done"));
    use RowKind::*;
    assert_eq!(kinds(&rows), [Speaker, Tool, Line, Detail, Detail]);
    assert_eq!((rows[2].title.as_str(), rows[2].text.as_str(), rows[2].copy), ("Do it", "timeout 10 min", Copy::Input));
    assert_eq!((rows[3].title.as_str(), rows[3].text.as_str(), rows[3].lang.as_str(), rows[3].copy), ("", "a\nb", "sh", Copy::None));
    assert_eq!((rows[4].title.as_str(), rows[4].text.as_str(), rows[4].copy), ("Output", "done", Copy::None));
    assert_eq!(view.json_of(id, Copy::Input).as_deref(), Some(input));
    // All of it is on the panel its row is on.
    assert!(rows[1..].iter().all(|row| row.panel != Panel::None));
}

#[test]
fn a_button_by_the_output_says_when_it_copies_the_input() {
    let input = r#"{"file_path": "/a"}"#;
    // The row says all that was given: there is no part of the input to have the button.
    let (view, id, rows) = opened(tool(ToolKind::FileRead, "/a", input, "text"));
    assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Detail]);
    assert_eq!((rows[2].title.as_str(), rows[2].copy), ("Output", Copy::InputByOutput));
    assert_eq!(view.json_of(id, rows[2].copy).as_deref(), Some(input));
}

#[test]
fn an_edit_of_several_places_is_counted() {
    let input = r#"{"Path": "/a", "Edits": [{"Target": "a", "Replacement": "b"}, {"Target": "c", "Replacement": ""}]}"#;
    let (_, _, rows) = opened(tool(ToolKind::FileChange, "File ../a", input, "{}"));
    assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Diff]);
    assert_eq!((rows[1].title.as_str(), rows[1].added, rows[1].removed), ("/a", 1, 2));
    assert_eq!((rows[2].title.as_str(), rows[2].copy), ("Change, 2 places", Copy::Input));
    // Not before it is done.
    let mut body = tool(ToolKind::FileChange, "/a", input, "");
    if let ItemBody::ToolCall { status, .. } = &mut body {
        *status = ToolStatus::Failed;
    }
    assert_eq!(opened(body).2[1].added, -1);
}

#[test]
fn output_joins_the_parts_of_a_call_that_runs() {
    let input = r#"{"command": "ls", "description": "Look"}"#;
    let mut body = tool(ToolKind::Command, "ls", input, "");
    if let ItemBody::ToolCall { status, .. } = &mut body {
        *status = ToolStatus::Running;
    }
    let call = item(body);
    let mut view = ChatView::open("Claude", vec![call.clone()], vec![]);
    view.toggle(call.id);
    let mut rows = view.rows();
    use RowKind::*;
    assert_eq!(kinds(&rows), [Speaker, Tool, Line, Detail]);
    let ops = view.item_changed(Item { body: tool(ToolKind::Command, "ls", input, "a.rs"), ..call });
    assert!(ops.iter().all(|op| matches!(op, RowOp::Set(1..=3, _) | RowOp::Insert(4, _))), "{ops:?}");
    apply(&mut rows, ops);
    assert_eq!(rows, view.rows());
    assert_eq!(kinds(&rows), [Speaker, Tool, Line, Detail, Detail]);
}

#[test]
fn a_json_reply_is_fields_cut_like_any_output() {
    let reply = serde_json::to_string(&(0..100).map(|n| (format!("k{n:03}"), n)).collect::<std::collections::BTreeMap<_, _>>()).unwrap();
    let (mut view, id, rows) = opened(tool(ToolKind::Other, "mcp__x__y", r#"{"id": 1}"#, &reply));
    use RowKind::*;
    assert_eq!(kinds(&rows), [Speaker, Tool, Fields, Fields]);
    assert_eq!((rows[2].title.as_str(), rows[2].copy, rows[3].title.as_str(), rows[3].copy), ("Input", Copy::Input, "Output", Copy::Output));
    assert_eq!(rows[2].data, json!([{"depth": 0, "label": "Id", "value": {"is": "plain", "text": "1"}}]));
    assert_eq!((rows[3].data.as_array().unwrap().len(), rows[3].hidden_lines), (40, 60));
    assert_eq!(view.json_of(id, Copy::Output).as_deref(), Some(reply.as_str()));
    view.show_all(id);
    assert_eq!((view.rows()[3].data.as_array().unwrap().len(), view.rows()[3].hidden_lines), (100, 0));
    // A long text in one is cut too.
    let long = json!({"a": 1, "text": "x\n".repeat(100), "z": 2}).to_string();
    let (_, _, rows) = opened(tool(ToolKind::Other, "mcp__x__y", "", &long));
    let fields = rows[2].data.as_array().unwrap();
    assert_eq!((fields.len(), fields[2]["value"]["text"].as_str().unwrap().lines().count(), rows[2].hidden_lines), (3, 38, 62));
}

#[test]
fn links_and_steps_are_rows_of_their_own() {
    let (_, _, rows) = opened(tool(ToolKind::Web, "cats", r#"{"query": "cats"}"#, r#"Links: [{"title":"Cats","url":"https://cats.org/a"}]"#));
    assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Links]);
    assert_eq!((rows[2].title.as_str(), &rows[2].data, rows[2].copy), ("Results", &json!([{"title": "Cats", "url": "https://cats.org/a", "site": "cats.org"}]), Copy::InputByOutput));
    let (_, _, rows) = opened(tool(ToolKind::Other, "update_steps", r#"{"steps": [{"title": "A", "status": "done"}]}"#, "OK"));
    assert_eq!(kinds(&rows), [RowKind::Speaker, RowKind::Tool, RowKind::Steps, RowKind::Detail]);
    assert_eq!(rows[2].data, json!([{"title": "A", "state": "done"}]));
}

#[test]
fn a_search_of_the_web_that_says_nothing_more_doesnt_open() {
    let rows = ChatView::open("Codex", vec![item(tool(ToolKind::Web, "cats", "cats", ""))], vec![]).rows();
    assert!(!rows[1].openable);
}
