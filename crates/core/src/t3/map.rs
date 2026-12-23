//! A T3 chat as Kapelle's items.

use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;

use super::{Attached, Chat, RawItem, parse_time};
use crate::agent::MAX_OUTPUT_BYTES;
use crate::agent::claude::wire::describe_tool;
use crate::agent::cut;
use crate::model::{ApprovalState, Id, Item, ItemBody, Question, QuestionOption, RequestState, ToolKind, ToolStatus, Ts};
use crate::attachments::pasted;

/// The chat's items, in order, for the thread `thread`. `attach` is called
/// once for each of a user message's `attachments`; images it gives are
/// linked as pasted images of `pasted_dir`.
///
/// A rolled-back run is left out, a notice where it was; a run that starts
/// without a user message starts with a TurnStart. A subagent's own work
/// follows its call, under it.
pub fn items(chat: &Chat, thread: Id, pasted_dir: &Path, attach: &mut dyn FnMut(&Value) -> Attached) -> Vec<Item> {
    let mut mapper = Mapper { chat, thread, pasted_dir, attach, items: Vec::new(), open: HashSet::from([chat.info.id.as_str()]) };
    let mut run = None;
    let mut rolled_back = HashSet::new();
    for raw in &chat.items {
        if let Some(id) = raw.run_id.as_deref()
            && chat.rolled_back.contains(id)
        {
            if rolled_back.insert(id) {
                mapper.push(None, mapper.time(raw), ItemBody::notice("A turn was rolled back in T3 Code"));
            }
            continue;
        }
        let Some(body) = mapper.body(raw) else { continue };
        if let Some(id) = raw.run_id.as_deref()
            && run != Some(id)
        {
            run = Some(id);
            if raw.kind != "user_message" {
                mapper.push(None, mapper.time(raw), ItemBody::TurnStart);
            }
        }
        mapper.add(raw, None, body);
    }
    mapper.items
}

struct Mapper<'a, 'f> {
    chat: &'a Chat,
    thread: Id,
    pasted_dir: &'a Path,
    attach: &'f mut dyn FnMut(&Value) -> Attached,
    items: Vec<Item>,
    /// The threads being mapped: a subagent's thread met again inside its
    /// own work isn't followed.
    open: HashSet<&'a str>,
}

