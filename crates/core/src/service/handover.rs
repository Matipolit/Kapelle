//! A thread's history as text, for an agent that starts without the
//! conversation it had (Claude Code lost the session, or there never was
//! one). See `docs/superpowers/specs/2026-11-26-kapelle-history-handover-design.md`.

use crate::model::{ApprovalState, Item, ItemBody, RequestState, ToolKind, ToolStatus};

/// How much history is handed over, in bytes of entries (about 100k
/// tokens); the oldest go first.
pub(super) const HISTORY_BYTES: usize = 400_000;

/// Said in the thread when its history was given to an agent whose session
/// was missing.
pub(super) const HANDED_LOST: &str = "Claude Code no longer had this conversation; Kapelle gave the agent the thread's history.";
/// Said when a thread with history and no session to carry on was given it.
pub(super) const HANDED: &str = "Kapelle gave the agent the thread's history.";

/// What goes before the user's message: everything shown before the
/// thread's last user message or job note (the one being sent), wrapped;
/// `None` when nothing worth giving comes before it.
pub(super) fn history(items: &[Item]) -> Option<String> {
    let before = items.iter().rposition(|item| item.parent.is_none() && matches!(item.body, ItemBody::UserMessage { .. } | ItemBody::JobNote { .. }))?;
    // Blocks, oldest first: a message, a question, or a run of tool lines.
    let mut blocks: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let block = |blocks: &mut Vec<String>, lines: &mut Vec<String>, text: Option<String>| {
        if !lines.is_empty() {
            blocks.push(std::mem::take(lines).join("\n"));
        }
        blocks.extend(text);
    };
    for item in items[..before].iter().filter(|item| item.parent.is_none()) {
        match &item.body {
            ItemBody::UserMessage { text } => block(&mut blocks, &mut lines, Some(format!("User: {text}"))),
            ItemBody::AssistantMessage { text, .. } => block(&mut blocks, &mut lines, Some(format!("Claude: {text}"))),
            ItemBody::ToolCall { tool, title, status, .. } => {
                let failed = if *status == ToolStatus::Failed { " (failed)" } else { "" };
                lines.push(format!("- {}: {title}{failed}", word(*tool)));
            }
            ItemBody::Approval { tool, state, .. } => {
                let how = match state {
                    ApprovalState::Allowed => "allowed",
                    ApprovalState::Denied => "denied",
                    ApprovalState::Pending | ApprovalState::Cancelled => "not answered",
                };
                lines.push(format!("- Asked to use {tool}: {how}"));
            }
            ItemBody::Question { questions, state, answers, .. } => {
                let asked: Vec<String> = questions
                    .iter()
                    .map(|question| {
                        let given = answers.get(&question.question).filter(|_| *state == RequestState::Answered);
                        match given {
                            Some(chosen) => format!("Claude asked: {}\nThe user answered: {}", question.question, chosen.join(", ")),
                            None => format!("Claude asked: {}\n(Not answered.)", question.question),
                        }
                    })
                    .collect();
                block(&mut blocks, &mut lines, Some(asked.join("\n")));
            }
            ItemBody::JobNote { text, .. } => block(&mut blocks, &mut lines, Some(format!("Kapelle: {text}"))),
            ItemBody::Reasoning { .. } | ItemBody::Error { .. } | ItemBody::Notice { .. } | ItemBody::TurnStart => {}
        }
    }
    block(&mut blocks, &mut lines, None);
    // The newest that fit, joined by a blank line. A block too long for the
    // budget on its own is left out by itself; from the first that only
    // doesn't fit with what is kept, everything older goes.
    let mut kept: Vec<&str> = Vec::new();
    let mut size = 0;
    let mut given = false;
    for block in blocks.iter().rev() {
        let cost = block.len() + 2;
        if cost > HISTORY_BYTES {
            kept.push(TOO_LONG);
            size += TOO_LONG.len() + 2;
        } else if size + cost > HISTORY_BYTES {
            kept.push("(Earlier parts of the thread are left out.)");
            break;
        } else {
            kept.push(block);
            size += cost;
            given = true;
        }
    }
    if !given {
        return None;
    }
    kept.reverse();
    Some(format!("<thread-history>\n{PREAMBLE}\n\n{}\n</thread-history>\n\n", kept.join("\n\n")))
}

