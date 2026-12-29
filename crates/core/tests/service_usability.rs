//! What the window is told so that a thread reads at a glance: where turns
//! begin, how full the context is, what runs in the background, the
//! commands on offer, images, project colours and the text size.

use crate::common::{self, items};

use common::*;
use kapelle_core::model::{Id, ItemBody, ModelChoice, PROJECT_COLORS,ThreadState, ToolKind};
use kapelle_core::protocol::{Command, Event, ImageBody};

#[test]
fn a_turn_the_agent_begins_itself_is_marked_and_its_tasks_are_told() {
    let h = Harness::new("background");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send(t, h.project(), "use a subagent"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let items = items(&h, t);
    let agent = items.iter().find(|i| matches!(i.body, ItemBody::ToolCall { tool: ToolKind::Subagent, .. })).expect("the Agent call");
    // One marker, after the first turn's items and before the agent's own turn.
    let markers: Vec<usize> = items.iter().enumerate().filter(|(_, i)| i.body == ItemBody::TurnStart).map(|(n, _)| n).collect();
    assert_eq!(markers.len(), 1, "{:#?}", items.iter().map(|i| &i.body).collect::<Vec<_>>());
    assert!(items.iter().position(|i| i.id == agent.id).unwrap() < markers[0]);
    assert!(matches!(&items.last().unwrap().body, ItemBody::AssistantMessage { text, .. } if text.contains("from-subagent")));
    // The subagent was told while it ran, tied to its row, and then that nothing runs.
    let told: Vec<Vec<_>> = h
        .history()
        .into_iter()
        .filter_map(|e| match e {
            Event::Background { thread, tasks } if thread == t => Some(tasks),
            _ => None,
        })
        .collect();
    let running = told.iter().find(|tasks| tasks.iter().any(|task| task.item.is_some())).expect("a task tied to its row");
    assert_eq!((running[0].kind.as_str(), running[0].item), ("subagent", Some(agent.id)));
    assert_eq!(running[0].description, "Run echo from subagent");
    assert!(told.iter().any(|tasks| tasks.iter().any(|task| task.last_tool == "Bash")));
    assert!(told.last().unwrap().is_empty());
}

#[test]
fn how_full_the_context_is_stays_with_the_thread() {
    let mut h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active && v.thread.context.is_some());
    let context = view.thread.context.unwrap();
    assert_eq!(context.window, 1_000_000);
    assert!(context.used > 0 && context.used < context.window);
    assert!(!view.turn_running);
    h.restart();
    // The restarted service's first sidebar, before looking at it.
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    assert_eq!(h.wait_thread(t, |_| true).thread.context, Some(context));
}

#[test]
fn commands_are_listed_per_project() {
    let h = Harness::new("turn");
    h.send(Command::ListCommands { project: h.project(), provider: Some("claude".into()) });
    let Event::Commands { project, provider, commands } = h.wait(|e| matches!(e, Event::Commands { .. })) else { unreachable!() };
    assert_eq!((project, provider.as_deref()), (h.project(), Some("claude")));
    assert!(!commands.is_empty());
    // It was asked in the project's folder, without a conversation.
    let entries = read_log(&h.log());
    assert!(entries.iter().any(|entry| entry["cwd"].as_str() == h.project_dir().to_str()));
    assert!(session_argvs(&h.log()).is_empty());
    // Asked again: known already, no second run.
    let runs = argvs(&h.log()).len();
    h.send(Command::ListCommands { project: h.project(), provider: Some("claude".into()) });
    h.wait(|e| matches!(e, Event::Commands { .. }));
    assert_eq!(argvs(&h.log()).len(), runs);
}

/// The names of the commands `provider`'s agent takes in the harness's project (`None`: asked
/// without saying whose), and whose they are said to be.
fn commands_of(h: &Harness, provider: Option<&str>) -> (Option<String>, Vec<String>) {
    h.send(Command::ListCommands { project: h.project(), provider: provider.map(String::from) });
    let Event::Commands { provider, commands, .. } = h.wait(|e| matches!(e, Event::Commands { .. })) else { unreachable!() };
    (provider, commands.into_iter().map(|command| command.name).collect())
}

