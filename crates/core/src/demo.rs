//! A made-up project and threads, for looking at the window and measuring
//! it without an agent: `kapelle --seed-demo`.

use std::path::Path;

use crate::model::{
    ApprovalState, ContextUse, Id, Item, ItemBody, ModelChoice, PermissionMode, Project, Question, QuestionOption,
    RequestState, Thread, TitleSource, ToolKind, ToolStatus, Ts,
};
use crate::store::{Store, StoreResult};

const DAY: Ts = 86_400_000;

/// Puts a project "demo" at `folder` into the store, with a thread of
/// `items` items that has every kind of item in it, and two older threads,
/// one of them settled. Returns the project's and the long thread's ids.
pub fn seed(store: &Store, now: Ts, items: usize, folder: &Path) -> StoreResult<(Id, Id)> {
    let project =
        Project { id: Id::new(), machine: store.machine(), title: "demo".into(), path: folder.into(), created_at: now, last_used_at: now, color: Some(0), scratch: false };
    store.put_project(&project)?;
    let thread = |title: &str, at: Ts, settled: bool| Thread {
        id: Id::new(),
        project: project.id,
        title: title.into(),
        title_source: TitleSource::Generated,
        provider: "claude".into(),
        session: None,
        model: ModelChoice { provider: "claude".into(), model: "default".into(), options: [("effort".into(), "high".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        created_at: at,
        last_activity_at: at,
        settled_at: settled.then_some(at),
        unsettled_at: None,
        context: None,
        folder: None,
        imported: None,
        fork_session: false,
    };
    let item = |thread: Id, parent: Option<Id>, at: Ts, body: ItemBody| Item { id: Id::new(), thread, parent, created_at: at, updated_at: at, body };

    for (title, age, settled) in [("Voice echo on calls", 2 * DAY, false), ("Fuel model units", 9 * DAY, true)] {
        let small = thread(title, now - age, settled);
        store.put_thread(&small)?;
        store.append_item(&item(small.id, None, now - age, ItemBody::UserMessage { text: format!("{title}: where does it come from?") }))?;
        store.append_item(&item(small.id, None, now - age, ItemBody::AssistantMessage { text: reply(0), streaming: false }))?;
    }

    let long = Thread { context: Some(ContextUse { used: 61_812, window: 200_000 }), ..thread("Every kind of row", now, false) };
    store.put_thread(&long)?;
    // The subagent the next item belongs to.
    let mut agent = None;
    for n in 0..items {
        let at = now - (items - n) as Ts * 1000;
        let round = n / 10;
        let (parent, body) = match n % 10 {
            // Now and then a turn the agent began itself, after its subagent.
            5 if round % 4 == 3 => (None, ItemBody::TurnStart),
            0 | 5 => (None, ItemBody::UserMessage { text: format!("Step {n}: the member list jumps when I scroll up in a big server. Can you find out **why**?") }),
            // A short word on the way, then the work goes on.
            2 if round % 2 == 1 => (None, ItemBody::AssistantMessage { text: "Let me look at how pages are requested first.".into(), streaming: false }),
            1 => (None, ItemBody::Reasoning { text: "The list is paged; a page arriving above the viewport would move everything below it.".into(), streaming: false }),
            2 => (None, tool(ToolKind::Command, "cargo test -p kapelle-core view", "{\n  \"command\": \"cargo test -p kapelle-core view\"\n}", &lines(100), None)),
            3 => (None, tool(ToolKind::FileChange, "crates/core/src/view.rs", "{\n  \"file_path\": \"crates/core/src/view.rs\"\n}", "The file has been updated.", Some((12, 3)))),
            6 => (None, match round % 4 {
                0 => ItemBody::Question {
                    request: format!("demo-{n}"),
                    questions: vec![Question {
                        question: "Which pages should stay loaded?".into(),
                        header: "Paging".into(),
                        options: vec![
                            QuestionOption { label: "Only what is visible".into(), description: "Least memory.".into() },
                            QuestionOption { label: "A page either side".into(), description: "Smoother scrolling.".into() },
                        ],
                        multi_select: false,
                    }],
                    state: RequestState::Answered,
                    answers: [("Which pages should stay loaded?".to_string(), vec!["A page either side".to_string()])].into(),
                },
                1 => ItemBody::Approval {
                    request: format!("demo-{n}"),
                    tool: "Bash".into(),
                    summary: "git stash && cargo clean".into(),
                    state: ApprovalState::Allowed,
                },
                2 => ItemBody::notice("Stopped."),
                _ => ItemBody::Error { message: "Claude Code stopped unexpectedly: the connection was reset".into() },
            }),
            7 => (None, tool(ToolKind::Subagent, "Find where pages are requested", "{\n  \"description\": \"Find where pages are requested\"\n}", "It is in `request_page`.", None)),
            8 => (agent, tool(ToolKind::Command, "grep -rn request_page crates/", "", "crates/core/src/view.rs:212:    fn request_page(&self) {", None)),
            // Now and then an image from the disk.
            9 if round % 3 == 1 => (None, ItemBody::AssistantMessage { text: format!("{}\n![Kapelle's icon](crates/app/src/icons/kapelle.svg)\n", reply(n)), streaming: false }),
            _ => (None, ItemBody::AssistantMessage { text: reply(n), streaming: false }),
        };
        let item = item(long.id, parent, at, body);
        if n % 10 == 7 {
            agent = Some(item.id);
        }
        store.append_item(&item)?;
    }
    Ok((project.id, long.id))
}

fn tool(kind: ToolKind, title: &str, input: &str, output: &str, changed: Option<(u32, u32)>) -> ItemBody {
    ItemBody::ToolCall {
        tool: kind,
        title: title.into(),
        input: input.into(),
        output: output.into(),
        status: ToolStatus::Done,
        added: changed.map(|(added, _)| added),
        removed: changed.map(|(_, removed)| removed),
    }
}

/// A test run's output of `count` lines.
fn lines(count: usize) -> String {
    (1..=count).map(|n| format!("test view::tests::case_{n:03} ... ok\n")).collect()
}

/// About 2 KB of Markdown, with what replies tend to have in them.
fn reply(n: usize) -> String {
    format!(
        "## What happens (step {n})

The list asks for **one page at a time**, and a page that arrives *above* what is on screen is put in
without keeping the place. Everything below it moves down by that page's height, which looks like a jump.
The request is made in `crates/core/src/view.rs:212`; see also the [design](docs/superpowers/specs/2026-11-25-kapelle-core-design.md)
and [Qt's own notes on views](https://doc.qt.io/qt-6/qml-qtquick-listview.html).

1. A page arrives for rows `0..50`.
2. The rows are inserted at the top.
3. The view keeps its `contentY`, so what was at the top is now fifty rows further down.

```rust
/// Keeps what is on screen where it is while rows are put in above it.
fn insert_above(view: &mut View, rows: Vec<Row>) {{
    let height: f64 = rows.iter().map(Row::height).sum();
    view.rows.splice(0..0, rows);
    view.content_y += height; // the fix
}}
```

| Case | Before | After |
|---|---|---|
| A page above | jumps | stays |
| A page below | stays | stays |

- [x] Found the cause
- [ ] Decide whether to keep a page either side loaded

> A view should never move what the user is looking at because of something they can't see.

That is the whole of it. If you want, I can also make the pages overlap by a few rows, so that a fast scroll
never shows a gap; it costs a little memory and nothing else. Until then the fix above is enough: the place is
kept, the scroll bar's thumb changes size as it should, and nothing else in the list needs to know that rows
were put in above. The same holds for a search result that is opened in the middle of a long history, and for
jumping to a message that was replied to: both load a page around their target and then pages either side of it.
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_thread_of_every_kind() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("k.sqlite")).unwrap();
        let (project, thread) = seed(&store, 1_000_000_000_000, 500, dir.path()).unwrap();
        let projects = store.projects().unwrap();
        assert_eq!((projects.len(), projects[0].id, projects[0].title.as_str()), (1, project, "demo"));
        assert_eq!(projects[0].path, dir.path());
        let threads = store.threads().unwrap();
        assert_eq!(threads.len(), 3);
        assert_eq!(threads.iter().filter(|t| t.settled_at.is_some()).count(), 1);
        assert!(threads.iter().all(|t| t.project == project));
        let items = store.items(thread).unwrap();
        assert_eq!(items.len(), 500);
        let has = |wanted: fn(&ItemBody) -> bool| items.iter().any(|item| wanted(&item.body));
        assert!(has(|b| matches!(b, ItemBody::UserMessage { .. })));
        assert!(has(|b| matches!(b, ItemBody::AssistantMessage { .. })));
        assert!(has(|b| matches!(b, ItemBody::Reasoning { .. })));
        assert!(has(|b| matches!(b, ItemBody::ToolCall { tool: ToolKind::Command, .. })));
        assert!(has(|b| matches!(b, ItemBody::ToolCall { tool: ToolKind::FileChange, .. })));
        assert!(has(|b| matches!(b, ItemBody::Question { .. })));
        assert!(has(|b| matches!(b, ItemBody::Approval { .. })));
        assert!(has(|b| matches!(b, ItemBody::Error { .. })));
        assert!(has(|b| matches!(b, ItemBody::Notice { .. })));
        assert!(has(|b| matches!(b, ItemBody::TurnStart)));
        // A subagent with something under it.
        let agent = items.iter().find(|i| matches!(i.body, ItemBody::ToolCall { tool: ToolKind::Subagent, .. })).unwrap();
        assert!(items.iter().any(|i| i.parent == Some(agent.id)));
        // Every fifth item is a reply of about 2 KB with a code block; tool calls carry 100 lines.
        let replies: Vec<&String> = items
            .iter()
            .filter_map(|i| match &i.body {
                ItemBody::AssistantMessage { text, .. } if i.parent.is_none() => Some(text),
                _ => None,
            })
            .collect();
        assert!(replies.len() >= 95, "{}", replies.len());
        let long_ones = replies.iter().filter(|text| text.len() > 1500).count();
        assert!(long_ones >= 95, "{long_ones}");
        assert!(replies.iter().filter(|text| text.len() > 1500).all(|text| text.contains("```rust")));
        assert!(has(|b| matches!(b, ItemBody::ToolCall { output, .. } if output.lines().count() == 100)));
        // Nothing is left looking unfinished.
        assert!(!has(|b| matches!(b, ItemBody::AssistantMessage { streaming: true, .. } | ItemBody::ToolCall { status: ToolStatus::Running, .. })));
        // Seeding twice makes a second project's worth, not a broken store.
        seed(&store, 1_000_000_000_000, 10, dir.path()).unwrap();
        assert_eq!(store.threads().unwrap().len(), 6);
    }
}
