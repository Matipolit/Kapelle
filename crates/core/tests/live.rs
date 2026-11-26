//! The real Claude Code, once, through the whole service: a first message,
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
