//! Scratch chats: chats with no project, each in a folder of its own.

mod common;

use common::*;
use kapelle_core::protocol::{Command, Event};

#[test]
fn commands_for_an_unsent_scratch_chat_are_listed_in_the_scratch_root() {
    let h = Harness::new("turn");
    h.send(Command::ListCommands { project: h.scratch() });
    h.wait(|e| matches!(e, Event::Commands { project, .. } if *project == h.scratch()));
    let root = h.scratch_root();
    assert!(read_log(&h.log()).iter().any(|entry| entry["cwd"] == root.to_str().unwrap()), "{:?}", read_log(&h.log()));
}
