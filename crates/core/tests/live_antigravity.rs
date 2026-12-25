//! Antigravity against the real `agy`: `cargo test -p kapelle-core --test integration live_antigravity:: -- --ignored`.

use kapelle_core::agent::antigravity::AntigravityAdapter;
use kapelle_core::agent::{Adapter, AgentEvent, SessionCommand, SessionSpec};
use kapelle_core::model::PermissionMode;

#[tokio::test]
#[ignore]
async fn a_turn_and_a_second_one_on_the_same_conversation() {
    let adapter = AntigravityAdapter::new("agy".into());
    let (_, models) = adapter.describe().await.unwrap();
    assert!(!models.is_empty());
    let cwd = std::env::temp_dir();
    let spec = SessionSpec { cwd, model: String::new(), options: Default::default(), permission_mode: PermissionMode::FullAccess, resume: None, fork: false, new_session: kapelle_core::model::Id::new(), remote: None, usage: None, bridge: None, tasks: false, read_dirs: Vec::new(), review: false, review_dir: None };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = adapter.start(spec, tx).unwrap();
    for text in ["Run `echo kapelle` with your shell tool, then say done.", "What did the command print? One word."] {
        session.send(SessionCommand::User { text: text.into(), images: Vec::new() });
        loop {
            let event = rx.recv().await.unwrap();
            println!("{event:?}");
            if let AgentEvent::TurnFinished { outcome } = event {
                assert_eq!(outcome, kapelle_core::agent::TurnOutcome::Completed);
                break;
            }
        }
    }
}
