//! A made-up project and threads, for looking at the window and measuring
//! it without an agent: `kapelle --seed-demo`. A made-up project on another
//! machine, with jobs running there: `kapelle --seed-pc`. And a made-up T3
//! Code home to import from: `kapelle --seed-t3`.

use std::path::Path;

use serde_json::json;

use crate::model::{
    ApprovalState, ContextUse, Id, Item, ItemBody, ModelChoice, PcJob, PermissionMode, Project, Question, QuestionOption,
    RequestState, Thread, TitleSource, ToolKind, ToolStatus, Ts,
};
use crate::store::{Store, StoreResult};

const DAY: Ts = 86_400_000;
const HOUR: Ts = 3_600_000;
const MINUTE: Ts = 60_000;

/// A thread in `project`, last active `at`, with Claude and nothing else.
fn made_up_thread(project: Id, title: &str, at: Ts) -> Thread {
    Thread {
        id: Id::new(),
        project,
        title: title.into(),
        title_source: TitleSource::Generated,
        provider: "claude".into(),
        session: None,
        model: ModelChoice { provider: "claude".into(), model: "default".into(), options: [("effort".into(), "high".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        created_at: at,
        last_activity_at: at,
        settled_at: None,
        unsettled_at: None,
        context: None,
        folder: None,
        imported: None,
        fork_session: false,
        profile: None,
        pc_jobs: Vec::new(),
        pc_calls: Vec::new(),
        held: false,
        review_edits: false,
        switched: Vec::new(),
        arrived: None,
        task: None,
    }
}

fn item(thread: Id, parent: Option<Id>, at: Ts, body: ItemBody) -> Item {
    Item { id: Id::new(), thread, parent, created_at: at, updated_at: at, body }
}

/// Puts a project "demo" at `folder` into the store, with a thread of
/// `items` items that has every kind of item in it, and two older threads,
/// one of them settled. With 0 items, the long thread's place is taken by one of a tool call of
/// each kind (`calls`). Returns the project's and that thread's ids.
pub fn seed(store: &Store, now: Ts, items: usize, folder: &Path) -> StoreResult<(Id, Id)> {
    let project =
        Project { id: Id::new(), machine: store.machine(), title: "demo".into(), path: folder.into(), created_at: now, last_used_at: now, color: Some(0), scratch: false, profile: None, screen: false };
    store.put_project(&project)?;
    let thread = |title: &str, at: Ts, settled: bool| Thread { settled_at: settled.then_some(at), ..made_up_thread(project.id, title, at) };

    for (title, age, settled) in [("Voice echo on calls", 2 * DAY, false), ("Fuel model units", 9 * DAY, true)] {
        let small = thread(title, now - age, settled);
        store.put_thread(&small)?;
        store.append_item(&item(small.id, None, now - age, ItemBody::UserMessage { text: format!("{title}: where does it come from?") }))?;
        store.append_item(&item(small.id, None, now - age, ItemBody::AssistantMessage { text: reply(0), streaming: false }))?;
    }

    if items == 0 {
        let shown = thread("A tool call of each kind", now, false);
        store.put_thread(&shown)?;
        for (n, body) in calls().into_iter().enumerate() {
            store.append_item(&item(shown.id, None, now + n as Ts, body))?;
        }
        return Ok((project.id, shown.id));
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
            // Now and then with a file attached.
            0 if round % 2 == 1 => {
                let log = folder.join("attached").join(long.id.to_string()).join("scroll-trace.log");
                let text = format!("Step {n}: it jumps again, the trace is attached.\n\n[scroll\\-trace\\.log](<{}> \"48.2 KB\")", log.display());
                (None, ItemBody::UserMessage { text })
            }
            0 | 5 => (None, ItemBody::UserMessage { text: format!("Step {n}: the member list jumps when I scroll up in a big server. Can you find out **why**?") }),
            // A short word on the way, then the work goes on.
            2 if round % 2 == 1 => (None, ItemBody::AssistantMessage { text: "Let me look at how pages are requested first.".into(), streaming: false }),
            1 => (None, ItemBody::Reasoning { text: "The list is paged; a page arriving above the viewport would move everything below it.".into(), streaming: false }),
            2 => (None, tool(ToolKind::Command, "cargo test -p kapelle-core view", "{\n  \"command\": \"cargo test -p kapelle-core view\"\n}", &lines(100), None)),
            3 => (None, tool(ToolKind::FileChange, "crates/core/src/view.rs", "{\n  \"file_path\": \"crates/core/src/view.rs\",\n  \"old_string\": \"fn head(output: &str) -> (String, u32) {\\n    let total = output.lines().count();\\n    if total <= 40 {\",\n  \"new_string\": \"/// The first `OUTPUT_LINES` lines, and how many more there are: a long comment line here wraps in a narrow window, so its tint has to cover every row it takes.\\nfn head(output: &str) -> (String, u32) {\\n    let total = output.lines().count();\\n    if total <= OUTPUT_LINES {\",\n  \"replace_all\": false\n}", "The file has been updated.", Some((2, 1)))),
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
                    edit: None,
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

/// Puts a project "render" on `machine` into the store, with a thread
/// "Train the denoiser", newest of all, that has two jobs running there.
/// Returns the thread's id.
pub fn seed_pc(store: &Store, now: Ts, machine: Id) -> StoreResult<Id> {
    let project =
        Project { id: Id::new(), machine, title: "render".into(), path: "/home/me/render".into(), created_at: now, last_used_at: now, color: Some(3), scratch: false, profile: None, screen: false };
    store.put_project(&project)?;
    let job = |label: &str, command: &str, started_at: Ts| PcJob { id: Id::new(), label: label.into(), command: command.into(), started_at, ended: false };
    let train = job("train", "python train.py --epochs 40", now - 2 * HOUR);
    let eval = job("eval", "python eval.py --checkpoint latest", now - 14 * MINUTE);
    let thread = Thread { pc_jobs: vec![train.clone(), eval], ..made_up_thread(project.id, "Train the denoiser", now) };
    store.put_thread(&thread)?;
    let started = now - 2 * HOUR;
    let input = json!({ "command": train.command, "description": "Train the denoiser", "run_in_background": true });
    let items = [
        (started - MINUTE, ItemBody::UserMessage { text: "Train the denoiser on the new clips for 40 epochs, and check it as it goes.".into() }),
        (
            started,
            ItemBody::ToolCall {
                tool: ToolKind::Command,
                title: train.command.clone(),
                input: serde_json::to_string_pretty(&input).unwrap_or_default(),
                output: format!("Command running in background with ID: {}. You will be notified when it completes. To check interim output, use JobOutput with that ID.", train.id),
                status: ToolStatus::Done,
                added: None,
                removed: None,
            },
        ),
        (started, ItemBody::AssistantMessage { text: "Training runs on PC as job `train`. I'll evaluate the checkpoints as they are written.".into(), streaming: false }),
        (
            now - 15 * MINUTE,
            ItemBody::JobNote {
                title: "job `export` ended, exit 0, 2 min".into(),
                text: "Job `export` ended: exit 0, after 2 min. Command: python export.py --epoch 20\nLast 2 lines of output:\n```\nexported epoch 20: loss 0.0412\nwrote checkpoints/epoch-20.pt\n```\n\nRead the rest with the JobOutput tool.".into(),
                in_turn: false,
            },
        ),
    ];
    for (at, body) in items {
        store.append_item(&item(thread.id, None, at, body))?;
    }
    Ok(thread.id)
}

/// Makes a T3 Code home at `dir` (`T3CODE_HOME`) with made-up chats in
/// three projects, whose folders are made under `dir/work`: Claude chats,
/// two Codex ones and a scratch chat, each a question and its answer.
pub fn seed_t3(dir: &Path) -> std::io::Result<()> {
    use crate::t3::fixture::T3Home;

    let work = dir.join("work");
    let t3 = T3Home::new(dir);
    let projects = [
        ("p-garden", "garden", work.join("garden")),
        ("p-kiln", "kiln-controller", work.join("kiln-controller")),
        ("p-notes", "notes", work.join("notes")),
    ];
    for (id, title, folder) in &projects {
        std::fs::create_dir_all(folder)?;
        t3.project(id, title, folder);
    }
    let scratch = dir.join("scratch").join("2026-11-20-a1b2");
    std::fs::create_dir_all(&scratch)?;
    // Project, title, day of November, provider, items; the scratch chat runs in its own folder.
    let chats = [
        ("p-garden", "Plan the raised beds for spring", 25, "claudeAgent", 48),
        ("p-garden", "Watering schedule from the soil sensors", 24, "claudeAgent", 31),
        ("p-garden", "Compost temperature log parser", 20, "codex", 12),
        ("p-garden", "Which beans grow best in partial shade, and how far apart to sow them along the fence", 11, "claudeAgent", 7),
        ("p-kiln", "PID tuning for the bisque firing", 22, "claudeAgent", 96),
        ("p-kiln", "Thermocouple reads 40 degrees low", 18, "claudeAgent", 23),
        ("p-kiln", "Port the display driver", 9, "codex", 64),
        ("p-notes", "Tag search across notes", 14, "claudeAgent", 5),
        ("p-notes", "Rename the daily notes to ISO dates", 3, "claudeAgent", 19),
        ("p-notes", "Quick question about shell globbing", 20, "claudeAgent", 4),
    ];
    for (n, (project, title, day, provider, items)) in chats.into_iter().enumerate() {
        let id = format!("t-{n}");
        let at = format!("2026-11-{day:02}T{:02}:15:00.000Z", 8 + n);
        let mut payload = json!({
            "title": title,
            "createdAt": at,
            "updatedAt": at,
            "modelSelection": { "instanceId": provider, "model": if provider == "codex" { "gpt-5-codex" } else { "claude-opus-5-5" } },
        });
        if title.starts_with("Quick question") {
            payload["worktreePath"] = json!(scratch.to_string_lossy());
        }
        t3.thread(&id, project, payload);
        let run = format!("{id}-r1");
        t3.item(&id, 1, Some(&run), json!({ "type": "user_message", "status": "completed", "text": format!("{title}?") }));
        t3.item(&id, 2, Some(&run), json!({ "type": "assistant_message", "status": "completed", "text": "Here is how I would go about it." }));
        t3.count(&id, items);
    }
    Ok(())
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

/// A tool call of each kind, as the agents' are stored.
fn calls() -> Vec<ItemBody> {
    let input = |given: serde_json::Value| serde_json::to_string_pretty(&given).unwrap_or_default();
    let call = |kind, title: &str, given: serde_json::Value, output: &str| tool(kind, title, &input(given), output, None);
    let script = "cargo test -p kapelle --no-run 2>&1 | grep -E '^(warning|error)|Finished' ; S=/tmp/scratch\n(cargo test -p kapelle --bin kapelle > $S/unit.log 2>&1; echo \"unit exit $?\" >> $S/unit.log) &\nwait\nfor f in unit integ; do echo \"== $f\"; grep -E 'FAILED|test result|exit' $S/$f.log; done # both";
    let found = "Web search results for query: \"raised bed spacing\"\n\nLinks: [{\"title\":\"How far apart should raised beds be?\",\"url\":\"https://www.example.com/raised-beds/spacing\"},{\"title\":\"Garden paths: a guide to widths, materials and what a wheelbarrow needs to turn around at the end of a long bed without a scratch\",\"url\":\"https://gardens.example.org/paths\"},{\"title\":\"Not a page\",\"url\":\"file:///etc/hosts\"}]\n\nMost guides say 45 to 60 cm, and 90 cm for a wheelbarrow.";
    let issue = json!({"data": {"key": "APP-214", "id": "42150", "fields": {"summary": "Pause and scrub a replay in the viewer", "status": {"name": "To do"}, "assignee": null, "name": "viewer", "labels": ["viewer", "replay"], "description": "The viewer plays a recording from the start only.\n\nIt should pause, and go to any time in it.", "updated": "2026-12-11T13:21+0100"}, "links": [{"name": "blocks", "id": "APP-220"}, {"name": "relates to", "id": "APP-198"}]}});
    vec![
        ItemBody::UserMessage { text: "Show me a tool call of each kind.".into() },
        call(ToolKind::Command, script.lines().next().unwrap_or(""), json!({"command": script, "description": "Build the tests, then run both kinds side by side", "timeout": 600_000, "run_in_background": true}), "== unit\ntest result: ok. 109 passed; 0 failed\nunit exit 0"),
        call(ToolKind::FileRead, "/home/me/kapelle/crates/core/src/window/chat.rs", json!({"file_path": "/home/me/kapelle/crates/core/src/window/chat.rs", "offset": 1085, "limit": 60}), &(1085..1145).map(|n| format!("{n}\t    // line {n}")).collect::<Vec<_>>().join("\n")),
        call(ToolKind::Search, "pub fn of_input", json!({"pattern": "pub fn of_input", "path": "crates/text/src", "glob": "*.rs", "-A": 1, "output_mode": "content"}), "crates/text/src/change.rs:45:pub fn of_input(input: &str) -> Option<Change> {\ncrates/text/src/change.rs-46-    let input: Value = serde_json::from_str(input).ok()?;"),
        call(ToolKind::FileChange, "File ../../kapelle/crates/app/src/zwin/chat.rs", json!({"Path": "/home/me/kapelle/crates/app/src/zwin/chat.rs", "Edits": [{"Target": "rich(vec![span(title.to_uppercase())]).mono()", "Replacement": "rich(vec![span(title)])"}, {"Target": "let gap = 4.0;\nlet inset = 8.0;", "Replacement": "let gap = space::XS;\nlet inset = 8.0;"}]}), "{}"),
        call(ToolKind::Web, "raised bed spacing", json!({"query": "raised bed spacing"}), found),
        call(ToolKind::Web, "https://example.com/raised-beds", json!({"url": "https://example.com/raised-beds", "prompt": "How wide should a path between beds be?"}), "45 to 60 cm, says the page."),
        call(ToolKind::Other, "mcp__atlassian__getJiraIssue", json!({"issueIdOrKey": "APP-214", "fields": ["summary", "status", "assignee"], "expand": true}), &issue.to_string()),
        call(ToolKind::Other, "update_steps", json!({"steps": [{"status": "done", "title": "Read the rows' code"}, {"status": "in_progress", "title": "Draw the parts"}, {"status": "pending", "title": "Run the tests"}], "toolSummary": "Say how far it is"}), "OK"),
        call(ToolKind::Other, "Run mcp_kapelle_be5802e6_Bash", json!({"command": "ls crates", "toolSummary": "List the crates"}), "android\napp\ncore\nrelay\ntext"),
    ]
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
    fn with_no_items_a_thread_of_tool_calls() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("k.sqlite")).unwrap();
        let (_, thread) = seed(&store, 1_000_000_000_000, 0, dir.path()).unwrap();
        let items = store.items(thread).unwrap();
        // Each reads as something: none is shown as the JSON it was given.
        let calls = items.iter().filter_map(|item| match &item.body {
            ItemBody::ToolCall { tool, title, input, output, .. } => Some(kapelle_text::call::shown(&kapelle_text::call::Call { kind: *tool, title, input, output })),
            _ => None,
        });
        assert_eq!(calls.inspect(|shown| assert!(!shown.input.iter().any(|part| matches!(part, kapelle_text::call::Part::Text { title, .. } if title == "Input")))).count(), 9);
    }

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
        assert!(has(|b| matches!(b, ItemBody::UserMessage { text } if !crate::attachments::attached::split(text).1.is_empty())));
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

    #[test]
    fn a_thread_with_jobs_on_a_pc() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("k.sqlite")).unwrap();
        let now = 1_000_000_000_000;
        seed(&store, now - 1000, 10, dir.path()).unwrap();
        let pc = Id::new();
        let thread = seed_pc(&store, now, pc).unwrap();
        let project = store.projects().unwrap().into_iter().find(|project| project.title == "render").unwrap();
        assert_eq!((project.machine, project.path.as_path()), (pc, Path::new("/home/me/render")));
        let threads = store.threads().unwrap();
        let newest = threads.iter().max_by_key(|thread| thread.last_activity_at).unwrap();
        assert_eq!((newest.id, newest.title.as_str(), newest.project), (thread, "Train the denoiser", project.id));
        let jobs: Vec<(&str, &str, Ts, bool)> =
            newest.pc_jobs.iter().map(|job| (job.label.as_str(), job.command.as_str(), now - job.started_at, job.ended)).collect();
        assert_eq!(jobs[0], ("train", "python train.py --epochs 40", 2 * 3_600_000, false));
        assert_eq!((jobs[1].0, jobs[1].2, jobs[1].3), ("eval", 14 * 60_000, false));
        assert_eq!(jobs.len(), 2);
        let kinds: Vec<&str> = store
            .items(thread)
            .unwrap()
            .iter()
            .map(|item| match &item.body {
                ItemBody::UserMessage { .. } => "message",
                ItemBody::ToolCall { tool: ToolKind::Command, status: ToolStatus::Done, .. } => "Bash",
                ItemBody::AssistantMessage { streaming: false, .. } => "answer",
                ItemBody::JobNote { .. } => "note",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["message", "Bash", "answer", "note"]);
    }

    #[test]
    fn the_made_up_t3_home_lists_its_chats() {
        let dir = tempfile::tempdir().unwrap();
        seed_t3(dir.path()).unwrap();
        let chats = crate::t3::list(dir.path()).unwrap();
        assert_eq!(chats.len(), 10);
        assert_eq!(chats.iter().filter(|chat| chat.provider == "codex").count(), 2);
        assert_eq!(chats.iter().filter(|chat| chat.scratch).count(), 1);
        assert!(chats.iter().all(|chat| chat.folder.is_dir()));
        assert_eq!(chats[0].title, "Plan the raised beds for spring");
    }
}
