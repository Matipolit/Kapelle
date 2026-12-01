//! The real agents, once each, through the whole service. Claude Code: a first message,
//! a streamed reply, a generated title. Costs about a cent on Haiku, so it
//! only runs when asked:
//!
//!   KAPELLE_LIVE=1 cargo test -p kapelle-core --test live -- --ignored

mod common;

use std::time::Duration;

use common::*;
use kapelle_core::model::{Id, ItemBody, ModelChoice, PermissionMode, ThreadState, TitleSource};
use kapelle_core::protocol::{Command, Event};

#[test]
#[ignore = "runs the real claude; set KAPELLE_LIVE=1"]
fn a_real_turn_on_haiku() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let h = Harness::with_program("turn", "claude".into());
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    assert!(providers[0].available, "{}", providers[0].problem);
    assert!(providers[0].models.iter().any(|m| m.id == "haiku"));

    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Reply with exactly: ok".into(),
        images: Vec::new(),
        model: ModelChoice { provider: "claude".into(), model: "haiku".into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    // The real thing takes its time.
    let patient = |wanted: &dyn Fn(&Event) -> bool| {
        for _ in 0..12 {
            h.settle(Duration::from_secs(5));
            if let Some(found) = h.history().into_iter().rev().find(|e| wanted(e)) {
                return found;
            }
        }
        panic!("nothing after a minute; seen: {:#?}", h.history());
    };
    let reply = patient(&|e| {
        matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { streaming: false, .. }))
    });
    let Event::ItemChanged { item } = reply else { unreachable!() };
    assert!(matches!(&item.body, ItemBody::AssistantMessage { text, .. } if text.trim().eq_ignore_ascii_case("ok")), "{item:?}");
    let view = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert!(view.thread.session.is_some() && !view.failed);
    // The title model (Haiku, by default) wrote a title.
    let titled = h.wait_thread(t, |v| v.thread.title_source == TitleSource::Generated);
    assert!(!titled.thread.title.is_empty() && titled.thread.title.chars().count() <= 60, "{:?}", titled.thread.title);
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::Error { .. }))));
}

/// The real Codex, once, through the whole service: a turn that reads and changes a file, on a
/// model that calls its tools from code. Costs a few cents on the user's Codex account. With
/// `$KAPELLE_CODEX` set, that program runs in `codex`'s place (a wrapper that records the
/// traffic, say).
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test live a_real_codex_turn -- --ignored --nocapture
#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn a_real_codex_turn() {
    if std::env::var_os("KAPELLE_LIVE").is_none() {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
        return;
    }
    let program = std::env::var_os("KAPELLE_CODEX").map_or_else(|| "codex".into(), Into::into);
    let h = Harness::with_codex_program("turn", program);
    let listed = h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == "codex" && !p.models.is_empty())));
    let Event::Providers { providers } = listed else { unreachable!() };
    let codex = providers.iter().find(|p| p.id == "codex").unwrap();
    assert!(codex.available, "{}", codex.problem);
    // The smallest of the models that run in code mode.
    let model = codex.models.iter().find(|m| m.id.contains("luna")).unwrap_or(&codex.models[0]).id.clone();
    eprintln!("on {model}");
    std::fs::write(h.project_dir().join("notes.txt"), "first line\nsecond line\n").unwrap();

    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Run `cat notes.txt`, then change its first line to `done`. Reply with one word.".into(),
        images: Vec::new(),
        model: ModelChoice { provider: "codex".into(), model, options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    // The real thing takes its time: up to three minutes.
    let mut done = None;
    for _ in 0..36 {
        h.settle(Duration::from_secs(5));
        if let Some(view) = h.sidebar().1.into_iter().find(|v| v.thread.id == t && v.state != ThreadState::Working) {
            done = Some(view);
            break;
        }
    }
    let view = done.expect("the turn ended within three minutes");
    assert!(!view.failed, "{:#?}", h.history());
    h.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t)) else { unreachable!() };
    for item in &items {
        eprintln!("{:?}", item.body);
    }
    let tools: Vec<&ItemBody> = items.iter().map(|item| &item.body).filter(|body| matches!(body, ItemBody::ToolCall { .. })).collect();
    assert!(tools.iter().any(|body| matches!(body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::FileChange, .. })), "no file change row: {tools:#?}");
    assert!(tools.iter().any(|body| !matches!(body, ItemBody::ToolCall { tool: kapelle_core::model::ToolKind::FileChange, .. })), "no command or read row: {tools:#?}");
    assert!(std::fs::read_to_string(h.project_dir().join("notes.txt")).unwrap().starts_with("done"));
    assert!(h.thread(t).context.is_some(), "no context came");
}