/// In place of a message too long for the budget on its own.
const TOO_LONG: &str = "(A message too long to give is left out.)";

const PREAMBLE: &str = "Kapelle, the app the user talks to you in, gives you this thread's history, which this session doesn't have: \
what the user and you said, and a line for each tool you used. Carry on from it.";

/// What the user calls `provider`'s program: "Claude Code" for `claude`.
pub(super) fn program(provider: &str) -> &str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        other => other,
    }
}

/// What a tool call of this kind did, as the history says it.
fn word(tool: ToolKind) -> &'static str {
    match tool {
        ToolKind::Command => "Ran",
        ToolKind::FileRead => "Read",
        ToolKind::FileChange => "Changed",
        ToolKind::Search => "Searched",
        ToolKind::Web => "Web",
        ToolKind::Subagent => "Subagent",
        ToolKind::Other => "Used",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::model::{Id, Question};

    fn item(body: ItemBody) -> Item {
        Item { id: Id::new(), thread: Id::new(), parent: None, created_at: 0, updated_at: 0, body }
    }

    fn user(text: &str) -> Item {
        item(ItemBody::UserMessage { text: text.into() })
    }

    fn claude(text: &str) -> Item {
        item(ItemBody::AssistantMessage { text: text.into(), streaming: false })
    }

    fn tool(tool: ToolKind, title: &str, status: ToolStatus) -> Item {
        item(ItemBody::ToolCall { tool, title: title.into(), input: "{}".into(), output: "out".into(), status, added: None, removed: None })
    }

    /// The entries: what is between the preamble and the closing tag.
    fn entries(block: &str) -> &str {
        let start = block.find("Carry on from it.\n\n").expect("the preamble") + "Carry on from it.\n\n".len();
        let end = block.rfind("\n</thread-history>\n\n").expect("the end");
        &block[start..end]
    }

    #[test]
    fn a_history_in_order() {
        let call = tool(ToolKind::Subagent, "look around", ToolStatus::Done);
        let mut inside = tool(ToolKind::Command, "ls", ToolStatus::Done);
        inside.parent = Some(call.id);
        let items = [
            user("a"),
            item(ItemBody::Reasoning { text: "hmm".into(), streaming: false }),
            claude("one"),
            tool(ToolKind::Command, "cargo test", ToolStatus::Done),
            tool(ToolKind::FileChange, "src/x.rs", ToolStatus::Failed),
            call,
            inside,
            item(ItemBody::notice("Stopped.")),
            user("b"),
        ];
        let block = history(&items).expect("a history");
        assert!(block.starts_with("<thread-history>\nKapelle, the app the user talks to you in, gives you this thread's history, which this session doesn't have: what the user and you said, and a line for each tool you used. Carry on from it.\n\n"), "{block}");
        assert!(block.ends_with("\n</thread-history>\n\n"), "{block}");
        assert_eq!(entries(&block), "User: a\n\nClaude: one\n\n- Ran: cargo test\n- Changed: src/x.rs (failed)\n- Subagent: look around");
    }

    #[test]
    fn every_kind_of_tool_has_its_word() {
        let kinds = [
            (ToolKind::Command, "Ran"),
            (ToolKind::FileRead, "Read"),
            (ToolKind::FileChange, "Changed"),
            (ToolKind::Search, "Searched"),
            (ToolKind::Web, "Web"),
            (ToolKind::Subagent, "Subagent"),
            (ToolKind::Other, "Used"),
        ];
        let mut items: Vec<Item> = kinds.iter().map(|(kind, _)| tool(*kind, "x", ToolStatus::Done)).collect();
        items.push(user("now"));
        let lines: Vec<String> = kinds.iter().map(|(_, word)| format!("- {word}: x")).collect();
        assert_eq!(entries(&history(&items).unwrap()), lines.join("\n"));
    }

    #[test]
    fn questions_and_approvals() {
        let question = |text: &str| Question { question: text.into(), header: "h".into(), options: Vec::new(), multi_select: true };
        let answered = item(ItemBody::Question {
            request: "r1".into(),
            questions: vec![question("Which colour?")],
            state: RequestState::Answered,
            answers: BTreeMap::from([("Which colour?".to_string(), vec!["red".to_string(), "blue".to_string()])]),
        });
        let cancelled = item(ItemBody::Question {
            request: "r2".into(),
            questions: vec![question("Go on?")],
            state: RequestState::Cancelled,
            answers: BTreeMap::new(),
        });
        let approval = |state| item(ItemBody::Approval { request: "r".into(), tool: "Bash".into(), summary: "rm x".into(), state });
        let items = [
            answered,
            cancelled,
            approval(ApprovalState::Allowed),
            approval(ApprovalState::Denied),
            approval(ApprovalState::Cancelled),
            user("now"),
        ];
        assert_eq!(
            entries(&history(&items).unwrap()),
            "Claude asked: Which colour?\nThe user answered: red, blue\n\nClaude asked: Go on?\n(Not answered.)\n\n- Asked to use Bash: allowed\n- Asked to use Bash: denied\n- Asked to use Bash: not answered"
        );
    }

    #[test]
    fn nothing_before_the_message_is_no_history() {
        assert_eq!(history(&[user("a")]), None);
        assert_eq!(history(&[]), None);
        // What isn't given (a notice) is nothing either.
        assert_eq!(history(&[item(ItemBody::notice("Stopped.")), user("a")]), None);
    }

    #[test]
    fn a_job_note_is_history_and_can_be_what_is_sent() {
        let note = |text: &str| item(ItemBody::JobNote { title: "job `t` ended, exit 0, 1 s".into(), text: text.into() });
        let items = [user("a"), claude("started it"), note("Job `t` ended."), claude("done"), note("Job `u` ended.")];
        assert_eq!(entries(&history(&items).unwrap()), "User: a\n\nClaude: started it\n\nKapelle: Job `t` ended.\n\nClaude: done");
    }

    #[test]
    fn what_comes_after_the_last_message_is_not_history() {
        let items = [user("a"), claude("one"), user("b"), item(ItemBody::notice("Claude Code no longer had this conversation."))];
        assert_eq!(entries(&history(&items).unwrap()), "User: a\n\nClaude: one");
    }

    #[test]
    fn a_message_too_long_for_the_budget_is_left_out_on_its_own() {
        // Newest, as a pasted log would be: what comes before it still goes.
        let items = [user("a"), claude(&"x".repeat(500_000)), user("now")];
        assert_eq!(entries(&history(&items).unwrap()), "User: a\n\n(A message too long to give is left out.)");
        // In the middle, likewise.
        let items = [user("old"), claude(&"x".repeat(500_000)), user("recent"), claude("kept"), user("now")];
        assert_eq!(
            entries(&history(&items).unwrap()),
            "User: old\n\n(A message too long to give is left out.)\n\nUser: recent\n\nClaude: kept"
        );
        // Nothing but it: nothing to give.
        assert_eq!(history(&[claude(&"x".repeat(500_000)), user("now")]), None);
    }

    #[test]
    fn the_oldest_goes_first_when_too_long() {
        // A long recent history is cut to the budget, not dropped whole.
        let many: Vec<Item> = (0..2_000).map(|n| claude(&format!("{n:0>300}"))).chain([user("now")]).collect();
        let block = history(&many).unwrap();
        assert!(block.len() < HISTORY_BYTES + 1_000, "{}", block.len());
        assert!(block.contains(&format!("Claude: {:0>300}", 1_999)));
        assert!(!block.contains(&format!("Claude: {:0>300}", 0)));
    }
}
