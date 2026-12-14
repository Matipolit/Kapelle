//! Images pasted into a message: kept with it, and sent to the agent.

use crate::common;

use std::path::PathBuf;

use common::*;
use kapelle_core::model::{Id, ItemBody, PastedImage, ThreadState};
use kapelle_core::protocol::{Command, Event};
use serde_json::json;

/// The text of the first user message the window was shown.
fn shown_message(h: &Harness) -> String {
    match h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(item.body, ItemBody::UserMessage { .. }))) {
        Event::ItemAdded { item: kapelle_core::model::Item { body: ItemBody::UserMessage { text }, .. } } => text,
        _ => unreachable!(),
    }
}

fn image_block() -> serde_json::Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG_BASE64}})
}

fn files_in(dir: &PathBuf) -> usize {
    std::fs::read_dir(dir).map(|names| names.count()).unwrap_or(0)
}

#[test]
fn pasted_images_go_to_claude_and_stay_in_the_thread() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send_images(t, h.project(), "look", vec![png()]));
    let text = shown_message(&h);
    let (said, link) = text.split_once("\n\n").expect("the image after a blank line");
    assert_eq!(said, "look");
    let path = link.strip_prefix("![Pasted image](<").and_then(|rest| rest.strip_suffix(">)")).expect(&text);
    let path = PathBuf::from(path);
    assert_eq!(path.parent(), Some(h.pasted_dir().as_path()));
    assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG\r\n\x1a\n0123456789");
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_texts(&h.log()), [text]);
    assert_eq!(user_images(&h.log()), [vec![image_block()]]);
}

#[test]
fn a_message_of_images_alone() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    h.send(send_images(t, h.project(), "  ", vec![png(), png()]));
    let text = shown_message(&h);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.lines().all(|line| line.starts_with("![Pasted image](<")), "{text}");
    let thread = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(thread.thread.title, "Pasted image");
    assert_eq!(user_images(&h.log()), [vec![image_block(), image_block()]]);
}

#[test]
fn an_image_kapelle_cant_send_is_refused() {
    let h = Harness::new("turn");
    let t = Id::new();
    let svg = PastedImage { media_type: "image/svg+xml".into(), data: "PHN2Zy8+".into() };
    h.send(send_images(t, h.project(), "look", vec![png(), svg.clone()]));
    let refused = h.wait(|e| matches!(e, Event::SendFailed { .. }));
    // The images go back with the text, for the composer to hold again.
    assert!(
        matches!(&refused, Event::SendFailed { thread, text, message, images, .. }
            if *thread == t && text == "look" && message.contains("type") && *images == [png(), svg.clone()]),
        "{refused:?}"
    );
    assert!(h.sidebar().1.is_empty());
    assert_eq!(files_in(&h.pasted_dir()), 0);
}

#[test]
fn only_pasted_images_are_attached() {
    let h = Harness::new("turn");
    let t = Id::new();
    let elsewhere = h.project_dir().join("a.png");
    std::fs::write(&elsewhere, b"\x89PNG\r\n\x1a\n0123456789").unwrap();
    h.send(send(t, h.project(), &format!("![x]({})", elsewhere.display())));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_images(&h.log()), [Vec::<serde_json::Value>::new()]);
}

#[test]
fn a_pasted_image_gone_from_disk_is_left_out() {
    let h = Harness::new("turn");
    let t = Id::new();
    let gone = h.pasted_dir().join("missing.png");
    h.send(send(t, h.project(), &format!("look\n\n![Pasted image](<{}>)", gone.display())));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(user_images(&h.log()), [Vec::<serde_json::Value>::new()]);
}

#[test]
fn a_queued_message_keeps_its_images() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    // The second arrives while the first is being answered: it waits.
    h.send(send(t, h.project(), "a"));
    h.send(send_images(t, h.project(), "b", vec![png()]));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.len() == 1));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.is_empty()));
    h.wait(|e| matches!(e, Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text, streaming: false } if text == "two")));
    assert_eq!(user_images(&h.log()), [vec![], vec![image_block()]]);
}

#[test]
fn a_scratch_chat_of_images_is_named_by_its_words_alone() {
    let h = Harness::new("turn");
    let (a, b) = (Id::new(), Id::new());
    h.send(send_images(a, h.scratch(), "", vec![png()]));
    h.wait_thread(a, |v| v.state == ThreadState::Active);
    h.send(send_images(b, h.scratch(), "Why", vec![png()]));
    h.wait_thread(b, |v| v.state == ThreadState::Active);
    let name = |thread| h.thread(thread).folder.unwrap().file_name().unwrap().to_str().unwrap().to_string();
    assert!(name(a).contains("-chat-"), "{}", name(a));
    assert!(name(b).contains("-why-") && !name(b).contains("pasted"), "{}", name(b));
}

#[test]
fn images_after_an_open_code_block_still_go() {
    let h = Harness::new("turn");
    let t = Id::new();
    h.send(Command::OpenThread { thread: t });
    // The fence is never closed: links after it would be code, not images.
    let written = "this fails:\n```\nTraceback (most recent call last):";
    h.send(send_images(t, h.project(), written, vec![png()]));
    let text = shown_message(&h);
    assert!(text.contains(written), "{text}");
    let thread = h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(thread.thread.title, "this fails:");
    assert_eq!(user_images(&h.log()), [vec![image_block()]]);
}
