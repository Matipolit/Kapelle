//! A thread's history as text, for an agent that starts without the
//! conversation it had (Claude Code lost the session, or there never was
//! one). See `docs/superpowers/specs/2026-11-26-kapelle-history-handover-design.md`.

#[cfg(test)]
use crate::model::AgentSwitch;
use crate::model::{ApprovalState, Item, ItemBody, RequestState, Thread, ToolKind, ToolStatus, Ts};

/// How much history is handed over, in bytes of entries (about 100k
/// tokens); the oldest go first.
pub(super) const HISTORY_BYTES: usize = 400_000;

/// What the wrapping of the entries, and the line saying the earlier ones
/// are left out, may take at most.
const WRAPPING_BYTES: usize = 1_000;

/// How many bytes of entries go before `message`, for an agent that takes
/// messages of at most `limit` bytes whole (`Adapter::message_bytes`): the
/// rest would be cut off its end, the message with it.
pub(super) fn budget(limit: Option<usize>, message: &str) -> usize {
    limit.map_or(HISTORY_BYTES, |limit| limit.saturating_sub(message.len() + WRAPPING_BYTES).min(HISTORY_BYTES))
}

/// Said in the thread when its history was given to an agent whose session
/// was missing: `provider`'s.
pub(super) fn handed_lost(provider: &str) -> String {
    format!("{} no longer had this conversation; Kapelle gave the agent the thread's history.", program(provider))
}

/// Said when the agent's session was missing and there was no history to give.
pub(super) fn lost(provider: &str) -> String {
    format!("{} no longer has this conversation; the agent starts without the earlier context.", program(provider))
}

/// Said when a thread with history and no session to carry on was given it.
pub(super) const HANDED: &str = "Kapelle gave the agent the thread's history.";

/// The provider whose agent spoke in `thread` at `at`: the one it was changed from next, at or after
/// that (what was said in the switch's millisecond came before it), or the one it has now.
pub(super) fn speaker(thread: &Thread, at: Ts) -> &str {
    thread.switched.iter().find(|switch| switch.at >= at).map_or(thread.provider.as_str(), |switch| switch.from.as_str())
}

