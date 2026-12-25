//! "Review edits" with the real Codex and Antigravity, through the whole service: that every edit
//! waits, however long, that each answer lands as it says, and that the agent takes it. A few cents
//! each. The real Kapelle has to be built, for the programs the agents start of it:
//!
//!   cargo build -p kapelle
//!   KAPELLE_LIVE=1 KAPELLE_LIVE_PROGRAM=$PWD/target/debug/kapelle \
//!     cargo test -p kapelle-core --test integration live_review_agents:: -- --ignored --nocapture

use crate::common;

use std::time::Duration;

use crate::live_review::{NOTES, answers, ends, text, typed, waits};
use common::*;
use kapelle_core::model::{Id, ItemBody, ModelChoice, PermissionMode};
use kapelle_core::protocol::{Command, EditAnswer, Event};
use kapelle_core::service;

fn each_answer_lands(h: Harness, provider: &str, model: &str, wait: Duration) {
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(h.project_dir().join(name), NOTES).unwrap();
    }
    h.seen_or_wait(|e| matches!(e, Event::Providers { providers } if providers.iter().any(|p| p.id == provider)));
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(Command::SetReviewEdits { thread: t, on: true });
    h.send(Command::Send {
        thread: t,
        project: h.project(),
        text: "Run `ls` in your shell. Then, with your tool for editing files and a call for each file, one after the other, change the line `two` to `2` in a.txt, then b.txt, then c.txt. \
               If one is rejected, do as the rejection says and go on. At the end read b.txt and say, word for word, what its last line is now."
            .into(),
        images: Vec::new(),
        files: Vec::new(),
        model: ModelChoice { provider: provider.into(), model: model.into(), options: [("effort".into(), "low".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        profile: None,
    });
    // The user is away for a while: nothing gives up on them.
    waits(&h, t);
    std::thread::sleep(wait);
    assert_eq!(text(&h, "a.txt"), NOTES);
    answers(&h, t, "a.txt", EditAnswer::Accept);
    answers(&h, t, "b.txt", typed(NOTES, "one\n2\nthree\nmarmalade\n"));
    answers(&h, t, "c.txt", EditAnswer::Reject { why: "leave c.txt as it is".into() });
    let said = ends(&h, t);
    assert_eq!([text(&h, "a.txt"), text(&h, "b.txt"), text(&h, "c.txt")], ["one\n2\nthree\n", "one\n2\nthree\nmarmalade\n", NOTES]);
    assert!(said.contains("marmalade"), "{said}");
    for item in items(&h, t) {
        match item.body {
            ItemBody::ToolCall { tool, title, status, input, output, .. } => eprintln!("{tool:?} {title} {status:?} {input} {output}"),
            ItemBody::Approval { state, edit, .. } => eprintln!("{state:?} {edit:?}"),
            _ => {}
        }
    }
}

fn live() -> bool {
    let live = std::env::var_os("KAPELLE_LIVE").is_some();
    if !live {
        eprintln!("skipped: KAPELLE_LIVE isn't set");
    }
    live
}

#[test]
#[ignore = "runs the real codex; set KAPELLE_LIVE=1"]
fn codex_takes_each_answer() {
    if live() {
        each_answer_lands(Harness::with_codex_program("turn", "codex".into()), "codex", "gpt-6-luna", Duration::from_secs(2));
    }
}

/// Its hook is given 30 seconds unless told otherwise, and what outlives that would be let through.
#[test]
#[ignore = "runs the real agy; set KAPELLE_LIVE=1 and KAPELLE_LIVE_PROGRAM"]
fn antigravity_takes_each_answer() {
    if live() {
        each_answer_lands(Harness::with_config_and_antigravity("turn", serde_json::json!({}), service::ssh_dialer(), "agy".into()), "antigravity", "gemini-4-neon", Duration::from_secs(40));
    }
}