impl<'a> Mapper<'a, '_> {
    fn push(&mut self, parent: Option<Id>, at: Ts, body: ItemBody) -> Id {
        let id = Id::new();
        self.items.push(Item { id, thread: self.thread, parent, created_at: at, updated_at: at, body });
        id
    }

    /// `raw` as `body`, then, for a subagent, its own work under it.
    fn add(&mut self, raw: &'a RawItem, parent: Option<Id>, body: ItemBody) {
        let id = self.push(parent, self.time(raw), body);
        if raw.kind != "subagent" {
            return;
        }
        let Some(child) = raw.payload["childThreadId"].as_str() else { return };
        let Some(work) = self.chat.children.get(child) else { return };
        if !self.open.insert(child) {
            return;
        }
        for raw in work {
            if let Some(body) = self.body(raw) {
                self.add(raw, Some(id), body);
            }
        }
        self.open.remove(child);
    }

    /// `startedAt`, else `updatedAt`, else when the chat was made.
    fn time(&self, raw: &RawItem) -> Ts {
        let at = |key: &str| raw.payload[key].as_str().and_then(parse_time);
        at("startedAt").or_else(|| at("updatedAt")).unwrap_or(self.chat.created_at)
    }

    /// What `raw` is in Kapelle; `None` for what isn't kept.
    fn body(&mut self, raw: &RawItem) -> Option<ItemBody> {
        let payload = &raw.payload;
        let status = if raw.status == "completed" { ToolStatus::Done } else { ToolStatus::Failed };
        let call = |tool, title: String, input: String, output: String| ItemBody::ToolCall {
            tool,
            title,
            input: cut(input, MAX_OUTPUT_BYTES),
            output: cut(output, MAX_OUTPUT_BYTES),
            status,
            added: None,
            removed: None,
        };
        Some(match raw.kind.as_str() {
            "user_message" => ItemBody::UserMessage { text: self.message(payload) },
            "assistant_message" => ItemBody::AssistantMessage { text: field(payload, "text"), streaming: false },
            "reasoning" => ItemBody::Reasoning { text: field(payload, "text"), streaming: false },
            "command_execution" => {
                // Titled by its first line, as a live command is.
                let command = field(payload, "input");
                let title = command.trim_start().lines().next().unwrap_or("").trim_end().to_string();
                call(ToolKind::Command, title, command, field(payload, "output"))
            }
            "file_change" => {
                let diff = field(payload, "diffStr");
                let (added, removed) = changed_lines(&diff).unzip();
                ItemBody::ToolCall {
                    tool: ToolKind::FileChange,
                    title: field(payload, "fileName"),
                    input: String::new(),
                    output: cut(diff, MAX_OUTPUT_BYTES),
                    status,
                    added,
                    removed,
                }
            }
            "web_search" => {
                let patterns: Vec<&str> = payload["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let patterns = patterns.join("; ");
                call(ToolKind::Web, patterns.clone(), patterns, String::new())
            }
            "dynamic_tool" => {
                let (tool, title) = describe_tool(&field(payload, "toolName"), &payload["input"]);
                call(tool, title, shown(&payload["input"]), output(payload))
            }
            "subagent" => call(ToolKind::Subagent, field(payload, "title"), field(payload, "prompt"), field(payload, "result")),
            "user_input_request" => question(payload, raw.status == "completed"),
            "approval_request" => ItemBody::Approval {
                request: field(payload, "requestId"),
                tool: field(payload, "requestKind"),
                summary: field(payload, "prompt"),
                // The item keeps no decision: one carried out was allowed
                // (T3 marks a declined one cancelled).
                state: if raw.status == "completed" { ApprovalState::Allowed } else { ApprovalState::Cancelled },
                edit: None,
            },
            "error" => {
                let message = payload["failure"]["message"].as_str().filter(|message| !message.is_empty());
                ItemBody::Error { message: message.map_or_else(|| field(payload, "title"), str::to_string) }
            }
            "system_notice" => ItemBody::notice(field(payload, "message")),
            "notification" => ItemBody::notice(field(payload, "summary")),
            "compaction" => ItemBody::notice("Context compacted"),
            "handoff" => ItemBody::notice(field(payload, "title")),
            "run_interrupt_result" => ItemBody::notice("Turn stopped"),
            // Only its name: a secret's value never comes in.
            "secret_request" => ItemBody::notice(format!("Asked for a secret: {}", field(payload, "label"))),
            "todo_list" => {
                let steps = payload["steps"].as_array().into_iter().flatten().map(|step| {
                    let done = if step["status"].as_str() == Some("completed") { "x" } else { " " };
                    format!("- [{done}] {}", field(step, "text"))
                });
                ItemBody::notice(steps.collect::<Vec<_>>().join("\n"))
            }
            "checkpoint" | "run_interrupt_request" | "link_request" => return None,
            other => ItemBody::notice(format!("Not imported: {other}")),
        })
    }

    /// A user message's text with its attachments: images as pasted ones,
    /// other files named on a last line.
    fn message(&mut self, payload: &Value) -> String {
        let (mut images, mut named) = (Vec::new(), Vec::new());
        for attachment in payload["attachments"].as_array().into_iter().flatten() {
            match (self.attach)(attachment) {
                Attached::Image(path) => images.push(path),
                Attached::File { name, path } => named.push(format!("[{name}](<{}>)", path.display())),
                Attached::Missing { name } => named.push(format!("{name} (missing)")),
            }
        }
        let text = pasted::attach(&field(payload, "text"), &images, self.pasted_dir);
        if named.is_empty() {
            return text;
        }
        let line = format!("Attached: {}", named.join(", "));
        if text.trim().is_empty() { line } else { format!("{}\n\n{line}", text.trim_end()) }
    }
}