/// What goes before the user's message: everything shown before the
/// thread's last user message or job note (the one being sent), wrapped,
/// with at most `budget` bytes of entries (as `budget()` gives); `None` when nothing
/// worth giving comes before it. `speaker` names the agent that spoke at a
/// time.
pub(super) fn history(items: &[Item], speaker: &dyn Fn(Ts) -> String, budget: usize) -> Option<String> {
    let before = items.iter().rposition(|item| item.parent.is_none() && matches!(item.body, ItemBody::UserMessage { .. } | ItemBody::JobNote { in_turn: false, .. }))?;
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
            ItemBody::UserMessage { text } => block(&mut blocks, &mut lines, Some(format!("User: {}", crate::attachments::attached::for_history(text)))),
            ItemBody::AssistantMessage { text, .. } => block(&mut blocks, &mut lines, Some(format!("{}: {text}", speaker(item.created_at)))),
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
                            Some(chosen) => format!("{} asked: {}\nThe user answered: {}", speaker(item.created_at), question.question, chosen.join(", ")),
                            None => format!("{} asked: {}\n(Not answered.)", speaker(item.created_at), question.question),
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
        let whole = block.len() + 2 <= budget;
        let entry = if whole { block.as_str() } else { TOO_LONG };
        let cost = entry.len() + 2;
        if size + cost > budget {
            kept.push("(Earlier parts of the thread are left out.)");
            break;
        }
        kept.push(entry);
        size += cost;
        given |= whole;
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
        "antigravity" => "Antigravity",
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

    /// The history of a thread only Claude spoke in.
    fn of_claude(items: &[Item]) -> Option<String> {
        history(items, &|_| "Claude".to_string(), HISTORY_BYTES)
    }

    fn at(mut item: Item, at: Ts) -> Item {
        item.created_at = at;
        item
    }

    fn a_thread(provider: &str, switched: Vec<AgentSwitch>) -> Thread {
        let mut thread: Thread = serde_json::from_value(serde_json::json!({
            "id": Id::new(), "project": Id::new(), "title": "t", "titleSource": "firstLine", "provider": provider, "session": null,
            "model": { "provider": provider, "model": "m", "options": {} }, "permissionMode": "fullAccess",
            "createdAt": 0, "lastActivityAt": 0, "settledAt": null, "unsettledAt": null,
        }))
        .unwrap();
        thread.switched = switched;
        thread
    }

    #[test]
    fn speakers_by_time() {
        let switched = vec![AgentSwitch { at: 10, from: "claude".into(), handed: true, session: None, fork_session: false }];
        let thread = a_thread("codex", switched);
        assert_eq!((speaker(&thread, 5), speaker(&thread, 15)), ("claude", "codex"));
        // Two switches: each stretch is its own agent's.
        let switched = vec![AgentSwitch { at: 10, from: "claude".into(), handed: true, session: None, fork_session: false }, AgentSwitch { at: 20, from: "codex".into(), handed: false, session: None, fork_session: false }];
        let thread = a_thread("claude", switched);
        assert_eq!((speaker(&thread, 5), speaker(&thread, 15), speaker(&thread, 25)), ("claude", "codex", "claude"));
        assert_eq!(speaker(&a_thread("codex", Vec::new()), 5), "codex");
        // What was said in the very millisecond of a switch came before it.
        assert_eq!(speaker(&thread, 10), "claude");
    }

    #[test]
    fn a_history_names_the_files_a_message_had() {
        let items = [user("look\n\n[a\\.txt](</d/attached/t/a.txt> \"5 B\")"), claude("one"), user("next")];
        let speaker = |_: Ts| "Claude".to_string();
        assert_eq!(entries(&history(&items, &speaker, HISTORY_BYTES).unwrap()), "User: look\n[Attached files: a.txt (5 B) at /d/attached/t/a.txt]\n\nClaude: one");
    }

    #[test]
    fn history_names_each_speaker() {
        let items = [user("a"), at(claude("one"), 5), at(user("b"), 12), at(claude("two"), 15), at(user("c"), 20)];
        let speaker = |at: Ts| if at < 10 { "Claude".to_string() } else { "Codex".to_string() };
        assert_eq!(entries(&history(&items, &speaker, HISTORY_BYTES).unwrap()), "User: a\n\nClaude: one\n\nUser: b\n\nCodex: two");
        assert_eq!((program("claude"), program("codex"), program("agy")), ("Claude Code", "Codex", "agy"));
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
        let block = of_claude(&items).expect("a history");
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
        assert_eq!(entries(&of_claude(&items).unwrap()), lines.join("\n"));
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
        let approval = |state| item(ItemBody::Approval { request: "r".into(), tool: "Bash".into(), summary: "rm x".into(), state, edit: None });
        let items = [
            answered,
            cancelled,
            approval(ApprovalState::Allowed),
            approval(ApprovalState::Denied),
            approval(ApprovalState::Cancelled),
            user("now"),
        ];
        assert_eq!(
            entries(&of_claude(&items).unwrap()),
            "Claude asked: Which colour?\nThe user answered: red, blue\n\nClaude asked: Go on?\n(Not answered.)\n\n- Asked to use Bash: allowed\n- Asked to use Bash: denied\n- Asked to use Bash: not answered"
        );
    }

    #[test]
    fn nothing_before_the_message_is_no_history() {
        assert_eq!(of_claude(&[user("a")]), None);
        assert_eq!(of_claude(&[]), None);
        // What isn't given (a notice) is nothing either.
        assert_eq!(of_claude(&[item(ItemBody::notice("Stopped.")), user("a")]), None);
    }

    #[test]
    fn a_job_note_is_history_and_can_be_what_is_sent() {
        let note = |text: &str| item(ItemBody::JobNote { title: "job `t` ended, exit 0, 1 s".into(), text: text.into(), in_turn: false });
        let items = [user("a"), claude("started it"), note("Job `t` ended."), claude("done"), note("Job `u` ended.")];
        assert_eq!(entries(&of_claude(&items).unwrap()), "User: a\n\nClaude: started it\n\nKapelle: Job `t` ended.\n\nClaude: done");
    }

    #[test]
    fn what_comes_after_the_last_message_is_not_history() {
        let items = [user("a"), claude("one"), user("b"), item(ItemBody::notice("Claude Code no longer had this conversation."))];
        assert_eq!(entries(&of_claude(&items).unwrap()), "User: a\n\nClaude: one");
    }

    #[test]
    fn a_message_too_long_for_the_budget_is_left_out_on_its_own() {
        // Newest, as a pasted log would be: what comes before it still goes.
        let items = [user("a"), claude(&"x".repeat(500_000)), user("now")];
        assert_eq!(entries(&of_claude(&items).unwrap()), "User: a\n\n(A message too long to give is left out.)");
        // In the middle, likewise.
        let items = [user("old"), claude(&"x".repeat(500_000)), user("recent"), claude("kept"), user("now")];
        assert_eq!(
            entries(&of_claude(&items).unwrap()),
            "User: old\n\n(A message too long to give is left out.)\n\nUser: recent\n\nClaude: kept"
        );
        // Nothing but it: nothing to give.
        assert_eq!(of_claude(&[claude(&"x".repeat(500_000)), user("now")]), None);
    }

    #[test]
    fn the_oldest_goes_first_when_too_long() {
        // A long recent history is cut to the budget, not dropped whole.
        let many: Vec<Item> = (0..2_000).map(|n| claude(&format!("{n:0>300}"))).chain([user("now")]).collect();
        let block = of_claude(&many).unwrap();
        assert!(block.len() < HISTORY_BYTES + 1_000, "{}", block.len());
        assert!(block.contains(&format!("Claude: {:0>300}", 1_999)));
        assert!(!block.contains(&format!("Claude: {:0>300}", 0)));
    }

    #[test]
    fn an_agent_that_cuts_long_messages_gets_a_history_that_leaves_room_for_the_message() {
        let many: Vec<Item> = (0..2_000).map(|n| claude(&format!("{n:0>300}"))).chain([user("now")]).collect();
        let message = "y".repeat(30_000);
        let budget = budget(Some(180_000), &message);
        let block = history(&many, &|_| "Claude".to_string(), budget).unwrap();
        // The history and the message after it are within the limit, the newest entries kept.
        assert!(block.len() + message.len() <= 180_000, "{}", block.len());
        assert!(block.contains(&format!("Claude: {:0>300}", 1_999)));
        assert!(block.contains("(Earlier parts of the thread are left out.)"));
        // An agent that takes any message gets the whole budget, never more.
        assert_eq!(super::budget(None, &message), HISTORY_BYTES);
        assert_eq!(super::budget(Some(10_000_000), &message), HISTORY_BYTES);
        // A message that leaves no room gets no history.
        assert_eq!(super::budget(Some(180_000), &"y".repeat(200_000)), 0);
        assert_eq!(history(&many, &|_| "Claude".to_string(), 0), None);
    }

    #[test]
    fn a_small_budget_isnt_filled_with_notes_of_long_messages() {
        // Each block is too long for the budget on its own: a note each, only as many as fit.
        let items: Vec<Item> = (0..1_000).map(|_| claude(&"x".repeat(500))).chain([user("now")]).collect();
        assert_eq!(history(&items, &|_| "Claude".to_string(), 300), None);
        let items: Vec<Item> = [user("a")].into_iter().chain((0..1_000).map(|_| claude(&"x".repeat(500)))).chain([user("now")]).collect();
        assert_eq!(history(&items, &|_| "Claude".to_string(), 300), None, "only notes: nothing worth giving");
    }
}