#[test]
fn commands_are_listed_per_agent() {
    let h = Harness::with_codex("turn", "service");
    let (of, claudes) = commands_of(&h, Some("claude"));
    assert_eq!(of.as_deref(), Some("claude"));
    assert!(claudes.contains(&"deep-research".to_string()), "{claudes:?}");
    let (of, codexs) = commands_of(&h, Some("codex"));
    assert_eq!(of.as_deref(), Some("codex"));
    assert!(codexs.contains(&"imagegen".to_string()) && !codexs.contains(&"deep-research".to_string()), "{codexs:?}");
    // Neither took the other's place.
    assert_eq!(commands_of(&h, Some("claude")), (Some("claude".into()), claudes));
}

#[test]
fn commands_asked_for_without_an_agent_are_the_default_ones() {
    let h = Harness::with_codex("turn", "service");
    assert_eq!(commands_of(&h, None).0.as_deref(), Some("claude"));
    h.send(Command::SetDefaultModel { model: ModelChoice { provider: "codex".into(), model: "gpt-6-luna".into(), options: Default::default() } });
    assert_eq!(commands_of(&h, None).0.as_deref(), Some("codex"));
}

#[test]
fn sessions_are_told_kapelle_shows_images() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(send(t, h.project(), "a"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let argv = &session_argvs(&h.log())[0];
    let at = argv.iter().position(|arg| arg == "--append-system-prompt").expect("the flag");
    assert!(argv[at + 1].contains("Markdown images"), "{}", argv[at + 1]);
}

#[test]
fn images_are_read_through_the_service() {
    let h = Harness::new("turn");
    std::fs::write(h.project_dir().join("shot.png"), b"\x89PNG\r\n\x1a\nxx").unwrap();
    h.send(Command::ReadImage { project: h.project(), thread: None, target: "shot.png".into() });
    let Event::ImageRead { target, body, .. } = h.wait(|e| matches!(e, Event::ImageRead { .. })) else { unreachable!() };
    assert_eq!(target, "shot.png");
    assert!(matches!(body, ImageBody::Image { url } if url.starts_with("data:image/png;base64,")));
    h.send(Command::ReadImage { project: h.project(), thread: None, target: "gone.png".into() });
    let Event::ImageRead { body, .. } = h.wait(|e| matches!(e, Event::ImageRead { .. })) else { unreachable!() };
    assert_eq!(body, ImageBody::Missing);
}

#[test]
fn projects_get_distinct_colours_that_can_be_changed() {
    let h = Harness::new("turn");
    let second = h.project_dir().with_file_name("second");
    std::fs::create_dir(&second).unwrap();
    h.send(Command::AddProject { path: second, profile: None, machine: None, screen: false });
    let projects = loop {
        let (projects, _) = h.sidebar();
        if projects.len() == 2 {
            break projects;
        }
        h.wait(|e| matches!(e, Event::Sidebar { .. }));
    };
    assert_eq!(projects.iter().map(|p| p.color).collect::<Vec<_>>(), [Some(0), Some(1)]);
    h.send(Command::SetProjectColor { project: h.project(), color: 5 });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.color == Some(5))));
    // Out of range: ignored.
    h.send(Command::SetProjectColor { project: h.project(), color: PROJECT_COLORS });
    h.settle(std::time::Duration::from_millis(100));
    assert!(h.sidebar().0.iter().any(|p| p.color == Some(5)));
}

#[test]
fn the_text_size_is_a_setting() {
    let mut h = Harness::new("turn");
    h.send(Command::SetTextSize { size: Some(40) });
    // Kept within what the window offers.
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(24)));
    h.restart();
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(24)));
    h.send(Command::SetTextSize { size: None });
    h.wait(|e| matches!(e, Event::Settings { settings } if settings.text_size.is_none()));
}