/// A question with its answers, by question text; cancelled unless it was
/// answered.
fn question(payload: &Value, answered: bool) -> ItemBody {
    let questions = payload["questions"].as_array().into_iter().flatten().map(|question| Question {
        question: field(question, "question"),
        header: field(question, "header"),
        options: question["options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|option| QuestionOption { label: field(option, "label"), description: field(option, "description") })
            .collect(),
        multi_select: question["multiSelect"].as_bool().unwrap_or(false),
    });
    // A label, or what the user wrote instead; a list for several.
    let answers = payload["questionAnswer"]["answers"].as_object().into_iter().flatten().filter_map(|(question, answer)| {
        let labels: Vec<String> = match answer {
            Value::String(label) => vec![label.clone()],
            Value::Array(labels) => labels.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => Vec::new(),
        };
        (!labels.is_empty()).then(|| (question.clone(), labels))
    });
    ItemBody::Question {
        request: field(payload, "requestId"),
        questions: questions.collect(),
        state: if answered { RequestState::Answered } else { RequestState::Cancelled },
        answers: answers.collect(),
    }
}

/// Lines added and removed, when the text is a diff.
fn changed_lines(diff: &str) -> Option<(u32, u32)> {
    if !["---", "diff", "@@"].iter().any(|start| diff.starts_with(start)) {
        return None;
    }
    let (mut added, mut removed) = (0, 0);
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    Some((added, removed))
}

/// A tool's input, or an output of no text, as shown: text as it is,
/// anything else as JSON.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        value => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

/// A tool's output as Kapelle shows a live one: its text. An image is named
/// by its file (T3's `viewedImagePath`), or said to be one; anything else is
/// JSON, without the data it carries.
fn output(payload: &Value) -> String {
    let image = || payload["viewedImagePath"].as_str().filter(|path| !path.is_empty()).unwrap_or("(image)").to_string();
    let output = &payload["output"];
    let text = match output {
        Value::Null => return String::new(),
        Value::String(text) => return text.clone(),
        Value::Array(parts) => parts_text(parts, &image),
        // A file read, an MCP tool's result, or an image read.
        _ => match (output.pointer("/file/content"), &output["content"]) {
            (Some(Value::String(text)), _) | (_, Value::String(text)) => Some(text.clone()),
            (_, Value::Array(parts)) => parts_text(parts, &image),
            _ if output["type"].as_str() == Some("image") => Some(image()),
            _ => None,
        },
    };
    text.unwrap_or_else(|| {
        let mut output = output.clone();
        leave_out_data(&mut output);
        shown(&output)
    })
}

/// The text of a tool's content parts, an image as `image` says it; `None`
/// when they have none.
fn parts_text(parts: &[Value], image: &dyn Fn() -> String) -> Option<String> {
    let mut lines: Vec<String> = parts
        .iter()
        .filter_map(|part| match part["text"].as_str() {
            Some(text) => Some(text.to_string()),
            None if part["type"].as_str() == Some("image") || part.pointer("/source/data").is_some() => Some(image()),
            None => None,
        })
        .collect();
    // Several images of one file are named once.
    lines.dedup();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Puts a word in place of every `data` text: an image's or a file's bytes.
fn leave_out_data(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields {
                if key == "data" && field.is_string() {
                    *field = Value::from("(data left out)");
                } else {
                    leave_out_data(field);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(leave_out_data),
        _ => {}
    }
}

/// A string of the payload's; empty when there is none.
fn field(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::path::PathBuf;

    use super::*;
    use crate::t3::ChatInfo;
    use serde_json::json;

    const CREATED: &str = "2026-10-05T08:00:00.000Z";

    fn raw(ordinal: i64, kind: &str, status: &str, run: Option<&str>, mut payload: Value) -> RawItem {
        payload["type"] = json!(kind);
        payload["status"] = json!(status);
        RawItem { ordinal, kind: kind.into(), status: status.into(), run_id: run.map(str::to_string), payload }
    }

    fn chat(items: Vec<RawItem>) -> Chat {
        Chat {
            info: ChatInfo {
                id: "t-main".into(),
                title: "Plan the beds".into(),
                project_title: "Garden".into(),
                folder: "/work/garden".into(),
                project_root: "/work/garden".into(),
                scratch: false,
                provider: "claude".into(),
                last_activity_at: 0,
                items: items.len() as u64,
                imported: false,
            },
            title_renamed: false,
            model: None,
            options: BTreeMap::new(),
            created_at: parse_time(CREATED).unwrap(),
            settled_at: None,
            unsettled_at: None,
            session: None,
            items,
            rolled_back: HashSet::new(),
            children: HashMap::new(),
        }
    }

    fn map(chat: &Chat) -> Vec<Item> {
        items(chat, Id::new(), Path::new("/p"), &mut |_| panic!("no attachments here"))
    }

    fn tool(tool: ToolKind, title: &str, input: &str, output: &str, status: ToolStatus) -> ItemBody {
        ItemBody::ToolCall { tool, title: title.into(), input: input.into(), output: output.into(), status, added: None, removed: None }
    }

    #[test]
    fn every_type_maps() {
        let diff = "--- a/beds.txt\n+++ b/beds.txt\n@@ -1,2 +1,3 @@\n north\n-south\n+east\n+west\n";
        let cases: Vec<(RawItem, ItemBody)> = vec![
            (raw(1, "user_message", "completed", None, json!({ "text": "Where do the beds go?", "attachments": [] })), ItemBody::UserMessage {
                text: "Where do the beds go?".into(),
            }),
            (raw(2, "assistant_message", "completed", None, json!({ "text": "North.", "streaming": true })), ItemBody::AssistantMessage {
                text: "North.".into(),
                streaming: false,
            }),
            (raw(3, "reasoning", "completed", None, json!({ "text": "Sun from the south.", "streaming": true })), ItemBody::Reasoning {
                text: "Sun from the south.".into(),
                streaming: false,
            }),
            (
                raw(4, "command_execution", "completed", None, json!({ "input": "  ls beds\n  | wc -l", "output": "north\n" })),
                tool(ToolKind::Command, "ls beds", "  ls beds\n  | wc -l", "north\n", ToolStatus::Done),
            ),
            (raw(5, "file_change", "completed", None, json!({ "fileName": "beds.txt", "diffStr": diff })), ItemBody::ToolCall {
                tool: ToolKind::FileChange,
                title: "beds.txt".into(),
                input: String::new(),
                output: diff.into(),
                status: ToolStatus::Done,
                added: Some(2),
                removed: Some(1),
            }),
            (
                raw(6, "file_change", "failed", None, json!({ "fileName": "new.txt", "diffStr": "all new" })),
                tool(ToolKind::FileChange, "new.txt", "", "all new", ToolStatus::Failed),
            ),
            (
                raw(7, "web_search", "completed", None, json!({ "patterns": ["bed layout", "sun"] })),
                tool(ToolKind::Web, "bed layout; sun", "bed layout; sun", "", ToolStatus::Done),
            ),
            (
                raw(8, "dynamic_tool", "completed", None, json!({ "toolName": "Read", "input": { "file_path": "/work/garden/beds.txt" }, "output": "north" })),
                tool(ToolKind::FileRead, "/work/garden/beds.txt", "{\n  \"file_path\": \"/work/garden/beds.txt\"\n}", "north", ToolStatus::Done),
            ),
            (
                raw(9, "dynamic_tool", "running", None, json!({ "toolName": "mcp__x__y", "input": {}, "output": { "ok": true } })),
                tool(ToolKind::Other, "mcp__x__y", "{}", "{\n  \"ok\": true\n}", ToolStatus::Failed),
            ),
            (
                raw(
                    10,
                    "subagent",
                    "completed",
                    None,
                    json!({ "title": "Survey the beds", "prompt": "Look at every bed.", "result": "Three beds.", "childThreadId": "sub-gone" }),
                ),
                tool(ToolKind::Subagent, "Survey the beds", "Look at every bed.", "Three beds.", ToolStatus::Done),
            ),
            (
                raw(
                    11,
                    "user_input_request",
                    "completed",
                    None,
                    json!({
                        "requestId": "req-1",
                        "questions": [
                            { "id": "Which bed?", "header": "Bed", "question": "Which bed?", "multiSelect": false,
                              "options": [{ "label": "North", "description": "Sunny" }, { "label": "South", "description": "Shady" }] },
                            { "id": "Which seeds?", "header": "Seeds", "question": "Which seeds?", "multiSelect": true,
                              "options": [{ "label": "Beans", "description": "" }, { "label": "Peas", "description": "" }] },
                        ],
                        "questionAnswer": { "requestId": "req-1", "answers": { "Which bed?": "North", "Which seeds?": ["Beans", "Peas"] } },
                    }),
                ),
                ItemBody::Question {
                    request: "req-1".into(),
                    questions: vec![
                        Question {
                            question: "Which bed?".into(),
                            header: "Bed".into(),
                            options: vec![
                                QuestionOption { label: "North".into(), description: "Sunny".into() },
                                QuestionOption { label: "South".into(), description: "Shady".into() },
                            ],
                            multi_select: false,
                        },
                        Question {
                            question: "Which seeds?".into(),
                            header: "Seeds".into(),
                            options: vec![
                                QuestionOption { label: "Beans".into(), description: String::new() },
                                QuestionOption { label: "Peas".into(), description: String::new() },
                            ],
                            multi_select: true,
                        },
                    ],
                    state: RequestState::Answered,
                    answers: BTreeMap::from([
                        ("Which bed?".to_string(), vec!["North".to_string()]),
                        ("Which seeds?".to_string(), vec!["Beans".to_string(), "Peas".to_string()]),
                    ]),
                },
            ),
            (
                raw(12, "user_input_request", "cancelled", None, json!({ "requestId": "req-2", "questions": [], "questionAnswer": { "answers": {} } })),
                ItemBody::Question { request: "req-2".into(), questions: Vec::new(), state: RequestState::Cancelled, answers: BTreeMap::new() },
            ),
            (
                raw(13, "approval_request", "completed", None, json!({ "requestId": "req-3", "requestKind": "command", "prompt": "rm -r weeds" })),
                ItemBody::Approval { request: "req-3".into(), tool: "command".into(), summary: "rm -r weeds".into(), state: ApprovalState::Allowed, edit: None },
            ),
            (
                raw(14, "approval_request", "cancelled", None, json!({ "requestId": "req-4", "requestKind": "command", "prompt": "rm -r beds" })),
                ItemBody::Approval { request: "req-4".into(), tool: "command".into(), summary: "rm -r beds".into(), state: ApprovalState::Cancelled, edit: None },
            ),
            (
                raw(15, "error", "failed", None, json!({ "title": "Failed", "failure": { "message": "The hose burst." } })),
                ItemBody::Error { message: "The hose burst.".into() },
            ),
            (raw(16, "error", "failed", None, json!({ "title": "Out of water" })), ItemBody::Error { message: "Out of water".into() }),
            (raw(17, "system_notice", "completed", None, json!({ "message": "Rain expected." })), ItemBody::notice("Rain expected.")),
            (raw(18, "notification", "completed", None, json!({ "summary": "The survey finished." })), ItemBody::notice("The survey finished.")),
            (raw(19, "compaction", "completed", None, json!({ "title": "Compacted" })), ItemBody::notice("Context compacted")),
            (raw(20, "handoff", "completed", None, json!({ "title": "Handed to another model" })), ItemBody::notice("Handed to another model")),
            (raw(21, "run_interrupt_result", "interrupted", None, json!({ "message": "stopped" })), ItemBody::notice("Turn stopped")),
            (
                raw(22, "secret_request", "completed", None, json!({ "label": "Weather API key", "placeholder": "hunter2" })),
                ItemBody::notice("Asked for a secret: Weather API key"),
            ),
            (
                raw(
                    23,
                    "todo_list",
                    "completed",
                    None,
                    json!({ "steps": [
                        { "id": "1", "text": "Dig", "status": "completed" },
                        { "id": "2", "text": "Sow", "status": "running" },
                        { "id": "3", "text": "Water", "status": "pending" },
                    ] }),
                ),
                ItemBody::notice("- [x] Dig\n- [ ] Sow\n- [ ] Water"),
            ),
            (raw(26, "made_up_type", "completed", None, json!({})), ItemBody::notice("Not imported: made_up_type")),
        ];
        let mut raws: Vec<RawItem> = cases.iter().map(|(raw, _)| raw.clone()).collect();
        raws.push(raw(24, "checkpoint", "completed", None, json!({ "files": [] })));
        raws.push(raw(25, "run_interrupt_request", "completed", None, json!({ "message": "stop" })));
        raws.push(raw(27, "link_request", "completed", None, json!({ "url": "https://example.com" })));
        raws.sort_by_key(|raw| raw.ordinal);

        let mapped = map(&chat(raws));
        assert_eq!(mapped.len(), cases.len(), "{mapped:#?}");
        for (item, (raw, body)) in mapped.iter().zip(&cases) {
            assert_eq!(item.body, *body, "{}", raw.kind);
        }
    }

    #[test]
    fn tool_outputs_are_their_text() {
        let image = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo" } });
        let cases = [
            (json!({ "output": "north" }), "north"),
            (json!({ "output": null }), ""),
            (json!({ "output": [{ "type": "text", "text": "north" }, { "type": "text", "text": "south" }] }), "north\nsouth"),
            (json!({ "output": { "type": "text", "file": { "filePath": "/g/beds.txt", "content": "1\tnorth\n", "numLines": 1 } } }), "1\tnorth\n"),
            (json!({ "output": { "content": [{ "type": "text", "text": "Three issues." }], "_meta": {} } }), "Three issues."),
            (json!({ "output": { "content": "Sent.", "structuredContent": { "message": "Sent." } } }), "Sent."),
            (json!({ "output": [image], "viewedImagePath": "/g/plan.png" }), "/g/plan.png"),
            (json!({ "output": { "content": [image, image], "structuredContent": { "type": "image" } } }), "(image)"),
            (json!({ "output": { "type": "image", "file": { "type": "image/png", "sizeBytes": 10 } }, "viewedImagePath": "/g/plan.png" }), "/g/plan.png"),
            (json!({ "output": [{ "type": "text", "text": "The plan:" }, image] }), "The plan:\n(image)"),
            (json!({ "output": { "ok": true } }), "{\n  \"ok\": true\n}"),
            (json!({ "output": [{ "type": "tool_reference", "tool_name": "Monitor" }] }), "[\n  {\n    \"tool_name\": \"Monitor\",\n    \"type\": \"tool_reference\"\n  }\n]"),
            (
                json!({ "output": { "type": "document", "source": { "data": "JVBERi0", "media_type": "application/pdf" }, "data": "AAAA", "pages": 2 } }),
                "{\n  \"data\": \"(data left out)\",\n  \"pages\": 2,\n  \"source\": {\n    \"data\": \"(data left out)\",\n    \"media_type\": \"application/pdf\"\n  },\n  \"type\": \"document\"\n}",
            ),
        ];
        for (payload, shown) in cases {
            let mut payload = payload;
            payload["toolName"] = json!("Read");
            payload["input"] = json!({ "file_path": "/g/beds.txt" });
            let mapped = map(&chat(vec![raw(1, "dynamic_tool", "completed", None, payload.clone())]));
            let ItemBody::ToolCall { output, .. } = &mapped[0].body else { panic!("not a tool call") };
            assert_eq!(output, shown, "{payload}");
        }
    }

    #[test]
    fn items_take_their_times_and_new_ids() {
        let at = "2026-10-06T13:45:55.769Z";
        let later = "2026-10-06T14:00:00.000Z";
        let chat = chat(vec![
            raw(1, "assistant_message", "completed", None, json!({ "text": "a", "startedAt": at, "updatedAt": later })),
            raw(2, "assistant_message", "completed", None, json!({ "text": "b", "updatedAt": later })),
            raw(3, "assistant_message", "completed", None, json!({ "text": "c" })),
        ]);
        let thread = Id::new();
        let mapped = items(&chat, thread, Path::new("/p"), &mut |_| panic!());
        let times: Vec<_> = mapped.iter().map(|item| (item.created_at, item.updated_at)).collect();
        let (at, later, created) = (parse_time(at).unwrap(), parse_time(later).unwrap(), parse_time(CREATED).unwrap());
        assert_eq!(times, [(at, at), (later, later), (created, created)]);
        assert!(mapped.iter().all(|item| item.thread == thread && item.parent.is_none()));
        let ids: HashSet<Id> = mapped.iter().map(|item| item.id).collect();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn a_subagents_work_is_under_its_call() {
        let mut chat = chat(vec![
            raw(1, "subagent", "completed", None, json!({ "title": "Survey", "prompt": "Look.", "childThreadId": "sub-1" })),
            raw(2, "assistant_message", "completed", None, json!({ "text": "Surveyed." })),
        ]);
        chat.children.insert("sub-1".into(), vec![
            raw(1, "command_execution", "completed", None, json!({ "input": "ls", "output": "" })),
            raw(2, "subagent", "failed", None, json!({ "title": "Dig deeper", "prompt": "Dig.", "childThreadId": "sub-2" })),
        ]);
        chat.children.insert("sub-2".into(), vec![raw(1, "assistant_message", "completed", None, json!({ "text": "Nothing here." }))]);

        let mapped = map(&chat);
        let bodies: Vec<_> = mapped.iter().map(|item| &item.body).collect();
        assert_eq!(bodies.len(), 5, "{bodies:#?}");
        assert!(matches!(bodies[0], ItemBody::ToolCall { tool: ToolKind::Subagent, title, .. } if title == "Survey"));
        assert!(matches!(bodies[1], ItemBody::ToolCall { tool: ToolKind::Command, .. }));
        assert!(matches!(bodies[2], ItemBody::ToolCall { tool: ToolKind::Subagent, title, status: ToolStatus::Failed, .. } if title == "Dig deeper"));
        assert!(matches!(bodies[3], ItemBody::AssistantMessage { text, .. } if text == "Nothing here."));
        assert!(matches!(bodies[4], ItemBody::AssistantMessage { text, .. } if text == "Surveyed."));

        let (call, nested) = (mapped[0].id, mapped[2].id);
        let parents: Vec<_> = mapped.iter().map(|item| item.parent).collect();
        assert_eq!(parents, [None, Some(call), Some(call), Some(nested), None]);
    }

    #[test]
    fn rolled_back_runs_and_own_turns() {
        let mut chat = chat(vec![
            raw(1, "user_message", "completed", Some("r1"), json!({ "text": "Plan it.", "attachments": [] })),
            raw(2, "assistant_message", "completed", Some("r1"), json!({ "text": "Planned." })),
            raw(3, "user_message", "completed", Some("r2"), json!({ "text": "Undo me.", "attachments": [] })),
            raw(4, "assistant_message", "completed", Some("r2"), json!({ "text": "Undone." })),
            raw(5, "assistant_message", "completed", Some("r3"), json!({ "text": "The survey is back." })),
        ]);
        chat.rolled_back.insert("r2".into());

        let bodies: Vec<_> = map(&chat).into_iter().map(|item| item.body).collect();
        assert_eq!(bodies, [
            ItemBody::UserMessage { text: "Plan it.".into() },
            ItemBody::AssistantMessage { text: "Planned.".into(), streaming: false },
            ItemBody::notice("A turn was rolled back in T3 Code"),
            ItemBody::TurnStart,
            ItemBody::AssistantMessage { text: "The survey is back.".into(), streaming: false },
        ]);
    }

    #[test]
    fn outputs_are_cut() {
        let chat = chat(vec![raw(1, "command_execution", "completed", None, json!({ "input": "yes", "output": "y\n".repeat(150_000) }))]);
        let ItemBody::ToolCall { output, .. } = &map(&chat)[0].body else { panic!("not a tool call") };
        assert!(output.len() <= MAX_OUTPUT_BYTES + 20, "{}", output.len());
        assert!(output.ends_with("… (truncated)"));
    }

    #[test]
    fn attachments_are_named() {
        let image = json!({ "type": "image", "id": "i1", "name": "x.png", "mimeType": "image/png" });
        let pdf = json!({ "type": "file", "id": "f1", "name": "a.pdf", "mimeType": "application/pdf" });
        let chat = chat(vec![raw(1, "user_message", "completed", None, json!({ "text": "look", "attachments": [image, pdf] }))]);
        let mut asked = Vec::new();
        let mapped = items(&chat, Id::new(), Path::new("/p"), &mut |attachment| {
            asked.push(attachment["id"].clone());
            match attachment["id"].as_str() {
                Some("i1") => Attached::Image(PathBuf::from("/p/x.png")),
                _ => Attached::Missing { name: "a.pdf".into() },
            }
        });
        assert_eq!(asked, [json!("i1"), json!("f1")]);
        assert_eq!(mapped[0].body, ItemBody::UserMessage { text: "look\n\n![Pasted image](</p/x.png>)\n\nAttached: a.pdf (missing)".into() });

        let chat = self::chat(vec![raw(1, "user_message", "completed", None, json!({ "text": "see", "attachments": [{ "id": "f2" }, { "id": "f3" }] }))]);
        let mapped = items(&chat, Id::new(), Path::new("/p"), &mut |attachment| match attachment["id"].as_str() {
            Some("f2") => Attached::File { name: "sim.py".into(), path: PathBuf::from("/d/imported/1/sim.py") },
            _ => Attached::Missing { name: "b.txt".into() },
        });
        assert_eq!(mapped[0].body, ItemBody::UserMessage { text: "see\n\nAttached: [sim.py](</d/imported/1/sim.py>), b.txt (missing)".into() });
    }
}
